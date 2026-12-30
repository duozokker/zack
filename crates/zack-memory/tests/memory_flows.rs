//! Live flows against Postgres. Every call runs like the dispatcher runs it: its own
//! transaction, the non-owner runtime role, tenant settings, and READ ONLY for reads.
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use std::path::Path;
use uuid::Uuid;
use zack_memory::{facts, index, pages, search};
use zack_proto::*;

struct World {
    pool: PgPool,
    workspace: Id,
    ada: Id,
    bob: Id,
    agent: Id,
    project: Id,
}

macro_rules! read {
    ($w:expr, $caller:expr, $op:path $(, $arg:expr)*) => {{
        let auth = $w.auth($caller);
        let mut tx = $w.begin(auth.actor, true).await;
        $op(&mut tx, auth $(, $arg)*).await
    }};
}
macro_rules! write {
    ($w:expr, $caller:expr, $op:path $(, $arg:expr)*) => {{
        let auth = $w.auth($caller);
        let mut tx = $w.begin(auth.actor, false).await;
        let result = $op(&mut tx, auth $(, $arg)*).await;
        if result.is_ok() {
            tx.commit().await.unwrap();
        }
        result
    }};
}

/// An actor, on a particular connection when that matters.
trait Caller {
    fn parts(&self) -> (Id, Id);
}
impl Caller for Id {
    fn parts(&self) -> (Id, Id) {
        (*self, Uuid::nil())
    }
}
impl Caller for (Id, Id) {
    fn parts(&self) -> (Id, Id) {
        *self
    }
}

impl World {
    async fn new() -> Self {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
        let pool = PgPool::connect(&url).await.expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        sqlx::migrate::Migrator::new(migrations)
            .await
            .unwrap()
            .run(&pool)
            .await
            .unwrap();
        Self::seed(pool).await
    }
    /// A tenant with two people, an agent and a project.
    async fn seed(pool: PgPool) -> Self {
        let [workspace, ada, bob, agent, project] = std::array::from_fn(|_| Uuid::new_v4());
        let world = Self {
            pool,
            workspace,
            ada,
            bob,
            agent,
            project,
        };
        world
            .sql("INSERT INTO workspaces(id,slug) VALUES ($1,$1::text)")
            .await;
        world
            .sql(&format!(
                "INSERT INTO actors(workspace_id,id,name,handle,kind,owner_id) VALUES
                 ($1,'{ada}','Ada','ada','human',NULL),($1,'{bob}','Bob','bob','human',NULL),
                 ($1,'{agent}','Ada Agent','ada-agent','agent','{ada}')"
            ))
            .await;
        world
            .sql(&format!(
                "INSERT INTO projects(workspace_id,id,slug,name,tier) VALUES ($1,'{project}','telfo','Telfo App','produkt')"
            ))
            .await;
        world
    }
    /// Administrative fixture access with the workspace as $1.
    async fn sql(&self, sql: &str) {
        sqlx::query(sql)
            .bind(self.workspace)
            .execute(&self.pool)
            .await
            .unwrap();
    }
    async fn number(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.workspace)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
    async fn connect(&self, actor: Id, scopes: &str) -> (Id, Id) {
        let id = Uuid::new_v4();
        self.sql(&format!(
            "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key,scopes)
             VALUES ($1,'{id}','{actor}','laptop','test','',ARRAY[{scopes}]::text[])"
        ))
        .await;
        (actor, id)
    }
    fn auth(&self, caller: impl Caller) -> AuthContext {
        let (actor, connection) = caller.parts();
        AuthContext {
            workspace: self.workspace,
            actor,
            connection,
            private: false,
        }
    }
    async fn begin(&self, actor: Id, read_only: bool) -> Transaction<'static, Postgres> {
        let mut tx = self.pool.begin().await.unwrap();
        if read_only {
            sqlx::query("SET TRANSACTION READ ONLY")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        sqlx::query("SELECT set_config('role','zack_runtime',true),set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true)")
            .bind(self.workspace.to_string())
            .bind(actor.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        if !read_only {
            sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
                .bind(self.workspace)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        tx
    }
    async fn save(&self, actor: Id, input: PageSaveInput) -> Page {
        match write!(self, actor, pages::save, input).unwrap() {
            PageOrProposal::Page { value } => value,
            PageOrProposal::Proposal { .. } => panic!("unexpected proposal"),
        }
    }
    async fn page(&self, actor: Id, slug: &str, title: &str, markdown: &str) -> Page {
        self.save(actor, draft(slug, title, markdown)).await
    }
    async fn issue(&self, number: i64, title: &str, body: &str, scope: &str, creator: Id) -> Id {
        let id = Uuid::new_v4();
        self.sql(&format!(
            "INSERT INTO issues(workspace_id,id,number,title,body,scope,creator_id,project_id)
             VALUES ($1,'{id}',{number},'{title}','{body}','{scope}','{creator}','{}')",
            self.project
        ))
        .await;
        id
    }
    async fn fact(&self, page: Id, text: &str, from: Time) -> Fact {
        write!(self, self.ada, facts::record, fact(page, text, from)).unwrap()
    }
    /// An edge as version 0.1 let people draw it. One with an owner is private.
    async fn draw(&self, [from, to, source]: [&Page; 3], predicate: &str, owner: Option<Id>) {
        sqlx::query(
            "INSERT INTO memory_edges(workspace_id,from_id,to_id,predicate,source_ref,source_rev,scope,owner_id)
             SELECT $1,a.id,b.id,$4,'page:'||$5,1,CASE WHEN $6::uuid IS NULL THEN 'workspace' ELSE 'private' END,$6
             FROM memory_entities a,memory_entities b
             WHERE a.workspace_id=$1 AND a.object_id=$2 AND b.workspace_id=$1 AND b.object_id=$3",
        )
        .bind(self.workspace)
        .bind(from.id)
        .bind(to.id)
        .bind(predicate)
        .bind(source.id.to_string())
        .bind(owner)
        .execute(&self.pool)
        .await
        .unwrap();
    }
    /// The stored edges at an object that are meant for this person: predicate, from and to.
    async fn edges(&self, reader: Id, at: &Ref) -> Vec<(String, Ref, Ref)> {
        let rows: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT * FROM (SELECT e.predicate,a.kind||':'||a.object_id AS source,b.kind||':'||b.object_id AS target
               FROM memory_edges e JOIN memory_entities a ON a.id=e.from_id JOIN memory_entities b ON b.id=e.to_id
               WHERE e.workspace_id=$1 AND e.archived_at IS NULL AND (e.scope='workspace' OR e.owner_id=$2)) e
             WHERE $3 IN (source,target) ORDER BY predicate,source,target",
        )
        .bind(self.workspace)
        .bind(reader)
        .bind(at.to_string())
        .fetch_all(&self.pool)
        .await
        .unwrap();
        rows.into_iter()
            .map(|(predicate, a, b)| (predicate, a.parse().unwrap(), b.parse().unwrap()))
            .collect()
    }
    async fn find(&self, actor: Id, query: &str) -> Vec<Hit> {
        read!(self, actor, search::search, ask(query), None)
            .unwrap()
            .items
    }
    /// Removes the tenant again. A failed test keeps its rows for inspection.
    async fn done(self) {
        let mut tx = self.pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        for table in [
            "search_postings",
            "search_sources",
            "link_mentions",
            "search_documents",
            "memory_edges",
            "memory_entities",
            "memory_facts",
            "page_aliases",
            "page_versions",
            "pages",
            "proposals",
            "comments",
            "issues",
            "projects",
            "connections",
            "actors",
        ] {
            sqlx::query(&format!("DELETE FROM {table} WHERE workspace_id=$1"))
                .bind(self.workspace)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        sqlx::query("DELETE FROM workspaces WHERE id=$1")
            .bind(self.workspace)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

fn draft(slug: &str, title: &str, markdown: &str) -> PageSaveInput {
    PageSaveInput {
        id: Uuid::new_v4(),
        expected: Rev::ZERO,
        slug: slug.into(),
        title: title.into(),
        markdown: markdown.into(),
        project: None,
        purpose: Purpose::Knowledge,
        scope: Scope::Workspace,
        evidence: None,
        archived: None,
    }
}
fn edit(page: &Page) -> PageSaveInput {
    PageSaveInput {
        id: page.id,
        expected: page.rev,
        slug: page.slug.clone(),
        title: page.title.clone(),
        markdown: page.markdown.clone(),
        project: page.project,
        purpose: page.purpose,
        scope: page.scope,
        evidence: None,
        archived: None,
    }
}
fn private(slug: &str, title: &str, markdown: &str) -> PageSaveInput {
    PageSaveInput {
        scope: Scope::Private,
        ..draft(slug, title, markdown)
    }
}
fn proof(source: Ref, quote: Option<&str>) -> Proof {
    Proof {
        note: "Seen in the source".into(),
        source_ref: source,
        quote: quote.map(Into::into),
    }
}
fn object(kind: &str, id: Id) -> Ref {
    format!("{kind}:{id}").parse().unwrap()
}
fn page_ref(page: &Page) -> Ref {
    object("page", page.id)
}
fn wiki(slug: &str) -> Ref {
    format!("wiki:{slug}").parse().unwrap()
}
fn at(day: &str) -> Time {
    DateTime::parse_from_rfc3339(&format!("{day}T00:00:00Z"))
        .unwrap()
        .to_utc()
}
fn fact(page: Id, text: &str, from: Time) -> FactRecordInput {
    FactRecordInput {
        id: Uuid::new_v4(),
        page,
        kind: FactKind::Fact,
        text: text.into(),
        source_ref: object("page", page),
        source: None,
        quote: None,
        valid_from: from,
        valid_until: None,
        supersedes: None,
    }
}
fn versioned(fact: &Fact) -> VersionedRef {
    VersionedRef {
        r#ref: object("fact", fact.id),
        rev: fact.rev,
    }
}
fn get(r: Ref) -> PageGetInput {
    PageGetInput {
        r#ref: r,
        version: None,
    }
}
fn listing(page: Id, as_of: Option<Time>, history: bool) -> FactListInput {
    FactListInput {
        page,
        as_of,
        history: Some(history),
        limit: None,
        cursor: None,
    }
}
fn ask(query: &str) -> SearchInput {
    SearchInput {
        query: query.into(),
        project: None,
        kinds: None,
        as_of: None,
        limit: None,
        cursor: None,
    }
}
fn sources(hits: &[Hit]) -> Vec<Ref> {
    hits.iter().map(|h| h.source.r#ref.clone()).collect()
}
#[tokio::test]
async fn page_versions_are_immutable_and_conflicts_are_rejected() {
    let w = World::new().await;
    let input = draft("notes/first", "First", "one");
    let one = w.save(w.ada, input.clone()).await;
    assert_eq!((one.rev.get(), one.author), (1, w.ada));
    let two = w
        .save(
            w.bob,
            PageSaveInput {
                markdown: "two".into(),
                evidence: Some(proof(page_ref(&one), Some("one"))),
                ..edit(&one)
            },
        )
        .await;
    assert_eq!((two.rev.get(), two.author), (2, w.bob));

    // A repeated create, a stale edit and an unknown id all leave the page alone.
    for (input, error) in [
        (input, ErrorCode::StaleRevision),
        (edit(&one), ErrorCode::StaleRevision),
        (
            PageSaveInput {
                id: Uuid::new_v4(),
                slug: "x".into(),
                ..edit(&one)
            },
            ErrorCode::NotFound,
        ),
    ] {
        assert_eq!(write!(w, w.ada, pages::save, input), Err(error));
    }
    let old = PageGetInput {
        r#ref: page_ref(&one),
        version: Some(one.rev),
    };
    let old = read!(w, w.ada, pages::get, old).unwrap();
    assert_eq!(
        (old.markdown.as_str(), old.rev, old.author),
        ("one", one.rev, w.ada)
    );
    let missing = PageGetInput {
        r#ref: page_ref(&one),
        version: Some(9.into()),
    };
    assert_eq!(
        read!(w, w.ada, pages::get, missing),
        Err(ErrorCode::NotFound)
    );

    let history = |limit, cursor| PageHistoryInput {
        page: one.id,
        limit,
        cursor,
    };
    let first = read!(w, w.ada, pages::history, history(Some(1), None)).unwrap();
    assert_eq!((first.total_count, first.items[0].rev), (2, two.rev));
    assert_eq!(
        first.items[0].evidence,
        Some(proof(page_ref(&one), Some("one")))
    );
    let rest = read!(
        w,
        w.ada,
        pages::history,
        history(Some(1), first.cursor.clone())
    )
    .unwrap();
    assert_eq!(
        (rest.items[0].markdown.as_str(), rest.cursor),
        ("one", None)
    );
    // Cursors belong to one principal.
    assert_eq!(
        read!(w, w.bob, pages::history, history(None, first.cursor)),
        Err(ErrorCode::CursorExpired)
    );
    assert_eq!(
        read!(w, w.ada, pages::history, history(None, Some("zz".into()))),
        Err(ErrorCode::InvalidInput)
    );
    w.done().await;
}

#[tokio::test]
async fn page_input_limits_hold() {
    let w = World::new().await;
    let big = "x".repeat(256 * 1024);
    let bad = [
        (draft("a", " ", ""), ErrorCode::InvalidInput),
        (draft("", "A", ""), ErrorCode::InvalidInput),
        (draft("Not A Slug", "A", ""), ErrorCode::InvalidInput),
        (draft(&"a".repeat(121), "A", ""), ErrorCode::InvalidInput),
        (draft("a", "A", "nul \0"), ErrorCode::InvalidInput),
        (draft("a", "A", &format!("{big}x")), ErrorCode::TooLarge),
        (
            PageSaveInput {
                evidence: Some(proof(wiki("nowhere"), None)),
                ..draft("a", "A", "")
            },
            ErrorCode::NotFound,
        ),
        (
            PageSaveInput {
                project: Some(Uuid::new_v4()),
                ..draft("a", "A", "")
            },
            ErrorCode::NotFound,
        ),
    ];
    for (input, error) in bad {
        assert_eq!(write!(w, w.ada, pages::save, input), Err(error));
    }
    w.page(w.ada, "big", "Big", &big).await;
    // Many distinct compounds are the worst case for tsvector and must still save.
    let mut dense = String::new();
    for i in 0.. {
        let word = format!("ab{i}ungen/cd{i}ungen-ef{i}.de ");
        if dense.len() + word.len() > 256 * 1024 {
            break;
        }
        dense += &word;
    }
    let dense = w.page(w.ada, "dense", "Dense", &dense).await;
    assert_eq!(
        sources(&w.find(w.ada, "ab7ungen").await)[0],
        page_ref(&dense)
    );
    w.done().await;
}

#[tokio::test]
async fn renamed_slugs_keep_working_and_stay_reserved() {
    let w = World::new().await;
    let page = w.page(w.ada, "old-name", "Page", "body").await;
    let linking = w.page(w.ada, "linking", "Linking", "[[old-name]]").await;
    let renamed = w
        .save(
            w.ada,
            PageSaveInput {
                slug: "new-name".into(),
                ..edit(&page)
            },
        )
        .await;
    for slug in ["old-name", "new-name"] {
        let found = read!(w, w.bob, pages::get, get(wiki(slug))).unwrap();
        assert_eq!((found.id, found.slug.as_str()), (page.id, "new-name"));
        assert_eq!(found.backlinks, [page_ref(&linking)]);
        let taken = draft(slug, "Other", "");
        assert_eq!(
            write!(w, w.bob, pages::save, taken),
            Err(ErrorCode::InvalidInput)
        );
    }
    let by_id = read!(w, w.ada, pages::get, get(wiki(&page.id.to_string()))).unwrap();
    assert_eq!(by_id.id, page.id);
    let back = PageSaveInput {
        slug: "old-name".into(),
        ..edit(&renamed)
    };
    assert_eq!(w.save(w.ada, back).await.slug, "old-name");
    w.done().await;
}

#[tokio::test]
async fn wikilinks_become_edges_outside_code_only() {
    let w = World::new().await;
    let target = w.page(w.ada, "target", "Target", "").await;
    let other = w
        .save(
            w.ada,
            PageSaveInput {
                project: Some(w.project),
                ..draft("other", "Other", "")
            },
        )
        .await;
    let coded = w.page(w.ada, "coded", "Coded", "").await;
    let issue = w.issue(12, "Fix login", "", "workspace", w.ada).await;
    let markdown = "See [[target|the target]], [[telfo:other]], [[ZCK-12]], [[Z-12]], [[project:telfo]] and [[later]].\n\
        Not `[[coded]]` or [[wrong:other]].\n\n```md\n[[coded]]\n```\n\n~~~\n[[coded]]\n~~~\n";
    let source = w.page(w.ada, "source", "Source", markdown).await;
    let (issue, project) = (object("issue", issue), object("project", w.project));
    let expected = [page_ref(&target), page_ref(&other), issue.clone(), project];
    assert_eq!(source.links, expected);
    assert_eq!(source.markdown, markdown);
    let backlinks = async |page: &Page| {
        read!(w, w.ada, pages::get, get(page_ref(page)))
            .unwrap()
            .backlinks
    };
    assert_eq!(backlinks(&target).await, [page_ref(&source)]);
    assert!(backlinks(&coded).await.is_empty());

    // An edge that a person drew between the same nodes survives re-extraction.
    w.draw([&source, &target, &source], "cites", None).await;
    let source = w
        .save(
            w.ada,
            PageSaveInput {
                markdown: "[[z-12]] [[later]] [[Z-13]]".into(),
                ..edit(&source)
            },
        )
        .await;
    assert!(source.links.is_empty());
    let edges = w.edges(w.ada, &page_ref(&source)).await;
    let cites = ("cites".to_owned(), page_ref(&source), page_ref(&target));
    assert_eq!(edges, [cites]);

    // Unresolved links attach once their target appears.
    let later = w.page(w.ada, "later", "Later", "").await;
    assert_eq!(later.backlinks, [page_ref(&source)]);
    let new_issue = w
        .issue(13, "New", "Follows [[target]]", "workspace", w.ada)
        .await;
    let mut tx = w.begin(w.ada, false).await;
    index::refresh(&mut tx, w.workspace, EntityKind::Issue, new_issue)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let edges = w.edges(w.ada, &page_ref(&source)).await;
    assert!(edges.iter().any(|e| e.2 == object("issue", new_issue)));
    assert_eq!(edges.len(), 3);
    assert_eq!(
        backlinks(&target).await,
        [object("issue", new_issue), page_ref(&source)]
    );
    w.done().await;
}

#[tokio::test]
async fn backlinks_sort_by_support_then_recency() {
    let w = World::new().await;
    let hub = w.page(w.ada, "hub", "Hub", "").await;
    let first = w.page(w.ada, "a1", "A1", "[[hub]]").await;
    let second = w.page(w.ada, "a2", "A2", "[[hub]]").await;
    let order = async |actor: Id| {
        read!(w, actor, pages::get, get(wiki("hub")))
            .unwrap()
            .backlinks
    };
    assert_eq!(order(w.ada).await, [page_ref(&second), page_ref(&first)]);
    let first = w.save(w.ada, edit(&first)).await;
    assert_eq!(order(w.ada).await, [page_ref(&first), page_ref(&second)]);
    // A second supporting source outweighs recency.
    w.draw([&second, &hub, &first], "extends", None).await;
    assert_eq!(order(w.ada).await, [page_ref(&second), page_ref(&first)]);
    // Bob does not count or see what Ada keeps private.
    let secret = w.save(w.ada, private("secret", "Secret", "[[hub]]")).await;
    assert_eq!(order(w.ada).await.len(), 3);
    assert_eq!(order(w.bob).await, [page_ref(&second), page_ref(&first)]);
    w.save(
        w.ada,
        PageSaveInput {
            scope: Scope::Private,
            ..edit(&first)
        },
    )
    .await;
    assert_eq!(order(w.bob).await, [page_ref(&second)]);
    assert_eq!(secret.links, [page_ref(&hub)]);
    w.done().await;
}

#[tokio::test]
async fn private_pages_look_missing_to_everyone_else() {
    let w = World::new().await;
    let open = w.page(w.ada, "open", "Open", "[[hidden]]").await;
    let hidden = w
        .save(
            w.ada,
            private("hidden", "Hidden", "Zugvogel geheim [[open]]"),
        )
        .await;
    let note = w.fact(hidden.id, "Zugvogel fliegt", at("2026-01-01")).await;
    let (r, note_ref) = (page_ref(&hidden), object("fact", note.id));
    assert_eq!(
        read!(w, w.ada, pages::get, get(wiki("hidden"))).unwrap().id,
        hidden.id
    );
    assert_eq!(w.find(w.ada, "Zugvogel").await.len(), 2);

    for actor in [w.bob, w.agent] {
        for (r, ghost) in [
            (r.clone(), object("page", Uuid::new_v4())),
            (wiki("hidden"), wiki("ghost")),
        ] {
            let real = read!(w, actor, pages::get, get(r));
            assert_eq!(real, Err(ErrorCode::NotFound));
            assert_eq!(real, read!(w, actor, pages::get, get(ghost)));
        }
        let history = PageHistoryInput {
            page: hidden.id,
            limit: None,
            cursor: None,
        };
        assert_eq!(
            read!(w, actor, pages::history, history),
            Err(ErrorCode::NotFound)
        );
        assert_eq!(
            read!(w, actor, facts::list, listing(hidden.id, None, true)),
            Err(ErrorCode::NotFound)
        );
        assert_eq!(
            write!(w, actor, pages::save, edit(&hidden)),
            Err(ErrorCode::NotFound)
        );
        assert!(w.find(actor, "Zugvogel").await.is_empty());
        let seen = read!(w, actor, pages::get, get(wiki("open"))).unwrap();
        assert!(seen.links.is_empty() && seen.backlinks.is_empty());
        for source in [&r, &note_ref] {
            let input = FactRecordInput {
                source_ref: source.clone(),
                ..fact(open.id, "leak", at("2026-01-01"))
            };
            assert_eq!(
                write!(w, actor, facts::record, input),
                Err(ErrorCode::NotFound)
            );
        }
    }
    // The owner cannot launder private material into shared records either.
    for source in [&r, &note_ref] {
        let input = FactRecordInput {
            source_ref: source.clone(),
            ..fact(open.id, "leak", at("2026-01-01"))
        };
        assert_eq!(
            write!(w, w.ada, facts::record, input),
            Err(ErrorCode::Forbidden)
        );
        let save = PageSaveInput {
            evidence: Some(proof(source.clone(), None)),
            ..edit(&open)
        };
        assert_eq!(
            write!(w, w.ada, pages::save, save),
            Err(ErrorCode::Forbidden)
        );
    }
    // Only the owner changes the audience.
    let hide = PageSaveInput {
        scope: Scope::Private,
        ..edit(&open)
    };
    assert_eq!(
        write!(w, w.bob, pages::save, hide),
        Err(ErrorCode::Forbidden)
    );
    let published = w
        .save(
            w.ada,
            PageSaveInput {
                scope: Scope::Workspace,
                ..edit(&hidden)
            },
        )
        .await;
    assert_eq!(
        read!(w, w.bob, pages::get, get(r)).unwrap().rev,
        published.rev
    );
    // The page is shared now, the fact recorded in private is not.
    assert_eq!(
        sources(&w.find(w.bob, "Zugvogel").await),
        [page_ref(&hidden)]
    );
    assert_eq!(w.find(w.ada, "Zugvogel").await.len(), 2);
    w.done().await;
}

#[tokio::test]
async fn facts_disappear_with_their_private_source() {
    let w = World::new().await;
    let page = w.page(w.ada, "page", "Page", "").await;
    let source = w.page(w.ada, "source", "Source", "Beleg").await;
    let base = FactRecordInput {
        source_ref: wiki("source"),
        source: Some("Field notes".into()),
        quote: Some("Beleg".into()),
        ..fact(page.id, "Kolibri eins", at("2026-01-01"))
    };
    let base = write!(w, w.ada, facts::record, base).unwrap();
    let derived = FactRecordInput {
        source_ref: object("fact", base.id),
        ..fact(page.id, "Kolibri zwei", at("2026-01-02"))
    };
    write!(w, w.ada, facts::record, derived).unwrap();
    let cited = PageSaveInput {
        evidence: Some(proof(wiki("source"), Some("Beleg"))),
        ..edit(&page)
    };
    w.save(w.ada, cited).await;
    let history = || PageHistoryInput {
        page: page.id,
        limit: Some(1),
        cursor: None,
    };
    assert_eq!(
        read!(w, w.bob, facts::list, listing(page.id, None, false))
            .unwrap()
            .total_count,
        2
    );
    assert!(
        read!(w, w.bob, pages::history, history()).unwrap().items[0]
            .evidence
            .is_some()
    );

    w.save(
        w.ada,
        PageSaveInput {
            scope: Scope::Private,
            ..edit(&source)
        },
    )
    .await;
    let bob = read!(w, w.bob, facts::list, listing(page.id, None, true)).unwrap();
    assert_eq!((bob.items.len(), bob.total_count), (0, 0));
    assert!(w.find(w.bob, "Kolibri").await.is_empty());
    assert!(
        read!(w, w.bob, pages::history, history()).unwrap().items[0]
            .evidence
            .is_none()
    );
    assert_eq!(
        read!(w, w.ada, facts::list, listing(page.id, None, true))
            .unwrap()
            .total_count,
        2
    );
    w.done().await;
}

#[tokio::test]
async fn agents_stage_suggestions_instead_of_publishing() {
    let w = World::new().await;
    let page = w
        .page(w.bob, "runbook", "Runbook", "Restart the worker.")
        .await;
    let change = PageSaveInput {
        markdown: "Restart both workers. Pinguin".into(),
        evidence: Some(proof(wiki("runbook"), Some("Restart the worker."))),
        ..edit(&page)
    };
    let PageOrProposal::Proposal { value } =
        write!(w, w.agent, pages::save, change.clone()).unwrap()
    else {
        panic!("agent published directly");
    };
    assert_eq!(
        (value.kind, value.state, value.op),
        (
            ProposalKind::Suggestion,
            ProposalState::Pending,
            ProposalOp::PageSave
        )
    );
    assert_eq!((value.author, value.reviewer), (w.agent, w.bob));
    // The proof keeps the page, not its name, which can mean another one tomorrow.
    let source = format!("page:{}", page.id).parse().unwrap();
    let kept = PageSaveInput {
        evidence: Some(proof(source, Some("Restart the worker."))),
        ..change.clone()
    };
    assert_eq!(*value.input, TypedInput::PageSave(kept.clone()));
    let left = value.expires_at - Utc::now();
    assert!(left > Duration::hours(167) && left <= Duration::hours(168));
    let (target, base, frozen): (Id, i64, serde_json::Value) =
        sqlx::query_as("SELECT target_id,base_rev,frozen_input FROM proposals WHERE id=$1")
            .bind(value.id)
            .fetch_one(&w.pool)
            .await
            .unwrap();
    assert_eq!((target, base), (page.id, 1));
    // The reviewer applies exactly what was frozen.
    let frozen: PageSaveInput = serde_json::from_value(frozen).unwrap();
    assert_eq!(frozen, kept);
    assert!(w.find(w.bob, "Pinguin").await.is_empty());
    assert_eq!(
        read!(w, w.bob, pages::get, get(wiki("runbook"))).unwrap(),
        page
    );

    let new = PageSaveInput {
        evidence: change.evidence.clone(),
        ..draft("fresh", "Fresh", "new")
    };
    let PageOrProposal::Proposal { value } = write!(w, w.agent, pages::save, new).unwrap() else {
        panic!("agent published directly");
    };
    assert_eq!(value.reviewer, w.ada);
    assert_eq!(
        read!(w, w.ada, pages::get, get(wiki("fresh"))),
        Err(ErrorCode::NotFound)
    );

    let without = PageSaveInput {
        evidence: None,
        ..change.clone()
    };
    let misquoted = PageSaveInput {
        evidence: Some(proof(wiki("runbook"), Some("Stop it"))),
        ..change.clone()
    };
    for input in [without, misquoted] {
        assert_eq!(
            write!(w, w.agent, pages::save, input),
            Err(ErrorCode::InvalidInput)
        );
    }
    assert_eq!(w.save(w.bob, frozen).await.rev.get(), 2);
    assert_eq!(
        write!(w, w.agent, pages::save, change),
        Err(ErrorCode::StaleRevision)
    );
    assert_eq!(
        w.number("SELECT count(*) FROM proposals WHERE workspace_id=$1")
            .await,
        2
    );
    w.sql("UPDATE actors SET enabled=false WHERE workspace_id=$1")
        .await;
    assert_eq!(
        write!(w, w.ada, pages::save, draft("z", "Z", "")),
        Err(ErrorCode::Forbidden)
    );
    w.done().await;
}

#[tokio::test]
async fn superseding_splits_validity_and_time_travel_finds_both() {
    let w = World::new().await;
    let page = w.page(w.ada, "acme", "Acme", "").await;
    let (january, march) = (at("2026-01-01"), at("2026-03-01"));
    let mut first = fact(page.id, "Vertrag kostet 100 Euro", january);
    first.source = Some("Contract".into());
    first.quote = Some("Missing".into());
    assert_eq!(
        write!(w, w.ada, facts::record, first.clone()),
        Err(ErrorCode::InvalidInput)
    );
    first.quote = Some("Acme".into());
    let old = write!(w, w.ada, facts::record, first).unwrap();
    let next = FactRecordInput {
        kind: FactKind::Decision,
        supersedes: Some(versioned(&old)),
        ..fact(page.id, "Vertrag kostet 200 Euro", march)
    };
    let new = write!(w, w.ada, facts::record, next).unwrap();
    assert_eq!(
        (new.rev.get(), new.valid_from, new.valid_until),
        (1, march, None)
    );

    let list = async |as_of, history| {
        read!(w, w.bob, facts::list, listing(page.id, as_of, history)).unwrap()
    };
    let ids = |l: &List<Fact>| l.items.iter().map(|f| f.id).collect::<Vec<_>>();
    let tick = Duration::microseconds(1);
    for (as_of, expected) in [
        (None, vec![new.id]),
        (Some(march), vec![new.id]),
        (Some(march - tick), vec![old.id]),
        (Some(january), vec![old.id]),
        (Some(january - tick), vec![]),
    ] {
        let found = list(as_of, false).await;
        assert_eq!(
            (ids(&found), found.total_count as usize),
            (expected.clone(), expected.len())
        );
        let hits = SearchInput {
            as_of,
            kinds: Some(vec![EntityKind::Fact]),
            ..ask("Vertrag")
        };
        let hits = read!(w, w.bob, search::search, hits, None).unwrap().items;
        let expected: Vec<_> = expected.iter().map(|id| object("fact", *id)).collect();
        assert_eq!(sources(&hits), expected);
    }
    let all = list(None, true).await;
    assert_eq!(ids(&all), [new.id, old.id]);
    let closed = &all.items[1];
    assert_eq!(
        (closed.valid_until, closed.superseded_by, closed.rev.get()),
        (Some(march), Some(new.id), 2)
    );
    assert_eq!(closed.text, old.text);
    assert_eq!(closed.source.as_deref(), Some("Contract"));
    assert_eq!(closed.quote.as_deref(), Some("Acme"));
    assert_eq!(new.source.as_deref(), Some("Acme"));

    let mut paged = listing(page.id, None, true);
    paged.limit = Some(1);
    let first = read!(w, w.ada, facts::list, paged.clone()).unwrap();
    paged.cursor = first.cursor.clone();
    let second = read!(w, w.ada, facts::list, paged).unwrap();
    assert_eq!(
        (ids(&first), ids(&second), second.cursor),
        (vec![new.id], vec![old.id], None)
    );
    w.done().await;
}

#[tokio::test]
async fn invalid_successors_change_nothing() {
    let w = World::new().await;
    let page = w.page(w.ada, "a", "A", "").await;
    let other = w.page(w.ada, "b", "B", "").await;
    let bounded = FactRecordInput {
        valid_until: Some(at("2026-06-01")),
        ..fact(page.id, "bounded", at("2026-01-01"))
    };
    let old = write!(w, w.ada, facts::record, bounded).unwrap();
    let next = |page: Id, from: &str| FactRecordInput {
        supersedes: Some(versioned(&old)),
        ..fact(page, "next", at(from))
    };
    let stale = VersionedRef {
        rev: 7.into(),
        ..versioned(&old)
    };
    let missing = VersionedRef {
        r#ref: object("fact", Uuid::new_v4()),
        rev: 1.into(),
    };
    let from = at("2026-02-01");
    let near = Some(from + Duration::nanoseconds(10));
    for (input, error) in [
        (next(page.id, "2026-01-01"), ErrorCode::InvalidInput),
        (next(page.id, "2025-01-01"), ErrorCode::InvalidInput),
        (next(page.id, "2026-06-01"), ErrorCode::InvalidInput),
        (next(other.id, "2026-02-01"), ErrorCode::InvalidInput),
        (
            FactRecordInput {
                supersedes: Some(stale),
                ..next(page.id, "2026-02-01")
            },
            ErrorCode::StaleRevision,
        ),
        (
            FactRecordInput {
                supersedes: Some(missing),
                ..next(page.id, "2026-02-01")
            },
            ErrorCode::NotFound,
        ),
        (
            FactRecordInput {
                valid_until: Some(from),
                ..fact(page.id, "empty", from)
            },
            ErrorCode::InvalidInput,
        ),
        (
            FactRecordInput {
                valid_until: Some(at("2026-01-01")),
                ..fact(page.id, "inverted", from)
            },
            ErrorCode::InvalidInput,
        ),
        (
            FactRecordInput {
                valid_until: near,
                ..fact(page.id, "empty when stored", from)
            },
            ErrorCode::InvalidInput,
        ),
        (fact(page.id, "  ", from), ErrorCode::InvalidInput),
        (fact(Uuid::new_v4(), "nowhere", from), ErrorCode::NotFound),
        (
            FactRecordInput {
                id: old.id,
                ..fact(page.id, "same id", from)
            },
            ErrorCode::StaleRevision,
        ),
    ] {
        assert_eq!(write!(w, w.ada, facts::record, input), Err(error));
    }
    let all = read!(w, w.ada, facts::list, listing(page.id, None, true)).unwrap();
    assert_eq!(all.items, std::slice::from_ref(&old));

    // Two successors race for the same revision. Exactly one wins.
    let race = |text: &'static str| {
        let input = FactRecordInput {
            text: text.into(),
            ..next(page.id, "2026-02-01")
        };
        async { write!(w, w.ada, facts::record, input) }
    };
    let (left, right) = tokio::join!(race("left"), race("right"));
    assert_eq!([&left, &right].iter().filter(|r| r.is_ok()).count(), 1);
    assert!([left, right].contains(&Err(ErrorCode::StaleRevision)));
    let again = VersionedRef {
        rev: 2.into(),
        ..versioned(&old)
    };
    let again = FactRecordInput {
        supersedes: Some(again),
        ..fact(page.id, "again", at("2026-01-15"))
    };
    assert_eq!(
        write!(w, w.ada, facts::record, again),
        Err(ErrorCode::InvalidTransition)
    );
    assert_eq!(
        w.number("SELECT count(*) FROM memory_facts WHERE workspace_id=$1")
            .await,
        2
    );
    w.done().await;
}

#[tokio::test]
async fn search_keeps_revisions_without_a_current_document() {
    let w = World::new().await;
    let page = w.page(w.ada, "compass", "Navigation", "Norden").await;
    w.sql(&format!(
        "UPDATE pages SET rev=rev+1,markdown='Süden' WHERE workspace_id=$1 AND id='{}'",
        page.id
    ))
    .await;
    assert_eq!(sources(&w.find(w.bob, "Süden").await), [page_ref(&page)]);
    assert!(w.find(w.bob, "Norden").await.is_empty());
    w.done().await;
}

#[tokio::test]
async fn lexical_search_stems_german_and_recovers_typos() {
    let w = World::new().await;
    let bill = w
        .page(
            w.ada,
            "billing",
            "Abrechnung",
            "Die Rechnung der Telekom ist bezahlt.",
        )
        .await;
    let noise = w
        .page(
            w.ada,
            "garden",
            "Garten",
            "Tomaten und Gurken wachsen schnell.",
        )
        .await;
    let english = w
        .page(w.ada, "deploys", "Release", "We deployed the containers.")
        .await;
    assert_eq!(
        sources(&w.find(w.bob, "Rechnungen").await),
        [page_ref(&bill)]
    );
    assert_eq!(
        sources(&w.find(w.bob, "deploying container").await),
        [page_ref(&english)]
    );
    assert_eq!(sources(&w.find(w.bob, "Tomtaen").await), [page_ref(&noise)]);
    // Loose matches may follow, the intended page leads.
    assert_eq!(sources(&w.find(w.bob, "Telekmo").await)[0], page_ref(&bill));
    assert!(w.find(w.bob, "Xylophon").await.is_empty());
    assert!(w.find(w.bob, "  ").await.is_empty());
    let excluded = w.find(w.bob, "Telekom -bezahlt").await;
    assert!(!sources(&excluded).contains(&page_ref(&bill)));

    let hit = &w.find(w.bob, "Rechnungen").await[0];
    assert_eq!(
        (hit.title.as_str(), hit.source.rev, hit.at),
        ("Abrechnung", bill.rev, bill.updated_at)
    );
    assert!(hit.excerpt.contains("**Rechnung**"), "{}", hit.excerpt);
    // First in both lexical channels.
    assert_eq!(hit.rrf, 1.0 / 61.0 + 1.0 / 61.0);
    // Old text is no longer found after an edit.
    w.save(
        w.ada,
        PageSaveInput {
            markdown: "Nur Karotten.".into(),
            ..edit(&noise)
        },
    )
    .await;
    assert!(w.find(w.bob, "Tomaten").await.is_empty());
    w.done().await;
}

#[tokio::test]
async fn search_covers_every_visible_kind_with_filters_and_pages() {
    let w = World::new().await;
    let page = PageSaveInput {
        project: Some(w.project),
        ..draft("p", "Papagei", "bunt")
    };
    let page = w.save(w.ada, page).await;
    let fact = w.fact(page.id, "Papagei spricht", at("2026-01-01")).await;
    // Written without a refresh, as another module or an import might.
    let issue = w.issue(1, "Papagei füttern", "", "workspace", w.bob).await;
    let hidden = w.issue(2, "Papagei privat", "", "private", w.bob).await;
    let delegated = w
        .issue(3, "Papagei vom Agenten", "", "private", w.agent)
        .await;
    let comment = Uuid::new_v4();
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES ($1,'{comment}','{hidden}','{}','Papagei Kommentar')",
        w.bob
    ))
    .await;
    let kinds = async |actor, kinds: Vec<EntityKind>, project| {
        let input = SearchInput {
            kinds: Some(kinds),
            project,
            ..ask("Papagei")
        };
        let mut found = sources(&read!(w, actor, search::search, input, None).unwrap().items);
        found.sort();
        found
    };
    let sorted = |mut refs: Vec<Ref>| {
        refs.sort();
        refs
    };
    let shared = vec![
        page_ref(&page),
        object("fact", fact.id),
        object("issue", issue),
    ];
    let mut bobs = shared.clone();
    bobs.extend([object("issue", hidden), object("comment", comment)]);
    let mut adas = shared.clone();
    adas.push(object("issue", delegated));
    assert_eq!(kinds(w.bob, vec![], None).await, sorted(bobs));
    assert_eq!(kinds(w.ada, vec![], Some(w.project)).await, sorted(adas));
    assert_eq!(
        kinds(w.ada, vec![EntityKind::Page], None).await,
        [page_ref(&page)]
    );
    assert!(kinds(w.ada, vec![], Some(Uuid::new_v4())).await.is_empty());
    assert_eq!(
        sources(&w.find(w.ada, "Telfo").await),
        [object("project", w.project)]
    );
    let hits = w.find(w.ada, "spricht").await;
    assert_eq!(
        (hits[0].title.as_str(), &hits[0].source_ref),
        ("Papagei", &Some(page_ref(&page)))
    );

    let whole = w.find(w.ada, "Papagei").await;
    let (mut paged, mut input) = (
        Vec::new(),
        SearchInput {
            limit: Some(1),
            ..ask("Papagei")
        },
    );
    loop {
        let next = read!(w, w.ada, search::search, input.clone(), None).unwrap();
        assert_eq!(next.total_count as usize, whole.len());
        paged.extend(next.items);
        match next.cursor {
            Some(cursor) => input.cursor = Some(cursor),
            None => break,
        }
    }
    assert_eq!(paged, whole);
    let foreign = SearchInput {
        cursor: input.cursor,
        ..ask("other")
    };
    assert_eq!(
        read!(w, w.ada, search::search, foreign, None),
        Err(ErrorCode::CursorExpired)
    );

    // Another tenant shares nothing.
    let stranger = World::new().await;
    assert!(stranger.find(stranger.ada, "Papagei").await.is_empty());
    assert_eq!(
        read!(stranger, stranger.ada, pages::get, get(page_ref(&page))),
        Err(ErrorCode::NotFound)
    );
    stranger.done().await;
    w.done().await;
}

fn version(page: &Page, rev: Rev) -> PageGetInput {
    PageGetInput {
        r#ref: page_ref(page),
        version: Some(rev),
    }
}
fn past(page: &Page) -> PageHistoryInput {
    PageHistoryInput {
        page: page.id,
        limit: None,
        cursor: None,
    }
}
fn rescope(page: &Page, scope: Scope) -> PageSaveInput {
    PageSaveInput {
        scope,
        ..edit(page)
    }
}
#[tokio::test]
async fn publishing_a_page_publishes_nothing_recorded_in_private() {
    let w = World::new().await;
    let hub = w.page(w.ada, "hub", "Hub", "").await;
    let draft = PageSaveInput {
        purpose: Purpose::Procedure,
        ..private("secret-codename", "Secret title", "Geheimplan [[hub]]")
    };
    let first = w.save(w.ada, draft).await;
    let note = w.fact(first.id, "Quittung geheim", at("2026-01-01")).await;
    w.draw([&first, &hub, &first], "cites", Some(w.ada)).await;
    let clean = PageSaveInput {
        slug: "plan".into(),
        title: "Plan".into(),
        markdown: "Bereinigt [[hub]]".into(),
        ..rescope(&first, Scope::Workspace)
    };
    let shared = w.save(w.ada, clean).await;

    // Versions: neither by number nor in the history or its count.
    assert_eq!(
        read!(w, w.bob, pages::get, version(&first, first.rev)),
        Err(ErrorCode::NotFound)
    );
    let history = read!(w, w.bob, pages::history, past(&first)).unwrap();
    assert_eq!((history.total_count, history.items.len()), (1, 1));
    assert_eq!(history.items[0].slug, "plan");
    // The old name looks like any unknown one, also when shared text uses it.
    for slug in ["secret-codename", "never-used"] {
        assert_eq!(
            read!(w, w.bob, pages::get, get(wiki(slug))),
            Err(ErrorCode::NotFound)
        );
    }
    let mention = w.page(w.bob, "mention", "M", "[[secret-codename]]").await;
    assert!(mention.links.is_empty());
    // Facts: list and search.
    let facts = read!(w, w.bob, facts::list, listing(first.id, None, true)).unwrap();
    assert_eq!((facts.total_count, facts.items.len()), (0, 0));
    assert!(w.find(w.bob, "Quittung").await.is_empty());
    // Edges: the link in the published text, not the relation recorded before.
    let around = async |actor: Id, page: &Page| {
        let found = w.edges(actor, &page_ref(page)).await;
        found.into_iter().map(|e| e.0).collect::<Vec<_>>()
    };
    assert_eq!(around(w.bob, &hub).await, ["wikilink"]);
    assert_eq!(around(w.bob, &mention).await, [""; 0]);

    // The owner keeps all of it.
    let old = read!(w, w.ada, pages::get, version(&first, first.rev)).unwrap();
    assert_eq!(old.markdown, "Geheimplan [[hub]]");
    assert_eq!(
        read!(w, w.ada, pages::history, past(&first))
            .unwrap()
            .total_count,
        2
    );
    let by_old_name = read!(w, w.ada, pages::get, get(wiki("secret-codename"))).unwrap();
    assert_eq!(by_old_name.id, first.id);
    assert_eq!(by_old_name.backlinks, [page_ref(&mention)]);
    assert_eq!(w.find(w.ada, "Quittung").await.len(), 1);
    assert_eq!(around(w.ada, &hub).await, ["cites", "wikilink"]);
    assert_eq!(around(w.ada, &mention).await, ["wikilink"]);

    // Sharing a fact takes a new record.
    let again = FactRecordInput {
        supersedes: Some(versioned(&note)),
        ..fact(first.id, "Quittung offen", at("2026-02-01"))
    };
    write!(w, w.ada, facts::record, again).unwrap();
    let facts = read!(w, w.bob, facts::list, listing(first.id, None, true)).unwrap();
    assert_eq!(
        (facts.total_count, facts.items[0].text.as_str()),
        (1, "Quittung offen")
    );

    // What was shared once comes back when a private phase ends, the phase itself does not.
    let closed = w.save(w.ada, rescope(&shared, Scope::Private)).await;
    let renamed = PageSaveInput {
        slug: "inner".into(),
        ..edit(&closed)
    };
    let closed = w.save(w.ada, renamed).await;
    assert_eq!(
        read!(w, w.bob, pages::get, get(wiki("plan"))),
        Err(ErrorCode::NotFound)
    );
    let open = PageSaveInput {
        slug: "plan-2".into(),
        ..rescope(&closed, Scope::Workspace)
    };
    let open = w.save(w.ada, open).await;
    let history = read!(w, w.bob, pages::history, past(&first)).unwrap();
    let revs: Vec<_> = history.items.iter().map(|v| v.rev).collect();
    assert_eq!(revs, [open.rev, shared.rev]);
    assert_eq!(
        read!(w, w.bob, pages::get, get(wiki("plan"))).unwrap().id,
        first.id
    );
    assert_eq!(
        read!(w, w.bob, pages::get, get(wiki("inner"))),
        Err(ErrorCode::NotFound)
    );
    w.done().await;
}

#[tokio::test]
async fn sources_are_stored_by_id_and_hide_what_they_support() {
    let w = World::new().await;
    let page = w.page(w.ada, "page", "Page", "").await;
    let source = w.page(w.ada, "source", "Source", "Beleg").await;
    let plain = source.id.simple().to_string();
    for (i, name) in [source.id.to_string(), plain.clone(), "source".into()]
        .iter()
        .enumerate()
    {
        let input = FactRecordInput {
            source_ref: wiki(name),
            ..fact(page.id, &format!("Kolibri {i}"), at("2026-01-01"))
        };
        let stored = write!(w, w.ada, facts::record, input).unwrap();
        assert_eq!(stored.source_ref, page_ref(&source));
    }
    let issue = w.issue(7, "Fall", "", "workspace", w.ada).await;
    let numbered = FactRecordInput {
        source_ref: "Z-7".parse().unwrap(),
        ..fact(page.id, "Kolibri im Fall", at("2026-01-01"))
    };
    let numbered = write!(w, w.ada, facts::record, numbered).unwrap();
    assert_eq!(numbered.source_ref, object("issue", issue));
    let cited = PageSaveInput {
        evidence: Some(proof(wiki(&plain), Some("Beleg"))),
        ..edit(&page)
    };
    w.save(w.ada, cited).await;
    let history = async |actor: Id| {
        let mut found = read!(w, actor, pages::history, past(&page)).unwrap().items;
        found.remove(0).evidence
    };
    assert_eq!(
        history(w.bob).await,
        Some(proof(page_ref(&source), Some("Beleg")))
    );
    assert_eq!(
        w.number("SELECT count(*) FROM memory_facts WHERE workspace_id=$1 AND source_ref ~ '^(page|issue):'")
            .await,
        4
    );

    w.save(w.ada, rescope(&source, Scope::Private)).await;
    w.sql("UPDATE issues SET scope='private' WHERE workspace_id=$1")
        .await;
    let facts = read!(w, w.bob, facts::list, listing(page.id, None, true)).unwrap();
    assert_eq!(facts.total_count, 0);
    assert!(w.find(w.bob, "Kolibri").await.is_empty());
    assert_eq!(history(w.bob).await, None);
    w.done().await;
}

#[tokio::test]
async fn an_agent_reads_private_records_only_over_a_granted_connection() {
    let w = World::new().await;
    let hidden = w.save(w.ada, private("hidden", "Geheim", "Zugvogel")).await;
    let open = w.page(w.ada, "open", "Open", "[[hidden]]").await;
    w.fact(hidden.id, "Zugvogel zieht", at("2026-01-01")).await;
    w.issue(1, "Zugvogel von Ada", "", "private", w.ada).await;
    let own = w
        .issue(2, "Zugvogel vom Agenten", "", "private", w.agent)
        .await;
    let comment = Uuid::new_v4();
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES ($1,'{comment}','{own}','{}','Zugvogel Kommentar')",
        w.agent
    ))
    .await;
    let bobs = Uuid::new_v4();
    w.sql(&format!(
        "INSERT INTO actors(workspace_id,id,name,handle,kind,owner_id) VALUES ($1,'{bobs}','Bob Agent','bob-agent','agent','{}')",
        w.bob
    ))
    .await;
    let granted = w.connect(w.agent, "'private'").await;
    let plain = w.connect(w.agent, "'sync'").await;
    let foreign = w.connect(bobs, "'private'").await;
    let gone = w.connect(w.agent, "'private'").await;
    w.sql(&format!(
        "UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND id='{}'",
        gone.1
    ))
    .await;

    let find = async |caller: (Id, Id)| {
        read!(w, caller, search::search, ask("Zugvogel"), None)
            .unwrap()
            .items
            .len()
    };
    // Ada's page, its fact, both issues and the comment.
    assert_eq!(find((w.ada, Uuid::nil())).await, 5);
    assert_eq!(find(granted).await, 5);
    assert_eq!(
        read!(w, granted, pages::get, get(wiki("hidden")))
            .unwrap()
            .id,
        hidden.id
    );
    assert_eq!(
        read!(w, granted, pages::get, get(wiki("open")))
            .unwrap()
            .links,
        [page_ref(&hidden)]
    );
    // No grant, another owner, a revoked connection, someone else's connection.
    for caller in [plain, foreign, gone, (bobs, granted.1), (w.bob, granted.1)] {
        assert_eq!(find(caller).await, 0);
        assert_eq!(
            read!(w, caller, pages::get, get(wiki("hidden"))),
            Err(ErrorCode::NotFound)
        );
    }
    // The grant is for reading. The owner decides what changes and what is shared.
    for scope in [Scope::Private, Scope::Workspace] {
        let input = PageSaveInput {
            evidence: Some(proof(page_ref(&open), None)),
            ..rescope(&hidden, scope)
        };
        assert_eq!(
            write!(w, granted, pages::save, input),
            Err(ErrorCode::Forbidden)
        );
    }
    assert_eq!(
        write!(
            w,
            granted,
            facts::record,
            fact(hidden.id, "x", at("2026-01-01"))
        ),
        Err(ErrorCode::Forbidden)
    );
    w.sql(&format!(
        "UPDATE actors SET enabled=false WHERE workspace_id=$1 AND id='{}'",
        w.ada
    ))
    .await;
    assert_eq!(find(granted).await, 0);
    w.done().await;
}

#[tokio::test]
async fn a_hidden_successor_is_not_named() {
    let w = World::new().await;
    let page = w.page(w.ada, "page", "Page", "").await;
    let source = w.page(w.ada, "source", "Source", "").await;
    let old = w.fact(page.id, "alt", at("2026-01-01")).await;
    let next = FactRecordInput {
        source_ref: page_ref(&source),
        supersedes: Some(versioned(&old)),
        ..fact(page.id, "neu", at("2026-03-01"))
    };
    let next = write!(w, w.ada, facts::record, next).unwrap();
    let last = async |actor: Id| {
        let mut all = read!(w, actor, facts::list, listing(page.id, None, true)).unwrap();
        all.items.pop().unwrap()
    };
    assert_eq!(last(w.bob).await.superseded_by, Some(next.id));
    w.save(w.ada, rescope(&source, Scope::Private)).await;
    let seen = last(w.bob).await;
    assert_eq!(
        (seen.id, seen.superseded_by, seen.valid_until),
        (old.id, None, Some(at("2026-03-01")))
    );
    assert_eq!(last(w.ada).await.superseded_by, Some(next.id));
    // The recorded end still filters.
    let now = read!(w, w.bob, facts::list, listing(page.id, None, false)).unwrap();
    assert_eq!(now.total_count, 0);
    w.done().await;
}

#[tokio::test]
async fn creates_do_not_probe_private_names_or_facts() {
    let w = World::new().await;
    let mine = w.save(w.ada, private("codename", "Ada", "eins")).await;
    let linking = w.page(w.bob, "linking", "L", "[[codename]]").await;
    assert_eq!(
        read!(w, w.ada, pages::get, get(wiki("codename")))
            .unwrap()
            .backlinks,
        [page_ref(&linking)]
    );
    // Bob takes the same name, privately and for everyone, as if it were free.
    let bobs = w.save(w.bob, private("codename", "Bob", "")).await;
    assert_eq!(
        read!(w, w.bob, pages::get, get(wiki("codename")))
            .unwrap()
            .id,
        bobs.id
    );
    assert_eq!(
        read!(w, w.ada, pages::get, get(wiki("codename")))
            .unwrap()
            .id,
        mine.id
    );
    let shared = w.save(w.bob, rescope(&bobs, Scope::Workspace)).await;
    // Now the shared page has the name, for people and for text that uses it.
    for actor in [w.ada, w.bob, w.agent] {
        let found = read!(w, actor, pages::get, get(wiki("codename"))).unwrap();
        assert_eq!(
            (found.id, found.backlinks),
            (shared.id, vec![page_ref(&linking)])
        );
    }
    let own = read!(w, w.ada, pages::get, get(page_ref(&mine))).unwrap();
    assert!(own.backlinks.is_empty());
    // Ada can go on in private. Her page needs another name to be shared.
    let mine = w
        .save(
            w.ada,
            PageSaveInput {
                markdown: "zwei".into(),
                ..edit(&mine)
            },
        )
        .await;
    assert_eq!(
        write!(w, w.ada, pages::save, rescope(&mine, Scope::Workspace)),
        Err(ErrorCode::InvalidInput)
    );
    assert_eq!(
        write!(w, w.ada, pages::save, private("codename", "Second", "")),
        Err(ErrorCode::InvalidInput)
    );
    let named = PageSaveInput {
        slug: "other".into(),
        ..rescope(&mine, Scope::Workspace)
    };
    w.save(w.ada, named).await;
    // Among one's own pages a name is still used once.
    w.save(w.ada, private("twice", "One", "")).await;
    assert_eq!(
        write!(w, w.ada, pages::save, private("twice", "Two", "")),
        Err(ErrorCode::InvalidInput)
    );

    // A fact id someone else uses in private is no obstacle either.
    let vault = w.save(w.ada, private("vault", "Vault", "")).await;
    let secret = w.fact(vault.id, "geheim", at("2026-01-01")).await;
    let clash = FactRecordInput {
        id: secret.id,
        ..fact(shared.id, "probe", at("2026-01-01"))
    };
    assert!(write!(w, w.bob, facts::record, clash.clone()).is_ok());
    assert_eq!(
        write!(w, w.ada, facts::record, clash),
        Err(ErrorCode::StaleRevision)
    );
    w.done().await;
}

#[tokio::test]
async fn cursors_end_with_their_connection_and_access_epoch() {
    let w = World::new().await;
    let hub = w.page(w.ada, "hub", "Hub", "Papagei").await;
    let hub = w.save(w.ada, edit(&hub)).await;
    for i in 0..2 {
        w.page(w.ada, &format!("p{i}"), "P", "Papagei [[hub]]")
            .await;
        w.fact(hub.id, "bunt", at("2026-01-01")).await;
    }
    let laptop = w.connect(w.bob, "").await;
    let phone = w.connect(w.bob, "").await;
    let paged = async |caller: (Id, Id), cursors: [Option<String>; 3]| {
        let [a, b, c] = cursors;
        let history = PageHistoryInput {
            limit: Some(1),
            cursor: a,
            ..past(&hub)
        };
        let facts = FactListInput {
            limit: Some(1),
            cursor: b,
            ..listing(hub.id, None, true)
        };
        let search = SearchInput {
            limit: Some(1),
            cursor: c,
            ..ask("Papagei")
        };
        [
            read!(w, caller, pages::history, history).map(|l| l.cursor),
            read!(w, caller, facts::list, facts).map(|l| l.cursor),
            read!(w, caller, search::search, search, None).map(|l| l.cursor),
        ]
    };
    let cursors = paged(laptop, [const { None }; 3]).await.map(Result::unwrap);
    assert!(cursors.iter().all(Option::is_some));
    let expired = [const { Err(ErrorCode::CursorExpired) }; 3];
    assert!(
        paged(laptop, cursors.clone())
            .await
            .iter()
            .all(Result::is_ok)
    );
    assert_eq!(paged(phone, cursors.clone()).await, expired);
    w.sql("UPDATE workspaces SET access_epoch=access_epoch+1 WHERE id=$1")
        .await;
    assert_eq!(paged(laptop, cursors).await, expired);
    w.done().await;
}

#[tokio::test]
async fn code_after_escapes_and_tabs_makes_no_edges() {
    let w = World::new().await;
    let coded = w.page(w.ada, "coded", "Coded", "").await;
    let real = w.page(w.ada, "real", "Real", "").await;
    for (i, markdown) in [
        "\\``[[coded]]` and [[real]]",
        "-\t~~~\n\t[[coded]]\n\t~~~\n\n[[real]]",
        "1.\t```\n\t[[coded]]\n\t```\n\n[[real]]",
    ]
    .iter()
    .enumerate()
    {
        let page = w.page(w.ada, &format!("s{i}"), "S", markdown).await;
        assert_eq!(page.links, [page_ref(&real)]);
        let edges = w.edges(w.bob, &page_ref(&page)).await;
        assert_eq!((edges.len(), &edges[0].2), (1, &page_ref(&real)));
    }
    let coded = read!(w, w.ada, pages::get, get(page_ref(&coded))).unwrap();
    assert!(coded.backlinks.is_empty());
    w.done().await;
}

#[tokio::test]
async fn links_follow_names_that_appear_move_and_change() {
    let w = World::new().await;
    let refresh = async |kind, id| {
        let mut tx = w.begin(w.ada, false).await;
        index::refresh(&mut tx, w.workspace, kind, id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    let issue = w
        .issue(1, "I", "[[later]] [[telfo:later]]", "workspace", w.ada)
        .await;
    let comment = Uuid::new_v4();
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES ($1,'{comment}','{issue}','{}','[[telfo:later]] [[project:telfo]]')",
        w.ada
    ))
    .await;
    refresh(EntityKind::Issue, issue).await;
    refresh(EntityKind::Comment, comment).await;
    let page = w.page(w.ada, "qualified", "Q", "[[telfo:later]]").await;
    let backlinks = async |r: Ref| {
        let edges = w.edges(w.bob, &r).await.into_iter();
        let mut found: Vec<_> = edges.filter(|e| e.2 == r).map(|e| e.1).collect();
        found.sort();
        found
    };
    let mut everyone = vec![
        object("issue", issue),
        object("comment", comment),
        page_ref(&page),
    ];
    everyone.sort();

    // Created outside the project, then moved in, then out again.
    let later = w.page(w.ada, "later", "Later", "").await;
    assert_eq!(backlinks(page_ref(&later)).await, [object("issue", issue)]);
    let inside = PageSaveInput {
        project: Some(w.project),
        ..edit(&later)
    };
    let later = w.save(w.ada, inside).await;
    assert_eq!(backlinks(page_ref(&later)).await, everyone);
    let outside = PageSaveInput {
        project: None,
        ..edit(&later)
    };
    let later = w.save(w.ada, outside).await;
    assert_eq!(backlinks(page_ref(&later)).await, [object("issue", issue)]);

    // A renamed project takes its qualified links away and gives them back.
    let inside = PageSaveInput {
        project: Some(w.project),
        ..edit(&later)
    };
    let later = w.save(w.ada, inside).await;
    let project = object("project", w.project);
    refresh(EntityKind::Project, w.project).await;
    assert_eq!(
        backlinks(project.clone()).await,
        [object("comment", comment)]
    );
    for (slug, linked) in [("renamed", false), ("telfo", true)] {
        w.sql(&format!(
            "UPDATE projects SET slug='{slug}',rev=rev+1 WHERE workspace_id=$1"
        ))
        .await;
        refresh(EntityKind::Project, w.project).await;
        assert_eq!(backlinks(project.clone()).await.len(), usize::from(linked));
        assert_eq!(
            backlinks(page_ref(&later)).await.len(),
            if linked { 3 } else { 1 }
        );
    }
    w.done().await;
}

#[tokio::test]
async fn backlinks_date_a_source_by_its_revision() {
    let w = World::new().await;
    w.page(w.ada, "hub", "Hub", "").await;
    let old = w.issue(1, "Old", "[[hub]]", "workspace", w.ada).await;
    let new = w.issue(2, "New", "[[hub]]", "workspace", w.ada).await;
    w.sql("UPDATE issues SET updated_at='2026-01-01'::timestamptz+number*interval '1 day' WHERE workspace_id=$1")
        .await;
    // The older issue is recorded last.
    for issue in [new, old] {
        let mut tx = w.begin(w.ada, false).await;
        index::refresh(&mut tx, w.workspace, EntityKind::Issue, issue)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let order = async || {
        read!(w, w.bob, pages::get, get(wiki("hub")))
            .unwrap()
            .backlinks
    };
    assert_eq!(order().await, [object("issue", new), object("issue", old)]);
    // Same support and time: the id decides, whatever the kinds are.
    w.sql("UPDATE memory_edges SET source_at='2026-01-01' WHERE workspace_id=$1")
        .await;
    let page = w.page(w.ada, "linking", "L", "[[hub]]").await;
    w.sql("UPDATE memory_edges SET source_at='2026-01-01' WHERE workspace_id=$1")
        .await;
    let mut ids = [old, new, page.id];
    ids.sort();
    let found: Vec<_> = order()
        .await
        .into_iter()
        .map(|r| match r {
            Ref::Object { id, .. } => id,
            _ => panic!("not canonical"),
        })
        .collect();
    assert_eq!(found, ids);
    w.done().await;
}

/// A database of its own, because the shared one is already migrated. Returns a pool for
/// it, one to drop it with, and its name.
async fn scratch() -> (PgPool, PgPool, String) {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
    let admin = PgPool::connect(&url).await.unwrap();
    let name = format!("zack_memory_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&admin)
        .await
        .unwrap();
    let options: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
    let pool = PgPool::connect_with(options.database(&name)).await.unwrap();
    (pool, admin, name)
}
async fn drop_scratch(pool: PgPool, admin: PgPool, name: String) {
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&admin)
        .await
        .unwrap();
}
/// Tables and how many of them force row security.
async fn tables(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(*),count(*) FILTER (WHERE relrowsecurity AND relforcerowsecurity) FROM pg_class
         WHERE relnamespace='public'::regnamespace AND relkind='r' AND relname<>'_sqlx_migrations'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn migration_gives_existing_rows_the_audience_of_their_page() {
    let (pool, admin, name) = scratch().await;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let run = async |sql: &str| sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    for file in &files[..5] {
        run(&std::fs::read_to_string(file).unwrap()).await;
    }
    let [ws, ada, open, closed, issue, a, b, c, e_open, e_closed] =
        std::array::from_fn(|_| Uuid::new_v4());
    let plain = open.simple();
    run(&format!(
        "INSERT INTO workspaces(id,slug) VALUES ('{ws}','w');
         INSERT INTO actors(workspace_id,id,name,handle,kind) VALUES ('{ws}','{ada}','Ada','ada','human');
         INSERT INTO issues(workspace_id,id,number,title,body,scope,creator_id) VALUES ('{ws}','{issue}',7,'I','','workspace','{ada}');
         INSERT INTO pages(workspace_id,id,slug,title,markdown,purpose,scope,owner_id,author_id) VALUES
            ('{ws}','{open}','open','O','','knowledge','workspace','{ada}','{ada}'),
            ('{ws}','{closed}','closed','C','','knowledge','private','{ada}','{ada}');
         INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id,evidence) VALUES
            ('{ws}','{open}',1,'O','open','','{ada}','{{\"note\":\"n\",\"source_ref\":\"Z-7\"}}'),
            ('{ws}','{closed}',1,'C','closed','','{ada}','{{\"note\":\"n\",\"source_ref\":\"wiki:{open}\"}}');
         INSERT INTO memory_facts(workspace_id,id,page_id,author_id,text,kind,source_ref,valid_from) VALUES
            ('{ws}','{a}','{open}','{ada}','a','fact','wiki:{plain}',now()),
            ('{ws}','{b}','{open}','{ada}','b','fact','wiki:lost',now()),
            ('{ws}','{c}','{closed}','{ada}','c','fact','wiki:open',now());
         INSERT INTO memory_entities(workspace_id,id,kind,object_id,display_name,canonical_ref) VALUES
            ('{ws}','{e_open}','page','{open}','O','page:{open}'),('{ws}','{e_closed}','page','{closed}','C','page:{closed}');
         INSERT INTO memory_edges(workspace_id,from_id,to_id,predicate,source_ref,source_rev) VALUES
            ('{ws}','{e_open}','{e_closed}','about','page:{open}',1),
            ('{ws}','{e_closed}','{e_open}','wikilink','page:{closed}',1);"
    ))
    .await;
    let hardening = std::fs::read_to_string(&files[5]).unwrap();
    let rows = "SELECT v FROM (
        SELECT 1 AS n,slug AS k,concat_ws(' ',slug,scope,evidence->>'source_ref') AS v FROM page_versions
        UNION ALL SELECT 2,slug,concat_ws(' ',slug,scope) FROM page_aliases WHERE slug<>'public'
        UNION ALL SELECT 3,text,concat_ws(' ',text,scope,source_ref) FROM memory_facts
        UNION ALL SELECT 4,predicate,concat_ws(' ',predicate,scope,owner_id IS NOT NULL) FROM memory_edges
     ) x ORDER BY n,k";
    let expected = [
        format!("closed private page:{open}"),
        format!("open workspace issue:{issue}"),
        "closed private".into(),
        "open workspace".into(),
        format!("a workspace page:{open}"),
        "b private wiki:lost".into(),
        format!("c private page:{open}"),
        "about private t".into(),
        "wikilink workspace f".into(),
    ];
    run(&hardening).await;
    let found: Vec<String> = sqlx::query_scalar(rows).fetch_all(&pool).await.unwrap();
    assert_eq!(found, expected);
    // A repeated run after the page was shared does not reach back.
    run("UPDATE pages SET scope='workspace',slug='public',rev=rev+1 WHERE slug='closed'").await;
    run(&hardening).await;
    let found: Vec<String> = sqlx::query_scalar(rows).fetch_all(&pool).await.unwrap();
    assert_eq!(found, expected);
    // Without a record of when 0006 ran, 0008 still keeps what is current and proven.
    for file in [&files[6], &files[7], &files[7]] {
        run(&std::fs::read_to_string(file).unwrap()).await;
        let found: Vec<String> = sqlx::query_scalar(rows).fetch_all(&pool).await.unwrap();
        assert_eq!(found, expected);
    }
    assert_eq!(tables(&pool).await, (43, 43));
    drop_scratch(pool, admin, name).await;
}

#[tokio::test]
async fn migration_holds_back_history_whose_audience_was_guessed() {
    let (pool, admin, name) = scratch().await;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let all = sqlx::migrate::Migrator::new(directory.clone())
        .await
        .unwrap();
    let migrate = async |last: i64| {
        let mut some = sqlx::migrate::Migrator::DEFAULT;
        some.migrations = all.iter().filter(|m| m.version <= last).cloned().collect();
        some.run(&pool).await.unwrap();
    };
    migrate(5).await;
    let w = World::seed(pool.clone()).await;
    let (ada, bob) = (w.ada, w.bob);
    // Rows as the first schema stored them: a page, its version and its graph node.
    let old = async |id: Id, owner: Id, slug: &str, scope: &str, rev: i64, markdown: &str| {
        if rev == 1 {
            w.sql(&format!(
                "INSERT INTO pages(workspace_id,id,slug,title,markdown,purpose,scope,owner_id,author_id)
                 VALUES ($1,'{id}','{slug}','T','{markdown}','knowledge','{scope}','{owner}','{owner}')"
            ))
            .await;
            w.sql(&format!(
                "INSERT INTO memory_entities(workspace_id,id,kind,object_id,display_name,canonical_ref)
                 VALUES ($1,'{id}','page','{id}','T','page:{id}')"
            ))
            .await;
        } else {
            w.sql(&format!(
                "UPDATE pages SET slug='{slug}',scope='{scope}',markdown='{markdown}',rev={rev},updated_at=now()
                 WHERE workspace_id=$1 AND id='{id}'"
            ))
            .await;
        }
        w.sql(&format!(
            "INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id)
             VALUES ($1,'{id}',{rev},'T','{slug}','{markdown}','{owner}')"
        ))
        .await;
    };
    let old_fact = async |page: Id, text: &str| {
        w.sql(&format!(
            "INSERT INTO memory_facts(workspace_id,page_id,author_id,text,kind,source_ref,valid_from)
             VALUES ($1,'{page}','{ada}','{text}','fact','page:{page}','2026-01-01')"
        ))
        .await;
    };
    let old_edge = async |from: Id, to: Id, predicate: &str| {
        w.sql(&format!(
            "INSERT INTO memory_edges(workspace_id,from_id,to_id,predicate,source_ref,source_rev)
             VALUES ($1,'{from}','{to}','{predicate}','page:{from}',1)"
        ))
        .await;
    };
    let [plan, hub, bobs, by_old, by_new] = std::array::from_fn(|_| Uuid::new_v4());
    old(hub, ada, "hub", "workspace", 1, "").await;
    old(plan, ada, "secret-codename", "private", 1, "Geheimplan").await;
    old(bobs, bob, "bobs-secret", "private", 1, "").await;
    old_fact(plan, "Quittung geheim").await;
    old_edge(plan, hub, "before").await;
    old_edge(plan, bobs, "between").await;
    old(plan, ada, "plan", "workspace", 2, "Bereinigt").await;
    old(bobs, bob, "bobs", "workspace", 2, "").await;
    old_fact(plan, "Quittung offen").await;
    old_edge(plan, hub, "since").await;
    old(by_old, bob, "by-old", "workspace", 1, "[[secret-codename]]").await;
    old(by_new, bob, "by-new", "workspace", 1, "[[plan]]").await;
    old_edge(by_old, plan, "wikilink").await;
    old_edge(by_new, plan, "wikilink").await;
    migrate(7).await;
    // The code of today also reads contacts. Their tables touch nothing that is tested here.
    let contacts = std::fs::read_to_string(directory.join("0015_contacts.sql")).unwrap();
    sqlx::raw_sql(&contacts).execute(&pool).await.unwrap();
    // The same for hours, whose own step needs the ones before it.
    sqlx::raw_sql(
        "CREATE TABLE time_entries(workspace_id uuid,id uuid,person_id uuid,author_id uuid,archived_at timestamptz);
         CREATE TABLE time_projects(workspace_id uuid,id uuid);
         CREATE TABLE time_locks(workspace_id uuid,id uuid,person_id uuid,archived_at timestamptz);
         DO $$ BEGIN IF EXISTS (SELECT FROM pg_roles WHERE rolname='zack_runtime') THEN
             GRANT SELECT ON time_entries,time_projects,time_locks TO zack_runtime;
         END IF; END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Today's reader also needs these indexes and nullable columns.
    // The pre-0008 audience must still come from 0007.
    for file in [
        "0020_link_mentions.sql",
        "0021_search_candidates.sql",
        "0022_search_backfill.sql",
        "0101_contact_details.sql",
        "0102_customers.sql",
        "0103_customer_search.sql",
        "0122_page_review.sql",
    ] {
        sqlx::raw_sql(&std::fs::read_to_string(directory.join(file)).unwrap())
            .execute(&pool)
            .await
            .unwrap();
    }

    let rev = |n: i64| PageGetInput {
        r#ref: object("page", plan),
        version: Some(Rev::new(n).unwrap()),
    };
    let history = |page: Id| PageHistoryInput {
        page,
        limit: None,
        cursor: None,
    };
    let seen = async |actor: Id| {
        let facts = read!(w, actor, facts::list, listing(plan, None, true)).unwrap();
        let mut texts: Vec<_> = facts.items.into_iter().map(|f| f.text).collect();
        let edges = w.edges(actor, &object("page", plan)).await;
        texts.extend(edges.into_iter().map(|e| match e.0.as_str() {
            "wikilink" => format!("wikilink {}", e.1),
            other => other.to_owned(),
        }));
        texts.sort();
        texts
    };
    let sorted = |mut texts: Vec<String>| {
        texts.sort();
        texts
    };
    let (via_old, via_new) = (
        format!("wikilink page:{by_old}"),
        format!("wikilink page:{by_new}"),
    );
    // This is the leak: 0006 opened what was written in private.
    assert_eq!(
        read!(w, bob, pages::get, rev(1)).unwrap().markdown,
        "Geheimplan"
    );
    assert!(read!(w, bob, pages::get, get(wiki("secret-codename"))).is_ok());
    assert_eq!(seen(bob).await.len(), 7);
    // Written after 0006 with an exact audience, although not current any more.
    let guide = w.page(ada, "guide", "Guide", "eins").await;
    let guide_fact = w.fact(guide.id, "Von allen lesbar", at("2026-01-01")).await;
    let renamed = PageSaveInput {
        slug: "handbook".into(),
        markdown: "zwei".into(),
        ..edit(&guide)
    };
    let guide = w.save(ada, renamed).await;
    let epoch = "SELECT access_epoch FROM workspaces WHERE id=$1";
    let before = w.number(epoch).await;
    migrate(8).await;

    let holds = async || {
        // The published version, its name and everything recorded since stay.
        let now = read!(w, bob, pages::get, get(wiki("plan"))).unwrap();
        assert_eq!((now.id, now.markdown.as_str()), (plan, "Bereinigt"));
        let published = read!(w, bob, pages::get, rev(2)).unwrap();
        assert_eq!(published.markdown, now.markdown);
        assert_eq!(
            seen(bob).await,
            sorted(vec![
                "Quittung offen".into(),
                "since".into(),
                via_new.clone()
            ])
        );
        // Everything older is gone for others and still there for the owner.
        assert_eq!(read!(w, bob, pages::get, rev(1)), Err(ErrorCode::NotFound));
        assert_eq!(
            read!(w, bob, pages::get, get(wiki("secret-codename"))),
            Err(ErrorCode::NotFound)
        );
        let past = read!(w, bob, pages::history, history(plan)).unwrap();
        assert_eq!((past.total_count, past.items.len()), (1, 1));
        assert!(w.find(bob, "geheim").await.is_empty());
        assert_eq!(
            read!(w, ada, pages::get, rev(1)).unwrap().markdown,
            "Geheimplan"
        );
        assert_eq!(
            read!(w, ada, pages::get, get(wiki("secret-codename")))
                .unwrap()
                .id,
            plan
        );
        // "between" joins pages of two people. Neither learns what the other recorded.
        assert_eq!(
            seen(ada).await,
            sorted(vec![
                "Quittung geheim".into(),
                "Quittung offen".into(),
                "before".into(),
                "since".into(),
                via_old.clone(),
                via_new.clone(),
            ])
        );
        // What 0006 recorded itself is left alone.
        let past = read!(w, bob, pages::history, history(guide.id)).unwrap();
        assert_eq!(past.total_count, 2);
        assert_eq!(
            read!(w, bob, pages::get, get(wiki("guide"))).unwrap().id,
            guide.id
        );
        let facts = read!(w, bob, facts::list, listing(guide.id, None, true)).unwrap();
        assert_eq!(facts.items[0].id, guide_fact.id);
    };
    holds().await;
    assert_eq!(w.number(epoch).await, before + 1);
    let held = "SELECT (SELECT count(*) FROM page_versions WHERE workspace_id=$1 AND NOT audience_verified)*1000
        +(SELECT count(*) FROM page_aliases WHERE workspace_id=$1 AND NOT audience_verified)*100
        +(SELECT count(*) FROM memory_facts WHERE workspace_id=$1 AND NOT audience_verified)*10
        +(SELECT count(*) FROM memory_edges WHERE workspace_id=$1 AND NOT audience_verified)";
    // Versions and names of `plan` and `bobs`, a fact, and three relations.
    assert_eq!(w.number(held).await, 2213);

    // New rows are verified, and a second run does not touch them once they are history.
    let page = w.page(ada, "fresh", "Fresh", "eins").await;
    let renamed = PageSaveInput {
        slug: "fresh-2".into(),
        ..edit(&page)
    };
    w.save(ada, renamed).await;
    w.fact(page.id, "Neu", at("2026-01-01")).await;
    let sql = std::fs::read_to_string(directory.join("0008_sol_hardening.sql")).unwrap();
    sqlx::raw_sql(&sql).execute(&pool).await.unwrap();
    holds().await;
    assert_eq!(w.number(held).await, 2213);
    assert_eq!(w.number(epoch).await, before + 1);
    assert!(read!(w, bob, pages::get, get(wiki("fresh"))).is_ok());
    assert_eq!(
        read!(w, bob, pages::history, history(page.id))
            .unwrap()
            .total_count,
        2
    );
    // The three that stand in for the hours have no rule of their own.
    assert_eq!(tables(&pool).await, (57, 54));

    // The owner can still publish the old name on purpose.
    let current = read!(w, ada, pages::get, get(object("page", plan))).unwrap();
    let named = PageSaveInput {
        slug: "secret-codename".into(),
        ..edit(&current)
    };
    w.save(ada, named).await;
    assert_eq!(
        read!(w, bob, pages::get, get(wiki("secret-codename")))
            .unwrap()
            .id,
        plan
    );
    assert_eq!(w.number(held).await % 1000 / 100, 1);
    drop(w);
    drop_scratch(pool, admin, name).await;
}

#[tokio::test]
async fn a_hidden_fact_id_is_no_obstacle_and_stays_untouched() {
    let w = World::new().await;
    let shared = w.page(w.bob, "shared", "Shared", "").await;
    let vault = w.save(w.ada, private("vault", "Vault", "")).await;
    let secret = w.fact(vault.id, "geheim", at("2026-01-01")).await;
    let stored = format!(
        "SELECT jsonb_build_array(to_jsonb(f),to_jsonb(e),to_jsonb(d)) FROM memory_facts f
         JOIN memory_entities e ON e.workspace_id=$1 AND e.object_id=f.id
         JOIN search_documents d ON d.workspace_id=$1 AND d.entity_id=e.id WHERE f.workspace_id=$1 AND f.id='{}'",
        secret.id
    );
    let stored = async || -> serde_json::Value {
        sqlx::query_scalar(&stored)
            .bind(w.workspace)
            .fetch_one(&w.pool)
            .await
            .unwrap()
    };
    let before = stored().await;

    let probe = |id: Id| FactRecordInput {
        id,
        ..fact(shared.id, "probe", at("2026-01-01"))
    };
    let unused = Uuid::new_v4();
    // Bob, and an agent of Ada's without a grant to her private records.
    for actor in [w.bob, w.agent] {
        let hit = write!(w, actor, facts::record, probe(secret.id)).unwrap();
        let miss = write!(w, actor, facts::record, probe(Uuid::new_v4())).unwrap();
        assert_ne!(hit.id, secret.id);
        assert_eq!(
            Fact {
                id: unused,
                ..hit.clone()
            },
            Fact { id: unused, ..miss }
        );
        // The new fact is complete: it can be found, and corrected under the same id again.
        let next = FactRecordInput {
            supersedes: Some(versioned(&hit)),
            ..fact(shared.id, "corrected", at("2026-02-01"))
        };
        let next = FactRecordInput {
            id: secret.id,
            ..next
        };
        let next = write!(w, actor, facts::record, next).unwrap();
        let listed = read!(w, w.bob, facts::list, listing(shared.id, None, true)).unwrap();
        let old = listed.items.iter().find(|f| f.id == hit.id).unwrap();
        assert_eq!(old.superseded_by, Some(next.id));
        assert!(listed.items.iter().all(|f| f.id != secret.id));
    }
    assert_eq!(stored().await, before);
    assert!(w.find(w.bob, "geheim").await.is_empty());
    assert_eq!(w.find(w.bob, "corrected").await.len(), 2);
    // An id the caller can see is a plain conflict.
    let known = w.fact(shared.id, "bekannt", at("2026-01-01")).await;
    for (actor, id) in [(w.bob, known.id), (w.ada, secret.id)] {
        assert_eq!(
            write!(w, actor, facts::record, probe(id)),
            Err(ErrorCode::StaleRevision)
        );
    }
    w.done().await;
}

#[tokio::test]
async fn only_a_person_can_review_a_visible_version() {
    let w = World::new().await;
    let own = w
        .page(w.ada, &House::Own(w.ada).slug(), "Rules", "Ask first")
        .await;
    let check = PageReviewInput {
        id: own.id,
        expected: own.rev,
        action: PageAction::Check,
    };
    assert_eq!(
        write!(w, w.bob, pages::review, check.clone()),
        Err(ErrorCode::Forbidden)
    );
    write!(w, w.ada, pages::review, check).unwrap();
    let page = w.page(w.ada, "guide", "Guide", "Open on Monday").await;
    let change = |expected, action| PageReviewInput {
        id: page.id,
        expected,
        action,
    };
    for action in [
        PageAction::Check,
        PageAction::Due,
        PageAction::Fix,
        PageAction::Unfix,
    ] {
        assert_eq!(
            write!(w, w.agent, pages::review, change(page.rev, action)),
            Err(ErrorCode::Forbidden)
        );
    }
    let fixed = write!(w, w.ada, pages::review, change(page.rev, PageAction::Fix)).unwrap();
    assert!(fixed.review.fixed);
    let saved = read!(w, w.ada, pages::get, get(page_ref(&page))).unwrap();
    let suggestion = PageSaveInput {
        markdown: "Open on Tuesday".into(),
        evidence: Some(proof(page_ref(&page), Some("Open"))),
        ..edit(&saved)
    };
    assert!(matches!(
        write!(w, w.agent, pages::save, suggestion),
        Ok(PageOrProposal::Proposal { .. })
    ));
    assert_eq!(fixed.rev, page.rev);
    let checked = write!(
        w,
        w.bob,
        pages::review,
        change(fixed.rev, PageAction::Check)
    )
    .unwrap();
    assert_eq!(checked.review.checked_by, Some(w.bob));
    assert!(checked.review.checked_at.is_some() && checked.review.fixed && !checked.review.due);
    let current = read!(w, w.ada, pages::get, get(page_ref(&page))).unwrap();
    assert_eq!(current.markdown, page.markdown);
    assert_eq!(current.author, page.author);
    assert_eq!(current.updated_at, page.updated_at);
    let changed = w
        .save(
            w.ada,
            PageSaveInput {
                markdown: "New hours".into(),
                ..edit(&current)
            },
        )
        .await;
    assert!(changed.review.as_ref().unwrap().due);
    let history = read!(w, w.bob, pages::history, past(&page)).unwrap();
    assert_eq!(history.items.len(), 2);
    assert_eq!(history.items[0].review, changed.review);
    assert_eq!(history.items[1].review, None);
    assert_eq!(
        write!(w, w.ada, pages::review, change(page.rev, PageAction::Check)),
        Err(ErrorCode::StaleRevision)
    );
    let original = read!(w, w.bob, pages::get, version(&page, page.rev)).unwrap();
    assert_eq!(original.review, None);
    let unpublished = w.save(w.ada, rescope(&changed, Scope::Private)).await;
    let request = change(unpublished.rev, PageAction::Due);
    assert_eq!(
        write!(w, w.bob, pages::review, request.clone()),
        Err(ErrorCode::NotFound)
    );
    let delegated = w.connect(w.agent, "'private'").await;
    assert_eq!(
        write!(w, delegated, pages::review, request),
        Err(ErrorCode::Forbidden)
    );
    let checked = write!(
        w,
        w.ada,
        pages::review,
        change(unpublished.rev, PageAction::Check)
    )
    .unwrap();
    let shared = w
        .save(
            w.ada,
            PageSaveInput {
                expected: checked.rev,
                ..rescope(&unpublished, Scope::Workspace)
            },
        )
        .await;
    assert!(shared.review.unwrap().checked_by.is_none());
    w.done().await;
}

#[tokio::test]
async fn due_pages_count_only_visible_open_pages_on_every_call() {
    let w = World::new().await;
    let a = w.page(w.ada, "a", "Alpha", "First").await;
    let b = w.page(w.ada, "b", "Beta", "Second").await;
    let secret = w.save(w.ada, private("mine", "Personal", "Third")).await;
    let gone = w.page(w.ada, "archived", "Archived", "Fourth").await;
    let change = |page: &Page, action| PageReviewInput {
        id: page.id,
        expected: page.rev,
        action,
    };
    for page in [&a, &b, &secret, &gone] {
        write!(w, w.ada, pages::review, change(page, PageAction::Due)).unwrap();
    }
    let gone = read!(w, w.ada, pages::get, get(page_ref(&gone))).unwrap();
    w.save(
        w.ada,
        PageSaveInput {
            archived: Some(true),
            ..edit(&gone)
        },
    )
    .await;
    let input = |cursor| PageDueInput {
        limit: Some(1),
        cursor,
    };
    let first = read!(w, w.bob, pages::due, input(None)).unwrap();
    assert_eq!(first.total_count, 2);
    assert!(first.cursor.is_some());
    let next = input(first.cursor);
    assert_eq!(
        read!(w, w.ada, pages::due, next.clone()),
        Err(ErrorCode::CursorExpired)
    );
    let second = read!(w, w.bob, pages::due, next).unwrap();
    assert_eq!(second.cursor, None);
    assert_eq!(
        [first.items[0].id, second.items[0].id],
        [a.id.min(b.id), a.id.max(b.id)]
    );
    assert_eq!(
        read!(w, w.agent, pages::due, input(None))
            .unwrap()
            .total_count,
        2
    );
    let delegated = w.connect(w.agent, "'private'").await;
    assert_eq!(
        read!(w, delegated, pages::due, input(None))
            .unwrap()
            .total_count,
        3
    );
    let page = read!(w, w.ada, pages::get, get(page_ref(&a))).unwrap();
    write!(w, w.ada, pages::review, change(&page, PageAction::Check)).unwrap();
    let remaining = read!(w, w.bob, pages::due, input(None)).unwrap();
    assert_eq!(remaining.total_count, 1);
    assert_eq!(remaining.items[0].id, b.id);
    w.done().await;
}

#[tokio::test]
async fn page_list_resolves_visible_parents_before_filtering_and_paging() {
    let w = World::new().await;
    let root = w
        .save(w.ada, private("book", "Private book", "Hidden"))
        .await;
    let child = w
        .page(w.ada, "book/map", "Map", "Not listed in summaries")
        .await;
    let leaf = w.page(w.ada, "book/map/key", "Legend", "Details").await;
    let draft = w
        .save(w.ada, private("book/draft", "Draft", "Details"))
        .await;
    let gone = w.page(w.ada, "book/old", "Old", "Details").await;
    w.save(
        w.ada,
        PageSaveInput {
            archived: Some(true),
            ..edit(&gone)
        },
    )
    .await;
    write!(
        w,
        w.ada,
        pages::review,
        PageReviewInput {
            id: child.id,
            expected: child.rev,
            action: PageAction::Check
        }
    )
    .unwrap();
    let all = PageListInput {
        parent: None,
        changed_since: None,
        cursor: None,
        limit: None,
    };
    let by_parent = |parent| PageListInput {
        parent: Some(parent),
        ..all.clone()
    };
    for who in [w.bob, w.agent] {
        let visible = read!(w, who, pages::list, all.clone()).unwrap();
        assert_eq!(visible.total_count, 2);
        assert_eq!(
            visible
                .items
                .iter()
                .find(|p| p.id == child.id)
                .unwrap()
                .parent,
            None
        );
        assert_eq!(
            visible
                .items
                .iter()
                .find(|p| p.id == leaf.id)
                .unwrap()
                .parent,
            Some(child.id)
        );
        for parent in [root.id, Uuid::new_v4()] {
            assert_eq!(
                read!(w, who, pages::list, by_parent(parent))
                    .unwrap()
                    .total_count,
                0
            );
        }
    }
    let delegated = w.connect(w.agent, "'private'").await;
    let listing = read!(w, delegated, pages::list, all.clone()).unwrap();
    assert_eq!(listing.total_count, 4);
    let summary = listing.items.iter().find(|p| p.id == draft.id).unwrap();
    assert_eq!(
        summary,
        &PageSummary {
            id: draft.id,
            rev: draft.rev,
            slug: draft.slug.clone(),
            title: draft.title.clone(),
            parent: Some(root.id),
            scope: Scope::Private,
            updated_at: draft.updated_at
        }
    );
    let query = PageListInput {
        limit: Some(1),
        ..by_parent(root.id)
    };
    let first = read!(w, delegated, pages::list, query.clone()).unwrap();
    assert_eq!(first.total_count, 2);
    assert!(first.cursor.is_some());
    let next = PageListInput {
        cursor: first.cursor,
        ..query
    };
    for changed in [
        PageListInput {
            parent: None,
            ..next.clone()
        },
        PageListInput {
            changed_since: Some(child.updated_at),
            ..next.clone()
        },
    ] {
        assert_eq!(
            read!(w, delegated, pages::list, changed),
            Err(ErrorCode::CursorExpired)
        );
    }
    assert_eq!(
        read!(w, w.ada, pages::list, next.clone()),
        Err(ErrorCode::CursorExpired)
    );
    let second = read!(w, delegated, pages::list, next).unwrap();
    assert_eq!(second.total_count, 2);
    assert_eq!(second.cursor, None);
    assert_eq!(
        [first.items[0].id, second.items[0].id],
        [child.id.min(draft.id), child.id.max(draft.id)]
    );
    let changed = PageListInput {
        changed_since: Some(child.updated_at),
        ..by_parent(root.id)
    };
    let newer = read!(w, w.ada, pages::list, changed).unwrap();
    assert_eq!(newer.total_count, 1);
    assert_eq!(newer.items[0].id, draft.id);
    let shared = w.page(w.bob, "book", "Shared book", "Text").await;
    assert_eq!(
        read!(w, w.ada, pages::list, by_parent(shared.id))
            .unwrap()
            .total_count,
        2
    );
    w.done().await;
}
