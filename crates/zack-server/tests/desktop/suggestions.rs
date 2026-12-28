//! What an agent suggests reaches its person in the app, and the answer reaches the server.
use super::*;
use zack_app::{
    model::{AskKind, Does, Health, Stored},
    state::Looked,
};

/// Every text on screen.
fn words(ui: &mut Window) -> Vec<String> {
    ui.frame(0.);
    let all = ui.elements();
    all.iter().filter_map(|e| e.text.clone()).collect()
}
fn card(s: &State) -> Option<&zack_app::model::Ask> {
    s.db.inbox.iter().find(|a| a.kind == AskKind::Proposal)
}

#[tokio::test]
async fn a_person_decides_suggestions_in_the_inbox() {
    let stack = Stack::new().await;
    let (key, tokens) = stack.desktop().await;
    let login = sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let agent = stack.cli("Codex").await;
    let call = async |op: &str, input: Value| {
        let key = format!("agent-{}", Id::new_v4());
        let args = json!({ "op": op, "input": input, "idempotency_key": key });
        agent.tool(&stack, "/mcp", "zack_issue", args).await.1
    };
    // The agent did not make these, so it asks before it ends them.
    let give_up = async |title: &str| {
        let issue = stack.issue(title).await;
        let why = Id::new_v4();
        call(
            "issue.comment",
            json!({ "id": why, "issue": issue["id"], "body": "The page is gone" }),
        )
        .await;
        let proof = json!({ "note": "The page is gone", "source_ref": format!("comment:{why}") });
        let input = json!({ "id": issue["id"], "expected": issue["rev"], "status": "canceled", "evidence": proof });
        let reply = call("issue.transition", input).await;
        assert!(reply["data"]["recipient"].is_string(), "{reply}");
        issue
    };
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    give_up("Button wording").await;
    until(&mut ui, "the first card", |s| card(s).is_some()).await;
    ui.state.apply(Act::Go(Screen::Inbox));
    let shown = words(&mut ui);
    for text in ["Cancel “Button wording”?", "suggests", "Approve", "Reject"] {
        assert!(shown.iter().any(|w| w == text), "{text}: {shown:?}");
    }
    assert!(!shown.iter().any(|w| w == "Snooze" || w == "Dismiss"));
    for text in ["Reason", "The page is gone", "Status", "triage", "canceled"] {
        assert!(shown.iter().any(|w| w == text), "{text}: {shown:?}");
    }
    let a = card(&ui.state).unwrap();
    let yes = Act::Choose(a.id.clone(), 0);
    write(&stack, &mut ui, &file, yes).await;
    let ended = |s: &State| s.db.issue("Z-1").map(|i| i.stored);
    assert_eq!(ended(&ui.state), Some(Stored::Canceled));
    assert!(card(&ui.state).is_none());

    // What it rests on is one look away.
    ui.state.apply(Act::Open("Z-1".into()));
    until(
        &mut ui,
        "the reason",
        |s| matches!(&s.proof, Some((_, Looked::At(Some(p)))) if p.note == "The page is gone"),
    )
    .await;
    let shown = words(&mut ui);
    for text in [
        "Reason",
        "Word of",
        "Comment by Codex on Z-1 Button wording",
    ] {
        assert!(shown.iter().any(|w| w == text), "{text}: {shown:?}");
    }
    // The person said yes, so it is their word. What it rests on is the agent's.
    let me = ui.state.db.name(&ui.state.db.me).to_owned();
    let word = format!("{me}, citing a comment by Codex: The page is gone");
    assert!(shown.contains(&word), "{word}: {shown:?}");
    ui.state.apply(Act::Close);

    // The person changed this one in the meantime, so there is only one answer left.
    let other = give_up("Header wording").await;
    let patch =
        json!({ "id": other["id"], "expected": other["rev"], "patch": { "priority": "high" } });
    stack.op("issue.update", patch).await;
    until(&mut ui, "the outdated card", |s| {
        card(s).is_some_and(|a| a.opts.len() == 1)
    })
    .await;
    let no = Act::Choose(card(&ui.state).unwrap().id.clone(), 0);
    write(&stack, &mut ui, &file, no).await;
    assert!(card(&ui.state).is_none());
    assert_eq!(ui.state.db.issue("Z-2").unwrap().stored, Stored::Triage);
    let rejected = "SELECT count(*) FROM proposals WHERE workspace_id=$1 AND state='rejected'";
    assert_eq!(stack.count(rejected).await, 1);
}

/// Whoever edits a project that somebody has to agree to is asked for evidence, and until then the
/// project stays as it is on every screen.
#[tokio::test]
async fn an_agent_suggests_the_health_of_a_project() {
    let stack = Stack::new().await;
    let (key, tokens) = stack.desktop().await;
    let login = sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let cli = stack.cli("Codex").await;
    stack.issue("Button wording").await;
    let area = Id::new_v4();
    let input = json!({ "id": area, "expected": "0", "name": "Checkout", "slug": "checkout",
        "tier": "firma", "health": "on_track", "archived": false });
    stack.op("project.save", input).await;
    sqlx::query("UPDATE actors SET policy='{\"commit\":false}' WHERE id=$1::uuid")
        .bind(cli.field("actor_id"))
        .execute(&stack.pool)
        .await
        .unwrap();
    let home = Temp::new();
    let (mine, theirs) = (home.0.join("db"), home.0.join("agent"));
    let mut ui = window(&login, &mine);
    let profile = sync::Login::from_profile(&cli.profile_path()).unwrap();
    let mut agent = window(&profile, &theirs);
    let health = |s: &State| {
        let mut all = s.db.projects.iter();
        all.find(|p| p.name == "Checkout").map(|p| p.health)
    };
    until(&mut agent, "the project", |s| health(s).is_some()).await;
    let id = agent.state.db.projects[0].id.clone();
    agent.state.apply(Act::OpenProject(id));
    agent.state.apply(Act::Health(Health::Risk));
    send_proof(&mut agent, "Sent for review").await;
    assert_eq!(health(&agent.state), Some(Health::On));

    until(&mut ui, "the card", |s| card(s).is_some()).await;
    assert_eq!(health(&ui.state), Some(Health::On));
    ui.state.apply(Act::Go(Screen::Inbox));
    let shown = words(&mut ui);
    for text in ["Save the project “Checkout”?", "on_track", "at_risk"] {
        assert!(shown.iter().any(|w| w == text), "{text}: {shown:?}");
    }
    let a = card(&ui.state).unwrap();
    assert_eq!(a.opts[0].does, Does::Approve);
    let yes = Act::Choose(a.id.clone(), 0);
    write(&stack, &mut ui, &mine, yes).await;
    assert_eq!(health(&ui.state), Some(Health::Risk));
    until(&mut agent, "the answer", |s| {
        health(s) == Some(Health::Risk)
    })
    .await;
}
