//! What somebody may not see leaves no trace in what they find: no place in the order,
//! no score, no count, no excerpt, no cursor. Written before the ranking it guards.
//! And a passage never speaks for another text than the one it was made from.
//! The model is a small deterministic stand-in, so this runs without the model file.
use sqlx::PgPool;
use std::path::Path;
use uuid::Uuid;
use zack_memory::{
    Tx, index,
    meaning::{self, Model, Question, Source},
    search,
};
use zack_proto::*;

/// Shared letter triples mean closeness.
struct Triples;
impl Model for Triples {
    fn name(&self) -> &str {
        "triples"
    }
    fn floor(&self) -> f32 {
        0.05
    }
    fn embed(&self, text: &str) -> Option<Vec<f32>> {
        let mut out = vec![0f32; 384];
        let letters: Vec<char> = text.to_lowercase().chars().collect();
        for w in letters.windows(3) {
            let hash = w.iter().fold(7usize, |h, c| {
                h.wrapping_mul(1_000_003).wrapping_add(*c as usize)
            });
            out[hash % 384] += 1.0;
        }
        Some(out)
    }
}

struct World {
    pool: PgPool,
    workspace: Id,
    ada: Id,
    bob: Id,
    agent: Id,
}
impl World {
    async fn new() -> Self {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
        let pool = PgPool::connect(&url).await.expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        let migrator = sqlx::migrate::Migrator::new(migrations).await.unwrap();
        migrator.run(&pool).await.unwrap();
        let [workspace, ada, bob, agent] = std::array::from_fn(|_| Uuid::new_v4());
        let w = Self {
            pool,
            workspace,
            ada,
            bob,
            agent,
        };
        w.sql("INSERT INTO workspaces(id,slug) VALUES ($1,$1::text)")
            .await;
        w.sql(&format!(
            "INSERT INTO actors(workspace_id,id,name,handle,kind,owner_id) VALUES
             ($1,'{ada}','Ada','ada','human',NULL),($1,'{bob}','Bob','bob','human',NULL),
             ($1,'{agent}','Helper','helper','agent','{ada}')"
        ))
        .await;
        w
    }
    async fn sql(&self, sql: &str) {
        let query = sqlx::query(sql).bind(self.workspace);
        query.execute(&self.pool).await.unwrap();
    }
    async fn begin(&self, actor: Id, read_only: bool) -> Tx<'static> {
        let mut tx = self.pool.begin().await.unwrap();
        if read_only {
            let mode = "SET TRANSACTION READ ONLY";
            sqlx::query(mode).execute(&mut *tx).await.unwrap();
        }
        sqlx::query("SELECT set_config('role','zack_runtime',true),set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true)")
            .bind(self.workspace.to_string())
            .bind(actor.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx
    }
    async fn page(&self, owner: Id, scope: &str, title: &str, text: &str) -> Id {
        let id = Uuid::new_v4();
        self.sql(&format!(
            "INSERT INTO pages(workspace_id,id,slug,title,markdown,purpose,scope,owner_id,author_id)
             VALUES ($1,'{id}','{id}','{title}','{text}','knowledge','{scope}','{owner}','{owner}')"
        ))
        .await;
        id
    }
    /// Brings the index and every missing vector up to date, like the server does.
    async fn settle(&self, objects: &[(EntityKind, Id)]) {
        self.refresh(objects).await;
        while self.read(16).await > 0 {}
    }
    /// Brings the index up to date, as every write does.
    async fn refresh(&self, objects: &[(EntityKind, Id)]) {
        let mut tx = self.begin(self.ada, false).await;
        for (kind, id) in objects {
            index::refresh(&mut tx, self.workspace, *kind, *id)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
    }
    async fn waiting(&self, limit: i64) -> Vec<Source> {
        let mut tx = self.begin(Id::nil(), false).await;
        meaning::pending(&mut tx, self.workspace, limit)
            .await
            .unwrap()
    }
    async fn store(&self, source: &Source) -> bool {
        let ready = meaning::prepare(&Triples, &source.title, &source.body).unwrap();
        let mut tx = self.begin(Id::nil(), false).await;
        let stored = meaning::store(&mut tx, self.workspace, "triples", source, &ready)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        stored
    }
    /// What a start of the server puts on the list.
    async fn renew(&self) -> usize {
        let mut tx = self.begin(Id::nil(), false).await;
        meaning::renew(&mut tx, self.workspace, "triples")
            .await
            .unwrap();
        tx.commit().await.unwrap();
        self.waiting(50).await.len()
    }
    async fn read(&self, limit: i64) -> usize {
        let waiting = self.waiting(limit).await;
        for source in &waiting {
            self.store(source).await;
        }
        waiting.len()
    }
    async fn ask(&self, actor: Id, input: SearchInput) -> SearchOutput {
        let auth = AuthContext {
            workspace: self.workspace,
            actor,
            connection: Id::nil(),
            private: false,
        };
        let question = Question::new(&Triples, &input).expect("a question with words");
        let mut tx = self.begin(actor, true).await;
        search::search(&mut tx, auth, input, Some(&question))
            .await
            .unwrap()
    }
    /// Everything `actor` can observe over several queries and page sizes, except the
    /// signature part of cursors, which names the connection and not the data.
    async fn view(&self, actor: Id) -> Vec<String> {
        let mut seen = vec![];
        for text in QUESTIONS {
            for limit in [3, 50] {
                let mut input = question(text, limit);
                for _ in 0..4 {
                    let page = self.ask(actor, input.clone()).await;
                    seen.push(format!(
                        "{text} {limit} {} {}",
                        page.total_count,
                        serde_json::to_string(&page.items).unwrap()
                    ));
                    let Some(cursor) = page.cursor else { break };
                    input.cursor = Some(cursor);
                }
            }
        }
        seen
    }
    async fn done(self) {
        let mut tx = self.pool.begin().await.unwrap();
        // Versions of pages cannot be deleted otherwise.
        let mode = "SET LOCAL session_replication_role=replica";
        sqlx::query(mode).execute(&mut *tx).await.unwrap();
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT c.table_name::text FROM information_schema.columns c JOIN information_schema.tables t
             USING (table_schema,table_name) WHERE c.table_schema='public' AND c.column_name='workspace_id'
             AND t.table_type='BASE TABLE'",
        )
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        let mut all: Vec<_> = tables
            .iter()
            .map(|t| format!("DELETE FROM {t} WHERE workspace_id=$1"))
            .collect();
        all.push("DELETE FROM workspaces WHERE id=$1".into());
        for sql in all {
            let query = sqlx::query(&sql).bind(self.workspace);
            query.execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }
}

const QUESTIONS: [&str; 5] = [
    "Abfindung Teamleitung",
    "Wie hoch ist die Abfindung für die Teamleitung?",
    "Kantine",
    "Welche Regeln gelten am Standort?",
    // Misspelled, so letters are compared as well.
    "Abfindnug Kantne",
];
fn question(text: &str, limit: u32) -> SearchInput {
    serde_json::from_value(serde_json::json!({"query": text, "limit": limit})).unwrap()
}

#[tokio::test]
async fn mixed_words_count_even_when_the_model_reads_the_page() {
    let w = World::new().await;
    let page = w
        .page(
            w.ada,
            "workspace",
            "Release",
            "We deployed containers. Проверили отчеты сборки.",
        )
        .await;
    let ask = async || {
        let answer = w
            .ask(w.bob, question("deploying container отчётов сборка", 5))
            .await;
        let hit = &answer.items[0];
        assert_eq!(hit.source.r#ref.to_string(), format!("page:{page}"));
        assert!(hit.excerpt.contains("**отчеты**"), "{}", hit.excerpt);
        // A match by words counts twice, even without matching the spelling.
        assert!(hit.rrf >= 2.0 / 61.0);
    };
    ask().await;
    w.settle(&[(EntityKind::Page, page)]).await;
    ask().await;
    w.done().await;
}

#[tokio::test]
async fn private_content_changes_nothing_for_others() {
    let w = World::new().await;
    let mut open = vec![];
    for n in 0..12 {
        let text = format!("Regel {n} am Standort. Die Kantine öffnet um {n} Uhr.");
        let title = format!("Standort {n}");
        open.push((
            EntityKind::Page,
            w.page(w.ada, "workspace", &title, &text).await,
        ));
    }
    let near = "Die Abfindungen der Teamleiter regelt der Vorstand.";
    open.push((
        EntityKind::Page,
        w.page(w.bob, "workspace", "Vorstand", near).await,
    ));
    w.settle(&open).await;
    // Written without a search document. Its words are found all the same.
    let unread = Uuid::new_v4();
    w.sql(&format!(
        "INSERT INTO issues(workspace_id,id,number,title,body,creator_id)
         VALUES ($1,'{unread}',2,'Schrankwand','Regeln am Standort','{}')",
        w.bob
    ))
    .await;
    let found = w.ask(w.bob, question("Schrankwand", 5)).await;
    assert_eq!(
        found.items[0].source.r#ref.to_string(),
        format!("issue:{unread}")
    );
    let (bob, agent) = (w.view(w.bob).await, w.view(w.agent).await);
    assert!(bob[0].contains("Vorstand"), "{}", bob[0]);

    // More private pages than are looked up at first, each a better match than anything open.
    let mut hidden = vec![];
    for n in 0..330 {
        let text = format!("Abfindung Teamleitung {n}. Regeln am Standort, Kantine.");
        let id = w.page(w.ada, "private", "Abfindung Teamleitung", &text);
        hidden.push((EntityKind::Page, id.await));
    }
    // The siblings: a private issue with its comment, a private fact on an open page,
    // and an open fact whose source is private.
    let (issue, comment) = (Uuid::new_v4(), Uuid::new_v4());
    w.sql(&format!(
        "INSERT INTO issues(workspace_id,id,number,title,body,scope,creator_id)
         VALUES ($1,'{issue}',1,'Abfindung Teamleitung','Regeln am Standort','private','{}')",
        w.ada
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body)
         VALUES ($1,'{comment}','{issue}','{}','Abfindung Teamleitung, Kantine')",
        w.ada
    ))
    .await;
    hidden.extend([(EntityKind::Issue, issue), (EntityKind::Comment, comment)]);
    // A note inherits the privacy of its contact.
    let (project, contact, note) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    w.sql(&format!(
        "INSERT INTO projects(workspace_id,id,slug,name,tier,archived_at)
             VALUES ($1,'{project}','leute','Leute','firma',now())"
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO contacts(workspace_id,id,project_id,creator_id,scope,name)
         VALUES ($1,'{contact}','{project}','{}','private','Kantine Standort')",
        w.ada
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO contact_notes(workspace_id,id,contact_id,contacts,author_id,kind,at,text)
         VALUES ($1,'{note}','{contact}',ARRAY['{contact}'::uuid],'{}','meeting',now(),'Abfindung Teamleitung, Regeln am Standort')",
        w.ada
    ))
    .await;
    hidden.extend([
        (EntityKind::Contact, contact),
        (EntityKind::ContactNote, note),
    ]);
    let private_page = hidden[0].1;
    for (scope, source) in [("private", open[0].1), ("workspace", private_page)] {
        let id = Uuid::new_v4();
        w.sql(&format!(
            "INSERT INTO memory_facts(workspace_id,id,page_id,kind,text,source_ref,valid_from,scope,owner_id,author_id)
             VALUES ($1,'{id}','{}','fact','Abfindung Teamleitung am Standort','page:{source}','2026-01-01','{scope}','{ada}','{ada}')",
            open[0].1,
            ada = w.ada
        ))
        .await;
        hidden.push((EntityKind::Fact, id));
    }
    w.settle(&hidden).await;
    let read: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT e.kind FROM memory_entities e JOIN search_documents d ON d.workspace_id=$1 AND d.entity_id=e.id
         JOIN search_passages p ON p.workspace_id=$1 AND p.document_id=d.id
         WHERE e.workspace_id=$1 AND p.embedding IS NOT NULL ORDER BY 1",
    )
    .bind(w.workspace)
    .fetch_all(&w.pool)
    .await
    .unwrap();
    assert_eq!(
        read,
        [
            "comment",
            "contact",
            "contact_note",
            "fact",
            "issue",
            "page"
        ]
    );
    // A private issue without a search document yet.
    w.sql(&format!(
        "INSERT INTO issues(workspace_id,id,number,title,body,scope,creator_id)
         VALUES ($1,'{}',3,'Kantine','Abfindung Teamleitung, Regeln am Standort','private','{}')",
        Uuid::new_v4(),
        w.ada
    ))
    .await;
    // And a private page the model has not read yet.
    let text = "Abfindung Teamleitung, Kantine, Regeln am Standort";
    let late = w.page(w.ada, "private", "Kantine", text).await;
    w.refresh(&[(EntityKind::Page, late)]).await;

    // The trap is real: the owner finds the private pages first.
    let own = w.ask(w.ada, question(QUESTIONS[0], 5)).await;
    assert!(
        own.items
            .iter()
            .all(|h| h.excerpt.contains("Abfindung") && h.title.starts_with("Abfindung"))
    );
    let mut contacts = question(QUESTIONS[1], 5);
    contacts.kinds = Some(vec![EntityKind::ContactNote]);
    let own = w.ask(w.ada, contacts).await;
    assert_eq!(own.total_count, 1);
    assert!(own.items[0].excerpt.contains("Abfindung"));
    for (who, actor, before) in [
        ("somebody else", w.bob, bob),
        ("an agent without a grant", w.agent, agent),
    ] {
        let after = w.view(actor).await;
        assert_eq!(after.len(), before.len(), "{who}");
        for (a, b) in after.iter().zip(&before) {
            assert_eq!(a, b, "{who}");
        }
    }

    // Closing an open page takes effect with the next question, vectors included.
    let (_, vorstand) = open[12];
    w.sql(&format!(
        "UPDATE pages SET scope='private',owner_id='{}' WHERE workspace_id=$1 AND id='{vorstand}'",
        w.ada
    ))
    .await;
    assert!(!w.view(w.bob).await.concat().contains("Vorstand"));
    w.done().await;
}

/// No moment in between: right after an edit the old passage is gone, whether or not the model
/// has read the new text.
#[tokio::test]
async fn a_passage_counts_only_for_the_text_it_was_made_from() {
    let w = World::new().await;
    let limit = "Output must stay below 7 MW.";
    let page = w.page(w.ada, "workspace", "Calibrate", limit).await;
    let (issue, comment, fact) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let zoo = w.page(w.ada, "workspace", "Elephants at the zoo", "").await;
    w.sql(&format!(
        "INSERT INTO issues(workspace_id,id,number,title,body,creator_id)
         VALUES ($1,'{issue}',1,'Feeding elephants','Open Monday.','{}')",
        w.ada
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES ($1,'{comment}','{issue}','{}','Done.')",
        w.ada
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO memory_facts(workspace_id,id,page_id,kind,text,source_ref,valid_from,owner_id,author_id)
         VALUES ($1,'{fact}','{zoo}','fact','Closed.','page:{zoo}','2026-01-01','{0}','{0}')",
        w.ada
    ))
    .await;
    let all = [
        (EntityKind::Page, page),
        (EntityKind::Page, zoo),
        (EntityKind::Issue, issue),
        (EntityKind::Comment, comment),
        (EntityKind::Fact, fact),
    ];
    w.settle(&all).await;
    let ask = async |text: &str, kind: EntityKind| {
        let mut input = question(text, 20);
        input.kinds = Some(vec![kind]);
        w.ask(w.bob, input).await.items
    };
    let calibrate = async || ask("Calibrate", EntityKind::Page).await[0].excerpt.clone();
    assert_eq!(calibrate().await, limit);

    // Only the case of one letter, which every index folds away.
    let edit = async |text: &str| {
        w.sql(&format!(
            "UPDATE pages SET markdown='{text}',rev=rev+1 WHERE workspace_id=$1 AND id='{page}'"
        ))
        .await;
    };
    let less = "Output must stay below 7 mW.";
    edit(less).await;
    assert_eq!(calibrate().await, less, "before the index has seen it");
    w.refresh(&[(EntityKind::Page, page)]).await;
    assert_eq!(calibrate().await, less, "before the model has read it");
    let before = w.waiting(1).await;
    assert_eq!(before[0].body, less, "what was just written comes first");
    // Changed again while the model reads.
    let last = "Output must stay below 9 mW.";
    edit(last).await;
    w.refresh(&[(EntityKind::Page, page)]).await;
    w.store(&before[0]).await;
    assert_eq!(calibrate().await, last, "an answer that came too late");
    while w.read(16).await > 0 {}
    assert_eq!(calibrate().await, last);

    // A comment and a fact are read with a title that is not theirs.
    let elephants = "elephants zoo";
    for (kind, table, id, old) in [
        (EntityKind::Comment, "issues", issue, "Feeding elephants"),
        (EntityKind::Fact, "pages", zoo, "Elephants at the zoo"),
    ] {
        assert_eq!(ask(elephants, kind).await.len(), 1, "{kind:?}");
        let rename = async |title: &str| {
            w.sql(&format!(
                "UPDATE {table} SET title='{title}',rev=rev+1 WHERE workspace_id=$1 AND id='{id}'"
            ))
            .await;
        };
        rename("Ledger review").await;
        assert_eq!(ask(elephants, kind).await, [], "{kind:?} right after");
        while w.read(16).await > 0 {}
        assert_eq!(ask(elephants, kind).await, [], "{kind:?} read again");
        assert_eq!(ask("Ledger review", kind).await.len(), 1, "{kind:?}");
        rename(old).await;
    }

    // Rows of a server that wrote no digest are read again, behind what is new.
    while w.read(16).await > 0 {}
    w.sql("UPDATE search_passages SET digest=NULL WHERE workspace_id=$1")
        .await;
    assert_eq!(calibrate().await, last, "shown from the page itself");
    w.renew().await;
    let new = w.page(w.ada, "workspace", "New", "Just written.").await;
    w.refresh(&[(EntityKind::Page, new)]).await;
    let waiting = w.waiting(50).await;
    assert_eq!(waiting.len(), 6);
    assert_eq!(waiting[0].body, "Just written.");
    w.done().await;
}

/// Two servers read the same list. The one that began with an older text and ends last must not
/// write it over the newer one, and what is wrong already is found by the next start.
#[tokio::test]
async fn a_slower_server_leaves_the_newer_result_alone() {
    let w = World::new().await;
    let (issue, comment, fact) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let zoo = w.page(w.ada, "workspace", "Elephants at the zoo", "").await;
    w.sql(&format!(
        "INSERT INTO issues(workspace_id,id,number,title,body,creator_id) VALUES ($1,'{issue}',1,'Feeding elephants','','{}')",
        w.ada
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO comments(workspace_id,id,issue_id,author_id,body) VALUES ($1,'{comment}','{issue}','{}','Done.')",
        w.ada
    ))
    .await;
    w.sql(&format!(
        "INSERT INTO memory_facts(workspace_id,id,page_id,kind,text,source_ref,valid_from,owner_id,author_id)
         VALUES ($1,'{fact}','{zoo}','fact','Closed.','page:{zoo}','2026-01-01','{0}','{0}')",
        w.ada
    ))
    .await;
    let all = [
        (EntityKind::Page, zoo),
        (EntityKind::Issue, issue),
        (EntityKind::Comment, comment),
        (EntityKind::Fact, fact),
    ];
    w.refresh(&all).await;
    let found = async |when: &str| {
        for kind in [EntityKind::Comment, EntityKind::Fact] {
            let mut input = question("Ledger review", 20);
            input.kinds = Some(vec![kind]);
            let hits = w.ask(w.bob, input).await.total_count;
            assert_eq!(hits, 1, "{kind:?} {when}");
        }
    };

    let slow = w.waiting(50).await;
    assert_eq!(slow.len(), 4);
    for (table, id) in [("issues", issue), ("pages", zoo)] {
        w.sql(&format!(
            "UPDATE {table} SET title='Ledger review',rev=rev+1 WHERE workspace_id=$1 AND id='{id}'"
        ))
        .await;
    }
    w.refresh(&all[..2]).await;
    // Both servers have the new version, one of them is done with it first.
    let same = w.waiting(50).await;
    while w.read(16).await > 0 {}
    found("after the faster server").await;
    for source in slow.iter().chain(&same) {
        assert!(!w.store(source).await, "written twice");
        found("after the slower server").await;
    }
    assert_eq!(w.renew().await, 0, "nothing is wrong");

    // As an overtaken server left it before this was checked.
    w.sql("UPDATE search_passages SET digest=sha256('another text') WHERE workspace_id=$1")
        .await;
    assert_eq!(w.renew().await, 4);
    while w.read(16).await > 0 {}
    found("after the next start").await;
    w.done().await;
}

/// The way through the search depends on the typed text alone. If it asked whether the issue
/// exists, the answer to a number would tell that a private one does.
#[test]
fn a_number_is_never_a_question() {
    for (query, asks) in [
        ("ZCK-42", false),
        ("zck-42", false),
        ("ZCK-42 screws", true),
    ] {
        let input = SearchInput {
            query: query.into(),
            project: None,
            kinds: None,
            as_of: None,
            limit: None,
            cursor: None,
        };
        assert_eq!(Question::new(&Triples, &input).is_some(), asks, "{query}");
    }
}
