//! One workspace, two people and the real model, for the tests about search.
#![allow(dead_code)]
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{
    PgPool, Postgres, Transaction,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{path::Path, str::FromStr, sync::Arc, time::Duration};
use tokio::time::Instant;
use zack_core::{Core, Envelope, Output, Principal};
use zack_embed::Embedder;
use zack_memory::meaning::{Model, READ, prepare};
use zack_proto::{Id, Kind, operation};

#[path = "../../../zack-core/tests/common/mod.rs"]
mod common;

pub const CITIES: [&str; 10] = [
    "Bremen", "Bristol", "Leipzig", "Glasgow", "Mainz", "Sydney", "Potsdam", "Denver", "Kiel",
    "Leeds",
];
/// Title, text, and the question for one of the ten cities. The first ten use the words
/// of the page, the next ten other words, the last ten the other language.
pub const OFFICE: &str = include_str!("office.txt");

#[derive(Deserialize)]
pub struct Questions {
    pub long: Vec<Long>,
    pub nothing: Vec<String>,
    pub missing: Vec<String>,
    /// Written by a reviewer who did not know the code: thirty records with a question each,
    /// and twenty questions none of them answers.
    pub records: Vec<Record>,
    pub unanswered: Vec<String>,
}
#[derive(Deserialize)]
pub struct Record {
    pub kind: String,
    #[serde(default)]
    pub title: String,
    /// The place of the issue a comment belongs to.
    pub on: Option<usize>,
    pub text: String,
    pub q: String,
}
#[derive(Deserialize)]
pub struct Long {
    pub q: String,
    pub page: String,
    pub answer: String,
}

/// Shown in the log of a passing run too, where the numbers are read.
pub fn say(line: String) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "search: {line}");
}
pub fn questions() -> Questions {
    serde_json::from_str(include_str!("questions.json")).unwrap()
}
/// Name, title and text of the eight long pages.
pub fn long_pages() -> Vec<(String, String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/search/pages");
    let read = |file: std::io::Result<std::fs::DirEntry>| {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let title = text.lines().next().unwrap().trim_start_matches("# ");
        let name = path.file_stem().unwrap().to_str().unwrap();
        (name.to_owned(), title.to_owned(), text)
    };
    let mut pages: Vec<_> = std::fs::read_dir(folder).unwrap().map(read).collect();
    pages.sort();
    pages
}

pub struct World {
    pub admin: PgPool,
    pub core: Arc<Core>,
    /// Owns every page.
    pub ada: Principal,
    /// Asks. Sees what is shared and nothing else.
    pub bob: Principal,
}
impl World {
    pub async fn new() -> Self {
        let url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
        Self::at(PgConnectOptions::from_str(&url).unwrap()).await
    }
    pub async fn at(database: PgConnectOptions) -> Self {
        let admin = PgPool::connect_with(database.clone())
            .await
            .expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&admin, &migrations)
            .await
            .unwrap();
        let ada = common::workspace(&admin).await;
        let (actor, connection): (Id, Id) = sqlx::query_as(
            "WITH a AS (INSERT INTO actors(workspace_id,name,handle,kind) VALUES($1,'Bob','bob','human') RETURNING id)
             INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key)
             SELECT $1,a.id,'test','test','' FROM a RETURNING actor_id,id",
        )
        .bind(ada.workspace)
        .fetch_one(&admin)
        .await
        .unwrap();
        let bob = Principal {
            actor,
            connection,
            ..ada
        };
        let options = database.options([("role", "zack_runtime")]);
        let pool = PgPoolOptions::new()
            .max_connections(6)
            .connect_with(options)
            .await
            .unwrap();
        let mut core = Core::new(pool, None);
        core.pgvector_enabled = true;
        Self {
            admin,
            core: Arc::new(core),
            ada,
            bob,
        }
    }
    pub async fn call(&self, who: Principal, op: &str, input: Value) -> Value {
        let operation = operation(op).unwrap();
        let input = operation
            .parse(input.to_string().as_bytes(), who.private)
            .unwrap();
        let envelope = Envelope {
            input,
            idempotency_key: (operation.kind != Kind::Read).then(|| Id::new_v4().to_string()),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        match self.core.dispatch(who, envelope, deadline).await {
            Ok(Output::Public(value)) => value,
            Ok(_) => panic!("{op} answered with a secret"),
            Err(error) => panic!("{op}: {error:?}"),
        }
    }
    pub async fn sql(&self, sql: &str) {
        let query = sqlx::query(sql).bind(self.ada.workspace);
        query.execute(&self.admin).await.unwrap();
    }
    /// Saves a shared record. A comment names its issue instead of a title.
    pub async fn save(&self, kind: &str, id: Id, project: Id, title: &str, text: &str) -> String {
        let shared = "workspace";
        let (op, input) = match kind {
            "page" => (
                "page.save",
                json!({"id":id,"expected":"0","slug":format!("p-{id}"),"title":title,"markdown":text,
                       "purpose":"knowledge","scope":shared}),
            ),
            "issue" => (
                "issue.create",
                json!({"id":id,"mode":"commit","fields":{"title":title,"body":text,"project":project}}),
            ),
            "comment" => ("issue.comment", json!({"id":id,"issue":title,"body":text})),
            "contact" => (
                "contact.save",
                json!({"id":id,"expected":"0","name":title,"project":project,"scope":shared}),
            ),
            "project" => (
                "project.save",
                json!({"id":id,"expected":"0","name":title,"slug":format!("p-{id}"),"tier":"firma",
                       "health":"unknown","archived":false}),
            ),
            _ => panic!("{kind}"),
        };
        self.call(self.ada, op, input).await;
        if kind == "contact" {
            let note = json!({"id":Id::new_v4(),"expected":"0","contact":id,"text":text});
            self.call(self.ada, "note.save", note).await;
        }
        format!("{kind}:{id}")
    }
    pub async fn page(&self, scope: &str, title: &str, text: &str) -> String {
        let id = Id::new_v4();
        let slug = format!("p-{id}");
        self.call(
            self.ada,
            "page.save",
            json!({"id":id,"expected":"0","slug":slug,"title":title,"markdown":text,
                   "purpose":"knowledge","scope":scope}),
        )
        .await;
        format!("page:{id}")
    }
    pub async fn fact(&self, page: &str, text: &str) {
        self.call(
            self.ada,
            "fact.record",
            json!({"id":Id::new_v4(),"page":page.trim_start_matches("page:"),"kind":"fact","text":text,
                   "source_ref":page,"valid_from":"2026-01-01T00:00:00Z"}),
        )
        .await;
    }
    pub async fn ask(&self, query: &str) -> Vec<Value> {
        let found = self.answer(query).await;
        found["items"].as_array().unwrap().clone()
    }
    pub async fn answer(&self, query: &str) -> Value {
        let input = json!({"query":query,"limit":10});
        self.call(self.bob, "search", input).await
    }
    pub async fn teardown(self) {
        let sql = "SELECT table_name::text FROM information_schema.columns c JOIN information_schema.tables t
             USING (table_schema,table_name) WHERE table_schema='public' AND column_name='workspace_id' AND table_type='BASE TABLE'";
        let tables: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(&self.admin)
            .await
            .unwrap();
        let mut tx = self.admin.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        for table in tables {
            sqlx::query(&format!("DELETE FROM {table} WHERE workspace_id=$1"))
                .bind(self.ada.workspace)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        sqlx::query("DELETE FROM workspaces WHERE id=$1")
            .bind(self.ada.workspace)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
}

pub fn model() -> Option<Embedder> {
    let Some(dir) = std::env::var_os("ZACK_SEARCH_MODEL_DIR") else {
        assert!(
            std::env::var_os("ZACK_SEARCH_MODEL_REQUIRED").is_none(),
            "the model files are missing"
        );
        eprintln!("skipped, ZACK_SEARCH_MODEL_DIR is not set");
        return None;
    };
    Some(Embedder::load(Path::new(&dir), 2).unwrap_or_else(|e| panic!("{e}")))
}

/// Writes `count` more copies of the texts, each under a title of its own, with the passages
/// and vectors the server would have made. A little noise tells the vectors apart, as other
/// texts would be.
pub async fn copies(
    tx: &mut Transaction<'_, Postgres>,
    w: &World,
    model: &dyn Model,
    kind: &str,
    texts: &[(String, String)],
    count: usize,
) {
    let sql = "SELECT count(*) FROM memory_entities WHERE workspace_id=$1 AND kind=$2";
    let there: i64 = sqlx::query_scalar(sql)
        .bind(w.ada.workspace)
        .bind(kind)
        .fetch_one(&mut **tx)
        .await
        .unwrap();
    let (mut content, mut vectors, mut from) = (vec![], vec![], vec![]);
    for (n, (title, body)) in texts.iter().enumerate() {
        for (text, vector) in prepare(model, title, body).unwrap() {
            content.push(text);
            vectors.push(vector.unwrap());
            from.push(n as i32);
        }
    }
    let vectors: Vec<String> = vectors.iter().map(|v| format!("{v:?}")).collect();
    let (titles, bodies): (Vec<_>, Vec<_>) = texts.iter().cloned().unzip();
    let target = match kind {
        "page" => {
            "INSERT INTO pages(workspace_id,id,slug,owner_id,author_id,scope,purpose,title,markdown)
             SELECT $1,id,'speed-'||n,$2,$2,CASE WHEN n%7=0 THEN 'private' ELSE 'workspace' END,'knowledge',title,body FROM made"
        }
        _ => {
            "INSERT INTO issues(workspace_id,id,number,creator_id,scope,title,body)
             SELECT $1,id,100000+n,$2,CASE WHEN n%7=0 THEN 'private' ELSE 'workspace' END,title,body FROM made"
        }
    };
    sqlx::query(&format!(
        r"WITH text AS (SELECT * FROM unnest($3::text[],$4::text[]) WITH ORDINALITY t(title,body,n)),
         made AS MATERIALIZED (SELECT gen_random_uuid() AS id,gen_random_uuid() AS entity,gen_random_uuid() AS doc,
                c.n,t.n-1 AS origin,t.title||' '||c.n AS title,t.body
            FROM generate_series($11+1,$11+$5::int) c(n) JOIN text t ON t.n=1+c.n%cardinality($3::text[])),
         target AS ({target}),
         entity AS (INSERT INTO memory_entities(workspace_id,id,kind,object_id,display_name,canonical_ref)
            SELECT $1,entity,$6,id,title,$6||':'||id FROM made),
         doc AS (INSERT INTO search_documents(workspace_id,id,entity_id,source_rev,title,normalized_text,content_digest)
            SELECT $1,doc,entity,1,title,lower(regexp_replace(normalize(body),'\s+',' ','g')),'' FROM made)
         INSERT INTO search_passages(workspace_id,document_id,ordinal,model,content,embedding,digest)
            SELECT $1,m.doc,row_number() OVER (PARTITION BY m.doc ORDER BY p.n)-1,$7,p.content,
                l2_normalize(p.embedding::vector+(SELECT array_agg((random()-0.5)*0.01)::vector FROM generate_series(1,384) WHERE m.n>0)),
                (SELECT {READ} FROM (SELECT m.title,m.body) o)
            FROM made m JOIN unnest($8::int[],$9::text[],$10::text[]) WITH ORDINALITY p(origin,content,embedding,n) USING (origin)"
    ))
    .bind(w.ada.workspace)
    .bind(w.ada.actor)
    .bind(titles)
    .bind(bodies)
    .bind(count as i32)
    .bind(kind)
    .bind(model.name())
    .bind(from)
    .bind(content)
    .bind(vectors)
    .bind(there as i32)
    .execute(&mut **tx)
    .await
    .unwrap();
}

/// Adds this many issues and long pages to the workspace, as an import does.
/// Returns questions about them.
pub async fn large(
    w: &World,
    model: &dyn Model,
    issue_count: usize,
    page_count: usize,
) -> Vec<String> {
    let mut asked = vec![];
    let mut issues = vec![];
    for (i, line) in OFFICE.lines().enumerate() {
        let [title, text, question] = line.split('|').collect::<Vec<_>>()[..] else {
            panic!("{line}")
        };
        // A question, a title and one word of it.
        asked.push(question.to_owned());
        asked.push(format!("{} {title}", CITIES[0]));
        asked.push(title.split(' ').next().unwrap().to_owned());
        for city in &CITIES[..3] {
            let text = format!("{city} — {}", text.replace("{x}", &i.to_string()));
            issues.push((format!("{city} {title}"), text));
        }
    }
    let pages: Vec<_> = long_pages().into_iter().map(|p| (p.1, p.2)).collect();
    let mut tx = w.admin.begin().await.unwrap();
    // The rows need no triggers, and none of them is about search.
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    copies(&mut tx, w, model, "issue", &issues, issue_count).await;
    copies(&mut tx, w, model, "page", &pages, page_count).await;
    // Without triggers, the lookup tables are filled as migration 0022 does.
    for sql in [
        "INSERT INTO search_sources(workspace_id,kind,object_id,rev,document_rev)
            SELECT workspace_id,kind,object_id,1,1 FROM memory_entities WHERE workspace_id=$1
            ON CONFLICT DO NOTHING",
        "INSERT INTO search_postings SELECT d.workspace_id,d.id,zack_search_terms(d)
            FROM search_documents d WHERE d.workspace_id=$1
            AND NOT EXISTS (SELECT FROM search_postings p WHERE p.workspace_id=$1 AND p.document_id=d.id)",
    ] {
        sqlx::query(sql)
            .bind(w.ada.workspace)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    asked
}

/// How many entries of each index about search were read since the database began, most first.
/// It ends the connections of `w`, because Postgres counts what a connection read when it ends.
pub async fn reads(w: &World) -> Vec<(String, i64)> {
    w.core.pool.close().await;
    let mut last = vec![];
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let now: Vec<(String, i64)> = sqlx::query_as(
            "SELECT indexrelname::text,idx_tup_read FROM pg_stat_user_indexes
             WHERE relname IN ('memory_entities','search_documents','issues','pages','search_passages')
             ORDER BY idx_tup_read DESC,indexrelname LIMIT 5",
        )
        .fetch_all(&w.admin)
        .await
        .unwrap();
        if now == last {
            return now;
        }
        last = now;
    }
}
