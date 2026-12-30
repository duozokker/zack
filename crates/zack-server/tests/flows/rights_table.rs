//! Who may do what, as one table: every operation, every page and the live stream, asked by everybody
//! there is. A new operation or route has to say here who gets an answer.
use super::hub::Hub;
use super::*;
use std::collections::BTreeSet;

/// Who asks. The order of the columns: the owner of the workspace, Noor to whom everything here
/// belongs, Omar without any access to it, Noor's agent, and somebody without a sign-in.
const WHO: [&str; 5] = ["owner", "noor", "omar", "agent", "nobody"];
const OWNER: usize = 0;
const NOOR: usize = 1;
const OMAR: usize = 2;
const AGENT: usize = 3;
const NOBODY: usize = 4;
/// Whoever may do less comes first, so that nothing is changed before they asked for it.
const TURNS: [usize; 5] = [NOBODY, OMAR, AGENT, OWNER, NOOR];

struct Side {
    id: Id,
    cookie: String,
    app: Device,
}
struct World {
    hub: Hub,
    owner: Side,
    noor: Side,
    omar: Side,
    agent: Device,
    /// Everybody reads this issue. A conversation and a room hang on it.
    open: Id,
    ids: std::collections::BTreeMap<&'static str, Id>,
    event: String,
    room: String,
    /// The path of the link that a guest has.
    link: String,
    /// A word in each thing, and who may read it.
    words: Vec<(&'static str, String, Vec<usize>)>,
}
fn word(what: &str) -> String {
    let tag = Id::new_v4().simple().to_string();
    let tag = tag
        .chars()
        .map(|c| char::from(b'a' + c.to_digit(16).unwrap() as u8));
    format!("{what}{}", tag.collect::<String>())
}
async fn side(lab: &Lab, name: &str) -> Side {
    let (id, email) = lab.human(name, "member").await;
    let cookie = lab.sign_in(&email).await;
    let app = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    Side { id, cookie, app }
}
impl World {
    async fn new() -> Self {
        let hub = Hub::ready().await;
        let lab = &hub.lab;
        let app = lab.connect(&hub.cookie, "Zack for Mac", "zack-app").await;
        let owner = Side {
            id: hub.owner,
            cookie: hub.cookie.clone(),
            app,
        };
        let (noor, omar) = (side(lab, "noor").await, side(lab, "omar").await);
        let agent = lab.connect(&noor.cookie, "Codex", "zack-cli").await;
        let agent_id = agent.id("actor_id");
        let mut words = vec![];
        let mut hers = |what: &'static str, who: &[usize]| {
            let word = word(what);
            words.push((what, word.clone(), who.to_vec()));
            word
        };
        const ME: &[usize] = &[NOOR];
        const US: &[usize] = &[NOOR, AGENT];
        let ids: std::collections::BTreeMap<_, _> = [
            "project",
            "open",
            "issue",
            "comment",
            "page",
            "fact",
            "contact",
            "company",
            "deal",
            "note",
            "entry",
            "view",
            "collection",
            "asked",
            "draft",
            "shelf",
            "machine",
            "session",
            "file",
            "old file",
        ]
        .map(|name| (name, Id::new_v4()))
        .into();
        let id = |name: &str| ids[name];
        let mut event = String::new();
        let deadline = Utc::now() + TimeDelta::hours(5);
        let person = [
            (
                "project.save",
                json!({"id":id("project"),"expected":"0","name":"Till","slug":"till","tier":"firma","health":"unknown","archived":false}),
            ),
            (
                "issue.create",
                json!({"id":id("open"),"mode":"commit","fields":{"title":"Open to all","project":id("project")}}),
            ),
            (
                "issue.create",
                json!({"id":id("issue"),"mode":"commit","fields":{"title":hers("issue", ME),"project":id("project"),"scope":"private"}}),
            ),
            (
                "issue.comment",
                json!({"id":id("comment"),"issue":id("issue"),"body":hers("comment", ME)}),
            ),
            (
                "page.save",
                json!({"id":id("page"),"expected":"0","slug":"hers","title":hers("page", ME),"markdown":format!("{} [plan](/api/v1/files/{})", hers("text", ME), id("old file")),"purpose":"knowledge","scope":"private"}),
            ),
            (
                "fact.record",
                json!({"id":id("fact"),"page":id("page"),"kind":"decision","text":hers("fact", ME),"source_ref":format!("page:{}", id("page")),"valid_from":Utc::now()-TimeDelta::hours(1)}),
            ),
            (
                "contact.save",
                json!({"id":id("contact"),"expected":"0","project":id("project"),"name":hers("contact", ME),"scope":"private"}),
            ),
            (
                "company.save",
                json!({"id":id("company"),"expected":"0","name":hers("company",ME),"scope":"private"}),
            ),
            (
                "deal.save",
                json!({"id":id("deal"),"expected":"0","name":hers("deal",ME),"scope":"private"}),
            ),
            (
                "note.save",
                json!({"id":id("note"),"expected":"0","contact":id("contact"),"text":hers("note", ME)}),
            ),
            (
                "time.save",
                json!({"entry":{"id":id("entry"),"expected":"0","project":id("project"),"note":hers("hours", &[NOOR, OWNER]),"start":Utc::now()-TimeDelta::hours(2),"end":Utc::now()-TimeDelta::hours(1),"zone":"UTC"}}),
            ),
            (
                "view.save",
                json!({"id":id("view"),"expected":"0","name":hers("view", ME),"filter":{},"layout":"list","visibility":"private"}),
            ),
        ];
        for (op, input) in person {
            let done = noor
                .app
                .op(lab, op, input, &format!("world-{}", Id::new_v4()))
                .await;
            assert!(done.status.is_success(), "{op}: {}", done.body);
            if event.is_empty()
                && op == "issue.create"
                && done.body.contains(&id("issue").to_string())
            {
                event = done.json()["event_id"].as_str().unwrap().to_owned();
            }
        }
        for (path, text) in [
            (
                format!(
                    "/attachments/{}?subject=issue&id={}&name=a.txt",
                    id("file"),
                    id("issue")
                ),
                hers("file", ME),
            ),
            (
                format!("/originals/{}?name=a.txt", id("page")),
                hers("original", ME),
            ),
        ] {
            let bearer = noor.app.bearer();
            let extra = [("authorization", bearer.as_str())];
            let token = noor.app.text("access_token");
            lab.proven(
                &noor.app.key,
                "PUT",
                &path,
                "application/octet-stream",
                text,
                token,
                &extra,
            )
            .await
            .is(200);
        }
        // A file of version 1. Only her page links to it.
        sqlx::query(
            "WITH f AS (INSERT INTO files(workspace_id,id,name,mime,size,data,owner_only,created_by)
               VALUES($1,$2,'plan.txt','text/plain',octet_length($3),$3,false,$4))
             INSERT INTO migration_map(workspace_id,source_instance,source_table,source_id,target_ref,digest)
               VALUES($1,'v1','file',$2::text,'file:'||$2::text,'')",
        )
        .bind(lab.ws).bind(id("old file")).bind(hers("oldfile", ME).into_bytes()).bind(noor.id)
        .execute(&lab.pool).await.unwrap();
        let collection = json!({"id":id("collection"),"expected":"0","slug":"hers","purpose":hers("keys", ME),"visible_to":[],"writers":[],"approvers":[noor.id]});
        lab.browser_op(&noor.cookie, "key.collection", &collection)
            .await
            .is(200);
        lab.add_key(&noor.cookie, "hers/DEPLOY", &hers("value", &[]))
            .await
            .is(303);
        let asked = json!({"id":id("asked"),"to":noor.id,"question":hers("question", US),"deadline":deadline});
        agent
            .op(lab, "request.ask", asked, "world-asks-0000001")
            .await
            .is(200);
        let draft = json!({"id":id("draft"),"mode":"commit","fields":{"title":hers("draft", US),"scope":"private","assignee":noor.id},
            "evidence":{"note":"She asked for it","source_ref":format!("issue:{}", id("open"))}});
        let staged = agent
            .op(lab, "issue.create", draft, "world-draft-000001")
            .await;
        println!("STAGED {} {}", staged.status, staged.body);

        // Said on the shared issue by her agent.
        let steps = json!([{"kind":"agent","text":hers("said", US)}]);
        sqlx::query(
            "WITH run AS (INSERT INTO runs(workspace_id,issue_id,actor_id,connection_id,seq,left_at)
               VALUES($1,$2,$3,$4,1,clock_timestamp()) RETURNING id)
             INSERT INTO talks(workspace_id,run_id,steps,keys) SELECT $1,id,$5,0 FROM run",
        )
        .bind(lab.ws).bind(id("open")).bind(agent_id).bind(agent.id("connection_id")).bind(steps)
        .execute(&lab.pool).await.unwrap();
        // A folder that only she and her agents look into, and only she may use the service.
        sqlx::query("INSERT INTO shelves(workspace_id,id,owner_id,name,kind,place) VALUES($1,$2,$3,$4,'drive','root-1')")
            .bind(lab.ws).bind(id("shelf")).bind(noor.id).bind(hers("shelf", US))
            .execute(&lab.pool).await.unwrap();
        sqlx::query(
            "INSERT INTO passes(workspace_id,object_kind,object_id,to_kind,to_actor,level,given_by,decision)
             SELECT $1,'shelf',$2,'person',$3,'look',$3,'test'",
        )
        .bind(lab.ws).bind(id("shelf")).bind(noor.id).execute(&lab.pool).await.unwrap();
        sqlx::query(
            "INSERT INTO passes(workspace_id,object_kind,object_id,to_kind,to_actor,level,given_by,decision)
             SELECT $1,'service',id,'person',$2,'work',$3,'test' FROM hub_servers WHERE workspace_id=$1",
        )
        .bind(lab.ws).bind(noor.id).bind(owner.id).execute(&lab.pool).await.unwrap();
        // Her computer. Its name has room for 32 letters.
        let name: String = hers("mach", US).chars().take(20).collect();
        words.iter_mut().find(|w| w.0 == "mach").unwrap().1 = name.clone();
        sqlx::query(
            "INSERT INTO machines(workspace_id,id,person_id,connection_id,key,system,root,name,signed_by,signed_ms,signature,reaches)
             VALUES($1,$2,$3,$4,$5,'Linux',true,$6,$5,1,$7,true)",
        )
        .bind(lab.ws).bind(id("machine")).bind(noor.id).bind(agent.id("connection_id"))
        .bind(keys::random::<32>().to_vec()).bind(name).bind(vec![7u8; 64])
        .execute(&lab.pool).await.unwrap();
        // What her agent does right now.
        let beat =
            json!({"session_id":id("session"),"state":"working","listener":true,"receipts":[]});
        agent
            .op(lab, "session.beat", beat, "world-beats-000001")
            .await
            .is(200);
        let doing = word("doing");
        lab.exec_with(&format!("UPDATE agent_sessions SET doing_verb='edit',doing_object='{doing}.rs' WHERE workspace_id=$1 AND session_id=$2"), id("session")).await;
        words.push(("doing", doing, US.to_vec()));
        // A room for a guest, on the shared issue.
        let (title, text) = (word("room"), word("told"));
        let path = format!("/outside/issue/{}", id("open"));
        let page = lab.get(&path, &noor.cookie).await.is(200);
        let (csrf, once) = (page.hidden("csrf"), page.hidden("challenge"));
        let made = lab
            .submit(
                &path,
                &noor.cookie,
                &[
                    ("csrf", &csrf),
                    ("challenge", &once),
                    ("action", "open"),
                    ("name", "Acme GmbH"),
                    ("title", &title),
                    ("text", &text),
                    ("company", "Northwind"),
                    ("days", "7"),
                ],
            )
            .await
            .is(303);
        let room = made.header("location").to_owned();
        let shown = lab.get(&room, &noor.cookie).await.is(200);
        let from = shown.body.split(&format!("{ORIGIN}/ask/")).nth(1).unwrap();
        let link: String = from
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c))
            .collect();
        // Whoever has the link reads it as well.
        words.push(("room", title, vec![NOOR]));
        words.push(("told", text, vec![NOOR]));
        let open = id("open");
        Self {
            owner,
            noor,
            omar,
            agent,
            open,
            ids,
            event,
            room,
            link: format!("/ask/{link}"),
            words,
            hub,
        }
    }
    fn id(&self, name: &str) -> Id {
        self.ids[name]
    }
    fn side(&self, who: usize) -> Option<&Side> {
        match who {
            OWNER => Some(&self.owner),
            NOOR => Some(&self.noor),
            OMAR => Some(&self.omar),
            _ => None,
        }
    }
    fn device(&self, who: usize) -> Option<&Device> {
        match who {
            AGENT => Some(&self.agent),
            who => self.side(who).map(|side| &side.app),
        }
    }
    /// Puts the version that a record has now into the input.
    async fn fresh(&self, input: &str) -> String {
        let mut out = input.to_owned();
        while let Some(at) = out.find("REV:") {
            let mark: String = out[at..].chars().take_while(|c| *c != '"').collect();
            let mut parts = mark.split(':').skip(1);
            let (table, id) = (parts.next().unwrap(), parts.next().unwrap());
            let rev: Option<i64> =
                sqlx::query_scalar(&format!("SELECT rev FROM {table} WHERE id=$1::uuid"))
                    .bind(id.parse::<Id>().unwrap())
                    .fetch_optional(&self.hub.lab.pool)
                    .await
                    .unwrap();
            out = out.replace(&mark, &rev.unwrap_or(1).to_string());
        }
        out
    }
    async fn signed(&self, who: usize, method: &str, path: &str, body: String) -> Res {
        let lab = &self.hub.lab;
        let key = format!("table-{}", Id::new_v4());
        let Some(device) = self.device(who) else {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", key);
            return lab.send(request.body(Body::from(body)).unwrap()).await;
        };
        let bearer = device.bearer();
        let knows = zack_proto::knows();
        let extra = [
            ("authorization", bearer.as_str()),
            ("idempotency-key", &key),
            (zack_proto::KNOWS, &knows),
        ];
        lab.proven(
            &device.key,
            method,
            path,
            "application/json",
            body,
            device.text("access_token"),
            &extra,
        )
        .await
    }
    /// What of hers stands in an answer to somebody who may not read it.
    fn told(&self, who: usize, body: &str) -> Vec<&'static str> {
        let hidden = self.words.iter().filter(|(.., may)| !may.contains(&who));
        hidden
            .filter(|(_, word, _)| body.contains(word.as_str()))
            .map(|w| w.0)
            .collect()
    }
    /// Brings back what somebody who may ended, for the next question.
    async fn restore(&self) {
        for sql in [
            "UPDATE passes SET ended_at=NULL,ended_by=NULL WHERE workspace_id=$1",
            "UPDATE rooms SET ended_at=NULL,ended_by=NULL WHERE workspace_id=$1",
            "UPDATE machines SET removed_at=NULL WHERE workspace_id=$1",
            "UPDATE connections SET revoked_at=NULL WHERE workspace_id=$1 AND revoked_at IS NOT NULL",
            "UPDATE token_families SET revoked_at=NULL WHERE workspace_id=$1 AND revoked_at IS NOT NULL",
            "UPDATE agent_sessions SET listener=true,last_seen=clock_timestamp() WHERE workspace_id=$1",
        ] {
            self.hub.lab.exec(sql).await;
        }
    }
    /// Everything of hers as it stands, to see whether somebody else changed it.
    async fn state(&self) -> Vec<String> {
        let mut out = vec![];
        for table in [
            "issues",
            "comments",
            "pages",
            "memory_facts",
            "contacts",
            "contact_notes",
            "companies",
            "deals",
            "crm_settings",
            "crm_fields",
            "crm_pipelines",
            "time_entries",
            "saved_views",
            "key_collections",
            "requests",
            "proposals",
            "shelves",
            "rooms",
            "room_messages",
            "passes",
            "secrets",
            "key_batches",
            "key_leases",
            "issue_relations",
        ] {
            let sql = format!(
                "SELECT coalesce(string_agg(t::text,E'\n' ORDER BY t::text),'') FROM {table} t WHERE workspace_id=$1"
            );
            let rows: String = sqlx::query_scalar(&sql)
                .bind(self.hub.lab.ws)
                .fetch_one(&self.hub.lab.pool)
                .await
                .unwrap();
            out.extend(rows.lines().map(|row| format!("{table} {row}")));
        }
        let gone = "SELECT removed_at::text FROM machines WHERE workspace_id=$1";
        let gone: Option<String> = sqlx::query_scalar(gone)
            .bind(self.hub.lab.ws)
            .fetch_one(&self.hub.lab.pool)
            .await
            .unwrap();
        out.push(format!("machine {gone:?}"));
        out
    }
}
fn ssh() -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let point = keypair();
    let blob = [
        b"\0\0\0\x0bssh-ed25519\0\0\0\x20",
        point.public_key().as_ref(),
    ]
    .concat();
    format!("ssh-ed25519 {}", STANDARD.encode(blob))
}
/// One question about something of Noor's, and the answers in the order of `WHO`.
type Row = (&'static str, &'static str, Value, &'static str);

/// Every operation, aimed at what belongs to Noor.
fn operations(w: &World) -> Vec<Row> {
    let id = |name: &str| w.id(name);
    let rev = |table: &str, name: &str| format!("REV:{table}:{}", w.id(name));
    let deadline = Utc::now() + TimeDelta::hours(5);
    let proof = json!({"note":"n","source_ref":format!("issue:{}", id("issue"))});
    let connection = w.agent.id("connection_id");
    let target = json!({"actor":w.agent.id("actor_id"),"connection":connection});
    let key = json!([{"ref":"hers/DEPLOY","version":"1"}]);
    vec![
        ("prime", "", json!({}), "200 200 200 200 401"),
        ("ops", "", json!({}), "200 200 200 200 401"),
        (
            "search",
            "issue",
            json!({"query":w.words[0].1}),
            "200 200 200 200 401",
        ),
        (
            "search",
            "page",
            json!({"query":w.words.iter().find(|x| x.0 == "text").unwrap().1}),
            "200 200 200 200 401",
        ),
        (
            "search",
            "contact",
            json!({"query":w.words.iter().find(|x| x.0 == "contact").unwrap().1}),
            "200 200 200 200 401",
        ),
        ("directory", "", json!({}), "200 200 200 200 401"),
        (
            "session.beat",
            "hers",
            json!({"session_id":id("session"),"state":"idle","listener":true,"receipts":[]}),
            "200 200 200 200 401",
        ),
        ("inbox.list", "", json!({}), "200 200 200 200 401"),
        (
            "event.list",
            "",
            json!({"limit":100}),
            "200 200 200 200 401",
        ),
        (
            "event.list",
            "hers",
            json!({"subject":format!("issue:{}", id("issue"))}),
            "200 200 200 200 401",
        ),
        ("project.list", "", json!({}), "200 200 200 200 401"),
        ("company.list", "", json!({}), "200 200 200 200 401"),
        (
            "company.list",
            "hers",
            json!({"id":id("company")}),
            "200 200 200 200 401",
        ),
        ("deal.list", "", json!({}), "200 200 200 200 401"),
        (
            "deal.list",
            "hers",
            json!({"id":id("deal")}),
            "200 200 200 200 401",
        ),
        ("crm.setup", "", json!({}), "200 200 200 200 401"),
        // Only for admins. The revision is wrong, so nothing changes for the others here.
        (
            "crm.save",
            "",
            json!({"settings":{"expected":"99","currency":"CHF"}}),
            "409 403 403 403 401",
        ),
        (
            "note.list",
            "hers",
            json!({"contact":id("contact")}),
            "200 200 200 200 401",
        ),
        (
            "note.list",
            "by id",
            json!({"id":id("note")}),
            "200 200 200 200 401",
        ),
        ("contact.list", "", json!({}), "200 200 200 200 401"),
        (
            "contact.list",
            "hers",
            json!({"id":id("contact")}),
            "200 200 200 200 401",
        ),
        (
            "time.list",
            "team",
            json!({"team":true}),
            "200 403 403 403 401",
        ),
        (
            "time.list",
            "hers",
            json!({"person":w.noor.id}),
            "200 200 403 200 401",
        ),
        ("issue.today", "", json!({}), "200 200 200 200 401"),
        ("issue.next", "", json!({}), "200 200 200 200 401"),
        ("issue.list", "", json!({}), "200 200 200 200 401"),
        (
            "issue.list",
            "her view",
            json!({"view":id("view")}),
            "404 200 404 404 401",
        ),
        (
            "issue.get",
            "hers",
            json!({"ref":format!("issue:{}", id("issue"))}),
            "404 200 404 404 401",
        ),
        (
            "talk.read",
            "",
            json!({"issue":w.open}),
            "404 200 404 200 401",
        ),
        ("proposal.list", "", json!({}), "200 200 200 200 401"),
        (
            "page.get",
            "hers",
            json!({"ref":format!("page:{}", id("page"))}),
            "404 200 404 404 401",
        ),
        (
            "page.get",
            "her address",
            json!({"ref":"wiki:hers"}),
            "404 200 404 404 401",
        ),
        (
            "page.history",
            "hers",
            json!({"page":id("page")}),
            "404 200 404 404 401",
        ),
        (
            "fact.list",
            "hers",
            json!({"page":id("page"),"history":true}),
            "404 200 404 404 401",
        ),
        ("request.list", "", json!({}), "200 200 200 200 401"),
        (
            "request.list",
            "hers",
            json!({"id":id("asked")}),
            "200 200 200 200 401",
        ),
        (
            "request.wait",
            "hers",
            json!({"id":id("asked"),"since":"0","seconds":0}),
            "404 200 404 200 401",
        ),
        ("key.list", "", json!({}), "200 200 200 200 401"),
        (
            "key.get",
            "hers",
            json!({"ref":"hers/DEPLOY"}),
            "404 200 404 404 401",
        ),
        ("connector.list", "", json!({}), "200 200 200 200 401"),
        (
            "tool.find",
            "",
            json!({"query":"logs"}),
            "200 200 200 200 401",
        ),
        ("file.find", "", json!({}), "200 200 200 200 401"),
        (
            "file.find",
            "hers",
            json!({"folder":id("shelf")}),
            "404 200 404 200 401",
        ),
        (
            "file.read",
            "hers",
            json!({"ref":format!("{}/a", id("shelf"))}),
            "404 403 404 403 401",
        ),
        (
            "web.search",
            "",
            json!({"query":"rust"}),
            "400 400 400 400 401",
        ),
        (
            "web.read",
            "",
            json!({"url":"https://example.test/"}),
            "400 400 400 400 401",
        ),
        (
            "web.browse",
            "",
            json!({"session":"a","steps":[]}),
            "400 400 400 400 401",
        ),
        (
            "key.call",
            "never here",
            json!({"ref":"hers/DEPLOY","method":"GET","url":"/"}),
            "400 400 400 400 401",
        ),
        ("help.look", "never here", json!({}), "400 400 400 400 401"),
        (
            "screen.list",
            "never here",
            json!({}),
            "400 400 400 400 401",
        ),
        ("screen.use", "never here", json!({}), "400 400 400 400 401"),
        // Writes
        (
            "company.save",
            "hers",
            json!({"id":id("company"),"expected":rev("companies","company"),"phone":"123"}),
            "404 200 404 404 401",
        ),
        (
            "deal.save",
            "hers",
            json!({"id":id("deal"),"expected":rev("deals","deal"),"cents":1200}),
            "404 200 404 404 401",
        ),
        (
            "crm.merge",
            "missing duplicate",
            json!({"of":"contact","keep":id("contact"),"expected":rev("contacts","contact"),"gone":Id::new_v4(),"gone_expected":"1"}),
            "404 404 404 404 401",
        ),
        ("crm.import", "runs", json!({}), "200 200 200 200 401"),
        (
            "contact.save",
            "hers",
            json!({"id":id("contact"),"expected":rev("contacts","contact"),"company":"X"}),
            "404 200 404 404 401",
        ),
        (
            "note.save",
            "on hers",
            json!({"id":Id::new_v4(),"expected":"0","contact":id("contact"),"text":"x"}),
            "404 200 404 404 401",
        ),
        (
            "note.save",
            "hers",
            json!({"id":id("note"),"expected":rev("contact_notes","note"),"text":"x"}),
            "404 200 404 404 401",
        ),
        (
            "time.save",
            "hers",
            json!({"entry":{"id":id("entry"),"expected":rev("time_entries","entry"),"billable":true}}),
            "403 200 404 404 401",
        ),
        (
            "view.save",
            "hers",
            json!({"id":id("view"),"expected":rev("saved_views","view"),"name":"Mine","filter":{},"layout":"list","visibility":"private"}),
            "404 200 404 404 401",
        ),
        (
            "issue.create",
            "below hers",
            json!({"id":"NEW","mode":"commit","fields":{"title":"Below","parent":id("issue")}}),
            "404 403 404 404 401",
        ),
        (
            "issue.update",
            "hers",
            json!({"id":id("issue"),"expected":rev("issues","issue"),"patch":{"priority":"high"}}),
            "404 200 404 404 401",
        ),
        (
            "issue.transition",
            "hers",
            json!({"id":id("issue"),"expected":rev("issues","issue"),"status":"in_progress"}),
            "404 200 404 404 401",
        ),
        (
            "issue.relate",
            "to hers",
            json!({"id":w.open,"expected":rev("issues","open"),"to":id("issue"),"relation":"relates","remove":false}),
            "404 200 404 404 401",
        ),
        (
            "issue.relate",
            "hers",
            json!({"id":id("issue"),"expected":rev("issues","issue"),"to":w.open,"relation":"blocks","remove":false}),
            "404 200 404 404 401",
        ),
        (
            "comment.edit",
            "hers",
            json!({"id":id("comment"),"expected":"1","body":"Corrected"}),
            "404 200 404 404 401",
        ),
        (
            "issue.comment",
            "hers",
            json!({"id":"NEW","issue":id("issue"),"body":"x"}),
            "404 200 404 404 401",
        ),
        (
            "page.save",
            "hers",
            json!({"id":id("page"),"expected":rev("pages","page"),"slug":"hers","title":"T","markdown":"m","purpose":"knowledge","scope":"private"}),
            "404 200 404 404 401",
        ),
        (
            "fact.record",
            "hers",
            json!({"id":"NEW","page":id("page"),"kind":"decision","text":"x","source_ref":format!("page:{}", id("page")),"valid_from":Utc::now()-TimeDelta::hours(1)}),
            "404 200 404 404 401",
        ),
        (
            "request.ask",
            "about hers",
            json!({"id":"NEW","to":w.owner.id,"issue":id("issue"),"question":"?","deadline":deadline}),
            "404 403 404 404 401",
        ),
        (
            "request.handoff",
            "about hers",
            json!({"id":"NEW","issue":id("issue"),"target":w.hub.other.id("actor_id"),"domain":"d","need":"n","reason":"r","success":"s","form":"text","deadline":deadline}),
            "404 200 404 404 401",
        ),
        (
            "feedback.send",
            "",
            json!({"id":"NEW","kind":"bug","text":"It jumps","agreed":true}),
            "200 200 200 200 401",
        ),
        (
            "feedback.send",
            "without a yes",
            json!({"id":"NEW","kind":"bug","text":"It jumps"}),
            "200 200 200 400 401",
        ),
        (
            "request.claim",
            "hers",
            json!({"id":id("asked"),"expected":rev("requests","asked")}),
            "404 409 404 409 401",
        ),
        (
            "request.deliver",
            "hers",
            json!({"id":id("asked"),"expected":rev("requests","asked"),"result":{"type":"text","text":"x"},"evidence":proof}),
            "404 409 404 409 401",
        ),
        (
            "request.answer",
            "hers",
            json!({"id":id("asked"),"expected":rev("requests","asked"),"reply":{"type":"answer","text":"Yes"}}),
            "404 409 404 403 401",
        ),
        (
            "request.stop",
            "hers",
            json!({"id":id("asked"),"expected":rev("requests","asked"),"reason":"x"}),
            "404 409 404 200 401",
        ),
        (
            "proposal.resolve",
            "hers",
            json!({"id":"PROPOSAL","expected":"1","decision":"reject"}),
            "404 200 404 403 401",
        ),
        (
            "event.undo",
            "hers",
            json!({"event_id":w.event}),
            "404 409 404 404 401",
        ),
        (
            "key.collection",
            "hers",
            json!({"id":id("collection"),"expected":rev("key_collections","collection"),"slug":"hers","purpose":"p","visible_to":[w.omar.id],"writers":[],"approvers":[w.noor.id]}),
            "403 403 403 403 401",
        ),
        (
            "key.set",
            "hers",
            json!({"ref":"hers/OTHER","expected":"0","value":"v"}),
            "403 403 403 403 401",
        ),
        (
            "key.request",
            "hers",
            json!({"refs":key,"target":target,"minutes":60,"reason":"x"}),
            "404 200 404 404 401",
        ),
        (
            "key.grant",
            "hers",
            json!({"id":id("asked"),"expected":"1","decision":"approve","target":target,"minutes":60}),
            "403 403 403 403 401",
        ),
        (
            "key.extend",
            "hers",
            json!({"id":id("asked"),"expected":"1","target":target,"minutes":60}),
            "403 403 403 403 401",
        ),
        (
            "key.revoke",
            "hers",
            json!({"id":id("asked"),"expected":"1"}),
            "404 404 404 403 401",
        ),
        (
            "key.redeem",
            "hers",
            json!({"refs":key,"leases":[Id::new_v4()]}),
            "404 404 404 404 401",
        ),
        (
            "key.ssh",
            "of her agent",
            json!({"id":"NEW","expected":"0","actor":w.agent.id("actor_id"),"public_key":"SSH","verified":false}),
            "200 403 403 200 401",
        ),
        (
            "key.receive",
            "hers",
            json!({"id":id("asked"),"expected":"1"}),
            "404 404 404 404 401",
        ),
        (
            "connector.save",
            "",
            json!({"id":"NEW","expected":"0","provider":"github","config":{"type":"github","installation_id":"1","repo_id":"2","project":id("project")},"enabled":true}),
            "200 403 403 403 401",
        ),
        (
            "tool.call",
            "",
            json!({"name":"railway/get-logs","arguments":{}}),
            "200 200 404 200 401",
        ),
        // Everybody in the workspace may.
        (
            "project.save",
            "",
            json!({"id":"NEW","expected":"0","name":"P","slug":"SLUG","tier":"firma","health":"unknown","archived":false}),
            "200 200 200 200 401",
        ),
        (
            "milestone.save",
            "",
            json!({"id":"NEW","expected":"0","project":id("project"),"name":"M"}),
            "200 200 200 200 401",
        ),
        (
            "cycle.save",
            "",
            json!({"id":"NEW","expected":"0","project":id("project"),"name":"C","start":"2026-01-05","end":"2026-01-16"}),
            "200 200 200 200 401",
        ),
        (
            "label.save",
            "",
            json!({"id":"NEW","expected":"0","name":"SLUG","color":"#6B84A8"}),
            "200 200 200 200 401",
        ),
    ]
}
fn compare(wrong: &mut Vec<String>, what: String, found: &[u16; 5], expected: &str) {
    let found = found.map(|status| status.to_string()).join(" ");
    if found != expected {
        wrong.push(format!("{what}: {found}   (the table says {expected:?})"));
    }
}

#[tokio::test]
async fn every_operation_answers_only_whom_it_may() {
    let w = World::new().await;
    let rows = operations(&w);
    let known: BTreeSet<&str> = zack_proto::offered(zack_proto::WebAccess::Browses)
        .map(|op| op.name)
        .collect();
    let listed: BTreeSet<&str> = rows.iter().map(|row| row.0).collect();
    assert_eq!(listed, known, "say here who may use the new operation");
    let proposal: Option<Id> =
        sqlx::query_scalar("SELECT id FROM proposals WHERE workspace_id=$1 LIMIT 1")
            .bind(w.hub.lab.ws)
            .fetch_optional(&w.hub.lab.pool)
            .await
            .unwrap();
    let mut found = vec![[0u16; 5]; rows.len()];
    let mut wrong = vec![];
    for who in TURNS {
        let before = w.state().await;
        for (n, (op, what, input, _)) in rows.iter().enumerate() {
            let input = input
                .to_string()
                .replace("PROPOSAL", &proposal.unwrap_or_default().to_string())
                .replace("NEW", &Id::new_v4().to_string())
                .replace("SSH", &ssh())
                .replace("SLUG", &format!("s{}", Id::new_v4().simple()));
            let input = w.fresh(&input).await;
            let reply = w
                .signed(who, "POST", &format!("/api/v1/op/{op}"), input.clone())
                .await;
            found[n][who] = reply.status.as_u16();
            if reply.status == 400 {
                println!("400 {op} {what} {}: {}", WHO[who], reply.body);
            }
            for word in w.told(who, &reply.body) {
                wrong.push(format!("{op} {what} tells {} her {word}", WHO[who]));
            }
            if who == AGENT || who == OMAR {
                // The same over MCP, with the tool that has it.
                let tool = zack_proto::offered(zack_proto::WebAccess::Browses)
                    .find(|o| o.name == *op)
                    .and_then(|o| o.tool());
                let input: Value = serde_json::from_str(&input).unwrap();
                for name in ["zack_read", "zack_write"] {
                    if name == "zack_write" && Some(name) == tool {
                        continue;
                    }
                    let mut call = json!({"op":op,"input":input});
                    if name == "zack_write" {
                        call["idempotency_key"] = json!(format!("mcp-{}", Id::new_v4()));
                    }
                    let (told, failed) = w
                        .device(who)
                        .unwrap()
                        .tool_full(&w.hub.lab, "/mcp", name, call)
                        .await;
                    if Some(name) != tool && !failed {
                        wrong.push(format!("{name} runs {op}"));
                    }
                    for word in w.told(who, &told.to_string()) {
                        wrong.push(format!("mcp {op} {what} tells {} her {word}", WHO[who]));
                    }
                }
            }
        }
        if who == NOBODY || who == OMAR {
            for row in w.state().await {
                if !before.contains(&row)
                    && !row.contains(&w.omar.id.to_string())
                    && !row.contains(&w.omar.app.text("connection_id").to_string())
                {
                    wrong.push(format!("{} changed {row}", WHO[who]));
                }
            }
        }
    }
    for ((op, what, _, expected), found) in rows.iter().zip(&found) {
        compare(&mut wrong, format!("{op} {what}"), found, expected);
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The next piece of an answer, or `None` at its end.
async fn frame(body: &mut Body) -> Option<Vec<u8>> {
    let next = std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).await?;
    Some(next.ok()?.into_data().unwrap_or_default().into())
}
/// How somebody comes to a route: with the signed app, or with the browser.
#[derive(Clone, Copy, PartialEq)]
enum By {
    App,
    Page,
}
use By::{App, Page};
type Way = (&'static str, &'static str, By, &'static str, String, String);

/// Who gets which status: owner, noor, omar, agent, nobody. An agent has no browser, so a page sees it
/// like nobody; the page itself is then the sign-in. 0: the server holds the question. 400: the way is
/// open and only this question was empty. A page that somebody may not see answers 404, and 303 where
/// it leads back to a list without having done anything.
/// The owner asks before Noor, so a guest's link that the owner ended is closed for whoever comes after.
const ANSWERS: &str = "\
POST /api/v1/op/{name}: 200 200 200 200 401
GET /api/v1/ops: 200 200 200 200 401
GET /api/v1/access: 200 200 200 403 401
POST /api/v1/access/end her folder: 200 200 404 403 401
POST /api/v1/access/end her computer: 404 200 404 403 401
POST /api/v1/connections/end her agent: 200 200 404 403 401
GET /api/v1/stream: 200 200 200 200 401
GET /api/v1/sync: 200 200 200 200 401
GET /api/v1/now: 200 200 200 200 401
POST /api/v1/now her session: 403 403 403 200 401
GET /api/v1/settings: 200 200 200 200 401
GET /api/v1/feedback: 200 200 200 200 401
POST /api/v1/settings for all: 200 403 403 403 401
GET /api/v1/whoami: 200 200 200 200 401
POST /api/auth/email: 200 200 200 200 200
POST /api/auth/verify: 403 403 403 403 403
GET /api/v1/runner: 403 403 403 200 401
POST /api/v1/runner/left: 403 403 403 400 401
POST /api/v1/runner/arrived: 403 403 403 400 401
POST /api/v1/runner/talk: 403 403 403 409 401
POST /api/v1/runner/account: 403 403 403 200 401
POST /api/v1/runner/stop: 403 403 403 200 401
GET /api/v1/runner/places her issue: 200 200 200 200 401
GET /api/v1/computers: 200 200 200 200 401
POST /api/v1/computers/first: 400 400 400 400 401
POST /api/v1/computers/line: 400 400 400 400 401
POST /api/v1/computers/join: 400 400 400 400 401
POST /api/v1/computers/sign: 400 400 400 400 401
POST /api/v1/computers/said: 400 400 400 400 401
POST /api/v1/computers/screen: 403 403 403 200 401
POST /api/v1/computers/screen/stop hers: 404 404 404 404 401
POST /api/v1/computers/close hers: 404 200 404 200 401
POST /api/v1/computers/agents hers: 404 200 404 200 401
GET /api/v1/folders/shared: 403 403 403 200 401
GET /api/v1/folders/asked: 403 403 403 0 401
POST /api/v1/folders/answer: 403 403 403 200 401
GET /api/v1/help/show: 403 403 403 403 403
GET /api/v1/help/{id}/watch: 403 403 403 403 401
POST /api/v1/help/look: 404 404 404 404 401
POST /api/v1/key/call her key: 404 400 404 404 401
POST /api/v1/sessions/{id}/nudge hers: 404 200 404 403 401
POST /api/v1/nudges: 403 403 403 200 401
GET /api/health: 200 200 200 200 200
POST /mcp: 200 200 200 200 401
GET /mcp: 405 405 405 405 401
DELETE /mcp: 400 400 400 400 401
POST /oauth/device/code: 400 400 400 400 400
POST /oauth/token: 400 400 400 400 400
GET /attachments/{file} hers: 404 200 404 404 401
GET /attachments/{file} hers in the browser: 404 200 404 404 401
PUT /attachments/{file} on her issue: 404 200 404 404 401
DELETE /attachments/{file} hers: 404 200 404 404 401
GET /api/v1/files/{file} hers: 404 200 404 404 401
GET /api/v1/files/{file} hers in the browser: 404 200 404 404 401
GET /originals/{page} hers: 404 200 404 404 401
GET /originals/{page} hers in the browser: 404 200 404 404 401
PUT /originals/{page} hers: 404 400 404 403 401
POST /api/slack/events: 503 503 503 503 503
POST /api/slack/actions: 503 503 503 503 503
POST /api/slack/commands: 503 503 503 503 503
POST /api/github/webhook: 503 503 503 503 503
POST /api/github/hook/{workspace}: 401 401 401 401 401
POST /hooks/mail/resend: 503 503 503 503 503
GET /: 200 200 200 200 200
GET /login: 200 200 200 200 200
GET /now: 200 200 200 200 200
GET /today: 200 200 200 200 200
GET /find: 200 200 200 200 200
GET /crm: 200 200 200 200 200
GET /people: 200 200 200 200 200
GET /access: 200 200 200 200 200
GET /tools: 303 303 303 303 303
GET /folders: 200 200 200 200 200
GET /folders/drive: 200 200 200 200 200
GET /folders/new: 200 200 200 200 200
GET /google: 200 200 200 200 200
GET /outside: 200 200 200 200 200
GET /agents: 200 200 200 200 200
GET /computers: 303 303 303 303 303
GET /runner: 200 200 200 200 200
GET /keys: 200 200 200 200 200
GET /keys/collections: 200 200 200 303 303
GET /keys/use: 200 200 200 200 200
GET /ssh-key: 200 200 200 200 200
GET /notifications: 200 200 200 200 200
GET /help: 200 200 200 200 200
GET /help/show.js: 200 200 200 200 200
GET /issues/new: 200 200 200 200 200
GET /connect: 200 200 200 200 200
GET /connect/{code}: 404 404 404 404 404
GET /start/{token}: 404 404 404 404 404
GET /join/{token}: 404 404 404 404 404
GET /tools/callback: 410 410 410 303 303
GET /tools/another: 200 403 403 200 200
GET /tools/{slug}: 200 200 200 200 200
GET /google/callback: 410 410 410 303 303
GET /google/{purpose}: 200 200 200 200 200
GET /oauth/client.json: 200 200 200 200 200
GET /slack: 200 200 200 403 401
GET /api/slack/install: 503 403 403 403 401
GET /api/slack/callback: 400 403 403 403 401
GET /github: 200 403 403 200 200
GET /api/github/callback: 403 403 403 401 401
GET /api/github/setup: 303 403 403 401 401
GET /desktop-app: 302 302 302 302 302
GET /{code}: 404 404 404 404 404
GET /sw.js: 200 200 200 200 200
GET /marks.css: 200 200 200 200 200
GET /marks/{file}: 404 404 404 404 404
GET /download: 200 200 200 200 200
GET /setup.md: 200 200 200 200 200
GET /install: 200 200 200 200 200
GET /install.sh: 200 200 200 200 200
GET /install.ps1: 200 200 200 200 200
GET /icon.svg: 200 200 200 200 200
GET /favicon.ico: 200 200 200 200 200
GET /apple-touch-icon.png: 200 200 200 200 200
GET /icon-192.png: 200 200 200 200 200
GET /icon-512.png: 200 200 200 200 200
GET /manifest.webmanifest: 200 200 200 200 200
GET /people/{id} hers: 200 403 403 200 200
GET /folders/{id} hers: 404 200 404 200 200
GET /outside/issue/{id} hers: 404 200 404 200 200
GET /outside/project/{id} hers: 200 200 200 200 200
GET /outside/{id} hers: 404 200 404 200 200
GET /ask/{token} hers: 200 404 200 200 200
GET /ask/{token}/files/{file} hers: 404 404 404 404 404
GET /wiki/{*slug} hers: 404 200 404 200 200
GET /issues/{id} hers: 404 200 404 200 200
GET /issues/{id}/details hers: 404 200 404 200 200
GET /issues/{id}/edit hers: 404 200 404 200 200
GET /issues/{id}/comments/{comment} hers: 404 200 404 200 200
GET /crm/{kind}/{id} hers: 404 200 404 200 200
GET /approve/{id} hers: 404 200 404 200 200
GET /requests/{id} hers: 303 303 303 303 303
GET /agents/browser/{id} hers: 404 404 404 404 404
GET /help/{id} hers: 404 404 404 200 200
GET /approve/{id} her draft: 404 200 404 200 200
POST /issues/{id} hers: 404 303 404 403 403
POST /issues/{id}/details hers: 404 303 404 403 403
POST /issues/{id}/edit hers: 404 303 404 403 403
POST /issues/{id}/comments/{comment} hers: 404 303 404 403 403
POST /wiki/{*slug} hers: 303 303 303 403 403
POST /approve/{id} hers: 404 303 404 403 403
POST /runner her computer: 404 303 404 403 403
POST /agents her agent: 404 303 404 403 403
POST /ssh-key of her agent: 303 303 303 403 303
POST /keys/collections hers: 404 303 404 403 303
POST /keys/use hers: 409 409 409 403 303
POST /keys hers: 403 303 403 403 403
POST /tools/{slug} for her: 303 403 403 403 403
POST /people/{id} her: 404 403 403 403 403
POST /folders/{id} hers: 404 303 404 403 403
POST /outside/issue/{id} hers: 404 303 404 403 403
POST /outside/{id} hers: 404 303 404 403 403
POST /outside/{id}/files hers: 400 400 400 403 303
POST /outside hers: 303 303 404 403 403
POST /access her folder: 303 303 303 403 403
POST /access her computer: 303 303 303 403 403
POST /outside/project/{id}: 400 400 400 403 403
POST /ask/{token} of the guest: 404 404 403 200 403
POST /login: 303 303 303 403 403
POST /find: 303 303 303 403 403
POST /crm/{kind}/{id} hers: 404 400 404 403 403
POST /now: 303 303 303 403 403
POST /today: 303 303 303 403 403
POST /issues/new: 400 400 400 403 403
POST /people: 200 403 403 403 403
POST /start/{token}: 403 403 403 403 403
POST /join/{token}: 403 403 403 403 403
POST /tools/another: 200 403 403 403 403
POST /folders: 400 400 400 403 403
POST /folders/new: 200 200 200 403 403
POST /google: 303 403 403 403 403
POST /google/{purpose}: 303 303 303 403 403
POST /help: 400 403 403 403 403
POST /help/{id}: 303 303 303 403 403
POST /notifications: 303 303 303 403 403
POST /connect: 404 404 404 403 404
POST /connect/{code}: 404 404 404 403 404
POST /slack: 403 403 403 403 401
POST /github: 303 403 403 403 403
POST /github/share: 400 400 400 403 403
POST / her agent: 404 303 404 403 403
POST /logout: 303 303 303 403 303
POST /{code}: 404 404 404 404 404
PUT /{code}: 404 404 404 404 404
DELETE /{code}: 404 404 404 404 404
PATCH /{code}: 404 404 404 404 404
POST /api/v1/computers/remove hers: 404 200 404 200 401
POST /oauth/revoke: 200 200 200 200 401
";

/// Every route with each of its methods. `{…}` in a path is a thing of Noor's.
fn ways(w: &World) -> Vec<Way> {
    let id = |name: &str| w.id(name).to_string();
    let none = String::new;
    let pass = |kind: &str| w.ids.get(kind).map(ToString::to_string).unwrap_or_default();
    let session = id("session");
    let at = |path: &str| path.to_owned();
    let mut all: Vec<Way> = vec![];
    let mut add = |method, route, by, what, path: String, body: String| {
        all.push((method, route, by, what, path, body));
    };
    // The API, for apps and computers
    add(
        "POST",
        "/api/v1/op/{name}",
        App,
        "",
        at("/api/v1/op/ops"),
        at("{}"),
    );
    add("GET", "/api/v1/ops", App, "", at("/api/v1/ops"), none());
    add(
        "GET",
        "/api/v1/access",
        App,
        "",
        at("/api/v1/access"),
        none(),
    );
    let end = |kind: &str, thing: &str, way: &str| {
        json!({"kind":kind,"thing":thing,"way":way}).to_string()
    };
    add(
        "POST",
        "/api/v1/access/end",
        App,
        "her folder",
        at("/api/v1/access/end"),
        end("shelf", &id("shelf"), &pass("shelf pass")),
    );
    add(
        "POST",
        "/api/v1/access/end",
        App,
        "her computer",
        at("/api/v1/access/end"),
        end("machine", &id("machine"), &id("machine")),
    );
    add(
        "POST",
        "/api/v1/connections/end",
        App,
        "her agent",
        at("/api/v1/connections/end"),
        json!({"id":w.agent.text("connection_id")}).to_string(),
    );
    add(
        "GET",
        "/api/v1/stream",
        App,
        "",
        at("/api/v1/stream"),
        none(),
    );
    add(
        "GET",
        "/api/v1/sync",
        App,
        "",
        at("/api/v1/sync?since=0&limit=500"),
        none(),
    );
    add("GET", "/api/v1/now", App, "", at("/api/v1/now"), none());
    add(
        "GET",
        "/api/v1/feedback",
        App,
        "",
        at("/api/v1/feedback"),
        none(),
    );
    let told = json!({"sessions":[{"session":session,"doing":null,"ago":null}]}).to_string();
    add(
        "POST",
        "/api/v1/now",
        App,
        "her session",
        at("/api/v1/now"),
        told,
    );
    add(
        "GET",
        "/api/v1/settings",
        App,
        "",
        at("/api/v1/settings"),
        none(),
    );
    add(
        "POST",
        "/api/v1/settings",
        App,
        "for all",
        at("/api/v1/settings"),
        json!({"part":"cycles","on":true}).to_string(),
    );
    add(
        "GET",
        "/api/v1/whoami",
        App,
        "",
        at("/api/v1/whoami"),
        none(),
    );
    add(
        "POST",
        "/api/auth/email",
        App,
        "",
        at("/api/auth/email"),
        json!({"email":"x@WHO.test"}).to_string(),
    );
    add(
        "POST",
        "/api/auth/verify",
        App,
        "",
        at("/api/auth/verify"),
        json!({"token":"x"}).to_string(),
    );
    add(
        "GET",
        "/api/v1/runner",
        App,
        "",
        at("/api/v1/runner"),
        none(),
    );
    for (route, path) in [
        ("/api/v1/runner/left", "/api/v1/runner/left"),
        ("/api/v1/runner/arrived", "/api/v1/runner/arrived"),
        ("/api/v1/runner/talk", "/api/v1/runner/talk"),
        ("/api/v1/runner/account", "/api/v1/runner/account"),
        ("/api/v1/runner/stop", "/api/v1/runner/stop"),
    ] {
        let body = match route.ends_with("talk") {
            true => json!({"issue":id("issue"),"steps":[{"kind":"agent","text":"x"}],"keys":0}),
            false => json!({}),
        };
        add("POST", route, App, "", at(path), body.to_string());
    }
    add(
        "GET",
        "/api/v1/runner/places",
        App,
        "her issue",
        format!("/api/v1/runner/places?issue={}", id("issue")),
        none(),
    );
    add(
        "GET",
        "/api/v1/computers",
        App,
        "",
        at("/api/v1/computers"),
        none(),
    );
    for route in ["first", "line", "join", "sign", "said"] {
        let route: &'static str = match route {
            "first" => "/api/v1/computers/first",
            "line" => "/api/v1/computers/line",
            "join" => "/api/v1/computers/join",
            "sign" => "/api/v1/computers/sign",
            _ => "/api/v1/computers/said",
        };
        add("POST", route, App, "", at(route), at("{}"));
    }
    let one = json!({"id":id("machine")}).to_string();
    add(
        "POST",
        "/api/v1/computers/screen",
        App,
        "",
        at("/api/v1/computers/screen"),
        json!({"on":true}).to_string(),
    );
    let turn = json!({"id":id("machine"),"turn":Id::new_v4()}).to_string();
    add(
        "POST",
        "/api/v1/computers/screen/stop",
        App,
        "hers",
        at("/api/v1/computers/screen/stop"),
        turn,
    );
    add(
        "POST",
        "/api/v1/computers/close",
        App,
        "hers",
        at("/api/v1/computers/close"),
        one.clone(),
    );
    add(
        "POST",
        "/api/v1/computers/agents",
        App,
        "hers",
        at("/api/v1/computers/agents"),
        one.clone(),
    );
    add(
        "GET",
        "/api/v1/folders/shared",
        App,
        "",
        at("/api/v1/folders/shared"),
        none(),
    );
    add(
        "GET",
        "/api/v1/folders/asked",
        App,
        "",
        at("/api/v1/folders/asked"),
        none(),
    );
    add(
        "POST",
        "/api/v1/folders/answer",
        App,
        "",
        format!("/api/v1/folders/answer?job={}&outcome=done", id("file")),
        none(),
    );
    add(
        "GET",
        "/api/v1/help/show",
        App,
        "",
        at("/api/v1/help/show"),
        none(),
    );
    add(
        "GET",
        "/api/v1/help/{id}/watch",
        App,
        "",
        format!("/api/v1/help/{}/watch", id("file")),
        none(),
    );
    add(
        "POST",
        "/api/v1/help/look",
        App,
        "",
        at("/api/v1/help/look"),
        at("{}"),
    );
    let call = json!({"ref":"hers/DEPLOY","method":"GET","url":"/"}).to_string();
    add(
        "POST",
        "/api/v1/key/call",
        App,
        "her key",
        at("/api/v1/key/call"),
        call,
    );
    add(
        "POST",
        "/api/v1/sessions/{id}/nudge",
        App,
        "hers",
        format!("/api/v1/sessions/{}/nudge", pass("session row")),
        json!({"nudge":"ask"}).to_string(),
    );
    add(
        "POST",
        "/api/v1/nudges",
        App,
        "",
        at("/api/v1/nudges"),
        none(),
    );
    add("GET", "/api/health", App, "", at("/api/health"), none());
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}).to_string();
    add("POST", "/mcp", App, "", at("/mcp"), list);
    add("GET", "/mcp", App, "", at("/mcp"), none());
    add("DELETE", "/mcp", App, "", at("/mcp"), none());
    for route in ["/oauth/device/code", "/oauth/token"] {
        add("POST", route, App, "", at(route), at("x=1"));
    }
    add(
        "GET",
        "/attachments/{file}",
        App,
        "hers",
        format!("/attachments/{}", id("file")),
        none(),
    );
    add(
        "GET",
        "/attachments/{file}",
        Page,
        "hers in the browser",
        format!("/attachments/{}", id("file")),
        none(),
    );
    let on = format!(
        "/attachments/{}?subject=issue&id={}&name=b.txt",
        Id::new_v4(),
        id("issue")
    );
    add(
        "PUT",
        "/attachments/{file}",
        App,
        "on her issue",
        on,
        at("x"),
    );
    add(
        "DELETE",
        "/attachments/{file}",
        App,
        "hers",
        format!("/attachments/{}", id("file")),
        none(),
    );
    for (by, what) in [(App, "hers"), (Page, "hers in the browser")] {
        let path = format!("/api/v1/files/{}", id("old file"));
        add("GET", "/api/v1/files/{file}", by, what, path, none());
    }
    add(
        "GET",
        "/originals/{page}",
        App,
        "hers",
        format!("/originals/{}", id("page")),
        none(),
    );
    add(
        "GET",
        "/originals/{page}",
        Page,
        "hers in the browser",
        format!("/originals/{}", id("page")),
        none(),
    );
    add(
        "PUT",
        "/originals/{page}",
        App,
        "hers",
        format!("/originals/{}?name=b.txt", id("page")),
        at("x"),
    );
    // What other services send, each with its own proof
    for route in [
        "/api/slack/events",
        "/api/slack/actions",
        "/api/slack/commands",
        "/api/github/webhook",
        "/hooks/mail/resend",
    ] {
        add("POST", route, App, "", at(route), at("{}"));
    }
    add(
        "POST",
        "/api/github/hook/{workspace}",
        App,
        "",
        format!("/api/github/hook/{}", w.hub.lab.ws),
        at("{}"),
    );
    // Pages that only show
    for (route, path) in [
        ("/", "/"),
        ("/login", "/login"),
        ("/now", "/now"),
        ("/today", "/today"),
        ("/find", "/find"),
        ("/crm", "/crm"),
        ("/people", "/people"),
        ("/access", "/access"),
        ("/tools", "/tools"),
        ("/folders", "/folders"),
        ("/folders/drive", "/folders/drive"),
        ("/folders/new", "/folders/new"),
        ("/google", "/google"),
        ("/outside", "/outside"),
        ("/agents", "/agents"),
        ("/computers", "/computers"),
        ("/runner", "/runner"),
        ("/keys", "/keys"),
        ("/keys/collections", "/keys/collections"),
        ("/keys/use", "/keys/use?key=hers/DEPLOY"),
        ("/ssh-key", "/ssh-key"),
        ("/notifications", "/notifications"),
        ("/help", "/help"),
        ("/help/show.js", "/help/show.js"),
        ("/issues/new", "/issues/new"),
        ("/connect", "/connect"),
        ("/connect/{code}", "/connect/ABCD-EFGH"),
        ("/start/{token}", "/start/x"),
        ("/join/{token}", "/join/x"),
        ("/tools/callback", "/tools/callback"),
        ("/tools/another", "/tools/another"),
        ("/tools/{slug}", "/tools/railway"),
        ("/google/callback", "/google/callback"),
        ("/google/{purpose}", "/google/files"),
        ("/oauth/client.json", "/oauth/client.json"),
        ("/slack", "/slack"),
        ("/api/slack/install", "/api/slack/install"),
        ("/api/slack/callback", "/api/slack/callback"),
        ("/github", "/github"),
        ("/api/github/callback", "/api/github/callback"),
        ("/api/github/setup", "/api/github/setup"),
        ("/desktop-app", "/desktop-app"),
        ("/{code}", "/abcdefgh"),
        ("/sw.js", "/sw.js"),
        ("/marks.css", "/marks.css"),
        ("/marks/{file}", "/marks/x"),
        ("/download", "/download"),
        ("/setup.md", "/setup.md"),
        ("/install", "/install"),
        ("/install.sh", "/install.sh"),
        ("/install.ps1", "/install.ps1"),
        ("/icon.svg", "/icon.svg"),
        ("/favicon.ico", "/favicon.ico"),
        ("/apple-touch-icon.png", "/apple-touch-icon.png"),
        ("/icon-192.png", "/icon-192.png"),
        ("/icon-512.png", "/icon-512.png"),
        ("/manifest.webmanifest", "/manifest.webmanifest"),
    ] {
        add("GET", route, Page, "", at(path), none());
    }
    // Pages about one thing of hers
    for (route, path) in [
        ("/people/{id}", format!("/people/{}", w.noor.id)),
        ("/folders/{id}", format!("/folders/{}", id("shelf"))),
        (
            "/outside/issue/{id}",
            format!("/outside/issue/{}", id("issue")),
        ),
        (
            "/outside/project/{id}",
            format!("/outside/project/{}", id("project")),
        ),
        ("/outside/{id}", w.room.clone()),
        ("/ask/{token}", w.link.clone()),
        (
            "/ask/{token}/files/{file}",
            format!("{}/files/{}", w.link, id("file")),
        ),
        ("/wiki/{*slug}", at("/wiki/hers")),
        ("/issues/{id}", format!("/issues/{}", id("issue"))),
        (
            "/issues/{id}/details",
            format!("/issues/{}/details", id("issue")),
        ),
        ("/issues/{id}/edit", format!("/issues/{}/edit", id("issue"))),
        (
            "/issues/{id}/comments/{comment}",
            format!("/issues/{}/comments/{}", id("issue"), id("comment")),
        ),
        (
            "/crm/{kind}/{id}",
            format!("/crm/company/{}", id("company")),
        ),
        ("/approve/{id}", format!("/approve/{}", id("asked"))),
        ("/requests/{id}", format!("/requests/{}", id("asked"))),
        (
            "/agents/browser/{id}",
            format!("/agents/browser/{}", id("file")),
        ),
        ("/help/{id}", format!("/help/{}", id("file"))),
    ] {
        add("GET", route, Page, "hers", path, none());
    }
    add(
        "GET",
        "/approve/{id}",
        Page,
        "her draft",
        format!("/approve/{}", pass("proposal")),
        none(),
    );
    // Forms about what is hers, with a token for the form that is right
    let form = |fields: &str| format!("csrf=CSRF&{fields}");
    let agent = w.agent.text("connection_id");
    for (route, what, path, fields) in [
        (
            "/issues/{id}",
            "hers",
            format!("/issues/{}", id("issue")),
            at("action=comment&text=x"),
        ),
        (
            "/issues/{id}/details",
            "hers",
            format!("/issues/{}/details", id("issue")),
            at("title=Correction&rev=1"),
        ),
        (
            "/issues/{id}/edit",
            "hers",
            format!("/issues/{}/edit", id("issue")),
            at("action=handover&goal=goal&done=&next=&where=&open=&rev=2"),
        ),
        (
            "/issues/{id}/comments/{comment}",
            "hers",
            format!("/issues/{}/comments/{}", id("issue"), id("comment")),
            at("text=Correction&rev=1"),
        ),
        (
            "/wiki/{*slug}",
            "hers",
            at("/wiki/hers"),
            at("action=save&text=x"),
        ),
        (
            "/approve/{id}",
            "hers",
            format!("/approve/{}", id("asked")),
            at("action=answer&answer=Yes&rev=1&told=1"),
        ),
        (
            "/runner",
            "her computer",
            at("/runner"),
            format!(
                "action=allow&connection={agent}&project={}&folder=/w",
                id("project")
            ),
        ),
        (
            "/agents",
            "her agent",
            at("/agents"),
            format!("action=alone&agent={}", w.agent.id("actor_id")),
        ),
        (
            "/ssh-key",
            "of her agent",
            at("/ssh-key"),
            at("action=save&id=ONCE&rev=0&key=SSH"),
        ),
        (
            "/keys/collections",
            "hers",
            at("/keys/collections"),
            format!(
                "action=save&id={}&rev=1&name=hers&purpose=x&ok:{}=on",
                id("collection"),
                w.noor.id
            ),
        ),
        (
            "/keys/use",
            "hers",
            at("/keys/use"),
            format!("lease={}&rev=1&to=stop", id("asked")),
        ),
        (
            "/keys",
            "hers",
            at("/keys"),
            at("action=save&collection=hers&name=OTHER&value=v"),
        ),
        (
            "/tools/{slug}",
            "for her",
            at("/tools/railway"),
            format!("action=give&role=person:{}", w.omar.id),
        ),
        (
            "/people/{id}",
            "her",
            format!("/people/{}", w.noor.id),
            at("action=link"),
        ),
        (
            "/folders/{id}",
            "hers",
            format!("/folders/{}", id("shelf")),
            at("action=me"),
        ),
        (
            "/outside/issue/{id}",
            "hers",
            format!("/outside/issue/{}", id("issue")),
            format!(
                "action=open&challenge={}&name=A&title=T&text=x&company=C&days=7",
                Id::new_v4()
            ),
        ),
        (
            "/outside/{id}",
            "hers",
            w.room.clone(),
            format!("action=say&challenge={}&text=x", Id::new_v4()),
        ),
        (
            "/outside/{id}/files",
            "hers",
            format!("{}/files", w.room),
            at("x=1"),
        ),
        (
            "/outside",
            "hers",
            at("/outside"),
            format!("action=end&agent={}", w.room.rsplit('/').next().unwrap()),
        ),
        (
            "/access",
            "her folder",
            at("/access"),
            format!("action=end:shelf:{}:{}", id("shelf"), pass("shelf pass")),
        ),
        (
            "/access",
            "her computer",
            at("/access"),
            format!("action=remove:machine:{}:", id("machine")),
        ),
        (
            "/outside/project/{id}",
            "",
            format!("/outside/project/{}", id("project")),
            at("action=x"),
        ),
        (
            "/ask/{token}",
            "of the guest",
            w.link.clone(),
            at("action=say&text=x"),
        ),
        ("/login", "", at("/login"), at("action=x")),
        ("/find", "", at("/find"), at("action=x")),
        (
            "/crm/{kind}/{id}",
            "hers",
            format!("/crm/company/{}", id("company")),
            at("action=x"),
        ),
        ("/now", "", at("/now"), at("action=x")),
        ("/today", "", at("/today"), at("action=x")),
        ("/issues/new", "", at("/issues/new"), at("action=x")),
        (
            "/people",
            "",
            at("/people"),
            at("action=invite&name=X&email=x@example.test&role=member"),
        ),
        ("/start/{token}", "", at("/start/x"), at("action=x")),
        ("/join/{token}", "", at("/join/x"), at("action=x")),
        (
            "/tools/another",
            "",
            at("/tools/another"),
            at("action=add&name=X&url=https://x.test/"),
        ),
        ("/folders", "", at("/folders"), at("action=link&place=x")),
        ("/folders/new", "", at("/folders/new"), at("action=add")),
        (
            "/google",
            "",
            at("/google"),
            at("action=set&name=1-a.apps.googleusercontent.com&value=not-a-secret"),
        ),
        (
            "/google/{purpose}",
            "",
            at("/google/files"),
            at("action=disconnect"),
        ),
        ("/help", "", at("/help"), at("action=company&company=X")),
        (
            "/help/{id}",
            "",
            format!("/help/{}", id("file")),
            at("action=x"),
        ),
        ("/notifications", "", at("/notifications"), at("action=off")),
        ("/connect", "", at("/connect"), at("code=ABCD-EFGH")),
        (
            "/connect/{code}",
            "",
            at("/connect/ABCD-EFGH"),
            at("action=approve&code=ABCD-EFGH"),
        ),
        ("/slack", "", at("/slack"), at("action=save")),
        ("/github", "", at("/github"), at("action=save")),
        ("/github/share", "", at("/github/share"), at("action=save")),
        // These end what the rows above needed.
        ("/", "her agent", at("/"), format!("action=end:{agent}")),
        ("/logout", "", at("/logout"), none()),
    ] {
        add("POST", route, Page, what, path, form(&fields));
    }
    for method in ["POST", "PUT", "DELETE", "PATCH"] {
        add(method, "/{code}", App, "", at("/abcdefgh"), none());
    }
    add(
        "POST",
        "/api/v1/computers/remove",
        App,
        "hers",
        at("/api/v1/computers/remove"),
        one,
    );
    add(
        "POST",
        "/oauth/revoke",
        App,
        "",
        at("/oauth/revoke"),
        at("x=1"),
    );
    all
}
impl World {
    /// The token of a form as the server would write it for this person: a wrong member never fails
    /// for the want of it.
    async fn csrf(&self, who: usize, path: &str) -> String {
        let Some(side) = self.side(who) else {
            return "x".into();
        };
        let family: Id = sqlx::query_scalar(
            "SELECT f.id FROM token_families f JOIN connections c ON c.workspace_id=f.workspace_id AND c.id=f.connection_id
             WHERE f.workspace_id=$1 AND c.actor_id=$2 AND c.client_id='zack-web' ORDER BY c.created_at DESC LIMIT 1",
        )
        .bind(self.hub.lab.ws).bind(side.id).fetch_one(&self.hub.lab.pool).await.unwrap();
        let until = (Utc::now() + TimeDelta::hours(1)).timestamp().to_be_bytes();
        let head = [until.as_slice(), &keys::random::<16>()].concat();
        let ring = keys::KeyRing::new(Some(&root()));
        let tag = ring.mac(
            "csrf",
            &[family.to_string().as_bytes(), path.as_bytes(), &head],
        );
        keys::b64(&[head.as_slice(), &tag].concat())
    }
    /// The status, or 0 when the server holds the question, and what was said in a second.
    async fn knock(
        &self,
        who: usize,
        by: By,
        method: &str,
        path: &str,
        body: &str,
    ) -> (u16, String) {
        let lab = &self.hub.lab;
        let kind = match body {
            json if json.starts_with('{') => "application/json",
            other if other.contains('=') => FORM,
            _ => "application/octet-stream",
        };
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, kind);
        let mut body = body.to_owned();
        if by == Page && who != AGENT {
            let resource = path.split('?').next().unwrap();
            let resource = if body.contains("action=end:") && path == "/" {
                "/logout"
            } else {
                resource
            };
            if body.contains("CSRF") {
                body = body.replace("CSRF", &self.csrf(who, resource).await);
            }
            request = request
                .header(header::ORIGIN, "null")
                .header("sec-fetch-site", "same-origin")
                .header(header::ACCEPT, "text/html");
            if let Some(side) = self.side(who) {
                request = request.header(header::COOKIE, &side.cookie);
            }
        } else if let Some(device) = self.device(who) {
            let token = device.text("access_token");
            for (name, value) in prove(&device.key, method, path, body.as_bytes(), token) {
                request = request.header(name, value);
            }
            request = request
                .header(header::AUTHORIZATION, device.bearer())
                .header(zack_proto::KNOWS, zack_proto::knows());
        }
        request = request.header("idempotency-key", format!("way-{}", Id::new_v4()));
        let mut request = request.body(Body::from(body)).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
        let reply = tokio::time::timeout(
            Duration::from_secs(if path.ends_with("/folders/asked") {
                3
            } else {
                30
            }),
            lab.router.clone().oneshot(request),
        )
        .await;
        let Ok(Ok(reply)) = reply else {
            return (0, String::new());
        };
        let status = reply.status().as_u16();
        let (mut said, mut body) = (vec![], reply.into_body());
        let until = tokio::time::Instant::now() + Duration::from_secs(1);
        while let Ok(Some(data)) = tokio::time::timeout_at(until, frame(&mut body)).await {
            said.extend(data);
        }
        (status, String::from_utf8_lossy(&said).into_owned())
    }
}

#[tokio::test]
async fn every_route_answers_only_whom_it_may() {
    let mut w = World::new().await;
    let lab = &w.hub.lab;
    let find = async |sql: &str| -> Option<Id> {
        sqlx::query_scalar(sql)
            .bind(lab.ws)
            .fetch_optional(&lab.pool)
            .await
            .unwrap()
    };
    let more = [
        (
            "shelf pass",
            find("SELECT id FROM passes WHERE workspace_id=$1 AND object_kind='shelf'").await,
        ),
        (
            "proposal",
            find("SELECT id FROM proposals WHERE workspace_id=$1").await,
        ),
        (
            "session row",
            find("SELECT id FROM agent_sessions WHERE workspace_id=$1").await,
        ),
    ];
    w.ids.extend(
        more.into_iter()
            .map(|(name, id)| (name, id.unwrap_or_default())),
    );
    let rows = ways(&w);
    // The router says itself which paths it has, and by its 405 which methods.
    let told = format!("{:?}", w.hub.lab.router);
    let routes: BTreeSet<String> = told
        .split('"')
        .filter(|part| part.starts_with('/') && !part.contains("__private__"))
        .map(str::to_owned)
        .collect();
    assert!(
        routes.len() > 100,
        "the router no longer says its paths: {told}"
    );
    let mut wrong = vec![];
    let listed: BTreeSet<&str> = rows.iter().map(|row| row.1).collect();
    for path in &routes {
        if !listed.contains(path.as_str()) && !path.starts_with("/road") {
            wrong.push(format!("no row for {path}"));
        }
    }
    for path in &listed {
        if !routes.contains(*path) {
            wrong.push(format!("no such route: {path}"));
        }
        let sample = rows.iter().find(|row| row.1 == *path).unwrap().4.clone();
        for method in ["GET", "POST", "PUT", "DELETE", "PATCH"] {
            if rows.iter().any(|row| row.1 == *path && row.0 == method) {
                continue;
            }
            let (status, _) = w.knock(NOBODY, App, method, &sample, "").await;
            if status != 405 {
                wrong.push(format!("no row for {method} {path} ({status})"));
            }
        }
    }
    let mut found = vec![[0u16; 5]; rows.len()];
    for who in TURNS {
        // The one before may have ended it.
        w.restore().await;
        let before = w.state().await;
        for (n, (method, route, by, what, path, body)) in rows.iter().enumerate() {
            if who != NOBODY && who != OMAR {
                w.restore().await;
            }
            let key = ssh()
                .replace(' ', "%20")
                .replace('+', "%2B")
                .replace('/', "%2F")
                .replace('=', "%3D");
            let body = body
                .replace("WHO", WHO[who])
                .replace("ONCE", &Id::new_v4().to_string())
                .replace("SSH", &key);
            let (status, said) = w.knock(who, *by, method, path, &body).await;
            found[n][who] = status;
            let guest = route.starts_with("/ask/");
            for word in w.told(who, &said) {
                if !(guest && matches!(word, "room" | "told")) {
                    wrong.push(format!(
                        "{method} {route} {what} tells {} her {word}",
                        WHO[who]
                    ));
                }
            }
        }
        if who == NOBODY || who == OMAR {
            for row in w.state().await {
                if !before.contains(&row) {
                    wrong.push(format!("{} changed {row}", WHO[who]));
                }
            }
        }
    }
    let says: std::collections::BTreeMap<&str, &str> = ANSWERS
        .lines()
        .filter_map(|line| line.rsplit_once(": "))
        .collect();
    for ((method, route, _, what, ..), found) in rows.iter().zip(&found) {
        let name = format!("{method} {route} {what}").trim_end().to_owned();
        let expected = says.get(name.as_str()).copied().unwrap_or_default();
        compare(&mut wrong, name, found, expected);
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// After an end nothing goes on: not the next call, not the open stream, not what was kept.
#[tokio::test]
async fn an_end_reaches_the_call_the_stream_and_what_was_kept() {
    for end in ["removed from the team", "signed out", "computer removed"] {
        let w = World::new().await;
        let lab = &w.hub.lab;
        for _ in 0..4 {
            let body = "Nothing of interest. ".repeat(180);
            let input = json!({"id":Id::new_v4(),"issue":w.open,"body":body});
            w.noor
                .app
                .op(
                    lab,
                    "issue.comment",
                    input,
                    &format!("fill-{}", Id::new_v4()),
                )
                .await
                .is(200);
        }
        let get = json!({"op":"issue.get","input":{"ref":format!("issue:{}", w.open)}});
        let (kept, _) = w.agent.tool(lab, "/mcp", "zack_read", get).await;
        let file = kept["file"].as_str().expect("kept").to_owned();
        let bearer = w.agent.bearer();
        let request = Request::get("/api/v1/stream").header(header::AUTHORIZATION, &bearer);
        let mut request = request.body(Body::empty()).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 4000))));
        let stream = lab.router.clone().oneshot(request).await.unwrap();
        assert_eq!(stream.status(), 200, "{end}");
        let mut stream = stream.into_body();
        let refresh = w.agent.text("refresh_token").to_owned();

        let (who, path, body) = match end {
            "removed from the team" => (
                OWNER,
                format!("/people/{}", w.noor.id),
                "csrf=CSRF&action=remove&told=on".to_owned(),
            ),
            "signed out" => (
                NOOR,
                "/".into(),
                format!("csrf=CSRF&action=end:{}", w.agent.text("connection_id")),
            ),
            _ => (
                NOOR,
                "/access".into(),
                format!("csrf=CSRF&action=remove:machine:{}:", w.id("machine")),
            ),
        };
        let (status, said) = w.knock(who, Page, "POST", &path, &body).await;
        assert_eq!(status, 303, "{end}: {said}");

        let ended = async {
            while let Some(text) = frame(&mut stream).await {
                println!("STREAM {end}: {}", String::from_utf8_lossy(&text));
            }
        };
        let quiet = tokio::time::timeout(Duration::from_secs(8), ended).await;
        assert!(quiet.is_ok(), "{end}: the stream goes on");
        for path in [
            "/api/v1/whoami",
            "/api/v1/sync?since=0",
            "/api/v1/now",
            "/api/v1/computers",
            "/api/v1/runner",
        ] {
            let (status, said) = w.knock(AGENT, App, "GET", path, "").await;
            assert_eq!(status, 401, "{end}: {path} {said}");
        }
        let read = json!({"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":file}});
        let (status, said) = w.knock(AGENT, App, "POST", "/mcp", &read.to_string()).await;
        assert_eq!(status, 401, "{end}: {said}");
        let renew = form(&[
            ("grant_type", "refresh_token"),
            ("client_id", "zack-cli"),
            ("refresh_token", &refresh),
        ]);
        let (status, said) = w.knock(AGENT, App, "POST", "/oauth/token", &renew).await;
        assert!((400..500).contains(&status), "{end}: {status} {said}");
        if end == "removed from the team" {
            for path in ["/", "/issues/new", "/access"] {
                let (_, said) = w.knock(NOOR, Page, "GET", path, "").await;
                assert!(w.told(NOBODY, &said).is_empty(), "{end}: {path}");
            }
            let (status, _) = w.knock(NOOR, App, "GET", "/api/v1/whoami", "").await;
            assert_eq!(status, 401);
            // Nobody is left who could answer a guest.
            let (status, said) = w.knock(NOBODY, Page, "GET", &w.link, "").await;
            println!("ROOM after the host left: {status} {}", said.len());
            assert_eq!(status, 404, "the room of a removed member is still open");
        }
    }
}

/// What was said on an issue is kept for a while when it is long. It goes with the issue.
#[tokio::test]
async fn a_kept_conversation_goes_with_its_issue() {
    let lab = Lab::new().await;
    let (mara, cookie) = lab.owner().await;
    let app = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let (_, email) = lab.human("noor", "member").await;
    let noor = lab.sign_in(&email).await;
    let agent = lab.connect(&noor, "Codex", "zack-cli").await;
    let issue = lab.put_issue(mara, 1, "Shared once", "workspace").await;
    let steps: Vec<Value> = (0..4)
        .map(|n| json!({ "kind": "agent", "text": format!("SAID_{n} ").repeat(500) }))
        .collect();
    sqlx::query(
        "WITH run AS (INSERT INTO runs(workspace_id,issue_id,actor_id,connection_id,seq,left_at)
           VALUES($1,$2,$3,$4,1,clock_timestamp()) RETURNING id)
         INSERT INTO talks(workspace_id,run_id,steps,keys) SELECT $1,id,$5,0 FROM run",
    )
    .bind(lab.ws)
    .bind(issue)
    .bind(agent.id("actor_id"))
    .bind(agent.id("connection_id"))
    .bind(json!(steps))
    .execute(&lab.pool)
    .await
    .unwrap();
    let asked = || json!({ "op": "talk.read", "input": { "issue": issue } });
    let (kept, failed) = agent.tool(&lab, "/mcp", "zack_read", asked()).await;
    assert!(!failed, "{kept}");
    let file = kept["file"].as_str().expect("too long to be sent at once");
    let read = async || {
        let uri = json!({ "uri": format!("{file}?limit=262144") });
        let read = agent.rpc(&lab, "/mcp", "resources/read", uri).await;
        read.to_string().contains("SAID_1")
    };
    assert!(read().await);
    let hide = json!({ "id": issue, "expected": "1", "patch": { "scope": "private" } });
    app.op(&lab, "issue.update", hide, "hide-the-issue-0001")
        .await
        .is(200);
    let (told, failed) = agent.tool(&lab, "/mcp", "zack_read", asked()).await;
    assert!(failed, "{told}");
    assert!(!read().await, "the kept conversation is still read");
}

/// A yes to read a conversation is for whoever has the work. It ends when somebody else gets it.
#[tokio::test]
async fn a_kept_conversation_goes_with_the_work() {
    let lab = Lab::new().await;
    let (mara, cookie) = lab.owner().await;
    let app = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    let (noor, email) = lab.human("noor", "member").await;
    let hers = lab
        .connect(&lab.sign_in(&email).await, "Codex", "zack-cli")
        .await;
    let (omar, email) = lab.human("omar", "member").await;
    let his = lab
        .connect(&lab.sign_in(&email).await, "Codex", "zack-cli")
        .await;
    let issue = lab.put_issue(mara, 1, "Handed on", "workspace").await;
    let steps: Vec<Value> = (0..4)
        .map(|n| json!({ "kind": "agent", "text": format!("SAID_{n} ").repeat(500) }))
        .collect();
    sqlx::query("UPDATE issues SET assignee_id=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(lab.ws)
        .bind(issue)
        .bind(omar)
        .execute(&lab.pool)
        .await
        .unwrap();
    // Noor said yes to the question.
    sqlx::query(
        "WITH run AS (INSERT INTO runs(workspace_id,issue_id,actor_id,connection_id,seq,left_at)
           VALUES($1,$2,$3,$4,1,clock_timestamp()) RETURNING id),
         talk AS (INSERT INTO talks(workspace_id,run_id,steps,keys) SELECT $1,id,$5,0 FROM run),
         ask AS (INSERT INTO requests(workspace_id,kind,requester_id,target_id,issue_id,state,body)
           VALUES($1,'ask',$7,$6,$2,'answered','{\"question\":\"?\",\"options\":[\"Yes\"]}') RETURNING id),
         said AS (INSERT INTO request_messages(workspace_id,request_id,author_id,reply,sync_seq)
           SELECT $1,id,$6,'{\"type\":\"answer\",\"text\":\"Yes\"}',1 FROM ask)
         INSERT INTO talk_shares(workspace_id,run_id,receiver_id,request_id) SELECT $1,run.id,$7,ask.id FROM run,ask",
    )
    .bind(lab.ws).bind(issue).bind(hers.id("actor_id")).bind(hers.id("connection_id"))
    .bind(json!(steps)).bind(noor).bind(omar)
    .execute(&lab.pool).await.unwrap();
    let asked = || json!({ "op": "talk.read", "input": { "issue": issue } });
    let (kept, failed) = his.tool(&lab, "/mcp", "zack_read", asked()).await;
    assert!(!failed, "{kept}");
    let file = kept["file"].as_str().expect("too long to be sent at once");
    let read = async || {
        let uri = json!({ "uri": format!("{file}?limit=262144") });
        let read = his.rpc(&lab, "/mcp", "resources/read", uri).await;
        read.to_string().contains("SAID_1")
    };
    assert!(read().await);
    let rev: i64 = sqlx::query_scalar("SELECT rev FROM issues WHERE id=$1")
        .bind(issue)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let give = json!({ "id": issue, "expected": rev.to_string(), "patch": { "assignee": mara } });
    app.op(&lab, "issue.update", give, "give-the-issue-0001")
        .await
        .is(200);
    let (told, failed) = his.tool(&lab, "/mcp", "zack_read", asked()).await;
    assert!(failed, "{told}");
    assert!(!read().await, "the kept conversation is still read");
}
