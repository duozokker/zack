//! What an agent may do that somebody connected like everybody else does: device code, consent
//! page, no grant from an operator.
use super::*;

struct Desk {
    lab: Lab,
    owner: Id,
    cookie: String,
    /// The owner's own installation.
    person: Device,
    agent: Device,
    project: Id,
}
fn key() -> String {
    format!("rights-{}", Id::new_v4())
}
impl Desk {
    async fn new() -> Self {
        let lab = Lab::new().await;
        let (owner, cookie) = lab.owner().await;
        let person = lab.connect(&cookie, "Zack for Mac", "zack-app").await;
        let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
        let desk = Self {
            lab,
            owner,
            cookie,
            person,
            agent,
            project: Id::new_v4(),
        };
        desk.ok(
            &desk.person,
            "project.save",
            project(desk.project, "0", "Checkout"),
        )
        .await;
        desk
    }
    async fn op(&self, who: &Device, name: &str, input: Value) -> Res {
        who.op(&self.lab, name, input, &key()).await
    }
    async fn ok(&self, who: &Device, name: &str, input: Value) -> Value {
        self.op(who, name, input).await.is(200).json()["data"].clone()
    }
    /// The card that a write turned into.
    async fn staged(&self, who: &Device, name: &str, input: Value) -> Value {
        self.op(who, name, input).await.is(202).json()["data"].clone()
    }
    async fn refused(&self, who: &Device, status: u16, name: &str, input: Value) -> Value {
        self.op(who, name, input).await.is(status).json()["error"].clone()
    }
    async fn issue(&self, who: &Device, title: &str) -> Value {
        let fields = json!({ "title": title, "project": self.project });
        let input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": fields });
        self.ok(who, "issue.create", input).await["value"].clone()
    }
    async fn assign(&self, who: &Device, issue: &Value, to: Id) -> Value {
        let input =
            json!({ "id": issue["id"], "expected": issue["rev"], "patch": { "assignee": to } });
        self.ok(who, "issue.update", input).await["value"].clone()
    }
}
fn project(id: Id, expected: &str, name: &str) -> Value {
    json!({ "id": id, "expected": expected, "name": name, "slug": name.to_lowercase(), "tier": "firma",
        "health": "unknown", "archived": false })
}
fn moved(issue: &Value, status: &str, evidence: Option<Value>) -> Value {
    let mut input = json!({ "id": issue["id"], "expected": issue["rev"], "status": status });
    if let Some(evidence) = evidence {
        input["evidence"] = evidence;
    }
    input
}
fn cites(source: &Value) -> Value {
    json!({ "note": "Seen while working", "source_ref": format!("issue:{}", source["id"].as_str().unwrap()) })
}

#[tokio::test]
async fn a_connected_agent_does_its_own_work() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;

    // It finishes what is assigned to it, with a proof.
    let task = desk.assign(&desk.person, &task, agent.id("actor_id")).await;
    let done = desk
        .ok(
            agent,
            "issue.transition",
            moved(&task, "done", Some(cites(&source))),
        )
        .await;
    assert_eq!(done["status"], "done");
    // It creates issues, not drafts that vanish after a week.
    let found = desk.issue(agent, "Found a bug while working").await;
    assert_eq!(found["creator"], agent.id("actor_id").to_string());
}

impl Desk {
    /// Another member of the workspace, with an agent of their own.
    async fn colleague(&self) -> (Id, String, Device, Device) {
        let (id, email) = self.lab.human("noor", "member").await;
        let cookie = self.lab.sign_in(&email).await;
        let person = self.lab.connect(&cookie, "Zack for Mac", "zack-app").await;
        let agent = self.lab.connect(&cookie, "Codex", "zack-cli").await;
        (id, cookie, person, agent)
    }
    async fn status(&self, issue: &Value) -> String {
        sqlx::query_scalar("SELECT status FROM issues WHERE id=$1::uuid")
            .bind(issue["id"].as_str().unwrap())
            .fetch_one(&self.lab.pool)
            .await
            .unwrap()
    }
    /// The newest event of an operation on an issue, and who did it.
    async fn event(&self, issue: &Value, op: &str) -> (Id, Id, Id) {
        sqlx::query_as(
            "SELECT id,actor_id,connection_id FROM audit_events WHERE $1=ANY(subjects) AND op=$2
             ORDER BY sync_seq DESC LIMIT 1",
        )
        .bind(format!("issue:{}", issue["id"].as_str().unwrap()))
        .bind(op)
        .fetch_one(&self.lab.pool)
        .await
        .unwrap()
    }
    async fn undo(&self, who: &Device, event: Id) -> Res {
        self.op(who, "event.undo", json!({ "event_id": event }))
            .await
    }
    async fn decide(&self, who: &Device, card: &Value, decision: &str) -> Res {
        let input = json!({ "id": card["id"], "expected": card["rev"], "decision": decision });
        self.op(who, "proposal.resolve", input).await
    }
    async fn comment(&self, who: &Device, issue: &Value, text: &str) -> Value {
        let id = Id::new_v4();
        let input = json!({ "id": id, "issue": issue["id"], "body": text });
        self.ok(who, "issue.comment", input).await;
        json!({ "note": text, "source_ref": format!("comment:{id}") })
    }
    async fn proof(&self, issue: &Value) -> Value {
        let input = json!({ "ref": format!("issue:{}", issue["id"].as_str().unwrap()) });
        self.ok(&self.person, "issue.get", input).await["proof"].clone()
    }
    async fn page(&self, issue: &Value) -> String {
        let path = format!("/issues/{}", issue["id"].as_str().unwrap());
        self.lab.get(&path, &self.cookie).await.is(200).body
    }
    /// Uses the switch on the page of this person.
    async fn switch(&self, cookie: &str, agent: Id, action: &str) -> Res {
        let csrf = self.lab.get("/agents", cookie).await.is(200).hidden("csrf");
        let agent = agent.to_string();
        let fields = [
            ("csrf", csrf.as_str()),
            ("agent", &agent),
            ("action", action),
        ];
        self.lab.submit("/agents", cookie, &fields).await
    }
}

#[tokio::test]
async fn a_person_can_take_back_what_an_agent_did_alone() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    desk.ok(
        agent,
        "issue.transition",
        moved(&task, "done", Some(cites(&source))),
    )
    .await;
    let (event, by, connection) = desk.event(&task, "issue.transition").await;
    assert_eq!((by, connection), (me, agent.id("connection_id")));
    desk.undo(&desk.person, event).await.is(200);
    assert_eq!(desk.status(&task).await, "triage");

    let found = desk.issue(agent, "Found a bug while working").await;
    let (event, by, _) = desk.event(&found, "issue.create").await;
    assert_eq!(by, me);
    desk.undo(&desk.person, event).await.is(200);
    let input = json!({ "ref": format!("issue:{}", found["id"].as_str().unwrap()) });
    desk.refused(&desk.person, 404, "issue.get", input).await;
}

#[tokio::test]
async fn an_agent_finishes_only_what_is_its_own() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;
    let done = |issue: &Value| moved(issue, "done", Some(cites(&source)));
    // Nobody gave it this one.
    let error = desk
        .refused(agent, 403, "issue.transition", done(&task))
        .await;
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("assigned to it")
            && error["next_step"]
                .as_str()
                .unwrap()
                .contains("Take the issue first"),
        "{error}"
    );
    // Another agent of the same person holds this one.
    let task = desk.assign(&desk.person, &task, me).await;
    let second = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    desk.refused(&second, 403, "issue.transition", done(&task))
        .await;

    // The issue is no proof of itself, and neither is no proof at all.
    for evidence in [None, Some(cites(&task))] {
        let error = desk
            .refused(
                agent,
                400,
                "issue.transition",
                moved(&task, "done", evidence),
            )
            .await;
        assert!(
            error["next_step"].as_str().unwrap().contains("comment"),
            "{error}"
        );
    }
    let number = json!({ "note": "Done", "source_ref": format!("Z-{}", task["number"]) });
    desk.refused(
        agent,
        400,
        "issue.transition",
        moved(&task, "done", Some(number.clone())),
    )
    .await;
    desk.refused(
        agent,
        400,
        "issue.transition",
        moved(&task, "in_review", Some(number)),
    )
    .await;

    // A colleague's issue becomes a question to them before the agent may finish it.
    let (noor, _, theirs, _) = desk.colleague().await;
    let other = desk.issue(&theirs, "Invoice layout").await;
    let other = desk.assign(&theirs, &other, noor).await;
    let mut take =
        json!({ "id": other["id"], "expected": other["rev"], "patch": { "assignee": me } });
    take["evidence"] = cites(&source);
    let card = desk.staged(agent, "issue.update", take).await;
    assert_eq!(card["recipient"], noor.to_string());
    desk.refused(agent, 403, "issue.transition", done(&other))
        .await;
    assert_eq!(desk.status(&other).await, "triage");
}

#[tokio::test]
async fn a_required_review_stays_with_a_person() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Refund flow").await;
    let task = desk.assign(&desk.person, &task, agent.id("actor_id")).await;
    // No operation sets this rule yet.
    desk.lab
        .exec(
            "UPDATE issues SET review_required=true WHERE workspace_id=$1 AND title='Refund flow'",
        )
        .await;
    desk.refused(agent, 400, "issue.transition", moved(&task, "done", None))
        .await;
    let handed = desk
        .ok(
            agent,
            "issue.transition",
            moved(&task, "done", Some(cites(&source))),
        )
        .await;
    assert_eq!(handed["status"], "in_review");
    assert_eq!(desk.proof(&task).await["by"], "agent");
    // It cannot be its own reviewer.
    let again = moved(&handed, "done", Some(cites(&source)));
    assert_ne!(desk.op(agent, "issue.transition", again).await.status, 200);
    assert_eq!(desk.status(&task).await, "in_review");

    desk.ok(
        &desk.person,
        "issue.transition",
        moved(&handed, "done", None),
    )
    .await;
    assert_eq!(desk.proof(&task).await["by"], "person");
}

#[tokio::test]
async fn an_agent_gives_up_only_its_own_work() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    // What a person made ends only when they agree, even if the agent holds it.
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    let error = desk
        .refused(
            agent,
            400,
            "issue.transition",
            moved(&task, "canceled", None),
        )
        .await;
    assert!(
        error["message"].as_str().unwrap().contains("evidence"),
        "{error}"
    );
    let why = desk
        .comment(agent, &task, "The page this was about is gone")
        .await;
    let card = desk
        .staged(
            agent,
            "issue.transition",
            moved(&task, "canceled", Some(why)),
        )
        .await;
    assert_eq!(card["recipient"], desk.owner.to_string());
    assert_eq!(desk.status(&task).await, "triage");
    // The person reads the reason and decides on the page.
    let path = format!("/approve/{}", card["id"].as_str().unwrap());
    let page = desk.lab.get(&path, &desk.cookie).await.is(200);
    for text in [
        "Cancel this issue?",
        "The page this was about is gone",
        "Button wording",
        "canceled",
    ] {
        assert!(page.body.contains(text), "{text}: {}", page.body);
    }
    assert!(
        desk.lab
            .get("/", &desk.cookie)
            .await
            .body
            .contains("Cancel this issue?")
    );
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "approve"),
    ];
    desk.lab.submit(&path, &desk.cookie, &yes).await.is(303);
    assert_eq!(desk.status(&task).await, "canceled");

    // What an agent made and holds it may drop, with a reason. Its person hears of it.
    let own = desk.issue(agent, "Found a bug while working").await;
    let own = desk.assign(agent, &own, me).await;
    desk.refused(
        agent,
        400,
        "issue.transition",
        moved(&own, "canceled", None),
    )
    .await;
    let reason = json!({ "note": "Not a bug after all", "source_ref": format!("issue:{}", own["id"].as_str().unwrap()) });
    let gone = desk
        .ok(
            agent,
            "issue.transition",
            moved(&own, "canceled", Some(reason)),
        )
        .await;
    assert_eq!(gone["status"], "canceled");
    let page = desk.page(&own).await;
    assert!(
        page.contains("Not a bug after all") && page.contains("Reason"),
        "{page}"
    );
    let (event, ..) = desk.event(&own, "issue.transition").await;
    let told: Vec<Id> = sqlx::query_scalar(
        "SELECT t::uuid FROM sync_log l CROSS JOIN jsonb_array_elements(l.signals) s
         CROSS JOIN jsonb_array_elements_text(s->'to') t WHERE $1=ANY(l.event_ids)",
    )
    .bind(event)
    .fetch_all(&desk.lab.pool)
    .await
    .unwrap();
    assert_eq!(told, [desk.owner]);

    // Nobody else has what it made and never gave away. A person who holds it decides themselves.
    let loose = desk.issue(agent, "Another find").await;
    let why = desk.comment(agent, &loose, "Found twice").await;
    let gone = moved(&loose, "canceled", Some(why.clone()));
    desk.ok(agent, "issue.transition", gone).await;
    let given = desk.issue(agent, "A third find").await;
    let given = desk.assign(&desk.person, &given, desk.owner).await;
    let ask = moved(&given, "canceled", Some(why.clone()));
    let card = desk.staged(agent, "issue.transition", ask).await;
    assert_eq!(card["recipient"], desk.owner.to_string());
    // What its person made and nobody holds is a question too, and stays one once it has taken it.
    let task = desk.issue(&desk.person, "Footer wording").await;
    let ask = moved(&task, "canceled", Some(why.clone()));
    desk.staged(agent, "issue.transition", ask).await;
    let taken = desk.assign(agent, &task, me).await;
    let ask = moved(&taken, "canceled", Some(why));
    let card = desk.staged(agent, "issue.transition", ask).await;
    assert_eq!(card["recipient"], desk.owner.to_string());
    assert_eq!(desk.status(&task).await, "triage");
    // So is work of a colleague.
    let (noor, _, theirs, _) = desk.colleague().await;
    let other = desk.issue(&theirs, "Invoice layout").await;
    let why = desk.comment(agent, &other, "Seems outdated").await;
    let card = desk
        .staged(
            agent,
            "issue.transition",
            moved(&other, "canceled", Some(why)),
        )
        .await;
    assert_eq!(card["recipient"], noor.to_string());
    desk.decide(&theirs, &card, "reject").await.is(200);
    assert_eq!(desk.status(&other).await, "triage");
}

#[tokio::test]
async fn an_issue_shows_whose_word_its_proof_is() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let finished = async |title: &str, by: &Device, text: &str| {
        let task = desk.issue(&desk.person, title).await;
        let task = desk.assign(&desk.person, &task, me).await;
        let proof = desk.comment(by, &task, text).await;
        desk.ok(agent, "issue.transition", moved(&task, "done", Some(proof)))
            .await;
        (
            desk.proof(&task).await["by"].clone(),
            desk.page(&task).await,
        )
    };
    let (by, page) = finished("Button wording", agent, "All tests pass").await;
    assert_eq!(by, "agent");
    let word = "<dt>Whose word</dt><dd>Codex, citing a comment by Codex: All tests pass</dd>";
    assert!(page.contains(word), "{page}");
    // An agent that cites a person is still the one who says it. What they wrote stands beside it.
    let no = "No, do NOT ship this yet.";
    let (by, page) = finished("Header wording", &desk.person, no).await;
    assert_eq!(by, "agent");
    let word = format!("<dt>Whose word</dt><dd>Codex, citing a comment by mara: {no}</dd>");
    assert!(page.contains(&word), "{page}");
    // A person finishing it is their word, whatever the source.
    let task = desk.issue(&desk.person, "Footer wording").await;
    assert_eq!(desk.proof(&task).await, Value::Null);
    let said = desk.comment(agent, &task, "Done").await;
    desk.ok(
        &desk.person,
        "issue.transition",
        moved(&task, "done", Some(said)),
    )
    .await;
    let proof = desk.proof(&task).await;
    assert_eq!(proof["by"], "person");
    assert_eq!(proof["who"], desk.owner.to_string());
    assert_eq!(proof["cites"], "a comment by Codex: Done");
}

#[tokio::test]
async fn only_a_reported_merge_counts_as_an_outside_event() {
    let lab = Lab::new().await;
    let (_, cookie) = lab.owner().await;
    let b = bound(&lab, &cookie).await;
    let agent = lab.connect(&cookie, "Codex", "zack-cli").await;
    let proof = async || {
        let input = json!({ "ref": format!("issue:{}", b.issue) });
        b.person
            .op(&lab, "issue.get", input, &key())
            .await
            .is(200)
            .json()["data"]["proof"]
            .clone()
    };
    let assign =
        json!({ "id": b.issue, "expected": "1", "patch": { "assignee": agent.id("actor_id") } });
    b.person
        .op(&lab, "issue.update", assign, &key())
        .await
        .is(200);
    let link: Id = sqlx::query_scalar("SELECT id FROM comments WHERE issue_id=$1")
        .bind(b.issue)
        .fetch_one(&lab.pool)
        .await
        .unwrap();
    let mine = json!({ "note": "Merged, I say", "source_ref": format!("comment:{link}") });
    b.set("status='in_progress'").await;
    let hand = json!({ "id": b.issue, "expected": "2", "status": "in_review", "evidence": mine });
    agent
        .op(&lab, "issue.transition", hand, &key())
        .await
        .is(200);
    // A linked pull request that is still open proves nothing, even if a person linked it.
    assert_eq!(proof().await["by"], "agent");
    b.deliver("w-1", 1, "merged", "aaa").await;
    let now = proof().await;
    assert_eq!(now["by"], "pull_request", "{now}");
    // Once the issue is opened again, that merge is history. Only a later one counts.
    let step = async |by: &Device, rev: &str, status: &str, evidence: Option<&Value>| {
        let mut input = json!({ "id": b.issue, "expected": rev, "status": status });
        if let Some(evidence) = evidence {
            input["evidence"] = evidence.clone();
        }
        by.op(&lab, "issue.transition", input, &key()).await.is(200);
        b.issue().await.1.to_string()
    };
    let (status, rev) = b.issue().await;
    assert_eq!(status, "done");
    let rev = rev.to_string();
    let rev = step(&b.person, &rev, "todo", None).await;
    step(&agent, &rev, "done", Some(&mine)).await;
    assert_eq!(proof().await["by"], "agent");
    lab.exec("UPDATE pr_links SET merged_at=clock_timestamp() WHERE workspace_id=$1")
        .await;
    assert_eq!(proof().await["by"], "pull_request");
}

#[tokio::test]
async fn projects_and_labels_of_others_are_only_suggested() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (noor, cookie, theirs, _) = desk.colleague().await;
    let (area, label) = (Id::new_v4(), Id::new_v4());
    let mut input = project(area, "0", "Billing");
    input["goal"] = json!("Bill everybody once");
    desk.ok(&theirs, "project.save", input).await;
    let tag = |id: Id, rev: &str, name: &str| json!({ "id": id, "expected": rev, "name": name, "color": "#aa0000" });
    desk.ok(&theirs, "label.save", tag(label, "0", "money"))
        .await;

    let error = desk
        .refused(agent, 400, "project.save", project(area, "1", "Invoices"))
        .await;
    assert!(
        error["message"].as_str().unwrap().contains("person"),
        "{error}"
    );
    let mut input = project(area, "1", "Invoices");
    input["evidence"] = cites(&source);
    let card = desk.staged(agent, "project.save", input).await;
    assert_eq!(card["recipient"], noor.to_string());
    let path = format!("/approve/{}", card["id"].as_str().unwrap());
    desk.lab.get(&path, &desk.cookie).await.is(404);
    let page = desk.lab.get(&path, &cookie).await.is(200).body;
    // The goal the agent left out would be cleared, so the person sees that too.
    for text in [
        "Save the project “Invoices”?",
        "Billing",
        "Bill everybody once",
    ] {
        assert!(page.contains(text), "{text}: {page}");
    }
    let name = async || -> (String, i64) {
        sqlx::query_as("SELECT name,rev FROM projects WHERE id=$1")
            .bind(area)
            .fetch_one(&desk.lab.pool)
            .await
            .unwrap()
    };
    assert_eq!(name().await, ("Billing".into(), 1));
    desk.decide(&theirs, &card, "approve").await.is(200);
    assert_eq!(name().await, ("Invoices".into(), 2));

    let mut input = tag(label, "1", "cash");
    input["evidence"] = cites(&source);
    let card = desk.staged(agent, "label.save", input).await;
    assert_eq!(card["recipient"], noor.to_string());
    desk.decide(&theirs, &card, "approve").await.is(200);
    assert_eq!(
        desk.lab
            .count("SELECT count(*) FROM labels WHERE workspace_id=$1 AND name='cash'")
            .await,
        1
    );

    // New ones, and those of its own person, it saves itself.
    desk.ok(agent, "project.save", project(desk.project, "1", "Cart"))
        .await;
    let fresh = Id::new_v4();
    desk.ok(agent, "label.save", tag(fresh, "0", "bug")).await;
    desk.ok(agent, "label.save", tag(fresh, "1", "defect"))
        .await;
}

/// Two records can look the same in every word. The card says which of them it is about.
#[tokio::test]
async fn two_records_of_one_name_make_two_cards() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (_, cookie, theirs, _) = desk.colleague().await;
    let area = |id: Id, rev: &str, slug: &str| {
        let mut input = project(id, rev, "Fees");
        input["slug"] = json!(slug);
        input
    };
    let page = |id: Id, rev: &str, slug: &str| json!({ "id": id, "expected": rev, "slug": slug, "title": "Fees", "markdown": "Text", "purpose": "knowledge", "scope": "workspace" });
    let twins = [
        ("fees-of-today", "fees-of-old"),
        ("fees-of-old", "fees-of-today"),
    ];
    for op in ["project.save", "page.save"] {
        for (slug, other) in twins {
            let id = Id::new_v4();
            let input = |rev: &str| match op {
                "project.save" => area(id, rev, slug),
                _ => page(id, rev, slug),
            };
            desk.ok(&theirs, op, input("0")).await;
            let mut change = input("1");
            match op {
                "project.save" => change["health"] = json!("at_risk"),
                _ => change["markdown"] = json!("Text of the agent"),
            }
            change["evidence"] = cites(&source);
            let card = desk.staged(agent, op, change).await;
            let path = format!("/approve/{}", card["id"].as_str().unwrap());
            let shown = desk.lab.get(&path, &cookie).await.is(200).body;
            assert!(shown.contains(slug) && !shown.contains(other), "{shown}");
        }
    }
}

#[tokio::test]
async fn the_same_suggestion_is_made_once() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let other = desk.issue(&desk.person, "Fee table").await;
    let draft = |title: &str, on: &Value| json!({ "id": Id::new_v4(), "mode": "draft", "fields": { "title": title }, "evidence": cites(on) });
    let input = draft("Pay out weekly", &source);
    let once = key();
    let card = agent
        .op(&desk.lab, "issue.create", input.clone(), &once)
        .await
        .is(202)
        .json();
    let first = card["data"]["id"].as_str().unwrap().to_owned();
    // A repeated call is the same call.
    let again = agent
        .op(&desk.lab, "issue.create", input, &once)
        .await
        .is(202)
        .json();
    assert_eq!(again["data"]["id"], first.as_str());
    let error = desk
        .refused(
            agent,
            409,
            "issue.create",
            draft(" pay out WEEKLY ", &source),
        )
        .await;
    assert!(
        error["message"].as_str().unwrap().contains(&first),
        "{error}"
    );
    let call = json!({ "op": "issue.create", "input": draft("Pay out weekly", &source), "idempotency_key": key() });
    let (reply, failed) = agent.tool(&desk.lab, "/mcp", "zack_issue", call).await;
    assert!(failed && reply.to_string().contains(&first), "{reply}");
    let write = json!({ "op": "issue.create", "input": draft("Pay out weekly", &source) });
    let call = json!({ "writes": [write], "idempotency_key": key() });
    let (reply, failed) = agent.tool(&desk.lab, "/mcp/code", "apply", call).await;
    assert!(failed && reply.to_string().contains(&first), "{reply}");
    let open = "SELECT count(*) FROM proposals WHERE workspace_id=$1 AND state='pending'";
    assert_eq!(desk.lab.count(open).await, 1);

    // A person who drafts the same twice hears of the first one as well.
    let own = desk
        .staged(
            &desk.person,
            "issue.create",
            draft("Pay in weekly", &source),
        )
        .await;
    let error = desk
        .refused(
            &desk.person,
            409,
            "issue.create",
            draft("Pay in weekly", &source),
        )
        .await;
    let known = own["id"].as_str().unwrap();
    assert!(
        error["message"].as_str().unwrap().contains(known),
        "{error}"
    );
    desk.decide(&desk.person, &own, "reject").await.is(200);

    // Another title, another source and another author are other suggestions.
    desk.staged(agent, "issue.create", draft("Pay out daily", &source))
        .await;
    desk.staged(agent, "issue.create", draft("Pay out weekly", &other))
        .await;
    let second = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    desk.staged(&second, "issue.create", draft("Pay out weekly", &source))
        .await;
    // One that nobody can accept any more, because the issue moved on, does not block a new one.
    let reword = |rev: &Value| json!({ "id": other["id"], "expected": rev, "patch": { "title": "Fees" }, "evidence": cites(&source) });
    desk.staged(agent, "issue.update", reword(&other["rev"]))
        .await;
    desk.refused(agent, 409, "issue.update", reword(&other["rev"]))
        .await;
    let moved_on = desk.assign(&desk.person, &other, desk.owner).await;
    desk.staged(agent, "issue.update", reword(&moved_on["rev"]))
        .await;
    // Once it is decided, it may come up again.
    desk.decide(&desk.person, &card["data"], "reject")
        .await
        .is(200);
    desk.staged(agent, "issue.create", draft("Pay out weekly", &source))
        .await;
}

#[tokio::test]
async fn the_same_suggestion_at_the_same_moment_is_made_once() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let open = "SELECT count(*) FROM proposals WHERE workspace_id=$1 AND state='pending'";
    for round in 1..=5 {
        let draft = || {
            json!({ "id": Id::new_v4(), "mode": "draft", "fields": { "title": format!("Round {round}") },
                "evidence": cites(&source) })
        };
        let (one, two, three) = tokio::join!(
            desk.op(agent, "issue.create", draft()),
            desk.op(agent, "issue.create", draft()),
            desk.op(agent, "issue.create", draft()),
        );
        let (made, refused): (Vec<_>, Vec<_>) =
            [one, two, three].into_iter().partition(|r| r.status == 202);
        assert_eq!((made.len(), refused.len()), (1, 2), "round {round}");
        let first = made[0].json()["data"]["id"].as_str().unwrap().to_owned();
        for reply in refused {
            let error = reply.is(409).json()["error"]["message"].to_string();
            assert!(error.contains(&first), "{error}");
        }
        assert_eq!(desk.lab.count(open).await, round);
    }
    // The same object id three times with a new key each: a client that forgot its first call.
    let id = Id::new_v4();
    let draft = || json!({ "id": id, "mode": "draft", "fields": { "title": "Fixed" }, "evidence": cites(&source) });
    let first = desk.staged(agent, "issue.create", draft()).await;
    let first = first["id"].as_str().unwrap();
    for _ in 0..2 {
        let error = desk.refused(agent, 409, "issue.create", draft()).await;
        assert!(
            error["message"].as_str().unwrap().contains(first),
            "{error}"
        );
    }
    // And three times at once.
    let id = Id::new_v4();
    let draft = || json!({ "id": id, "mode": "draft", "fields": { "title": "Fixed again" }, "evidence": cites(&source) });
    let (one, two, three) = tokio::join!(
        desk.op(agent, "issue.create", draft()),
        desk.op(agent, "issue.create", draft()),
        desk.op(agent, "issue.create", draft()),
    );
    let (made, refused): (Vec<_>, Vec<_>) =
        [one, two, three].into_iter().partition(|r| r.status == 202);
    assert_eq!((made.len(), refused.len()), (1, 2));
    let first = made[0].json()["data"]["id"].as_str().unwrap().to_owned();
    for reply in refused {
        let error = reply.is(409).json()["error"]["message"].to_string();
        assert!(error.contains(&first), "{error}");
    }
}

/// Who gave the work and who put it on the list decides later whether a machine may start it.
#[tokio::test]
async fn the_history_tells_a_person_from_an_agent() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let second = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    let set_by = async |issue: &Value, field: &str| -> (String, Id, Id) {
        sqlx::query_as(
            "SELECT a.kind,e.actor_id,e.connection_id FROM audit_events e
             JOIN actors a ON a.workspace_id=e.workspace_id AND a.id=e.actor_id
             CROSS JOIN jsonb_array_elements(e.safe_changes) c
             WHERE $1=ANY(e.subjects) AND c->>'field'=$2 ORDER BY e.sync_seq DESC LIMIT 1",
        )
        .bind(format!("issue:{}", issue["id"].as_str().unwrap()))
        .bind(field)
        .fetch_one(&desk.lab.pool)
        .await
        .unwrap()
    };
    let who =
        |kind: &str, by: &Device| (kind.to_owned(), by.id("actor_id"), by.id("connection_id"));
    for (by, kind) in [(&desk.person, "human"), (&second, "agent")] {
        let task = desk.issue(&desk.person, kind).await;
        // Between agents of one person nobody has to agree.
        let task = desk.assign(by, &task, me).await;
        desk.ok(by, "issue.transition", moved(&task, "todo", None))
            .await;
        assert_eq!(set_by(&task, "assignee").await, who(kind, by));
        assert_eq!(set_by(&task, "status").await, who(kind, by));
        // Assigned right when it was created.
        let fields = json!({ "title": "Born assigned", "project": desk.project, "assignee": me });
        let input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": fields });
        let task = desk.ok(by, "issue.create", input).await["value"].clone();
        assert_eq!(set_by(&task, "assignee").await, who(kind, by));
    }
    assert_eq!(agent.id("actor_id"), me);
}

#[tokio::test]
async fn private_issues_stay_out_of_an_agents_reach() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": { "title": "Salary talk", "scope": "private" } });
    let hidden = desk.ok(&desk.person, "issue.create", input).await["value"].clone();
    for status in ["done", "canceled"] {
        let input = moved(&hidden, status, Some(cites(&source)));
        desk.refused(agent, 404, "issue.transition", input).await;
    }
    // It cannot be named as a proof either.
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, agent.id("actor_id")).await;
    let reply = desk
        .op(
            agent,
            "issue.transition",
            moved(&task, "done", Some(cites(&hidden))),
        )
        .await;
    assert!(!reply.status.is_success(), "{}", reply.body);
    // What it could not read back it does not write alone.
    let mut input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": { "title": "Note to self", "scope": "private" } });
    input["evidence"] = cites(&source);
    desk.staged(agent, "issue.create", input).await;
}

#[tokio::test]
async fn only_the_owner_holds_the_switch() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let (_, other, ..) = desk.colleague().await;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    let policy = async || -> Value {
        sqlx::query_scalar("SELECT policy FROM actors WHERE id=$1")
            .bind(me)
            .fetch_one(&desk.lab.pool)
            .await
            .unwrap()
    };
    let home = desk.lab.get("/", &desk.cookie).await.is(200).body;
    assert!(home.contains("href=\"/agents\""));
    let page = desk.lab.get("/agents", &desk.cookie).await.is(200);
    check_page("agents", &page);
    assert!(page.body.contains("Codex") && page.body.contains("Creates and finishes issues"));
    // A colleague neither sees the agent nor changes it. Naming it says nothing.
    let page = desk.lab.get("/agents", &other).await.is(200);
    assert!(!page.body.contains(&me.to_string()));
    desk.switch(&other, desk.agent.id("actor_id"), "ask").await;
    assert_eq!(policy().await, json!({}));

    desk.switch(&desk.cookie, me, "ask").await.is(303);
    assert_eq!(policy().await, json!({ "commit": false }));
    let who: Id = sqlx::query_scalar(
        "SELECT actor_id FROM audit_events WHERE op='agent.restrict' AND $1=ANY(subjects)",
    )
    .bind(format!("actor:{me}"))
    .fetch_one(&desk.lab.pool)
    .await
    .unwrap();
    assert_eq!(who, desk.owner);
    assert!(
        desk.lab
            .get("/agents", &desk.cookie)
            .await
            .body
            .contains("Suggests its changes to you · You finish")
    );
    // It may still hand its own issue in. The person finishes it.
    let done = moved(&task, "done", Some(cites(&source)));
    let handed = desk.ok(agent, "issue.transition", done).await;
    assert_eq!(handed["status"], "in_review");
    let again = moved(&handed, "done", Some(cites(&source)));
    desk.refused(agent, 403, "issue.transition", again).await;
    let mut input =
        json!({ "id": Id::new_v4(), "mode": "commit", "fields": { "title": "A find" } });
    input["evidence"] = cites(&source);
    desk.staged(agent, "issue.create", input).await;

    // No token opens the switch again: not the agent's, not the person's, not without the form.
    let csrf = desk.lab.get("/agents", &desk.cookie).await.hidden("csrf");
    let id = me.to_string();
    let fields = [("csrf", csrf.as_str()), ("agent", &id), ("action", "alone")];
    for device in [agent, &desk.person] {
        let request = Request::post("/agents")
            .header(header::CONTENT_TYPE, FORM)
            .header(header::AUTHORIZATION, device.bearer())
            .header(header::ORIGIN, "null")
            .header("sec-fetch-site", "same-origin");
        let reply = desk
            .lab
            .send(request.body(Body::from(form(&fields))).unwrap())
            .await;
        assert!(
            !reply.status.is_success() && !reply.status.is_redirection(),
            "{}",
            reply.status
        );
    }
    let bad = [("csrf", "x"), ("agent", id.as_str()), ("action", "alone")];
    desk.lab.submit("/agents", &desk.cookie, &bad).await.is(403);
    let request = Request::post("/agents")
        .header(header::CONTENT_TYPE, FORM)
        .header(header::COOKIE, &desk.cookie)
        .header(header::ORIGIN, "https://elsewhere.test")
        .header("sec-fetch-site", "cross-site");
    let reply = desk
        .lab
        .send(request.body(Body::from(form(&fields))).unwrap())
        .await;
    assert_eq!(reply.status, 403);
    assert_eq!(policy().await, json!({ "commit": false }));
    // No operation knows the policy either.
    let ops = desk
        .lab
        .count("SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='agent.allow'")
        .await;
    assert_eq!(ops, 0);

    desk.switch(&desk.cookie, me, "alone").await.is(303);
    assert_eq!(policy().await, json!({}));
    desk.ok(
        agent,
        "issue.transition",
        moved(&handed, "done", Some(cites(&source))),
    )
    .await;
}

#[tokio::test]
async fn an_agent_leaves_the_words_of_others_alone() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let reword = |issue: &Value, on: &Value| json!({ "id": issue["id"], "expected": issue["rev"], "patch": { "title": "Better words" }, "evidence": cites(on) });
    let own = desk.issue(agent, "Found a bug").await;
    let saved = desk.ok(agent, "issue.update", reword(&own, &source)).await;
    assert_eq!(saved["value"]["title"], "Better words");
    let task = desk.issue(&desk.person, "Button wording").await;
    desk.staged(agent, "issue.update", reword(&task, &source))
        .await;
    // Once a person wrote into it, it is no longer only the agent's.
    let mut edit = reword(&saved["value"], &source);
    edit["patch"] = json!({ "body": "Seen on staging" });
    let edited = desk.ok(&desk.person, "issue.update", edit).await["value"].clone();
    let mut again = reword(&edited, &source);
    again["patch"] = json!({ "title": "Other words" });
    desk.staged(agent, "issue.update", again).await;
}

#[tokio::test]
async fn a_proof_belongs_to_the_step_it_came_with() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let finish = |issue: &Value, proof: Option<Value>| moved(issue, "done", proof);

    // What an issue was created on proves its end only once somebody says so, in the same words too.
    let fields = json!({ "title": "Found a bug", "project": desk.project, "assignee": me });
    let mut input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": fields });
    input["evidence"] = cites(&source);
    let own = desk.ok(agent, "issue.create", input).await["value"].clone();
    assert_eq!(desk.proof(&own).await, Value::Null);
    desk.ok(
        agent,
        "issue.transition",
        finish(&own, Some(cites(&source))),
    )
    .await;
    let proof = desk.proof(&own).await;
    assert_eq!(
        (&proof["by"], &proof["note"]),
        (&json!("agent"), &json!("Seen while working"))
    );
    let page = desk.page(&own).await;
    assert!(
        page.contains("<dt>Source</dt>") && page.contains("Payout schedule"),
        "{page}"
    );

    // A note on the way is no proof, whoever finishes the issue later.
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    let mut waiting = cites(&source);
    waiting["note"] = json!("Still waiting for the fix");
    let task = desk
        .ok(
            agent,
            "issue.transition",
            moved(&task, "todo", Some(waiting)),
        )
        .await;
    let task = desk
        .ok(&desk.person, "issue.transition", finish(&task, None))
        .await;
    assert_eq!(desk.proof(&task).await, Value::Null);
    assert!(!desk.page(&task).await.contains("Still waiting"));

    // Reopening takes a proof away, and taking that back returns it.
    let task = desk
        .ok(&desk.person, "issue.transition", moved(&task, "todo", None))
        .await;
    let said = desk.comment(&desk.person, &task, "Checked it").await;
    let task = desk
        .ok(&desk.person, "issue.transition", finish(&task, Some(said)))
        .await;
    let before = desk.proof(&task).await;
    assert_eq!(before["by"], "person");
    desk.ok(&desk.person, "issue.transition", moved(&task, "todo", None))
        .await;
    assert_eq!(desk.proof(&task).await, Value::Null);
    let (event, ..) = desk.event(&task, "issue.transition").await;
    desk.undo(&desk.person, event).await.is(200);
    assert_eq!(desk.status(&task).await, "done");
    assert_eq!(desk.proof(&task).await, before);
}

#[tokio::test]
async fn a_review_needs_the_proof_and_the_right_to_ask_for_it() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let sibling = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Refund flow").await;
    let task = desk.assign(&desk.person, &task, me).await;
    desk.lab
        .exec(
            "UPDATE issues SET review_required=true WHERE workspace_id=$1 AND title='Refund flow'",
        )
        .await;
    let done = moved(&task, "done", Some(cites(&source)));
    // Not its issue, and not allowed to finish: asking for the review is part of finishing.
    desk.refused(&sibling, 403, "issue.transition", done.clone())
        .await;
    // Behind the switch both ways of handing in are open, with a proof, and neither finishes.
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    for status in ["done", "in_review"] {
        let own = desk.issue(&desk.person, status).await;
        let own = desk.assign(&desk.person, &own, me).await;
        let hand = |proof| moved(&own, status, proof);
        desk.refused(agent, 400, "issue.transition", hand(None))
            .await;
        desk.refused(
            &sibling,
            403,
            "issue.transition",
            hand(Some(cites(&source))),
        )
        .await;
        let handed = hand(Some(cites(&source)));
        let handed = desk.ok(agent, "issue.transition", handed).await;
        assert_eq!(handed["status"], "in_review");
        assert_eq!(desk.proof(&own).await["by"], "agent");
    }
    desk.switch(&desk.cookie, me, "alone").await.is(303);
    // Handing it in directly takes a proof as well.
    let error = desk
        .refused(
            agent,
            400,
            "issue.transition",
            moved(&task, "in_review", None),
        )
        .await;
    assert!(error.to_string().contains("evidence"), "{error}");
    assert_eq!(desk.status(&task).await, "triage");

    let handed = desk.ok(agent, "issue.transition", done).await;
    let before = desk.proof(&task).await;
    assert_eq!(
        (&handed["status"], &before["by"]),
        (&json!("in_review"), &json!("agent"))
    );
    // Accepting makes it the person's word, taking that back makes it the agent's again.
    desk.ok(
        &desk.person,
        "issue.transition",
        moved(&handed, "done", None),
    )
    .await;
    assert_eq!(desk.proof(&task).await["by"], "person");
    let (event, ..) = desk.event(&task, "issue.transition").await;
    desk.undo(&desk.person, event).await.is(200);
    assert_eq!(desk.status(&task).await, "in_review");
    assert_eq!(desk.proof(&task).await, before);
}

#[tokio::test]
async fn an_outdated_suggestion_offers_no_approval() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let task = desk.issue(&desk.person, "Button wording").await;
    let why = desk.comment(agent, &task, "The page is gone").await;
    let cancel = moved(&task, "canceled", Some(why));
    let card = desk.staged(agent, "issue.transition", cancel).await;
    let path = format!("/approve/{}", card["id"].as_str().unwrap());
    let fresh = desk.lab.get(&path, &desk.cookie).await.is(200);
    assert!(fresh.body.contains(">Approve<"));
    let patch =
        json!({ "id": task["id"], "expected": task["rev"], "patch": { "priority": "high" } });
    desk.ok(&desk.person, "issue.update", patch).await;

    // The page that was still open, a new one, and the operation all say the same.
    let (csrf, rev) = (fresh.hidden("csrf"), fresh.hidden("rev"));
    let press = |action| [("csrf", csrf.as_str()), ("rev", &rev), ("action", action)];
    let old = desk
        .lab
        .submit(&path, &desk.cookie, &press("approve"))
        .await
        .is(409);
    let now = desk.lab.get(&path, &desk.cookie).await.is(200);
    for page in [old, now] {
        assert!(!page.body.contains(">Approve<"), "{}", page.body);
        assert!(
            page.body.contains(">Reject<") && page.body.contains("ask for a fresh suggestion"),
            "{}",
            page.body
        );
    }
    let error = desk.decide(&desk.person, &card, "approve").await.is(409);
    let error = error.json()["error"].clone();
    assert!(
        error["next_step"].as_str().unwrap().contains("fresh one"),
        "{error}"
    );
    assert_eq!(error["current_rev"], Value::Null);
    desk.lab
        .submit(&path, &desk.cookie, &press("reject"))
        .await
        .is(303);
    assert_eq!(desk.status(&task).await, "triage");
}

#[tokio::test]
async fn a_refusal_names_the_field_first_and_the_proof_second() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    let create =
        |title: &str| json!({ "id": Id::new_v4(), "mode": "commit", "fields": { "title": title } });
    let reword = |title: &str| json!({ "id": task["id"], "expected": task["rev"], "patch": { "title": title } });
    let dates = |proof: Option<Value>| {
        let mut input = project(desk.project, "1", "Checkout");
        input["start_date"] = json!("2027-02-01");
        input["target_date"] = json!("2027-01-01");
        if let Some(proof) = proof {
            input["evidence"] = proof;
        }
        input
    };
    let without_words = |mut input: Value| {
        input["evidence"] = cites(&source);
        input["evidence"]["note"] = json!(" ");
        input
    };
    let cases = [
        ("issue.create", create("A find"), "evidence"),
        ("issue.update", reword("Better words"), "evidence"),
        ("issue.create", create("  "), "title"),
        ("issue.update", reword("  "), "title"),
        ("project.save", dates(Some(cites(&source))), "target_date"),
        ("project.save", dates(None), "target_date"),
        ("issue.create", without_words(create("A find")), "evidence"),
        (
            "project.save",
            without_words(project(desk.project, "1", "Cart")),
            "evidence",
        ),
    ];
    for (op, input, field) in cases {
        let error = desk.refused(agent, 400, op, input.clone()).await;
        let tool = match op {
            "project.save" => "zack_project",
            _ => "zack_issue",
        };
        let call = json!({ "op": op, "input": input, "idempotency_key": key() });
        let (grouped, failed) = agent.tool(&desk.lab, "/mcp", tool, call).await;
        assert!(failed);
        let write = json!({ "op": op, "input": input });
        let call = json!({ "writes": [write], "idempotency_key": key() });
        let (batch, failed) = agent.tool(&desk.lab, "/mcp/code", "apply", call).await;
        assert!(failed);
        for said in [&error, &grouped, &batch] {
            let said = said.to_string();
            assert!(said.contains(field), "{op}: {said}");
            // Who sent a wrong field is not told that a proof is missing.
            assert!(
                field == "evidence" || !said.contains("valid evidence"),
                "{op}: {said}"
            );
        }
    }
}

#[tokio::test]
async fn a_closed_issue_opens_again_on_the_web() {
    let desk = Desk::new().await;
    let task = desk.issue(&desk.person, "Button wording").await;
    let path = format!("/issues/{}", task["id"].as_str().unwrap());
    let see = async || desk.lab.get(&path, &desk.cookie).await.is(200);
    assert!(!see().await.body.contains(">Reopen<"));
    let mut now = task.clone();
    for status in ["done", "canceled"] {
        now = desk
            .ok(&desk.person, "issue.transition", moved(&now, status, None))
            .await;
        let page = see().await;
        assert!(page.body.contains(">Reopen<"), "{}", page.body);
        let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
        let press = |csrf, rev| [("csrf", csrf), ("rev", rev), ("action", "reopen")];
        desk.lab
            .submit(&path, &desk.cookie, &press("x", rev.as_str()))
            .await
            .is(403);
        // Somebody edited it since. The person sees that version first.
        let patch =
            json!({ "id": now["id"], "expected": now["rev"], "patch": { "priority": "high" } });
        let patch = desk.ok(&desk.person, "issue.update", patch).await;
        let stale = desk
            .lab
            .submit(&path, &desk.cookie, &press(csrf.as_str(), rev.as_str()))
            .await
            .is(409);
        assert!(
            stale.body.contains("nothing was reopened"),
            "{}",
            stale.body
        );
        assert_eq!(desk.status(&task).await, status);
        let (csrf, rev) = (stale.hidden("csrf"), stale.hidden("rev"));
        assert_eq!(patch["value"]["rev"], rev.as_str());
        // A double tap reopens it once.
        for _ in 0..2 {
            desk.lab
                .submit(&path, &desk.cookie, &press(csrf.as_str(), rev.as_str()))
                .await
                .is(303);
        }
        assert_eq!(desk.status(&task).await, "todo");
        let input = json!({ "ref": format!("issue:{}", task["id"].as_str().unwrap()) });
        now = desk.ok(&desk.person, "issue.get", input).await;
    }
}

#[tokio::test]
async fn the_page_says_what_each_agent_may_really_do() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let cases = [
        (json!({}), "Creates and finishes issues", 200, "done"),
        (
            json!({ "complete": false }),
            "Creates issues · You finish",
            200,
            "in_review",
        ),
        (
            json!({ "commit": false, "complete": true }),
            "Suggests its changes to you · Finishes its own issues",
            202,
            "done",
        ),
        (
            json!({ "commit": false }),
            "Suggests its changes to you · You finish",
            202,
            "in_review",
        ),
    ];
    for (policy, words, creates, ends) in cases {
        let task = desk.issue(&desk.person, "Button wording").await;
        let task = desk.assign(&desk.person, &task, me).await;
        sqlx::query("UPDATE actors SET policy=$2 WHERE id=$1")
            .bind(me)
            .bind(&policy)
            .execute(&desk.lab.pool)
            .await
            .unwrap();
        let page = desk.lab.get("/agents", &desk.cookie).await.is(200).body;
        assert!(page.contains(words), "{page}");
        // From a state in between it can become tighter and wider.
        let (open, shut) = (
            creates == 200 && ends == "done",
            creates == 202 && ends != "done",
        );
        assert_eq!(page.contains(">Require my approval<"), !shut, "{page}");
        assert_eq!(
            page.contains(">Allow creating and finishing<"),
            !open,
            "{page}"
        );
        let fields = json!({ "title": format!("Find under {policy}") });
        let mut input = json!({ "id": Id::new_v4(), "mode": "commit", "fields": fields });
        input["evidence"] = cites(&source);
        desk.op(agent, "issue.create", input).await.is(creates);
        let done = moved(&task, "done", Some(cites(&source)));
        let done = desk.ok(agent, "issue.transition", done).await;
        assert_eq!(done["status"], ends, "{policy}");
    }
}

#[tokio::test]
async fn no_citation_makes_the_word_of_an_agent_somebody_elses() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    let page = Id::new_v4();
    let input = json!({ "id": page, "expected": "0", "slug": "wording", "title": "Wording",
        "markdown": "Words.", "purpose": "knowledge", "scope": "workspace" });
    desk.ok(&desk.person, "page.save", input).await;
    let fact = async |on: &str| {
        let id = Id::new_v4();
        let input = json!({ "id": id, "page": page, "kind": "fact", "text": "It is done",
            "source_ref": on, "valid_from": Utc::now() });
        desk.ok(&desk.person, "fact.record", input).await;
        json!({ "note": "It is done", "source_ref": format!("fact:{id}") })
    };
    // The issue does not prove itself, also not through what somebody wrote down from it.
    let itself = fact(&format!("issue:{}", task["id"].as_str().unwrap())).await;
    let error = desk
        .refused(
            agent,
            400,
            "issue.transition",
            moved(&task, "done", Some(itself)),
        )
        .await;
    assert!(error.to_string().contains("evidence"), "{error}");

    // What a person wrote about other work is no word on this one.
    let other = desk.issue(&desk.person, "Fee table").await;
    let elsewhere = desk.comment(&desk.person, &other, "Looks good").await;
    let done = moved(&task, "done", Some(elsewhere));
    let done = desk.ok(agent, "issue.transition", done).await;
    assert_eq!(desk.proof(&task).await["by"], "agent");
    let task = desk
        .ok(&desk.person, "issue.transition", moved(&done, "todo", None))
        .await;

    // Neither is their answer to a question on it. The agent says it, and the answer stands there.
    let id = Id::new_v4();
    let ask = json!({ "id": id, "to": desk.owner, "issue": task["id"], "question": "Is it good?",
        "deadline": Utc::now() + TimeDelta::hours(1) });
    let asked = desk.ok(agent, "request.ask", ask).await;
    let reply =
        json!({ "id": id, "expected": asked["rev"], "reply": { "type": "answer", "text": "No" } });
    desk.ok(&desk.person, "request.answer", reply).await;
    let answer = json!({ "note": "She approved", "source_ref": format!("request:{id}") });
    desk.ok(
        agent,
        "issue.transition",
        moved(&task, "done", Some(answer)),
    )
    .await;
    let proof = desk.proof(&task).await;
    assert_eq!(
        (&proof["by"], &proof["who"], &proof["cites"]),
        (
            &json!("agent"),
            &json!(me),
            &json!("a question by Codex: Is it good? mara answered: No")
        )
    );
}

#[tokio::test]
async fn everybody_with_a_stake_hears_of_the_end() {
    let desk = Desk::new().await;
    let me = desk.agent.id("actor_id");
    let (noor, _, _, theirs) = desk.colleague().await;
    // Made by the agent of one person, held by the agent of another, ended by that other person.
    let task = desk.issue(&theirs, "Invoice layout").await;
    let task = desk.assign(&desk.person, &task, me).await;
    desk.ok(
        &desk.person,
        "issue.transition",
        moved(&task, "canceled", None),
    )
    .await;
    let (event, ..) = desk.event(&task, "issue.transition").await;
    let told: HashSet<Id> = sqlx::query_scalar(
        "SELECT t::uuid FROM sync_log l CROSS JOIN jsonb_array_elements(l.signals) s
         CROSS JOIN jsonb_array_elements_text(s->'to') t WHERE $1=ANY(l.event_ids)",
    )
    .bind(event)
    .fetch_all(&desk.lab.pool)
    .await
    .unwrap()
    .into_iter()
    .collect();
    assert_eq!(told, HashSet::from([theirs.id("actor_id"), noor, me]));
}

#[tokio::test]
async fn the_lead_decides_about_a_project_somebody_else_made() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (noor, _, theirs, _) = desk.colleague().await;
    let mut input = project(desk.project, "1", "Checkout");
    input["lead_id"] = json!(noor);
    desk.ok(&desk.person, "project.save", input.clone()).await;
    input["expected"] = json!("2");
    input["name"] = json!("Cart");
    input["evidence"] = cites(&source);
    let card = desk.staged(agent, "project.save", input).await;
    assert_eq!(card["recipient"], noor.to_string());
    // The person of the agent sees what it suggested, but the lead decides.
    let list = async |who: &Device| {
        let all = desk.ok(who, "proposal.list", json!({})).await;
        all.to_string().contains(card["id"].as_str().unwrap())
    };
    assert!(list(&desk.person).await);
    desk.decide(&desk.person, &card, "approve").await.is(403);
    // Somebody else does not even learn that there is one.
    let (_, email) = desk.lab.human("kim", "member").await;
    let cookie = desk.lab.sign_in(&email).await;
    let kim = desk.lab.connect(&cookie, "Zack for Mac", "zack-app").await;
    assert!(!list(&kim).await);
    let hidden = desk.decide(&kim, &card, "approve").await.is(404).json();
    let unknown = json!({ "id": Id::new_v4(), "rev": "1" });
    let nothing = desk.decide(&kim, &unknown, "approve").await.is(404).json();
    assert_eq!(hidden["error"], nothing["error"]);
    desk.decide(&theirs, &card, "approve").await.is(200);
}

/// Taking an issue first opens no way round: only who made it, and still has it, drops it.
#[tokio::test]
async fn an_agent_drops_only_what_it_made_itself() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let sibling = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    let found = desk.issue(&sibling, "Found a bug").await;
    let why = desk.comment(agent, &found, "Found twice").await;
    let held = desk.assign(agent, &found, me).await;
    let gone = moved(&held, "canceled", Some(why.clone()));
    for who in [agent, &sibling] {
        let card = desk.staged(who, "issue.transition", gone.clone()).await;
        assert_eq!(card["recipient"], desk.owner.to_string());
    }
    let back = desk.assign(agent, &held, sibling.id("actor_id")).await;
    let gone = moved(&back, "canceled", Some(why));
    desk.ok(&sibling, "issue.transition", gone).await;
    assert_eq!(desk.status(&found).await, "canceled");
}

#[tokio::test]
async fn an_agent_takes_over_the_work_of_its_person() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let sibling = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (noor, _, theirs, _) = desk.colleague().await;
    // Assigned to its person, by themselves or by a colleague who made it, or left open by its person.
    let mine = desk.issue(&desk.person, "Mine").await;
    let mine = desk.assign(&desk.person, &mine, desk.owner).await;
    let given = desk.issue(&theirs, "From a colleague").await;
    let given = desk.assign(&theirs, &given, desk.owner).await;
    let open = desk.issue(&desk.person, "Open").await;
    // Another agent has it, but did not start.
    let planned = desk.issue(&desk.person, "Planned").await;
    let planned = desk
        .assign(&desk.person, &planned, sibling.id("actor_id"))
        .await;
    for task in [mine, given, open, planned] {
        let done = |task: &Value| moved(task, "done", Some(cites(&source)));
        let error = desk
            .refused(agent, 403, "issue.transition", done(&task))
            .await;
        assert!(error.to_string().contains("Take the issue first"));
        let taken = desk.assign(agent, &task, me).await;
        desk.ok(agent, "issue.transition", done(&taken)).await;
    }
    // Everybody sees it, and it can be taken back.
    let task = desk.issue(&desk.person, "Button wording").await;
    desk.assign(agent, &task, me).await;
    let (event, by, _) = desk.event(&task, "issue.update").await;
    assert_eq!(by, me);
    desk.undo(&desk.person, event).await.is(200);

    let take = |task: &Value| json!({ "id": task["id"], "expected": task["rev"], "patch": { "assignee": me }, "evidence": cites(&source) });
    // What another agent is in the middle of is a question to the person of both.
    let busy = desk.issue(&desk.person, "Busy").await;
    let busy = desk
        .assign(&desk.person, &busy, sibling.id("actor_id"))
        .await;
    let busy = desk
        .ok(
            &sibling,
            "issue.transition",
            moved(&busy, "in_progress", None),
        )
        .await;
    let card = desk.staged(agent, "issue.update", take(&busy)).await;
    assert_eq!(card["recipient"], desk.owner.to_string());
    // Stopping that work first would be the same in two steps.
    for status in ["todo", "backlog"] {
        let stop = moved(&busy, status, Some(cites(&source)));
        let card = desk.staged(agent, "issue.transition", stop).await;
        assert_eq!(card["recipient"], desk.owner.to_string());
    }
    // Finishing it is no question to anybody.
    let done = moved(&busy, "done", Some(cites(&source)));
    desk.refused(agent, 403, "issue.transition", done).await;
    assert_eq!(desk.status(&busy).await, "in_progress");
    // Nor does undoing what it did there itself.
    let shifted = desk.issue(&desk.person, "Shifted").await;
    let shifted = desk.assign(&desk.person, &shifted, me).await;
    let shifted = desk
        .ok(
            agent,
            "issue.transition",
            moved(&shifted, "in_progress", None),
        )
        .await;
    let (started, ..) = desk.event(&shifted, "issue.transition").await;
    desk.assign(&desk.person, &shifted, sibling.id("actor_id"))
        .await;
    let res = desk.undo(agent, started).await;
    assert!((400..500).contains(&res.status.as_u16()), "{}", res.body);
    assert_eq!(desk.status(&shifted).await, "in_progress");
    // Whoever holds it stops as they like, and so does their person.
    desk.ok(&sibling, "issue.transition", moved(&busy, "todo", None))
        .await;
    // What a colleague holds, or made and nobody holds, is a question to them.
    let held = desk.issue(&desk.person, "Held by Noor").await;
    let held = desk.assign(&desk.person, &held, noor).await;
    let loose = desk.issue(&theirs, "Loose").await;
    for task in [held, loose] {
        let card = desk.staged(agent, "issue.update", take(&task)).await;
        assert_eq!(card["recipient"], noor.to_string());
    }
}

/// With "Require my approval" on, one gate stands in front of all writes. What has a form becomes a
/// suggestion, the rest is refused, and nothing of it happens.
#[tokio::test]
async fn behind_the_switch_nothing_happens_without_the_person() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let sibling = desk
        .lab
        .connect(&desk.cookie, "Claude Code", "zack-cli")
        .await;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (_, _, theirs, _) = desk.colleague().await;
    let done = desk.issue(&desk.person, "Finished").await;
    let proof = Some(cites(&source));
    let done = desk
        .ok(
            &desk.person,
            "issue.transition",
            moved(&done, "done", proof),
        )
        .await;
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    let foreign = desk.issue(&theirs, "Invoice layout").await;
    let area = Id::new_v4();
    desk.ok(agent, "project.save", project(area, "0", "Billing"))
        .await;
    let made: Id = sqlx::query_scalar("SELECT id FROM audit_events WHERE $1=ANY(subjects)")
        .bind(format!("project:{area}"))
        .fetch_one(&desk.lab.pool)
        .await
        .unwrap();
    let mut contact =
        json!({ "id": Id::new_v4(), "expected": "0", "project": desk.project, "name": "Ada" });
    desk.ok(&desk.person, "contact.save", contact.clone()).await;
    contact["expected"] = json!("1");
    contact["company"] = json!("Elsewhere");
    let state = async || -> String {
        sqlx::query_scalar(
            "SELECT string_agg(t,E'\n') FROM (SELECT concat_ws(' ',i.id,i.rev,i.status,i.project_id,i.assignee_id,i.evidence) AS t FROM issues i WHERE workspace_id=$1
               UNION ALL SELECT concat_ws(' ','project',id,rev) FROM projects WHERE workspace_id=$1
               UNION ALL SELECT concat_ws(' ','contact',id,rev) FROM contacts WHERE workspace_id=$1
               UNION ALL SELECT 'milestone' FROM milestones WHERE workspace_id=$1 UNION ALL SELECT 'cycle' FROM cycles WHERE workspace_id=$1
               UNION ALL SELECT 'relation' FROM issue_relations WHERE workspace_id=$1 ORDER BY 1) all_of_it",
        )
        .bind(desk.lab.ws)
        .fetch_one(&desk.lab.pool)
        .await
        .unwrap()
    };
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    let before = state().await;

    let patch = |issue: &Value, patch: Value| json!({ "id": issue["id"], "expected": issue["rev"], "patch": patch, "evidence": cites(&source) });
    for (op, input) in [
        // Open it again and lose the proof.
        (
            "issue.transition",
            moved(&done, "todo", Some(cites(&source))),
        ),
        // Pass the work to an agent that may finish it.
        (
            "issue.update",
            patch(&task, json!({ "assignee": sibling.id("actor_id") })),
        ),
        // Move somebody else's issue.
        ("issue.update", patch(&foreign, json!({ "project": area }))),
        (
            "issue.transition",
            moved(&task, "backlog", Some(cites(&source))),
        ),
    ] {
        desk.staged(agent, op, input).await;
    }
    let closed = [
        // The project it made earlier would be gone.
        ("event.undo", json!({ "event_id": made })),
        (
            "issue.relate",
            json!({ "id": task["id"], "expected": task["rev"], "to": foreign["id"], "relation": "blocks", "remove": false }),
        ),
        (
            "milestone.save",
            json!({ "id": Id::new_v4(), "expected": "0", "project": area, "name": "Beta" }),
        ),
        (
            "cycle.save",
            json!({ "id": Id::new_v4(), "expected": "0", "project": area, "name": "One", "start": "2027-01-04", "end": "2027-01-18" }),
        ),
        ("contact.save", contact),
    ];
    for (op, input) in closed {
        let error = desk.refused(agent, 403, op, input).await;
        let (said, next) = (&error["message"], &error["next_step"]);
        assert!(
            said.as_str().unwrap().contains("“Require my approval”")
                && next.as_str().unwrap().contains(&format!("{ORIGIN}/agents")),
            "{op}: {error}"
        );
    }
    assert_eq!(state().await, before);

    // It talks, it starts and hands in its own issue, and it takes exactly that back.
    desk.comment(agent, &foreign, "Seems outdated").await;
    let (event, ..) = desk.event(&foreign, "issue.comment").await;
    desk.undo(agent, event).await.is(200);
    let ask = json!({ "id": Id::new_v4(), "to": desk.owner, "issue": task["id"], "question": "Which colour?",
        "deadline": Utc::now() + TimeDelta::hours(1) });
    desk.ok(agent, "request.ask", ask).await;
    let get = json!({ "ref": format!("issue:{}", task["id"].as_str().unwrap()) });
    for status in ["in_progress", "in_review"] {
        let now = desk.ok(agent, "issue.get", get.clone()).await;
        let step = moved(&now, status, Some(cites(&source)));
        desk.ok(agent, "issue.transition", step).await;
        let (event, ..) = desk.event(&task, "issue.transition").await;
        desk.undo(agent, event).await.is(200);
        assert_eq!(desk.status(&task).await, "triage");
    }
    // Once somebody else has the issue, not even its own step.
    let now = desk.ok(agent, "issue.get", get.clone()).await;
    let step = moved(&now, "in_progress", None);
    let now = desk.ok(agent, "issue.transition", step).await;
    let (event, ..) = desk.event(&task, "issue.transition").await;
    desk.assign(&desk.person, &now, sibling.id("actor_id"))
        .await;
    desk.undo(agent, event).await.is(403);
    assert_eq!(desk.status(&task).await, "in_progress");
    // Not what its person did.
    desk.assign(&desk.person, &foreign, desk.owner).await;
    let (event, ..) = desk.event(&foreign, "issue.update").await;
    desk.undo(agent, event).await.is(403);
}

#[tokio::test]
async fn a_sub_issue_needs_the_owner_of_what_is_above_it() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (noor, _, theirs, _) = desk.colleague().await;
    let above = desk.issue(&theirs, "Invoice layout").await;
    let child = |title: &str, parent: &Value| {
        json!({ "id": Id::new_v4(), "mode": "commit", "evidence": cites(&source),
            "fields": { "title": title, "project": desk.project, "parent": parent["id"] } })
    };
    let card = desk
        .staged(agent, "issue.create", child("Found below", &above))
        .await;
    assert_eq!(card["recipient"], noor.to_string());
    let own = desk.issue(agent, "Found a bug").await;
    let below = json!({ "id": own["id"], "expected": own["rev"], "patch": { "parent": above["id"] }, "evidence": cites(&source) });
    let hang = desk.staged(agent, "issue.update", below).await;
    assert_eq!(hang["recipient"], noor.to_string());
    // Below the work of its own person it may, and its own issue may hang there too.
    let mine = desk.issue(&desk.person, "Checkout copy").await;
    desk.ok(agent, "issue.create", child("Below mine", &mine))
        .await;

    // Nothing holds the colleague's issue yet. Once they said yes, they read what does.
    let other = Id::new_v4();
    desk.ok(&theirs, "project.save", project(other, "0", "Billing"))
        .await;
    desk.decide(&theirs, &hang, "approve").await.is(200);
    let get = json!({ "ref": format!("issue:{}", above["id"].as_str().unwrap()) });
    let now = desk.ok(&theirs, "issue.get", get).await;
    for (field, value) in [("project", json!(other)), ("scope", json!("private"))] {
        let input = json!({ "id": now["id"], "expected": now["rev"], "patch": { field: value } });
        let error = desk.refused(&theirs, 400, "issue.update", input).await;
        let said = error["message"].as_str().unwrap();
        assert!(
            said.contains("has sub-issues") && said.contains(field),
            "{error}"
        );
    }
}

/// A pull request on its own issue is work to look at. On any other issue it needs its person.
#[tokio::test]
async fn behind_the_switch_a_pull_request_belongs_on_its_own_issue() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let b = bound(&desk.lab, &desk.cookie).await;
    let connector: Id = sqlx::query_scalar("SELECT id FROM connectors WHERE workspace_id=$1")
        .bind(desk.lab.ws)
        .fetch_one(&desk.lab.pool)
        .await
        .unwrap();
    let link = || {
        json!({ "id": Id::new_v4(), "issue": b.issue, "body": "Here it is",
            "link_pr": { "connector": connector, "repo_id": b.repo.to_string(), "number": 6 } })
    };
    desk.switch(&desk.cookie, me, "ask").await.is(303);
    let error = desk.refused(agent, 403, "issue.comment", link()).await;
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("only on an issue that is assigned to it")
            && error["next_step"].as_str().unwrap().contains("link_pr"),
        "{error}"
    );
    let links = "SELECT count(*) FROM pr_links WHERE workspace_id=$1";
    assert_eq!(desk.lab.count(links).await, 1);
    let mut bare = link();
    bare.as_object_mut().unwrap().remove("link_pr");
    desk.ok(agent, "issue.comment", bare).await;

    let get = json!({ "ref": format!("issue:{}", b.issue) });
    let task = desk.ok(&desk.person, "issue.get", get).await;
    desk.assign(&desk.person, &task, me).await;
    desk.ok(agent, "issue.comment", link()).await;
    assert_eq!(desk.lab.count(links).await, 2);
}

/// Nobody is asked about a change that could never be made.
#[tokio::test]
async fn a_change_that_cannot_work_is_refused_before_anybody_is_asked() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;
    // The project belongs to the company, so it has no side.
    for proof in [None, Some(cites(&source))] {
        let mut input = json!({ "id": task["id"], "expected": task["rev"], "patch": { "title": "Better words", "side": "sales" } });
        if let Some(proof) = proof {
            input["evidence"] = proof;
        }
        let error = desk.refused(agent, 400, "issue.update", input).await;
        let said = error.to_string();
        assert!(
            said.contains("side") && !said.contains("valid evidence"),
            "{error}"
        );
    }
    let open = "SELECT count(*) FROM proposals WHERE workspace_id=$1";
    assert_eq!(desk.lab.count(open).await, 0);
}

/// Whoever may no longer read an issue does not learn either that it changed.
#[tokio::test]
async fn a_hidden_issue_does_not_tell_that_it_moved_on() {
    let desk = Desk::new().await;
    let agent = &desk.agent;
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let (noor, cookie, theirs, _) = desk.colleague().await;
    let task = desk.issue(&desk.person, "Salary talk").await;
    let task = desk.assign(&desk.person, &task, noor).await;
    let take = json!({ "id": task["id"], "expected": task["rev"], "patch": { "assignee": agent.id("actor_id") }, "evidence": cites(&source) });
    let card = desk.staged(agent, "issue.update", take).await;
    assert_eq!(card["recipient"], noor.to_string());
    let hide = json!({ "id": task["id"], "expected": task["rev"], "patch": { "assignee": null, "scope": "private" } });
    desk.ok(&desk.person, "issue.update", hide).await;
    let path = format!("/approve/{}", card["id"].as_str().unwrap());
    let page = desk.lab.get(&path, &cookie).await.is(200);
    assert!(
        page.body.contains("not available to you") && !page.body.contains("older version"),
        "{}",
        page.body
    );
    assert!(!page.body.contains(">Approve<") && !page.body.contains("Salary talk"));
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let yes = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", "approve"),
    ];
    let page = desk.lab.submit(&path, &cookie, &yes).await.is(413);
    assert!(!page.body.contains("older version"), "{}", page.body);
    let error = desk.decide(&theirs, &card, "approve").await.is(404).json();
    assert!(!error.to_string().contains("changed after"), "{error}");
}

#[tokio::test]
async fn an_undo_spares_what_came_later() {
    let desk = Desk::new().await;
    let (agent, me) = (&desk.agent, desk.agent.id("actor_id"));
    let source = desk.issue(&desk.person, "Payout schedule").await;
    let task = desk.issue(&desk.person, "Button wording").await;
    let task = desk.assign(&desk.person, &task, me).await;
    let done = moved(&task, "done", Some(cites(&source)));
    let done = desk.ok(agent, "issue.transition", done).await;
    let (event, ..) = desk.event(&task, "issue.transition").await;
    let patch = json!({ "title": "Better words" });
    let patch = json!({ "id": done["id"], "expected": done["rev"], "patch": patch });
    desk.ok(&desk.person, "issue.update", patch).await;
    desk.undo(&desk.person, event).await.is(200);
    let input = json!({ "ref": format!("issue:{}", task["id"].as_str().unwrap()) });
    let now = desk.ok(&desk.person, "issue.get", input).await;
    assert_eq!(
        (&now["status"], &now["title"]),
        (&json!("triage"), &json!("Better words"))
    );
    // Once the same thing changed again, there is nothing left to take back.
    let done = moved(&now, "done", Some(cites(&source)));
    let done = desk.ok(agent, "issue.transition", done).await;
    let (event, ..) = desk.event(&task, "issue.transition").await;
    desk.ok(&desk.person, "issue.transition", moved(&done, "todo", None))
        .await;
    desk.undo(&desk.person, event).await.is(409);
    assert_eq!(desk.status(&task).await, "todo");
}
