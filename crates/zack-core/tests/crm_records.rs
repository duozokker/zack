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
              "size":12,"city":"Berlin","phone":" ","about":"100% steel","owner":w.bob.actor,"lifecycle":"lead"}),
        )
        .await;
    assert_eq!(
        (&acme["name"], &acme["domain"], &acme["domains"]),
        (&json!("Acme GmbH"), &json!("acme.com"), &json!(["acme.de"]))
    );
    assert!(acme.get("phone").is_none());
    let zeta = w.company(w.bob, json!({"name":"Zeta"})).await;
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
        [&one, &one, &one, &one, &one, &vec![], &both].map(Clone::clone)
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
        ("parent", json!(id())),
        ("parent", acme["id"].clone()),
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

    // Companies in a ring have no top.
    let zeta = w
        .save(
            w.ada,
            "company.save",
            Some(&zeta),
            json!({"parent":acme["id"]}),
        )
        .await;
    let ring = saving(Some(&acme), json!({"parent":zeta["id"]}));
    assert_eq!(
        w.err(w.ada, "company.save", ring).await,
        (InvalidInput, "parent".into())
    );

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
    let input = saving(None, json!({"name":"Child","parent":secret["id"]}));
    assert_eq!(
        w.err(w.ada, "company.save", input).await.0,
        InvalidTransition
    );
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
        let of = w
            .save(
                w.agent,
                op,
                Some(&of),
                json!({"city":"Bonn","lifecycle":"lead"}),
            )
            .await;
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
        ("linkedin", json!("a"), json!("b")),
        ("address", json!("a"), json!("b")),
        ("zip", json!("1"), json!("2")),
        ("city", json!("a"), json!("b")),
        ("country", json!("a"), json!("b")),
        ("owner", json!(w.ada.actor), json!(w.bob.actor)),
        ("lifecycle", json!("lead"), json!("customer")),
        ("lead", json!("new"), json!("open")),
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
    ];
    let company = [
        ("domain", json!("one.com"), json!("two.com")),
        ("domains", json!(["three.com"]), json!(["four.com"])),
        ("industry", json!("a"), json!("b")),
        ("size", json!(1), json!(2)),
        ("about", json!("a"), json!("b")),
        ("parent", a["id"].clone(), b["id"].clone()),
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
    // A company also shows what happened with its people, newest first.
    let company = json!({"company":acme["id"]});
    assert_eq!(
        texts(w.ada, company.clone()).await,
        of(&[&mail, &lunch, &call])
    );
    assert_eq!(
        texts(w.ada, json!({"contact":anna["id"]})).await,
        of(&[&lunch, &call])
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
        assert_eq!(page["total_count"], 3);
        seen.push(page["items"][0]["id"].clone());
        if page["cursor"].is_null() {
            break;
        }
        input["cursor"] = page["cursor"].clone();
    }
    assert_eq!(seen, of(&[&call, &mail, &lunch]));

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
        of(&[&quiet, &lunch])
    );
    assert_eq!(texts(w.bob, anna_only).await, of(&[&lunch]));
    let page = w.ok(w.bob, "contact.list", json!({"id":anna["id"]})).await;
    assert_eq!(page["items"][0]["notes"]["total_count"], 1);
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
    w.note(w.ada, on("email", &old)).await;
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
    assert_eq!(w.dates("company", &acme).await, (t.clone(), o.clone()));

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
    w.sql("INSERT INTO crm_settings(workspace_id,id,company_by_mail) VALUES($1,$1,false)")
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
        (json!({"quiet_days":9}), vec!["Ben"]),
        (json!({"quiet_days":11}), vec![]),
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
    // The dates come with the first sweep, and nothing else changes.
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
            assert_eq!(notes["items"][0]["about"], json!({"contacts":[c["id"]]}));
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
async fn a_deal_moves_its_people_forward() {
    let w = World::new().await;
    let company = w.company(w.ada, json!({"name":"Roofers"})).await;
    let hidden = w
        .contact(w.ada, json!({"name":"Quiet","scope":"private"}))
        .await;
    let ben = w.contact(w.ada, json!({"name":"Ben"})).await;
    let cleo = w
        .contact(w.ada, json!({"name":"Cleo","lifecycle":"evangelist"}))
        .await;
    let setup = w.ok(w.ada, "crm.setup", json!({})).await;
    let stages = setup["pipelines"][0]["stages"].as_array().unwrap().clone();
    let of = |kind: &str| stages.iter().find(|s| s["kind"] == kind).unwrap()["id"].clone();
    let stage = async |kind: &str, of: &Value| w.get(w.ada, kind, of).await["lifecycle"].clone();

    // Nobody can tell from a shared record that there is a private deal.
    let quiet = json!({"name":"Secret","scope":"private","contacts":[ben["id"],hidden["id"]]});
    w.save(w.ada, "deal.save", None, quiet).await;
    assert_eq!(stage("contact", &ben).await, json!(null));
    assert_eq!(stage("contact", &hidden).await, "opportunity");

    let on = json!({"name":"Roof","contacts":[ben["id"],cleo["id"]],"companies":[company["id"]]});
    let deal = w.save(w.ada, "deal.save", None, on).await;
    assert_eq!(stage("contact", &ben).await, "opportunity");
    assert_eq!(stage("company", &company).await, "opportunity");
    // Never back.
    assert_eq!(stage("contact", &cleo).await, "evangelist");

    // What a person says about somebody stays until the deal itself goes on.
    let now = w.get(w.ada, "contact", &ben).await;
    let back = json!({"lifecycle":"lead"});
    w.save(w.ada, "contact.save", Some(&now), back).await;
    let deal = w
        .save(w.ada, "deal.save", Some(&deal), json!({"cents":100}))
        .await;
    assert_eq!(stage("contact", &ben).await, "lead");
    let won = json!({"stage":of("won")});
    let deal = w.save(w.ada, "deal.save", Some(&deal), won).await;
    assert_eq!(stage("contact", &ben).await, "customer");
    assert_eq!(stage("company", &company).await, "customer");
    let open = json!({"stage":of("open")});
    w.save(w.ada, "deal.save", Some(&deal), open).await;
    assert_eq!(stage("contact", &ben).await, "customer");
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
        let mine = json!({"rules":{"any":[{"all":[{"field":"owner","is":"is","value":"me"}]}]}});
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

/// The rules of a shared view are for everybody, so they name nothing private.
#[tokio::test]
async fn a_shared_view_names_nothing_private() {
    let w = World::new().await;
    w.ok(w.ada, "crm.setup", json!({})).await;
    let secret = json!({"name":"Secret","scope":"private"});
    let secret = w.company(w.ada, secret).await;
    let open = w.company(w.ada, json!({"name":"Open"})).await;
    let rules = |of: &Value, field: &str| json!({"any":[{"all":[{"field":field,"is":"any_of","value":[of["id"]]}]}]});
    let view = |of: &str, visibility: &str, rules: Value| json!({"view":{"id":id(),"expected":"0","of":of,"name":"Big","visibility":visibility,"rules":rules}});
    for (of, field) in [
        ("deal", "companies"),
        ("contact", "companies"),
        ("company", "parent"),
        ("task", "about.companies"),
    ] {
        let input = view(of, "workspace", rules(&secret, field));
        let (code, words) = w.err(w.ada, "crm.save", input).await;
        assert_eq!(code, InvalidTransition, "{of}");
        assert!(words.contains("Secret is private"), "{words}");
    }
    // To Bob it is an id that is not there.
    let input = view("deal", "workspace", rules(&secret, "companies"));
    assert_eq!(
        w.err(w.bob, "crm.save", input).await,
        (InvalidInput, "rules".into())
    );
    // Whose the view is keeps it private, and cannot share it like this.
    let input = view("deal", "private", rules(&secret, "companies"));
    let mine = w.ok(w.ada, "crm.save", input).await["view"].clone();
    let edit = |of: &Value, more: Value| json!({ "view": saving(Some(of), more) });
    let share = edit(&mine, json!({"visibility":"workspace"}));
    assert_eq!(w.err(w.ada, "crm.save", share).await.0, InvalidTransition);
    let share = json!({"visibility":"workspace","rules":rules(&open, "companies")});
    let ours = w.ok(w.ada, "crm.save", edit(&mine, share)).await["view"].clone();
    // The rules of before were private, also in the history.
    for who in [w.bob, w.ada] {
        let read = w.ok(who, "event.list", json!({"limit":100})).await;
        assert_eq!(
            read.to_string().contains(s(&secret["id"])),
            who.actor == w.ada.actor
        );
    }
    // While a shared view names it, a company cannot go private.
    let hide = saving(Some(&open), json!({"scope":"private"}));
    let (code, words) = w.err(w.ada, "company.save", hide.clone()).await;
    assert_eq!(code, InvalidTransition);
    assert!(words.contains("the shared view Big"), "{words}");
    // One that is archived stands in nobody's way, and does not come back with it.
    let gone = w
        .ok(w.ada, "crm.save", edit(&ours, json!({"archived":true})))
        .await["view"]
        .clone();
    w.ok(w.ada, "company.save", hide).await;
    let back = edit(&gone, json!({"archived":false}));
    assert_eq!(w.err(w.ada, "crm.save", back).await.0, InvalidTransition);
    let read = w.ok(w.bob, "event.list", json!({"limit":100})).await;
    assert!(!read.to_string().contains(s(&open["id"])), "{read}");
}

/// A next step that somebody cannot see any more is replaced by the one they write.
#[tokio::test]
async fn a_hidden_next_step_gives_way() {
    let w = World::new().await;
    let agent = w.actor("bob-agent", Some(w.bob.actor)).await;
    for who in [w.bob, agent] {
        let task = w.issue(w.ada, json!({"title":"Talk"})).await.unwrap();
        let next = json!({"name":"Jo","next":task["id"]});
        let jo = w.contact(w.ada, next).await;
        let hide = json!({"id":task["id"],"expected":task["rev"],"patch":{"scope":"private"}});
        w.ok(w.ada, "issue.update", hide).await;
        // Null says nothing about what they do not know.
        let kept = w
            .save(who, "contact.save", Some(&jo), json!({"next":null}))
            .await;
        assert_eq!(w.get(w.ada, "contact", &jo).await["next"], task["id"]);
        let new = json!({"next_step":"Call"});
        let new = w.save(who, "contact.save", Some(&kept), new).await;
        assert_eq!(new["next_step"], "Call");
        let own = w.get(w.ada, "contact", &jo).await;
        assert_eq!(
            (&own["next"], &own["next_step"]),
            (&Value::Null, &json!("Call"))
        );
    }
}
