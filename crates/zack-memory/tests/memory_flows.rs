//! Live flows against Postgres. Every call runs like the dispatcher runs it: its own
//! transaction, the non-owner runtime role, tenant settings, and READ ONLY for reads.
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use std::path::Path;
use uuid::Uuid;
use zack_memory::{export, facts, graph, index, pages, search};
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
    async fn find(&self, actor: Id, query: &str) -> Vec<Hit> {
        read!(self, actor, search::search, false, ask(query))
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
    }
}
/// The text of a page whose author lets this version leave the workspace.
fn portable(markdown: &str) -> String {
    format!("---\nportable: true\n---\n{markdown}")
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
fn neighbours(r: Ref, direction: Direction) -> GraphGetInput {
    GraphGetInput {
        r#ref: r,
        direction,
        limit: None,
        cursor: None,
    }
}
fn relate(from: &Ref, to: &Ref, predicate: &str, source: &Ref) -> GraphLinkInput {
    GraphLinkInput {
        from: from.clone(),
        to: to.clone(),
        predicate: predicate.into(),
        source_ref: source.clone(),
        remove: false,
        expected: Rev::ZERO,
    }
}
fn ask(query: &str) -> SearchInput {
    SearchInput {
        query: query.into(),
        project: None,
        kinds: None,
        as_of: None,
        vector: None,
        limit: None,
        cursor: None,
    }
}
fn vector(model: &str, values: &[f64]) -> Vector {
    Vector {
        model: model.into(),
        values: values.into(),
    }
}
fn embedding(page: &Page, model: &str, values: &[f64]) -> MemoryEmbedInput {
    MemoryEmbedInput {
        source: VersionedRef {
            r#ref: page_ref(page),
            rev: page.rev,
        },
        vector: vector(model, values),
    }
}
fn sources(hits: &[Hit]) -> Vec<Ref> {
    hits.iter().map(|h| h.source.r#ref.clone()).collect()
}
fn export_all() -> SkillExportInput {
    SkillExportInput {
        project: None,
        pages: None,
        as_of: Some(at("2026-06-01")),
    }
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

    // A user edge between the same nodes survives re-extraction.
    let cites = relate(
        &page_ref(&source),
        &page_ref(&target),
        "cites",
        &page_ref(&source),
    );
    write!(w, w.ada, graph::link, cites).unwrap();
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
    let out = neighbours(page_ref(&source), Direction::Out);
    let edges = read!(w, w.ada, graph::get, out.clone()).unwrap().items;
    assert_eq!(edges.len(), 1);
    assert_eq!(
        (edges[0].predicate.as_str(), &edges[0].to),
        ("cites", &page_ref(&target))
    );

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
    let edges = read!(w, w.ada, graph::get, out).unwrap().items;
    assert!(edges.iter().any(|e| e.to == object("issue", new_issue)));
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
    let support = relate(
        &page_ref(&second),
        &page_ref(&hub),
        "extends",
        &page_ref(&first),
    );
    write!(w, w.ada, graph::link, support).unwrap();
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
            read!(w, actor, graph::get, neighbours(r.clone(), Direction::Both)),
            Err(ErrorCode::NotFound)
        );
        assert_eq!(
            write!(
                w,
                actor,
                search::embed,
                true,
                embedding(&hidden, "m", &[1.0])
            ),
            Err(ErrorCode::NotFound)
        );
        assert_eq!(
            write!(w, actor, pages::save, edit(&hidden)),
            Err(ErrorCode::NotFound)
        );
        assert!(w.find(actor, "Zugvogel").await.is_empty());
        let seen = read!(w, actor, pages::get, get(wiki("open"))).unwrap();
        assert!(seen.links.is_empty() && seen.backlinks.is_empty());
        let around = read!(
            w,
            actor,
            graph::get,
            neighbours(page_ref(&open), Direction::Both)
        )
        .unwrap();
        assert_eq!((around.items.len(), around.total_count), (0, 0));
        for source in [&r, &note_ref] {
            let input = FactRecordInput {
                source_ref: source.clone(),
                ..fact(open.id, "leak", at("2026-01-01"))
            };
            assert_eq!(
                write!(w, actor, facts::record, input),
                Err(ErrorCode::NotFound)
            );
            let edge = relate(
                &page_ref(&open),
                &object("project", w.project),
                "about",
                source,
            );
            assert_eq!(
                write!(w, actor, graph::link, edge),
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
        let edge = relate(
            &page_ref(&open),
            &object("project", w.project),
            "about",
            source,
        );
        assert_eq!(
            write!(w, w.ada, graph::link, edge),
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
    let old = w.fact(page.id, "Vertrag kostet 100 Euro", january).await;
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
        let hits = read!(w, w.bob, search::search, false, hits).unwrap().items;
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
async fn graph_links_are_versioned_and_directional() {
    let w = World::new().await;
    let a = page_ref(&w.page(w.ada, "a", "A", "[[b]]").await);
    let b = page_ref(&w.page(w.ada, "b", "B", "").await);
    for predicate in ["wikilink", " WikiLink ", " "] {
        let reserved = relate(&a, &b, predicate, &a);
        assert_eq!(
            write!(w, w.ada, graph::link, reserved),
            Err(ErrorCode::InvalidInput)
        );
    }
    assert_eq!(
        write!(w, w.ada, graph::link, relate(&a, &wiki("a"), "is", &a)),
        Err(ErrorCode::InvalidInput)
    );
    let input = relate(&wiki("a"), &b, "depends on", &wiki("a"));
    let edge = write!(w, w.agent, graph::link, input.clone()).unwrap();
    assert_eq!((&edge.from, &edge.to, &edge.source_ref), (&a, &b, &a));
    assert_eq!(
        write!(w, w.ada, graph::link, input.clone()),
        Err(ErrorCode::StaleRevision)
    );
    let count = async |r: &Ref, d| {
        read!(w, w.bob, graph::get, neighbours(r.clone(), d))
            .unwrap()
            .total_count
    };
    for (r, d, n) in [
        (&a, Direction::Out, 2),
        (&a, Direction::In, 0),
        (&b, Direction::In, 2),
        (&b, Direction::Both, 2),
    ] {
        assert_eq!(count(r, d).await, n);
    }
    let mut paged = neighbours(b.clone(), Direction::Both);
    paged.limit = Some(1);
    let first = read!(w, w.bob, graph::get, paged.clone()).unwrap();
    paged.cursor = first.cursor;
    let second = read!(w, w.bob, graph::get, paged).unwrap();
    assert!(first.items[0].id < second.items[0].id && second.cursor.is_none());

    let remove = |expected: i64| GraphLinkInput {
        remove: true,
        expected: Rev::new(expected).unwrap(),
        ..input.clone()
    };
    assert_eq!(
        write!(w, w.ada, graph::link, remove(5)),
        Err(ErrorCode::StaleRevision)
    );
    let removed = write!(w, w.ada, graph::link, remove(1)).unwrap();
    assert!(removed.removed && removed.id == edge.id && removed.rev.get() == 2);
    assert_eq!(count(&a, Direction::Out).await, 1);
    assert_eq!(
        write!(w, w.ada, graph::link, remove(2)),
        Err(ErrorCode::NotFound)
    );
    let revived = write!(w, w.ada, graph::link, input).unwrap();
    assert_eq!(
        (revived.id, revived.rev.get(), revived.removed),
        (edge.id, 3, false)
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
        let mut found = sources(&read!(w, actor, search::search, false, input).unwrap().items);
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
        let next = read!(w, w.ada, search::search, false, input.clone()).unwrap();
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
        read!(w, w.ada, search::search, false, foreign),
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

#[tokio::test]
async fn vectors_join_the_fusion_and_never_break_search() {
    let w = World::new().await;
    let near = w.page(w.ada, "near", "Nah", "Segelboot").await;
    let far = w.page(w.ada, "far", "Fern", "Bergwerk").await;
    let wide = w.page(w.ada, "wide", "Breit", "Wolke").await;
    let hidden = w.save(w.ada, private("hidden", "Geheim", "Keller")).await;
    let receipt = write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&near, "m-3", &[1.0, 0.1, 0.0])
    )
    .unwrap();
    assert_eq!(
        (
            receipt.dimensions,
            receipt.model.as_str(),
            receipt.source.rev
        ),
        (3, "m-3", near.rev)
    );
    write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&far, "m-3", &[0.0, 1.0, 0.0])
    )
    .unwrap();
    write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&hidden, "m-3", &[1.0, 0.0, 0.0])
    )
    .unwrap();
    // Another model may use another dimension in the same column.
    write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&wide, "m-2", &[1e300, 1e300])
    )
    .unwrap();

    let query = |text: &str, model: &str, values: &[f64]| SearchInput {
        vector: Some(vector(model, values)),
        ..ask(text)
    };
    let run = async |actor, enabled, input| {
        read!(w, actor, search::search, enabled, input)
            .unwrap()
            .items
    };
    let by_vector = run(w.bob, true, query("", "m-3", &[2.0, 0.0, 0.0])).await;
    assert_eq!(sources(&by_vector), [page_ref(&near), page_ref(&far)]);
    assert_eq!(by_vector[0].rrf, 1.0 / 61.0);
    assert_eq!(
        sources(&run(w.ada, true, query("", "m-3", &[1.0, 0.0, 0.0])).await)[0],
        page_ref(&hidden)
    );
    assert_eq!(
        sources(&run(w.bob, true, query("", "m-2", &[1.0, 1.0])).await),
        [page_ref(&wide)]
    );
    // "Bergwerk" leads both lexical channels, "near" only the vector channel.
    let fused = run(w.bob, true, query("Bergwerk", "m-3", &[1.0, 0.0, 0.0])).await;
    assert_eq!(sources(&fused), [page_ref(&far), page_ref(&near)]);
    assert_eq!(fused[0].rrf, 1.0 / 61.0 + 1.0 / 61.0 + 1.0 / 62.0);

    // Unknown model, foreign dimension and a disabled extension leave lexical results.
    let lexical = w.find(w.bob, "Bergwerk").await;
    for (enabled, input) in [
        (true, query("Bergwerk", "unknown", &[1.0, 0.0, 0.0])),
        (true, query("Bergwerk", "m-3", &[1.0, 0.0])),
        (false, query("Bergwerk", "m-3", &[1.0, 0.0, 0.0])),
        (true, ask("Bergwerk")),
    ] {
        assert_eq!(run(w.bob, enabled, input).await, lexical);
    }
    for bad in [vec![], vec![0.0, 0.0], vec![f64::NAN], vec![1.0; 4097]] {
        assert_eq!(
            read!(w, w.ada, search::search, true, query("x", "m-3", &bad)),
            Err(ErrorCode::InvalidInput)
        );
        assert_eq!(
            write!(w, w.ada, search::embed, true, embedding(&near, "m-3", &bad)),
            Err(ErrorCode::InvalidInput)
        );
    }
    let full = vec![0.5; 4096];
    write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&wide, "m-4096", &full)
    )
    .unwrap();
    assert_eq!(run(w.bob, true, query("", "m-4096", &full)).await.len(), 1);
    assert_eq!(
        write!(
            w,
            w.ada,
            search::embed,
            true,
            embedding(&far, "m-3", &[1.0])
        ),
        Err(ErrorCode::InvalidInput)
    );
    assert_eq!(
        write!(
            w,
            w.ada,
            search::embed,
            false,
            embedding(&far, "m-3", &[1.0, 0.0, 0.0])
        ),
        Err(ErrorCode::Unavailable)
    );
    w.done().await;
}

#[tokio::test]
async fn embeddings_live_exactly_as_long_as_their_text() {
    let w = World::new().await;
    let page = w.page(w.ada, "page", "Page", "same text").await;
    write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&page, "m", &[1.0, 0.0])
    )
    .unwrap();
    let found = async || {
        let input = SearchInput {
            vector: Some(vector("m", &[1.0, 0.0])),
            ..ask("")
        };
        read!(w, w.ada, search::search, true, input).unwrap().items
    };
    // A rename keeps the text, so the vector still describes the new revision.
    let renamed = w
        .save(
            w.ada,
            PageSaveInput {
                slug: "renamed".into(),
                ..edit(&page)
            },
        )
        .await;
    assert_eq!(found().await[0].source.rev, renamed.rev);
    let changed = w
        .save(
            w.ada,
            PageSaveInput {
                markdown: "other text".into(),
                ..edit(&renamed)
            },
        )
        .await;
    assert!(found().await.is_empty());
    assert_eq!(
        write!(
            w,
            w.ada,
            search::embed,
            true,
            embedding(&page, "m", &[1.0, 0.0])
        ),
        Err(ErrorCode::StaleRevision)
    );
    write!(
        w,
        w.ada,
        search::embed,
        true,
        embedding(&changed, "m", &[1.0, 0.0])
    )
    .unwrap();
    assert_eq!(found().await.len(), 1);
    let documents = "SELECT count(*) FROM search_documents WHERE workspace_id=$1";
    assert_eq!(w.number(documents).await, 1);
    w.done().await;
}

#[tokio::test]
async fn skill_export_is_deterministic_and_public_only() {
    let w = World::new().await;
    let steps = "---\r\nportable: true\r\n---\r\n1. Stop the queue.\r\n2. Deploy.\r\n";
    let deploy = PageSaveInput {
        purpose: Purpose::Procedure,
        project: Some(w.project),
        ..draft("ops/deploy", "Deploy \"safely\"", steps)
    };
    let deploy = w.save(w.ada, deploy).await;
    let knowledge = w
        .page(
            w.bob,
            "about",
            "About [us]",
            &portable("Knowledge body stays out of the entry."),
        )
        .await;
    let long = (0..400)
        .map(|i| format!("## Step {i}\n\ntext\n"))
        .collect::<String>();
    let long = PageSaveInput {
        purpose: Purpose::Procedure,
        ..draft("long", "Long", &portable(&long))
    };
    let long = w.save(w.ada, long).await;
    let unclosed = PageSaveInput {
        purpose: Purpose::Procedure,
        ..draft("fence", "Fence", &portable("```\nopen"))
    };
    let unclosed = w.save(w.ada, unclosed).await;
    let hidden = PageSaveInput {
        purpose: Purpose::Procedure,
        ..private("hidden", "Hidden", &portable("TOPSECRET"))
    };
    let hidden = w.save(w.ada, hidden).await;
    let old = w.fact(deploy.id, "Runs on Monday", at("2026-01-01")).await;
    let new = FactRecordInput {
        supersedes: Some(versioned(&old)),
        ..fact(deploy.id, "Runs on Friday", at("2026-05-01"))
    };
    write!(w, w.ada, facts::record, new).unwrap();
    w.fact(deploy.id, "Runs on the moon", at("2026-07-01"))
        .await;

    let bundle = read!(w, w.bob, export::export, export_all()).unwrap();
    for actor in [w.bob, w.ada, w.agent] {
        assert_eq!(
            read!(w, actor, export::export, export_all()).unwrap(),
            bundle
        );
    }
    let paths: Vec<_> = bundle.files.iter().map(|f| f.path.clone()).collect();
    let reference = |p: &Page| format!("references/{}.md", p.id);
    let mut expected = [&knowledge, &unclosed, &long, &deploy].map(reference);
    expected.sort();
    assert_eq!(
        (paths[0].as_str(), &paths[1..]),
        ("SKILL.md", &expected[..])
    );
    let file = |p: &Page| {
        let found = bundle.files.iter().find(|f| f.path == reference(p));
        &found.unwrap().markdown
    };
    for file in &bundle.files {
        assert!(!file.markdown.contains('\r') && file.markdown.ends_with('\n'));
        assert_eq!(file.sha256, export::file_digest(file.markdown.as_bytes()));
        assert_eq!(file.sha256.len(), 64);
        assert!(!file.markdown.contains("TOPSECRET") && !file.markdown.contains("Hidden"));
        assert!(!file.markdown.contains(&hidden.id.to_string()));
        assert!(!file.markdown.contains("portable"));
    }
    assert_eq!(
        export::file_digest(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let entry = &bundle.files[0].markdown;
    assert!(entry.starts_with("---\nname: workspace-knowledge\ndescription: \""));
    assert!(entry.contains("1. Stop the queue.\n2. Deploy."));
    assert!(entry.contains(&format!(
        "- [About \\[us\\]]({}) (`about`)",
        reference(&knowledge)
    )));
    assert!(
        !entry.contains("Knowledge body") && !entry.contains("## Step 1") && !entry.contains("```")
    );
    assert!(entry.lines().count() < 350);

    let page = file(&deploy);
    assert!(
        page.contains("Runs on Friday")
            && page.contains("- Version: 1")
            && page.contains("- Author: Ada")
    );
    assert!(page.contains(&format!("source `page:{}`", deploy.id)));
    assert!(!page.contains("Monday") && !page.contains("moon") && !page.contains("## Contents"));
    assert!(file(&long).contains("\n## Contents\n\n- Facts\n- Document\n  - Step 0\n  - Step 1\n"));

    // An earlier instant shows the earlier fact.
    let past = SkillExportInput {
        as_of: Some(at("2026-02-01")),
        project: Some(w.project),
        pages: None,
    };
    let past = read!(w, w.bob, export::export, past).unwrap();
    assert_eq!(past.files.len(), 2);
    assert!(
        past.files[0]
            .markdown
            .starts_with("---\nname: telfo-app-knowledge\n")
    );
    assert!(
        past.files[1].markdown.contains("Monday") && !past.files[1].markdown.contains("Friday")
    );
    let picked = SkillExportInput {
        pages: Some(vec![hidden.id, knowledge.id]),
        ..export_all()
    };
    assert_eq!(
        read!(w, w.ada, export::export, picked).unwrap().files.len(),
        2
    );
    let none = SkillExportInput {
        pages: Some(vec![]),
        ..export_all()
    };
    assert_eq!(
        read!(w, w.ada, export::export, none).unwrap().files.len(),
        1
    );
    w.done().await;
}

#[tokio::test]
async fn large_exports_keep_the_entry_short() {
    let w = World::new().await;
    for i in 0..150 {
        let purpose = if i % 2 == 0 {
            Purpose::Procedure
        } else {
            Purpose::Knowledge
        };
        let input = draft(
            &format!("page-{i:03}"),
            &format!("Page {i}"),
            &portable("1. Do\n2. Check\n3. Report\n"),
        );
        w.save(w.ada, PageSaveInput { purpose, ..input }).await;
    }
    let bundle = read!(w, w.ada, export::export, export_all()).unwrap();
    assert_eq!(bundle.files.len(), 152);
    let entry = &bundle.files[0].markdown;
    assert!(entry.lines().count() < 350, "{}", entry.lines().count());
    assert!(entry.contains("(references/index.md)") && entry.contains("\n### Page "));
    let index = &bundle.files[1];
    assert_eq!(index.path, "references/index.md");
    for file in &bundle.files[2..] {
        let link = file.path.strip_prefix("references/").unwrap();
        assert!(index.markdown.contains(&format!("]({link})")));
    }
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
fn text(bundle: &Bundle) -> String {
    bundle.files.iter().map(|f| f.markdown.as_str()).collect()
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
    let cites = relate(
        &page_ref(&first),
        &page_ref(&hub),
        "cites",
        &page_ref(&first),
    );
    let old_edge = write!(w, w.ada, graph::link, cites.clone()).unwrap();
    let clean = PageSaveInput {
        slug: "plan".into(),
        title: "Plan".into(),
        markdown: portable("Bereinigt [[hub]]"),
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
    // Facts: list, search and export.
    let facts = read!(w, w.bob, facts::list, listing(first.id, None, true)).unwrap();
    assert_eq!((facts.total_count, facts.items.len()), (0, 0));
    assert!(w.find(w.bob, "Quittung").await.is_empty());
    let only = SkillExportInput {
        pages: Some(vec![first.id]),
        ..export_all()
    };
    let bundle = text(&read!(w, w.ada, export::export, only).unwrap());
    assert!(bundle.contains("Bereinigt"));
    for leak in ["Quittung", "Geheimplan", "Secret title", "secret-codename"] {
        assert!(!bundle.contains(leak), "{leak}");
    }
    // Edges: the link in the published text, not the relation recorded before.
    let around = async |actor: Id, page: &Page| {
        let around = neighbours(page_ref(page), Direction::Both);
        let found = read!(w, actor, graph::get, around).unwrap();
        assert_eq!(found.total_count as usize, found.items.len());
        let mut predicates: Vec<_> = found.items.into_iter().map(|e| e.predicate).collect();
        predicates.sort();
        predicates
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

    // Sharing them takes a new record. Another member's attempt is not told about the old.
    let edge = write!(w, w.bob, graph::link, cites).unwrap();
    assert!(edge.id != old_edge.id && edge.rev.get() == 1);
    assert_eq!(around(w.bob, &hub).await, ["cites", "wikilink"]);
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
    let page = w.page(w.ada, "page", "Page", &portable("")).await;
    let source = w.page(w.ada, "source", "Source", &portable("Beleg")).await;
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
    let cited = w.save(w.ada, cited).await;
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

    let cites = format!("- Source: `page:{}`", source.id);
    let before = text(&read!(w, w.bob, export::export, export_all()).unwrap());
    assert!(before.contains("Kolibri 0") && before.contains(&cites));
    // An issue is no portable source, and the note was never approved for export.
    assert!(!before.contains("Kolibri im Fall") && !before.contains("Seen in the source"));

    w.save(w.ada, rescope(&source, Scope::Private)).await;
    w.sql("UPDATE issues SET scope='private' WHERE workspace_id=$1")
        .await;
    let facts = read!(w, w.bob, facts::list, listing(page.id, None, true)).unwrap();
    assert_eq!(facts.total_count, 0);
    assert!(w.find(w.bob, "Kolibri").await.is_empty());
    assert_eq!(history(w.bob).await, None);
    let bundle = text(&read!(w, w.bob, export::export, export_all()).unwrap());
    assert!(!bundle.contains("Kolibri") && !bundle.contains(&cites));
    assert!(bundle.contains(&cited.id.to_string()));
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
        read!(w, caller, search::search, false, ask("Zugvogel"))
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
        assert_eq!(
            read!(
                w,
                caller,
                graph::get,
                neighbours(object("issue", own), Direction::Both)
            ),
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
    let edge = relate(
        &page_ref(&hidden),
        &page_ref(&open),
        "about",
        &page_ref(&hidden),
    );
    assert_eq!(
        write!(w, granted, graph::link, edge),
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
async fn equal_rank_sums_are_equal_hits() {
    let w = World::new().await;
    // Text rank follows the number of words, the all equal trigram similarity follows
    // the id, and the vectors are free: ranks 8,1,2 for the first page, 1,2,8 for the second.
    let mut ids: Vec<Id> = (0..8).map(|_| Uuid::new_v4()).collect();
    ids.sort();
    let words = [1, 3, 2, 2, 2, 2, 2, 2];
    let angles = [0.2, 0.8, 0.1, 0.3, 0.4, 0.5, 0.6, 0.7];
    for (i, id) in ids.iter().enumerate() {
        let input = PageSaveInput {
            id: *id,
            ..draft(&format!("p{i}"), "Vogel", &"Kolibri ".repeat(words[i]))
        };
        let page = w.save(w.ada, input).await;
        let angle: f64 = angles[i];
        let input = embedding(&page, "m", &[angle.cos(), angle.sin()]);
        write!(w, w.ada, search::embed, true, input).unwrap();
    }
    let input = SearchInput {
        vector: Some(vector("m", &[1.0, 0.0])),
        ..ask("Kolibri")
    };
    let hits = read!(w, w.bob, search::search, true, input.clone())
        .unwrap()
        .items;
    let place = |id: Id| sources(&hits).iter().position(|r| *r == object("page", id));
    let (first, second) = (place(ids[0]).unwrap(), place(ids[1]).unwrap());
    let by_channel = |r: [i32; 3]| r.iter().map(|r| 1.0 / f64::from(60 + r)).sum::<f64>();
    assert!(by_channel([8, 1, 2]) < by_channel([1, 2, 8]));
    assert!((hits[first].rrf - by_channel([8, 1, 2])).abs() < 1e-12);
    assert_eq!(hits[first].rrf.to_bits(), hits[second].rrf.to_bits());
    assert_eq!(second, first + 1);
    // Paging splits the tie without losing or repeating a hit.
    let (mut paged, mut input) = (Vec::new(), input);
    input.limit = Some(1);
    loop {
        let next = read!(w, w.bob, search::search, true, input.clone()).unwrap();
        paged.extend(next.items);
        input.cursor = next.cursor;
        if input.cursor.is_none() {
            break;
        }
    }
    assert_eq!(paged, hits);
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
    let paged = async |caller: (Id, Id), cursors: [Option<String>; 4]| {
        let [a, b, c, d] = cursors;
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
        let graph = GraphGetInput {
            limit: Some(1),
            cursor: c,
            ..neighbours(page_ref(&hub), Direction::Both)
        };
        let search = SearchInput {
            limit: Some(1),
            cursor: d,
            ..ask("Papagei")
        };
        [
            read!(w, caller, pages::history, history).map(|l| l.cursor),
            read!(w, caller, facts::list, facts).map(|l| l.cursor),
            read!(w, caller, graph::get, graph).map(|l| l.cursor),
            read!(w, caller, search::search, false, search).map(|l| l.cursor),
        ]
    };
    let cursors = paged(laptop, [const { None }; 4]).await.map(Result::unwrap);
    assert!(cursors.iter().all(Option::is_some));
    let expired = [const { Err(ErrorCode::CursorExpired) }; 4];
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
        let out = neighbours(page_ref(&page), Direction::Out);
        let edges = read!(w, w.bob, graph::get, out).unwrap().items;
        assert_eq!((edges.len(), &edges[0].to), (1, &page_ref(&real)));
    }
    let coded = read!(w, w.ada, pages::get, get(page_ref(&coded))).unwrap();
    assert!(coded.backlinks.is_empty());
    w.done().await;
}

#[tokio::test]
async fn exports_sort_by_id_and_leave_cases_and_credentials_out() {
    let w = World::new().await;
    let key = ["sk_live_", "51HxAbCdEfGh"].concat();
    let token = ["zk_", "Q2hhbmdlTWU0Mg"].concat();
    let cloud = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
    let mut saved = Vec::new();
    for i in 0..5 {
        let input = PageSaveInput {
            purpose: Purpose::Procedure,
            ..draft(
                &format!("p{i}"),
                "Runbook",
                &portable("Stop, deploy, start. Done."),
            )
        };
        saved.push(w.save(w.ada, input).await);
    }
    let paths = |b: &Bundle| b.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
    let before = read!(w, w.bob, export::export, export_all()).unwrap();
    let mut ids: Vec<_> = saved.iter().map(|p| p.id).collect();
    ids.sort();
    let expected: Vec<_> = ids.iter().map(|id| format!("references/{id}.md")).collect();
    assert_eq!(paths(&before)[1..], expected);
    // Reversing the names moves nothing.
    for (i, page) in saved.iter_mut().enumerate() {
        let slug = format!("z{}", 9 - i);
        *page = w.save(w.ada, PageSaveInput { slug, ..edit(page) }).await;
    }

    let page = saved[0].id;
    let issue = w.issue(1, "Kunde Meier", "", "workspace", w.ada).await;
    let comment = Uuid::new_v4();
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES ($1,'{comment}','{issue}','{}','x')",
        w.ada
    ))
    .await;
    let general = w.fact(page, "Allgemein", at("2026-01-01")).await;
    w.fact(page, &format!("Schluessel {key}"), at("2026-01-01"))
        .await;
    let record = async |text: &str, source: Ref| {
        let input = FactRecordInput {
            source_ref: source,
            ..fact(page, text, at("2026-01-01"))
        };
        write!(w, w.ada, facts::record, input).unwrap()
    };
    record("Abgeleitet", object("fact", general.id)).await;
    let case = record("Fall Meier", object("issue", issue)).await;
    record("Fall Kommentar", object("comment", comment)).await;
    record("Fall Folge", object("fact", case.id)).await;
    let save = async |old: &Page, change: &dyn Fn(&mut PageSaveInput)| {
        let mut input = edit(old);
        change(&mut input);
        w.save(w.ada, input).await
    };
    save(&saved[0], &|p| {
        p.evidence = Some(Proof {
            note: "Notiz oben".into(),
            ..proof(page_ref(&saved[1]), None)
        });
    })
    .await;
    // A page about one case, by its source or in its text, stays out, whatever its author
    // approved. So does one with a credential anywhere.
    let pem = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADAN\n-----END PRIVATE KEY-----";
    save(&saved[1], &|p| {
        p.evidence = Some(proof(object("issue", issue), None));
    })
    .await;
    save(&saved[2], &|p| {
        p.evidence = Some(proof(object("fact", case.id), None));
    })
    .await;
    save(&saved[3], &|p| {
        p.markdown = portable(&format!("Siehe issue:{issue}."))
    })
    .await;
    for (i, text) in [pem, &key, &token, "Bearer abc123def456", "password=hunter2"]
        .iter()
        .enumerate()
    {
        w.page(w.ada, &format!("key-{i}"), "Geheim", &portable(text))
            .await;
    }
    w.page(
        w.ada,
        "key-title",
        &format!("Geheim {cloud}"),
        &portable(""),
    )
    .await;
    // Evidence is not exported, but a credential in it makes the page suspect.
    let vault = w.page(w.ada, "vault", "Tresor", &key).await;
    let quoting = |note: &str, quote: Option<&str>| {
        Some(Proof {
            note: note.into(),
            ..proof(page_ref(&vault), quote)
        })
    };
    for (slug, evidence) in [
        ("key-note", quoting(&key, None)),
        ("key-quote", quoting("Zitat", Some(&key))),
    ] {
        let input = draft(slug, "Geheim", &portable("Harmlos"));
        w.save(w.ada, PageSaveInput { evidence, ..input }).await;
    }

    let after = read!(w, w.bob, export::export, export_all()).unwrap();
    let mut left = [&saved[0], &saved[4]].map(|p| format!("references/{}.md", p.id));
    left.sort();
    assert_eq!(paths(&after)[1..], left);
    let text = text(&after);
    // Page 1 now rests on an issue, so page 0 no longer names it as its source.
    for kept in ["Allgemein", "Abgeleitet", "Done."] {
        assert!(text.contains(kept), "{kept}");
    }
    for gone in [
        "Meier",
        "Kommentar",
        "Folge",
        "Schluessel",
        "Geheim",
        "Harmlos",
        "Notiz oben",
        "- Source:",
        "[redacted]",
    ] {
        assert!(!text.contains(gone), "{gone}");
    }
    w.done().await;
}

#[tokio::test]
async fn an_oversized_export_is_refused_before_it_is_built() {
    let w = World::new().await;
    let approval = portable("");
    let fill = async |project: &str, prefix: &str, pages: u32, bytes: usize| {
        let bytes = bytes.saturating_sub(approval.len());
        w.sql(&format!(
            "WITH p AS (INSERT INTO pages(workspace_id,slug,title,markdown,purpose,project_id,owner_id,author_id)
             SELECT $1,'{prefix}-'||n,'P','{approval}'||repeat('x',{bytes}),'procedure',{project},'{ada}','{ada}'
             FROM generate_series(1,{pages}) n RETURNING *)
             INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id,owner_id)
             SELECT workspace_id,id,rev,title,slug,markdown,author_id,owner_id FROM p",
            ada = w.ada
        ))
        .await;
    };
    let run = async |project: Option<Id>| {
        let input = SkillExportInput {
            project,
            ..export_all()
        };
        read!(w, w.ada, export::export, input)
    };
    let project = format!("'{}'", w.project);
    fill(&project, "a", 47, 256 * 1024).await;
    let bundle = run(Some(w.project)).await.unwrap();
    assert_eq!(bundle.files.len(), 48);
    // One line each, yet the entry does not take them all in a second time.
    assert!(bundle.files[0].markdown.len() < 256 * 1024);
    fill("NULL", "b", 1, 256 * 1024).await;
    assert_eq!(run(None).await, Err(ErrorCode::TooLarge));
    assert!(run(Some(w.project)).await.is_ok());

    for table in ["pages", "page_versions"] {
        w.sql(&format!(
            "UPDATE {table} SET markdown='{approval}' WHERE workspace_id=$1"
        ))
        .await;
    }
    fill("NULL", "c", 1952, 0).await;
    assert_eq!(run(None).await.unwrap().files.len(), 2002);
    fill("NULL", "d", 1, 0).await;
    assert_eq!(run(None).await, Err(ErrorCode::TooLarge));
    w.done().await;
}

#[tokio::test]
async fn model_dimensions_are_consistent_within_what_is_visible() {
    let w = World::new().await;
    let embed = async |actor: Id, page: &Page, values: &[f64]| {
        let input = embedding(page, "m", values);
        write!(w, actor, search::embed, true, input).map(|r| r.dimensions)
    };
    let hidden = w.save(w.ada, private("hidden", "Hidden", "a")).await;
    let own = w.save(w.ada, private("own", "Own", "b")).await;
    let open = w.page(w.ada, "open", "Open", "c").await;
    let other = w.page(w.bob, "other", "Other", "d").await;
    assert_eq!(embed(w.ada, &hidden, &[1.0, 0.0]).await, Ok(2));
    // Private vectors bind their owner's private pages, and nobody can tell from outside.
    assert_eq!(
        embed(w.ada, &own, &[1.0, 0.0, 0.0]).await,
        Err(ErrorCode::InvalidInput)
    );
    assert_eq!(embed(w.bob, &open, &[1.0, 0.0, 0.0]).await, Ok(3));
    // The only shared vector of a model cannot change its dimension.
    for actor in [w.ada, w.bob] {
        assert_eq!(
            embed(actor, &open, &[1.0, 0.0]).await,
            Err(ErrorCode::InvalidInput)
        );
        assert_eq!(
            embed(actor, &other, &[1.0, 0.0]).await,
            Err(ErrorCode::InvalidInput)
        );
    }
    assert_eq!(embed(w.ada, &open, &[0.0, 1.0, 0.0]).await, Ok(3));
    assert_eq!(embed(w.bob, &other, &[0.0, 1.0, 0.0]).await, Ok(3));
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
        let mut found: Vec<_> = read!(w, w.bob, graph::get, neighbours(r, Direction::In))
            .unwrap()
            .items
            .into_iter()
            .map(|e| e.from)
            .collect();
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
    let hub = w.page(w.ada, "hub", "Hub", "").await;
    let old = w.issue(1, "Old", "", "workspace", w.ada).await;
    let new = w.issue(2, "New", "", "workspace", w.ada).await;
    w.sql("UPDATE issues SET updated_at='2026-01-01'::timestamptz+number*interval '1 day' WHERE workspace_id=$1")
        .await;
    // The older issue is recorded last.
    for issue in [new, old] {
        let source = object("issue", issue);
        let edge = relate(&source, &page_ref(&hub), "about", &source);
        write!(w, w.ada, graph::link, edge).unwrap();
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
    // Exercise today's writer on both sides of 0008. Install only its derived
    // indexes here so the pre-0008 audience still comes from 0007.
    for file in [
        "0020_link_mentions.sql",
        "0021_search_candidates.sql",
        "0022_search_backfill.sql",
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
        let around = neighbours(object("page", plan), Direction::Both);
        let edges = read!(w, actor, graph::get, around).unwrap().items;
        texts.extend(edges.into_iter().map(|e| match e.predicate.as_str() {
            "wikilink" => format!("wikilink {}", e.from),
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
    assert_eq!(tables(&pool).await, (48, 48));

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

fn references(ids: &[Id]) -> Vec<String> {
    let mut paths: Vec<_> = ids.iter().map(|id| format!("references/{id}.md")).collect();
    paths.sort();
    paths
}
fn exported(bundle: &Bundle) -> Vec<String> {
    assert_eq!(bundle.files[0].path, "SKILL.md");
    bundle.files[1..].iter().map(|f| f.path.clone()).collect()
}

#[tokio::test]
async fn pages_are_exported_only_while_their_current_version_opts_in() {
    let w = World::new().await;
    let run = async || read!(w, w.bob, export::export, export_all()).unwrap();
    let incident = w
        .page(
            w.ada,
            "incident",
            "Refund outage",
            "Meier was charged twice.",
        )
        .await;
    w.fact(incident.id, "Meier called at nine", at("2026-01-01"))
        .await;
    assert_eq!(exported(&run().await), references(&[]));
    // Naming the page is a selection, not an approval.
    let picked = SkillExportInput {
        pages: Some(vec![incident.id]),
        ..export_all()
    };
    let bundle = read!(w, w.ada, export::export, picked).unwrap();
    assert_eq!(exported(&bundle), references(&[]));
    assert!(!text(&bundle).contains("Meier") && !text(&bundle).contains("Refund outage"));

    let with = async |page: &Page, markdown: &str| {
        let markdown = markdown.into();
        w.save(
            w.ada,
            PageSaveInput {
                markdown,
                ..edit(page)
            },
        )
        .await
    };
    // Each version decides for itself, in both directions. An old approval does not count.
    let page = w.page(w.ada, "refunds", "Refunds", "Draft text.").await;
    assert_eq!(exported(&run().await), references(&[]));
    let page = with(&page, &portable("Clean text.")).await;
    let bundle = run().await;
    assert_eq!(exported(&bundle), references(&[page.id]));
    assert!(
        bundle.files[1]
            .markdown
            .contains("\n## Document\n\nClean text.\n")
    );
    assert!(bundle.files[1].markdown.contains("- Version: 2\n"));
    assert!(!text(&bundle).contains("portable") && !text(&bundle).contains("Draft text"));
    let page = with(&page, "Meier again.").await;
    assert_eq!(exported(&run().await), references(&[]));
    let page = with(&page, &portable("Clean again.")).await;
    assert_eq!(exported(&run().await), references(&[page.id]));

    // Text that differs from the stored version is not what was approved.
    w.sql("UPDATE pages SET markdown='Meier' WHERE workspace_id=$1 AND slug='refunds'")
        .await;
    assert!(!text(&run().await).contains("Meier"));
    w.sql("UPDATE pages SET rev=rev+1 WHERE workspace_id=$1 AND slug='refunds'")
        .await;
    assert_eq!(exported(&run().await), references(&[]));
    w.done().await;
}

#[tokio::test]
async fn the_portable_opt_in_is_read_strictly() {
    let w = World::new().await;
    for (i, markdown) in [
        "",
        "portable: true",
        "Text\n---\nportable: true\n---\n",
        "\n---\nportable: true\n---\n",
        " ---\nportable: true\n---\n",
        "\u{feff}---\nportable: true\n---\n",
        "----\nportable: true\n---\n",
        "---\nportable: true\n",
        "---\nportable: true\n----\n",
        "---\n---\nportable: true\n---\n",
        "---\ntitle: x\n---\nportable: true\n---\n",
        "---\ntitle: x\n--- \nportable: true\n---\n",
        "---\ntitle: x\n...\nportable: true\n---\n",
        "---\nportable: false\n---\n",
        "---\nportable:\n---\n",
        "---\nportable:true\n---\n",
        "---\nportable: \"true\"\n---\n",
        "---\nportable: true story\n---\n",
        "---\nportable: true\n  story\n---\n",
        "---\nportable: true\n\n  story\n---\n",
        "---\nportable: truest\n---\n",
        "---\nnot_portable: true\n---\n",
        "---\n# portable: true\n---\n",
        "---\nnote:\n  portable: true\n---\n",
        "---\nportable: true\nportable: false\n---\n",
        "---\nportable: false\nportable: true\n---\n",
        "---\nportable: true\n\"portable\": false\n---\n",
        "---\nportable: 'true'\n---\n",
        "---\nportable: true\nportable: true\n---\n",
        // The line belongs to a value that goes on at column zero.
        "---\nsummary: \"hello\nportable: true\nworld\"\n---\n",
        "---\nsummary: 'hello\nportable: true\nworld'\n---\n",
        "---\r\nsummary: \"hello\r\nportable: true\r\nworld\"\r\n---\r\n",
        "---\ntags: [a,\nportable: true\n]\n---\n",
        "---\nmeta: {a: b,\nportable: true\n}\n---\n",
        "---\nmeta:\n  note: \"x\nportable: true\n# \"\n---\n",
        "---\ndescription: |\n  text\n  portable: true\n---\n",
        "---\ndescription: >-\n  portable: true\n---\n",
        // Broken or ambiguous elsewhere.
        "---\nportable: true\ntitle: \"open\n---\n",
        "---\nportable: true\ntitle: 'open\n---\n",
        "---\nportable: true\ntags: [a\n---\n",
        "---\nportable: true\nmeta: {a: b\n---\n",
        "---\nportable: true\n<<: {a: b}\n---\n",
        "---\nbase: &b {a: b}\n<<: *b\nportable: true\n---\n",
        "---\nportable: true\nmeta:\n\ta: b\n---\n",
        // Keys repeated in one mapping, at any depth and in any spelling.
        "---\nmeta:\n  x: 1\n  x: 2\nportable: true\n---\n",
        "---\nmeta: {x: 1, x: 2}\nportable: true\n---\n",
        "---\nitems: [{k: 1, k: 2}]\nportable: true\n---\n",
        "---\nitems:\n- deep:\n    k: 1\n    k: 2\nportable: true\n---\n",
        "---\nmeta:\n  deep: [a, {b: {k: 1, \"k\": 2}}]\nportable: true\n---\n",
        "---\na''b: 1\n\"a''b\": 2\nportable: true\n---\n",
        "---\n'a''b': 1\n\"a'b\": 2\nportable: true\n---\n",
        // Keys that readers may take for the same one.
        "---\nmeta: {x\u{a0}: 1, \"x\u{a0}\": 2}\nportable: true\n---\n",
        "---\nmeta:\n  x\u{a0}: 1\n  \"x\u{a0}\": 2\nportable: true\n---\n",
        "---\nmeta: {11: 1, 0xB: 2}\nportable: true\n---\n",
        "---\nmeta: {013: 1, 11: 2}\nportable: true\n---\n",
        "---\nmeta:\n  11: 1\n  0xB: 2\nportable: true\n---\n",
        "---\nitems: [\"\\x78\": 1]\nportable: true\n---\n",
        // In flow collections `?` marks a key and is no part of it.
        "---\nmeta: {?x: 1, x: 2}\nportable: true\n---\n",
        "---\nmeta: {?11: 1, ?0xB: 2}\nportable: true\n---\n",
        "---\nitems: [?\"\\x78\": 1]\nportable: true\n---\n",
        "---\nportable: true\nmeta:\n  deep: [a, {b: 1,\n    ?x: 2}]\n---\n",
    ]
    .iter()
    .enumerate()
    {
        w.page(w.ada, &format!("no-{i}"), &format!("Refused {i}"), markdown)
            .await;
    }
    let accepted = [
        ("---\nportable: true\n---", ""),
        ("---\n\nportable:  true \n\n---\n\nBody\n", "Body\n"),
        ("---\rportable: true\r---\rBody", "Body\n"),
        (
            "---\nportable: true\n---\n---\nÜber: é\n---\n",
            "---\nÜber: é\n---\n",
        ),
        (
            "---\nowner: Zoë\nportable: true\ntags: [a]\n---\nBody portable: true",
            "---\nowner: Zoë\ntags: [a]\n---\nBody portable: true\n",
        ),
        ("---\nportable: true # reviewed\n---  \nBody", "Body\n"),
        (
            "---\n'a''b': 1\n\"a''b\": 2\nportable: true\n---\nBody",
            "---\n'a''b': 1\n\"a''b\": 2\n---\nBody\n",
        ),
        (
            "---\nitems: [{k: 1}, {k: 2}]\nmeta:\n  k: 1\nmore:\n- k: 1\n- k: 2\nportable: true\n---\nBody",
            "---\nitems: [{k: 1}, {k: 2}]\nmeta:\n  k: 1\nmore:\n- k: 1\n- k: 2\n---\nBody\n",
        ),
        (
            "---\nv2: a\n2026-notes: b\n\"11\": c\nitems: [k: 1, 0xB]\nportable: true\n---\nBody",
            "---\nv2: a\n2026-notes: b\n\"11\": c\nitems: [k: 1, 0xB]\n---\nBody\n",
        ),
        (
            "---\nmeta: {\"?x\": 1}\nportable: true\n---\nBody",
            "---\nmeta: {\"?x\": 1}\n---\nBody\n",
        ),
        (
            "---\nmeta: {'?x': 1, x: 2}\n?c: d\nportable: true\n---\nBody",
            "---\nmeta: {'?x': 1, x: 2}\n?c: d\n---\nBody\n",
        ),
        (
            "---\r\nowner: Zoë\r\nportable: true # ok\r\ntags:\r\n- a\r\n---\r\nBody",
            "---\nowner: Zoë\ntags:\n- a\n---\nBody\n",
        ),
        (
            "---\nüber: \"é\nportable: false\nz\"\nlist: ['b',\nc]\nportable: true\ntext: |\n  portable: true\n\n  \"x\nmeta:\n  portable: true\n---\nBödy",
            "---\nüber: \"é\nportable: false\nz\"\nlist: ['b',\nc]\ntext: |\n  portable: true\n\n  \"x\nmeta:\n  portable: true\n---\nBödy\n",
        ),
    ];
    let mut pages = Vec::new();
    for (i, (markdown, _)) in accepted.iter().enumerate() {
        pages.push(w.page(w.ada, &format!("yes-{i}"), "Yes", markdown).await.id);
    }
    let bundle = read!(w, w.bob, export::export, export_all()).unwrap();
    let all = text(&bundle);
    let refused: Vec<_> = all.lines().filter(|l| l.contains("Refused")).collect();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(exported(&bundle), references(&pages));
    for (id, (_, body)) in pages.iter().zip(accepted) {
        let path = format!("references/{id}.md");
        let file = bundle.files.iter().find(|f| f.path == path).unwrap();
        let (_, document) = file.markdown.split_once("\n## Document\n").unwrap();
        assert_eq!(document.trim(), body.trim());
    }
    w.done().await;
}

#[tokio::test]
async fn every_page_is_checked_for_its_opt_in() {
    let w = World::new().await;
    // More than are read at once, and every second one hides the flag in a value.
    w.sql(&format!(
        "WITH p AS (INSERT INTO pages(workspace_id,slug,title,markdown,purpose,owner_id,author_id)
         SELECT $1,'p-'||n,'P',CASE WHEN n%2=0 THEN E'---\\nportable: true\\n---\\nOpen'
            ELSE E'---\\na: \"\\nportable: true\\n\"\\n---\\nClosed' END,'knowledge','{ada}','{ada}'
         FROM generate_series(1,300) n RETURNING *)
         INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id,owner_id)
         SELECT workspace_id,id,rev,title,slug,markdown,author_id,owner_id FROM p",
        ada = w.ada
    ))
    .await;
    let bundle = read!(w, w.bob, export::export, export_all()).unwrap();
    let pages = exported(&bundle);
    let pages = pages.iter().filter(|path| *path != "references/index.md");
    assert_eq!(pages.count(), 150);
    assert!(!text(&bundle).contains("Closed"));
    w.done().await;
}

/// The opt-in is judged between two statements. A page that changes right there is exported
/// as the snapshot has it, or not at all if the transaction takes a new one.
#[tokio::test]
async fn a_change_during_the_export_is_not_mixed_in() {
    // The lock below would hold up the other tests.
    let (pool, admin, name) = scratch().await;
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let all = sqlx::migrate::Migrator::new(migrations).await.unwrap();
    all.run(&pool).await.unwrap();
    let w = World::seed(pool.clone()).await;
    for (repeatable, slug) in [(true, "first"), (false, "second")] {
        let page = w.page(w.ada, slug, "Page", &portable("Approved.")).await;
        w.fact(page.id, "Old fact", at("2026-01-01")).await;
        let input = SkillExportInput {
            pages: Some(vec![page.id]),
            ..export_all()
        };

        // Only the statement that builds the bundle reads facts, so it waits for the lock.
        let mut change = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE memory_facts IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *change)
            .await
            .unwrap();
        let auth = w.auth(w.bob);
        let export = async {
            let mut tx = pool.begin().await.unwrap();
            if repeatable {
                sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ,READ ONLY")
                    .execute(&mut *tx)
                    .await
                    .unwrap();
            }
            sqlx::query("SELECT set_config('role','zack_runtime',true),set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true)")
                .bind(w.workspace.to_string())
                .bind(w.bob.to_string())
                .execute(&mut *tx)
                .await
                .unwrap();
            export::export(&mut tx, auth, input).await.unwrap()
        };
        let edit = async {
            let waiting = "SELECT count(*) FROM pg_locks WHERE NOT granted AND relation='memory_facts'::regclass AND $1::uuid IS NOT NULL";
            let started = std::time::Instant::now();
            while w.number(waiting).await == 0 {
                assert!(started.elapsed().as_secs() < 20, "the export never waited");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            // The same length, so the old verdict would fit the new text.
            for sql in [
                "UPDATE pages SET rev=2,markdown=$2 WHERE id=$1",
                "INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id,owner_id)
                 SELECT workspace_id,id,2,title,slug,$2,author_id,owner_id FROM pages WHERE id=$1",
                "UPDATE memory_facts SET text='New fact' WHERE page_id=$1 AND $2<>''",
            ] {
                sqlx::query(sql)
                    .bind(page.id)
                    .bind("---\nportable: nope\n---\nWithdrawn")
                    .execute(&mut *change)
                    .await
                    .unwrap();
            }
            change.commit().await.unwrap();
        };
        let (bundle, ()) = tokio::join!(export, edit);
        let all = text(&bundle);
        assert!(!all.contains("Withdrawn") && !all.contains("New fact"));
        assert_eq!(all.contains("Approved."), repeatable);
        assert_eq!(all.contains("Old fact"), repeatable);
    }
    drop(w);
    drop_scratch(pool, admin, name).await;
}

#[tokio::test]
async fn exports_carry_only_what_a_human_reviewed() {
    let w = World::new().await;
    let steps = PageSaveInput {
        purpose: Purpose::Procedure,
        ..draft("deploy", "Deploy", &portable("Stop, deploy, start."))
    };
    let deploy = w.save(w.ada, steps).await;
    let notice = w
        .page(w.bob, "notice", "Notice", &portable("Ab Dezember 14:00."))
        .await;
    let plain = w.page(w.ada, "plain", "Raw plain", "Raw incident.").await;
    let leaky = portable("Login with password=hunter2.");
    w.page(w.ada, "leaky", "Leaky", &leaky).await;
    // Pages by an agent do not come from `page.save`, only from imports. All opt in.
    let version = async |id: Id| {
        w.sql(&format!(
            "INSERT INTO page_versions(workspace_id,page_id,rev,title,slug,markdown,author_id)
             SELECT workspace_id,id,rev,title,slug,markdown,author_id FROM pages WHERE workspace_id=$1 AND id='{id}'"
        ))
        .await;
    };
    let by_agent = async |slug: &str| {
        let id = Uuid::new_v4();
        w.sql(&format!(
            "INSERT INTO pages(workspace_id,id,slug,title,markdown,purpose,owner_id,author_id)
             VALUES ($1,'{id}','{slug}','{slug}','{}','procedure','{}','{}')",
            portable(&format!("Text {slug}")),
            w.ada,
            w.agent
        ))
        .await;
        version(id).await;
        index_page(&w, id).await;
        id
    };
    let scratch = by_agent("scratch").await;
    let approved = by_agent("approved").await;
    let decide = async |target: Id, base: i64, state: &str| {
        w.sql(&format!(
            "INSERT INTO proposals(workspace_id,kind,target_id,base_rev,op,frozen_input,author_id,reviewer_id,state,expires_at)
             VALUES ($1,'suggestion','{target}',{base},'page.save','{{}}','{}','{}','{state}',now())",
            w.agent, w.ada
        ))
        .await;
    };
    decide(approved, 0, "accepted").await;
    decide(scratch, 0, "rejected").await;
    decide(scratch, 0, "pending").await;
    decide(scratch, 1, "accepted").await;

    let record = async |actor: Id, page: Id, text: &str, source: Ref| {
        let input = FactRecordInput {
            source_ref: source,
            ..fact(page, text, at("2026-01-01"))
        };
        write!(w, actor, facts::record, input).unwrap()
    };
    let on = deploy.id;
    let cited = record(w.bob, on, "Kept cited", page_ref(&notice)).await;
    record(w.ada, on, "Kept derived", object("fact", cited.id)).await;
    record(w.ada, on, "Kept approved", object("page", approved)).await;
    // Nobody has read what an agent records, however good its source is. It does not
    // become reviewed by being cited either.
    let agent = record(w.agent, on, "Raw agent", page_ref(&notice)).await;
    record(w.agent, on, "Raw agent chain", object("fact", cited.id)).await;
    record(w.ada, on, "Raw on agent", object("fact", agent.id)).await;
    // A person's fact needs approved pages all the way.
    record(w.bob, on, "Raw scratch", object("page", scratch)).await;
    record(w.bob, on, "Raw plain source", page_ref(&plain)).await;
    let elsewhere = record(w.ada, plain.id, "Raw home", page_ref(&notice)).await;
    record(w.ada, on, "Raw via home", object("fact", elsewhere.id)).await;
    let token = ["ghp_", "16C7e42F292c6912E7"].concat();
    record(w.ada, on, &format!("Raw {token}"), page_ref(&deploy)).await;

    let run = async || read!(w, w.bob, export::export, export_all()).unwrap();
    let bundle = run().await;
    assert_eq!(
        exported(&bundle),
        references(&[deploy.id, notice.id, approved])
    );
    let all = text(&bundle);
    for kept in [
        "Stop, deploy, start.",
        "Ab Dezember 14:00.",
        "Text approved",
        "Kept cited",
        "Kept derived",
        "Kept approved",
    ] {
        assert!(all.contains(kept), "{kept}");
    }
    for gone in ["Text scratch", "hunter2", "Leaky", "Raw", &token] {
        assert!(!all.contains(gone), "{gone}");
    }
    // Naming the page does not help.
    let picked = SkillExportInput {
        pages: Some(vec![scratch, plain.id]),
        ..export_all()
    };
    let picked = read!(w, w.ada, export::export, picked).unwrap();
    assert_eq!(exported(&picked), references(&[]));
    // A review counts for one version only, even if the agent keeps the opt-in. Facts that
    // cite the page go with it.
    w.sql(&format!(
        "UPDATE pages SET rev=2,markdown='{}' WHERE workspace_id=$1 AND id='{approved}'",
        portable("Unread")
    ))
    .await;
    version(approved).await;
    let bundle = run().await;
    assert_eq!(exported(&bundle), references(&[deploy.id, notice.id]));
    assert!(!text(&bundle).contains("Unread") && !text(&bundle).contains("Kept approved"));
    // A person who saves the agent's page with its opt-in has reviewed the page and what
    // people recorded from it, but not the agent's facts.
    let page = read!(w, w.ada, pages::get, get(object("page", scratch))).unwrap();
    w.save(w.ada, edit(&page)).await;
    let bundle = run().await;
    assert_eq!(
        exported(&bundle),
        references(&[deploy.id, notice.id, scratch])
    );
    assert!(text(&bundle).contains("Raw scratch") && !text(&bundle).contains("Raw agent"));
    // Once a source stops being portable, its facts stop too.
    let closed = PageSaveInput {
        markdown: "Ab Dezember 14:00.".into(),
        ..edit(&notice)
    };
    w.save(w.ada, closed).await;
    let bundle = run().await;
    assert_eq!(exported(&bundle), references(&[deploy.id, scratch]));
    assert!(!text(&bundle).contains("Kept cited") && !text(&bundle).contains("Kept derived"));
    w.done().await;
}
async fn index_page(w: &World, id: Id) {
    let mut tx = w.begin(w.ada, false).await;
    index::refresh(&mut tx, w.workspace, EntityKind::Page, id)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
