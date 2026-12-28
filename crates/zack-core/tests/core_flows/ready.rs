//! Finished work reaches the person who accepts it, blocked work never looks ready, and an answer
//! stays where the question came up.
use super::*;

fn of(issue: &Value) -> String {
    format!("issue:{}", s(&issue["id"]))
}
impl World {
    /// Move an issue from wherever it stands now.
    async fn to(&self, who: Principal, issue: &Value, status: &str) -> Value {
        self.moved(who, issue, status, None).await.unwrap()
    }
    async fn moved(
        &self,
        who: Principal,
        issue: &Value,
        status: &str,
        evidence: Option<Value>,
    ) -> Result<Value, ErrorCode> {
        let rev = self.rev(issue).await;
        let mut input = json!({"id":issue["id"],"expected":rev,"status":status});
        if let Some(evidence) = evidence {
            input["evidence"] = evidence;
        }
        self.call(who, "issue.transition", input).await
    }
    /// The revision as the owner of everything here reads it.
    async fn rev(&self, issue: &Value) -> Value {
        self.get(self.ada, &of(issue)).await["rev"].clone()
    }
    async fn patch(&self, who: Principal, issue: &Value, patch: Value) {
        let input = json!({"id":issue["id"],"expected":self.rev(issue).await,"patch":patch});
        self.ok(who, "issue.update", input).await;
    }
    async fn blocks(&self, who: Principal, from: &Value, to: &Value, remove: bool) {
        let input = json!({"id":from["id"],"expected":self.rev(from).await,"to":to["id"],
            "relation":"blocks","remove":remove});
        self.ok(who, "issue.relate", input).await;
    }
    async fn todo(&self, title: &str, fields: Value) -> Value {
        let mut all = json!({ "title": title });
        for (k, v) in fields.as_object().unwrap() {
            all[k] = v.clone();
        }
        let issue = self.issue_with(self.ada, all).await;
        self.to(self.ada, &issue, "todo").await
    }
    async fn listed(&self, who: Principal) -> Vec<String> {
        let input = json!({"filter":{"ready":true}});
        let page = self.ok(who, "issue.list", input).await;
        let items = page["items"].as_array().unwrap();
        assert_eq!(page["total_count"], items.len());
        assert!(items.iter().all(|i| i["ready"] == true), "{items:?}");
        items.iter().map(|i| s(&i["title"]).to_owned()).collect()
    }
    /// The list, the record and the filter have to agree.
    async fn is_ready(&self, who: Principal, issue: &Value) -> bool {
        let listed = self.listed(who).await.contains(&s(&issue["title"]).into());
        let flag = self.get(who, &of(issue)).await["ready"] == true;
        assert_eq!(listed, flag, "{issue}");
        flag
    }
    async fn reviews(&self, who: Principal) -> Vec<Value> {
        let mut cards = self.inbox(who).await;
        cards.retain(|c| c["kind"] == "review");
        cards
    }
    async fn said(&self, who: Principal, issue: &Value) -> Vec<Value> {
        let detail = self.get(who, &of(issue)).await;
        detail["comments"]["items"].as_array().unwrap().clone()
    }
}
fn project(id: &str, rev: &str, lead: Option<Id>, archived: bool) -> Value {
    let mut v = json!({"id":id,"expected":rev,"name":"Checkout","slug":format!("p-{}", &id[..8]),
        "tier":"firma","health":"unknown","archived":archived});
    if let Some(lead) = lead {
        v["lead_id"] = json!(lead);
    }
    v
}

#[tokio::test]
async fn every_condition_alone_keeps_an_issue_from_being_ready() {
    let w = World::new().await;
    let place = id();
    w.ok(w.ada, "project.save", project(&place, "0", None, false))
        .await;
    let task = w.todo("Task", json!({ "project": place })).await;
    assert!(w.is_ready(w.bob, &task).await);

    // Only `todo` is ready.
    for status in ["triage", "in_progress", "in_review", "done"] {
        w.to(w.ada, &task, status).await;
        assert!(!w.is_ready(w.bob, &task).await, "{status}");
    }
    w.to(w.ada, &task, "todo").await;
    assert!(w.is_ready(w.bob, &task).await);

    // An open blocker, until it is done.
    let blocker = w.issue(w.ada, "Blocker").await;
    w.blocks(w.ada, &blocker, &task, false).await;
    assert!(!w.is_ready(w.bob, &task).await);
    w.to(w.ada, &blocker, "done").await;
    assert!(w.is_ready(w.bob, &task).await);

    // An open child, until it is done.
    let child = w.issue_with(w.ada, json!({"title":"Child","parent":task["id"]}));
    let child = child.await;
    assert!(!w.is_ready(w.bob, &task).await);
    w.to(w.ada, &child, "canceled").await;
    assert!(w.is_ready(w.bob, &task).await);

    // An archived project.
    w.ok(w.ada, "project.save", project(&place, "1", None, true))
        .await;
    assert!(!w.is_ready(w.bob, &task).await);
    w.ok(w.ada, "project.save", project(&place, "2", None, false))
        .await;
    assert!(w.is_ready(w.bob, &task).await);

    // An archived issue.
    w.sql("UPDATE issues SET archived_at=now() WHERE workspace_id=$1 AND title='Task'")
        .await;
    assert!(w.listed(w.bob).await.is_empty());
}

#[tokio::test]
async fn what_a_reader_cannot_see_still_blocks_and_stays_unnamed() {
    let w = World::new().await;
    let secret = json!({"title":"Quiet acquisition","scope":"private"});
    let secret = w.issue_with(w.ada, secret).await;
    let task = w.todo("Task", json!({})).await;
    let parent = w.todo("Parent", json!({})).await;
    w.blocks(w.ada, &secret, &task, false).await;
    let child = json!({"title":"Quiet child","scope":"private","parent":parent["id"]});
    let child = w.issue_with(w.ada, child).await;

    let seen = w.get(w.bob, &of(&task)).await;
    assert_eq!(seen["blocked"], true);
    assert!(!w.is_ready(w.bob, &task).await);
    assert!(!w.is_ready(w.bob, &parent).await);
    assert_eq!(
        w.moved(w.bob, &task, "in_progress", None).await,
        Err(InvalidTransition)
    );
    // Neither the records nor a whole replica say what it is.
    let everything = json!([
        seen,
        w.get(w.bob, &of(&parent)).await,
        w.ok(w.bob, "issue.list", json!({})).await,
        w.ok(w.bob, "event.list", json!({"limit":100})).await,
        snapshot(&w, w.bob, 500)
            .await
            .rows
            .values()
            .collect::<Vec<_>>(),
    ])
    .to_string();
    for hidden in [
        &secret["id"],
        &secret["title"],
        &child["id"],
        &child["title"],
    ] {
        assert!(!everything.contains(s(hidden)), "{hidden}");
    }
    w.to(w.ada, &secret, "done").await;
    w.to(w.ada, &child, "done").await;
    assert!(w.is_ready(w.bob, &task).await);
    assert!(w.is_ready(w.bob, &parent).await);
    w.moved(w.bob, &task, "in_progress", None).await.unwrap();
}

#[tokio::test]
async fn an_undo_does_not_start_blocked_work() {
    let w = World::new().await;
    let task = w.todo("Task", json!({})).await;
    w.to(w.ada, &task, "in_progress").await;
    w.to(w.ada, &task, "todo").await;
    let back = w.last_event(w.ada, "issue.transition").await;
    let blocker = w.issue(w.ada, "Blocker").await;
    w.blocks(w.ada, &blocker, &task, false).await;
    assert_eq!(w.undo(w.ada, &back).await, Err(InvalidTransition));
    w.to(w.ada, &blocker, "done").await;
    w.undo(w.ada, &back).await.unwrap();
    assert_eq!(w.get(w.ada, &of(&task)).await["status"], "in_progress");
}

#[tokio::test]
async fn replicas_learn_what_became_ready_without_a_write_of_its_own() {
    let w = World::new().await;
    let place = id();
    w.ok(w.ada, "project.save", project(&place, "0", None, false))
        .await;
    let task = w.todo("Task", json!({ "project": place })).await;
    let other = w.todo("Other parent", json!({ "project": place })).await;
    let hidden = json!({"title":"Hidden","scope":"private"});
    let hidden = w.issue_with(w.ada, hidden).await;
    let child = json!({"title":"Child","project":place});
    let child = w.issue_with(w.ada, child).await;
    let mut all = Followers::new(&w, &[w.ada, w.bob, w.bob_agent]).await;
    let key = ("issue".to_owned(), s(&task["id"]).parse::<Id>().unwrap());
    let flags = |all: &Followers| {
        let row = &all.all[1].1.rows[&key]["data"];
        (row["blocked"] == true, row["ready"] == true)
    };
    all.follow("start").await;
    assert_eq!(flags(&all), (false, true));

    w.blocks(w.ada, &hidden, &task, false).await;
    all.follow("a hidden blocker").await;
    assert_eq!(flags(&all), (true, false));
    w.to(w.ada, &hidden, "done").await;
    all.follow("the hidden blocker is done").await;
    assert_eq!(flags(&all), (false, true));
    w.to(w.ada, &hidden, "todo").await;
    all.follow("the hidden blocker is open again").await;
    assert_eq!(flags(&all), (true, false));
    w.blocks(w.ada, &hidden, &task, true).await;
    all.follow("the relation is gone").await;
    assert_eq!(flags(&all), (false, true));

    w.patch(w.ada, &child, json!({"parent":task["id"]})).await;
    all.follow("a child").await;
    assert_eq!(flags(&all), (false, false));
    w.patch(w.ada, &child, json!({"parent":other["id"]})).await;
    all.follow("the child moved to another parent").await;
    assert_eq!(flags(&all), (false, true));

    w.ok(w.ada, "project.save", project(&place, "1", None, true))
        .await;
    all.follow("the project is archived").await;
    assert_eq!(flags(&all), (false, false));
    w.ok(w.ada, "project.save", project(&place, "2", None, false))
        .await;
    all.follow("the project is back").await;
    assert_eq!(flags(&all), (false, true));
}

#[tokio::test]
async fn finished_work_waits_for_exactly_one_person() {
    let w = World::new().await;
    let place = id();
    let cleo = w.actor("cleo", None, &[]).await;
    let lead = Some(cleo.actor);
    w.ok(w.ada, "project.save", project(&place, "0", lead, false))
        .await;
    let who = async |title: &str| {
        let mut found = vec![];
        for (name, person) in [("ada", w.ada), ("bob", w.bob), ("cleo", cleo)] {
            let cards = w.reviews(person).await;
            if cards.iter().any(|c| c["summary"] == title) {
                found.push(name);
            }
        }
        // An agent accepts nothing.
        for agent in [w.ada_agent, w.bob_agent] {
            assert!(w.reviews(agent).await.is_empty());
        }
        found
    };
    // Whoever is behind the agent that wrote it down.
    let fields = json!({"title":"Shared","project":place,"assignee":w.ada_agent.actor});
    let shared = w.issue_with(w.ada_agent, fields).await;
    assert!(who("Shared").await.is_empty());
    w.to(w.ada, &shared, "in_review").await;
    assert_eq!(who("Shared").await, ["ada"]);
    let secret = json!({"title":"Private","scope":"private","project":place});
    let secret = w.issue_with(w.ada, secret).await;
    w.to(w.ada, &secret, "in_review").await;
    assert_eq!(who("Private").await, ["ada"]);

    // If that person is gone, the lead, and then the person behind the assignee. What was private
    // stays with nobody.
    w.patch(w.bob, &shared, json!({"assignee":w.bob_agent.actor}))
        .await;
    let gone = |handle: &str| {
        format!("UPDATE actors SET enabled=false WHERE workspace_id=$1 AND handle='{handle}'")
    };
    sqlx::query("UPDATE actors SET enabled=false WHERE workspace_id=$1 AND id=$2")
        .bind(w.ws)
        .bind(w.ada.actor)
        .execute(&w.admin)
        .await
        .unwrap();
    let cards = w.reviews(cleo).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["summary"], "Shared");
    assert!(w.reviews(w.bob).await.is_empty());
    w.sql(&gone("cleo")).await;
    let cards = w.reviews(w.bob).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
}

#[tokio::test]
async fn the_card_carries_the_work_and_sending_it_back_ends_its_proof() {
    let w = World::new().await;
    let fields = json!({"title":"Refund flow","assignee":w.ada_agent.actor,
        "stand":{"goal":"Refunds","done":"Built it","next":"Look at it","where":"branch refund","open":"Nothing"}});
    let task = w.issue_with(w.ada, fields).await;
    w.to(w.ada, &task, "in_progress").await;
    let comment = id();
    let input = json!({"id":comment,"issue":task["id"],"body":"All eleven checks pass"});
    w.ok(w.ada_agent, "issue.comment", input).await;
    let evidence = json!({"note":"The checks pass","source_ref":format!("comment:{comment}")});
    w.moved(w.ada_agent, &task, "in_review", Some(evidence))
        .await
        .unwrap();

    let card = w.reviews(w.ada).await.remove(0);
    let field = |card: &Value, name: &str| {
        let all = card["changes"].as_array().unwrap();
        let found = all.iter().find(|c| c["field"] == name);
        found.map(|c| c["after"].clone())
    };
    assert_eq!(card["subject"], of(&task));
    assert_eq!(card["requester"], w.ada_agent.actor.to_string());
    assert_eq!(field(&card, "stand").unwrap()["where"], "branch refund");
    // The very field of issue.get, and it says whose word it is.
    let proof = field(&card, "proof").unwrap();
    assert_eq!(proof, w.get(w.ada, &of(&task)).await["proof"]);
    assert_eq!(proof["by"], "agent");

    w.to(w.ada, &task, "todo").await;
    assert!(w.reviews(w.ada).await.is_empty());
    w.to(w.ada_agent, &task, "in_progress").await;
    w.to(w.ada_agent, &task, "in_review").await;
    let card = w.reviews(w.ada).await.remove(0);
    assert_eq!(field(&card, "proof"), None, "that proof was not enough");
    w.to(w.ada, &task, "done").await;
    assert!(w.reviews(w.ada).await.is_empty());
}

#[tokio::test]
async fn work_from_before_the_release_does_not_flood_the_inbox() {
    let w = World::new().await;
    let mut old = vec![];
    for title in ["One", "Two", "Three"] {
        let issue = w.issue(w.ada, title).await;
        w.to(w.ada, &issue, "in_review").await;
        old.push(issue);
    }
    // The column is new, so every issue that was in review back then has nothing in it.
    w.sql("UPDATE issues SET review_at=NULL WHERE workspace_id=$1")
        .await;
    assert!(w.reviews(w.ada).await.is_empty());
    // Writing to it is no move into review.
    w.patch(w.ada, &old[0], json!({"priority":"high"})).await;
    assert!(w.reviews(w.ada).await.is_empty());
    w.to(w.ada, &old[1], "in_progress").await;
    w.to(w.ada, &old[1], "in_review").await;
    let cards = w.reviews(w.ada).await;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["summary"], "Two");
}

#[tokio::test]
async fn what_holds_up_the_most_comes_first() {
    let w = World::new().await;
    let mut all = vec![];
    for title in ["Three wait", "None waits", "One waits"] {
        all.push(w.issue(w.ada, title).await);
    }
    // One chain and one fork: 3 behind the first, 1 behind the last.
    let mut behind = vec![];
    for title in ["a", "b", "c", "d", "closed"] {
        behind.push(w.issue(w.ada, title).await);
    }
    for (from, to) in [
        (&all[0], &behind[0]),
        (&behind[0], &behind[1]),
        (&all[0], &behind[2]),
        (&all[2], &behind[3]),
        (&all[2], &behind[4]),
    ] {
        w.blocks(w.ada, from, to, false).await;
    }
    w.to(w.ada, &behind[4], "canceled").await;
    // The order they are handed in would sort them the other way round.
    for issue in &all {
        w.to(w.ada, issue, "in_review").await;
    }
    let mut seen = vec![];
    let mut cursor = Value::Null;
    loop {
        let mut input = json!({"limit":1});
        if !cursor.is_null() {
            input["cursor"] = cursor;
        }
        let page = w.ok(w.ada, "inbox.list", input).await;
        for card in page["items"].as_array().unwrap() {
            let waiting = card["waiting"].as_u64().unwrap_or(0);
            seen.push((s(&card["summary"]).to_owned(), waiting));
        }
        cursor = page["cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    let expected = [("Three wait", 3), ("One waits", 1), ("None waits", 0)];
    assert_eq!(seen, expected.map(|(t, n)| (t.to_owned(), n)));
}

#[tokio::test]
async fn an_answer_stays_on_the_issue_and_no_more_public_than_the_question() {
    let w = World::new().await;
    w.trust(w.ada_agent, true).await;
    let ask = async |issue: &Value, question: &str| {
        let input = json!({"id":id(),"to":w.ada.actor,"issue":issue["id"],"question":question,"deadline":soon(30)});
        w.ok(w.ada_agent, "request.ask", input).await
    };
    let answer = async |asked: &Value, text: &str| {
        let input =
            json!({"id":asked["id"],"expected":asked["rev"],"reply":{"type":"answer","text":text}});
        w.ok(w.ada, "request.answer", input).await
    };
    let shared = w.issue(w.ada, "Shared").await;
    let asked = ask(&shared, "Round up\nor down?").await;
    assert!(!asked.to_string().contains("_shared"), "{asked}");
    assert!(w.said(w.bob, &shared).await.is_empty());
    answer(&asked, "Round down").await;
    let said = w.said(w.bob, &shared).await;
    assert_eq!(said.len(), 1);
    assert_eq!(said[0]["body"], "> Round up\n> or down?\n\nRound down");
    assert_eq!(said[0]["author"], w.ada.actor.to_string());

    // An agent that cites the answer is still the one who says so. The comment stands beside it, with
    // the question marked as a quote.
    let vouched = async |quote: &str| {
        let evidence = json!({"note":"Decided","quote":quote,
            "source_ref":format!("comment:{}", s(&said[0]["id"]))});
        w.patch(w.ada, &shared, json!({"assignee":w.ada_agent.actor}))
            .await;
        w.moved(w.ada_agent, &shared, "in_review", Some(evidence))
            .await
            .unwrap();
        let proof = w.get(w.ada, &of(&shared)).await["proof"].clone();
        w.to(w.ada, &shared, "todo").await;
        proof
    };
    for quote in ["Round down", "Round up"] {
        let proof = vouched(quote).await;
        assert_eq!(proof["by"], "agent");
        let cites = s(&proof["cites"]);
        assert!(
            cites.ends_with(": > Round up\n> or down?\n\nRound down"),
            "{cites}"
        );
    }

    // A private issue keeps its answer to itself.
    let secret = json!({"title":"Secret","scope":"private"});
    let secret = w.issue_with(w.ada, secret).await;
    answer(&ask(&secret, "Buy them?").await, "Yes, quietly").await;
    assert_eq!(w.said(w.ada, &secret).await.len(), 1);
    assert_eq!(
        w.err(w.bob, "issue.get", json!({"ref":of(&secret)})).await,
        NotFound
    );

    // Asked in private and answered after the issue was opened to everybody.
    let opened = json!({"title":"Opened","scope":"private"});
    let opened = w.issue_with(w.ada, opened).await;
    let asked = ask(&opened, "Whose salary?").await;
    w.narrow(&opened, "workspace").await;
    answer(&asked, "Mine").await;
    assert!(w.said(w.ada, &opened).await.is_empty());

    // Asked before the release, when an answer went only to whoever asked.
    let asked = ask(&shared, "An old question?").await;
    w.sql("UPDATE requests SET body=body-'_shared' WHERE workspace_id=$1")
        .await;
    answer(&asked, "An old answer").await;
    assert_eq!(w.said(w.bob, &shared).await.len(), 1);

    // The longest answer stays whole, and only the question is cut.
    let asked = ask(&shared, &"ü".repeat(1900)).await;
    let long = "a".repeat(3900);
    answer(&asked, &long).await;
    let said = w.said(w.bob, &shared).await;
    let body = s(&said.iter().find(|c| c["id"] == asked["id"]).unwrap()["body"]);
    assert!(body.len() <= 4000 && body.ends_with(&long) && body.starts_with("> ü"));
}

#[tokio::test]
async fn hidden_work_that_waits_stays_out_of_every_frame() {
    let w = World::new().await;
    let first = w.issue(w.ada, "First").await;
    let hidden = json!({"title":"Hidden","scope":"private"});
    let hidden = w.issue_with(w.ada, hidden).await;
    w.blocks(w.ada, &first, &hidden, false).await;
    let since = w.head().await;
    w.to(w.ada, &first, "done").await;
    // Its owner learns that it can start, and nobody else learns that it exists.
    let told = super::said(&w, w.ada, since, s(&hidden["id"])).await;
    assert_eq!(told, [("upsert", 1)]);
    assert!(
        super::said(&w, w.bob, since, s(&hidden["id"]))
            .await
            .is_empty()
    );
    assert_eq!(
        super::said(&w, w.bob, since, s(&first["id"])).await.len(),
        1
    );
}
