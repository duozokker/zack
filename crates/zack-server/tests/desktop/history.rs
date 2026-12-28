//! The history under an issue, read from the real server.
use super::contacts::{until, window};
use super::*;
use zack_app::state::history::{Do, Line};
use zack_app::state::{Act, State};

fn lines(s: &State) -> Vec<Line> {
    let open = s.open.as_ref().expect("an issue is open");
    let issue = s.db.issue(open).expect("it exists");
    s.timeline(issue).lines
}

#[tokio::test]
async fn an_issue_tells_what_happened_to_it_and_takes_a_change_back() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let made = stack.issue("Door").await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "the issue", async |s| s.db.issues.len() == 1).await;
    let open = ui.state.db.issues[0].id.clone();
    let update = json!({"id": made["id"], "expected": made["rev"], "patch": {"priority": "high"}});
    stack.op("issue.update", update).await;
    let comment = json!({"id": Id::new_v4(), "issue": made["id"], "body": "Looks fine"});
    stack.op("issue.comment", comment).await;
    until(&mut ui, "both changes", async |s| {
        s.db.issue(&open)
            .is_some_and(|i| i.prio > 0 && i.act.iter().any(|a| a.say))
    })
    .await;

    ui.state.apply(Act::Open(open.clone()));
    ui.state.apply(Act::History(Do::Load));
    until(&mut ui, "the history", async |s| lines(s).len() > 1).await;
    let got = lines(&ui.state);
    let texts: Vec<&str> = got
        .iter()
        .flat_map(|l| std::iter::once(l).chain(&l.parts))
        .map(|l| l.text.as_str())
        .collect();
    // The comment stands once, as itself.
    assert!(texts.contains(&"Looks fine"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("commented")), "{texts:?}");
    let change = got
        .iter()
        .flat_map(|l| std::iter::once(l).chain(&l.parts))
        .find(|l| l.text.contains("priority"))
        .unwrap_or_else(|| panic!("{texts:?}"));
    let event = change.undo.clone().expect("it can be taken back");

    ui.state.apply(Act::History(Do::Undo(event.clone())));
    const BACK: &str =
        "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='event.undo'";
    until(&mut ui, "the undo", async |_| stack.count(BACK).await == 1).await;
    until(&mut ui, "the window to have it", async |s| {
        s.db.issue(&open).is_some_and(|i| i.prio == 0)
    })
    .await;
    ui.state.apply(Act::History(Do::Load));
    until(&mut ui, "the line struck through", async |s| {
        lines(s)
            .iter()
            .flat_map(|l| std::iter::once(l).chain(&l.parts))
            .any(|l| l.key == event && l.undone && l.undo.is_none())
    })
    .await;

    // Taken back once, so the server says no. The undo itself touched the field since, but that is
    // not why, so nothing names it.
    ui.state.apply(Act::History(Do::Undo(event.clone())));
    until(&mut ui, "the refusal", async |s| {
        s.toast.as_ref().is_some_and(|t| t.text != "Undo requested")
    })
    .await;
    let said = &ui.state.toast.as_ref().expect("a refusal").text;
    assert!(!said.starts_with("Not undone:"), "{said}");
}
