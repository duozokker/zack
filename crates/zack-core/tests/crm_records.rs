//! People, companies and what was said with them, through the dispatcher against Postgres. Requests
//! run as the runtime role, so row security is part of every assertion.
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{path::Path, time::Duration};
use tokio::time::Instant;
use zack_core::{
    Core, Envelope, Output, Principal,
    access::{PRIVATE_SCOPE, Said, explained, said, wrong_field},
    sweep,
};
use zack_proto::{ErrorCode::*, *};
use zack_vault::VaultRoot;

mod common;

fn url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into())
}
fn id() -> String {
    Id::new_v4().to_string()
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}
fn ago(minutes: i64) -> String {
    let at = chrono::Utc::now() - chrono::Duration::minutes(minutes);
    at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

struct World {
    admin: PgPool,
    core: Core,
    ws: Id,
    ada: Principal,
    /// Reads what Ada keeps private.
    agent: Principal,
    bob: Principal,
}
impl World {
    async fn new() -> Self {
        let admin = PgPoolOptions::new()
            .max_connections(2)
            .connect(&url())
            .await
            .expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&admin, &migrations)
            .await
            .unwrap();
        let ada = common::workspace(&admin).await;
        Self::on(admin, url().parse().unwrap(), ada).await
    }
    async fn on(admin: PgPool, options: PgConnectOptions, ada: Principal) -> Self {
        let pool = PgPoolOptions::new()
            .max_connections(3)
            .connect_with(options.options([("role", "zack_runtime")]))
            .await
            .unwrap();
        let core = Core::new(pool, Some(VaultRoot::new(1, [7; 32])));
        let mut w = Self {
            admin,
            core,
            ws: ada.workspace,
            ada,
            agent: ada,
            bob: ada,
        };
        w.bob = w.actor("bob", None).await;
        w.agent = w.actor("ada-agent", Some(ada.actor)).await;
        w
    }
    async fn actor(&self, handle: &str, owner: Option<Id>) -> Principal {
        let (actor, connection): (Id, Id) = sqlx::query_as(
            "WITH a AS (INSERT INTO actors(workspace_id,name,handle,kind,owner_id)
               VALUES($1,$2,$2,CASE WHEN $3::uuid IS NULL THEN 'human' ELSE 'agent' END,$3) RETURNING id)
             SELECT a.id,gen_random_uuid() FROM a",
        )
        .bind(self.ws)
        .bind(handle)
        .bind(owner)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key,scopes) VALUES($1,$2,$3,'test','test','',$4)",
        )
        .bind(self.ws)
        .bind(connection)
        .bind(actor)
        .bind(vec![PRIVATE_SCOPE])
        .execute(&self.admin)
        .await
        .unwrap();
        Principal {
            workspace: self.ws,
            actor,
            connection,
            private: true,
        }
    }
    async fn sql(&self, sql: &str) {
        sqlx::query(sql)
            .bind(self.ws)
            .execute(&self.admin)
            .await
            .unwrap();
    }
    async fn call(&self, who: Principal, op: &str, input: Value) -> Result<Value, ErrorCode> {
        let op = operation(op).unwrap();
        let input = op.parse(input.to_string().as_bytes(), who.private)?;
        let envelope = Envelope {
            input,
            idempotency_key: (op.kind != Kind::Read).then(id),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        match self.core.dispatch(who, envelope, deadline).await? {
            Output::Public(v) => Ok(v),
            _ => panic!("no secret here"),
        }
    }
    async fn ok(&self, who: Principal, op: &str, input: Value) -> Value {
        let shown = input.to_string();
        let (result, said) = explained(async { (self.call(who, op, input).await, said()) }).await;
        result.unwrap_or_else(|e| panic!("{op} failed with {e:?} {said:?}: {shown}"))
    }
    /// The code, and the field or the words that go with it.
    async fn err(&self, who: Principal, op: &str, input: Value) -> (ErrorCode, String) {
        let shown = input.to_string();
        explained(async {
            match self.call(who, op, input).await {
                Ok(_) => panic!("{op} was accepted: {shown}"),
                Err(e) => {
                    let words = said().map(|Said { message, .. }| message);
                    (
                        e,
                        words
                            .or(wrong_field().map(str::to_owned))
                            .unwrap_or_default(),
                    )
                }
            }
        })
        .await
    }
    /// A new record, or a change of one that `of` holds.
    async fn save(&self, who: Principal, op: &str, of: Option<&Value>, fields: Value) -> Value {
        self.ok(who, op, saving(of, fields)).await
    }
    async fn company(&self, who: Principal, fields: Value) -> Value {
        self.save(who, "company.save", None, fields).await
    }
    async fn contact(&self, who: Principal, fields: Value) -> Value {
        self.save(who, "contact.save", None, fields).await
    }
    async fn note(&self, who: Principal, fields: Value) -> Value {
        self.save(who, "note.save", None, fields).await
    }
    /// The record as this person reads it now.
    async fn get(&self, who: Principal, kind: &str, of: &Value) -> Value {
        let id = of["id"].clone();
        let page = self
            .ok(who, &format!("{kind}.list"), json!({ "id": id }))
            .await;
        page["items"][0][kind].clone()
    }
    async fn issue(&self, who: Principal, fields: Value) -> Result<Value, ErrorCode> {
        let input = json!({"id":id(),"fields":fields,"mode":"commit"});
        let saved = self.call(who, "issue.create", input).await?;
        Ok(saved["value"].clone())
    }
    async fn undo_last(&self, who: Principal, op: &str) -> Result<Value, ErrorCode> {
        let page = self.ok(who, "event.list", json!({"limit":50})).await;
        let event = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["op"] == op);
        let event = event.unwrap_or_else(|| panic!("no {op}"));
        self.call(who, "event.undo", json!({"event_id":event["id"]}))
            .await
    }
    /// A deal that is just there, without anything that saving one does to its people.
    async fn deal(&self, scope: &str, state: &str, cents: i64, on: (&Value, &Value)) -> String {
        let deal = id();
        let line = self.ok(self.ada, "crm.setup", json!({})).await["pipelines"][0].clone();
        let mut stages = line["stages"].as_array().unwrap().iter();
        let stage = stages.find(|s| s["kind"] == state).unwrap();
        sqlx::query(
            "INSERT INTO deals(workspace_id,id,creator_id,pipeline_id,stage_id,state,scope,name,cents,currency,contacts,companies,closed_at)
             VALUES($1,$2::uuid,$3,$9::uuid,$10::uuid,$4,$5,'Deal',$6,'EUR',$7::uuid[],$8::uuid[],CASE WHEN $4<>'open' THEN now() END)",
        )
        .bind(self.ws)
        .bind(&deal)
        .bind(self.ada.actor)
        .bind(state)
        .bind(scope)
        .bind(cents)
        .bind(ids(on.0))
        .bind(ids(on.1))
        .bind(s(&line["id"]))
        .bind(s(&stage["id"]))
        .execute(&self.admin)
        .await
        .unwrap();
        deal
    }
    async fn dates(&self, kind: &str, of: &Value) -> (Value, Value) {
        let now = self.get(self.ada, kind, of).await;
        (now["last"].clone(), now["contacted"].clone())
    }
}
fn ids(list: &Value) -> Vec<Id> {
    let all = list.as_array().into_iter().flatten();
    all.map(|v| s(v).parse().unwrap()).collect()
}
fn saving(of: Option<&Value>, fields: Value) -> Value {
    let mut input = match of {
        Some(of) => json!({"id":of["id"],"expected":of["rev"]}),
        None => json!({"id":id(),"expected":"0"}),
    };
    for (k, v) in fields.as_object().unwrap() {
        input[k] = v.clone();
    }
    input
}
fn names(page: &Value, kind: &str) -> Vec<String> {
    let all = page["items"].as_array().unwrap().iter();
    all.map(|i| s(&i[kind]["name"]).to_owned()).collect()
}

#[tokio::test]
async fn a_company_is_saved_found_and_counted() {
    let w = World::new().await;
    let acme = w
        .company(
            w.ada,
            json!({"name":" Acme GmbH ","domain":"https://www.Acme.com/de","domains":["acme.de","ACME.com","acme.de"],
              "city":"Berlin","phone":" ","about":"100% steel","owner":w.bob.actor}),
        )
        .await;
    assert_eq!(
        (&acme["name"], &acme["domain"], &acme["domains"]),
        (&json!("Acme GmbH"), &json!("acme.com"), &json!(["acme.de"]))
    );
    assert!(acme.get("phone").is_none());
    w.company(w.bob, json!({"name":"Zeta"})).await;
    let mut names_of = vec![];
    for fields in [
        json!({"text":"steel berlin"}),
        json!({"text":"100%"}),
        json!({"text":"%"}),
        json!({"text":"acme.de"}),
        json!({"owner":w.bob.actor}),
        json!({"quiet_days":1}),
        json!({}),
    ] {
        let page = w.ok(w.ada, "company.list", fields).await;
        names_of.push(names(&page, "company"));
    }
    let one = vec!["Acme GmbH".to_owned()];
    let both = vec!["Acme GmbH".to_owned(), "Zeta".to_owned()];
    assert_eq!(
        names_of,
        [&one, &one, &one, &one, &one, &both, &both].map(Clone::clone)
    );
    // Page by page, and a cursor belongs to its question.
    let first = w.ok(w.ada, "company.list", json!({"limit":1})).await;
    assert_eq!(first["total_count"], 2);
    let next = json!({"limit":1,"cursor":first["cursor"]});
    let page = w.ok(w.ada, "company.list", next).await;
    assert_eq!(
        (names(&page, "company"), &page["cursor"]),
        (vec!["Zeta".into()], &Value::Null)
    );
    let other = json!({"limit":1,"text":"a","cursor":first["cursor"]});
    assert_eq!(w.err(w.ada, "company.list", other).await.0, CursorExpired);

    for (field, value) in [
        ("name", json!(" ")),
        ("domain", json!("no domain")),
        ("domains", json!(["acme.net", "x y"])),
        ("owner", json!(id())),
        ("labels", json!([id()])),
        ("fields", json!({"unknown":1})),
    ] {
        let input = saving(Some(&acme), json!({(field):value}));
        assert_eq!(
            w.err(w.ada, "company.save", input).await.0,
            InvalidInput,
            "{field}"
        );
    }
    let stale = json!({"id":acme["id"],"expected":"7","name":"X"});
    assert_eq!(w.err(w.ada, "company.save", stale).await.0, StaleRevision);

    // What it is worth, without what the reader may not know.
    let anna = w
        .contact(w.ada, json!({"name":"Anna","companies":[acme["id"]]}))
        .await;
    w.contact(
        w.ada,
        json!({"name":"Quiet","scope":"private","companies":[acme["id"]]}),
    )
    .await;
    let on = (&json!([anna["id"]]), &json!([acme["id"]]));
    w.deal("workspace", "open", 500, on).await;
    w.deal("workspace", "open", 200, on).await;
    w.deal("workspace", "won", 1000, on).await;
    w.deal("workspace", "lost", 7, on).await;
    w.deal("private", "open", 90, on).await;
    for (who, people, open) in [(w.ada, 2, 790), (w.agent, 2, 790), (w.bob, 1, 700)] {
        let page = w.ok(who, "company.list", json!({"id":acme["id"]})).await;
        let detail = &page["items"][0];
        assert_eq!(detail["contacts"], people);
        assert_eq!(detail["open"], json!([{"currency":"EUR","cents":open}]));
        assert_eq!(detail["won"], json!([{"currency":"EUR","cents":1000}]));
    }
    // Out of the way, and found by its id.
    w.save(w.ada, "company.save", Some(&acme), json!({"archived":true}))
        .await;
    let page = w.ok(w.ada, "company.list", json!({})).await;
    assert_eq!(names(&page, "company"), ["Zeta"]);
    assert_eq!(w.get(w.ada, "company", &acme).await["archived"], true);
}

/// A shared record never points at a private one, from neither side, and whoever may not see a record
/// does not learn that it is there.
#[tokio::test]
async fn shared_never_points_at_private() {
    let w = World::new().await;
    let secret = w
        .company(w.ada, json!({"name":"Secret","scope":"private"}))
        .await;
    let open = w.company(w.ada, json!({"name":"Open"})).await;
    let hidden = w
        .contact(
            w.ada,
            json!({"name":"Hidden","scope":"private","companies":[secret["id"],open["id"]]}),
        )
        .await;
    let link = json!({"companies":[secret["id"]]});
    let contact = |fields: &Value, name: &str| {
        let mut input = saving(None, fields.clone());
        input["name"] = json!(name);
        input
    };
    let (code, words) = w.err(w.ada, "contact.save", contact(&link, "Shared")).await;
    assert_eq!(code, InvalidTransition);
    assert!(words.contains("Secret is private"), "{words}");
    let input = json!({"title":"Call","about":link});
    assert_eq!(w.issue(w.ada, input).await, Err(InvalidTransition));

    // To Bob all of it is an id that is not there.
    assert_eq!(
        w.err(w.bob, "contact.save", contact(&link, "Shared")).await,
        (InvalidInput, "companies".into())
    );
    let input = saving(
        None,
        json!({"text":"Hi","about":{"contacts":[hidden["id"]]}}),
    );
    assert_eq!(
        w.err(w.bob, "note.save", input).await,
        (InvalidInput, "about".into())
    );
    let input = json!({"title":"Call","about":{"contacts":[hidden["id"]]}});
    assert_eq!(w.issue(w.bob, input).await, Err(InvalidInput));
    for (op, of) in [("company.save", &secret), ("contact.save", &hidden)] {
        let input = saving(Some(of), json!({"name":"Mine"}));
        assert_eq!(w.err(w.bob, op, input).await.0, NotFound);
    }
    for (op, field) in [("contact.list", "company"), ("note.list", "company")] {
        let found = w.call(w.bob, op, json!({(field):secret["id"]})).await;
        let none = found.map(|page| page["total_count"].clone());
        assert!(
            matches!(none, Err(NotFound)) || none == Ok(json!(0)),
            "{op}"
        );
    }
    let page = w.ok(w.bob, "company.list", json!({})).await;
    assert_eq!(names(&page, "company"), ["Open"]);
    assert!(w.get(w.agent, "contact", &hidden).await["name"] == "Hidden");

    // A private one is not shared while it points at another private one, and the other way round.
    let input = saving(Some(&hidden), json!({"scope":"workspace"}));
    assert_eq!(
        w.err(w.ada, "contact.save", input).await.0,
        InvalidTransition
    );
    let anna = w
        .contact(w.ada, json!({"name":"Anna","companies":[open["id"]]}))
        .await;
    let input = saving(Some(&open), json!({"scope":"private"}));
    let (code, words) = w.err(w.ada, "company.save", input).await;
    assert_eq!(code, InvalidTransition);
    assert!(words.contains("Anna"), "{words}");
    let task = w
        .issue(
            w.ada,
            json!({"title":"Call Anna","about":{"contacts":[anna["id"]]}}),
        )
        .await
        .unwrap();
    let input = saving(Some(&anna), json!({"scope":"private"}));
    let (code, words) = w.err(w.ada, "contact.save", input.clone()).await;
    assert_eq!(code, InvalidTransition);
    assert!(words.contains("Call Anna"), "{words}");
    // A task that is gone stands in nobody's way, and comes back without what it cannot name.
    let patch =
        |of: &Value, patch: Value| json!({"id":of["id"],"expected":of["rev"],"patch":patch});
    let gone = w
        .ok(
            w.ada,
            "issue.update",
            patch(&task, json!({"archived":true})),
        )
        .await;
    w.ok(w.ada, "contact.save", input).await;
    let back = w
        .ok(
            w.ada,
            "issue.update",
            patch(&gone["value"], json!({"archived":false})),
        )
        .await;
    assert!(back["value"].get("about").is_none(), "{back}");

    // Only whose it is decides who sees it.
    let input = saving(Some(&open), json!({"scope":"private"}));
    assert_eq!(
        w.err(w.bob, "company.save", input.clone()).await.0,
        Forbidden
    );
    assert_eq!(w.err(w.agent, "company.save", input).await.0, Forbidden);
    let input = saving(
        None,
        json!({"name":"Mine","scope":"private","owner":w.bob.actor}),
    );
    assert_eq!(
        w.err(w.ada, "company.save", input).await.0,
        InvalidTransition
    );
}

#[tokio::test]
async fn people_write_by_hand_and_agents_fill_blanks() {
    let w = World::new().await;
    for op in ["contact.save", "company.save"] {
        let of = w
            .save(w.ada, op, None, json!({"name":"Anna","phone":"1"}))
            .await;
        // A blank is filled, and what an agent wrote it may correct.
        let of = w.save(w.agent, op, Some(&of), json!({"city":"Bonn"})).await;
        let of = w
            .save(w.agent, op, Some(&of), json!({"city":"Berlin","phone":"1"}))
            .await;
        let (code, words) = w
            .err(
                w.agent,
                op,
                saving(Some(&of), json!({"phone":"2","name":"Ann","city":"Rom"})),
            )
            .await;
        assert_eq!(code, InvalidTransition);
        assert!(
            words.contains("name, phone") && !words.contains("city"),
            "{words}"
        );
        let clear = saving(Some(&of), json!({"phone":null}));
        assert_eq!(w.err(w.agent, op, clear).await.0, InvalidTransition);
        // A person told it to. It stays the word of a person.
        let of = w
            .save(w.agent, op, Some(&of), json!({"phone":"2","told":true}))
            .await;
        let again = saving(Some(&of), json!({"phone":"3"}));
        assert_eq!(w.err(w.agent, op, again).await.0, InvalidTransition);
        // What a person corrects is theirs from then on, and undo is not in the way of anybody.
        let of = w.save(w.bob, op, Some(&of), json!({"city":"Rom"})).await;
        let input = saving(Some(&of), json!({"city":"Bonn"}));
        assert_eq!(w.err(w.agent, op, input).await.0, InvalidTransition);
        w.save(
            w.agent,
            op,
            Some(&of),
            json!({"country":"IT","phone":"4","told":true}),
        )
        .await;
        w.undo_last(w.agent, op).await.unwrap();
        let kind = op.split('.').next().unwrap();
        let now = w.get(w.ada, kind, &of).await;
        assert_eq!((&now["phone"], &now["city"]), (&json!("2"), &json!("Rom")));
        assert!(now.get("country").is_none());
    }
    // Contacts from before that know it from their history only.
    let old = w.contact(w.ada, json!({"name":"Old","phone":"1"})).await;
    w.sql("UPDATE contacts SET by_hand='{}' WHERE workspace_id=$1")
        .await;
    let input = saving(Some(&old), json!({"phone":"2"}));
    assert_eq!(
        w.err(w.agent, "contact.save", input).await.0,
        InvalidTransition
    );
    // The stage that every new one has is nobody's word.
    w.save(
        w.agent,
        "contact.save",
        Some(&old),
        json!({"stage":"offer"}),
    )
    .await;
    // An agent keeps its hands off what somebody else looks after.
    let theirs = w
        .company(w.ada, json!({"name":"Theirs","owner":w.bob.actor}))
        .await;
    let input = saving(Some(&theirs), json!({"city":"Bonn"}));
    assert_eq!(w.err(w.agent, "company.save", input).await.0, Forbidden);
}

/// Every field of a contact or a company, set and changed and each time undone.
async fn undone(kind: &str) {
    let w = World::new().await;
    w.sql("INSERT INTO labels(workspace_id,name,color) VALUES($1,'a','red'),($1,'b','red')")
        .await;
    w.sql("INSERT INTO crm_fields(workspace_id,of,key,name,type) VALUES($1,'contact','shoe','Shoe','number'),($1,'company','shoe','Shoe','number')").await;
    let labels: Vec<Id> =
        sqlx::query_scalar("SELECT id FROM labels WHERE workspace_id=$1 ORDER BY name")
            .bind(w.ws)
            .fetch_all(&w.admin)
            .await
            .unwrap();
    let a = w.company(w.ada, json!({"name":"A"})).await;
    let b = w.company(w.ada, json!({"name":"B"})).await;
    let both = [
        ("mobile", json!("1"), json!("2")),
        ("phone", json!("1"), json!("2")),
        ("website", json!("a.com"), json!("b.com")),
        ("address", json!("a"), json!("b")),
        ("zip", json!("1"), json!("2")),
        ("city", json!("a"), json!("b")),
        ("country", json!("a"), json!("b")),
        ("owner", json!(w.ada.actor), json!(w.bob.actor)),
        ("labels", json!([labels[0]]), json!([labels[1]])),
        ("fields", json!({"shoe":38}), json!({"shoe":41.5})),
        ("name", json!("One"), json!("Two")),
    ];
    let contact = [
        ("emails", json!(["a@one.com"]), json!(["b@one.com"])),
        ("companies", json!([a["id"]]), json!([b["id"], a["id"]])),
        ("no_mail", json!(true), json!(false)),
        ("company", json!("Typed"), json!("Other")),
        ("role", json!("a"), json!("b")),
        ("linkedin", json!("a"), json!("b")),
    ];
    let company = [
        ("domain", json!("one.com"), json!("two.com")),
        ("domains", json!(["three.com"]), json!(["four.com"])),
        ("about", json!("a"), json!("b")),
    ];
    let own = match kind {
        "contact" => &contact[..],
        _ => &company[..],
    };
    let op = format!("{kind}.save");
    for (field, one, two) in both.iter().chain(own) {
        if (kind, *field) == ("company", "mobile") {
            continue;
        }
        let mut of = w.save(w.ada, &op, None, json!({"name":"Blank"})).await;
        for value in [one, two] {
            let before = w.get(w.ada, kind, &of).await;
            let after = w
                .save(w.ada, &op, Some(&before), json!({(*field):value}))
                .await;
            assert_ne!(before.get(*field), after.get(*field), "{kind} {field}");
            w.undo_last(w.ada, &op)
                .await
                .unwrap_or_else(|e| panic!("{kind} {field}: {e:?}"));
            let mut now = w.get(w.ada, kind, &of).await;
            now["rev"] = before["rev"].clone();
            assert_eq!(now, before, "{kind} {field}");
            let now = w.get(w.ada, kind, &of).await;
            of = w
                .save(w.ada, &op, Some(&now), json!({(*field):value}))
                .await;
        }
        // The next field finds the domain, the address and the name free again.
        w.save(w.ada, &op, Some(&of), json!({"archived":true}))
            .await;
    }
    // A new one is taken away as a whole.
    let new = w.save(w.ada, &op, None, json!({"name":"New"})).await;
    w.undo_last(w.ada, &op).await.unwrap();
    assert_eq!(w.get(w.ada, kind, &new).await["archived"], true);
}
#[tokio::test]
async fn every_field_of_a_contact_can_be_undone() {
    undone("contact").await;
}
#[tokio::test]
async fn every_field_of_a_company_can_be_undone() {
    undone("company").await;
}
#[tokio::test]
async fn every_field_of_a_note_can_be_undone() {
    let w = World::new().await;
    let a = w.company(w.ada, json!({"name":"A"})).await;
    let b = w.company(w.ada, json!({"name":"B"})).await;
    let anna = w.contact(w.ada, json!({"name":"Anna"})).await;
    let mut note = w
        .note(w.ada, json!({"contact":anna["id"],"text":"Hi"}))
        .await;
    for (field, one, two) in [
        ("title", json!("a"), json!("b")),
        ("outcome", json!("connected"), json!("busy")),
        ("direction", json!("in"), json!("out")),
        ("minutes", json!(5), json!(6)),
        ("from", json!("a@one.com"), json!("b@one.com")),
        ("to", json!(["a@one.com"]), json!(["b@one.com"])),
        ("pinned", json!(true), json!(false)),
        ("kind", json!("call"), json!("email")),
        (
            "about",
            json!({"companies":[a["id"]]}),
            json!({"companies":[b["id"]]}),
        ),
    ] {
        for value in [one, two] {
            let before = note.clone();
            note = w
                .save(w.ada, "note.save", Some(&note), json!({(field):&value}))
                .await;
            assert_ne!(before.get(field), note.get(field), "{field}");
            w.undo_last(w.ada, "note.save")
                .await
                .unwrap_or_else(|e| panic!("{field}: {e:?}"));
            let page = w.ok(w.ada, "note.list", json!({"id":note["id"]})).await;
            note = page["items"][0].clone();
            assert_eq!(note.get(field), before.get(field), "{field}");
            note = w
                .save(w.ada, "note.save", Some(&note), json!({(field):value}))
                .await;
        }
    }
}

#[tokio::test]
async fn a_note_lands_where_it_belongs() {
    let w = World::new().await;
    let acme = w.company(w.ada, json!({"name":"Acme"})).await;
    let other = w.company(w.ada, json!({"name":"Other"})).await;
    let anna = w
        .contact(
            w.ada,
            json!({"name":"Anna","companies":[acme["id"],other["id"]]}),
        )
        .await;
    let ben = w.contact(w.ada, json!({"name":"Ben"})).await;
    let on = (&json!([anna["id"]]), &json!([]));
    let deal = w.deal("workspace", "open", 1, on).await;
    w.deal("workspace", "won", 1, on).await;
    w.deal("private", "open", 1, on).await;

    // The main company and the open deals come along, a private one never.
    let call = json!({"contact":anna["id"],"kind":"call","title":"First call","outcome":"connected","direction":"out","minutes":12,"at":ago(60)});
    let call = w.note(w.ada, call).await;
    assert_eq!(
        call["about"],
        json!({"contacts":[anna["id"]],"companies":[acme["id"]],"deals":[deal]})
    );
    assert_eq!(
        (&call["text"], &call["outcome"], &call["minutes"]),
        (&json!(""), &json!("connected"), &json!(12))
    );
    // Unless the writer says otherwise.
    let bare = json!({"about":{"contacts":[anna["id"],ben["id"]],"companies":[],"deals":[]},"text":"Lunch","at":ago(50),"kind":"meeting","attendees":["Anna"]});
    let lunch = w.note(w.bob, bare).await;
    assert_eq!(lunch["about"], json!({"contacts":[anna["id"],ben["id"]]}));
    assert_eq!(lunch["contact"], anna["id"]);
    let mail = json!({"about":{"companies":[acme["id"]]},"text":"Offer 100%","kind":"email","from":"ada@example.com","to":["info@acme.com"],"at":ago(40)});
    let mail = w.note(w.agent, mail).await;
    let on_deal = w
        .note(
            w.ada,
            json!({"about":{"deals":[deal]},"text":"They sign","at":ago(30)}),
        )
        .await;
    for (input, field) in [
        (json!({"text":"Hi"}), "about"),
        (json!({"contact":anna["id"]}), "text"),
        (json!({"about":{"contacts":[id()]},"text":"Hi"}), "about"),
    ] {
        assert_eq!(
            w.err(w.ada, "note.save", saving(None, input)).await,
            (InvalidInput, field.into())
        );
    }

    let texts = async |who, input: Value| {
        let page = w.ok(who, "note.list", input).await;
        let all = page["items"].as_array().unwrap().iter();
        all.map(|n| n["id"].clone()).collect::<Vec<_>>()
    };
    let of = |all: &[&Value]| all.iter().map(|n| n["id"].clone()).collect::<Vec<_>>();
    // A company also shows what happened with its people and their deals, newest first.
    let company = json!({"company":acme["id"]});
    assert_eq!(
        texts(w.ada, company.clone()).await,
        of(&[&on_deal, &mail, &lunch, &call])
    );
    assert_eq!(
        texts(w.ada, json!({"contact":anna["id"]})).await,
        of(&[&on_deal, &lunch, &call])
    );
    assert_eq!(
        texts(w.ada, json!({"deal":deal})).await,
        of(&[&on_deal, &call])
    );
    assert_eq!(
        texts(
            w.ada,
            json!({"company":acme["id"],"kinds":["call","email"]})
        )
        .await,
        of(&[&mail, &call])
    );
    assert_eq!(
        texts(w.ada, json!({"company":acme["id"],"text":"100% info@"})).await,
        of(&[&mail])
    );
    let tomorrow = (chrono::Utc::now() + chrono::Duration::days(1)).date_naive();
    assert!(
        texts(w.ada, json!({"company":acme["id"],"from":tomorrow}))
            .await
            .is_empty()
    );
    // What is pinned stands before all others, and everybody pins.
    let pinned = w
        .save(w.bob, "note.save", Some(&call), json!({"pinned":true}))
        .await;
    let mut seen = vec![];
    let mut input = json!({"company":acme["id"],"limit":1});
    loop {
        let page = w.ok(w.ada, "note.list", input.clone()).await;
        assert_eq!(page["total_count"], 4);
        seen.push(page["items"][0]["id"].clone());
        if page["cursor"].is_null() {
            break;
        }
        input["cursor"] = page["cursor"].clone();
    }
    assert_eq!(seen, of(&[&call, &on_deal, &mail, &lunch]));

    // Nobody else changes what it says or what it is about.
    for change in [
        json!({"title":"No"}),
        json!({"outcome":"busy"}),
        json!({"about":{"deals":[]}}),
    ] {
        let input = saving(Some(&pinned), change);
        assert_eq!(w.err(w.bob, "note.save", input).await.0, Forbidden);
    }
    // Its author moves it, and each list has its own word.
    let moved = w
        .save(
            w.ada,
            "note.save",
            Some(&pinned),
            json!({"about":{"contacts":[ben["id"]],"deals":[]}}),
        )
        .await;
    assert_eq!(
        moved["about"],
        json!({"contacts":[ben["id"]],"companies":[acme["id"]]})
    );
    assert_eq!(moved["contact"], ben["id"]);
    let input = saving(
        Some(&moved),
        json!({"about":{"contacts":[],"companies":[]}}),
    );
    assert_eq!(
        w.err(w.ada, "note.save", input).await,
        (InvalidInput, "about".into())
    );

    // About something private it is for nobody else, not in a list, a search or the history.
    let secret = w
        .contact(w.ada, json!({"name":"Secret","scope":"private"}))
        .await;
    let quiet =
        json!({"about":{"contacts":[secret["id"],anna["id"]]},"text":"Quietly","at":ago(1)});
    let quiet = w.note(w.ada, quiet).await;
    let anna_only = json!({"contact":anna["id"]});
    assert_eq!(
        texts(w.agent, anna_only.clone()).await,
        of(&[&quiet, &on_deal, &lunch])
    );
    assert_eq!(texts(w.bob, anna_only).await, of(&[&on_deal, &lunch]));
    let page = w.ok(w.bob, "contact.list", json!({"id":anna["id"]})).await;
    assert_eq!(page["items"][0]["notes"]["total_count"], 2);
    let events = w.ok(w.bob, "event.list", json!({"limit":100})).await;
    assert!(!events.to_string().contains(s(&quiet["id"])));
    // Bob cannot hide a note of somebody else behind a private record of his own.
    let mine = w
        .contact(w.bob, json!({"name":"Mine","scope":"private"}))
        .await;
    let hide = saving(
        Some(&moved),
        json!({"about":{"contacts":[ben["id"],mine["id"]]}}),
    );
    assert_eq!(w.err(w.bob, "note.save", hide).await.0, Forbidden);
}

#[tokio::test]
async fn dates_follow_what_happened() {
    let w = World::new().await;
    let acme = w.company(w.ada, json!({"name":"Acme"})).await;
    let anna = w
        .contact(w.ada, json!({"name":"Anna","companies":[acme["id"]]}))
        .await;
    let rev = anna["rev"].clone();
    let (old, new, newest) = (ago(300), ago(200), ago(100));
    let on = |kind: &str, at: &str| json!({"contact":anna["id"],"kind":kind,"text":"x","at":at});
    let none = (Value::Null, Value::Null);
    let both = async |want: (&Value, &Value), when: &str| {
        for (kind, of) in [("contact", &anna), ("company", &acme)] {
            let now = w.dates(kind, of).await;
            assert_eq!((&now.0, &now.1), want, "{kind}: {when}");
        }
    };
    let (o, n, t) = (json!(old), json!(new), json!(newest));
    both((&none.0, &none.1), "nothing yet").await;
    let call = w.note(w.ada, on("call", &new)).await;
    both((&n, &n), "a call").await;
    let word = w.note(w.bob, on("note", &newest)).await;
    both((&t, &n), "a note reaches nobody").await;
    let mut mail = on("email", &old);
    mail["direction"] = json!("out");
    w.note(w.ada, mail).await;
    both((&t, &n), "an older mail").await;
    let call = w
        .save(w.ada, "note.save", Some(&call), json!({"archived":true}))
        .await;
    both((&t, &o), "the call is gone").await;
    let call = w
        .save(w.ada, "note.save", Some(&call), json!({"archived":false}))
        .await;
    both((&t, &n), "and back").await;
    let word = w
        .save(w.bob, "note.save", Some(&word), json!({"archived":true}))
        .await;
    both((&n, &n), "the note is gone").await;
    w.undo_last(w.bob, "note.save").await.unwrap();
    both((&t, &n), "undone").await;
    let word = json!({"id":word["id"],"rev":"3"});
    w.save(w.bob, "note.save", Some(&word), json!({"kind":"meeting"}))
        .await;
    both((&t, &t), "it was a meeting").await;
    w.undo_last(w.bob, "note.save").await.unwrap();
    // Moved to earlier, the next one is the last.
    let call = w
        .save(w.ada, "note.save", Some(&call), json!({"at":ago(400)}))
        .await;
    both((&t, &o), "the call was earlier").await;
    // Away from the company, which keeps the rest.
    w.save(
        w.ada,
        "note.save",
        Some(&call),
        json!({"at":newest,"about":{"companies":[]}}),
    )
    .await;
    assert_eq!(w.dates("contact", &anna).await, (t.clone(), t.clone()));
    // Which still counts it, because it was with one of its people.
    assert_eq!(w.dates("company", &acme).await, (t.clone(), t.clone()));
    let sql = "SELECT (SELECT max(at) FROM contact_notes n WHERE n.workspace_id=c.workspace_id AND c.id=ANY(n.companies) AND kind<>'note')=c.contacted_at FROM companies c WHERE workspace_id=$1";
    let own: bool = sqlx::query_scalar(sql)
        .bind(w.ws)
        .fetch_one(&w.admin)
        .await
        .unwrap();
    assert!(own, "what is stored is only its own");

    // What is private is not told, and what is planned has not happened.
    let secret = w
        .contact(w.ada, json!({"name":"Secret","scope":"private"}))
        .await;
    let now = ago(1);
    let quiet =
        json!({"about":{"contacts":[secret["id"],anna["id"]]},"kind":"call","text":"x","at":now});
    w.note(w.ada, quiet).await;
    assert_eq!(w.dates("contact", &secret).await, (json!(now), json!(now)));
    assert_eq!(w.dates("contact", &anna).await, (t.clone(), t.clone()));
    let planned = w.note(w.ada, on("meeting", &ago(-600))).await;
    assert_eq!(w.dates("contact", &anna).await, (t.clone(), t.clone()));
    // Once it lies back, the sweep brings it in.
    sqlx::query("UPDATE contact_notes SET at=$2::timestamptz WHERE id=$1::uuid")
        .bind(s(&planned["id"]))
        .bind(&now)
        .execute(&w.admin)
        .await
        .unwrap();
    let report = sweep::sweep_workspace(&w.core, w.ws).await.unwrap();
    assert_eq!(report.dates, 1);
    both((&json!(now), &json!(now)), "it has happened").await;
    let report = sweep::sweep_workspace(&w.core, w.ws).await.unwrap();
    assert_eq!(report.dates, 0);
    // The secret is shared now, and so is the call with it.
    w.sql(
        "UPDATE contacts SET last_at=NULL,contacted_at=NULL WHERE workspace_id=$1 AND name='Anna'",
    )
    .await;
    w.save(
        w.ada,
        "contact.save",
        Some(&secret),
        json!({"scope":"workspace"}),
    )
    .await;
    assert_eq!(w.dates("contact", &anna).await, (json!(now), json!(now)));
    // None of this was a change of the contact.
    assert_eq!(w.get(w.ada, "contact", &anna).await["rev"], rev);
}

#[tokio::test]
async fn a_mail_address_leads_to_the_company() {
    let w = World::new().await;
    let company = async |of: &Value| {
        let id = of["companies"][0].clone();
        assert_ne!(id, Value::Null, "{of}");
        w.get(w.ada, "company", &json!({"id":id})).await
    };
    // Named as somebody wrote it, or after its domain.
    let anna = w
        .contact(
            w.ada,
            json!({"email":"Anna.Berg@Acme.com","company":"Acme GmbH"}),
        )
        .await;
    assert_eq!(
        (&anna["name"], &anna["company"]),
        (&json!("Anna.Berg"), &json!("Acme GmbH"))
    );
    let acme = company(&anna).await;
    assert_eq!(
        (&acme["name"], &acme["domain"]),
        (&json!("Acme GmbH"), &json!("acme.com"))
    );
    let ben = w
        .contact(w.bob, json!({"name":"Ben","email":"ben@acme.com"}))
        .await;
    assert_eq!(
        (&ben["companies"], &ben["company"]),
        (&anna["companies"], &json!("Acme GmbH"))
    );
    let cleo = w
        .contact(
            w.bob,
            json!({"name":"Cleo","email":"cleo@mail.beta-bau.co.uk"}),
        )
        .await;
    assert_eq!(company(&cleo).await["name"], "Beta-bau");
    // Nobody wrote that name, so an agent may correct it.
    w.save(
        w.agent,
        "company.save",
        Some(&company(&cleo).await),
        json!({"name":"Beta Bau Ltd."}),
    )
    .await;
    assert_eq!(
        w.get(w.ada, "contact", &cleo).await["company"],
        "Beta Bau Ltd."
    );

    // Never for a mail provider, over a link, against the word of the writer or against the setting.
    let free = w
        .contact(
            w.ada,
            json!({"name":"Free","email":"free@gmail.com","company":"Own"}),
        )
        .await;
    assert_eq!(
        (free.get("companies"), &free["company"]),
        (None, &json!("Own"))
    );
    let kept = w
        .save(
            w.ada,
            "contact.save",
            Some(&ben),
            json!({"email":"ben@gamma.com"}),
        )
        .await;
    assert_eq!(kept["companies"], anna["companies"]);
    let alone = w
        .contact(
            w.ada,
            json!({"name":"Alone","email":"alone@acme.com","companies":[]}),
        )
        .await;
    assert!(alone.get("companies").is_none());
    let late = w
        .save(
            w.ada,
            "contact.save",
            Some(&free),
            json!({"email":"free@acme.com"}),
        )
        .await;
    assert_eq!(late["companies"], anna["companies"]);
    w.undo_last(w.ada, "contact.save").await.unwrap();
    let back = w.get(w.ada, "contact", &free).await;
    assert_eq!(
        (back.get("companies"), &back["company"]),
        (None, &json!("Own"))
    );
    w.sql("UPDATE crm_settings SET company_by_mail=false WHERE workspace_id=$1")
        .await;
    let off = w
        .contact(w.ada, json!({"name":"Off","email":"off@delta.com"}))
        .await;
    assert!(off.get("companies").is_none());
    w.sql("UPDATE crm_settings SET company_by_mail=true WHERE workspace_id=$1")
        .await;

    // The name follows, for programs that know nothing else. They cannot change it on their own.
    w.save(
        w.ada,
        "company.save",
        Some(&acme),
        json!({"name":"Acme SE"}),
    )
    .await;
    let now = w.get(w.ada, "contact", &anna).await;
    assert_eq!(
        (&now["company"], &now["rev"]),
        (&json!("Acme SE"), &anna["rev"])
    );
    let same = w
        .save(
            w.ada,
            "contact.save",
            Some(&now),
            json!({"company":"ACME","phone":"1"}),
        )
        .await;
    assert_eq!(same["company"], "Acme SE");
    let input = saving(Some(&same), json!({"company":"Omega"}));
    assert_eq!(w.err(w.ada, "contact.save", input).await.0, InvalidInput);
    // An undo of before the new name still works.
    let gone = w
        .save(w.ada, "contact.save", Some(&same), json!({"companies":[]}))
        .await;
    assert!(gone.get("company").is_none());

    // A company of a private contact is private, and nobody else hears of it.
    let secret = w
        .contact(
            w.ada,
            json!({"name":"S","email":"s@secret.com","scope":"private"}),
        )
        .await;
    assert_eq!(company(&secret).await["scope"], "private");
    let own = w
        .contact(w.bob, json!({"name":"T","email":"t@secret.com"}))
        .await;
    assert_ne!(own["companies"], secret["companies"]);
    assert_eq!(company(&own).await["scope"], "workspace");
}

#[tokio::test]
async fn nobody_is_there_twice() {
    let w = World::new().await;
    let anna = w
        .contact(
            w.ada,
            json!({"name":"Anna","email":"Anna@Acme.com","emails":["A.Berg@acme.com"]}),
        )
        .await;
    let acme = json!({"id":anna["companies"][0]});
    for mail in [
        json!({"email":"anna@acme.com"}),
        json!({"emails":["ANNA@acme.com"]}),
        json!({"email":"a.berg@ACME.com"}),
    ] {
        let mut input = saving(None, mail);
        input["name"] = json!("Again");
        let (code, words) = w.err(w.bob, "contact.save", input).await;
        assert_eq!(code, InvalidTransition);
        assert!(words.contains(s(&anna["id"])), "{words}");
    }
    let input = saving(None, json!({"name":"Two","domains":["www.acme.com"]}));
    let (code, words) = w.err(w.bob, "company.save", input).await;
    assert_eq!(code, InvalidTransition);
    assert!(words.contains(s(&acme["id"])), "{words}");
    // The same name is a hint for people and a stop for agents, until a domain tells them apart.
    let input = json!({"name":"ACME, Inc."});
    let (code, words) = w
        .err(w.agent, "company.save", saving(None, input.clone()))
        .await;
    assert_eq!(code, InvalidTransition);
    assert!(words.contains(s(&acme["id"])), "{words}");
    let person = w.company(w.ada, input).await;
    w.company(w.agent, json!({"name":"Acme AG","domain":"acme.ch"}))
        .await;
    // Without anything new nothing is checked: two from before stay as they are.
    w.sql("UPDATE companies SET domain='acme.com' WHERE workspace_id=$1 AND name='ACME, Inc.'")
        .await;
    w.save(w.ada, "company.save", Some(&person), json!({"city":"Bonn"}))
        .await;

    // What is private to somebody else is not mentioned.
    w.contact(
        w.ada,
        json!({"name":"S","email":"s@gmail.com","scope":"private"}),
    )
    .await;
    w.company(
        w.ada,
        json!({"name":"Secret","domain":"secret.com","scope":"private"}),
    )
    .await;
    let own = w
        .contact(w.bob, json!({"name":"S","email":"s@gmail.com"}))
        .await;
    w.company(w.bob, json!({"name":"Secret","domain":"secret.com"}))
        .await;
    // One that was taken away makes room, and does not come back into a taken place.
    let gone = w
        .save(w.bob, "contact.save", Some(&own), json!({"archived":true}))
        .await;
    w.contact(w.bob, json!({"name":"S2","email":"s@gmail.com"}))
        .await;
    let input = saving(Some(&gone), json!({"archived":false}));
    assert_eq!(
        w.err(w.bob, "contact.save", input).await.0,
        InvalidTransition
    );
}

#[tokio::test]
async fn contacts_are_found_by_what_is_known_of_them() {
    let w = World::new().await;
    let acme = w.company(w.ada, json!({"name":"Acme"})).await;
    let anna = json!({"name":"Anna","companies":[acme["id"]],"city":"Bonn","role":"Head_of","owner":w.ada.actor});
    let anna = w.contact(w.ada, anna).await;
    let ben = w
        .contact(
            w.ada,
            json!({"name":"Ben","mobile":"+49 170","emails":["ben@x.org"]}),
        )
        .await;
    w.sql("UPDATE contacts SET created_at=now()-interval '10 days' WHERE workspace_id=$1")
        .await;
    w.note(w.ada, json!({"contact":anna["id"],"text":"Hi"}))
        .await;
    for (input, want) in [
        (json!({"text":"anna bonn"}), vec!["Anna"]),
        (json!({"text":"anna rom"}), vec![]),
        (json!({"text":"d_o"}), vec!["Anna"]),
        (json!({"text":"_"}), vec!["Anna"]),
        (json!({"text":"x.org"}), vec!["Ben"]),
        (json!({"text":"acme"}), vec!["Anna"]),
        (json!({"company":acme["id"]}), vec!["Anna"]),
        (json!({"owner":w.ada.actor}), vec!["Anna"]),
        // Nobody was called, and a note reaches nobody. Anna has a firm, so she is asked for there.
        (json!({"quiet_days":9}), vec!["Ben"]),
        (json!({}), vec!["Anna", "Ben"]),
    ] {
        let page = w.ok(w.bob, "contact.list", input.clone()).await;
        assert_eq!(names(&page, "contact"), want, "{input}");
    }

    // The task that is due first, for whoever sees it. One with a customer needs no project.
    let task = async |who, title: &str, more: Value| {
        let mut fields = json!({"title":title,"about":{"contacts":[anna["id"],ben["id"]],"companies":[acme["id"]]}});
        for (k, v) in more.as_object().unwrap() {
            fields[k] = v.clone();
        }
        w.issue(who, fields).await
    };
    task(w.ada, "Some day", json!({})).await.unwrap();
    task(w.ada, "Later", json!({"due_on":"2027-03-02"}))
        .await
        .unwrap();
    let call = task(
        w.ada,
        "Call",
        json!({"due_on":"2027-03-01","due_time":"14:30","task":"call"}),
    )
    .await
    .unwrap();
    assert_eq!(
        (&call["task"], &call["due_time"]),
        (&json!("call"), &json!("14:30"))
    );
    task(
        w.ada,
        "Secret",
        json!({"due_on":"2027-01-01","scope":"private"}),
    )
    .await
    .unwrap();
    assert_eq!(
        task(w.ada, "No day", json!({"due_time":"14:30"})).await,
        Err(InvalidInput)
    );
    for (kind, of) in [("contact", &anna), ("contact", &ben), ("company", &acme)] {
        for (who, title) in [(w.ada, "Secret"), (w.bob, "Call")] {
            let page = w
                .ok(who, &format!("{kind}.list"), json!({"id":of["id"]}))
                .await;
            assert_eq!(page["items"][0]["next_task"]["title"], title, "{kind}");
        }
    }
    // The time goes with its day, and undo brings both back.
    let input = json!({"id":call["id"],"expected":call["rev"],"patch":{"due_on":null}});
    let undated = w.ok(w.ada, "issue.update", input).await;
    assert!(undated["value"].get("due_time").is_none());
    w.undo_last(w.ada, "issue.update").await.unwrap();
    let back = w
        .ok(
            w.ada,
            "issue.get",
            json!({"ref":format!("issue:{}", s(&call["id"]))}),
        )
        .await;
    assert_eq!(
        (&back["due_time"], &back["due_on"]),
        (&call["due_time"], &call["due_on"])
    );
}

/// A database of 1.0 with a team's contacts in projects, and what was said with them.
#[tokio::test]
async fn contacts_of_before_keep_everything() {
    let name = format!("zack_records_{}", uuid::Uuid::new_v4().simple());
    let server = PgPool::connect(&url()).await.unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&server)
        .await
        .unwrap();
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir(&dir).unwrap();
    for file in std::fs::read_dir(&all).unwrap() {
        let file = file.unwrap();
        if file.file_name().to_string_lossy().as_ref() < "0101" {
            std::fs::copy(file.path(), dir.join(file.file_name())).unwrap();
        }
    }
    let options: PgConnectOptions = url().parse().unwrap();
    let options = options.database(&name);
    let admin = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options.clone())
        .await
        .unwrap();
    zack_core::run_migrations(&admin, &dir).await.unwrap();
    let (workspace, actor, connection): (Id, Id, Id) = sqlx::query_as(
        "WITH w AS (INSERT INTO workspaces(slug) VALUES('before') RETURNING id),
          a AS (INSERT INTO actors(workspace_id,name,handle,kind,role) SELECT id,'Ada','ada','human','owner' FROM w RETURNING workspace_id,id)
         INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) SELECT workspace_id,id,'test','test','' FROM a RETURNING workspace_id,actor_id,id",
    )
    .fetch_one(&admin)
    .await
    .unwrap();
    let ada = Principal {
        workspace,
        actor,
        connection,
        private: true,
    };
    let seed = "WITH p AS (INSERT INTO projects(workspace_id,name,slug,tier) SELECT $1,'P'||n,'p'||n,'firma' FROM generate_series(1,3) n RETURNING id,name),
        k AS (INSERT INTO contacts(workspace_id,project_id,creator_id,name,company,email,phone,stage,scope)
          SELECT $1,p.id,$2,'Person '||n,CASE WHEN n%3=0 THEN 'Firm '||n%7 END,CASE WHEN n%2=0 THEN 'p'||n%50||'@firm'||n%7||'.example.com' END,
            CASE WHEN n%5=0 THEN '+49 '||n END,CASE WHEN n%4=0 THEN 'talking' ELSE 'lead' END,CASE WHEN n%20=0 THEN 'private' ELSE 'workspace' END
          FROM generate_series(1,113) n JOIN p ON p.name='P'||(n%3+1) RETURNING id,name)
        INSERT INTO contact_notes(workspace_id,contact_id,author_id,kind,at,text)
          SELECT $1,k.id,$2,CASE WHEN m=1 THEN 'meeting' ELSE 'note' END,'2026-12-01T10:00:00Z'::timestamptz+m*interval '1 day','Said '||m
          FROM k,generate_series(1,2) m WHERE k.name NOT LIKE '%7'";
    sqlx::query(seed)
        .bind(ada.workspace)
        .bind(ada.actor)
        .execute(&admin)
        .await
        .unwrap();
    let state = "SELECT to_jsonb(k)-'updated_at' FROM (SELECT id,rev,project_id,creator_id,name,company,email,phone,stage,scope,owner_id,next_id,archived_at,created_at,
        ARRAY(SELECT (n.id,n.rev,n.author_id,n.kind,n.at,n.text,n.attendees)::text FROM contact_notes n WHERE n.contact_id=k.id ORDER BY n.id) AS notes FROM contacts k) k ORDER BY k.id";
    let read = async || {
        let all: Vec<Value> = sqlx::query_scalar(state).fetch_all(&admin).await.unwrap();
        all
    };
    let before = read().await;
    assert_eq!(before.len(), 113);
    zack_core::run_migrations(&admin, &all).await.unwrap();
    assert_eq!(read().await, before);

    let w = World::on(admin.clone(), options, ada).await;
    // The dates come with the first sweep, and nothing else of them changes.
    let report = sweep::sweep_workspace(&w.core, w.ws).await.unwrap();
    assert!(report.dates > 0);
    assert_eq!(read().await, before);
    let mut list = vec![];
    let mut input = json!({"limit":100});
    loop {
        let page = w.ok(w.ada, "contact.list", input.clone()).await;
        list.extend(page["items"].as_array().unwrap().clone());
        if page["cursor"].is_null() {
            break;
        }
        input["cursor"] = page["cursor"].clone();
    }
    assert_eq!(list.len(), 113);
    for one in &list {
        let (c, notes) = (&one["contact"], &one["notes"]);
        let silent = s(&c["name"]).ends_with('7');
        assert_eq!(notes["total_count"], if silent { 0 } else { 2 });
        if !silent {
            // The sweep made a customer of them, and the note is about that one too.
            let about = &notes["items"][0]["about"];
            assert_eq!(
                (&about["contacts"], &about["companies"]),
                (&json!([c["id"]]), &c["companies"])
            );
            assert_eq!(
                (&c["last"], &c["contacted"]),
                (
                    &json!("2026-12-03T10:00:00Z"),
                    &json!("2026-12-02T10:00:00Z")
                )
            );
        }
        // An ordinary save keeps the rest, two with the same address from before as well.
        let saved = w
            .save(w.ada, "contact.save", Some(c), json!({"city":"Bonn"}))
            .await;
        let mut want = c.clone();
        (want["city"], want["rev"]) = (json!("Bonn"), json!("2"));
        assert_eq!(saved, want);
    }
    admin.close().await;
    drop(w);
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&server)
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn what_an_agent_looks_after_belongs_to_its_person() {
    let w = World::new().await;
    for kind in ["contact", "company"] {
        let (op, list) = (format!("{kind}.save"), format!("{kind}.list"));
        let new = json!({"name":"Kim","owner":w.agent.actor});
        let kim = w.save(w.agent, &op, None, new).await;
        assert_eq!(kim["owner"], json!(w.ada.actor), "{kind}");
        w.save(w.bob, &op, None, json!({"name":"Lou","owner":w.bob.actor}))
            .await;
        // For an agent "me" is its person, and so is its own id.
        let mine = json!({"rules":[{"field":"owner","is":"is","value":"me"}]});
        for who in [w.ada, w.agent] {
            let page = w.ok(who, &list, mine.clone()).await;
            assert_eq!(names(&page, kind), ["Kim"]);
        }
        let page = w.ok(w.ada, &list, json!({"owner":w.agent.actor})).await;
        assert_eq!(names(&page, kind), ["Kim"]);
    }
}

/// What a contact, a history, a draft and a view said of a record goes when the record is private.
#[tokio::test]
async fn what_went_private_is_named_nowhere() {
    let w = World::new().await;
    w.ok(w.ada, "crm.setup", json!({})).await;
    let north = w.company(w.ada, json!({"name":"Nordlicht"})).await;
    let link = json!({"name":"Jo","companies":[north["id"]]});
    let jo = w.contact(w.ada, link).await;
    // The name alone changes, because it was an older one.
    w.sql("UPDATE contacts SET company='Nordlicht before' WHERE workspace_id=$1")
        .await;
    let jo = w
        .save(w.ada, "contact.save", Some(&jo), json!({"role":"Boss"}))
        .await;
    let subject = json!({"subject":format!("contact:{}", s(&jo["id"])),"limit":100});
    let read = w.ok(w.bob, "event.list", subject.clone()).await;
    let fields = read["items"][0]["changes"].as_array().unwrap().iter();
    let fields: Vec<_> = fields.map(|c| s(&c["field"])).collect();
    assert!(fields.contains(&"company") && !fields.contains(&"companies"));
    let free = json!({"companies":[]});
    w.save(w.ada, "contact.save", Some(&jo), free).await;
    let shared = w.ok(w.bob, "event.list", subject.clone()).await.to_string();
    assert!(shared.contains("Nordlicht before"));

    // A draft of an agent, a change it proposes, and a deal, which both of them name.
    let draft = json!({"id":id(),"mode":"draft","evidence":{"note":"n","source_ref":format!("contact:{}", s(&jo["id"]))},
        "fields":{"title":"Prepare it","assignee":w.bob.actor,"about":{"companies":[north["id"]],"contacts":[jo["id"]]}}});
    let draft = w.ok(w.agent, "issue.create", draft).await;
    let hide = |of: &Value| saving(Some(of), json!({"scope":"private"}));
    w.ok(w.ada, "company.save", hide(&north)).await;
    let hidden = s(&north["id"]);
    let drafts = json!({"filter":{"include_drafts":true}});
    for (op, input) in [
        ("event.list", subject.clone()),
        ("event.list", json!({"limit":100})),
        ("proposal.list", json!({})),
        ("issue.list", drafts.clone()),
    ] {
        let read = w.ok(w.bob, op, input).await.to_string();
        assert!(!read.contains("Nordlicht"), "{op}: {read}");
        assert!(!read.contains(hidden), "{op}: {read}");
    }
    let epoch: i64 = sqlx::query_scalar("SELECT access_epoch FROM workspaces WHERE id=$1")
        .bind(w.ws)
        .fetch_one(&w.admin)
        .await
        .unwrap();
    for from in [Seq::ZERO, Seq::new(1).unwrap()] {
        let epoch = Some(Seq::new(epoch).unwrap());
        let page =
            zack_core::sync::sync_page_for(&w.core.pool, w.bob, from, epoch, Some(500), None, true);
        let page = json!(page.await.unwrap()).to_string();
        assert!(
            !page.contains("Nordlicht") && !page.contains(hidden),
            "{page}"
        );
    }
    let list = w.ok(w.bob, "issue.list", drafts).await;
    assert_eq!(list["items"][0]["about"], json!({"contacts":[jo["id"]]}));
    let own = w.ok(w.ada, "event.list", subject).await.to_string();
    assert!(own.contains("Nordlicht before") && own.contains(hidden));
    // Bob says yes to what he read.
    let card = w.ok(w.bob, "proposal.list", json!({})).await["items"][0].clone();
    assert_eq!(draft["value"]["id"], card["id"], "{draft}");
    let yes = json!({"id":card["id"],"expected":card["rev"],"decision":"approve"});
    w.ok(w.bob, "proposal.resolve", yes).await;
    let made = w.ok(w.bob, "issue.list", json!({})).await["items"][0].clone();
    assert_eq!(made["about"], json!({"contacts":[jo["id"]]}));
}

/// Null says nothing about a next step that somebody cannot see any more.
#[tokio::test]
async fn a_hidden_next_step_stays() {
    let w = World::new().await;
    let agent = w.actor("bob-agent", Some(w.bob.actor)).await;
    for who in [w.bob, agent] {
        let task = w.issue(w.ada, json!({"title":"Talk"})).await.unwrap();
        let next = json!({"name":"Jo","next":task["id"]});
        let jo = w.contact(w.ada, next).await;
        let hide = json!({"id":task["id"],"expected":task["rev"],"patch":{"scope":"private"}});
        w.ok(w.ada, "issue.update", hide).await;
        w.save(who, "contact.save", Some(&jo), json!({"next":null}))
            .await;
        assert_eq!(w.get(w.ada, "contact", &jo).await["next"], task["id"]);
    }
}

/// An issue about a customer has its home where the customer has it, whoever makes it.
#[tokio::test]
async fn work_with_a_customer_is_in_the_project_of_its_deal() {
    let w = World::new().await;
    let agent = w.agent;
    let firm = w.company(w.ada, json!({"name":"Nordwind"})).await;
    let none = w.company(w.ada, json!({"name":"Suedwind"})).await;
    let anna = w
        .contact(w.ada, json!({"name":"Anna","companies":[firm["id"]]}))
        .await;
    let ben = w.contact(w.ada, json!({"name":"Ben"})).await;
    let (nobody, of_firm) = (json!([]), json!([firm["id"]]));
    let deals = [
        w.deal("workspace", "open", 1, (&nobody, &of_firm)).await,
        w.deal("workspace", "won", 1, (&nobody, &of_firm)).await,
        w.deal("workspace", "open", 1, (&json!([ben["id"]]), &nobody))
            .await,
        w.deal("private", "open", 1, (&nobody, &json!([none["id"]])))
            .await,
        // It has no project, and it is the newest.
        w.deal("workspace", "open", 1, (&nobody, &of_firm)).await,
    ];
    let mut projects = vec![];
    for (n, deal) in deals[..4].iter().enumerate() {
        let project: Id = sqlx::query_scalar(
            "WITH p AS (INSERT INTO projects(workspace_id,name,slug,tier,prefix) VALUES($1,$2,$2,'firma',upper($2)) RETURNING id)
             UPDATE deals SET project_id=p.id FROM p WHERE workspace_id=$1 AND deals.id=$3::uuid RETURNING p.id",
        )
        .bind(w.ws)
        .bind(format!("p{n}"))
        .bind(deal)
        .fetch_one(&w.admin)
        .await
        .unwrap();
        projects.push(json!(project));
    }
    let project = async |who: Principal, fields: Value| {
        let mut all = json!({"title":"Call on Friday"});
        let more = fields.as_object().unwrap().clone();
        all.as_object_mut().unwrap().extend(more);
        let issue = w.issue(who, all).await.unwrap();
        let project = &issue["project"];
        if let Some(n) = projects.iter().position(|p| p == project) {
            assert!(s(&issue["key"]).starts_with(&format!("P{n}-")), "{issue}");
        } else {
            assert!(issue.get("key").is_none(), "{issue}");
        }
        project.clone()
    };
    let about = |kind: &str, of: &Value| json!({"about":{kind:[of]}});
    for (what, about, is) in [
        ("the deal", about("deals", &json!(deals[0])), &projects[0]),
        (
            "a closed deal that is named",
            about("deals", &json!(deals[1])),
            &projects[1],
        ),
        (
            "the open deal of the company",
            about("companies", &firm["id"]),
            &projects[0],
        ),
        (
            "the open deal of a person",
            about("contacts", &ben["id"]),
            &projects[2],
        ),
        (
            "the one of the company of a person",
            about("contacts", &anna["id"]),
            &projects[0],
        ),
        (
            "a deal without a project says so",
            about("deals", &json!(deals[4])),
            &Value::Null,
        ),
        (
            "everybody would see that there is a private deal",
            about("companies", &none["id"]),
            &Value::Null,
        ),
        ("nobody", json!({}), &Value::Null),
    ] {
        assert_eq!(project(agent, about).await, *is, "{what}");
    }
    let mut own = about("companies", &none["id"]);
    own["scope"] = "private".into();
    assert_eq!(project(w.ada, own).await, projects[3], "her own");
    // Whoever names one, or none, is right.
    let mut told = about("companies", &firm["id"]);
    told["project"] = projects[2].clone();
    assert_eq!(project(agent, told.clone()).await, projects[2]);
    told["project"] = Value::Null;
    assert_eq!(project(agent, told).await, Value::Null);
    // A step under another one stays in the project of that one.
    let above = w.issue(w.ada, json!({"title":"Plan"})).await.unwrap();
    let mut below = about("companies", &firm["id"]);
    below["parent"] = above["id"].clone();
    assert_eq!(project(agent, below).await, Value::Null);
    // A suggestion follows the same way, and only when somebody said yes to it.
    let draft = json!({"id":id(),"mode":"draft","evidence":{"source_ref":format!("contact:{}", s(&ben["id"])),"note":"They said so"},
        "fields":{"title":"Send it","about":{"contacts":[ben["id"]]}}});
    let draft = w.ok(agent, "issue.create", draft).await["value"].clone();
    let yes = json!({"id":draft["id"],"expected":"1","decision":"approve"});
    w.ok(w.ada, "proposal.resolve", yes).await;
    let sent = w
        .ok(
            w.ada,
            "issue.list",
            json!({"filter":{"project":projects[2]}}),
        )
        .await;
    assert!(sent.to_string().contains("Send it"), "{sent}");
    // Nobody works in an archived project.
    w.sql("UPDATE projects SET archived_at=now() WHERE workspace_id=$1 AND name='p2'")
        .await;
    let gone = project(agent, about("contacts", &ben["id"])).await;
    assert_eq!(gone, Value::Null);
}

/// Two firms can have one name. A mail address tells which of them it is, and without one nobody guesses.
#[tokio::test]
async fn of_two_firms_with_one_name_the_domain_decides() {
    let w = World::new().await;
    let firm = |name: &str, domain: &str| json!({"name":name,"domain":domain});
    let first = w.company(w.ada, firm("Nordwind", "nordwind.example")).await;
    let second = w
        .company(w.ada, firm("Nordwind GmbH", "nordwind.test"))
        .await;
    let agent = w.agent;
    let of = async |fields: Value| w.contact(agent, fields).await["companies"][0].clone();
    // The one that is there longer is no better than the other.
    let mara = json!({"name":"Mara","company":"Nordwind","email":"mara@nordwind.test"});
    assert_eq!(of(mara).await, second["id"]);
    let further = json!({"name":"Mio","company":"Nordwind","email":"mio@gmail.com",
        "emails":["mio@nordwind.example"]});
    assert_eq!(of(further).await, first["id"]);
    // Spelled out in full there is only one.
    let full = json!({"name":"Max","company":"nordwind gmbh"});
    assert_eq!(of(full).await, second["id"]);
    // Nothing decides, or something that belongs to neither.
    for mail in [
        Value::Null,
        json!("jo@gmail.com"),
        json!("jo@elsewhere.example"),
    ] {
        let input = saving(None, json!({"name":"Jo","company":"Nordwind","email":mail}));
        let (code, told) = w.err(agent, "contact.save", input).await;
        assert_eq!(code, InvalidTransition, "{mail}");
        for one in [&first, &second] {
            assert!(told.contains(s(&one["id"])), "{told}");
        }
    }
    // Whoever says which one it is needs no more.
    let chosen = json!({"name":"Jo","company":"Nordwind","companies":[first["id"]]});
    assert_eq!(of(chosen).await, first["id"]);
    // A private one is no choice for a contact that everybody sees, and nobody hears of that of others.
    let own = w
        .company(w.ada, json!({"name":"Südwind","scope":"private"}))
        .await;
    let shared = w.company(w.ada, json!({"name":"Südwind AG"})).await;
    let input = json!({"name":"Kim","company":"Südwind"});
    assert_eq!(of(input.clone()).await, shared["id"]);
    let bobs = w.contact(w.bob, input.clone()).await;
    assert_eq!(bobs["companies"][0], shared["id"]);
    let mut private = input;
    private["scope"] = json!("private");
    let (_, told) = w.err(agent, "contact.save", saving(None, private)).await;
    assert!(told.contains(s(&own["id"])), "{told}");
}

/// What the lists say of a customer: when it was last, when they heard from us, the next issue, and
/// whether it is among the quiet ones.
type Told = (Value, Value, Value, bool);
impl World {
    async fn told(&self, who: Principal, kind: &str, of: &Value) -> Told {
        let op = format!("{kind}.list");
        let one = self.ok(who, &op, json!({"id":of["id"]})).await["items"][0].clone();
        let quiet = self.ok(who, &op, json!({"quiet_days":1})).await;
        let quiet = quiet["items"].as_array().unwrap().iter();
        let (last, contacted) = (one[kind]["last"].clone(), one[kind]["contacted"].clone());
        let next = one["next_task"]["title"].clone();
        (
            last,
            contacted,
            next,
            { quiet }.any(|q| q[kind]["id"] == of["id"]),
        )
    }
    /// The names in the order that a sort gives, those without a value left out.
    async fn sorted(&self, who: Principal, kind: &str, field: &str) -> Vec<String> {
        let input =
            json!({"rules":[{"field":field,"is":"filled"}],"sort":[{"field":field,"down":true}]});
        names(&self.ok(who, &format!("{kind}.list"), input).await, kind)
    }
}

/// A firm is its people and its deals. Whatever is tied to one of them counts for it.
#[tokio::test]
async fn a_customer_counts_what_is_tied_to_its_people_and_its_deals() {
    let w = World::new().await;
    let (none, no) = (json!([]), Value::Null);
    let call = |about: Value, at: &str| json!({"about":about,"kind":"call","text":"x","at":at});
    let about = |of: &str, one: &Value| json!({of:[one["id"].as_str().or(one.as_str())]});
    let only = |of: &str, one: &Value| {
        let mut all = json!({"contacts":[],"companies":[],"deals":[]});
        all[of] = about(of, one)[of].clone();
        all
    };
    let task = |title: &str, about: &Value, day: &str| json!({"title":title,"assignee":w.ada.actor,"about":about,"due_on":day});
    let (recent, later) = (ago(60), ago(30));

    // A deal of the firm.
    let acme = w.company(w.ada, json!({"name":"Acme"})).await;
    let deal = json!(
        w.deal("workspace", "open", 1, (&none, &json!([acme["id"]])))
            .await
    );
    // A person of the firm.
    let birch = w.company(w.ada, json!({"name":"Birch"})).await;
    let anna = json!({"name":"Anna","companies":[birch["id"]]});
    let anna = w.contact(w.ada, anna).await;
    // A person of the firm with a deal that names no firm.
    let cedar = w.company(w.ada, json!({"name":"Cedar"})).await;
    let ben = json!({"name":"Ben","companies":[cedar["id"]]});
    let ben = w.contact(w.ada, ben).await;
    let bens = json!(
        w.deal("workspace", "won", 1, (&json!([ben["id"]]), &none))
            .await
    );
    // A person of no firm with a deal.
    let cleo = w.contact(w.ada, json!({"name":"Cleo"})).await;
    let cleos = json!(
        w.deal("workspace", "open", 1, (&json!([cleo["id"]]), &none))
            .await
    );
    // One that has nothing to do with any of it.
    let dune = w.company(w.ada, json!({"name":"Dune"})).await;
    let dora = w.contact(w.ada, json!({"name":"Dora"})).await;

    let all = [
        ("company", &acme, "deals", &deal),
        ("company", &birch, "contacts", &anna),
        ("company", &cedar, "deals", &bens),
        ("contact", &cleo, "deals", &cleos),
    ];
    for (kind, of, ..) in all {
        let now = w.told(w.bob, kind, of).await;
        assert_eq!(now, (no.clone(), no.clone(), no.clone(), true));
    }
    for (_, _, on, one) in all {
        w.note(w.ada, call(only(on, one), &recent)).await;
        for (title, day) in [("Later", "2030-02-02"), ("Next", "2030-01-01")] {
            w.issue(w.ada, task(title, &only(on, one), day))
                .await
                .unwrap();
        }
    }
    let known = (json!(recent), json!(recent), json!("Next"), false);
    for (kind, of, ..) in all {
        for who in [w.ada, w.agent, w.bob] {
            assert_eq!(
                w.told(who, kind, of).await,
                known,
                "{} {}",
                kind,
                of["name"]
            );
        }
    }
    for (kind, of) in [("company", &dune), ("contact", &dora)] {
        let now = w.told(w.bob, kind, of).await;
        assert_eq!(now, (no.clone(), no.clone(), no.clone(), true));
    }
    // The deal is Ben's as much as the firm's. But people take nothing over from their firm.
    assert_eq!(w.told(w.bob, "contact", &ben).await.0, json!(recent));
    let dean = json!({"name":"Dean","companies":[acme["id"]]});
    let dean = w.contact(w.ada, dean).await;
    let now = w.dates("contact", &dean).await;
    assert_eq!(now, (no.clone(), no.clone()));

    // The rules and the order of the lists say the same.
    w.note(w.ada, call(only("deals", &deal), &later)).await;
    for field in ["last", "contacted"] {
        let firms = w.sorted(w.bob, "company", field).await;
        assert_eq!(firms.len(), 3, "{firms:?}");
        assert_eq!(firms[0], "Acme");
        assert_eq!(w.sorted(w.bob, "contact", field).await.len(), 3);
    }
    assert_eq!(w.sorted(w.bob, "company", "next_task").await.len(), 3);
    assert_eq!(w.sorted(w.bob, "contact", "next_task").await.len(), 3);

    // Whoever opens the customer reads it there as well.
    for (kind, of, count) in [
        ("company", &acme, 2),
        ("company", &birch, 1),
        ("company", &cedar, 1),
        ("contact", &cleo, 1),
        ("contact", &dora, 0),
    ] {
        let list = w.ok(w.bob, "note.list", json!({kind:of["id"]})).await;
        assert_eq!(list["total_count"], count, "{}", of["name"]);
    }
    let page = w.ok(w.bob, "contact.list", json!({"id":cleo["id"]})).await;
    assert_eq!(page["items"][0]["notes"]["total_count"], 1);

    // What was there before anybody counted like this counts too: nothing but the rows is needed.
    w.sql("UPDATE companies SET last_at=NULL,contacted_at=NULL WHERE workspace_id=$1")
        .await;
    assert_eq!(w.told(w.bob, "company", &birch).await, known);
}

/// What names a firm stays with it when its people go. What names none goes with them.
#[tokio::test]
async fn what_names_a_firm_counts_for_that_firm() {
    let w = World::new().await;
    let (none, no) = (json!([]), Value::Null);
    let old = w.company(w.ada, json!({"name":"Old"})).await;
    let new = w.company(w.ada, json!({"name":"New"})).await;
    let anna = json!({"name":"Anna","companies":[old["id"]]});
    let anna = w.contact(w.ada, anna).await;
    let one = json!([anna["id"]]);
    let olds = json!([old["id"]]);
    let of_old = w.deal("workspace", "open", 1, (&one, &olds)).await;
    let of_anna = w.deal("workspace", "open", 1, (&one, &none)).await;
    // Said with the firm itself, with a deal of it, and with a deal that is hers.
    let (first, second, third) = (ago(90), ago(80), ago(70));
    let all = [
        (
            json!({"contacts":one,"companies":olds,"deals":[]}),
            &first,
            "First",
            "2030-01-01",
        ),
        (
            json!({"contacts":one,"companies":[],"deals":[of_old]}),
            &second,
            "Second",
            "2030-01-02",
        ),
        (
            json!({"contacts":[],"companies":olds,"deals":[of_anna]}),
            &third,
            "Third",
            "2030-01-03",
        ),
    ];
    for (about, at, title, day) in all {
        w.note(
            w.ada,
            json!({"about":about,"kind":"call","text":title,"at":at}),
        )
        .await;
        let task = json!({"title":title,"assignee":w.ada.actor,"about":about,"due_on":day});
        w.issue(w.ada, task).await.unwrap();
    }
    let anna = w
        .save(
            w.ada,
            "contact.save",
            Some(&anna),
            json!({"companies":[new["id"]]}),
        )
        .await;

    let count = async |of: &Value| {
        let list = w.ok(w.bob, "note.list", json!({"company":of["id"]})).await;
        list["total_count"].clone()
    };
    let olds_own = (json!(third), json!(third), json!("First"), false);
    let nothing = (no.clone(), no.clone(), no.clone(), true);
    assert_eq!(w.told(w.bob, "company", &old).await, olds_own);
    assert_eq!(count(&old).await, 3);
    assert_eq!(w.told(w.bob, "company", &new).await, nothing);
    assert_eq!(count(&new).await, 0);
    for field in ["last", "contacted", "next_task"] {
        assert_eq!(w.sorted(w.bob, "company", field).await, ["Old"], "{field}");
    }
    // It was with her all the same.
    assert_eq!(w.told(w.bob, "contact", &anna).await.0, json!(third));

    // What names no firm is with the firm she is in now: about her, and about a deal of hers.
    let (fourth, fifth) = (ago(60), ago(50));
    let hers = [
        (
            json!({"contacts":one,"companies":[],"deals":[]}),
            &fourth,
            "Fourth",
            "2029-01-02",
        ),
        (
            json!({"contacts":[],"companies":[],"deals":[of_anna]}),
            &fifth,
            "Fifth",
            "2029-01-01",
        ),
    ];
    for (n, (about, at, title, day)) in hers.into_iter().enumerate() {
        w.note(
            w.ada,
            json!({"about":about,"kind":"call","text":title,"at":at}),
        )
        .await;
        let task = json!({"title":title,"assignee":w.ada.actor,"about":about,"due_on":day});
        w.issue(w.ada, task).await.unwrap();
        let now = (json!(at), json!(at), json!(title), false);
        assert_eq!(w.told(w.bob, "company", &new).await, now);
        assert_eq!(count(&new).await, n + 1);
        assert_eq!(w.told(w.bob, "company", &old).await, olds_own);
        assert_eq!(count(&old).await, 3);
    }
    for field in ["last", "contacted", "next_task"] {
        let firms = w.sorted(w.bob, "company", field).await;
        assert_eq!(firms.len(), 2, "{field}");
    }
}

/// Everybody has their own count: nobody's tells of what they do not see.
#[tokio::test]
async fn a_count_tells_nobody_of_what_is_private() {
    let w = World::new().await;
    let stranger = w.actor("bob-agent", Some(w.bob.actor)).await;
    let (none, no) = (json!([]), Value::Null);
    let acme = w.company(w.ada, json!({"name":"Acme"})).await;
    let cleo = w.contact(w.ada, json!({"name":"Cleo"})).await;
    let secret = json!({"name":"Secret","scope":"private","companies":[acme["id"]]});
    let secret = w.contact(w.ada, secret).await;
    let firms = json!([acme["id"]]);
    let hers = w
        .deal("private", "open", 700, (&json!([cleo["id"]]), &none))
        .await;
    let theirs = w.deal("private", "open", 700, (&none, &firms)).await;
    let (first, at) = (ago(90), ago(60));
    let note = |about: Value, text: &str, at: &str| json!({"about":about,"kind":"call","text":text,"at":at});
    let private = |title: &str, about: Value| json!({"title":title,"assignee":w.ada.actor,"about":about,"scope":"private","due_on":"2030-01-01"});
    let lists = async |who: Principal| {
        let mut all = vec![];
        for (kind, of) in [("company", &acme), ("contact", &cleo)] {
            all.push(w.told(who, kind, of).await);
        }
        all
    };
    let nothing = vec![(no.clone(), no.clone(), no.clone(), true); 2];
    for about in [
        json!({"contacts":[secret["id"]]}),
        json!({"deals":[theirs]}),
    ] {
        w.note(w.ada, note(about.clone(), "hush firm", &first))
            .await;
        w.issue(w.ada, private("Hush", about)).await.unwrap();
    }
    w.note(w.ada, note(json!({"deals":[hers]}), "hush person", &at))
        .await;
    w.issue(w.ada, private("Hush", json!({"deals":[hers]})))
        .await
        .unwrap();
    for who in [w.bob, stranger] {
        assert_eq!(lists(who).await, nothing);
        for (op, input) in [
            ("note.list", json!({"company":acme["id"]})),
            ("note.list", json!({"contact":cleo["id"]})),
            ("note.list", json!({"deal":theirs})),
            ("note.list", json!({"contact":secret["id"]})),
            ("contact.list", json!({"id":secret["id"]})),
            ("contact.list", json!({"company":acme["id"]})),
            ("deal.list", json!({})),
            ("company.list", json!({"text":"Secret"})),
            ("issue.list", json!({"filter":{"customers":[acme["id"]]}})),
        ] {
            let list = w.ok(who, op, input).await;
            assert_eq!(list["items"], none, "{op}");
            assert_eq!(list["total_count"].as_u64().unwrap_or(0), 0, "{op}");
        }
        let firm = w.ok(who, "company.list", json!({"id":acme["id"]})).await;
        let firm = &firm["items"][0];
        assert_eq!((&firm["contacts"], &firm["open"]), (&json!(0), &none));
        for field in ["last", "contacted", "next_task"] {
            assert_eq!(w.sorted(who, "company", field).await.len(), 0);
            assert_eq!(w.sorted(who, "contact", field).await.len(), 0);
        }
        let found = w.ok(who, "search", json!({"query":"Secret hush"})).await;
        assert!(
            !found.to_string().to_lowercase().contains("hush"),
            "{found}"
        );
        assert!(!found.to_string().contains(s(&secret["id"])), "{found}");
    }
    // Its own person and their agent see all of it.
    for who in [w.ada, w.agent] {
        let all = lists(who).await;
        assert_eq!(all[0], (json!(first), json!(first), json!("Hush"), false));
        assert_eq!(all[1], (json!(at), json!(at), json!("Hush"), false));
    }
    // An agent that may not read what is private counts like anybody else.
    let blind = w.actor("ada-blind", Some(w.ada.actor)).await;
    sqlx::query("UPDATE connections SET scopes='{}' WHERE id=$1")
        .bind(blind.connection)
        .execute(&w.admin)
        .await
        .unwrap();
    let blind = Principal {
        private: false,
        ..blind
    };
    assert_eq!(lists(blind).await, nothing);
    // What is shared later on top of it is all that the others count.
    let open = ago(120);
    w.note(w.bob, note(json!({"companies":[acme["id"]]}), "x", &open))
        .await;
    let bobs = w.told(w.bob, "company", &acme).await;
    assert_eq!((&bobs.0, &bobs.1), (&json!(open), &json!(open)));
    assert_eq!(w.told(w.ada, "company", &acme).await.0, json!(first));
}
