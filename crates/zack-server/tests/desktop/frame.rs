//! What all parts of the window share, against the real server.
use super::contacts::{until, window};
use super::*;
use zack_app::state::Act;

/// Everything that ties an issue to its project at once: side, milestone, cycle and parent.
#[tokio::test]
async fn an_issue_moves_with_everything_that_held_it() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let new = || Id::new_v4();
    let (shop, fair, launch, own, all) = (new(), new(), new(), new(), new());
    let (above, below, other) = (new(), new(), new());
    for (id, name, tier) in [(shop, "shop", "produkt"), (fair, "fair", "firma")] {
        let input = json!({"id": id, "expected": "0", "name": name, "slug": name, "tier": tier,
            "health": "unknown", "archived": false});
        stack.op("project.save", input).await;
    }
    let input = json!({"id": launch, "expected": "0", "project": shop, "name": "Launch"});
    stack.op("milestone.save", input).await;
    let days = json!({"expected": "0", "start": "2026-12-21", "end": "2027-12-21"});
    for (id, project) in [(own, Some(shop)), (all, None)] {
        let mut input = days.clone();
        input["id"] = json!(id);
        input["name"] = json!(id.to_string());
        if let Some(p) = project {
            input["project"] = json!(p);
        }
        stack.op("cycle.save", input).await;
    }
    for (id, fields) in [
        (above, json!({"title": "Above", "project": shop})),
        (
            below,
            json!({"title": "Below", "project": shop, "side": "sales", "milestone": launch,
                "cycle": own, "parent": above}),
        ),
        (
            other,
            json!({"title": "Other", "project": shop, "side": "produkt", "cycle": all}),
        ),
    ] {
        let input = json!({"id": id, "mode": "commit", "fields": fields});
        stack.op("issue.create", input).await;
    }
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "three issues", async |s| s.db.issues.len() == 3).await;
    let id = |ui: &rune::Runtime<zack_app::state::State>, title: &str| {
        let i = ui.state.db.issues.iter().find(|i| i.title == title);
        i.unwrap().id.clone()
    };
    let (above, below, other) = (id(&ui, "Above"), id(&ui, "Below"), id(&ui, "Other"));
    let i = ui.state.db.issue(&below).unwrap();
    assert_eq!((&i.parent, &i.milestone), (&above, &launch.to_string()));

    // The parent stays as long as something hangs below it, and nothing is sent.
    ui.state
        .apply(Act::Move(vec![above.clone()], "fair".into()));
    let said = ui.state.toast.as_ref().unwrap().text.clone();
    assert_eq!(said, format!("Move the sub-issues of {above} first"));

    ui.state
        .apply(Act::Move(vec![below.clone(), other.clone()], "fair".into()));
    const MOVED: &str = "SELECT count(*) FROM issues i JOIN projects p ON p.id=i.project_id \
         WHERE i.workspace_id=$1 AND p.slug='fair' AND i.side IS NULL AND i.milestone_id IS NULL \
         AND i.parent_id IS NULL";
    until(&mut ui, "both moved", async |_| {
        stack.count(MOVED).await == 2
    })
    .await;
    // The cycle of the project stays behind, the one of the workspace goes along.
    const CYCLES: &str = "SELECT count(*) FROM issues i LEFT JOIN cycles c ON c.id=i.cycle_id \
         WHERE i.workspace_id=$1 AND i.parent_id IS NULL AND i.title<>'Above' \
         AND (i.title='Below')=(c.id IS NULL) AND c.project_id IS NULL";
    assert_eq!(stack.count(CYCLES).await, 2);

    ui.state.apply(Act::Move(vec![above], "fair".into()));
    until(&mut ui, "the parent too", async |_| {
        stack.count(MOVED).await == 3
    })
    .await;
}
