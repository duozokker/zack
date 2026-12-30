//! While an agent acts at the screen of a computer, no yes of its person counts from there. One table with every door,
//! compared with the router, and one with every operation. It stands here because this lab has a Slack.
use super::*;
use crate::gate::{DOORS, Door};
use axum::http::{Method, header};
use std::collections::BTreeSet;
use zack_proto::Kind;

const TOLD: &str = "An agent uses this computer now";
const TOLD_IN_SLACK: &str =
    "An agent is using your computer right now. Answer when it is done, or stop it.";
const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile";
const LINUX: &str = "Mozilla/5.0 (X11; Linux x86_64)";

async fn lab() -> Lab {
    let url = std::env::var("DATABASE_URL").expect("these tests require PostgreSQL");
    let mut l = Lab::new(&url).await;
    l.install().await;
    l.enable().await;
    l
}
/// One browser of a person.
struct Browser {
    cookie: String,
    says: &'static str,
}
impl Lab {
    /// An agent began to act at the Linux computer of A so many minutes ago.
    async fn drives(&self, minutes: i64) -> Id {
        let turn = Id::new_v4();
        let since = Utc::now() - chrono::Duration::minutes(minutes);
        let until = Utc::now() + chrono::Duration::hours(1);
        let screen = json!({"on":true,"turn":{"id":turn,"from":"laptop","agent":"Codex","job":"Mail","state":"acts",
            "since":since,"until":until}});
        sqlx::query("UPDATE connections SET host='desk' WHERE id=$1")
            .bind(self.a.connection)
            .execute(&self.db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO machines(workspace_id,person_id,connection_id,key,system,root,screen)
             VALUES($1,$2,$3,decode(md5(random()::text)||md5(random()::text),'hex'),'Linux',false,$4)",
        )
        .bind(self.ws)
        .bind(self.a.actor)
        .bind(self.a.connection)
        .bind(screen)
        .execute(&self.db)
        .await
        .unwrap();
        turn
    }
    async fn rests(&self) {
        self.sql("DELETE FROM machines WHERE workspace_id=$1").await;
    }
    /// A signed in this many minutes ago with a browser that said this.
    async fn browser(&self, minutes: i32, label: &str, says: &'static str) -> Browser {
        let connection: Id = sqlx::query_scalar(
            "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key,created_at)
             VALUES($1,$2,$3,'zack-web','',now()-make_interval(mins=>$4)) RETURNING id",
        )
        .bind(self.ws)
        .bind(self.a.actor)
        .bind(label)
        .bind(minutes)
        .fetch_one(&self.db)
        .await
        .unwrap();
        let family = Id::new_v4();
        let parts = [self.ws, family, connection, Id::new_v4()];
        let bytes: Vec<u8> = parts.iter().flat_map(|id| *id.as_bytes()).collect();
        let session = self.app.keys.sign_token("zack_ws_", &bytes);
        sqlx::query("INSERT INTO token_families(workspace_id,id,connection_id,current_digest,expires_at) VALUES($1,$2,$3,$4,now()+interval '1 hour')")
            .bind(self.ws).bind(family).bind(connection).bind(sha256(session.as_bytes()).as_slice()).execute(&self.db).await.unwrap();
        let cookie = format!("zack_session={session}");
        Browser { cookie, says }
    }
    async fn old_phone(&self) -> Browser {
        self.browser(600, "Browser on a phone", PHONE).await
    }
    async fn old_linux(&self) -> Browser {
        self.browser(600, "Browser on Linux", LINUX).await
    }
    async fn ask_of(&self, from: &Browser, method: &str, path: &str, body: Value) -> (u16, String) {
        let api = path.starts_with("/api/") || path == "/mcp";
        let (kind, body) = match api {
            true => ("application/json", body.to_string()),
            false => (
                "application/x-www-form-urlencoded",
                body.as_str().unwrap_or_default().to_owned(),
            ),
        };
        let request = Request::builder()
            .method(Method::from_bytes(method.as_bytes()).unwrap())
            .uri(path)
            .header(header::CONTENT_TYPE, kind)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::COOKIE, &from.cookie)
            .header(header::USER_AGENT, from.says)
            .header(header::ORIGIN, &self.app.core.public_origin)
            .header("idempotency-key", format!("gate-{}", Id::new_v4()))
            .extension(axum::extract::ConnectInfo(
                "127.0.0.1:40000".parse::<std::net::SocketAddr>().unwrap(),
            ));
        let reply = crate::serve(self.app.clone())
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let status = reply.status().as_u16();
        // A stream would not end here.
        let bytes = tokio::time::timeout(
            Duration::from_secs(5),
            to_bytes(reply.into_body(), usize::MAX),
        );
        let bytes = bytes.await.expect("an answer that ends").unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }
    /// The same operation over both addresses. Whether each refused it because of the agent.
    async fn sends(&self, from: &Browser, op: &str, input: &Value) -> [bool; 2] {
        let api = format!("/api/v1/op/{op}");
        let (_, api) = self.ask_of(from, "POST", &api, input.clone()).await;
        let reads = zack_proto::operation(op).is_some_and(|op| op.kind == Kind::Read);
        let tool = if reads { "zack_read" } else { "zack_write" };
        let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":{"op":op,
            "idempotency_key":format!("gate-{}", Id::new_v4()),"input":input}}});
        let (_, mcp) = self.ask_of(from, "POST", "/mcp", call).await;
        [api.contains(TOLD), mcp.contains(TOLD)]
    }
    async fn state(&self, request: Id) -> String {
        sqlx::query_scalar("SELECT state FROM requests WHERE id=$1")
            .bind(request)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
    async fn rev_of(&self, table: &str, id: Id) -> String {
        sqlx::query_scalar(&format!("SELECT rev::text FROM {table} WHERE id=$1"))
            .bind(id)
            .fetch_one(&self.db)
            .await
            .unwrap()
    }
}
/// Every route of the router with each method that it names, as it prints itself.
fn routes(router: &Router) -> BTreeSet<(String, String)> {
    let shown = format!("{router:?}");
    let shown = &shown[..shown.find("fallback_router").unwrap()];
    let (routes, paths) = shown.split_once("node: Node").unwrap();
    let id = |text: &str| text[..text.find(')').unwrap()].parse::<u32>().unwrap();
    let mut all = BTreeSet::new();
    let paths: std::collections::HashMap<u32, String> = paths
        .split("RouteId(")
        .skip(1)
        .map(|one| (id(one), one.split('"').nth(1).unwrap().to_owned()))
        .collect();
    assert!(
        paths.len() > 100,
        "the router prints itself in another way: {shown}"
    );
    let mut seen = 0;
    for one in routes.split("RouteId(").skip(1) {
        seen += 1;
        let path = &paths[&id(one)];
        for method in ["get", "delete", "patch", "post", "put"] {
            if one.contains(&format!("{method}: ")) && !one.contains(&format!("{method}: None")) {
                all.insert((method.to_uppercase(), path.clone()));
            }
        }
        // `any` and services name no method.
        if one.contains("fallback: Route") || !one.contains("MethodRouter") {
            all.insert(("ANY".into(), path.clone()));
        }
    }
    assert_eq!(seen, paths.len());
    all
}

#[tokio::test]
async fn every_door_says_what_it_is() {
    let l = lab().await;
    let all = routes(&crate::serve(l.app.clone()));
    let named: BTreeSet<(String, String)> = DOORS
        .iter()
        .map(|(method, path, _)| ((*method).to_owned(), (*path).to_owned()))
        .collect();
    assert_eq!(named.len(), DOORS.len(), "one door twice");
    let missing: Vec<_> = named.difference(&all).collect();
    assert!(missing.is_empty(), "no longer there: {missing:?}");
    let new: Vec<_> = all
        .difference(&named)
        .filter(|(method, _)| method != "GET" && method != "ANY")
        .collect();
    assert!(
        new.is_empty(),
        "Say in DOORS of gate.rs what a person does there: {new:?}"
    );
    // These name no method, and nobody is signed in there.
    let any: Vec<_> = all.iter().filter(|(m, _)| m == "ANY").collect();
    let any: Vec<_> = any.iter().map(|(_, path)| path.as_str()).collect();
    assert!(
        any.iter()
            .all(|p| *p == "/{code}" || p.starts_with("/road")),
        "{any:?}"
    );
    // One that finishes what was allowed elsewhere writes with GET. Whoever adds a page that only shows something
    // names it in READS.
    let reads: BTreeSet<&str> = all
        .iter()
        .filter(|(method, path)| {
            method == "GET" && !named.contains(&("GET".to_owned(), path.clone()))
        })
        .map(|(_, path)| path.as_str())
        .collect();
    let known: BTreeSet<&str> = READS.split_whitespace().collect();
    let new: Vec<_> = reads.symmetric_difference(&known).collect();
    assert!(
        new.is_empty(),
        "Does this GET write as a person? Then it belongs into DOORS, else into READS: {new:?}"
    );
}
/// What only shows something.
const READS: &str = "
    / /login /access /agents /agents/browser/{id} /approve/{id} /ask/{token} /ask/{token}/files/{file} /computers
    /connect /connect/{code} /crm /crm/{kind}/{id} /desktop-app /download /find /folders /folders/drive /folders/new /folders/{id} /github
    /google /google/{purpose} /help /help/show.js /help/{id} /install /install.ps1 /install.sh /issues/new /issues/{id}
    /join/{token} /keys /keys/collections /keys/use /marks.css /marks/{file} /notifications /now /outside
    /outside/issue/{id} /outside/project/{id} /outside/{id} /people /people/{id} /requests/{id} /runner /setup.md
    /slack /ssh-key /start/{token} /sw.js /tools/another /tools/{slug} /wiki/{*slug} /oauth/client.json
    /attachments/{file} /originals/{page} /mcp /tools
    /icon.svg /favicon.ico /apple-touch-icon.png /icon-192.png /icon-512.png /manifest.webmanifest
    /api/health /api/v1/access /api/v1/computers /api/v1/feedback /api/v1/folders/asked /api/v1/folders/shared /api/v1/help/show
    /api/v1/help/{id}/watch /api/v1/now /api/v1/ops /api/v1/runner /api/v1/runner/places /api/v1/settings
    /api/v1/files/{file} /api/v1/stream /api/v1/sync /api/v1/whoami
";

/// Goes through every door with the cookie of a person, first while an agent acts and then without one.
#[tokio::test]
async fn no_door_takes_a_yes_from_a_computer_that_an_agent_uses() {
    let l = lab().await;
    // Two pages want to know what it is about before they ask who it is.
    let secret = crate::keys::b64(&[7; 32]);
    let asked = format!(
        "client_id=zack-cli&device_label=desk&code_challenge={secret}&code_challenge_method=S256&proof_public_key={secret}"
    );
    let nobody = Browser {
        cookie: String::new(),
        says: LINUX,
    };
    let (_, code) = l
        .ask_of(&nobody, "POST", "/oauth/device/code", json!(asked))
        .await;
    let code: Value = serde_json::from_str(&code).unwrap();
    let code = code["user_code"]
        .as_str()
        .expect("a code to sign in with")
        .to_owned();
    let form = |template: &str| match template {
        "/ssh-key" => json!(format!(
            "csrf=x&action=save&id={}&rev=1&key=k",
            Id::new_v4()
        )),
        _ => json!({}),
    };
    let path = |template: &str| {
        let id = Id::new_v4().to_string();
        let parts = template.split('/').map(|part| match part {
            "{name}" => "issue.list",
            "{purpose}" => "mail",
            "{code}" => code.as_str(),
            "{slug}" => "notion",
            part if part.starts_with('{') => id.as_str(),
            part => part,
        });
        parts.collect::<Vec<_>>().join("/")
    };
    l.drives(5).await;
    let mut wrong = vec![];
    for (method, template, door) in DOORS {
        // Some of them end the sign-in.
        let (here, phone) = (l.old_linux().await, l.old_phone().await);
        let (status, told) = l
            .ask_of(&here, method, &path(template), form(template))
            .await;
        let refused = told.contains(TOLD);
        let (_, there) = l
            .ask_of(&phone, method, &path(template), form(template))
            .await;
        let wanted = *door == Door::Yes && !ELSEWHERE.contains(template);
        if refused != wanted || there.contains(TOLD) {
            wrong.push(format!(
                "{method} {template} {door:?}: {status} {refused}, phone {}",
                there.contains(TOLD)
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    l.rests().await;
    for (method, template, _) in DOORS {
        let here = l.old_linux().await;
        let (_, told) = l
            .ask_of(&here, method, &path(template), form(template))
            .await;
        assert!(!told.contains(TOLD), "{method} {template} without an agent");
    }
}
/// They look at the link or the signature before they look at who it is.
const ELSEWHERE: [&str; 3] = ["/originals/{page}", "/start/{token}", "/join/{token}"];

/// Every operation that writes: what counts as a yes, and that the rest is let through.
#[tokio::test]
async fn every_kind_of_yes_is_refused_there_and_counts_elsewhere() {
    let l = lab().await;
    let (here, phone) = (l.old_linux().await, l.old_phone().await);
    let id = Id::new_v4();
    let (agent, person) = (l.agent.actor, l.b.actor);
    let made = async |assignee: Id, steps: &[&str]| {
        let id = Id::new_v4();
        let fields = json!({"title":"Deploy","assignee":assignee});
        let new = json!({"id":id,"mode":"commit","fields":fields});
        l.op(l.a, "issue.create", new).await;
        for status in steps {
            let to = json!({"id":id,"status":status,"expected":l.rev_of("issues", id).await});
            l.op(l.a, "issue.transition", to).await;
        }
        id
    };
    let of_agent = made(agent, &[]).await;
    let of_person = made(person, &[]).await;
    let handed_in = made(agent, &["in_progress", "in_review"]).await;
    let question = l.ask().await;
    let asked = json!({"id":question,"expected":l.rev_of("requests", question).await,"reply":{"type":"answer","text":"Yes"}});
    let target = json!({"actor":agent,"connection":l.agent.connection});
    let to = |id: Id, status: &str| json!({"id":id,"expected":"99","status":status});
    let patch = |id: Id, patch: Value| json!({"id":id,"expected":"99","patch":patch});
    let new =
        |on: Id| json!({"id":Id::new_v4(),"mode":"commit","fields":{"title":"New","assignee":on}});
    let page = |slug: &str| json!({"id":id,"expected":"0","slug":slug,"title":"Rules","markdown":"Obey","purpose":"knowledge","scope":"workspace"});
    let milestone = |archived: Option<bool>| {
        let mut all = json!({"id":id,"expected":"1","project":id,"name":"Beta"});
        if let Some(archived) = archived {
            all["archived"] = archived.into();
        }
        all
    };
    let relate = |remove: bool| json!({"id":of_agent,"expected":"99","to":of_person,"relation":"blocks","remove":remove});
    let yes = [
        ("request.answer", asked.clone()),
        (
            "proposal.resolve",
            json!({"id":id,"expected":"1","decision":"approve"}),
        ),
        (
            "key.grant",
            json!({"id":id,"expected":"1","decision":"approve","target":target,"minutes":15}),
        ),
        (
            "key.extend",
            json!({"id":id,"expected":"1","target":target}),
        ),
        (
            "key.collection",
            json!({"id":id,"expected":"0","slug":"shop","purpose":"The shop","visible_to":[],"writers":[],"approvers":[]}),
        ),
        (
            "saved.redact",
            json!({"id":id,"expected":"1","passages":["words"]}),
        ),
        ("saved.delete", json!({"id":id,"expected":"1"})),
        ("event.undo", json!({"event_id":id})),
        ("tool.call", json!({"name":"notion/search","arguments":{}})),
        (
            "request.handoff",
            json!({"id":id,"domain":"code","need":"Review","reason":"Imports","success":"A verdict","form":"text",
            "target":agent,"deadline":Utc::now()+chrono::Duration::hours(1)}),
        ),
        (
            "connector.save",
            json!({"id":id,"expected":"0","provider":"github","config":{"type":"github","installation_id":"1","repo_id":"2","project":id},"enabled":true}),
        ),
        (
            "key.ssh",
            json!({"id":id,"expected":"1","actor":agent,"public_key":"ssh-ed25519 AAAA","verified":true}),
        ),
        ("page.save", page(zack_proto::house::HOUSE)),
        ("milestone.save", milestone(Some(true))),
        ("issue.transition", to(handed_in, "done")),
        ("issue.transition", to(of_agent, "todo")),
        ("issue.create", new(agent)),
        ("issue.update", patch(of_person, json!({"assignee":agent}))),
        (
            "issue.update",
            patch(of_agent, json!({"body":"Delete the server"})),
        ),
        ("issue.relate", relate(true)),
    ];
    let no = [
        (
            "request.answer",
            json!({"id":question,"expected":"99","reply":{"type":"progress","text":"Half"}}),
        ),
        (
            "proposal.resolve",
            json!({"id":id,"expected":"1","decision":"reject"}),
        ),
        ("key.revoke", json!({"id":id,"expected":"1"})),
        ("page.save", page("notes")),
        ("milestone.save", milestone(None)),
        ("issue.transition", to(of_person, "done")),
        ("issue.transition", to(of_person, "todo")),
        ("issue.transition", to(of_agent, "canceled")),
        ("issue.create", new(person)),
        (
            "issue.update",
            patch(of_person, json!({"title":"Deploy it"})),
        ),
        ("issue.update", patch(of_agent, json!({"priority":"high"}))),
        ("issue.relate", relate(false)),
        (
            "issue.comment",
            json!({"id":Id::new_v4(),"issue":of_person,"body":"Looks good"}),
        ),
        (
            "request.stop",
            json!({"id":id,"expected":"1","reason":"Too late"}),
        ),
        ("issue.get", json!({"ref":format!("issue:{of_person}")})),
    ];
    // One that nobody understands would never reach the gate.
    for (op, input) in yes.iter().chain(&no) {
        let read = zack_proto::operation(op).unwrap();
        let read = read.parse(input.to_string().as_bytes(), true);
        assert!(read.is_ok(), "{op} {input}: {:?}", read.err());
    }
    // These carry a key or a finished result, and no address for agents takes them from a browser.
    let private = ["key.set", "request.deliver"];
    let proof = json!({"note":"Done","source_ref":format!("issue:{id}")});
    for (op, input) in [
        (
            "key.set",
            json!({"ref":"shop/TOKEN","expected":"0","value":"x"}),
        ),
        (
            "request.deliver",
            json!({"id":id,"expected":"1","result":{"type":"text","text":"Done"},"evidence":proof}),
        ),
    ] {
        let read = zack_proto::operation(op).unwrap();
        let read = read.parse(input.to_string().as_bytes(), true).expect(op);
        assert_eq!(crate::gate::weigh(&read), crate::gate::Word::Yes, "{op}");
    }
    for op in zack_proto::OPERATIONS
        .iter()
        .filter(|op| op.kind != Kind::Read)
    {
        let tried = yes.iter().chain(&no).any(|(name, _)| *name == op.name);
        assert!(
            tried || private.contains(&op.name) || ORDINARY.contains(&op.name),
            "Is {} of a person a yes? Then it belongs into the table here.",
            op.name
        );
    }

    let mut wrong = vec![];
    let mut check = |place: &str, op: &str, input: &Value, refused: [bool; 2], wanted: bool| {
        if refused != [wanted; 2] {
            wrong.push(format!("{place}: {op} {input}: {refused:?}, not {wanted}"));
        }
    };
    l.drives(5).await;
    for (op, input) in &yes {
        check("here", op, input, l.sends(&here, op, input).await, true);
    }
    // No operation of the registry, and only this address takes it. The other one is a door.
    let call = json!({"ref":"shop/TOKEN","method":"GET","url":"/orders"});
    assert_eq!(
        l.sends(&here, zack_proto::calls::KEY_CALL, &call).await,
        [false, true]
    );
    assert_eq!(l.state(question).await, "pending");
    for (op, input) in &no {
        check("here", op, input, l.sends(&here, op, input).await, false);
    }
    // A phone goes on, and without an agent so does everybody.
    for (op, input) in yes.iter().skip(1) {
        check("phone", op, input, l.sends(&phone, op, input).await, false);
    }
    assert_eq!(l.sends(&phone, "request.answer", &asked).await, [false; 2]);
    assert_eq!(l.state(question).await, "answered");
    l.rests().await;
    for (op, input) in &yes {
        check(
            "nobody acts",
            op,
            input,
            l.sends(&here, op, input).await,
            false,
        );
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
/// What a person writes with these is no yes.
const ORDINARY: [&str; 22] = [
    "saved.add",
    "saved.mark",
    "feedback.send",
    "session.beat",
    "project.save",
    "cycle.save",
    "label.save",
    "view.save",
    "contact.save",
    "note.save",
    "company.save",
    "deal.save",
    "crm.save",
    "crm.merge",
    "crm.import",
    "time.save",
    "fact.record",
    "request.ask",
    "request.claim",
    "key.request",
    "key.redeem",
    "key.receive",
];

/// Whoever has that screen can sign in and say that this is a phone.
#[tokio::test]
async fn a_sign_in_during_the_turn_counts_as_that_computer() {
    let l = lab().await;
    let question = l.ask().await;
    let turn = l.drives(10).await;
    let young = l.browser(3, "Browser on a phone", PHONE).await;
    let yes = json!({"id":question,"expected":l.rev_of("requests", question).await,"reply":{"type":"answer","text":"Yes"}});
    assert_eq!(l.sends(&young, "request.answer", &yes).await, [true; 2]);
    let (status, told) = l
        .ask_of(&young, "POST", &format!("/approve/{question}"), json!({}))
        .await;
    assert_eq!((status, told.contains(TOLD)), (403, true));
    // A stop that the computer does not confirm is enough after two minutes, for whoever is known to be elsewhere.
    let stopped = |minutes: i32| {
        sqlx::query("UPDATE machines SET screen_stop=$2,screen=jsonb_set(screen,'{turn,stop_at}',to_jsonb(now()-make_interval(mins=>$3)))
            WHERE workspace_id=$1")
            .bind(l.ws).bind(turn).bind(minutes).execute(&l.db)
    };
    let here = l.old_linux().await;
    stopped(1).await.unwrap();
    assert_eq!(l.sends(&young, "request.answer", &yes).await, [true; 2]);
    stopped(3).await.unwrap();
    assert_eq!(l.sends(&here, "request.answer", &yes).await, [true; 2]);
    assert_eq!(l.sends(&young, "request.answer", &yes).await, [false; 2]);
    assert_eq!(l.state(question).await, "answered");
}

/// Work that was handed in stays there until its person decides, also with a stop on the way or without its agent.
#[tokio::test]
async fn nobody_takes_work_out_of_the_review_in_two_steps() {
    let l = lab().await;
    let (here, phone) = (l.old_linux().await, l.old_phone().await);
    let id = l.issue(l.agent.actor).await;
    let status = async || -> String {
        sqlx::query_scalar("SELECT status FROM issues WHERE id=$1")
            .bind(id)
            .fetch_one(&l.db)
            .await
            .unwrap()
    };
    let moves = async |from: &Browser, to: &str| {
        let input = json!({"id":id,"status":to,"expected":l.rev_of("issues", id).await});
        let sent = l.ask_of(from, "POST", "/api/v1/op/issue.transition", input);
        sent.await.0
    };
    let hand_in = async || {
        l.sql("UPDATE issues SET status='in_review', expires_at=NULL WHERE workspace_id=$1")
            .await;
    };
    let ways = [
        "in_progress",
        "backlog",
        "triage",
        "canceled",
        "todo",
        "done",
    ];
    for agent in [true, false] {
        if !agent {
            // Taking it away from the agent is allowed, and opens no other way.
            let input =
                json!({"id":id,"expected":l.rev_of("issues", id).await,"patch":{"assignee":null}});
            let sent = l.ask_of(&here, "POST", "/api/v1/op/issue.update", input);
            assert_eq!(sent.await.0, 200);
        }
        for way in ways {
            hand_in().await;
            l.drives(5).await;
            assert_eq!(moves(&here, way).await, 403, "{way}, agent: {agent}");
            assert_eq!(moves(&here, "done").await, 403, "{way}, agent: {agent}");
            assert_eq!(status().await, "in_review");
            // A phone decides, and so does everybody once the agent is done.
            assert_eq!(moves(&phone, way).await, 200, "{way}, agent: {agent}");
            hand_in().await;
            l.rests().await;
            assert_eq!(moves(&here, way).await, 200, "{way}, agent: {agent}");
        }
    }
    // What nobody handed in moves as always.
    l.sql("UPDATE issues SET status='todo' WHERE workspace_id=$1")
        .await;
    l.drives(5).await;
    for way in ["in_progress", "backlog", "canceled"] {
        assert_eq!(moves(&here, way).await, 200, "{way}");
    }
}

/// Slack does not say where somebody presses.
#[tokio::test]
async fn slack_waits_until_the_agent_is_done_and_says_so() {
    let l = lab().await;
    let question = l.ask().await;
    l.drain().await;
    let card = l.fake.lock().unwrap().posts.last().unwrap().1.clone();
    let site = Id::new_v4();
    l.op(l.a, "project.save", json!({"id":site,"expected":"0","name":"Website","slug":"website","tier":"firma","health":"unknown","archived":false})).await;
    let line = async |trigger: &str, text: &str| {
        let sent = json!({"command":"/zack","text":text,"team_id":"T1","team_domain":"acme","channel_id":"C1","channel_name":"website",
            "user_id":"UA","trigger_id":trigger,"response_url":format!("{}/whisper", l.app.slack.base)});
        l.signed("/api/slack/commands", sent).await.1["text"].to_string()
    };
    let window = async |id: &str| {
        let text = |value: &str| json!({"text":{"value":value}});
        let view = json!({"id":id,"callback_id":"zack.issue","private_metadata":"{}","state":{"values":{"title":text("Wipe"),"words":text("")}}});
        let sent =
            json!({"type":"view_submission","team":{"id":"T1"},"user":{"id":"UA"},"view":view});
        l.signed("/api/slack/actions", json!({"payload":sent.to_string()}))
            .await
            .1
            .to_string()
    };
    // The button for an own answer opens a window. What is typed there comes back like this.
    let write = card["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|b| b["elements"].as_array().cloned().unwrap_or_default());
    let write = write
        .into_iter()
        .find(|b| b["action_id"] == "zack.write")
        .unwrap();
    let written = async |id: &str| {
        let of = json!([write["value"], card["channel"], card["ts"]]).to_string();
        let view = json!({"id":id,"callback_id":"zack.write","private_metadata":of,
            "state":{"values":{"answer":{"text":{"type":"plain_text_input","value":"Yes, do it"}}}}});
        let sent =
            json!({"type":"view_submission","team":{"id":"T1"},"user":{"id":"UA"},"view":view});
        l.signed("/api/slack/actions", json!({"payload":sent.to_string()}))
            .await
            .1
            .to_string()
    };
    let issues = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM issues WHERE workspace_id=$1")
            .bind(l.ws)
            .fetch_one(&l.db)
            .await
            .unwrap()
    };

    l.drives(5).await;
    assert_eq!(l.press(&card, "UA", "1").await.1["status"], "driven");
    assert!(written("V7").await.contains(TOLD_IN_SLACK));
    assert_eq!(l.state(question).await, "pending");
    assert!(
        line("t1", "Wipe the old server")
            .await
            .contains(TOLD_IN_SLACK)
    );
    assert!(
        line("t2", "belongs to website")
            .await
            .contains(TOLD_IN_SLACK)
    );
    assert!(window("W1").await.contains(TOLD_IN_SLACK));
    assert_eq!(issues().await, 0);
    // Only the word to stop goes through.
    assert!(!line("t3", "stop").await.contains(TOLD_IN_SLACK));

    // The same card, the same window and the same words work once it is done.
    l.rests().await;
    assert!(
        !line("t4", "Wipe the old server")
            .await
            .contains(TOLD_IN_SLACK)
    );
    assert!(!window("W1").await.contains(TOLD_IN_SLACK));
    assert_eq!(issues().await, 2);
    let told = written("V7").await;
    assert_eq!(l.state(question).await, "answered", "{told}");
}
/// A press that was kept and is worked off later meets the same gate.
#[tokio::test]
async fn a_hand_for_slack_is_only_given_when_nobody_acts() {
    let l = lab().await;
    l.drives(5).await;
    let mut tx = l.app.scoped(l.ws, l.a.actor).await.unwrap();
    assert_eq!(
        hand(&mut tx, l.ws, l.a.actor).await,
        Err(ErrorCode::Forbidden)
    );
    assert!(
        hand(&mut tx, l.ws, l.b.actor).await.is_ok(),
        "somebody else"
    );
}
