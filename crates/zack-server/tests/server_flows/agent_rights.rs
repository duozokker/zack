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
            .contains("assigned to it"),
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

    // Unassigned work, even of the agent itself, and work of a colleague are questions.
    let loose = desk.issue(agent, "Another find").await;
    let why = desk.comment(agent, &loose, "Found twice").await;
    let card = desk
        .staged(
            agent,
            "issue.transition",
            moved(&loose, "canceled", Some(why)),
        )
        .await;
    assert_eq!(card["recipient"], desk.owner.to_string());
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
    assert!(
        page.contains("All tests pass") && page.contains("Only the agent itself"),
        "{page}"
    );
    let (by, page) = finished("Header wording", &desk.person, "Checked, looks good").await;
    assert_eq!(by, "person");
    assert!(
        page.contains("<dt>Whose word</dt><dd>A person</dd>"),
        "{page}"
    );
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
    assert_eq!(desk.proof(&task).await["by"], "person");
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
            .contains("You approve new issues · It finishes")
    );
    desk.refused(
        agent,
        403,
        "issue.transition",
        moved(&task, "done", Some(cites(&source))),
    )
    .await;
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
        moved(&task, "done", Some(cites(&source))),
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
