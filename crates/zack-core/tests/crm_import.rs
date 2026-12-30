//! Customers from another program: what the look before a run says is what the run does, nothing of a
//! person is replaced, and the whole run can be taken back. Every name and number here is invented.
use serde_json::{Map, Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{path::Path, str::FromStr, time::Duration};
use zack_core::crm::import::{self, Batch, Known, Next, Outside};
use zack_core::{Core, Envelope, Output, Principal};
use zack_proto::{ErrorCode::*, *};

mod common;

struct World {
    admin: PgPool,
    core: Core,
    ada: Principal,
    bob: Principal,
}
fn new_id() -> String {
    Id::new_v4().to_string()
}
fn id(v: &Value) -> Id {
    v.as_str()
        .unwrap_or_else(|| panic!("no id: {v}"))
        .parse()
        .unwrap()
}
impl World {
    async fn new() -> Self {
        let url = std::env::var("DATABASE_URL")
            .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
        let admin = PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("local Postgres");
        let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
        zack_core::run_migrations(&admin, &migrations)
            .await
            .unwrap();
        // The requests run as the runtime role, so row security is part of every assertion.
        let options = sqlx::postgres::PgConnectOptions::from_str(&url)
            .unwrap()
            .options([("role", "zack_runtime")]);
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await
            .unwrap();
        let ada = common::workspace(&admin).await;
        let bob: Id = sqlx::query_scalar(
            "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email) VALUES($1,'Bob Berg','bob','human','member','bob@example.test') RETURNING id",
        )
        .bind(ada.workspace)
        .fetch_one(&admin)
        .await
        .unwrap();
        let connection = sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'test','test','') RETURNING id",
        )
        .bind(ada.workspace)
        .bind(bob)
        .fetch_one(&admin)
        .await
        .unwrap();
        let bob = Principal {
            actor: bob,
            connection,
            ..ada
        };
        Self {
            admin,
            core: Core::new(pool, None),
            ada,
            bob,
        }
    }
    async fn call(&self, who: Principal, op: &str, input: Value) -> Result<Value, ErrorCode> {
        let op = operation(op).unwrap();
        let input = op.parse(input.to_string().as_bytes(), true)?;
        let envelope = Envelope {
            input,
            idempotency_key: (op.kind != Kind::Read).then(new_id),
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        match self.core.dispatch(who, envelope, deadline).await? {
            Output::Public(v) => Ok(v),
            _ => panic!("a secret"),
        }
    }
    async fn import(&self, who: Principal, input: Value) -> Value {
        let shown = input.to_string();
        let done = self.call(who, "crm.import", input).await;
        done.unwrap_or_else(|e| panic!("{e:?}: {shown}"))["runs"][0].clone()
    }
    async fn step(&self, who: Principal, run: &str, step: &str) -> Value {
        self.import(who, json!({"run": {"id": run, "step": step}}))
            .await
    }
    /// What the server does until somebody has to do something.
    async fn drive(&self, run: &str) {
        for _ in 0..500 {
            let next = import::advance(&self.core, self.ada.workspace, run.parse().unwrap()).await;
            if next.unwrap_or_else(|e| panic!("{e:?} in {run}")) == Next::Rest {
                return;
            }
        }
        panic!("it never ends");
    }
    /// Files that are read and looked at.
    async fn files(&self, who: Principal, start: Value, files: &[(&str, &str)]) -> Value {
        let run = new_id();
        let mut input = json!({"id": run, "source": "csv", "zone": "Europe/Berlin"});
        input
            .as_object_mut()
            .unwrap()
            .extend(start.as_object().unwrap().clone());
        self.import(who, json!({"start": input})).await;
        for (n, (of, text)) in files.iter().enumerate() {
            let mut lines = text
                .lines()
                .map(|l| l.split('|').map(str::trim).collect::<Vec<_>>());
            let columns = lines.next().unwrap();
            let rows: Vec<_> = lines.collect();
            let parts = rows.chunks(500).count();
            for (part, rows) in rows.chunks(500).enumerate() {
                let last = n + 1 == files.len() && part + 1 == parts;
                let rows =
                    json!({"id": run, "of": of, "columns": columns, "rows": rows, "last": last});
                self.import(who, json!({"rows": rows})).await;
            }
        }
        self.drive(&run).await;
        let look = self.step(who, &run, "look").await;
        assert_eq!(look["state"], "ready", "{look}");
        look
    }
    /// What the reader of an account of HubSpot hands over, read and looked at.
    async fn account(
        &self,
        name: &str,
        rows: &[(ImportKind, &str, Value)],
        columns: Vec<Known>,
    ) -> Value {
        let run = new_id();
        let key = json!({"ref": "tools/HUBSPOT", "version": "1"});
        let start = json!({"start": {"id": run, "source": "hubspot", "key": key}});
        self.import(self.ada, start).await;
        let batch = Batch {
            account: Some(name.into()),
            rows: rows
                .iter()
                .map(|(of, id, data)| Outside {
                    of: *of,
                    id: (*id).into(),
                    data: data.as_object().unwrap().clone(),
                })
                .collect(),
            columns,
            last: true,
            ..Batch::default()
        };
        let id = run.parse().unwrap();
        assert!(
            import::take(&self.core, self.ada.workspace, id, batch)
                .await
                .unwrap()
        );
        self.drive(&run).await;
        let look = self.step(self.ada, &run, "look").await;
        assert_eq!(look["state"], "ready", "{look}");
        look
    }
    /// A contact as somebody saves it by hand.
    async fn save(&self, who: Principal, name: &str, more: Value) -> Result<Value, ErrorCode> {
        let sql = "SELECT id,rev FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL";
        let sql = format!("{sql} AND name='{name}'");
        let held = self.rows(&sql).await;
        let mut input = match held.first() {
            Some(held) => json!({"id": held["id"], "expected": held["rev"].to_string()}),
            None => json!({"id": new_id(), "expected": "0", "name": name, "scope": "workspace"}),
        };
        let more = more.as_object().unwrap().clone();
        input.as_object_mut().unwrap().extend(more);
        self.call(who, "contact.save", input).await
    }
    /// The run after a look, when somebody did something in between.
    async fn run(&self, who: Principal, look: &Value) -> Value {
        let run = look["id"].as_str().unwrap();
        self.step(who, run, "write").await;
        self.drive(run).await;
        let done = self.step(who, run, "look").await;
        assert_eq!(done["state"], "done", "{done}");
        done
    }
    /// The run after a look, which has to do exactly what the look said.
    async fn write(&self, who: Principal, look: &Value) -> Value {
        let done = self.run(who, look).await;
        assert_eq!(done["counts"], look["counts"]);
        assert_eq!(done["problems"], look["problems"]);
        done
    }
    async fn undo(&self, who: Principal, run: &Value) -> Value {
        let run = run["id"].as_str().unwrap();
        self.step(who, run, "undo").await;
        self.drive(run).await;
        let done = self.step(who, run, "look").await;
        assert_eq!(done["state"], "undone", "{done}");
        done
    }
    /// One JSON value for each row.
    async fn rows(&self, sql: &str) -> Vec<Value> {
        sqlx::query_scalar(&format!("SELECT to_jsonb(x) FROM ({sql}) x"))
            .bind(self.ada.workspace)
            .fetch_all(&self.admin)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    }
    async fn one(&self, sql: &str) -> Value {
        let mut rows = self.rows(sql).await;
        assert_eq!(rows.len(), 1, "{sql}: {rows:?}");
        rows.remove(0)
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
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    /// Everything of the workspace that an import can touch, without what only counts.
    async fn all(&self) -> Vec<Value> {
        self.rows(
            "SELECT to_jsonb(k)-'rev'-'updated_at' AS r FROM contacts k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'rev'-'updated_at' FROM companies k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'rev'-'updated_at' FROM deals k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'rev'-'updated_at' FROM contact_notes k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'rev'-'updated_at' FROM issues k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'rev'-'updated_at' FROM crm_fields k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'rev'-'updated_at' FROM crm_pipelines k WHERE workspace_id=$1 AND archived_at IS NULL
             UNION ALL SELECT to_jsonb(k)-'updated_at' FROM import_links k WHERE workspace_id=$1
             ORDER BY 1",
        )
        .await
    }
}
/// The same records, or only what differs.
fn alike(now: &[Value], before: &[Value]) {
    let only = |a: &[Value], b: &[Value]| {
        a.iter()
            .filter(|r| !b.contains(r))
            .cloned()
            .collect::<Vec<_>>()
    };
    let (new, gone) = (only(now, before), only(before, now));
    assert!(
        new.is_empty() && gone.is_empty(),
        "now {}\nbefore {}",
        json!(new),
        json!(gone)
    );
}
fn count(run: &Value, of: &str) -> [u64; 5] {
    let all = run["counts"].as_array().unwrap();
    let one = all
        .iter()
        .find(|c| c["of"] == of)
        .unwrap_or_else(|| panic!("no {of} in {run}"));
    ["all", "new", "changed", "same", "left_out"].map(|k| one[k].as_u64().unwrap())
}
fn whys(run: &Value) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    run["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (text(&p["why"]), text(&p["with"])))
        .collect()
}

const COMPANIES: &str = "Record ID|Company name|Company Domain Name|City|Number of Employees|Company owner|Parent Company ID|Branche Intern
501|Nordlicht Werke GmbH|nordlicht.example|Kiel|1.200|Bob Berg||Schiffbau
502|Holm Studio||Bonn|12|Nobody Here|501|Design";
const CONTACTS: &str = "Record ID|First Name|Last Name|Email|Phone Number|Associated Company ID|Contact owner|Create Date|Unsubscribed from all email|Kundennummer
901|Ida|Holm|ida@nordlicht.example|+49 431 1|501|Bob Berg|2021-03-04 09:30||0071
902|Jon|Lund|jon@holm.example||502; 501|||true|0072
903|||kai@else.example||||||
904||||+49 1|||||";
const DEALS: &str = "Record ID|Deal Name|Amount|Deal Stage|Pipeline|Close Date|Create Date|Deal owner|Associated Company IDs|Associated Contact IDs
701|New hall|12.500,50|Angebot raus|Neukunden|2030-02-01|2022-01-10 10:00|Bob Berg|501|901
702|Old hall|900,00|Abgeschlossen und gewonnen|Neukunden|2022-05-01 12:00|2022-01-10 10:00||501|901;902
703|No hall|1,00|Abgeschlossen und verloren|Neukunden|2022-06-01|2022-01-10 10:00||502|999";
const NOTES: &str = "Record ID|Activity type|Activity date|Note body|Associated Contact IDs|Associated Deal IDs|Activity assigned to
801|Call|2022-02-01 08:00|They want it in blue.|901|701|Bob Berg
802|Note|2022-02-02 08:00|Sent the plan.|901;902||Nobody Here
803|Note|2022-02-02 08:00|About nobody.|999||";
const TASKS: &str =
    "Record ID|Task title|Due date|Task status|Task type|Assigned to|Associated Contact IDs
601|Call back|2030-01-02 14:30|Not started|Call|Bob Berg|901
602|Send the plan|2022-02-02|Completed|Email||902";
const ALL: [(&str, &str); 5] = [
    ("company", COMPANIES),
    ("contact", CONTACTS),
    ("deal", DEALS),
    ("note", NOTES),
    ("task", TASKS),
];

#[tokio::test]
async fn files_come_over_as_the_look_said_and_only_once() {
    let w = World::new().await;
    let look = w.files(w.ada, json!({"name": "export.zip"}), &ALL).await;
    // The look writes nothing.
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1")
            .await,
        0
    );
    assert_eq!(
        w.count("SELECT count(*) FROM crm_pipelines WHERE workspace_id=$1")
            .await,
        1
    );
    let done = w.write(w.ada, &look).await;
    assert_eq!(count(&done, "company"), [2, 2, 0, 0, 0]);
    assert_eq!(count(&done, "contact"), [4, 3, 0, 0, 1]);
    assert_eq!(count(&done, "deal"), [3, 3, 0, 0, 0]);
    assert_eq!(count(&done, "note"), [3, 2, 0, 0, 1]);
    assert_eq!(count(&done, "task"), [2, 2, 0, 0, 0]);
    assert_eq!(count(&done, "pipeline"), [1, 1, 0, 0, 0]);
    let why = whys(&done);
    for one in [
        ("no_name", ""),
        ("about_nobody", ""),
        ("missing", "contact 999"),
    ] {
        assert!(
            why.contains(&(one.0.into(), one.1.into())),
            "{one:?} in {why:?}"
        );
    }

    let nord = w
        .one("SELECT * FROM companies WHERE workspace_id=$1 AND name='Nordlicht Werke GmbH'")
        .await;
    assert_eq!(
        (&nord["domain"], &nord["city"], &nord["owner_id"]),
        (
            &json!("nordlicht.example"),
            &json!("Kiel"),
            &json!(w.bob.actor)
        )
    );
    assert_eq!(
        (&nord["source"], &nord["creator_id"]),
        (&json!("hubspot"), &json!(w.ada.actor))
    );
    // Neither the employees nor the parent company, which Zack has no place for.
    assert_eq!(nord["fields"], json!({"branche_intern": "Schiffbau"}));
    let holm = w
        .one("SELECT * FROM companies WHERE workspace_id=$1 AND name='Holm Studio'")
        .await;
    assert_eq!(holm["owner_id"], Value::Null);
    let ida = w
        .one("SELECT * FROM contacts WHERE workspace_id=$1 AND name='Ida Holm'")
        .await;
    assert_eq!(
        (&ida["companies"], &ida["email"]),
        (&json!([nord["id"]]), &json!("ida@nordlicht.example"))
    );
    // What the clock showed there in winter, and a number that is a name.
    assert_eq!(ida["created_at"], "2021-03-04T08:30:00+00:00");
    assert_eq!(ida["fields"], json!({"kundennummer": "0071"}));
    // The last thing was a note, the last contact a call.
    assert_eq!(
        (&ida["last_at"], &ida["contacted_at"]),
        (
            &json!("2022-02-02T07:00:00+00:00"),
            &json!("2022-02-01T07:00:00+00:00")
        )
    );
    let jon = w
        .one("SELECT * FROM contacts WHERE workspace_id=$1 AND name='Jon Lund'")
        .await;
    assert_eq!(
        (&jon["companies"], &jon["no_mail"]),
        (&json!([holm["id"], nord["id"]]), &json!(true))
    );
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND name='kai'")
            .await,
        1
    );

    let hall = w.one("SELECT d.*,s->>'name' AS stage FROM deals d JOIN crm_pipelines p USING(workspace_id) CROSS JOIN LATERAL jsonb_array_elements(p.stages) s
        WHERE d.workspace_id=$1 AND p.id=d.pipeline_id AND s->>'id'=d.stage_id::text AND d.name='New hall'").await;
    assert_eq!(
        (&hall["cents"], &hall["currency"], &hall["stage"]),
        (&json!(1_250_050), &json!("EUR"), &json!("Angebot raus"))
    );
    assert_eq!(
        (&hall["state"], &hall["close_on"], &hall["contacts"]),
        (&json!("open"), &json!("2030-02-01"), &json!([ida["id"]]))
    );
    let ends = w.rows("SELECT state,closed_at FROM deals WHERE workspace_id=$1 AND state<>'open' ORDER BY closed_at").await;
    assert_eq!(
        ends[0],
        json!({"state": "won", "closed_at": "2022-05-01T10:00:00+00:00"})
    );
    assert_eq!(ends[1]["state"], "lost");
    let call = w
        .one("SELECT * FROM contact_notes WHERE workspace_id=$1 AND kind='call'")
        .await;
    assert_eq!(
        (&call["contact_id"], &call["contacts"], &call["deals"]),
        (&ida["id"], &json!([ida["id"]]), &json!([hall["id"]]))
    );
    assert_eq!(
        (&call["author_id"], &call["source"]),
        (&json!(w.bob.actor), &json!("hubspot"))
    );
    // Whoever wrote it and is not here keeps the name.
    let note = w
        .one("SELECT * FROM contact_notes WHERE workspace_id=$1 AND kind='note'")
        .await;
    assert_eq!(
        (&note["sender"], &note["author_id"]),
        (&json!("Nobody Here"), &json!(w.ada.actor))
    );
    let task = w
        .one("SELECT * FROM issues WHERE workspace_id=$1 AND task='call'")
        .await;
    assert_eq!(
        (&task["due_on"], &task["due_time"], &task["status"]),
        (&json!("2030-01-02"), &json!("14:30"), &json!("todo"))
    );
    assert_eq!(
        (&task["about_contacts"], &task["assignee_id"]),
        (&json!([ida["id"]]), &json!(w.bob.actor))
    );
    assert_eq!(w.count("SELECT count(*) FROM issues WHERE workspace_id=$1 AND status='done' AND due_time IS NULL").await, 1);
    // Nobody is told about old work.
    assert_eq!(
        w.count("SELECT count(*) FROM sync_log WHERE workspace_id=$1 AND signals<>'[]'")
            .await,
        0
    );
    // The rows of somebody's customers do not lie around.
    assert_eq!(
        w.count("SELECT count(*) FROM import_rows WHERE workspace_id=$1")
            .await,
        0
    );

    // The same files once more: nothing new, nothing written.
    let before = w.all().await;
    let look = w
        .files(w.ada, json!({"name": "export (1).zip"}), &ALL)
        .await;
    let done = w.write(w.ada, &look).await;
    for (of, all, out) in [
        ("company", 2, 0),
        ("contact", 4, 1),
        ("deal", 3, 0),
        ("note", 3, 1),
        ("task", 2, 0),
        ("pipeline", 1, 0),
        ("field", 2, 0),
    ] {
        assert_eq!(count(&done, of), [all, 0, 0, all - out, out], "{of}");
    }
    alike(&w.all().await, &before);
}

#[tokio::test]
async fn what_a_person_wrote_stays_and_a_run_can_be_taken_back() {
    let w = World::new().await;
    let ida = new_id();
    let save = json!({"id": ida, "expected": "0", "name": "Ida H.", "email": "IDA@nordlicht.example", "scope": "workspace"});
    w.call(w.ada, "contact.save", save).await.unwrap();
    w.sql("UPDATE contacts SET by_hand='{name,email}',companies='{}',company=NULL WHERE workspace_id=$1").await;
    // The address brought a company with it. Here it is one that somebody wrote down by its name.
    w.sql("UPDATE companies SET name='nordlicht werke gmbh',city='Husum',domain=NULL WHERE workspace_id=$1").await;
    let before = w.all().await;

    let look = w.files(w.ada, json!({}), &ALL).await;
    assert_eq!(count(&look, "contact"), [4, 2, 1, 0, 1]);
    assert_eq!(count(&look, "company"), [2, 1, 1, 0, 0]);
    let first = w.write(w.ada, &look).await;
    let why = whys(&first);
    assert!(
        why.contains(&("kept_here".into(), "name".into())),
        "{why:?}"
    );
    let now = w.one("SELECT name,phone,rev FROM contacts WHERE workspace_id=$1 AND lower(email)='ida@nordlicht.example'").await;
    assert_eq!(
        (&now["name"], &now["phone"]),
        (&json!("Ida H."), &json!("+49 431 1"))
    );
    let firm = w.one("SELECT city,domain FROM companies WHERE workspace_id=$1 AND lower(name)='nordlicht werke gmbh'").await;
    assert_eq!(
        firm,
        json!({"city": "Husum", "domain": "nordlicht.example"})
    );

    // Changed there: what nobody touched here follows, the rest stays.
    let there = CONTACTS
        .replace("+49 431 1", "+49 431 2")
        .replace("|Lund|", "|Lunde|");
    w.sql("UPDATE contacts SET phone='+49 999',by_hand='{name,email,phone}',rev=rev+1 WHERE workspace_id=$1 AND name='Ida H.'").await;
    let look = w.files(w.ada, json!({}), &[("contact", &there)]).await;
    assert_eq!(count(&look, "contact"), [4, 0, 1, 2, 1]);
    assert!(
        whys(&look).contains(&("kept_here".into(), "phone".into())),
        "{look}"
    );
    let second = w.write(w.ada, &look).await;
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND name='Jon Lunde'")
            .await,
        1
    );
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND phone='+49 999'")
            .await,
        1
    );

    // The older one cannot go before the newer one.
    let older = json!({"run": {"id": first["id"], "step": "undo"}});
    assert_eq!(
        w.call(w.ada, "crm.import", older).await,
        Err(InvalidTransition)
    );
    w.undo(w.ada, &second).await;
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND name='Jon Lund'")
            .await,
        1
    );
    // Somebody wrote in a deal of the run, and kept a contact of it by that.
    w.sql("UPDATE deals SET next='Call them',rev=rev+1 WHERE workspace_id=$1 AND name='Old hall'")
        .await;
    let undone = w.undo(w.ada, &first).await;
    let why: Vec<String> = whys(&undone).into_iter().map(|(why, _)| why).collect();
    assert!(
        why.contains(&"changed_since".into()) && why.contains(&"used_since".into()),
        "{why:?}"
    );
    let left = w
        .rows(
            "SELECT name FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY name",
        )
        .await;
    assert_eq!(
        left,
        [json!({"name": "Ida H."}), json!({"name": "Jon Lund"})]
    );
    let ida = w
        .one("SELECT phone,companies,last_at FROM contacts WHERE workspace_id=$1 AND name='Ida H.'")
        .await;
    assert_eq!(
        ida,
        json!({"phone": "+49 999", "companies": [], "last_at": null})
    );
    assert_eq!(
        w.count("SELECT count(*) FROM contact_notes WHERE workspace_id=$1 AND archived_at IS NULL")
            .await,
        0
    );
    assert_eq!(
        w.count("SELECT count(*) FROM issues WHERE workspace_id=$1 AND archived_at IS NULL")
            .await,
        0
    );

    // Without that everything is as it was before the first run.
    w.sql("UPDATE contacts SET phone=NULL,by_hand='{name,email}' WHERE workspace_id=$1 AND name='Ida H.'").await;
    w.sql("UPDATE deals SET archived_at=now() WHERE workspace_id=$1")
        .await;
    w.sql("UPDATE contacts SET archived_at=now() WHERE workspace_id=$1 AND name='Jon Lund'")
        .await;
    w.sql("UPDATE companies SET archived_at=now() WHERE workspace_id=$1 AND name='Holm Studio'")
        .await;
    w.sql("UPDATE companies SET domain=NULL,owner_id=NULL,fields='{}' WHERE workspace_id=$1")
        .await;
    let kept = w.all().await;
    let of = |all: &[Value], key: &str| {
        all.iter()
            .filter(|r| r["r"].get(key).is_some())
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(of(&kept, "domains"), of(&before, "domains"));
    assert_eq!(of(&kept, "emails"), of(&before, "emails"));
}

/// Everybody writes the legal form differently, and it is one company all the same.
#[tokio::test]
async fn a_company_is_found_without_its_legal_form() {
    let w = World::new().await;
    w.sql("INSERT INTO companies(workspace_id,creator_id,name) SELECT $1,id,'Acme' FROM actors WHERE workspace_id=$1 AND handle='ada'").await;
    let firms = "Record ID|Company name\n1|Lund Bau GmbH\n2|Holm AG\n3|Holm GmbH";
    let people = "Record ID|First name|Company\n1|Ida|ACME GmbH\n2|Jon|Lund Bau\n3|Kai|Holm AG\n4|Mia|acme\n5|Leo|Nord & Co. KG\n6|Pia|Nord";
    let look = w
        .files(w.ada, json!({}), &[("company", firms), ("contact", people)])
        .await;
    w.write(w.ada, &look).await;
    let all = w
        .rows("SELECT c.name,(SELECT string_agg(k.name,' ' ORDER BY k.name) FROM contacts k WHERE k.workspace_id=$1 AND k.companies=ARRAY[c.id]) AS who
            FROM companies c WHERE c.workspace_id=$1 AND archived_at IS NULL ORDER BY lower(c.name)")
        .await;
    let is = |name: &str, who: Value| json!({"name": name, "who": who});
    assert_eq!(
        all[..4],
        [
            is("Acme", "Ida Mia".into()),
            is("Holm AG", "Kai".into()),
            is("Holm GmbH", Value::Null),
            is("Lund Bau GmbH", "Jon".into()),
        ]
    );
    assert_eq!(
        (all.len(), &all[4]["who"]),
        (5, &json!("Leo Pia")),
        "{all:?}"
    );
}

#[tokio::test]
async fn a_whole_run_goes_without_a_trace() {
    let w = World::new().await;
    // The settings and the first pipeline are there from the first use on.
    w.call(w.ada, "crm.setup", json!({})).await.unwrap();
    let before = w.all().await;
    let look = w.files(w.ada, json!({}), &ALL).await;
    let run = w.write(w.ada, &look).await;
    let undone = w.undo(w.ada, &run).await;
    assert_eq!(whys(&undone), []);
    alike(&w.all().await, &before);
    // It can come again afterwards.
    let look = w.files(w.ada, json!({}), &ALL).await;
    assert_eq!(count(&look, "contact"), [4, 3, 0, 0, 1]);
    // And a look goes as well.
    let gone = w.undo(w.ada, &look).await;
    assert_eq!(gone["state"], "undone");
    alike(&w.all().await, &before);
}

#[tokio::test]
async fn a_run_stops_and_goes_on() {
    let w = World::new().await;
    let mut text = "Name|Email|Company|Notes intern".to_owned();
    for n in 0..620 {
        text += &format!("\nPerson {n}|p{n}@firm{}.example|Firm {}|x", n % 40, n % 40);
    }
    // The last one is somebody who came before.
    text += "\nPerson 7 again|P7@firm7.example|firm  7|x";
    let look = w
        .files(w.ada, json!({"name": "people.csv"}), &[("contact", &text)])
        .await;
    assert_eq!(count(&look, "contact"), [621, 620, 0, 1, 0]);
    assert_eq!(count(&look, "company"), [40, 40, 0, 0, 0]);
    let run = look["id"].as_str().unwrap();
    w.step(w.ada, run, "write").await;
    // Fields, companies and the first contacts.
    for _ in 0..3 {
        import::advance(&w.core, w.ada.workspace, run.parse().unwrap())
            .await
            .unwrap();
    }
    let stopped = w.step(w.ada, run, "stop").await;
    assert_eq!(
        (&stopped["state"], count(&stopped, "contact")[1]),
        (&json!("stopped"), 250)
    );
    w.drive(run).await;
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1")
            .await,
        250
    );
    // Whoever signs out and in again goes on with it.
    w.sql("UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND actor_id=(SELECT id FROM actors WHERE workspace_id=$1 AND handle='ada')").await;
    let connection: Id = sqlx::query_scalar(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'new','test','') RETURNING id",
    )
    .bind(w.ada.workspace)
    .bind(w.ada.actor)
    .fetch_one(&w.admin)
    .await
    .unwrap();
    let ada = Principal {
        connection,
        ..w.ada
    };
    let done = w.write(ada, &look).await;
    assert_eq!(done["counts"], look["counts"]);
    assert_eq!(
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1")
            .await,
        620
    );
    // Each of them works where the file says, and the domain of their mails is the one of the company.
    assert_eq!(w.count("SELECT count(*) FROM contacts k JOIN companies c ON c.workspace_id=$1 AND c.id=k.companies[1] AND c.name=k.company
        AND c.domain=split_part(k.email,'@',2) WHERE k.workspace_id=$1").await, 620);
}

/// When the sign-in ends the run stops between two steps, and nothing is lost of it. The person behind
/// an agent goes on with it.
#[tokio::test]
async fn a_run_stops_with_the_sign_in_of_an_agent_and_its_person_goes_on() {
    let w = World::new().await;
    let bot: Id = sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,kind,name,handle,owner_id) VALUES($1,'agent','Codex','codex',$2) RETURNING id",
    )
    .bind(w.ada.workspace)
    .bind(w.ada.actor)
    .fetch_one(&w.admin)
    .await
    .unwrap();
    let connection: Id = sqlx::query_scalar(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'box','test','') RETURNING id",
    )
    .bind(w.ada.workspace)
    .bind(bot)
    .fetch_one(&w.admin)
    .await
    .unwrap();
    let codex = Principal {
        actor: bot,
        connection,
        ..w.ada
    };
    let mut text = "Name|Email".to_owned();
    for n in 0..620 {
        text += &format!("\nPerson {n}|p{n}@firm.example");
    }
    let look = w.files(codex, json!({}), &[("contact", &text)]).await;
    let id = look["id"].as_str().unwrap();
    w.step(codex, id, "write").await;
    import::advance(&w.core, w.ada.workspace, id.parse().unwrap())
        .await
        .unwrap();
    let made = "SELECT count(*) FROM contacts WHERE workspace_id=$1";
    let some = w.count(made).await;
    assert!((1..620).contains(&some), "{some}");
    // Another person has nothing to say about it.
    let peek = json!({"run": {"id": id, "step": "write"}});
    assert_eq!(w.call(w.bob, "crm.import", peek).await, Err(NotFound));

    w.sql("UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND device_label='box'")
        .await;
    w.drive(id).await;
    let stands = w.step(w.ada, id, "look").await;
    assert_eq!(
        (&stands["state"], &stands["waits_for"]["why"]),
        (&json!("stopped"), &json!("signed_out"))
    );
    assert_eq!(w.count(made).await, some);

    let done = w.write(w.ada, &look).await;
    assert_eq!(done["counts"], look["counts"]);
    assert_eq!(done["by"], json!(w.ada.actor));
    assert_eq!(w.count(made).await, 620);
    w.undo(w.ada, &done).await;
    let left =
        w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL");
    assert_eq!(left.await, 0);
}

#[tokio::test]
async fn who_may_bring_what() {
    let w = World::new().await;
    // A member has no right to make fields and pipelines, everything else comes.
    let look = w.files(w.bob, json!({}), &ALL).await;
    assert_eq!(
        (count(&look, "field"), count(&look, "pipeline")),
        ([2, 0, 0, 0, 2], [1, 0, 0, 0, 1])
    );
    assert_eq!(count(&look, "deal"), [3, 3, 0, 0, 0]);
    assert!(
        whys(&look).contains(&("admin_only".into(), "Branche Intern".into())),
        "{look}"
    );
    w.write(w.bob, &look).await;
    assert_eq!(
        w.count("SELECT count(*) FROM companies WHERE workspace_id=$1 AND fields<>'{}'")
            .await,
        0
    );

    // Private customers are a world of their own: they never meet the shared ones.
    let look = w.files(w.ada, json!({"scope": "private"}), &ALL).await;
    assert_eq!(count(&look, "contact"), [4, 3, 0, 0, 1]);
    let run = w.write(w.ada, &look).await;
    assert_eq!(w.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND scope='private' AND creator_id=(SELECT id FROM actors WHERE workspace_id=$1 AND handle='ada')").await, 3);
    assert_eq!(w.count("SELECT count(*) FROM deals d JOIN contacts k ON k.workspace_id=$1 AND k.id=ANY(d.contacts) WHERE d.workspace_id=$1 AND d.scope<>k.scope").await, 0);
    assert_eq!(w.count("SELECT count(*) FROM contacts k JOIN companies c ON c.workspace_id=$1 AND c.id=ANY(k.companies) WHERE k.workspace_id=$1 AND c.scope<>k.scope").await, 0);
    // Nobody else learns of the run, an admin neither.
    let peek = json!({"run": {"id": run["id"], "step": "look"}});
    assert_eq!(w.call(w.bob, "crm.import", peek).await, Err(NotFound));
    assert_eq!(
        w.call(w.bob, "crm.import", json!({})).await.unwrap()["runs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        w.call(w.ada, "crm.import", json!({})).await.unwrap()["runs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

/// What the reader of HubSpot hands over, with the names from inside.
#[tokio::test]
async fn an_account_and_its_export_are_the_same_customers() {
    let w = World::new().await;
    let run = new_id();
    let key = json!({"ref": "tools/HUBSPOT", "version": "1"});
    let start = json!({"start": {"id": run, "source": "hubspot", "key": key}});
    let started = w.call(w.ada, "crm.import", start.clone()).await;
    assert!(started.is_ok(), "{started:?}: {start}");
    let outside = |of, id: &str, data: Value| Outside {
        of,
        id: id.into(),
        data: data.as_object().cloned().unwrap_or_else(Map::new),
    };
    let known = |of, column: &str, field: &str| Known {
        of,
        column: column.into(),
        field: field.into(),
        name: column.into(),
        r#type: None,
        options: vec![],
    };
    use ImportKind::*;
    let stages = json!({"name": "Sales there", "stages": [
        {"outside": "s1", "name": "First talk", "kind": "open"},
        {"outside": "s2", "name": "Closed won", "kind": "won"},
        {"outside": "s3", "name": "Closed lost", "kind": "lost"}]});
    let batch = Batch {
        account: Some("4711".into()),
        people: vec![("77".into(), "Bob".into(), Some("BOB@example.test".into()))],
        columns: vec![
            known(Contact, "firstname", "first_name"),
            known(Contact, "email", "email"),
            known(Contact, "hubspot_owner_id", "owner"),
            known(Deal, "dealname", "name"),
            known(Deal, "dealstage", "stage"),
            known(Deal, "pipeline", "pipeline"),
        ],
        rows: vec![
            outside(Pipeline, "default", stages),
            outside(
                Contact,
                "901",
                json!({"firstname": "Ida", "email": "ida@nordlicht.example", "hubspot_owner_id": "77"}),
            ),
            outside(
                Deal,
                "701",
                json!({"dealname": "New hall", "dealstage": "s1", "pipeline": "default", "=contacts": "901"}),
            ),
        ],
        place: json!({"after": 1}),
        ..Batch::default()
    };
    let (ws, id_) = (w.ada.workspace, run.parse().unwrap());
    assert_eq!(import::advance(&w.core, ws, id_).await.unwrap(), Next::Read);
    assert_eq!(
        import::reading(&w.core, ws, id_)
            .await
            .unwrap()
            .unwrap()
            .place,
        Value::Null
    );
    assert!(import::take(&w.core, ws, id_, batch).await.unwrap());
    assert_eq!(
        import::reading(&w.core, ws, id_)
            .await
            .unwrap()
            .unwrap()
            .place,
        json!({"after": 1})
    );
    // The key has to be given again, and then it goes on.
    import::halt(&w.core, ws, id_, ImportWhy::KeyNotReleased, None, false)
        .await
        .unwrap();
    let look = w.step(w.ada, &run, "look").await;
    assert_eq!(
        (&look["state"], &look["waits_for"]["why"]),
        (&json!("stopped"), &json!("key_not_released"))
    );
    w.step(w.ada, &run, "write").await;
    assert!(
        import::take(
            &w.core,
            ws,
            id_,
            Batch {
                from: json!({"after": 1}),
                last: true,
                ..Batch::default()
            }
        )
        .await
        .unwrap()
    );
    w.drive(&run).await;
    let look = w.step(w.ada, &run, "look").await;
    assert_eq!(
        (&look["people"][0]["is"], &look["account"]),
        (&json!(w.bob.actor), &json!("4711"))
    );
    w.write(w.ada, &look).await;
    let deal = w
        .one("SELECT contacts,state FROM deals WHERE workspace_id=$1")
        .await;
    let ida = w
        .one("SELECT id,owner_id FROM contacts WHERE workspace_id=$1")
        .await;
    assert_eq!(
        (&deal["contacts"], &ida["owner_id"]),
        (&json!([ida["id"]]), &json!(w.bob.actor))
    );

    // An export of the same account finds them by their ids, even with another address.
    let file = "Record ID|First Name|Email\n901|Ida|ida@new.example";
    let look = w.files(w.ada, json!({}), &[("contact", file)]).await;
    assert_eq!(count(&look, "contact"), [1, 0, 1, 0, 0]);
    w.write(w.ada, &look).await;
    let ida = w
        .one("SELECT email,emails FROM contacts WHERE workspace_id=$1")
        .await;
    assert_eq!(
        ida,
        json!({"email": "ida@new.example", "emails": ["ida@nordlicht.example"]})
    );
    let _ = id(&json!(run));
}

fn has(run: &Value, why: &str, with: &str) -> bool {
    whys(run).contains(&(why.into(), with.into()))
}

/// Whoever sees a record decides what an import may write into it, at the moment it writes.
#[tokio::test]
async fn nothing_private_reaches_the_team_and_the_other_way_round() {
    let w = World::new().await;
    let people = |phone: &str| {
        format!("Record ID|First name|Email|Phone Number\n901|Ida|ida@nordlicht.example|{phone}")
    };
    let said = |text: &str| {
        format!(
            "Record ID|Activity type|Activity date|Note body|Associated Contact IDs\n801|Note|2022-02-02 08:00|{text}|901"
        )
    };
    let own = json!({"scope": "private"});
    let all = "SELECT k.phone,k.scope,(SELECT string_agg(n.text,',' ORDER BY n.text) FROM contact_notes n WHERE n.workspace_id=$1
        AND n.contacts @> ARRAY[k.id]) AS said FROM contacts k WHERE k.workspace_id=$1 AND archived_at IS NULL ORDER BY scope,phone";
    let is = |phone: &str, scope: &str, said: &str| json!({"phone": phone, "scope": scope, "said": said});
    let (one, two) = ((people("1"), said("one")), (people("2"), said("two")));
    let first = [("contact", &*one.0), ("note", &*one.1)];
    let later = [("contact", &*two.0), ("note", &*two.1)];

    let look = w.files(w.ada, own.clone(), &first).await;
    w.write(w.ada, &look).await;
    w.save(w.ada, "Ida", json!({"scope": "workspace"}))
        .await
        .unwrap();
    let look = w.files(w.ada, own.clone(), &later).await;
    w.write(w.ada, &look).await;
    let both = [is("2", "private", "two"), is("1", "workspace", "one")];
    assert_eq!(w.rows(all).await, both);

    // The shared one is gone for the others now, and the team imports it as well.
    let w = World::new().await;
    let look = w.files(w.ada, json!({}), &first).await;
    w.write(w.ada, &look).await;
    w.save(w.ada, "Ida", json!({"scope": "private"}))
        .await
        .unwrap();
    let look = w.files(w.ada, json!({}), &later).await;
    w.write(w.ada, &look).await;
    let both = [is("1", "private", "one"), is("2", "workspace", "two")];
    assert_eq!(w.rows(all).await, both);

    // Shared after the look, and before the run. Then it is another record than the one in the look.
    let w = World::new().await;
    let look = w.files(w.ada, own.clone(), &first).await;
    w.write(w.ada, &look).await;
    let look = w.files(w.ada, own.clone(), &later).await;
    w.save(w.ada, "Ida", json!({"scope": "workspace"}))
        .await
        .unwrap();
    let done = w.run(w.ada, &look).await;
    assert_eq!(w.rows(all).await, [is("1", "workspace", "one")]);
    assert!(has(&done, "changed_since", ""), "{done}");

    // What was there before a private run is private as well.
    let w = World::new().await;
    let look = w.files(w.ada, own.clone(), &first).await;
    w.write(w.ada, &look).await;
    let look = w.files(w.ada, own, &later).await;
    let run = w.write(w.ada, &look).await;
    w.save(w.ada, "Ida", json!({"scope": "workspace"}))
        .await
        .unwrap();
    w.undo(w.ada, &run).await;
    assert_eq!(w.rows(all).await, [is("2", "workspace", "two")]);
}

/// An export of Zack has its own ids. They name exactly the record that they came from, also when it is
/// one that this import may not change.
#[tokio::test]
async fn our_own_tables_come_back_onto_their_records() {
    let w = World::new().await;
    let id = |record: &Value| record["id"].as_str().unwrap().to_owned();
    let team = w
        .save(w.ada, "Ida", json!({"email": "ida@nordlicht.example"}))
        .await;
    let hers = json!({"scope": "private", "email": "kai@example.test"});
    let hers = w.save(w.ada, "Kai", hers).await;
    let (team, hers) = (id(&team.unwrap()), id(&hers.unwrap()));
    let mut notes = vec![];
    for (text, about) in [("open", &team), ("secret", &hers)] {
        let note = json!({"id": new_id(), "expected": "0", "kind": "call", "at": "2026-02-02T08:00:00.123456Z",
            "text": text, "minutes": 5, "outcome": "reached", "about": {"contacts": [about]}});
        notes.push(id(&w.call(w.ada, "note.save", note).await.unwrap()));
    }
    let people = format!(
        "Record ID|Full name|Email|Phone Number\n{team}|Ida|ida@nordlicht.example|1\n{hers}|Kai|kai@example.test|2"
    );
    let said = |open: &str| {
        let line = |note: &str, about: &str, text: &str| {
            format!("\n{note}|call|2026-02-02T08:00:00.123456+00:00|5|reached|{text}|{about}")
        };
        "Record ID|Activity type|Activity date|Minutes|Outcome|Note body|Associated Contact IDs"
            .to_owned()
            + &line(&notes[0], &team, open)
            + &line(&notes[1], &hers, "secret")
    };
    let same = said("open");
    let files = [("contact", &*people), ("note", &*same)];
    let private = |run: &Value| {
        let all = run["problems"].as_array().unwrap().iter();
        all.filter(|p| p["why"] == "other_scope").count()
    };

    // For the team only what the team has changes, and her private things come over in no other way.
    let look = w.files(w.ada, json!({"name": "team.zip"}), &files).await;
    assert_eq!(count(&look, "contact"), [2, 0, 1, 0, 1]);
    assert_eq!(count(&look, "note"), [2, 0, 0, 1, 1]);
    assert_eq!(private(&look), 2);
    w.write(w.ada, &look).await;
    let own = json!({"scope": "private", "name": "own.zip"});
    let look = w.files(w.ada, own.clone(), &files).await;
    assert_eq!(count(&look, "contact"), [2, 0, 1, 0, 1]);
    assert_eq!(count(&look, "note"), [2, 0, 0, 1, 1]);
    assert_eq!(private(&look), 2);
    w.write(w.ada, &look).await;
    let phones = "SELECT name,phone,scope FROM contacts WHERE workspace_id=$1 ORDER BY name";
    let is = |name: &str, phone: &str, scope: &str| json!({"name": name, "phone": phone, "scope": scope});
    let both = [is("Ida", "1", "workspace"), is("Kai", "2", "private")];
    assert_eq!(w.rows(phones).await, both);
    let texts =
        "SELECT string_agg(text,',' ORDER BY text) AS all FROM contact_notes WHERE workspace_id=$1";
    assert_eq!(w.one(texts).await, json!({"all": "open,secret"}));

    // Somebody else has the table too. To them her ids are ids like any other one, and they say nothing.
    let look = w.files(w.bob, json!({"name": "bob.zip"}), &files).await;
    assert_eq!(private(&look), 0);
    assert_eq!(count(&look, "contact"), [2, 1, 0, 1, 0]);

    // What is written into the table comes along, once.
    let later = said("open and more");
    let look = w
        .files(w.ada, json!({"name": "team.zip"}), &[("note", &later)])
        .await;
    assert_eq!(count(&look, "note"), [2, 0, 1, 0, 1]);
    w.write(w.ada, &look).await;
    assert_eq!(w.one(texts).await, json!({"all": "open and more,secret"}));
    // None of these ids is one of HubSpot.
    let theirs = "SELECT count(*) FROM import_links WHERE workspace_id=$1 AND source='hubspot'";
    assert_eq!(w.count(theirs).await, 0);
}

/// A private import never leaves something for everybody.
#[tokio::test]
async fn a_private_note_is_about_somebody_private() {
    let w = World::new().await;
    let team = w.save(w.ada, "Ida", json!({})).await.unwrap();
    let hers = w.save(w.ada, "Kai", json!({"scope": "private"})).await;
    let (team, hers) = (&team["id"], &hers.unwrap()["id"]);
    let (team, hers) = (team.as_str().unwrap(), hers.as_str().unwrap());
    let said = format!(
        "Record ID|Activity type|Activity date|Note body|Associated Contact IDs\n1|Note|2022-02-02|for all|{team}\n2|Note|2022-02-02|hers|{hers}\n3|Note|2022-02-02|both|{team};{hers}"
    );
    let look = w
        .files(w.ada, json!({"scope": "private"}), &[("note", &said)])
        .await;
    assert_eq!(count(&look, "note"), [3, 2, 0, 0, 1]);
    assert!(has(&look, "other_scope", ""), "{look}");
    w.write(w.ada, &look).await;
    let seen = json!({"contact": team, "limit": 10});
    let bob = w.call(w.bob, "note.list", seen.clone()).await.unwrap();
    assert_eq!(bob["items"], json!([]));
    let ada = w.call(w.ada, "note.list", seen).await.unwrap();
    assert_eq!(ada["items"][0]["text"], "both");
    let last = "SELECT last_at FROM contacts WHERE workspace_id=$1 AND name='Ida'";
    assert_eq!(w.one(last).await, json!({"last_at": null}));
}

/// The history of a company shows what is about it and its people. What only names a deal is about
/// whoever the deal is with, or nobody would find it.
#[tokio::test]
async fn what_only_names_a_deal_is_about_its_company_too() {
    let w = World::new().await;
    let deals = |third: &str| {
        format!(
            "Record ID|Deal name|Associated Company IDs|Associated Contact IDs\n901|With both|501;502|1\n902|With Ida|502|1\n903|Alone|{third}|"
        )
    };
    let kinds = "Record ID|Activity type|Activity date|Note body|Associated Deal IDs|Associated Contact IDs";
    let said = format!(
        "{kinds}\n1|Call|2024-01-01 10:00|a|901|\n2|Email|2024-01-02|b|902|\n3|Meeting|2024-01-03|c|903|\n4|Note|2024-01-04|d|901|2"
    );
    let tasks = "Record ID|Task title|Associated Deal IDs\n7|Call back|901\n8|Write|903";
    let people = "Record ID|First name\n1|Ida\n2|Kai";
    let files = |deals: &str| {
        [
            ("note", said.clone()),
            ("task", tasks.to_owned()),
            ("contact", people.to_owned()),
            ("deal", deals.to_owned()),
            (
                "company",
                "Record ID|Company name\n501|Nord\n502|Lund".to_owned(),
            ),
        ]
    };
    let look = async |deals: &str| {
        let files = files(deals);
        let files = files.each_ref().map(|(of, text)| (*of, &**text));
        w.files(w.ada, json!({}), &files).await
    };
    let names = |of: &str| {
        format!("ARRAY(SELECT x.name FROM {of} x WHERE x.workspace_id=$1 AND x.id=ANY(k.{of}))")
    };
    let about = format!(
        "SELECT k.text,{} AS firms,{} AS people FROM contact_notes k WHERE k.workspace_id=$1 ORDER BY k.text",
        names("companies"),
        names("contacts")
    );
    let is = |text: &str, firms: Value, people: Value| json!({"text": text, "firms": firms, "people": people});
    let first = look(&deals("")).await;
    w.write(w.ada, &first).await;
    let before = [
        is("a", json!(["Nord"]), json!([])),
        is("b", json!(["Lund"]), json!([])),
        is("c", json!([]), json!([])),
        is("d", json!([]), json!(["Kai"])),
    ];
    assert_eq!(w.rows(&about).await, before);
    let todo = "SELECT i.title,c.name FROM issues i LEFT JOIN companies c ON c.workspace_id=$1 AND i.about_companies=ARRAY[c.id] WHERE i.workspace_id=$1 ORDER BY 1";
    let todos = [
        json!({"title": "Call back", "name": "Nord"}),
        json!({"title": "Write", "name": null}),
    ];
    assert_eq!(w.rows(todo).await, todos);
    let last = "SELECT name,last_at::date FROM companies WHERE workspace_id=$1 ORDER BY name";
    let days = w.rows(last).await;
    assert_eq!(days[1], json!({"name": "Nord", "last_at": "2024-01-01"}));

    // Again it is all the same, and with a company that the deal has by now it is tied to that one.
    let again = look(&deals("")).await;
    assert_eq!(count(&again, "note"), [4, 0, 0, 4, 0]);
    assert_eq!(count(&again, "task"), [2, 0, 0, 2, 0]);
    let all = w.all().await;
    let later = look(&deals("502")).await;
    assert_eq!(count(&later, "note"), [4, 0, 1, 3, 0]);
    let run = w.write(w.ada, &later).await;
    let now = w.rows(&about).await;
    assert_eq!(now[2], is("c", json!(["Lund"]), json!([])));
    assert_eq!(w.rows(todo).await[1]["name"], "Lund");
    // Taken back, the tie goes with it.
    w.undo(w.ada, &run).await;
    alike(&w.all().await, &all);
    assert_eq!(w.rows(&about).await, before);

    // Without a company it is the person.
    w.sql("UPDATE companies SET archived_at=now() WHERE workspace_id=$1")
        .await;
    let more = format!("{kinds}\n9|Call|2024-02-01|e|902|");
    let look = w.files(w.ada, json!({}), &[("note", &more)]).await;
    w.write(w.ada, &look).await;
    let now = w.rows(&about).await;
    assert_eq!(now[4], is("e", json!([]), json!(["Ida"])));
}

/// A task that comes over is in the project of its customer, like one that somebody writes here. One
/// that is here already stays where it is.
#[tokio::test]
async fn a_task_that_comes_over_is_in_the_project_of_its_customer() {
    let w = World::new().await;
    let deals = "Record ID|Deal name|Associated Company IDs\n901|Halle 4|501\n902|Halle 5|502";
    let firms = "Record ID|Company name\n501|Nord\n502|Lund";
    let first = [("company", firms), ("deal", deals)];
    let look = w.files(w.ada, json!({}), &first).await;
    w.write(w.ada, &look).await;
    w.sql("WITH p AS (INSERT INTO projects(workspace_id,name,slug,tier,prefix) VALUES($1,'Halls','halls','firma','HALL') RETURNING id)
        UPDATE deals SET project_id=p.id FROM p WHERE workspace_id=$1 AND name='Halle 4'").await;
    let before = w.all().await;
    let tasks = |title: &str| {
        format!(
            "Record ID|Task title|Associated Deal IDs|Associated Company IDs\n1|Call|901|\n2|Write||501\n3|{title}|902|"
        )
    };
    let where_to = "SELECT i.title,p.name FROM issues i LEFT JOIN projects p ON p.workspace_id=$1 AND p.id=i.project_id
        WHERE i.workspace_id=$1 AND i.archived_at IS NULL ORDER BY i.title";
    let is = |title: &str, name: Value| json!({"title": title, "name": name});
    let look = w
        .files(w.ada, json!({}), &[("task", &tasks("Visit"))])
        .await;
    let run = w.write(w.ada, &look).await;
    let there = [
        is("Call", json!("Halls")),
        is("Visit", Value::Null),
        is("Write", json!("Halls")),
    ];
    assert_eq!(w.rows(where_to).await, there);

    let keys =
        "SELECT zack_issue_key(i) AS key FROM issues i WHERE i.workspace_id=$1 ORDER BY i.number";
    let key = |key: &str| json!({"key":key});
    assert_eq!(
        w.rows(keys).await,
        [key("HALL-1"), key("HALL-2"), key("Z-3")]
    );

    // Somebody took one out of its project, and a deal got one. The tasks follow neither.
    w.sql("UPDATE issues SET project_id=NULL WHERE workspace_id=$1 AND title='Call'")
        .await;
    w.sql("UPDATE deals SET project_id=(SELECT id FROM projects WHERE workspace_id=$1) WHERE workspace_id=$1")
        .await;
    let look = w
        .files(w.ada, json!({}), &[("task", &tasks("Visit them"))])
        .await;
    assert_eq!(count(&look, "task"), [3, 0, 1, 2, 0]);
    let later = w.write(w.ada, &look).await;
    let there = [
        is("Call", Value::Null),
        is("Visit them", Value::Null),
        is("Write", json!("Halls")),
    ];
    assert_eq!(w.rows(where_to).await, there);
    assert_eq!(w.rows(keys).await, [key("Z-1"), key("HALL-2"), key("Z-3")]);
    w.sql("UPDATE deals SET project_id=NULL WHERE workspace_id=$1 AND name='Halle 5'")
        .await;
    w.undo(w.ada, &later).await;
    let undone = w.undo(w.ada, &run).await;
    assert_eq!(whys(&undone), []);
    alike(&w.all().await, &before);
}

/// Every account counts its records from one. Which account a file is from only its lines can say.
#[tokio::test]
async fn the_same_id_in_two_accounts_is_two_records() {
    use ImportKind::Contact;
    let w = World::new().await;
    let one = |name: &str, phone: &str| {
        let mail = format!("{}@example.test", name.to_lowercase());
        (
            Contact,
            "901",
            json!({"=name": name, "=email": mail, "=phone": phone}),
        )
    };
    for (account, who) in [("4711", one("Ida", "1")), ("4712", one("Kai", "9"))] {
        let look = w.account(account, &[who], vec![]).await;
        w.write(w.ada, &look).await;
    }
    let all = "SELECT name,phone FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY name";
    let is = |name: &str, phone: &str| json!({"name": name, "phone": phone});
    let file = |name: &str, mail: &str, phone: &str| {
        format!("Record ID|First name|Email|Phone Number\n901|{name}|{mail}@example.test|{phone}")
    };
    // A file of the first one, with a new address even.
    let text = file("Ida", "ida.new", "2");
    let look = w.files(w.ada, json!({}), &[("contact", &text)]).await;
    assert_eq!(count(&look, "contact"), [1, 0, 1, 0, 0]);
    w.write(w.ada, &look).await;
    assert_eq!(w.rows(all).await, [is("Ida", "2"), is("Kai", "9")]);
    // And one of an account that nobody has seen here, twice.
    for phone in ["5", "6"] {
        let text = file("Mia", "mia", phone);
        let look = w.files(w.ada, json!({}), &[("contact", &text)]).await;
        w.write(w.ada, &look).await;
        assert_eq!(
            w.rows(all).await,
            [is("Ida", "2"), is("Kai", "9"), is("Mia", phone)]
        );
    }
    // The key of that account finds what came as a file.
    let look = w.account("4713", &[one("Mia", "7")], vec![]).await;
    w.write(w.ada, &look).await;
    assert_eq!(
        w.rows(all).await,
        [is("Ida", "2"), is("Kai", "9"), is("Mia", "7")]
    );

    // Two programs number their lines as well, and both files have the same name.
    let w = World::new().await;
    for (name, phone) in [("Ida", "1"), ("Kai", "9"), ("Ida", "2")] {
        let text = format!("Contact ID|Name|Phone\n1|{name}|{phone}");
        let start = json!({"name": "people.csv"});
        let look = w.files(w.ada, start, &[("contact", &text)]).await;
        w.write(w.ada, &look).await;
    }
    assert_eq!(w.rows(all).await, [is("Ida", "2"), is("Kai", "9")]);
}

/// Somebody works with the records while the rest still comes.
#[tokio::test]
async fn what_a_person_writes_during_a_run_is_theirs_when_it_is_taken_back() {
    let w = World::new().await;
    let mut people = "Record ID|First name|Email|Job title".to_owned();
    for n in 0..260 {
        people += &format!("\n{n}|Person {n}|p{n}@example.test|");
    }
    // The last line is the first person once more, in a later step.
    people += "\n999|Person 0|p0@example.test|Boss";
    let calls = "Record ID|Activity type|Activity date|Note body|Associated Contact IDs\n801|Call|2022-02-01 08:00|Hello|0;1";
    let look = w
        .files(w.ada, json!({}), &[("contact", &people), ("note", calls)])
        .await;
    let run = look["id"].as_str().unwrap();
    w.step(w.ada, run, "write").await;
    let made = "SELECT count(*) FROM contacts WHERE workspace_id=$1";
    while w.count(made).await == 0 {
        import::advance(&w.core, w.ada.workspace, run.parse().unwrap())
            .await
            .unwrap();
    }
    for name in ["Person 0", "Person 1"] {
        w.save(w.bob, name, json!({"phone": "+49 999"}))
            .await
            .unwrap();
    }
    w.drive(run).await;
    let done = w.step(w.ada, run, "look").await;
    assert_eq!(done["state"], "done");
    let ida = "SELECT role,last_at IS NOT NULL AS last FROM contacts WHERE workspace_id=$1 AND name='Person 0'";
    assert_eq!(w.one(ida).await, json!({"role": "Boss", "last": true}));
    let undone = w.undo(w.ada, &done).await;
    let left = "SELECT name,phone,last_at FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY name";
    let is = |name: &str| json!({"name": name, "phone": "+49 999", "last_at": null});
    assert_eq!(w.rows(left).await, [is("Person 0"), is("Person 1")]);
    assert!(has(&undone, "changed_since", ""), "{undone}");
}

/// One odd cell decides nothing for the others, however late it comes, and what nobody can know is said.
#[tokio::test]
async fn a_cell_that_is_clear_by_itself_is_read_as_it_is() {
    let w = World::new().await;
    w.call(w.ada, "crm.setup", json!({})).await.unwrap();
    let mut deals = "Record ID|Deal name|Amount|Close date|Size of it".to_owned();
    for n in 0..500 {
        deals += &format!("\n{n}|Deal {n}|100|03/04/2030|7");
    }
    deals += "\n900|Comma|12,34|25/04/2030|7\n901|Thousand|1.234,50|04/25/2030|about 7";
    let look = w.files(w.ada, json!({}), &[("deal", &deals)]).await;
    w.write(w.ada, &look).await;
    let of = async |name: &str| {
        let sql = format!(
            "SELECT cents,close_on,fields->>'size_of_it' AS size FROM deals WHERE workspace_id=$1 AND name='{name}'"
        );
        w.one(&sql).await
    };
    let is =
        |cents: i64, day: &str, size: &str| json!({"cents": cents, "close_on": day, "size": size});
    assert_eq!(of("Comma").await, is(1234, "2030-04-25", "7"));
    assert_eq!(of("Thousand").await, is(123_450, "2030-04-25", "about 7"));

    // One line says that the comma parts the cents, one that the point does. Then nobody knows the third.
    let deals = "Record ID|Deal name|Amount\n1|A|12,34\n2|B|56.78\n3|C|1.234";
    let look = w.files(w.ada, json!({}), &[("deal", deals)]).await;
    assert!(has(&look, "bad_value", "amount"), "{look}");
    w.write(w.ada, &look).await;
    let cents = w
        .rows("SELECT cents FROM deals WHERE workspace_id=$1 AND length(name)=1 ORDER BY name")
        .await;
    assert_eq!(
        cents,
        [1234, 5678]
            .map(|c| json!({"cents": c}))
            .into_iter()
            .chain([json!({"cents": null})])
            .collect::<Vec<_>>()
    );

    // HubSpot writes every number the same way.
    let known = Known {
        of: ImportKind::Deal,
        column: "factor".into(),
        field: "fields.factor".into(),
        name: "Factor".into(),
        r#type: Some(FieldType::Number),
        options: vec![],
    };
    let row = json!({"=name": "Exact", "factor": "1.234"});
    let look = w
        .account("4711", &[(ImportKind::Deal, "1", row)], vec![known])
        .await;
    w.write(w.ada, &look).await;
    let exact = "SELECT fields->'factor' AS f FROM deals WHERE workspace_id=$1 AND name='Exact'";
    assert_eq!(w.one(exact).await, json!({"f": 1.234}));
}

/// Two looks at the same files, in two windows. Both say that everything is new.
#[tokio::test]
async fn two_looks_that_are_both_written_bring_everything_once() {
    let w = World::new().await;
    let looks = [
        w.files(w.ada, json!({}), &ALL).await,
        w.files(w.ada, json!({}), &ALL).await,
    ];
    w.write(w.ada, &looks[0]).await;
    let before = w.all().await;
    let second = w.run(w.ada, &looks[1]).await;
    alike(&w.all().await, &before);
    assert_eq!(count(&second, "note"), [3, 0, 0, 2, 1]);
    assert_eq!(count(&second, "task"), [2, 0, 0, 2, 0]);
}

#[tokio::test]
async fn a_line_that_fits_two_people_changes_neither() {
    let w = World::new().await;
    w.save(w.ada, "Ida", json!({"email": "ida@example.test"}))
        .await
        .unwrap();
    let kai = json!({"email": "kai@example.test", "emails": ["kai.old@example.test"]});
    w.save(w.ada, "Kai", kai).await.unwrap();
    let before = w.all().await;
    let text = "Record ID|First name|Email|Additional emails|Phone Number\n901|Ida|ida@example.test|kai.old@example.test|5";
    let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
    assert!(has(&look, "fits_two", ""), "{look}");
    let run = w.write(w.ada, &look).await;
    alike(&w.all().await, &before);
    w.undo(w.ada, &run).await;

    // Since the look the address went to somebody else, and another one to two of them.
    let text = "Record ID|First name|Email|Phone Number\n901|Ida|ida@example.test|5\n902|Kai|kai@example.test|6";
    let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
    w.save(w.ada, "Ida", json!({"email": "i@example.test"}))
        .await
        .unwrap();
    let emails = json!({"emails": ["ida@example.test"]});
    w.save(w.ada, "Kai", emails).await.unwrap();
    let done = w.run(w.ada, &look).await;
    let phones = "SELECT name,phone FROM contacts WHERE workspace_id=$1 ORDER BY name";
    let is = |name: &str, phone: Value| json!({"name": name, "phone": phone});
    assert_eq!(
        w.rows(phones).await,
        [is("Ida", Value::Null), is("Kai", json!("6"))]
    );
    assert!(has(&done, "changed_since", ""), "{done}");
}

#[tokio::test]
async fn what_somebody_emptied_stays_empty() {
    let w = World::new().await;
    let firm =
        json!({"id": new_id(), "expected": "0", "name": "Nordlicht Werke GmbH", "city": "Husum"});
    let firm = w.call(w.ada, "company.save", firm).await.unwrap();
    let city = json!({"id": firm["id"], "expected": firm["rev"], "city": null});
    w.call(w.ada, "company.save", city).await.unwrap();
    let full = json!({"email": "ida@nordlicht.example", "phone": "1", "companies": [firm["id"]], "no_mail": true});
    w.save(w.ada, "Ida Holm", full).await.unwrap();
    w.save(
        w.ada,
        "Ida Holm",
        json!({"phone": null, "companies": [], "no_mail": false}),
    )
    .await
    .unwrap();
    let look = w.files(w.ada, json!({}), &ALL).await;
    assert!(has(&look, "kept_here", "city"), "{look}");
    w.write(w.ada, &look).await;
    let ida = w
        .one("SELECT phone,companies FROM contacts WHERE workspace_id=$1 AND name='Ida Holm'")
        .await;
    assert_eq!(ida, json!({"phone": null, "companies": []}));
    let nord = w
        .one("SELECT city FROM companies WHERE workspace_id=$1 AND name LIKE 'Nord%'")
        .await;
    assert_eq!(nord, json!({"city": null}));

    // They want mail again, and said so here. The other program has nothing new to say about it.
    let jon = "SELECT no_mail FROM contacts WHERE workspace_id=$1 AND name='Jon Lund'";
    assert_eq!(w.one(jon).await, json!({"no_mail": true}));
    w.save(w.ada, "Jon Lund", json!({"no_mail": false}))
        .await
        .unwrap();
    let look = w.files(w.ada, json!({}), &ALL).await;
    w.write(w.ada, &look).await;
    assert_eq!(w.one(jon).await, json!({"no_mail": false}));
}

/// A run that is taken back leaves nothing that stands in the way of the next one.
#[tokio::test]
async fn own_fields_come_again_after_a_run_was_taken_back() {
    let w = World::new().await;
    let own = "SELECT count(*) FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL AND fields->>'kundennummer' LIKE '007%'";
    let off = "SELECT count(*) FROM crm_fields WHERE workspace_id=$1 AND archived_at IS NULL";
    for _ in 0..2 {
        let look = w.files(w.ada, json!({}), &ALL).await;
        assert_eq!(count(&look, "field"), [2, 2, 0, 0, 0]);
        let run = w.write(w.ada, &look).await;
        assert_eq!((w.count(own).await, w.count(off).await), (2, 2));
        w.undo(w.ada, &run).await;
        assert_eq!((w.count(own).await, w.count(off).await), (0, 0));
    }
    // One that somebody switched off stays off, and the look says so.
    let look = w.files(w.ada, json!({}), &ALL).await;
    w.write(w.ada, &look).await;
    let field = w
        .one("SELECT id,rev FROM crm_fields WHERE workspace_id=$1 AND key='kundennummer'")
        .await;
    let away = json!({"field": {"id": field["id"], "expected": field["rev"].to_string(), "archived": true}});
    w.call(w.ada, "crm.save", away).await.unwrap();
    let look = w.files(w.ada, json!({}), &ALL).await;
    assert!(has(&look, "removed", ""), "{look}");
    assert_eq!(count(&look, "field"), [2, 0, 0, 1, 1]);
}

/// The newer run is taken back first. The older one finds its records as it left them.
#[tokio::test]
async fn two_runs_go_one_after_the_other() {
    let w = World::new().await;
    w.call(w.ada, "crm.setup", json!({})).await.unwrap();
    let before = w.all().await;
    let look = w.files(w.ada, json!({}), &ALL).await;
    let first = w.write(w.ada, &look).await;
    let there = w.all().await;
    let people = CONTACTS.replace("|Holm|", "|Holme|");
    let deals = DEALS.replace("Angebot raus", "Neue Phase");
    let look = w
        .files(w.ada, json!({}), &[("contact", &people), ("deal", &deals)])
        .await;
    let second = w.write(w.ada, &look).await;
    assert_eq!(count(&second, "pipeline"), [1, 0, 1, 0, 0]);
    let undone = w.undo(w.ada, &second).await;
    assert_eq!(whys(&undone), []);
    alike(&w.all().await, &there);
    let undone = w.undo(w.ada, &first).await;
    assert_eq!(whys(&undone), []);
    alike(&w.all().await, &before);
}

/// The ids of the other program go with the run, also from records that it found as they are, and from
/// those that became another one since.
#[tokio::test]
async fn a_run_that_is_taken_back_is_not_known_any_more() {
    let w = World::new().await;
    let links = "SELECT kind,outside_id FROM import_links WHERE workspace_id=$1";
    w.save(w.ada, "Ida", json!({"email": "ida@example.test"}))
        .await
        .unwrap();
    let text = "Record ID|First name|Email|Phone Number\n901|Ida|ida@example.test|\n902|I. Holm|holm@example.test|5";
    let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
    assert_eq!(count(&look, "contact"), [2, 1, 0, 1, 0]);
    let run = w.write(w.ada, &look).await;
    w.undo(w.ada, &run).await;
    assert_eq!(w.rows(links).await, Vec::<Value>::new());

    let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
    let run = w.write(w.ada, &look).await;
    let of = async |name: &str| {
        let sql =
            "SELECT id,rev FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL AND name=";
        w.one(&format!("{sql}'{name}'")).await
    };
    let (keep, gone) = (of("Ida").await, of("I. Holm").await);
    let merge = json!({"of": "contact", "keep": keep["id"], "expected": keep["rev"].to_string(),
        "gone": gone["id"], "gone_expected": gone["rev"].to_string()});
    w.call(w.ada, "crm.merge", merge).await.unwrap();
    let ida = "SELECT email,emails,phone FROM contacts WHERE workspace_id=$1 AND name='Ida'";
    assert_eq!(
        w.one(ida).await,
        json!({"email": "ida@example.test", "emails": ["holm@example.test"], "phone": "5"})
    );
    w.undo(w.ada, &run).await;
    assert_eq!(
        w.one(ida).await,
        json!({"email": "ida@example.test", "emails": [], "phone": null})
    );
    assert_eq!(w.rows(links).await, Vec::<Value>::new());
}

/// The same head twice, a deal without a stage, and a pipeline that only some of them name.
#[tokio::test]
async fn nothing_of_a_sparse_file_is_lost() {
    let w = World::new().await;
    let people =
        "Name|Phone|Phone|Tone|Tone\nIda||+49 2||dark\nKai|+49 3|+49 4|red|\nMia|+49 5|+49 5||";
    let deals = "Deal name|Amount\nHall|100\nRoof|200";
    let look = w
        .files(w.ada, json!({}), &[("contact", people), ("deal", deals)])
        .await;
    assert_eq!(count(&look, "deal"), [2, 2, 0, 0, 0], "{look}");
    // Two numbers do not fit into one field, and somebody hears of it.
    assert!(has(&look, "second", "phone"), "{look}");
    w.write(w.ada, &look).await;
    let all = w
        .rows("SELECT name,phone,fields->>'tone' AS tone FROM contacts WHERE workspace_id=$1 ORDER BY name")
        .await;
    let is =
        |name: &str, phone: &str, tone: Value| json!({"name": name, "phone": phone, "tone": tone});
    assert_eq!(
        all,
        [
            is("Ida", "+49 2", json!("dark")),
            is("Kai", "+49 3", json!("red")),
            is("Mia", "+49 5", Value::Null)
        ]
    );
    let first = "SELECT count(*) FROM deals d JOIN crm_pipelines p ON p.workspace_id=$1 AND p.id=d.pipeline_id
        WHERE d.workspace_id=$1 AND d.stage_id::text=p.stages->0->>'id'";
    assert_eq!(w.count(first).await, 2);
    // Some have a stage and some do not.
    let deals =
        "Deal name|Deal stage|Pipeline\nWall|Zu Beginn|Neu\nDoor||Neu\nTree|Angebot|Neu\nLamp||";
    let look = w.files(w.ada, json!({}), &[("deal", deals)]).await;
    assert_eq!(count(&look, "deal"), [4, 4, 0, 0, 0], "{look}");
    w.write(w.ada, &look).await;
    assert_eq!(
        w.count(first).await,
        5,
        "Door and Lamp begin at the first one"
    );
}

/// The team was here before, with the contacts of 1.0, and its table carries the ids of Zack. Every
/// line is exactly that record, and afterwards nothing of it was ever there.
#[tokio::test]
async fn a_table_with_our_ids_goes_onto_the_customers_of_1_0() {
    const FIRMS: usize = 84;
    const PEOPLE: usize = 136;
    const DEALS: usize = 69;
    let w = World::new().await;
    // 69 contacts of 1.0 with a company each become 69 firms with a deal.
    w.sql(
        "INSERT INTO contacts(workspace_id,creator_id,name,company,email,stage,scope)
        SELECT $1,a.id,'Person '||n,'Werk '||n,'p'||n||'@werk'||n||'.example','talking','workspace'
        FROM actors a,generate_series(0,68) n WHERE a.workspace_id=$1 AND handle='ada'",
    )
    .await;
    w.call(w.ada, "crm.setup", json!({})).await.unwrap();
    let ids = async |table: &str| -> Vec<String> {
        let sql = format!(
            "SELECT k.id FROM {table} k WHERE workspace_id=$1 ORDER BY split_part(name,' ',2)::int"
        );
        let all = w.rows(&sql).await;
        all.iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let (firms, people, deals) = (
        ids("companies").await,
        ids("contacts").await,
        ids("deals").await,
    );
    assert_eq!((firms.len(), people.len(), deals.len()), (69, 69, 69));
    // Somebody wrote something by hand since.
    w.save(w.bob, "Person 3", json!({"phone": "+49 333"}))
        .await
        .unwrap();
    let before = w.all().await;

    let of = |all: &[String], n: usize| all.get(n).cloned().unwrap_or(format!("new-{n}"));
    let mut tables = [
        "Record ID|Company name|City".to_owned(),
        "Record ID|Full name|Email|Phone Number|Associated Company IDs".to_owned(),
        "Record ID|Deal name|Amount|Deal stage|Associated Company IDs|Associated Contact IDs"
            .to_owned(),
        "Record ID|Task title|Due date|Task status|Associated Contact IDs|Associated Deal IDs"
            .to_owned(),
    ];
    for n in 0..FIRMS {
        tables[0] += &format!("\n{}|Werk {n} GmbH|Kiel", of(&firms, n));
    }
    for n in 0..PEOPLE {
        // Another address than here, so only the id says who it is.
        tables[1] += &format!(
            "\n{}|Person {n}|neu{n}@example.test|+49 {n}|{}",
            of(&people, n),
            of(&firms, n % FIRMS)
        );
        tables[3] += &format!(
            "\n{n}|Call {n}|2030-02-15|Not started|{}|{}",
            of(&people, n),
            deals[n % DEALS]
        );
    }
    for (n, deal) in deals.iter().enumerate() {
        tables[2] += &format!(
            "\n{deal}|Auftrag {n}|1.{n:03},50|Offer|{}|{}",
            firms[n], people[n]
        );
    }
    let kinds = ["company", "contact", "deal", "task"];
    let files: Vec<(&str, &str)> = kinds
        .into_iter()
        .zip(tables.iter().map(String::as_str))
        .collect();
    let look = w.files(w.ada, json!({"name": "all.zip"}), &files).await;
    assert_eq!(count(&look, "company"), [84, 15, 69, 0, 0]);
    assert_eq!(count(&look, "contact"), [136, 67, 69, 0, 0]);
    assert_eq!(count(&look, "deal"), [69, 0, 69, 0, 0]);
    assert_eq!(count(&look, "task"), [136, 136, 0, 0, 0]);
    let run = w.write(w.ada, &look).await;
    for (what, sql, n) in [
        ("firms", "SELECT count(*) FROM companies WHERE workspace_id=$1 AND city='Kiel' AND name LIKE '% GmbH'", 84),
        ("people", "SELECT count(*) FROM contacts WHERE workspace_id=$1 AND email LIKE 'neu%'", 136),
        ("the old address stays", "SELECT count(*) FROM contacts WHERE workspace_id=$1 AND emails[1] LIKE 'p%@werk%'", 69),
        ("a number that a person wrote stays", "SELECT count(*) FROM contacts WHERE workspace_id=$1 AND phone='+49 333'", 1),
        ("everybody else has the one of the table", "SELECT count(*) FROM contacts WHERE workspace_id=$1 AND phone<>'+49 333'", 135),
        ("a firm each", "SELECT count(*) FROM contacts k JOIN companies c ON c.workspace_id=$1 AND k.companies=ARRAY[c.id]", 136),
        ("deals", "SELECT count(*) FROM deals d JOIN companies c ON c.workspace_id=$1 AND d.companies=ARRAY[c.id] JOIN contacts k ON k.workspace_id=$1 AND d.contacts=ARRAY[k.id]
            JOIN crm_pipelines p ON p.workspace_id=$1 AND p.id=d.pipeline_id WHERE d.cents>=100050 AND d.name LIKE 'Auftrag %' AND p.stages->2->>'id'=d.stage_id::text", 69),
        ("tasks", "SELECT count(*) FROM issues i JOIN contacts k ON k.workspace_id=$1 AND i.about_contacts=ARRAY[k.id] JOIN deals d ON d.workspace_id=$1 AND i.about_deals=ARRAY[d.id]", 136),
    ] {
        assert_eq!(w.count(sql).await, n, "{what}");
    }
    // Once more, and there is nothing to do.
    let look = w.files(w.ada, json!({"name": "all (1).zip"}), &files).await;
    assert_eq!(count(&look, "contact"), [136, 0, 0, 136, 0]);
    w.write(w.ada, &look).await;
    let undone = w.undo(w.ada, &run).await;
    assert_eq!(whys(&undone), []);
    alike(&w.all().await, &before);

    // An id that is not theirs to see is an id like any other one.
    let hers = w
        .save(
            w.ada,
            "Secret",
            json!({"scope": "private", "email": "s@example.test"}),
        )
        .await
        .unwrap();
    let text = format!(
        "Record ID|Name|Phone\n{}|Guess|1\n{}|Gone|2",
        hers["id"].as_str().unwrap(),
        people[5]
    );
    w.sql("UPDATE contacts SET archived_at=now() WHERE workspace_id=$1 AND name='Person 5'")
        .await;
    let look = w.files(w.bob, json!({}), &[("contact", &text)]).await;
    assert_eq!(count(&look, "contact"), [2, 1, 0, 0, 1]);
    assert!(has(&look, "removed", ""), "{look}");
    w.write(w.bob, &look).await;
    let secret = "SELECT phone FROM contacts WHERE workspace_id=$1 AND name='Secret'";
    assert_eq!(w.one(secret).await, json!({"phone": null}));
}

/// Taking a run back says what stays, but not how somebody calls what only they see now.
#[tokio::test]
async fn a_name_that_somebody_hid_is_told_to_nobody() {
    let w = World::new().await;
    for name in ["Kai", "Mia"] {
        let mail = json!({"email": format!("{}@example.test", name.to_lowercase())});
        w.save(w.bob, name, mail).await.unwrap();
    }
    let text = "Record ID|First name|Email|Phone Number\n901|Kai|kai@example.test|5\n902|Mia|mia@example.test|6";
    let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
    let run = w.write(w.ada, &look).await;
    let hide = json!({"scope": "private", "name": "Hidden Kai"});
    w.save(w.bob, "Kai", hide).await.unwrap();
    w.save(w.bob, "Mia", json!({"phone": "7"})).await.unwrap();
    let undone = w.undo(w.ada, &run).await;
    let names: Vec<&Value> = undone["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["name"])
        .collect();
    assert_eq!(names.len(), 2, "{undone}");
    assert!(names.contains(&&json!("Mia")), "{undone}");
    assert!(!undone.to_string().contains("Hidden"), "{undone}");
}

/// Only what a line says can change something. What Zack writes where a new record needs a value says
/// nothing about one that is here.
#[tokio::test]
async fn what_a_file_does_not_say_changes_nothing() {
    let w = World::new().await;
    let files = [
        ("company", "Record ID|Company name\n501|Nordlicht"),
        (
            "deal",
            "Record ID|Deal name|Amount|Currency|Pipeline|Deal stage|Close date|Deal owner|Associated Company IDs
701|New hall|100|USD|Neukunden|Abgeschlossen und gewonnen|2022-05-01|Bob Berg|501
702|Old hall|100|USD|Neukunden|Angebot raus|2030-05-01|Bob Berg|501",
        ),
        (
            "note",
            "Record ID|Activity type|Activity date|Note body|Call outcome|Associated Company IDs\n801|Call|2022-02-01 08:00|Hello|Reached|501",
        ),
        (
            "task",
            "Record ID|Task title|Notes|Due date|Task status|Priority|Task type|Assigned to|Associated Company IDs
601|Call them|In blue|2030-01-02 14:30|Completed|High|Call|Bob Berg|501",
        ),
    ];
    let look = w.files(w.ada, json!({}), &files).await;
    w.write(w.ada, &look).await;
    let all = "SELECT to_jsonb(d)-'rev'-'updated_at'-'cents'-'name' AS r FROM deals d WHERE workspace_id=$1
        UNION ALL SELECT to_jsonb(n)-'rev'-'updated_at'-'text' FROM contact_notes n WHERE workspace_id=$1
        UNION ALL SELECT to_jsonb(i)-'rev'-'updated_at'-'title' FROM issues i WHERE workspace_id=$1 ORDER BY 1";
    let before = w.rows(all).await;
    assert_eq!(before.len(), 4);

    let less = [
        (
            "deal",
            "Record ID|Deal name|Amount\n701|New hall|120\n702|Old hall|130",
        ),
        ("note", "Record ID|Note body\n801|Hello again"),
        ("task", "Record ID|Task title\n601|Call them again"),
    ];
    let look = w.files(w.ada, json!({}), &less).await;
    for (of, n) in [("deal", 2), ("note", 1), ("task", 1)] {
        assert_eq!(count(&look, of), [n, 0, n, 0, 0], "{look}");
    }
    let run = w.write(w.ada, &look).await;
    assert_eq!(whys(&run), []);
    alike(&w.rows(all).await, &before);
    let said = "SELECT (SELECT string_agg(name||' '||cents,',' ORDER BY name) FROM deals WHERE workspace_id=$1) AS deals,
        (SELECT text FROM contact_notes WHERE workspace_id=$1) AS note,(SELECT title FROM issues WHERE workspace_id=$1) AS task";
    assert_eq!(
        w.one(said).await,
        json!({"deals": "New hall 12000,Old hall 13000", "note": "Hello again", "task": "Call them again"})
    );
    // The same with our own ids, from a table that somebody made smaller.
    let own = w
        .one("SELECT id FROM deals WHERE workspace_id=$1 AND state='won'")
        .await;
    let own = format!(
        "Record ID|Deal name|Amount\n{}|New hall 3|140",
        own["id"].as_str().unwrap()
    );
    let look = w.files(w.ada, json!({}), &[("deal", &own)]).await;
    assert_eq!(count(&look, "deal"), [1, 0, 1, 0, 0], "{look}");
    w.write(w.ada, &look).await;
    alike(&w.rows(all).await, &before);
}

/// An address is on one contact, also when the line says by our own id who it is about.
#[tokio::test]
async fn our_own_id_brings_no_address_of_somebody_else() {
    let w = World::new().await;
    let ida = json!({"email": "ida@example.test"});
    let ida = w.save(w.ada, "Ida", ida).await.unwrap();
    let ben = json!({"email": "ben@example.test"});
    w.save(w.ada, "Ben", ben).await.unwrap();
    let before = w.all().await;
    for more in ["Email", "Additional emails"] {
        let text = format!(
            "Record ID|First name|{more}\n{}|Ida|ben@example.test",
            ida["id"].as_str().unwrap()
        );
        let look = w.files(w.ada, json!({}), &[("contact", &text)]).await;
        assert!(has(&look, "fits_two", ""), "{look}");
        w.write(w.ada, &look).await;
        alike(&w.all().await, &before);
    }
}

/// What a person wrote into a record of a run stays when the run is taken back, also after a merge. And
/// what went with the run does not come back with the merge.
#[tokio::test]
async fn a_merged_record_of_a_run_that_is_taken_back() {
    for typed in [true, false] {
        let w = World::new().await;
        w.save(w.ada, "Ida", json!({"email": "ida@example.test"}))
            .await
            .unwrap();
        let text = "Record ID|First name|Email|City\n902|I. Holm|holm@example.test|Kiel";
        let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
        let run = w.write(w.ada, &look).await;
        if typed {
            let phone = json!({"phone": "+49 999"});
            w.save(w.bob, "I. Holm", phone).await.unwrap();
        }
        let of = async |name: &str| {
            w.one(&format!(
                "SELECT id,rev FROM contacts WHERE workspace_id=$1 AND name='{name}'"
            ))
            .await
        };
        let (keep, gone) = (of("Ida").await, of("I. Holm").await);
        let merge = json!({"of": "contact", "keep": keep["id"], "expected": keep["rev"].to_string(),
            "gone": gone["id"], "gone_expected": gone["rev"].to_string()});
        w.call(w.ada, "crm.merge", merge).await.unwrap();
        let undone = w.undo(w.ada, &run).await;
        assert_eq!(has(&undone, "changed_since", ""), typed, "{undone}");
        let ida = "SELECT emails,phone,city FROM contacts WHERE workspace_id=$1 AND name='Ida'";
        let stays = match typed {
            true => json!({"emails": ["holm@example.test"], "phone": "+49 999", "city": "Kiel"}),
            false => json!({"emails": [], "phone": null, "city": null}),
        };
        assert_eq!(w.one(ida).await, stays);

        let event = w
            .one("SELECT id FROM audit_events WHERE workspace_id=$1 AND op='crm.merge'")
            .await;
        let back = w
            .call(w.ada, "event.undo", json!({"event_id": event["id"]}))
            .await;
        assert_eq!(back.is_ok(), typed, "{back:?}");
        let there = "SELECT name,phone FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY name";
        let mut left = vec![json!({"name": "Ida", "phone": null})];
        if typed {
            left.push(json!({"name": "I. Holm", "phone": "+49 999"}));
        }
        assert_eq!(w.rows(there).await, left);
    }
}

/// One id is one person. The first line of a file says who, wherever the second one stands.
#[tokio::test]
async fn the_same_id_twice_in_a_file_mixes_nobody() {
    let w = World::new().await;
    let mut text = "Record ID|First name|Email|Phone Number|Company
901|Ida|ida@example.test||Nordlicht
901|Kai||5|Holm
902|Jon|jon@example.test||
902|Jon|jon@example.test||"
        .to_owned();
    for n in 0..500 {
        text += &format!("\n{}|Person {n}|p{n}@example.test||", 1000 + n);
    }
    text += "\n901|Mia|mia@example.test|6|";
    let look = w.files(w.ada, json!({}), &[("contact", &text)]).await;
    assert_eq!(count(&look, "contact"), [504, 502, 0, 0, 2], "{look}");
    assert_eq!(count(&look, "company"), [1, 1, 0, 0, 0], "{look}");
    let twice = ("twice".to_owned(), "901".to_owned());
    assert_eq!(whys(&look), [twice.clone(), twice]);
    w.write(w.ada, &look).await;
    let ida = "SELECT name,email,phone,company FROM contacts WHERE workspace_id=$1 AND (name='Ida' OR phone IS NOT NULL OR email='mia@example.test')";
    assert_eq!(
        w.one(ida).await,
        json!({"name": "Ida", "email": "ida@example.test", "phone": null, "company": "Nordlicht"})
    );
}

/// Two accounts have the same id for two people who look alike. Then the id says nothing, and only an
/// address can.
#[tokio::test]
async fn an_id_that_two_accounts_have_says_nothing() {
    let w = World::new().await;
    for (account, mail, phone) in [("4711", "ida.a", "1"), ("4712", "ida.b", "9")] {
        let row =
            json!({"=name": "Ida", "=email": format!("{mail}@example.test"), "=phone": phone});
        let look = w
            .account(account, &[(ImportKind::Contact, "901", row)], vec![])
            .await;
        w.write(w.ada, &look).await;
    }
    let all = "SELECT email,phone FROM contacts WHERE workspace_id=$1 AND archived_at IS NULL ORDER BY email";
    let is =
        |mail: &str, phone: &str| json!({"email": format!("{mail}@example.test"), "phone": phone});
    let text = "Record ID|First name|Phone Number\n901|Ida|5";
    let look = w.files(w.ada, json!({}), &[("contact", text)]).await;
    assert_eq!(count(&look, "contact"), [1, 0, 0, 0, 1], "{look}");
    assert!(has(&look, "fits_two", ""), "{look}");
    w.write(w.ada, &look).await;
    assert_eq!(w.rows(all).await, [is("ida.a", "1"), is("ida.b", "9")]);
    // What points at it points at nobody.
    let calls =
        "Record ID|Activity date|Note body|Associated Contact IDs\n801|2022-02-01 08:00|Hello|901";
    let files = [("contact", text), ("note", calls)];
    let look = w.files(w.ada, json!({}), &files).await;
    assert!(has(&look, "missing", "contact 901"), "{look}");
    for (mail, phone) in [("ida.b", "6"), ("ida.a", "7"), ("ida.b", "8")] {
        let text =
            format!("Record ID|First name|Email|Phone Number\n901|Ida|{mail}@example.test|{phone}");
        let look = w.files(w.ada, json!({}), &[("contact", &text)]).await;
        assert_eq!(count(&look, "contact"), [1, 0, 1, 0, 0], "{look}");
        w.write(w.ada, &look).await;
    }
    assert_eq!(w.rows(all).await, [is("ida.a", "7"), is("ida.b", "8")]);
}

/// A team of 1.0 has one deal for each customer that only the conversion made. The first deal that
/// comes over for the customer takes its place.
#[tokio::test]
async fn a_deal_that_comes_over_takes_the_place_of_the_one_of_1_0() {
    let w = World::new().await;
    w.sql(
        "INSERT INTO contacts(workspace_id,creator_id,name,company,email,stage,scope)
        SELECT $1,a.id,'Person '||n,CASE WHEN n<4 THEN 'Werk '||n END,'p'||n||'@werk'||n||'.example','talking','workspace'
        FROM actors a,generate_series(0,4) n WHERE a.workspace_id=$1 AND handle='ada'",
    )
    .await;
    w.call(w.ada, "crm.setup", json!({})).await.unwrap();
    let old = w
        .one("SELECT id,rev FROM deals WHERE workspace_id=$1 AND name='Werk 1'")
        .await;
    let edit = json!({"id": old["id"], "expected": old["rev"].to_string(), "cents": 700});
    w.call(w.bob, "deal.save", edit).await.unwrap();
    // Somebody said in 1.0 where this customer stands. The other program knows the deal itself.
    w.sql("UPDATE deals SET by_hand='{owner,stage}' WHERE workspace_id=$1 AND name='Werk 0'")
        .await;
    let before = w.all().await;

    let people = "Record ID|Full name|Email\n14|Person 4|p4@werk4.example";
    let deals = |amount: &str| {
        format!(
            "Deal name|Amount|Pipeline|Deal stage|Company|Associated Contact IDs
Roof|{amount}|Neukunden|Angebot raus|Werk 0|
Floor|20|Neukunden|Angebot raus|Werk 0|
Wall|30|Neukunden|Abgeschlossen und gewonnen|Werk 1|
Door|40||||14
Gate|50|Neukunden|Angebot raus|Werk 9|"
        )
    };
    let first = deals("10");
    let files = [("contact", people), ("deal", &*first)];
    let look = w.files(w.ada, json!({}), &files).await;
    assert_eq!(count(&look, "deal"), [5, 3, 2, 0, 0], "{look}");
    let run = w.write(w.ada, &look).await;
    assert_eq!(whys(&run), []);
    let all = "SELECT string_agg(name||' '||COALESCE(cents::text,'-')||' '||state,',' ORDER BY name) AS all FROM deals WHERE workspace_id=$1 AND archived_at IS NULL";
    let is = |roof: &str| json!({"all": format!("Door 4000 open,Floor 2000 open,Gate 5000 open,Roof {roof} open,Wall 3000 won,Werk 1 700 open,Werk 2 - open,Werk 3 - open")});
    assert_eq!(w.one(all).await, is("1000"));

    // Without an id it is the same one by its customer and its name, as often as it changes.
    for (amount, roof) in [("15", "1500"), ("16", "1600")] {
        let next = deals(amount);
        let files = [("contact", people), ("deal", &*next)];
        let look = w.files(w.ada, json!({}), &files).await;
        assert_eq!(count(&look, "deal"), [5, 0, 1, 4, 0], "{look}");
        let next = w.write(w.ada, &look).await;
        assert_eq!(w.one(all).await, is(roof));
        if amount == "15" {
            w.undo(w.ada, &next).await;
            assert_eq!(w.one(all).await, is("1000"));
            let look = w.files(w.ada, json!({}), &files).await;
            w.write(w.ada, &look).await;
        }
    }
    let hand = "SELECT by_hand,(SELECT count(*) FROM deals WHERE workspace_id=$1) AS n FROM deals WHERE workspace_id=$1 AND name='Roof'";
    assert_eq!(w.one(hand).await, json!({"by_hand": ["owner"], "n": 8}));
    // Ids of another program change nothing about it: the next customer has one deal as well.
    let theirs = "Record ID|Deal name|Amount|Company\n701|Loft|60|Werk 2\n702|Yard|70|Werk 2";
    let look = w.files(w.ada, json!({}), &[("deal", theirs)]).await;
    assert_eq!(count(&look, "deal"), [2, 1, 1, 0, 0], "{look}");
    w.write(w.ada, &look).await;
    // Two of the same name in one file are two.
    let two = "Deal name|Amount|Company\nService|1|Werk 9\nService|2|Werk 9";
    let look = w.files(w.ada, json!({}), &[("deal", two)]).await;
    assert_eq!(count(&look, "deal"), [2, 2, 0, 0, 0], "{look}");

    // And everything of 1.0 is there again.
    let runs = "SELECT id FROM crm_imports WHERE workspace_id=$1 AND state='done' ORDER BY created_at DESC";
    for run in w.rows(runs).await {
        let undone = w.undo(w.ada, &run).await;
        assert_eq!(whys(&undone), []);
    }
    alike(&w.all().await, &before);
}

/// HubSpot in German calls the ids of what belongs to a record like this.
#[tokio::test]
async fn heads_in_german_link_as_the_ones_in_english() {
    let w = World::new().await;
    let files = [
        ("company", "Datensatz-ID|Unternehmensname\n501|Nordlicht"),
        (
            "contact",
            "Datensatz-ID|Vorname|Zugeordnete Unternehmens-IDs\n901|Ida|501",
        ),
        (
            "deal",
            "Datensatz-ID|Dealname|Zugeordnete Unternehmens-ID|Zugeordnete Kontakt-IDs\n701|New hall|501|901",
        ),
        (
            "note",
            "Datensatz-ID|Aktivitätsdatum|Notiz|Zugeordnete Kontakt-ID|Zugeordnete Deal-IDs\n801|2022-02-01 08:00|Hello|901|701",
        ),
        (
            "task",
            "Datensatz-ID|Titel der Aufgabe|Zugeordnete Kontakt-IDs|Zugeordnete Unternehmens-IDs|Zugeordnete Deal-ID\n601|Call|901|501|701",
        ),
    ];
    let look = w.files(w.ada, json!({}), &files).await;
    w.write(w.ada, &look).await;
    let all = "SELECT (SELECT count(*) FROM contacts k WHERE workspace_id=$1 AND k.companies=ARRAY[c.id]) AS contact,
        (SELECT count(*) FROM deals d WHERE workspace_id=$1 AND d.companies=ARRAY[c.id] AND d.contacts=ARRAY[p.id]) AS deal,
        (SELECT count(*) FROM contact_notes n WHERE workspace_id=$1 AND n.contacts=ARRAY[p.id] AND n.deals=ARRAY[d.id]) AS note,
        (SELECT count(*) FROM issues i WHERE workspace_id=$1 AND i.about_contacts=ARRAY[p.id] AND i.about_companies=ARRAY[c.id] AND i.about_deals=ARRAY[d.id]) AS task
        FROM companies c JOIN contacts p ON p.workspace_id=$1 JOIN deals d ON d.workspace_id=$1 WHERE c.workspace_id=$1";
    assert_eq!(
        w.one(all).await,
        json!({"contact": 1, "deal": 1, "note": 1, "task": 1})
    );
}

/// How long a real move takes, and how long one step holds the workspace. Run it with --ignored --nocapture.
#[tokio::test]
#[ignore = "measures a run of 25,000 records"]
async fn a_large_account_in_small_steps() {
    let w = World::new().await;
    let (mut firms, mut people, mut calls) = (
        "Record ID|Company name".to_owned(),
        "Record ID|First name|Last name|Email|Associated Company IDs".to_owned(),
        "Record ID|Activity type|Activity date|Note body|Associated Contact IDs".to_owned(),
    );
    for n in 0..500 {
        firms += &format!("\n{n}|Firm {n} GmbH");
    }
    for n in 0..4500 {
        people += &format!(
            "\n{n}|Person|No {n}|p{n}@mail{}.example|{}",
            n % 500,
            n % 500
        );
    }
    for n in 0..20_000 {
        calls += &format!(
            "\n{n}|Note|2024-01-02 10:00|{} {n}|{}",
            "We talked about the offer and the next steps. ".repeat(8),
            n % 4500
        );
    }
    let start = std::time::Instant::now();
    let look = w
        .files(
            w.ada,
            json!({}),
            &[("company", &firms), ("contact", &people), ("note", &calls)],
        )
        .await;
    println!("sent and looked through after {:?}", start.elapsed());
    let run: Id = look["id"].as_str().unwrap().parse().unwrap();
    for (step, notes) in [("write", 20_000), ("undo", 0)] {
        w.step(w.ada, &run.to_string(), step).await;
        let (start, mut longest, mut steps) = (std::time::Instant::now(), Duration::ZERO, 0);
        loop {
            let one = std::time::Instant::now();
            let next = import::advance(&w.core, w.ada.workspace, run)
                .await
                .unwrap();
            longest = longest.max(one.elapsed());
            steps += 1;
            if next == Next::Rest {
                break;
            }
        }
        println!(
            "{step}: {:?} in {steps} steps, the longest took {longest:?}",
            start.elapsed()
        );
        let there =
            "SELECT count(*) FROM contact_notes WHERE workspace_id=$1 AND archived_at IS NULL";
        assert_eq!(w.count(there).await, notes);
        // Nobody else can write while a step runs.
        assert!(longest < Duration::from_secs(5), "{longest:?}");
    }
}
