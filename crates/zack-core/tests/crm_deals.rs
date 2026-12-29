//! Pipelines, deals, own fields, views and the report, through the dispatcher against Postgres. The
//! requests run as the runtime role, so row security is part of every assertion.
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{path::Path, str::FromStr, time::Duration};
use zack_core::{Core, Envelope, Output, Principal, access};
use zack_proto::{ErrorCode::*, *};

mod common;

struct World {
    admin: PgPool,
    core: Core,
    /// Owner of the workspace, with an agent.
    ada: Principal,
    ada_agent: Principal,
    /// A member, with an agent.
    bob: Principal,
    bob_agent: Principal,
}
fn id() -> String {
    Id::new_v4().to_string()
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}
/// The object with everything of the second one in it.
fn with(mut one: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        one[k] = v.clone();
    }
    one
}
impl World {
    async fn new() -> Self {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
        let admin = PgPoolOptions::new()
            .max_connections(3)
            .connect(&url)
            .await
            .expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&admin, &migrations)
            .await
            .unwrap();
        let options = sqlx::postgres::PgConnectOptions::from_str(&url)
            .unwrap()
            .options([("role", "zack_runtime")]);
        let pool = PgPoolOptions::new()
            .max_connections(6)
            .connect_with(options)
            .await
            .unwrap();
        let ada = common::workspace(&admin).await;
        let mut w = Self {
            admin,
            core: Core::new(pool, None),
            ada,
            ada_agent: ada,
            bob: ada,
            bob_agent: ada,
        };
        w.bob = w.actor("bob", None).await;
        w.ada_agent = w.actor("ada-agent", Some(ada.actor)).await;
        w.bob_agent = w.actor("bob-agent", Some(w.bob.actor)).await;
        w
    }
    async fn actor(&self, handle: &str, owner: Option<Id>) -> Principal {
        let actor: Id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,owner_id)
             VALUES($1,$2,$2,CASE WHEN $3::uuid IS NULL THEN 'human' ELSE 'agent' END,$3) RETURNING id",
        )
        .bind(self.ada.workspace)
        .bind(handle)
        .bind(owner)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        let connection = sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key)
             VALUES($1,$2,'test','test','') RETURNING id",
        )
        .bind(self.ada.workspace)
        .bind(actor)
        .fetch_one(&self.admin)
        .await
        .unwrap();
        Principal {
            workspace: self.ada.workspace,
            actor,
            connection,
            private: true,
        }
    }
    async fn call(&self, who: Principal, op: &str, input: Value) -> Result<Value, ErrorCode> {
        let op = operation(op).unwrap();
        let input = op.parse(input.to_string().as_bytes(), true)?;
        let envelope = Envelope {
            input,
            idempotency_key: (op.kind != Kind::Read).then(id),
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        match self.core.dispatch(who, envelope, deadline).await? {
            Output::Public(v) => Ok(v),
            _ => panic!("a secret"),
        }
    }
    async fn ok(&self, who: Principal, op: &str, input: Value) -> Value {
        let shown = input.to_string();
        self.call(who, op, input)
            .await
            .unwrap_or_else(|e| panic!("{op} failed with {e:?}: {shown}"))
    }
    async fn err(&self, who: Principal, op: &str, input: Value) -> ErrorCode {
        match self.call(who, op, input).await {
            Err(e) => e,
            Ok(v) => panic!("{op} was accepted: {v}"),
        }
    }
    /// The refusal with its sentence.
    async fn says(&self, who: Principal, op: &str, input: Value) -> (ErrorCode, String) {
        access::explained(async {
            let code = self.err(who, op, input).await;
            let said = access::said().unwrap_or_else(|| panic!("{op} says nothing: {code:?}"));
            (code, said.message)
        })
        .await
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.ada.workspace)
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }
    async fn sql(&self, sql: &str) {
        sqlx::query(sql)
            .bind(self.ada.workspace)
            .execute(&self.admin)
            .await
            .unwrap();
    }
    async fn setup(&self) -> Value {
        self.ok(self.ada, "crm.setup", json!({})).await
    }
    async fn views(&self, who: Principal) -> usize {
        let all = self.ok(who, "crm.setup", json!({"of":"deal"})).await;
        all["views"].as_array().unwrap().len()
    }
    async fn field(&self, of: &str, key: &str, kind: &str, more: Value) -> Value {
        let field = json!({"id":id(),"expected":"0","of":of,"key":key,"name":key,"type":kind});
        let input = json!({ "field": with(field, more) });
        self.ok(self.ada, "crm.save", input).await["field"].clone()
    }
    async fn pipeline(&self, who: Principal, of: &Value, more: Value) -> Result<Value, ErrorCode> {
        let edit = json!({"id":of["id"],"expected":of["rev"]});
        let input = json!({ "pipeline": with(edit, more) });
        Ok(self.call(who, "crm.save", input).await?["pipeline"].clone())
    }
}

#[tokio::test]
async fn the_first_pipeline_is_there_once_even_if_two_ask_at_the_same_time() {
    let w = World::new().await;
    // A question of anybody makes it, also one of an agent.
    let ask = |who| w.ok(who, "crm.setup", json!({}));
    let (a, b, c) = tokio::join!(ask(w.ada), ask(w.bob_agent), ask(w.bob));
    assert_eq!((&a, &a), (&b, &c));
    let all = a["pipelines"].as_array().unwrap();
    assert_eq!(all.len(), 1);
    let stages: Vec<_> = all[0]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["kind"].as_str().unwrap(),
                s["probability"].as_u64().unwrap(),
            )
        })
        .collect();
    let open = [20, 40, 60, 80, 90].map(|p| ("open", p));
    assert_eq!(stages, [&open[..], &[("won", 100), ("lost", 0)]].concat());
    assert_eq!(a["settings"]["currency"], "EUR");
    assert_eq!(a["settings"]["company_by_mail"], true);
    assert_eq!(a["settings"]["id"], w.ada.workspace.to_string());
    // It is news for every computer, once, and nobody did it.
    let news = "SELECT count(*) FROM sync_log,jsonb_array_elements(mutations) m WHERE workspace_id=$1 AND m->>'kind'='crm_pipeline'";
    assert_eq!(w.count(news).await, 1);
    // Only what belongs to the people.
    let of = w.ok(w.ada, "crm.setup", json!({"of":"contact"})).await;
    assert_eq!(of["pipelines"], json!([]));
}

#[tokio::test]
async fn settings_fields_and_pipelines_are_for_admins() {
    let w = World::new().await;
    let setup = w.setup().await;
    let line = &setup["pipelines"][0];
    let settings = json!({"settings":{"expected":"1","currency":"CHF"}});
    let field =
        json!({"field":{"id":id(),"expected":"0","of":"deal","key":"a","name":"A","type":"text"}});
    for who in [w.bob, w.ada_agent, w.bob_agent] {
        assert_eq!(w.err(who, "crm.save", settings.clone()).await, Forbidden);
        assert_eq!(w.err(who, "crm.save", field.clone()).await, Forbidden);
        let renamed = w.pipeline(who, line, json!({"name":"Mine"})).await;
        assert_eq!(renamed.unwrap_err(), Forbidden);
    }
    let saved = w.ok(w.ada, "crm.save", settings.clone()).await;
    assert_eq!(saved["settings"]["currency"], "CHF");
    assert_eq!(saved["settings"]["company_by_mail"], true);
    assert_eq!(w.err(w.ada, "crm.save", settings).await, StaleRevision);
}

#[tokio::test]
async fn an_own_field_keeps_its_key_and_its_values() {
    let w = World::new().await;
    let field = w.field(
        "deal",
        "source",
        "choice",
        json!({"options":[{"key":"fair","name":"Fair"}]}),
    );
    let field = field.await;
    let edit =
        |more| json!({ "field": with(json!({"id":field["id"],"expected":field["rev"]}), more) });
    assert_eq!(
        w.err(w.ada, "crm.save", edit(json!({"key":"other"}))).await,
        InvalidInput
    );
    assert_eq!(
        w.err(w.ada, "crm.save", edit(json!({"of":"contact"})))
            .await,
        InvalidInput
    );
    assert_eq!(
        w.err(w.ada, "crm.save", edit(json!({"options":null})))
            .await,
        InvalidInput
    );
    // The key is taken, also while the field is off.
    let off = w
        .ok(w.ada, "crm.save", edit(json!({"archived":true})))
        .await;
    assert_eq!(off["field"]["archived"], true);
    let twin = json!({"field":{"id":id(),"expected":"0","of":"deal","key":"source","name":"Again","type":"text"}});
    let (code, text) = w.says(w.ada, "crm.save", twin.clone()).await;
    assert_eq!(code, InvalidTransition);
    assert!(text.contains("source"), "{text}");
    // The same key of another kind of record is another field.
    let mut other = twin;
    other["field"]["of"] = json!("company");
    w.ok(w.ada, "crm.save", other).await;
    let task =
        json!({"field":{"id":id(),"expected":"0","of":"task","key":"x","name":"X","type":"text"}});
    assert_eq!(w.err(w.ada, "crm.save", task).await, InvalidInput);
}

#[tokio::test]
async fn a_view_is_private_until_its_owner_shares_it() {
    let w = World::new().await;
    let view = json!({"id":id(),"expected":"0","of":"deal","name":"Big ones","layout":"board",
        "rules":{"any":[{"all":[{"field":"cents","is":"more","value":100000}]}]},"columns":["name","cents"],
        "sort":[{"field":"cents","down":true}]});
    let saved = w.ok(w.bob, "crm.save", json!({ "view": view })).await["view"].clone();
    assert_eq!(saved["visibility"], "private");
    assert_eq!((w.views(w.bob).await, w.views(w.ada).await), (1, 0));
    assert_eq!(w.views(w.bob_agent).await, 0);
    let edit =
        |rev: &str, more| json!({ "view": with(json!({"id":saved["id"],"expected":rev}), more) });
    let wrong = w
        .err(w.ada, "crm.save", edit("1", json!({"name":"Mine"})))
        .await;
    assert_eq!(wrong, NotFound);
    let shared = w
        .ok(
            w.bob,
            "crm.save",
            edit("1", json!({"visibility":"workspace"})),
        )
        .await;
    // What was left out stayed.
    assert_eq!(shared["view"]["rules"], saved["rules"]);
    assert_eq!(w.views(w.ada).await, 1);
    // Everybody tunes it, only whose it is takes it back.
    w.ok(
        w.ada,
        "crm.save",
        edit("2", json!({"name":"Large ones","columns":null})),
    )
    .await;
    let hide = w
        .err(
            w.ada,
            "crm.save",
            edit("3", json!({"visibility":"private"})),
        )
        .await;
    assert_eq!(hide, Forbidden);
    w.ok(w.bob, "crm.save", edit("3", json!({"archived":true})))
        .await;
    assert_eq!(w.views(w.bob).await, 0);
    for more in [
        json!({"pipeline":id()}),
        json!({"columns":["name","nothing"]}),
        json!({"sort":[{"field":"fields.gone"}]}),
        json!({"rules":{"any":[{"all":[{"field":"position","is":"filled"}]}]}}),
    ] {
        let new = json!({"id":id(),"expected":"0","of":"deal","name":"X"});
        let view = json!({ "view": with(new, more) });
        assert_eq!(w.err(w.bob, "crm.save", view).await, InvalidInput);
    }
}

#[tokio::test]
async fn a_pipeline_only_takes_stages_that_make_sense() {
    let w = World::new().await;
    let line = w.setup().await["pipelines"][0].clone();
    let stages = line["stages"].clone();
    let but = |n: usize, more: Value| {
        let mut all = stages.clone();
        all[n] = with(all[n].clone(), more);
        json!({ "stages": all })
    };
    let nobody = id();
    for (n, more) in [
        (5, json!({"probability":90})),
        (6, json!({"probability":5})),
        (0, json!({"stale_days":0})),
        (0, json!({"needs":["nothing"]})),
        (0, json!({"needs":["fields.gone"]})),
        (0, json!({"on_enter":[{"do":"tell","who":nobody}]})),
        (
            0,
            json!({"on_enter":[{"do":"set","field":"stage","value":stages[1]["id"]}]}),
        ),
        (
            0,
            json!({"on_enter":[{"do":"set","field":"probability","value":101}]}),
        ),
        (
            0,
            json!({"on_enter":[{"do":"set","field":"close_on","value":"soon"}]}),
        ),
        (
            0,
            json!({"on_enter":[{"do":"set","field":"fields.gone","value":"x"}]}),
        ),
    ] {
        let code = w.pipeline(w.ada, &line, but(n, more.clone())).await;
        let code = code.expect_err(&more.to_string());
        assert_eq!(code, InvalidInput, "{more}");
    }
    w.field("deal", "budget", "money", json!({})).await;
    let good = json!({"stale_days":14,"needs":["cents","fields.budget"],"on_enter":[
        {"do":"task","title":"Call them","days":2,"task":"call"},{"do":"tell","who":w.bob.actor},
        {"do":"set","field":"probability","value":50.0},{"do":"set","field":"fields.budget","value":100.0}]});
    let saved = w
        .pipeline(w.ada, &line, but(1, good.clone()))
        .await
        .unwrap();
    assert_eq!(saved["stages"][1], with(stages[1].clone(), good));
    // Its field cannot go while the stage asks for it.
    let budget = w.setup().await["fields"][0].clone();
    let off = json!({"field":{"id":budget["id"],"expected":budget["rev"],"archived":true}});
    assert_eq!(w.err(w.ada, "crm.save", off).await, InvalidTransition);
    // The last pipeline stays, and a second one cannot borrow a stage.
    let gone = w.pipeline(w.ada, &saved, json!({"archived":true})).await;
    assert_eq!(gone.unwrap_err(), InvalidTransition);
    let new = json!({"id":id(),"rev":"0"});
    let twin = w
        .pipeline(w.ada, &new, json!({"name":"Second","stages":stages}))
        .await;
    assert_eq!(twin.unwrap_err(), InvalidInput);
}

// ---- Deals ----

impl World {
    async fn deal(&self, who: Principal, more: Value) -> Value {
        let new = json!({"id":id(),"expected":"0","name":"Roof"});
        self.ok(who, "deal.save", with(new, more)).await
    }
    fn on(deal: &Value, more: Value) -> Value {
        with(json!({"id":deal["id"],"expected":deal["rev"]}), more)
    }
    async fn edit(&self, who: Principal, deal: &Value, more: Value) -> Value {
        self.ok(who, "deal.save", Self::on(deal, more)).await
    }
    async fn list(&self, who: Principal, input: Value) -> Value {
        self.ok(who, "deal.list", input).await
    }
    /// The stages of the first pipeline: five open ones, won, lost.
    async fn stages(&self) -> Vec<Value> {
        let all = self.setup().await["pipelines"][0]["stages"].clone();
        let all = all.as_array().unwrap();
        all.iter().map(|s| s["id"].clone()).collect()
    }
    /// The same pipeline with more on its stage `n`.
    async fn tune(&self, n: usize, more: Value) {
        let line = self.setup().await["pipelines"][0].clone();
        let mut stages = line["stages"].clone();
        stages[n] = with(stages[n].clone(), more);
        let saved = self.pipeline(self.ada, &line, json!({ "stages": stages }));
        saved.await.unwrap();
    }
    async fn undo(&self, who: Principal, deal: &Value) -> Result<Value, ErrorCode> {
        let subject = json!({"subject":format!("deal:{}", s(&deal["id"])),"limit":1});
        let last = self.ok(who, "event.list", subject).await["items"][0].clone();
        self.call(who, "event.undo", json!({"event_id":last["id"]}))
            .await
    }
    async fn read(&self, who: Principal, deal: &Value) -> Value {
        self.list(who, json!({"id":deal["id"]})).await["items"][0].clone()
    }
    async fn moves(&self) -> i64 {
        let all = "SELECT count(*) FROM deal_moves WHERE workspace_id=$1";
        self.count(all).await
    }
    async fn today(&self) -> String {
        sqlx::query_scalar("SELECT ((now() AT TIME ZONE 'UTC')::date)::text")
            .fetch_one(&self.admin)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_new_deal_starts_in_the_first_stage_and_closes_with_the_month() {
    let w = World::new().await;
    let stages = w.stages().await;
    let deal = w.deal(w.ada, json!({"cents":120000})).await;
    assert_eq!(
        (&deal["stage"], &deal["currency"]),
        (&stages[0], &json!("EUR"))
    );
    assert_eq!(deal["owner"], w.ada.actor.to_string());
    let last = "SELECT count(*) FROM deals WHERE workspace_id=$1 AND close_on=(date_trunc('month',now() AT TIME ZONE 'UTC')+interval '1 month -1 day')::date";
    assert_eq!(w.count(last).await, 1);
    assert_eq!(w.moves().await, 1);
    // An agent keeps it for its person, and somebody can say that it has no day and no owner.
    let other = w
        .deal(w.bob_agent, json!({"close_on":null,"stage":stages[2]}))
        .await;
    assert_eq!(other["owner"], w.bob.actor.to_string());
    assert_eq!(
        (&other["close_on"], &other["stage"]),
        (&json!(null), &stages[2])
    );
    for more in [
        json!({"name":null}),
        json!({"stage":id()}),
        json!({"pipeline":id()}),
        json!({"cents":200_000_000_000_000_i64}),
        json!({"companies":[id()]}),
        json!({"contacts":[id()]}),
        json!({"labels":[id()]}),
        json!({"project":id()}),
        json!({"owner":id()}),
        json!({"reason":"Too soon"}),
        json!({"fields":{"nothing":1}}),
    ] {
        let new = json!({"id":id(),"expected":"0","name":"Roof"});
        let mut new = with(new, more.clone());
        new.as_object_mut()
            .unwrap()
            .retain(|k, v| k != "name" || !v.is_null());
        assert_eq!(w.err(w.ada, "deal.save", new).await, InvalidInput, "{more}");
    }
}

#[tokio::test]
async fn winning_losing_and_reopening_keep_the_clocks() {
    let w = World::new().await;
    let st = w.stages().await;
    let today = json!(w.today().await);
    let deal = w
        .deal(w.ada, json!({"close_on":"2099-01-31","probability":70}))
        .await;
    let same = w
        .edit(w.ada, &deal, json!({"name":"Big roof","stage":st[0]}))
        .await;
    assert_eq!(same["stage_since"], deal["stage_since"]);
    let won = w
        .edit(w.ada, &same, json!({"stage":st[5],"reason":"Price"}))
        .await;
    assert_ne!(won["stage_since"], deal["stage_since"]);
    assert_eq!(
        (&won["close_on"], &won["reason"]),
        (&today, &json!("Price"))
    );
    assert!(won["closed"].is_string() && won["probability"].is_null());
    // The first closing stays while it is won.
    let more = w.edit(w.ada, &won, json!({"cents":5})).await;
    assert_eq!(
        (&more["closed"], &more["reason"]),
        (&won["closed"], &won["reason"])
    );
    // Lost is another end, and why it was won says nothing about it.
    let lost = w.edit(w.ada, &more, json!({"stage":st[6]})).await;
    assert_ne!(lost["closed"], won["closed"]);
    assert_eq!(lost["reason"], json!(null));
    let open = w.edit(w.ada, &lost, json!({"stage":st[1]})).await;
    assert_eq!(
        (&open["closed"], &open["reason"]),
        (&json!(null), &json!(null))
    );
    // A day that lies behind stays.
    let past = json!({"stage":st[5],"close_on":"2020-02-03"});
    let past = w.edit(w.ada, &open, past).await;
    assert_eq!(past["close_on"], "2020-02-03");
    // Made, won, lost, open, won.
    assert_eq!(w.moves().await, 5);
}

#[tokio::test]
async fn of_two_moves_at_the_same_moment_one_wins() {
    let w = World::new().await;
    let st = w.stages().await;
    let deal = w.deal(w.ada, json!({})).await;
    let go = |who, stage: &Value| {
        w.call(
            who,
            "deal.save",
            World::on(&deal, json!({ "stage": stage })),
        )
    };
    let (a, b) = tokio::join!(go(w.ada, &st[1]), go(w.bob, &st[5]));
    let (won, lost) = if a.is_ok() { (a, b) } else { (b, a) };
    assert_eq!(lost.unwrap_err(), StaleRevision);
    assert_eq!(w.moves().await, 2);
    let held = w.read(w.ada, &deal).await;
    assert_eq!(held["stage"], won.unwrap()["stage"]);
}

#[tokio::test]
async fn a_stage_says_everything_that_is_missing() {
    let w = World::new().await;
    let st = w.stages().await;
    w.field("deal", "budget", "money", json!({})).await;
    w.tune(1, json!({"needs":["cents","next","fields.budget"]}))
        .await;
    let deal = w.deal(w.ada, json!({"next":"Call"})).await;
    let go = World::on(&deal, json!({"stage":st[1]}));
    let (code, text) = w.says(w.ada, "deal.save", go).await;
    assert_eq!(code, InvalidInput);
    assert!(text.contains("cents, fields.budget"), "{text}");
    assert!(!text.contains("next"), "{text}");
    // It is still where it was, and nothing was written.
    assert_eq!(w.moves().await, 1);
    let all = json!({"stage":st[1],"cents":1,"fields":{"budget":5}});
    let there = w.edit(w.ada, &deal, all).await;
    // What is in the stage already is not asked again.
    w.edit(w.ada, &there, json!({"cents":null})).await;
}

#[tokio::test]
async fn a_deal_stands_between_two_others_also_when_the_room_is_used_up() {
    let w = World::new().await;
    let st = w.stages().await;
    let mut all = vec![];
    for name in ["c", "b", "a"] {
        all.push(w.deal(w.ada, json!({ "name": name })).await);
    }
    let order = async || {
        let all = w.list(w.ada, json!({"stage":st[0]})).await;
        let all = all["items"].as_array().unwrap().clone();
        let place = |d: &Value| d["position"].as_f64().unwrap();
        assert!(all.windows(2).all(|p| place(&p[1]) - place(&p[0]) > 1e-5));
        all.iter()
            .map(|d| s(&d["name"]).to_owned())
            .collect::<String>()
    };
    assert_eq!(order().await, "abc");
    // `c` goes right under `a`, so close that there is no room any more.
    let a = w.read(w.ada, &all[2]).await["position"].as_f64().unwrap();
    let c = w.edit(w.ada, &all[0], json!({"position":a + 1e-7})).await;
    assert_eq!(order().await, "acb");
    // The answer has the place that it really got, and the others are news with a new revision.
    assert_eq!(w.read(w.ada, &c).await, c);
    assert_eq!(c["rev"], "2");
    assert_eq!(w.read(w.ada, &all[1]).await["rev"], "2");
}

#[tokio::test]
async fn a_private_deal_is_in_nobody_elses_list_or_sum() {
    let w = World::new().await;
    let st = w.stages().await;
    w.deal(w.ada, json!({"cents":1001,"probability":50})).await;
    w.deal(w.ada, json!({"cents":500,"currency":"USD"})).await;
    let mine = w
        .deal(w.ada, json!({"cents":70000,"scope":"private"}))
        .await;
    let sums = |of: &Value| {
        let all = of["sums"].as_array().unwrap().clone();
        let one = |s: &Value| {
            assert_eq!(s["stage"], st[0]);
            let n = |k: &str| s[k].as_i64().unwrap();
            (
                s["currency"].as_str().unwrap().to_owned(),
                n("count"),
                n("cents"),
                n("weighted"),
            )
        };
        all.iter().map(one).collect::<Vec<_>>()
    };
    let (eur, usd) = (
        |n, c, w| ("EUR".to_owned(), n, c, w),
        ("USD".to_owned(), 1, 500, 100),
    );
    for who in [w.bob, w.bob_agent] {
        let seen = w.list(who, json!({})).await;
        assert_eq!(sums(&seen), [eur(1, 1001, 501), usd.clone()]);
        assert_eq!(seen["total_count"], 2);
        assert_eq!(
            w.list(who, json!({"id":mine["id"]})).await["total_count"],
            0
        );
        let save = World::on(&mine, json!({"cents":1}));
        assert_eq!(w.err(who, "deal.save", save).await, NotFound);
    }
    // An agent counts what is private for its person only if it was allowed to read it.
    let seen = w.list(w.ada_agent, json!({})).await;
    assert_eq!(sums(&seen), [eur(1, 1001, 501), usd.clone()]);
    w.sql(&format!(
        "UPDATE connections SET scopes=ARRAY['{}'] WHERE workspace_id=$1 AND actor_id='{}'",
        access::PRIVATE_SCOPE,
        w.ada_agent.actor
    ))
    .await;
    for who in [w.ada, w.ada_agent] {
        assert_eq!(
            sums(&w.list(who, json!({})).await),
            [eur(2, 71001, 14501), usd.clone()]
        );
    }
    // Nobody else looks after it, and only its owner shares it.
    let give = World::on(&mine, json!({"owner":w.bob.actor}));
    assert_eq!(w.err(w.ada, "deal.save", give).await, InvalidTransition);
    w.edit(
        w.ada,
        &mine,
        json!({"scope":"workspace","owner":w.bob.actor}),
    )
    .await;
    assert_eq!(w.list(w.bob, json!({})).await["total_count"], 3);
    // Pages: the sums are over everything.
    let mut seen = vec![];
    let mut cursor = Value::Null;
    loop {
        let mut ask = json!({"limit":1});
        if !cursor.is_null() {
            ask["cursor"] = cursor;
        }
        let page = w.list(w.bob, ask).await;
        assert_eq!(sums(&page).len(), 2);
        seen.push(page["items"][0]["id"].clone());
        cursor = page["cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    seen.dedup();
    assert_eq!(seen.len(), 3);
}

#[tokio::test]
async fn the_list_finds_what_was_asked_for() {
    let w = World::new().await;
    let st = w.stages().await;
    let firm = json!({"id":id(),"name":"Hill 100%"});
    w.sql(&format!(
        "INSERT INTO companies(workspace_id,id,creator_id,name) SELECT $1,'{}',id,'Hill 100%' FROM actors WHERE workspace_id=$1 LIMIT 1",
        s(&firm["id"])
    ))
    .await;
    let roof = w.deal(w.ada, json!({"companies":[firm["id"]]})).await;
    let won = w.deal(w.bob, json!({"name":"Door_1","stage":st[5]})).await;
    let gone = w.deal(w.bob, json!({"name":"Gone","archived":true})).await;
    w.sql("UPDATE deals SET last_at=now()-interval '9 days',created_at=now()-interval '20 days' WHERE workspace_id=$1 AND name='Roof'")
        .await;
    for (ask, found) in [
        (json!({}), vec![&won, &roof]),
        (json!({"text":"rÓof"}), vec![&roof]),
        (
            json!({"rules":{"any":[{"all":[{"field":"stage","is":"any_of","value":[st[5]]}]}]}}),
            vec![&won],
        ),
        (json!({"text":"r_1"}), vec![&won]),
        (json!({"text":"r_o"}), vec![]),
        (json!({"state":"won"}), vec![&won]),
        (json!({"stage":st[0]}), vec![&roof]),
        (json!({"owner":w.bob.actor}), vec![&won]),
        (json!({"company":firm["id"]}), vec![&roof]),
        (json!({"contact":id()}), vec![]),
        (json!({"quiet_days":9}), vec![&roof]),
        (json!({"quiet_days":10}), vec![]),
        (json!({"archived":true}), vec![&gone]),
        (json!({"id":gone["id"]}), vec![&gone]),
    ] {
        let seen = w.list(w.ada, ask.clone()).await;
        let ids = |all: Vec<&Value>| {
            let mut all: Vec<_> = all.iter().map(|d| s(&d["id"]).to_owned()).collect();
            all.sort();
            all
        };
        let items = seen["items"].as_array().unwrap().iter().collect();
        assert_eq!(ids(items), ids(found), "{ask}");
    }
    // In the order that was asked for.
    for (down, first) in [(false, &won), (true, &roof)] {
        let ask = json!({"sort":[{"field":"name","down":down}],"limit":1});
        let page = w.list(w.ada, ask.clone()).await;
        assert_eq!(
            (&page["items"][0]["id"], &page["total_count"]),
            (&first["id"], &json!(2))
        );
        let next = w
            .list(w.ada, with(ask, json!({"cursor":page["cursor"]})))
            .await;
        assert_ne!(next["items"][0]["id"], first["id"]);
    }
}

#[tokio::test]
async fn an_agent_replaces_what_a_person_wrote_only_when_told() {
    let w = World::new().await;
    let deal = w.deal(w.ada, json!({"cents":100})).await;
    let more = World::on(&deal, json!({"cents":200,"next":"Call"}));
    let (code, text) = w.says(w.ada_agent, "deal.save", more.clone()).await;
    assert_eq!(code, InvalidTransition);
    assert!(text.contains("cents") && !text.contains("next"), "{text}");
    // Blanks it fills, and what it wrote itself it may change.
    let deal = w.edit(w.ada_agent, &deal, json!({"next":"Call"})).await;
    let deal = w.edit(w.ada_agent, &deal, json!({"next":"Write"})).await;
    let deal = w
        .edit(w.ada_agent, &deal, json!({"cents":200,"told":true}))
        .await;
    assert_eq!(deal["cents"], 200);
    // A deal of somebody else is not for it, told or not.
    let more = World::on(&deal, json!({"about":"x","told":true}));
    assert_eq!(w.err(w.bob_agent, "deal.save", more).await, Forbidden);
    w.edit(w.bob, &deal, json!({"about":"x"})).await;
}

#[tokio::test]
async fn a_stage_does_its_work_once_for_a_move() {
    let w = World::new().await;
    let st = w.stages().await;
    w.field("deal", "budget", "money", json!({})).await;
    w.tune(
        1,
        json!({"needs":["next"],"on_enter":[
            {"do":"task","title":"Call them","days":2,"task":"call"},
            {"do":"task","title":"Look at it","days":0,"to":w.bob.actor},
            {"do":"tell","who":w.bob.actor},{"do":"set","field":"next","value":"Wait"},
            {"do":"set","field":"fields.budget","value":7},{"do":"set","field":"probability","value":55}]}),
    )
    .await;
    let tasks = "SELECT count(*) FROM issues WHERE workspace_id=$1";
    let news = "SELECT count(*) FROM requests WHERE workspace_id=$1";
    let deal = w.deal(w.ada, json!({})).await;
    assert_eq!((w.count(tasks).await, w.count(news).await), (0, 0));
    // An agent moves it: the work is the same, and needs no yes.
    let there = json!({"stage":st[1],"probability":60});
    let there = w.edit(w.ada_agent, &deal, there).await;
    assert_eq!(
        (&there["next"], &there["fields"]["budget"]),
        (&json!("Wait"), &json!(7.0))
    );
    // What was said in the same save counts more.
    assert_eq!(there["probability"], 60);
    assert_eq!((w.count(tasks).await, w.count(news).await), (2, 1));
    let right = format!(
        "SELECT count(*) FROM issues i WHERE workspace_id=$1 AND about_deals=ARRAY['{}'::uuid] AND status='todo'
           AND (title='Call them' AND task='call' AND assignee_id='{}' AND due_on=(now() AT TIME ZONE 'UTC')::date+2
             OR title='Look at it' AND assignee_id='{}')",
        s(&deal["id"]), w.ada.actor, w.bob.actor
    );
    assert_eq!(w.count(&right).await, 2);
    // Another save in the stage does nothing. Coming back does it again.
    let there = w
        .edit(w.ada, &there, json!({"stage":st[1],"cents":3}))
        .await;
    assert_eq!(w.count(tasks).await, 2);
    let away = w.edit(w.ada, &there, json!({"stage":st[0]})).await;
    // What a stage wrote is nobody's word: an agent may change it.
    let away = w.edit(w.ada_agent, &away, json!({"next":"Now"})).await;
    // Taking the way back is no new move.
    let back = w.edit(w.ada, &away, json!({"stage":st[1]})).await;
    assert_eq!((w.count(tasks).await, w.count(news).await), (4, 2));
    let away = w.edit(w.ada, &back, json!({"stage":st[0]})).await;
    w.undo(w.ada, &away).await.unwrap();
    assert_eq!(w.read(w.ada, &away).await["stage"], st[1]);
    assert_eq!((w.count(tasks).await, w.count(news).await), (4, 2));
    let acted = "SELECT count(*) FROM deal_moves WHERE workspace_id=$1 AND acted";
    assert_eq!(w.count(acted).await, 2);
    // Nobody hears of a private deal through a stage.
    let mine = json!({"scope":"private","stage":st[1]});
    w.deal(w.ada, mine).await;
    assert_eq!((w.count(tasks).await, w.count(news).await), (6, 2));
    let hers = format!(
        "SELECT count(*) FROM issues WHERE workspace_id=$1 AND scope='private' AND assignee_id='{}'",
        w.ada.actor
    );
    assert_eq!(w.count(&hers).await, 2);
}

#[tokio::test]
async fn taking_a_move_back_brings_the_closing_and_the_reason() {
    let w = World::new().await;
    let st = w.stages().await;
    let deal = w
        .deal(w.ada, json!({"close_on":"2099-01-31","probability":70}))
        .await;
    let lost = w
        .edit(w.ada, &deal, json!({"stage":st[6],"reason":"Price"}))
        .await;
    let same = |a: &Value, b: &Value| {
        let plain = |d: &Value| {
            let mut d = d.clone();
            d["rev"] = Value::Null;
            d
        };
        assert_eq!(plain(a), plain(b));
    };
    // Back to open: the day, the percentage and the clock of the stage as they were.
    w.undo(w.ada, &lost).await.unwrap();
    let back = w.read(w.ada, &deal).await;
    same(&back, &deal);
    assert_eq!(w.moves().await, 3);
    // And a reopened one is lost again, for the same reason since the same moment.
    let lost = w
        .edit(w.ada, &back, json!({"stage":st[6],"reason":"Price"}))
        .await;
    let open = w.edit(w.ada, &lost, json!({"stage":st[2]})).await;
    w.undo(w.ada, &open).await.unwrap();
    same(&w.read(w.ada, &deal).await, &lost);
    assert_eq!(w.moves().await, 6);
    // Somebody changed the same field since: not over their head.
    let deal = w.read(w.ada, &deal).await;
    let moved = w.edit(w.ada, &deal, json!({"stage":st[3]})).await;
    let first = json!({"subject":format!("deal:{}", s(&deal["id"])),"limit":1});
    let first = w.ok(w.ada, "event.list", first).await["items"][0]["id"].clone();
    w.edit(w.bob, &moved, json!({"stage":st[4]})).await;
    let late = w
        .err(w.ada, "event.undo", json!({ "event_id": first }))
        .await;
    assert_eq!(late, StaleRevision);
    // Taking back that it was made puts it away.
    let new = w.deal(w.ada, json!({"name":"Door"})).await;
    w.undo(w.ada, &new).await.unwrap();
    assert_eq!(w.read(w.ada, &new).await["archived"], true);
}

#[tokio::test]
async fn deals_go_where_somebody_says_when_their_stage_goes() {
    let w = World::new().await;
    let st = w.stages().await;
    let deal = w.deal(w.ada, json!({"stage":st[1]})).await;
    let line = w.setup().await["pipelines"][0].clone();
    let mut less = line["stages"].clone();
    less.as_array_mut().unwrap().remove(1);
    let gone = w.pipeline(w.ada, &line, json!({ "stages": less })).await;
    assert_eq!(gone.unwrap_err(), InvalidTransition);
    let to = json!({ "stages": less, "moved": { s(&st[1]): st[2] } });
    w.pipeline(w.ada, &line, to).await.unwrap();
    let now = w.read(w.bob, &deal).await;
    assert_eq!((&now["stage"], &now["rev"]), (&st[2], &json!("2")));
    assert_eq!(w.moves().await, 2);
}

// ---- The report ----

#[tokio::test]
async fn the_report_counts_what_its_viewer_sees_and_mixes_no_currencies() {
    let w = World::new().await;
    let st = w.stages().await;
    let line = w.setup().await["pipelines"][0].clone();
    let goals = json!({"goals":[{"person":w.ada.actor,"money":{"currency":"EUR","cents":1000}},
        {"person":w.bob.actor,"money":{"currency":"EUR","cents":500}}]});
    w.pipeline(w.ada, &line, goals).await.unwrap();
    let won = |cents: i64, day: &str| json!({"cents":cents,"stage":st[5],"close_on":day});
    w.deal(w.ada, won(700, "2024-01-15")).await;
    w.deal(
        w.ada,
        with(won(30, "2024-03-31"), json!({"currency":"USD"})),
    )
    .await;
    // What an agent looks after counts for its person.
    let agents = json!({"owner":w.bob_agent.actor});
    w.deal(w.bob, with(won(50, "2024-03-01"), agents)).await;
    w.deal(w.ada, won(9000, "2023-12-31")).await;
    w.deal(w.ada, won(9000, "2024-04-01")).await;
    w.deal(
        w.ada,
        with(won(9000, "2024-02-02"), json!({"scope":"private"})),
    )
    .await;
    w.deal(
        w.ada,
        with(won(9000, "2024-02-02"), json!({"archived":true})),
    )
    .await;
    for (reason, cents) in [
        (json!("Price"), 10),
        (json!("price "), 20),
        (json!(null), 5),
    ] {
        let lost = json!({"stage":st[6],"close_on":"2024-02-10","reason":reason,"cents":cents});
        w.deal(w.bob, lost).await;
    }
    let open = json!({"cents":333,"probability":50,"close_on":"2024-02-20","owner":null});
    w.deal(w.ada, open).await;
    // Everything was made today, and three of them long ago.
    w.sql("UPDATE deals SET created_at='2024-01-05T12:00:00Z' WHERE workspace_id=$1 AND cents IN (700,30,50)")
        .await;
    let ask = json!({"from":"2024-01-01","to":"2024-03-31"});
    let eur = |cents: i64| json!([{"currency":"EUR","cents":cents}]);
    let sum = |count: u32, cents: i64| json!({"count":count,"money":eur(cents)});
    let r = w.ok(w.bob, "crm.report", ask.clone()).await;
    let both = json!([{"currency":"EUR","cents":750},{"currency":"USD","cents":30}]);
    assert_eq!(r["won"], json!({"count":3,"money":both}));
    assert_eq!(r["lost"], sum(3, 35));
    assert_eq!(r["created"], json!({"count":3,"money":both}));
    assert_eq!((&r["open"], &r["weighted"]), (&sum(1, 333), &eur(167)));
    // 10, 86 and 56 days.
    let days = r["days_to_win"].as_f64().unwrap();
    assert!((days - 152.0 / 3.0).abs() < 1e-9, "{days}");
    let month = |n: usize, k: &str| r["months"][n][k].clone();
    assert_eq!(r["months"].as_array().unwrap().len(), 3);
    assert_eq!(
        (month(0, "month"), month(0, "won")),
        (json!("2024-01-01"), eur(700))
    );
    assert_eq!((month(1, "won"), month(1, "open")), (json!([]), eur(333)));
    assert_eq!(
        (month(1, "weighted"), month(1, "goal")),
        (eur(167), eur(1500))
    );
    assert_eq!(
        month(2, "won"),
        json!([{"currency":"EUR","cents":50},{"currency":"USD","cents":30}])
    );
    let why: Vec<_> = r["reasons"].as_array().unwrap().iter().collect();
    assert_eq!(why.len(), 2);
    assert_eq!(
        (&why[0]["reason"], &why[0]["lost"]),
        (&json!(null), &sum(1, 5))
    );
    assert_eq!(s(&why[1]["reason"]).to_lowercase(), "price");
    assert_eq!(why[1]["lost"], sum(2, 30));
    let person = |r: &Value, who: Value| {
        let all = r["people"].as_array().unwrap().iter();
        all.clone().find(|p| p["person"] == who).cloned()
    };
    let bob = person(&r, json!(w.bob.actor)).unwrap();
    assert_eq!(
        (&bob["won"], &bob["lost"], &bob["goal"]),
        (&sum(1, 50), &sum(3, 35), &eur(1500))
    );
    assert_eq!(person(&r, json!(null)).unwrap()["open"], sum(1, 333));
    // Its owner sees the private one as well, and only the own ones if that is the question.
    let own = with(ask.clone(), json!({"owner":w.ada.actor}));
    let own = w.ok(w.ada, "crm.report", own).await;
    assert_eq!(own["won"]["count"], 3);
    assert_eq!(own["won"]["money"][0]["cents"], 9700);
    assert_eq!(own["months"][0]["goal"], eur(1000));
    assert_eq!(own["people"].as_array().unwrap().len(), 1);
    for more in [
        json!({"owner":id()}),
        json!({"pipeline":id()}),
        json!({"from":"1980-01-01"}),
    ] {
        let ask = with(ask.clone(), more);
        assert_eq!(w.err(w.ada, "crm.report", ask).await, InvalidInput);
    }
}

#[tokio::test]
async fn the_report_knows_the_way_through_the_stages_and_what_people_did() {
    let w = World::new().await;
    let st = w.stages().await;
    // One goes on and is won, one goes back, one stays.
    let a = w.deal(w.ada, json!({})).await;
    let a = w.edit(w.ada, &a, json!({"stage":st[1]})).await;
    w.edit(w.ada, &a, json!({"stage":st[5]})).await;
    let b = w.deal(w.bob, json!({"stage":st[1]})).await;
    w.edit(w.bob, &b, json!({"stage":st[0]})).await;
    let c = w.deal(w.bob, json!({})).await;
    // The last move of every deal is a day old, the one before it three days, and so on.
    w.sql(
        "UPDATE deal_moves m SET at=now()-make_interval(days=>(2*o.n-1)::int) FROM (SELECT id,
           row_number() OVER (PARTITION BY deal_id ORDER BY at DESC) AS n FROM deal_moves WHERE workspace_id=$1) o WHERE o.id=m.id",
    )
    .await;
    let ask = json!({"from":"2026-01-01","to":"2030-12-31"});
    let r = w.ok(w.ada, "crm.report", ask.clone()).await;
    let stage = |r: &Value, n: usize| {
        let s = &r["stages"][n];
        assert_eq!(s["stage"], st[n]);
        let of = |k: &str| s[k].as_u64().unwrap();
        (
            s["now"]["count"].as_u64().unwrap(),
            of("came"),
            of("went_on"),
        )
    };
    assert_eq!(r["stages"].as_array().unwrap().len(), 7);
    assert_eq!(stage(&r, 0), (2, 3, 1));
    assert_eq!(stage(&r, 1), (0, 2, 1));
    assert_eq!(stage(&r, 5), (1, 1, 1));
    let days = |n: usize| r["stages"][n]["days"].as_f64();
    // Two, one and one day in the first stage, twice two days in the second.
    assert!((days(0).unwrap() - 4.0 / 3.0).abs() < 0.01, "{:?}", days(0));
    assert!((days(1).unwrap() - 2.0).abs() < 0.01, "{:?}", days(1));
    assert_eq!((days(2), days(5)), (None, None));
    // Another pipeline has none of it.
    let new = json!({"id":id(),"rev":"0"});
    let fresh: Vec<Value> = [("open", 50), ("won", 100), ("lost", 0)]
        .map(|(kind, p)| json!({"id":id(),"name":kind,"kind":kind,"probability":p}))
        .to_vec();
    let more = json!({"name":"Second","stages":fresh});
    let second = w.pipeline(w.ada, &new, more).await.unwrap();
    let ask2 = with(ask.clone(), json!({"pipeline":second["id"]}));
    let none = w.ok(w.ada, "crm.report", ask2).await;
    assert_eq!(none["stages"].as_array().unwrap().len(), 3);
    assert_eq!(none["created"]["count"], 0);

    // Notes, calls and tasks, of the person behind an agent. A note about a private deal is private.
    let mine = w.deal(w.ada, json!({"scope":"private"})).await;
    for (who, kind, deal) in [
        (w.bob, "call", &c),
        (w.bob_agent, "call", &c),
        (w.ada, "meeting", &c),
        (w.ada, "note", &mine),
    ] {
        w.sql(&format!(
            "INSERT INTO contact_notes(workspace_id,author_id,kind,at,text,deals) VALUES($1,'{}','{kind}',now(),'x',ARRAY['{}'::uuid])",
            who.actor,
            s(&deal["id"])
        ))
        .await;
    }
    let task = json!({"id":id(),"mode":"commit","fields":{"title":"Call","assignee":w.bob.actor,"about":{"deals":[c["id"]]}}});
    let task = w.ok(w.bob, "issue.create", task).await["value"].clone();
    let did = async |viewer, of: Principal| {
        let r = w.ok(viewer, "crm.report", ask.clone()).await;
        let all = r["people"].as_array().unwrap().iter();
        let p = all
            .clone()
            .find(|p| p["person"] == json!(of.actor))
            .unwrap();
        ["notes", "calls", "emails", "meetings", "tasks"].map(|k| p[k].as_u64().unwrap())
    };
    assert_eq!(did(w.bob, w.bob).await, [0, 2, 0, 0, 0]);
    let done = json!({"id":task["id"],"expected":task["rev"],"status":"done"});
    w.ok(w.bob, "issue.transition", done).await;
    assert_eq!(did(w.ada, w.bob).await, [0, 2, 0, 0, 1]);
    assert_eq!(did(w.bob, w.ada).await, [0, 0, 0, 1, 0]);
    assert_eq!(did(w.ada, w.ada).await, [1, 0, 0, 1, 0]);
}

/// Who else may read something is up to the person it belongs to.
#[tokio::test]
async fn only_whose_a_deal_is_changes_who_sees_it() {
    let w = World::new().await;
    w.sql(&format!(
        "UPDATE connections SET scopes=ARRAY['{}'] WHERE workspace_id=$1",
        access::PRIVATE_SCOPE
    ))
    .await;
    for (from, to) in [("private", "workspace"), ("workspace", "private")] {
        let deal = w.deal(w.ada, json!({ "scope": from })).await;
        let turn = World::on(&deal, json!({"scope":to,"told":true}));
        for who in [w.ada_agent, w.bob, w.bob_agent] {
            let code = w.err(who, "deal.save", turn.clone()).await;
            assert!([NotFound, Forbidden].contains(&code), "{from}: {code:?}");
        }
        let turned = w.ok(w.ada, "deal.save", turn).await;
        assert_eq!(turned["scope"], to);
    }
}

#[tokio::test]
async fn a_deal_moves_its_people_and_companies_only_forward() {
    let w = World::new().await;
    let st = w.stages().await;
    let mut ids = vec![];
    for (table, lifecycle) in [
        ("companies", "NULL"),
        ("companies", "'evangelist'"),
        ("contacts", "'lead'"),
        ("contacts", "'other'"),
    ] {
        let id = id();
        w.sql(&format!(
            "INSERT INTO {table}(workspace_id,id,creator_id,name,lifecycle) VALUES($1,'{id}','{}','X',{lifecycle})",
            w.ada.actor
        ))
        .await;
        ids.push(id);
    }
    let now = async || -> Vec<(Option<String>, i64)> {
        sqlx::query_as(
            "SELECT lifecycle,rev FROM (SELECT id,lifecycle,rev FROM companies UNION ALL SELECT id,lifecycle,rev FROM contacts) a
             JOIN unnest($1::uuid[]) WITH ORDINALITY i(id,n) USING(id) ORDER BY n",
        )
        .bind(ids.iter().map(|i| i.parse().unwrap()).collect::<Vec<Id>>())
        .fetch_all(&w.admin)
        .await
        .unwrap()
    };
    let is = |a: Option<&str>, ra, c: &str, rc| {
        let one = |v: Option<&str>, r| (v.map(str::to_owned), r);
        [
            one(a, ra),
            one(Some("evangelist"), 1),
            one(Some(c), rc),
            one(Some("other"), 1),
        ]
    };
    let links = json!({"companies":ids[..2],"contacts":ids[2..]});
    // Nobody hears through a customer that there is a private deal.
    w.deal(w.ada, with(links.clone(), json!({"scope":"private"})))
        .await;
    assert_eq!(now().await, is(None, 1, "lead", 1));
    let deal = w.deal(w.ada, json!({})).await;
    let deal = w.edit(w.ada, &deal, links).await;
    assert_eq!(now().await, is(Some("opportunity"), 2, "opportunity", 2));
    let won = w.edit(w.ada, &deal, json!({"stage":st[5]})).await;
    assert_eq!(now().await, is(Some("customer"), 3, "customer", 3));
    // Neither losing it nor taking the move back makes them less.
    w.undo(w.ada, &won).await.unwrap();
    let deal = w.read(w.ada, &won).await;
    w.edit(w.ada, &deal, json!({"stage":st[6]})).await;
    assert_eq!(now().await, is(Some("customer"), 3, "customer", 3));
    // Every computer hears of it, with the deal that did it.
    let news = "SELECT count(*) FROM sync_log,jsonb_array_elements(mutations) m WHERE workspace_id=$1 AND m->>'kind' IN ('company','contact')";
    assert_eq!(w.count(news).await, 4);
}

// ---- What a review found ----

impl World {
    /// Where somebody is, for the days they see.
    async fn lives(&self, who: Principal, zone: &str) {
        self.sql(&format!(
            "UPDATE actors SET digest_zone='{zone}' WHERE workspace_id=$1 AND id='{}'",
            who.actor
        ))
        .await;
    }
    async fn report(&self, who: Principal, more: Value) -> Value {
        let ask = json!({"from":"2020-01-01","to":"2027-12-31"});
        self.ok(who, "crm.report", with(ask, more)).await
    }
    /// The places of these deals.
    async fn places(&self, all: &[&Value]) -> Vec<f64> {
        let ids: Vec<Id> = all.iter().map(|d| s(&d["id"]).parse().unwrap()).collect();
        sqlx::query_scalar("SELECT d.position FROM unnest($1::uuid[]) WITH ORDINALITY i(id,n) JOIN deals d USING(id) ORDER BY n")
            .bind(ids)
            .fetch_all(&self.admin)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_stage_keeps_what_a_person_wrote() {
    let w = World::new().await;
    let st = w.stages().await;
    w.field("deal", "budget", "money", json!({})).await;
    w.tune(
        1,
        json!({"on_enter":[{"do":"set","field":"cents","value":100},{"do":"set","field":"next","value":"Wait"},
            {"do":"set","field":"fields.budget","value":7}]}),
    )
    .await;
    let theirs = json!({"cents":50000,"fields":{"budget":9}});
    // Whoever moves it, and without a word that they were told to replace it.
    for who in [w.ada_agent, w.ada, w.bob] {
        let deal = w.deal(w.ada, theirs.clone()).await;
        let there = w.edit(who, &deal, json!({"stage":st[1]})).await;
        assert_eq!(there["cents"], 50000);
        assert_eq!(there["fields"]["budget"], 9.0);
        assert_eq!(there["next"], "Wait");
        assert_eq!(there["kept"], json!(["cents", "fields.budget"]));
        // Only that answer says so.
        assert_eq!(w.read(w.ada, &deal).await["kept"], Value::Null);
    }
    // What an agent wrote is replaced, and what a person took away is a blank.
    let deal = w.deal(w.ada_agent, json!({"cents":5})).await;
    let there = w.edit(w.ada, &deal, json!({"stage":st[1]})).await;
    assert_eq!(
        (&there["cents"], &there["kept"]),
        (&json!(100), &json!(null))
    );
    let deal = w.deal(w.ada, json!({"cents":5})).await;
    let deal = w.edit(w.ada, &deal, json!({"cents":null})).await;
    let there = w.edit(w.ada, &deal, json!({"stage":st[1]})).await;
    assert_eq!(
        (&there["cents"], &there["kept"]),
        (&json!(100), &json!(null))
    );
    // And that is the word of the stage now, so an agent may go on with it.
    let there = w.edit(w.ada_agent, &there, json!({"cents":101})).await;
    assert_eq!(there["cents"], 101);
}

#[tokio::test]
async fn an_edit_from_another_time_zone_does_not_close_it_again() {
    let w = World::new().await;
    let st = w.stages().await;
    // It is never the same day in both places.
    w.lives(w.ada, "Pacific/Kiritimati").await;
    w.lives(w.bob, "Pacific/Pago_Pago").await;
    let deal = w.deal(w.ada, json!({"close_on":"2099-01-31"})).await;
    let won = w.edit(w.ada, &deal, json!({"stage":st[5]})).await;
    let day = won["close_on"].clone();
    let more = w.edit(w.bob, &won, json!({"name":"Big roof"})).await;
    assert_eq!(more["close_on"], day);
    // Sent back as it was is no new day either.
    let more = json!({"close_on":day,"stage":st[5],"cents":1});
    let won = World::on(&w.read(w.bob, &won).await, more);
    let won = w.ok(w.bob, "deal.save", won).await;
    assert_eq!(won["close_on"], day);
    // Nor is taking something back.
    let open = w.edit(w.bob, &won, json!({"stage":st[0]})).await;
    w.undo(w.bob, &open).await.unwrap();
    assert_eq!(w.read(w.bob, &won).await["close_on"], day);
    // Whoever does send one that lies ahead of them gets theirs.
    let ahead = w.read(w.bob, &won).await;
    let ahead = w
        .edit(w.bob, &ahead, json!({"close_on":"2098-01-01"}))
        .await;
    assert_ne!(ahead["close_on"], day);
}

#[tokio::test]
async fn deals_and_goals_belong_to_people() {
    let w = World::new().await;
    let line = w.setup().await["pipelines"][0].clone();
    let goals =
        json!({"goals":[{"person":w.ada_agent.actor,"money":{"currency":"EUR","cents":1000}}]});
    let line = w.pipeline(w.ada, &line, goals).await.unwrap();
    assert_eq!(line["goals"][0]["person"], w.ada.actor.to_string());
    // Two goals of one person in one currency are one too many, whatever they were called.
    let twice = json!({"goals":[{"person":w.ada_agent.actor,"money":{"currency":"EUR","cents":1000}},
        {"person":w.ada.actor,"money":{"currency":"EUR","cents":1}}]});
    let twice = w.pipeline(w.ada, &line, twice).await;
    assert_eq!(twice.unwrap_err(), InvalidInput);
    w.deal(w.ada, json!({"cents":100})).await;
    let agents = w
        .deal(w.bob, json!({"cents":200,"owner":w.ada_agent.actor}))
        .await;
    assert_eq!(agents["owner"], w.ada.actor.to_string());
    let mine = json!({"rules":{"any":[{"all":[{"field":"owner","is":"is","value":"me"}]}]}});
    for (who, owner) in [(w.bob, w.ada), (w.bob, w.ada_agent)] {
        let owner = json!({"owner":owner.actor});
        let r = w.report(who, owner.clone()).await;
        assert_eq!(r["open"]["money"][0]["cents"], 300);
        assert_eq!(r["people"].as_array().unwrap().len(), 1);
        assert_eq!(r["months"][0]["goal"][0]["cents"], 1000);
        assert_eq!(w.list(who, owner).await["sums"][0]["cents"], 300);
    }
    for who in [w.ada, w.ada_agent] {
        assert_eq!(w.list(who, mine.clone()).await["sums"][0]["cents"], 300);
    }
}

#[tokio::test]
async fn the_board_gives_no_private_deal_away() {
    let w = World::new().await;
    let st = w.stages().await;
    let deal =
        async |who, scope: &str, more: Value| w.deal(who, with(json!({"scope":scope}), more)).await;
    let a = deal(w.ada, "workspace", json!({})).await;
    let b = deal(w.ada, "workspace", json!({})).await;
    let mine = deal(w.bob, "private", json!({})).await;
    let c = deal(w.ada, "workspace", json!({})).await;
    let hers = deal(w.ada, "private", json!({})).await;
    assert_eq!(w.places(&[&a, &b, &c]).await, [0.0, -1000.0, -2000.0]);
    // On top of what each of them sees.
    assert_eq!(w.places(&[&mine, &hers]).await, [-2000.0, -3000.0]);
    // No room beside a private one is no reason for new numbers, and none beside a shared one is
    // none for the shared ones when a private one asks.
    let near = w
        .edit(w.bob, &mine, json!({"position":-999.99999999}))
        .await;
    let near = w
        .edit(w.bob, &near, json!({"position":-1000.0 + 1e-9}))
        .await;
    assert_eq!(w.places(&[&a, &b, &c]).await, [0.0, -1000.0, -2000.0]);
    assert_eq!(w.read(w.ada, &b).await["rev"], "1");
    let place = near["position"].as_f64().unwrap();
    assert!(place > -1000.0 && place < 0.0, "{place}");
    // New numbers of the shared ones count only them. What is private keeps its neighbours.
    let c = w.edit(w.ada, &c, json!({"position":-1000.0 - 1e-9})).await;
    assert_eq!(w.places(&[&c, &b, &a]).await, [1000.0, 2000.0, 3000.0]);
    let place = w.places(&[&mine, &hers]).await;
    assert!(
        place[0] > 2000.0 && place[0] < 3000.0 && place[1] < 1000.0,
        "{place:?}"
    );
    let seen = w.list(w.bob, json!({"stage":st[0]})).await;
    let order: Vec<_> = seen["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].clone())
        .collect();
    let id = |d: &Value| d["id"].clone();
    assert_eq!(order, [id(&c), id(&b), id(&mine), id(&a)]);
    // Nor when their stage goes and they come behind others.
    let line = w.setup().await["pipelines"][0].clone();
    let mut less = line["stages"].clone();
    less.as_array_mut().unwrap().remove(0);
    let there = w.deal(w.ada, json!({"stage":st[1]})).await;
    deal(w.bob, "private", json!({"stage":st[1],"position":5e6})).await;
    let to = json!({ "stages": less, "moved": { s(&st[0]): st[1] } });
    w.pipeline(w.ada, &line, to).await.unwrap();
    assert_eq!(
        w.places(&[&there, &c, &b, &a]).await,
        [0.0, 1000.0, 2000.0, 3000.0]
    );
    let place = w.places(&[&mine]).await[0];
    assert!(place > 5e6, "{place}");
}

#[tokio::test]
async fn taking_a_move_back_takes_its_tasks_and_news_as_well() {
    let w = World::new().await;
    let st = w.stages().await;
    w.tune(
        1,
        json!({"on_enter":[{"do":"task","title":"Call them","days":2},{"do":"task","title":"Look at it","days":0},
            {"do":"tell","who":w.bob.actor}]}),
    )
    .await;
    let tasks = "SELECT count(*) FROM issues WHERE workspace_id=$1 AND archived_at IS NULL";
    let news = "SELECT count(*) FROM requests WHERE workspace_id=$1 AND state='pending'";
    let deal = w.deal(w.ada, json!({})).await;
    let there = w.edit(w.ada_agent, &deal, json!({"stage":st[1]})).await;
    assert_eq!((w.count(tasks).await, w.count(news).await), (2, 1));
    let undone = w.undo(w.ada, &there).await.unwrap();
    assert_eq!((w.count(tasks).await, w.count(news).await), (0, 0));
    assert_eq!(undone["left"], Value::Null);
    // Going there again makes them once.
    let deal = w.read(w.ada, &deal).await;
    let there = w.edit(w.ada, &deal, json!({"stage":st[1]})).await;
    assert_eq!((w.count(tasks).await, w.count(news).await), (2, 1));
    // A task that somebody works on stays, and so does news that left the house.
    let task: Id = sqlx::query_scalar(
        "SELECT id FROM issues WHERE workspace_id=$1 AND title='Look at it' AND archived_at IS NULL",
    )
    .bind(w.ada.workspace)
    .fetch_one(&w.admin)
    .await
    .unwrap();
    let begin = json!({"id":task,"expected":"1","status":"in_progress"});
    w.ok(w.ada, "issue.transition", begin).await;
    let card: Id =
        sqlx::query_scalar("SELECT id FROM requests WHERE workspace_id=$1 AND state='pending'")
            .bind(w.ada.workspace)
            .fetch_one(&w.admin)
            .await
            .unwrap();
    w.sql(&format!(
        "WITH c AS (INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle) VALUES($1,'slack','T1','{{\"type\":\"slack\"}}','') RETURNING id)
         INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,status)
         SELECT $1,e.id,c.id,'x','{{}}','sent' FROM c,audit_events e WHERE e.workspace_id=$1 AND e.subjects @> ARRAY['request:{card}']"
    ))
    .await;
    let undone = w.undo(w.ada, &there).await.unwrap();
    assert_eq!(w.read(w.ada, &deal).await["stage"], st[0]);
    assert_eq!((w.count(tasks).await, w.count(news).await), (1, 1));
    let mut left: Vec<_> = undone["left"].as_array().unwrap().iter().map(s).collect();
    left.sort();
    assert_eq!(left, [format!("issue:{task}"), format!("request:{card}")]);
    // A deal that was made right there goes with its work.
    let deal = w.deal(w.ada, json!({"stage":st[1]})).await;
    assert_eq!((w.count(tasks).await, w.count(news).await), (3, 2));
    w.undo(w.ada, &deal).await.unwrap();
    assert_eq!((w.count(tasks).await, w.count(news).await), (1, 1));
}

/// The news of a stage named the deal. Once it is private, nobody else reads the name, neither here
/// nor in Slack.
#[tokio::test]
async fn news_of_a_deal_that_goes_private_lose_their_words() {
    let w = World::new().await;
    let st = w.stages().await;
    for n in [1, 2] {
        w.tune(n, json!({"on_enter":[{"do":"tell","who":w.bob.actor}]}))
            .await;
    }
    let other = w.deal(w.ada, json!({"name":"Garden","stage":st[1]})).await;
    let deal = w.deal(w.ada, json!({"name":"Takeover"})).await;
    let deal = w.edit(w.ada, &deal, json!({"stage":st[1]})).await;
    let deal = w.edit(w.ada, &deal, json!({"stage":st[2]})).await;
    // One of them was read before.
    let list = w.ok(w.bob, "request.list", json!({})).await;
    let mut news = list["items"].as_array().unwrap().iter();
    let read = news.find(|r| r["body"]["question"].to_string().contains("Takeover"));
    let read = read.unwrap();
    let seen =
        json!({"id":read["id"],"expected":read["rev"],"reply":{"type":"answer","text":"ok"}});
    let _ = w.call(w.bob, "request.answer", seen).await;
    let public = format!(
        "SELECT count(*) FROM requests r WHERE r.workspace_id=$1 AND {}",
        zack_core::slack_request_visible_sql(None)
    );
    assert_eq!(w.count(&public).await, 3);
    w.sql(
        "WITH c AS (INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle,slack_bot,slack_epoch,slack_envelope,enabled)
           VALUES($1,'slack','T1','{\"type\":\"slack\"}','slack-dm','B1',1,'{}',true) RETURNING id),
           w AS (UPDATE workspaces SET slack_active=true WHERE id=$1)
         INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,status,recipient,item,provider_receipt)
         SELECT $1,e.id,c.id,'x'||e.id,'{\"event\":\"request.opened\"}','sent',r.target_id,'request:'||r.id,'1.1'
         FROM c,requests r JOIN audit_events e ON e.workspace_id=$1 AND e.op='request.ask' AND e.subjects @> ARRAY['request:'||r.id] WHERE r.workspace_id=$1",
    )
    .await;

    let since: i64 = sqlx::query_scalar("SELECT sync_seq FROM workspaces WHERE id=$1")
        .bind(w.ada.workspace)
        .fetch_one(&w.admin)
        .await
        .unwrap();
    w.edit(w.ada, &deal, json!({"scope":"private"})).await;
    let epoch: i64 = sqlx::query_scalar("SELECT access_epoch FROM workspaces WHERE id=$1")
        .bind(w.ada.workspace)
        .fetch_one(&w.admin)
        .await
        .unwrap();
    let mut all = vec![];
    for who in [w.bob, w.bob_agent, w.ada] {
        for op in ["request.list", "inbox.list"] {
            all.push(w.ok(who, op, json!({})).await.to_string());
        }
        // Everything from the start, the commits one by one, and only the last one.
        for from in [Seq::ZERO, Seq::new(1).unwrap(), Seq::new(since).unwrap()] {
            let epoch = Some(Seq::new(epoch).unwrap());
            let page = zack_core::sync::sync_page_for(
                &w.core.pool,
                who,
                from,
                epoch,
                Some(500),
                None,
                true,
            );
            let page = json!(page.await.unwrap());
            if who.actor != w.ada.actor {
                all.push(page.to_string());
            }
        }
    }
    for text in all {
        assert!(!text.contains("Takeover"), "{text}");
    }
    let list = w.ok(w.bob, "request.list", json!({})).await.to_string();
    assert!(list.contains("Garden") && list.contains("This is private now."));
    let waits = "SELECT count(*) FROM requests WHERE workspace_id=$1 AND state='pending'";
    assert_eq!(w.count(waits).await, 1);
    // Slack shows only the other one, and takes back what it showed of this one.
    assert_eq!(w.count(&public).await, 1);
    let back = "SELECT count(*) FROM notification_outbox WHERE workspace_id=$1 AND template_args ? 'redact'";
    assert_eq!(w.count(back).await, 2);
    w.edit(w.ada, &other, json!({"cents":5})).await;
    assert_eq!(w.count(back).await, 2);
}

/// Whoever cannot see a record does not hear from a refusal, a place or a project that it is there.
#[tokio::test]
async fn nothing_counts_what_its_reader_cannot_see() {
    let w = World::new().await;
    let st = w.stages().await;
    let two = json!({"pipeline":{"id":id(),"expected":"0","name":"Two","stages":[
        {"id":id(),"name":"O","kind":"open","probability":10},{"id":id(),"name":"W","kind":"won","probability":100},
        {"id":id(),"name":"L","kind":"lost","probability":0}]}});
    w.ok(w.ada, "crm.save", two).await;
    let line = w.setup().await["pipelines"][0].clone();
    let mut left = line["stages"].as_array().unwrap().clone();
    left.remove(1);
    let mut turned = line["stages"].clone();
    for (n, kind, probability) in [(1, "won", 100), (5, "open", 90)] {
        turned[n]["kind"] = json!(kind);
        turned[n]["probability"] = json!(probability);
    }
    let line = |more: Value| json!({"pipeline":with(json!({"id":line["id"],"expected":line["rev"]}), more)});
    let mut refused = vec![
        line(json!({ "stages": left })),
        line(json!({ "stages": turned })),
        line(json!({"archived":true})),
    ];
    for of in ["contact", "company", "deal"] {
        let field = w.field(of, "secret", "text", json!({})).await;
        let edit = json!({"id":field["id"],"expected":field["rev"],"type":"number"});
        refused.push(json!({ "field": edit }));
        let more = match of {
            "deal" => json!({"name":"Hidden","stage":st[1]}),
            _ => json!({"name":"Hidden"}),
        };
        let new = json!({"id":id(),"expected":"0","scope":"private","fields":{"secret":"x"}});
        w.ok(w.bob, &format!("{of}.save"), with(new, more)).await;
    }
    for input in &refused {
        let said = w.says(w.ada, "crm.save", input.clone()).await;
        let words = "Records you cannot see may be in the way.".to_owned();
        assert_eq!(said, (InvalidTransition, words), "{input}");
    }
    // What the admin sees is named.
    w.deal(w.ada, json!({"stage":st[1]})).await;
    for input in &refused[..3] {
        let (_, words) = w.says(w.ada, "crm.save", input.clone()).await;
        assert!(words.starts_with("There are "), "{words}");
    }

    // The place of a view.
    let view = |visibility: &str| json!({"view":{"id":id(),"expected":"0","of":"deal","name":"V","visibility":visibility}});
    for place in [0.0, 1000.0, 2000.0] {
        let mine = w.ok(w.ada, "crm.save", view("private")).await;
        assert_eq!(mine["view"]["position"], place);
    }
    for (who, visibility, place) in [
        (w.bob, "private", 0.0),
        (w.bob, "workspace", 0.0),
        (w.bob, "workspace", 1000.0),
        (w.bob, "private", 2000.0),
        (w.ada, "private", 3000.0),
    ] {
        let saved = w.ok(who, "crm.save", view(visibility)).await;
        assert_eq!(saved["view"]["position"], place, "{visibility}");
    }

    // A project that sleeps.
    let project = id();
    w.sql(&format!("INSERT INTO projects(workspace_id,id,name,slug,tier,archived_at,quiet_at) VALUES($1,'{project}','Harbor','harbor','produkt',now(),now())"))
        .await;
    let sleeps = "SELECT count(*) FROM projects WHERE workspace_id=$1 AND quiet_at IS NOT NULL";
    let hidden = w.deal(w.ada, json!({"scope":"private","project":project}));
    let hidden = hidden.await;
    let new = json!({"id":id(),"expected":"0","name":"Jo","scope":"private","project":project});
    w.ok(w.ada, "contact.save", new).await;
    let open = json!({"id":id(),"expected":"0","name":"Ann"});
    let open = w.ok(w.ada, "contact.save", open).await;
    w.sql(&format!(
        "UPDATE contacts SET project_id='{project}' WHERE workspace_id=$1 AND name='Ann'"
    ))
    .await;
    let note =
        |about: Value| json!({"id":id(),"expected":"0","kind":"note","text":"Hi","about":about});
    let about = json!({"contacts":[open["id"]],"deals":[hidden["id"]]});
    w.ok(w.ada, "note.save", note(about)).await;
    assert_eq!(w.count(sleeps).await, 1);
    w.ok(w.ada, "note.save", note(json!({"contacts":[open["id"]]})))
        .await;
    assert_eq!(w.count(sleeps).await, 0);
}

#[tokio::test]
async fn a_search_looks_into_any_number_of_own_fields() {
    let w = World::new().await;
    w.stages().await;
    w.sql("INSERT INTO crm_fields(workspace_id,of,key,name,type) SELECT $1,'deal','f'||n,'F'||n,'text' FROM generate_series(1,250) n")
        .await;
    let deal = w.deal(w.ada, json!({"fields":{"f250":"Zirconium"}})).await;
    w.deal(w.ada, json!({})).await;
    let found = w.list(w.ada, json!({"text":"zircon"})).await;
    assert_eq!(
        (&found["total_count"], &found["items"][0]["id"]),
        (&json!(1), &deal["id"])
    );
}

#[tokio::test]
async fn the_report_the_list_and_the_rules_weigh_alike() {
    let w = World::new().await;
    let mut exact = 0;
    for (cents, percent) in [
        // The product has no place in a float.
        (99_999_999_999_951_i64, 99_i64),
        (99_999_999_999_983, 97),
        (1001, 50),
        (-1001, 50),
        (3, 33),
    ] {
        let deal = json!({"cents":cents,"probability":percent});
        w.deal(w.ada, deal).await;
        let all = i128::from(cents) * i128::from(percent);
        exact += (all.abs() + 50) / 100 * all.signum();
    }
    let exact = i64::try_from(exact).unwrap();
    assert_eq!(w.list(w.ada, json!({})).await["sums"][0]["weighted"], exact);
    let r = w.report(w.ada, json!({})).await;
    assert_eq!(r["weighted"][0]["cents"], exact);
    let rule = json!({"rules":{"any":[{"all":[{"field":"weighted","is":"is","value":501}]}]}});
    assert_eq!(w.list(w.ada, rule).await["total_count"], 1);
}

#[tokio::test]
async fn what_a_stage_sets_can_still_be_chosen() {
    let w = World::new().await;
    let st = w.stages().await;
    let options = |keys: &[&str]| {
        let all: Vec<Value> = keys.iter().map(|k| json!({"key":k,"name":k})).collect();
        json!({ "options": all })
    };
    let size = w
        .field("deal", "size", "choice", options(&["s", "m", "l"]))
        .await;
    let words = w.field("deal", "words", "text", json!({})).await;
    w.tune(
        1,
        json!({"name":"Offer","on_enter":[{"do":"set","field":"fields.size","value":"m"},
            {"do":"set","field":"fields.words","value":"many"},{"do":"set","field":"owner","value":w.bob.actor}]}),
    )
    .await;
    let edit = |field: &Value, more| json!({ "field": World::on(field, more) });
    for (field, more) in [
        (&size, options(&["s", "l"])),
        (&size, json!({"archived":true})),
        (&words, json!({"type":"number"})),
    ] {
        let (code, text) = w.says(w.ada, "crm.save", edit(field, more)).await;
        assert_eq!(code, InvalidTransition);
        assert!(text.contains("Offer"), "{text}");
    }
    w.ok(w.ada, "crm.save", edit(&size, options(&["m", "l"])))
        .await;
    // Somebody who left is no reason to stand still.
    let deal = w.deal(w.ada, json!({"owner":null})).await;
    w.sql(&format!(
        "UPDATE actors SET archived_at=now() WHERE workspace_id=$1 AND id='{}'",
        w.bob.actor
    ))
    .await;
    let there = w.edit(w.ada, &deal, json!({"stage":st[1]})).await;
    assert_eq!(
        (&there["fields"]["size"], &there["owner"]),
        (&json!("m"), &json!(null))
    );
}

#[tokio::test]
async fn between_two_pages_only_what_moved_is_out_of_place() {
    let w = World::new().await;
    let mut all = vec![];
    for n in 0..6 {
        all.push(w.deal(w.ada, json!({"name":format!("{n}")})).await);
    }
    let sort = json!({"sort":[{"field":"name"}],"limit":3});
    let first = w.list(w.ada, sort.clone()).await;
    // One goes back over the edge, one is gone, one is new at the end.
    w.edit(w.ada, &all[4], json!({"name":"0 again"})).await;
    w.edit(w.ada, &all[5], json!({"archived":true})).await;
    w.deal(w.ada, json!({"name":"7"})).await;
    let next = with(sort, json!({"cursor":first["cursor"]}));
    let next = w.list(w.ada, next).await;
    let names = |page: &Value| {
        let all = page["items"].as_array().unwrap().iter();
        all.map(|d| s(&d["name"]).to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(
        (names(&first), names(&next)),
        (
            vec!["0".into(), "1".into(), "2".into()],
            vec!["3".into(), "7".into()]
        )
    );
    assert_eq!(next["cursor"], Value::Null);
}

#[tokio::test]
async fn ten_thousand_deals_are_counted_in_a_second() {
    let w = World::new().await;
    let line = w.setup().await["pipelines"][0].clone();
    w.sql(&format!(
        "WITH s AS (SELECT (x->>'id')::uuid AS id,x->>'kind' AS kind,n FROM crm_pipelines p,jsonb_array_elements(p.stages) WITH ORDINALITY x(x,n)
            WHERE p.workspace_id=$1),
          d AS (INSERT INTO deals(workspace_id,creator_id,owner_id,pipeline_id,stage_id,state,name,cents,currency,close_on,closed_at,created_at)
            SELECT $1,'{0}','{0}','{1}',s.id,s.kind,'D'||g,g,'EUR',current_date,CASE WHEN s.kind<>'open' THEN now() END,now()-interval '20 days'
            FROM generate_series(1,10000) g JOIN s ON s.n=1+g%7 RETURNING id)
         INSERT INTO deal_moves(workspace_id,deal_id,pipeline_id,stage_id,state,at)
         SELECT $1,d.id,'{1}',s.id,s.kind,now()-make_interval(days=>(10-s.n)::int) FROM d JOIN s ON s.n<=5",
        w.ada.actor,
        s(&line["id"])
    ))
    .await;
    w.sql("UPDATE deal_moves SET state=state WHERE workspace_id=$1")
        .await;
    for table in ["deals", "deal_moves"] {
        sqlx::query(&format!("ANALYZE {table}"))
            .execute(&w.admin)
            .await
            .unwrap();
    }
    assert_eq!(w.moves().await, 50_000);
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let r = tokio::time::timeout(Duration::from_secs(20), w.report(w.bob, json!({})))
            .await
            .expect("the report takes far too long");
        best = best.min(start.elapsed());
        let stage = |n: usize| {
            (
                r["stages"][n]["came"].clone(),
                r["stages"][n]["went_on"].clone(),
            )
        };
        assert_eq!(stage(0), (json!(10_000), json!(10_000)));
        assert_eq!(stage(4), (json!(10_000), json!(0)));
    }
    println!("the report took {best:?}");
    assert!(best < Duration::from_secs(1), "{best:?}");
}
