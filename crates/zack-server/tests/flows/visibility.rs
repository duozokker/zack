//! One table: every kind of record, every way out of the server, and every reason why somebody else
//! may no longer read it. What is asked is the same everywhere: does a word of the record, or of a
//! text that rests on it, still reach Bob?
use super::*;
use std::collections::BTreeSet;
use zack_proto::{Kind, OPERATIONS, dto::REPLICA_KINDS};

/// Why a record is out of reach.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fate {
    /// Everybody knew it, then it or what it belongs to became private.
    Private,
    /// It was taken away while it was private. What it belonged to was shared afterwards.
    Archived,
    /// Everybody knew it, then its creation was undone, and what it belonged to became private.
    Undone,
}
use Fate::{Archived, Private, Undone};

/// The kinds that can hold something private, and what can happen to each. A fact and a request
/// cannot be taken back, so they only go with their page or issue.
const HELD: [(&str, &[Fate]); 9] = [
    ("contact", &[Private, Archived, Undone]),
    ("company", &[Private, Archived, Undone]),
    ("deal", &[Private, Archived, Undone]),
    ("contact_note", &[Private, Archived, Undone]),
    ("issue", &[Private, Undone]),
    ("comment", &[Private, Archived, Undone]),
    ("page", &[Private, Undone]),
    ("fact", &[Private]),
    ("request", &[Private]),
];
/// The others have no text that one person can keep from another, or are shown by who takes part.
const SHARED: [&str; 17] = [
    "crm_settings",
    "crm_field",
    "crm_pipeline",
    "workspace_parts",
    "actor",
    "agent_session",
    "label",
    "project",
    "milestone",
    "cycle",
    "saved_view",
    "issue_relation",
    "pr_link",
    "proposal",
    "memory_edge",
    "key_collection",
    "connector",
];

/// Only for whoever they belong to and for admins, who may not read every issue behind them.
const OWN: [&str; 3] = ["time_entry", "time_project", "time_lock"];

struct Side {
    app: Device,
    agent: Device,
    cookie: String,
}
impl Side {
    async fn new(lab: &Lab, name: &str, role: &str) -> Self {
        let (_, email) = lab.human(name, role).await;
        let cookie = lab.sign_in(&email).await;
        Self {
            app: lab.connect(&cookie, "Zack for Mac", "zack-app").await,
            agent: lab.connect(&cookie, "Codex", "zack-cli").await,
            cookie,
        }
    }
    async fn save(&self, lab: &Lab, op: &str, input: Value) -> Value {
        let key = Id::new_v4().to_string();
        let res = self.app.op(lab, op, input.clone(), &key).await;
        assert_eq!(res.status, 200, "{op}: {} for {input}", res.body);
        res.json()
    }
}

/// One record and everything that was said about it.
struct Cell {
    kind: &'static str,
    fate: Fate,
    /// In the record itself.
    word: String,
    /// In every text that rests on the record.
    quote: String,
    /// The title of what the record belongs to, which Zack adds by itself.
    above: String,
    id: Id,
    /// The contact, issue or page that decides who may read it.
    root: (&'static str, Id),
    /// The event that made it.
    made: String,
    project: Id,
    /// A shared issue with a comment that quotes the record.
    board: Id,
    /// A shared issue that was finished on the strength of the record.
    ended: Id,
    /// Bob's page with a fact that rests on the record.
    page: Id,
    proposal: Option<String>,
    /// Bob's own writes, to be sent again.
    writes: Vec<(&'static str, Value, String)>,
    /// Large answers Bob's agent already has as files.
    files: Vec<String>,
    since: (String, String),
}

fn issue(id: Id, project: Id, title: &str, body: &str, scope: &str) -> Value {
    json!({"id":id,"mode":"commit","fields":{"title":title,"body":body,"project":project,"scope":scope}})
}
fn page(id: Id, rev: &str, title: &str, scope: &str) -> Value {
    json!({"id":id,"expected":rev,"slug":format!("p-{id}"),"title":title,"markdown":"Text","purpose":"knowledge","scope":scope})
}
fn contact(id: Id, project: Id, name: &str, scope: &str) -> Value {
    json!({"id":id,"expected":"0","project":project,"name":name,"scope":scope})
}
/// A write of the app. One of 1.0 is the only one that puts the next step on a contact.
async fn again(lab: &Lab, side: &Side, op: &str, input: &Value, key: &str) -> Res {
    let known = match input.get("next") {
        Some(_) => String::new(),
        None => zack_proto::knows(),
    };
    side.app
        .op_knowing(lab, op, input.clone(), key, &known)
        .await
}

impl Cell {
    async fn new(lab: &Lab, ada: &Side, bob: &Side, kind: &'static str, fate: Fate) -> Self {
        // Letters only, so that search finds it as one word.
        let tag: String = Id::new_v4()
            .simple()
            .to_string()
            .chars()
            .map(|c| char::from(b'a' + c.to_digit(16).unwrap() as u8))
            .collect();
        let (word, quote) = (format!("rec{tag}"), format!("say{tag}"));
        let above = format!("top{tag}");
        let (id, project, board, own) = (Id::new_v4(), Id::new_v4(), Id::new_v4(), Id::new_v4());
        let ended = Id::new_v4();
        let scope = if fate == Archived {
            "private"
        } else {
            "workspace"
        };
        ada.save(
            lab,
            "project.save",
            json!({"id":project,"expected":"0","name":"P","slug":format!("p-{project}"),
            "tier":"firma","health":"unknown","archived":false}),
        )
        .await;

        let parent = Id::new_v4();
        let root = match kind {
            "contact_note" => ("contact", parent),
            "comment" | "request" => ("issue", parent),
            "fact" => ("page", parent),
            kind => (kind, id),
        };
        if root.1 == parent {
            match root.0 {
                "contact" => {
                    let input = contact(parent, project, &above, scope);
                    ada.save(lab, "contact.save", input).await
                }
                "issue" => {
                    let input = issue(parent, project, &above, "", scope);
                    ada.save(lab, "issue.create", input).await
                }
                _ => {
                    let input = page(parent, "0", &above, scope);
                    ada.save(lab, "page.save", input).await
                }
            };
        }
        let (op, input) = match kind {
            "company" => (
                "company.save",
                json!({"id":id,"expected":"0","name":word,"scope":scope}),
            ),
            "deal" => (
                "deal.save",
                json!({"id":id,"expected":"0","name":word,"scope":scope}),
            ),
            "contact" => ("contact.save", contact(id, project, &word, scope)),
            "contact_note" => (
                "note.save",
                json!({"id":id,"expected":"0","contact":parent,"text":word}),
            ),
            "issue" => ("issue.create", issue(id, project, &word, "", scope)),
            "comment" => ("issue.comment", json!({"id":id,"issue":parent,"body":word})),
            "page" => ("page.save", page(id, "0", &word, scope)),
            "fact" => (
                "fact.record",
                json!({"id":id,"page":parent,"kind":"decision","text":word,
                "source_ref":format!("page:{parent}"),"valid_from":Utc::now()-TimeDelta::hours(1)}),
            ),
            "request" => (
                "request.ask",
                json!({"id":id,"to":bob.app.id("actor_id"),"issue":parent,"question":word,
                "deadline":Utc::now()+TimeDelta::hours(1)}),
            ),
            kind => panic!("say how to make a {kind}"),
        };
        let made = ada.save(lab, op, input).await["event_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let mut cell = Self {
            kind,
            fate,
            word,
            quote,
            above,
            id,
            root,
            made,
            project,
            board,
            ended,
            page: own,
            proposal: None,
            writes: vec![],
            files: vec![],
            since: Default::default(),
        };
        let proof = json!({"note":cell.quote,"source_ref":format!("{kind}:{id}")});
        let said = json!({"id":Id::new_v4(),"issue":board,"body":"Look","evidence":proof});
        let end = json!({"id":ended,"expected":"1","status":"done","evidence":proof});
        bob.save(lab, "page.save", page(own, "0", "Bob's", "workspace"))
            .await;
        if fate == Archived {
            ada.save(
                lab,
                "issue.create",
                issue(board, project, "Board", "", scope),
            )
            .await;
            ada.save(lab, "issue.comment", said).await;
            let input = issue(ended, project, "Ended", "", scope);
            ada.save(lab, "issue.create", input).await;
            ada.save(lab, "issue.transition", end).await;
            return cell;
        }
        bob.save(
            lab,
            "issue.create",
            issue(board, project, "Board", "", scope),
        )
        .await;
        // With these in it an answer is too large to be sent at once.
        for _ in 0..3 {
            let filler = "Nothing of interest here. ".repeat(140);
            let input = json!({"id":Id::new_v4(),"issue":board,"body":filler});
            bob.save(lab, "issue.comment", input).await;
        }
        cell.writes
            .push(("issue.comment", said, Id::new_v4().to_string()));
        let input = issue(ended, project, "Ended", "", scope);
        bob.save(lab, "issue.create", input).await;
        cell.writes
            .push(("issue.transition", end, Id::new_v4().to_string()));
        // Only what the graph knows can be the source of a fact or of an edge.
        if kind != "request" {
            let fact = json!({"id":Id::new_v4(),"page":own,"kind":"decision","text":cell.quote,
                "source_ref":format!("{kind}:{id}"),"valid_from":Utc::now()-TimeDelta::hours(1)});
            cell.writes
                .push(("fact.record", fact, Id::new_v4().to_string()));
            let mut text = page(own, "1", "Bob's", "workspace");
            text["evidence"] = proof.clone();
            cell.writes
                .push(("page.save", text, Id::new_v4().to_string()));
        }
        // The next step of somebody else's contact, as a program of 1.0 writes it.
        if kind == "issue" {
            let mut friend = contact(Id::new_v4(), project, "Friend", "workspace");
            friend["next"] = json!(id);
            cell.writes
                .push(("contact.save", friend, Id::new_v4().to_string()));
        }
        for (op, input, key) in &cell.writes {
            let res = again(lab, bob, op, input, key).await;
            assert_eq!(res.status, 200, "{kind} {op}: {}", res.body);
        }
        // Work for Bob waits until he agrees, and he sees what it rests on. Ada's agent has no part
        // in a request between the two, so it cannot quote one.
        if kind != "request" {
            let draft = json!({"id":Id::new_v4(),"mode":"commit","evidence":proof,
                "fields":{"title":"Maybe","project":project,"assignee":bob.app.id("actor_id")}});
            let key = Id::new_v4().to_string();
            let sent = ada.agent.op(lab, "issue.create", draft, &key).await;
            assert_eq!(sent.status, 202, "{kind} {fate:?}: {}", sent.body);
            cell.proposal = Some(sent.json()["data"]["id"].as_str().unwrap().to_owned());
        }

        for (op, input) in cell.large() {
            let args = json!({ "op": op, "input": input });
            let (answer, error) = bob.agent.tool(lab, "/mcp", "zack_read", args).await;
            assert!(!error, "{op}: {answer}");
            let file = answer["file"].as_str();
            cell.files
                .push(file.unwrap_or_else(|| panic!("{op}: small")).to_owned());
        }
        let known = bob.app.read(lab, "/api/v1/sync?since=0&limit=500").await;
        let known = known.is(200).json();
        let at = |name: &str| known[name].as_str().unwrap().to_owned();
        cell.since = (at("high_water"), at("epoch"));
        cell
    }
    fn large(&self) -> [(&'static str, Value); 2] {
        [
            ("issue.get", json!({"ref":format!("issue:{}", self.board)})),
            ("event.list", json!({"limit":100})),
        ]
    }

    /// What one operation is asked. A new read has to say here how it could tell something.
    fn asked(&self, op: &str) -> Vec<Value> {
        let own = format!("page:{}", self.page);
        let this = format!("{}:{}", self.kind, self.id);
        match op {
            "prime" => vec![json!({"since":"1"})],
            "search" => [&self.word, &self.quote]
                .map(|q| json!({ "query": q }))
                .to_vec(),
            "directory" | "project.list" | "inbox.list" | "proposal.list" | "request.list"
            | "issue.list" => vec![json!({})],
            "event.list" => vec![json!({"limit":100}), json!({ "subject": this })],
            "company.list" | "deal.list" => {
                vec![json!({}), json!({"id":self.id}), json!({"archived":true})]
            }
            "note.list" => vec![
                json!({"contact":self.root.1}),
                json!({"company":self.id}),
                json!({"deal":self.id}),
                json!({"id":self.id}),
            ],
            "crm.setup" => vec![json!({})],
            "contact.list" => vec![
                json!({"project":self.project}),
                json!({"project":self.project,"archived":true}),
                json!({"id":self.id}),
                json!({"id":self.root.1}),
            ],
            "time.list" => vec![
                json!({"project":self.project}),
                json!({"issue":self.id}),
                json!({"issue":self.root.1}),
            ],
            "issue.get" => vec![
                json!({"ref":format!("issue:{}", self.board)}),
                json!({"ref":format!("issue:{}", self.id)}),
                json!({"ref":format!("issue:{}", self.root.1)}),
                json!({"ref":format!("issue:{}", self.ended)}),
            ],
            "saved.list" => vec![json!({"query":self.word})],
            "saved.get" => vec![json!({"id":self.id})],
            "talk.read" => [self.board, self.id, self.root.1, self.ended]
                .map(|i| json!({ "issue": i }))
                .to_vec(),
            "page.get" => vec![
                json!({ "ref": own }),
                json!({"ref":format!("page:{}", self.id)}),
                json!({"ref":format!("page:{}", self.root.1)}),
            ],
            "page.history" => [self.page, self.id].map(|p| json!({ "page": p })).to_vec(),
            "fact.list" => [self.page, self.root.1]
                .map(|p| json!({"page":p,"history":true}))
                .to_vec(),
            // These know no text of a record: the operations, keys and connectors. Waiting answers
            // with the signals that sync has. Tools and files belong to other services.
            "ops" | "request.wait" | "key.list" | "key.get" | "connector.list" | "tool.find"
            | "file.find" | "file.read" => vec![],
            op => panic!("say what {op} could tell about a record"),
        }
    }
    /// Everything the server tells this side, by the way it took.
    async fn ways_out(&self, lab: &Lab, side: &Side) -> Vec<(String, String)> {
        let mut out = vec![];
        for op in OPERATIONS.iter().filter(|op| op.kind == Kind::Read) {
            for (n, input) in self.asked(op.name).into_iter().enumerate() {
                let key = Id::new_v4().to_string();
                let res = side.app.op(lab, op.name, input, &key).await;
                assert!(!res.status.is_server_error(), "{}: {}", op.name, res.body);
                out.push((format!("{} {n}", op.name), res.body));
            }
        }
        let mut paths = vec![
            "/".to_owned(),
            format!("/issues/{}", self.board),
            format!("/issues/{}", self.id),
            format!("/issues/{}", self.root.1),
            format!("/issues/{}", self.ended),
            format!("/wiki/p-{}", self.page),
            format!("/wiki/p-{}", self.id),
            format!("/wiki/p-{}", self.root.1),
            format!("/approve/{}", self.id),
        ];
        paths.extend(self.proposal.iter().map(|p| format!("/approve/{p}")));
        for path in paths {
            let res = lab.get(&path, &side.cookie).await;
            assert!(!res.status.is_server_error(), "{path}: {}", res.body);
            out.push((format!("web {path}"), res.body));
        }
        let (seq, epoch) = &self.since;
        for path in [
            "/api/v1/sync?since=0&limit=500".to_owned(),
            format!("/api/v1/sync?since={seq}&epoch={epoch}&limit=500"),
        ] {
            out.push((format!("sync {path}"), side.app.read(lab, &path).await.body));
        }
        for (op, input) in self.large() {
            let args = json!({ "op": op, "input": input });
            let (answer, _) = side.agent.tool_full(lab, "/mcp", "zack_read", args).await;
            out.push((format!("mcp {op}"), answer.to_string()));
        }
        for (file, (op, _)) in self.files.iter().zip(self.large()) {
            let params = json!({ "uri": format!("{file}?limit=262144") });
            let read = side.agent.rpc(lab, "/mcp", "resources/read", params).await;
            out.push((format!("file of {op}"), read.to_string()));
        }
        for (op, input, key) in &self.writes {
            let res = again(lab, side, op, input, key).await;
            assert!(!res.status.is_server_error(), "replay {op}: {}", res.body);
            out.push((format!("replay {op}"), res.body));
        }
        out
    }

    async fn happens(&self, lab: &Lab, ada: &Side) {
        let archive = |op, rev: &str| (op, json!({"id":self.id,"expected":rev,"archived":true}));
        match (self.fate, self.kind) {
            (Private, _) => {}
            (Archived, "company" | "deal") => {
                let (op, input) = archive(
                    if self.kind == "company" {
                        "company.save"
                    } else {
                        "deal.save"
                    },
                    "1",
                );
                ada.save(lab, op, input).await;
            }
            (Archived, "contact") => {
                let (op, input) = archive("contact.save", "1");
                ada.save(lab, op, input).await;
            }
            (Archived, "contact_note") => {
                let (op, input) = archive("note.save", "1");
                ada.save(lab, op, input).await;
            }
            // Nothing else can be taken away but by undoing it.
            _ => {
                let input = json!({ "event_id": self.made });
                ada.save(lab, "event.undo", input).await;
            }
        }
        let (kind, id) = self.root;
        let scope = if self.fate == Archived {
            "workspace"
        } else {
            "private"
        };
        if self.fate == Archived {
            for shared in [self.board, self.ended] {
                let rev = self.rev(lab, "issues", shared).await;
                let input = json!({"id":shared,"expected":rev,"patch":{"scope":scope}});
                ada.save(lab, "issue.update", input).await;
            }
        }
        let gone = self.fate == Undone && id == self.id;
        match kind {
            "company" | "deal" => {
                let (table, op) = if kind == "company" {
                    ("companies", "company.save")
                } else {
                    ("deals", "deal.save")
                };
                let rev = self.rev(lab, table, id).await;
                ada.save(lab, op, json!({"id":id,"expected":rev,"scope":scope}))
                    .await;
            }
            "contact" => {
                let rev = self.rev(lab, "contacts", id).await;
                let input = json!({"id":id,"expected":rev,"scope":scope});
                ada.save(lab, "contact.save", input).await;
            }
            "issue" if !gone => {
                let rev = self.rev(lab, "issues", id).await;
                let input = json!({"id":id,"expected":rev,"patch":{"scope":scope}});
                ada.save(lab, "issue.update", input).await;
            }
            "page" if !gone => {
                let title = if id == self.id {
                    &self.word
                } else {
                    &self.above
                };
                ada.save(lab, "page.save", page(id, "1", title, scope))
                    .await;
            }
            _ => assert!(gone),
        }
    }
    async fn rev(&self, lab: &Lab, table: &str, id: Id) -> String {
        let sql = format!("SELECT rev::text FROM {table} WHERE id=$1");
        sqlx::query_scalar(&sql)
            .bind(id)
            .fetch_one(&lab.pool)
            .await
            .unwrap()
    }
    /// A record that everybody knew and that only went away keeps its history for all of them, and an
    /// archived contact stays in its project with a flag. Nothing that rests on it is shown.
    fn may_tell(&self, way: &str, word: &str) -> bool {
        let history = ["event.list", "mcp event.list", "file of event.list", "sync"];
        match (self.fate, self.kind) {
            (Undone, "issue" | "page") => history.iter().any(|w| way.starts_with(w)),
            (Archived, "contact" | "company" | "deal") => *word == self.word,
            _ => false,
        }
    }
}

#[test]
fn every_kind_is_in_the_table() {
    let held = HELD.iter().map(|h| h.0);
    let listed: BTreeSet<&str> = held.chain(SHARED).chain(OWN).collect();
    let known: BTreeSet<&str> = REPLICA_KINDS.split_whitespace().collect();
    assert_eq!(
        listed, known,
        "say in HELD, SHARED or OWN whether the new kind can hold something private"
    );
}

#[tokio::test]
async fn no_way_out_tells_what_is_hidden() {
    let lab = Lab::new().await;
    let ada = Side::new(&lab, "ada", "owner").await;
    let bob = Side::new(&lab, "bob", "member").await;
    let mut leaks = vec![];
    for (kind, fates) in HELD {
        for fate in fates {
            let cell = Cell::new(&lab, &ada, &bob, kind, *fate).await;
            if *fate != Archived {
                // Each of these ways does tell, as long as nothing is hidden.
                let before = cell.ways_out(&lab, &bob).await;
                let mut told = vec![
                    "issue.get 0",
                    "issue.get 3",
                    "web /issues/",
                    "event.list 0",
                    "sync /api/v1/sync?since=0",
                    "mcp issue.get",
                    "mcp event.list",
                    "file of issue.get",
                    "file of event.list",
                    "replay issue.comment",
                ];
                if cell.proposal.is_some() {
                    told.extend(["proposal.list", "web /approve/"]);
                }
                if cell.writes.iter().any(|w| w.0 == "fact.record") {
                    told.extend([
                        "fact.list 0",
                        "page.history 0",
                        "search 1",
                        "web /wiki/",
                        "replay fact.record",
                    ]);
                }
                // Bob was asked. His agent has no part in that, so it does not hear of it even now.
                if kind == "request" {
                    let agents = |way: &str| way.starts_with("mcp") || way.starts_with("file");
                    told.retain(|way| !agents(way));
                    for (way, body) in before.iter().filter(|w| agents(&w.0)) {
                        assert!(!body.contains(&cell.quote), "{way}: {body}");
                    }
                }
                for way in told {
                    let tells = |(w, body): &(String, String)| {
                        w.starts_with(way) && body.contains(&cell.quote)
                    };
                    assert!(before.iter().any(tells), "{kind} {fate:?}: {way}");
                }
                // A proof shows the text it cites beside whoever cites it.
                for way in [
                    "issue.get 3".to_owned(),
                    format!("web /issues/{}", cell.ended),
                ] {
                    let tells = |(w, body): &(String, String)| {
                        *w == way && body.contains(&cell.quote) && body.contains(&cell.word)
                    };
                    assert!(before.iter().any(tells), "{kind} {fate:?}: {way}");
                }
                // Search finds each record by its own word, including a note.
                let own: &[_] = match kind {
                    "request" => &["request.list 0", "inbox.list 0", "web /approve/"],
                    _ => &["search 0"],
                };
                for way in own {
                    let tells = |(w, body): &(String, String)| {
                        w.starts_with(way) && body.contains(&cell.word)
                    };
                    assert!(before.iter().any(tells), "{kind} {fate:?}: {way}");
                }
            }
            cell.happens(&lab, &ada).await;
            let mut after = cell.ways_out(&lab, &bob).await;
            let undo = json!({ "event_id": cell.made });
            for (name, side) in [("undo", &bob.app), ("undo by the agent", &bob.agent)] {
                let key = Id::new_v4().to_string();
                let res = side.op(&lab, "event.undo", undo.clone(), &key).await;
                assert!((400..500).contains(&res.status.as_u16()), "{}", res.body);
                after.push((name.into(), res.body));
            }
            let (id, above) = (cell.id.to_string(), cell.root.1.to_string());
            for (way, body) in &after {
                for word in [&cell.word, &cell.quote] {
                    if body.contains(word.as_str()) && !cell.may_tell(way, word) {
                        let which = if *word == cell.word {
                            "record"
                        } else {
                            "quote"
                        };
                        leaks.push(format!("{kind} {fate:?}: {way} tells the {which}"));
                    }
                }
                // A page names the address it was asked for. A request stays with whoever was asked, as
                // a card that says no more than that something private is behind it.
                let by_id = !way.starts_with("web");
                if *fate == Private && by_id && body.contains(&id) && kind != "request" {
                    leaks.push(format!("{kind} {fate:?}: {way} names the record"));
                }
                // What it belongs to is hidden as well, unless that was shared in the end.
                if *fate != Archived && above != id {
                    if by_id && body.contains(&above) {
                        leaks.push(format!("{kind} {fate:?}: {way} names what it belongs to"));
                    }
                    if body.contains(&cell.above) {
                        leaks.push(format!("{kind} {fate:?}: {way} tells what it belongs to"));
                    }
                }
            }
            // It is hidden, not lost: whose it is still reads what rests on it.
            if *fate == Private {
                let input = json!({"ref":format!("issue:{}", cell.board)});
                let mine = ada.save(&lab, "issue.get", input).await.to_string();
                assert!(mine.contains(&cell.quote), "{kind}");
            }
        }
    }
    assert!(leaks.is_empty(), "\n{}", leaks.join("\n"));
}

/// Everything that shows a finished issue to this side.
async fn of_issue(lab: &Lab, side: &Side, id: Id) -> Vec<(&'static str, String)> {
    let input = json!({"ref":format!("issue:{id}")});
    let key = Id::new_v4().to_string();
    let args = json!({"op":"issue.get","input":input});
    let (told, _) = side.agent.tool_full(lab, "/mcp", "zack_read", args).await;
    let mut out = vec![("their agent", told.to_string())];
    for (way, device) in [("app", &side.app), ("agent, REST", &side.agent)] {
        let res = device.op(lab, "issue.get", input.clone(), &key).await;
        out.push((way, res.is(200).body));
    }
    for (way, path) in [
        ("page", format!("/issues/{id}")),
        ("list", "/find?show=closed".to_owned()),
    ] {
        out.push((way, lab.get(&path, &side.cookie).await.is(200).body));
    }
    out
}

/// A name can mean one page for one reader and another for the next, and a question that hangs on no
/// issue is only for those who take part in it. A proof that cites them says to each reader no more
/// than the source itself would.
#[tokio::test]
async fn a_proof_tells_each_reader_what_its_source_tells_them() {
    let lab = Lab::new().await;
    let ada = Side::new(&lab, "ada", "owner").await;
    let bob = Side::new(&lab, "bob", "member").await;
    let cara = Side::new(&lab, "cara", "member").await;
    let project = Id::new_v4();
    let input = json!({"id":project,"expected":"0","name":"P","slug":"p","tier":"firma","health":"unknown","archived":false});
    ada.save(&lab, "project.save", input).await;
    let named = |title: &str, scope: &str| {
        let mut page = page(Id::new_v4(), "0", title, scope);
        page["slug"] = json!("roadmap");
        page
    };
    bob.save(&lab, "page.save", named("Bobs own plans", "private"))
        .await;
    let shared = ada.save(&lab, "page.save", named("Plans for all", "workspace"));
    let shared = shared.await;

    // Ada's agent finishes on the strength of the shared page.
    let ended = Id::new_v4();
    let mut task = issue(ended, project, "Announce it", "", "workspace");
    task["fields"]["assignee"] = json!(ada.agent.id("actor_id"));
    ada.save(&lab, "issue.create", task).await;
    let proof = json!({"note":"As planned there","source_ref":"wiki:roadmap"});
    let done = json!({"id":ended,"expected":"1","status":"done","evidence":proof});
    let key = Id::new_v4().to_string();
    let res = ada.agent.op(&lab, "issue.transition", done, &key).await;
    res.is(200);
    for side in [&ada, &cara] {
        for (way, body) in of_issue(&lab, side, ended).await {
            let told = body.contains("Plans for all") && body.contains("As planned there");
            assert!(told || way == "list", "{way}: {body}");
            assert!(!body.contains("Bobs own plans"), "{way}: {body}");
        }
    }
    let undo = json!({ "event_id": shared["event_id"] });
    ada.save(&lab, "event.undo", undo).await;
    for side in [&ada, &cara] {
        for (way, body) in of_issue(&lab, side, ended).await {
            for word in ["Bobs own plans", "Plans for all", "As planned there"] {
                assert!(!body.contains(word), "{way} tells {word}: {body}");
            }
        }
    }

    // The agent asks its person something that is on no issue.
    let asked = Id::new_v4();
    let input = json!({"id":asked,"to":ada.app.id("actor_id"),"question":"Cut the payroll?",
        "deadline":Utc::now()+TimeDelta::hours(1)});
    let key = Id::new_v4().to_string();
    let res = ada.agent.op(&lab, "request.ask", input, &key).await;
    res.is(200);
    let proof = json!({"note":"She agreed","source_ref":format!("request:{asked}"),"quote":"Cut the payroll?"});
    // On a shared issue it proves the work to those who take part, and nobody else hears of it.
    let open = Id::new_v4();
    let mut task = issue(open, project, "Shared", "", "workspace");
    task["fields"]["assignee"] = json!(ada.agent.id("actor_id"));
    ada.save(&lab, "issue.create", task).await;
    let done = |id: Id| json!({"id":id,"expected":"1","status":"done","evidence":proof});
    let key = Id::new_v4().to_string();
    let res = ada
        .agent
        .op(&lab, "issue.transition", done(open), &key)
        .await;
    res.is(200);
    // Sharing an issue of her own does not share the question either.
    let own = Id::new_v4();
    let input = issue(own, project, "For later", "", "private");
    ada.save(&lab, "issue.create", input).await;
    ada.save(&lab, "issue.transition", done(own)).await;
    let share = json!({"id":own,"expected":"2","patch":{"scope":"workspace"}});
    ada.save(&lab, "issue.update", share).await;
    for ended in [open, own] {
        for (way, body) in of_issue(&lab, &ada, ended).await {
            let told = body.contains("Cut the payroll?") && body.contains("She agreed");
            assert!(told || way == "list", "{way}: {body}");
        }
        for side in [&bob, &cara] {
            for (way, body) in of_issue(&lab, side, ended).await {
                for word in ["Cut the payroll?", "She agreed", &asked.to_string()] {
                    assert!(!body.contains(word), "{way} tells {word}: {body}");
                }
            }
        }
    }
}

/// The lists and the whole copy that the app keeps.
async fn of_lists(lab: &Lab, side: &Side) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    for op in ["event.list", "proposal.list", "request.list", "inbox.list"] {
        for device in [&side.app, &side.agent] {
            let key = Id::new_v4().to_string();
            out.push((op, device.op(lab, op, json!({}), &key).await.is(200).body));
        }
    }
    let all = side.app.read(lab, "/api/v1/sync?since=0&limit=500").await;
    out.push(("sync", all.is(200).body));
    out
}

/// A private page can hold a name that later becomes the name of a shared one. A proof keeps saying
/// which page it meant.
#[tokio::test]
async fn a_name_goes_on_meaning_the_page_it_meant() {
    let lab = Lab::new().await;
    let ada = Side::new(&lab, "ada", "owner").await;
    let noor = Side::new(&lab, "noor", "member").await;
    let project = Id::new_v4();
    let input = json!({"id":project,"expected":"0","name":"P","slug":"p","tier":"firma","health":"unknown","archived":false});
    ada.save(&lab, "project.save", input).await;
    let secret = "Two people have to go";
    let twin = |title: &str, scope: &str| {
        let mut page = page(Id::new_v4(), "0", title, scope);
        page["slug"] = json!("rev-twin");
        page["markdown"] = json!(secret);
        page
    };
    let hers = twin("Noors own review", "private");
    noor.save(&lab, "page.save", hers.clone()).await;
    let (friend, note, fact) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    noor.save(
        &lab,
        "contact.save",
        contact(friend, project, secret, "private"),
    )
    .await;
    let input = json!({"id":note,"expected":"0","contact":friend,"text":secret});
    noor.save(&lab, "note.save", input).await;
    let input = json!({"id":fact,"page":hers["id"],"kind":"decision","text":secret,"source_ref":"wiki:rev-twin",
        "valid_from":Utc::now()-TimeDelta::hours(1)});
    noor.save(&lab, "fact.record", input).await;

    // On issues of her own she cites all of it, then she shares them.
    let page_ref = format!("page:{}", hers["id"].as_str().unwrap());
    let mut shared = vec![];
    for (source, stored) in [
        ("wiki:rev-twin".to_owned(), page_ref.clone()),
        (page_ref.clone(), page_ref.clone()),
        (format!("contact:{friend}"), format!("contact:{friend}")),
        (
            format!("contact_note:{note}"),
            format!("contact_note:{note}"),
        ),
        (format!("fact:{fact}"), format!("fact:{fact}")),
    ] {
        let own = Id::new_v4();
        let mut proof = json!({"note":"Said in the review","source_ref":source});
        // A contact is cited as a whole.
        if !source.starts_with("contact:") {
            proof["quote"] = json!(secret);
        }
        noor.save(
            &lab,
            "issue.create",
            issue(own, project, "Tell them", "", "private"),
        )
        .await;
        let said = json!({"id":Id::new_v4(),"issue":own,"body":"Look","evidence":proof});
        noor.save(&lab, "issue.comment", said).await;
        let done = json!({"id":own,"expected":"1","status":"done","evidence":proof});
        noor.save(&lab, "issue.transition", done).await;
        let kept: Vec<String> = sqlx::query_scalar(
            "SELECT evidence->>'source_ref' FROM issues WHERE id=$1
             UNION ALL SELECT evidence->>'source_ref' FROM comments WHERE issue_id=$1",
        )
        .bind(own)
        .fetch_all(&lab.pool)
        .await
        .unwrap();
        assert_eq!(kept, [stored.clone(), stored], "{source}");
        let share = json!({"id":own,"expected":"2","patch":{"scope":"workspace"}});
        noor.save(&lab, "issue.update", share).await;
        shared.push(own);
    }
    // As a proof was kept before: by the name it was given.
    let old = shared[0];
    for sql in [
        "UPDATE issues SET evidence=jsonb_set(evidence,'{source_ref}','\"wiki:rev-twin\"') WHERE id=$1",
        "UPDATE comments SET evidence=jsonb_set(evidence,'{source_ref}','\"wiki:rev-twin\"') WHERE issue_id=$1",
    ] {
        sqlx::query(sql).bind(old).execute(&lab.pool).await.unwrap();
    }
    for with_twin in [false, true] {
        if with_twin {
            let mut ours = twin("Review for all", "workspace");
            ours["markdown"] = json!("Nothing to see");
            ada.save(&lab, "page.save", ours).await;
        }
        let mut seen = of_lists(&lab, &ada).await;
        for own in &shared {
            seen.extend(of_issue(&lab, &ada, *own).await);
        }
        for (way, body) in seen {
            for word in [secret, "Said in the review", "Noors own review", &page_ref] {
                assert!(!body.contains(word), "{way} tells {word}: {body}");
            }
        }
        // She reads her own proofs as before. Only of the old one nobody can tell what it meant.
        for own in &shared[1..] {
            for (way, body) in of_issue(&lab, &noor, *own).await {
                let told = body.contains("Said in the review");
                assert!(told || way != "app", "{way}: {body}");
            }
        }
    }
}

/// An issue that everybody reads does not open the questions on it. Who took part reads them, and
/// what somebody writes on the issue is for everybody.
#[tokio::test]
async fn a_request_on_an_issue_stays_between_those_who_take_part() {
    let lab = Lab::new().await;
    let ada = Side::new(&lab, "ada", "owner").await;
    let bob = Side::new(&lab, "bob", "member").await;
    let project = Id::new_v4();
    let area = |rev: &str, name: &str| json!({"id":project,"expected":rev,"name":name,"slug":"p","tier":"firma","health":"unknown","archived":false});
    ada.save(&lab, "project.save", area("0", "P")).await;
    let task = Id::new_v4();
    let mut input = issue(task, project, "Plan the year", "", "workspace");
    input["fields"]["assignee"] = json!(ada.agent.id("actor_id"));
    ada.save(&lab, "issue.create", input).await;
    let does = async |op: &str, input: Value| {
        let key = Id::new_v4().to_string();
        ada.agent.op(&lab, op, input, &key).await
    };
    let asked = Id::new_v4();
    let ask = json!({"id":asked,"to":ada.app.id("actor_id"),"issue":task,"question":"Close the Berlin office?",
        "deadline":Utc::now()+TimeDelta::hours(1)});
    does("request.ask", ask).await.is(200);
    let answer =
        json!({"id":asked,"expected":"1","reply":{"type":"answer","text":"Yes, in March"}});
    ada.save(&lab, "request.answer", answer).await;

    let proof = json!({"note":"She agreed to Berlin","source_ref":format!("request:{asked}")});
    let said = json!({"id":Id::new_v4(),"issue":task,"body":"We move in spring","evidence":proof});
    does("issue.comment", said).await.is(200);
    let mut change = area("1", "Q");
    change["evidence"] = proof.clone();
    // With the approval of its person required, the change waits for her.
    let policy = async |policy: &str| {
        sqlx::query("UPDATE actors SET policy=$2::jsonb WHERE id=$1")
            .bind(ada.agent.id("actor_id"))
            .bind(policy)
            .execute(&lab.pool)
            .await
            .unwrap();
    };
    policy(r#"{"commit":false}"#).await;
    let card = does("project.save", change).await;
    policy("{}").await;
    let card = card.is(202).json()["data"]["id"].clone();
    let done = json!({"id":task,"expected":"1","status":"done","evidence":proof});
    does("issue.transition", done).await.is(200);

    let words = [
        "Close the Berlin office?",
        "Yes, in March",
        "She agreed to Berlin",
        &asked.to_string(),
    ];
    for (side, takes_part) in [(&ada, true), (&bob, false)] {
        let mut seen = of_issue(&lab, side, task).await;
        for (way, body) in &seen {
            let told = body.contains("We move in spring");
            assert!(told || matches!(*way, "list"), "{way}: {body}");
        }
        seen.extend(of_lists(&lab, side).await);
        for id in [asked.to_string(), card.as_str().unwrap().to_owned()] {
            let page = lab.get(&format!("/approve/{id}"), &side.cookie).await;
            seen.push(("approve", page.body));
        }
        for word in words {
            let mut told = seen.iter().filter(|(_, body)| body.contains(word));
            if takes_part {
                assert!(told.next().is_some(), "{word}");
            } else if let Some((way, body)) = told.next() {
                panic!("{way} tells {word}: {body}");
            }
        }
    }
}

/// Bob is an admin, so he reads everybody's hours. That Ada worked is no secret from him, on what is
/// one: neither the issue nor her note reaches him, whichever way he asks.
#[tokio::test]
async fn time_does_not_tell_what_somebody_worked_on_in_private() {
    let lab = Lab::new().await;
    let ada = Side::new(&lab, "ada", "owner").await;
    let bob = Side::new(&lab, "bob", "admin").await;
    let cara = Side::new(&lab, "cara", "member").await;
    let (project, task, entry) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    let input = json!({"id":project,"expected":"0","name":"P","slug":"p","tier":"firma","health":"unknown","archived":false});
    ada.save(&lab, "project.save", input).await;
    let input = issue(task, project, "secrettitle", "", "workspace");
    ada.save(&lab, "issue.create", input).await;
    let at = |minutes: i64| json!(Utc::now() - TimeDelta::minutes(minutes));
    // Enough of it that a tool answers with a file.
    let note = format!("secretnote {}", "and more ".repeat(400));
    let worked = json!({"entry":{"id":entry,"expected":"0","issue":task,"note":note,"start":at(60),"end":at(30)}});
    let made = ada.save(&lab, "time.save", worked).await;
    for n in 0..3 {
        let more = json!({"entry":{"id":Id::new_v4(),"expected":"0","issue":task,"note":note,"start":at(90+n),"end":at(70)}});
        ada.save(&lab, "time.save", more).await;
    }

    let ways = async |side: &Side, file: Option<&str>| {
        let mut out = vec![];
        for (op, input) in [
            ("time.list", json!({"team":true})),
            ("time.list", json!({"person":ada.app.id("actor_id")})),
            ("time.list", json!({"project":project})),
            ("time.list", json!({"team":true,"issue":task})),
            ("event.list", json!({"limit":100})),
            (
                "event.list",
                json!({"subject":format!("time_entry:{entry}")}),
            ),
            ("project.list", json!({})),
        ] {
            let key = Id::new_v4().to_string();
            let res = side.app.op(&lab, op, input.clone(), &key).await;
            assert!(!res.status.is_server_error(), "{op}: {}", res.body);
            out.push((format!("{op} {input}"), res.body));
            let args = json!({ "op": op, "input": input });
            let (told, _) = side.app.tool_full(&lab, "/mcp", "zack_read", args).await;
            out.push((format!("mcp {op} {input}"), told.to_string()));
        }
        let all = "/api/v1/sync?since=0&limit=500";
        out.push(("sync".into(), side.app.read(&lab, all).await.body));
        if let Some(file) = file {
            let params = json!({ "uri": format!("{file}?limit=262144") });
            let read = side.app.rpc(&lab, "/mcp", "resources/read", params).await;
            out.push(("file".into(), read.to_string()));
        }
        out
    };
    // As long as the issue is shared, an admin reads it all and a member nothing of the hours.
    let args = json!({"op":"time.list","input":{"team":true}});
    let (answer, _) = bob.app.tool(&lab, "/mcp", "zack_read", args).await;
    let file = answer["file"].as_str().expect("a large answer").to_owned();
    let told = ways(&bob, Some(&file)).await;
    for way in ["time.list {\"team", "mcp time.list {\"team", "sync", "file"] {
        let tells =
            |(w, body): &(String, String)| w.starts_with(way) && body.contains("secretnote");
        assert!(told.iter().any(tells), "{way}");
    }
    for (way, body) in ways(&cara, None).await {
        let hours = body.contains("secretnote") || body.contains(&entry.to_string());
        assert!(!hours || way.contains("subject"), "{way}: {body}");
        assert!(!body.contains("secretnote"), "{way}: {body}");
    }

    let input = json!({"id":task,"expected":"1","patch":{"scope":"private"}});
    ada.save(&lab, "issue.update", input).await;
    let hidden = ways(&bob, Some(&file)).await;
    for (way, body) in &hidden {
        for word in ["secretnote", "secrettitle"] {
            assert!(!body.contains(word), "{way} tells {word}: {body}");
        }
        let asked = way.contains("\"issue\"");
        assert!(
            asked || !body.contains(&task.to_string()),
            "{way} names the issue: {body}"
        );
    }
    // The hours still count for him, and she reads everything.
    let (_, team) = &hidden[0];
    assert!(team.contains(&entry.to_string()), "{team}");
    let mine = ada.save(&lab, "time.list", json!({})).await.to_string();
    assert!(mine.contains("secretnote") && mine.contains(&task.to_string()));
    // Undoing it is hers alone.
    let undo = json!({ "event_id": made["event_id"] });
    let key = Id::new_v4().to_string();
    let refused = bob.app.op(&lab, "event.undo", undo.clone(), &key).await;
    assert!(
        (400..500).contains(&refused.status.as_u16()),
        "{}",
        refused.body
    );
    assert!(!refused.body.contains("secret"));
    ada.save(&lab, "event.undo", undo).await;
}
