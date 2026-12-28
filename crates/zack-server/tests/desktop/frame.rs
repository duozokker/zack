//! What all parts of the window share, against the real server.
use super::contacts::{until, window};
use super::*;
use zack_app::{model::St, state::Act};

/// Everything that ties an issue to its project at once: side, milestone, cycle and parent.
#[tokio::test]
async fn an_issue_moves_with_everything_that_held_it() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let new = Id::new_v4;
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

    ui.state
        .apply(Act::Move(vec![above.clone()], "fair".into()));
    until(&mut ui, "the parent too", async |_| {
        stack.count(MOVED).await == 3
    })
    .await;

    // Back into the product, to be taken out of it with all that comes with one.
    ui.state
        .apply(Act::Move(vec![below.clone()], "shop".into()));
    until(&mut ui, "back in the shop", async |s| {
        s.queued == 0 && stack.count(MOVED).await == 2
    })
    .await;
    ui.state
        .apply(Act::Move(vec![above, below, other], String::new()));
    const OUT: &str = "SELECT count(*) FROM issues WHERE workspace_id=$1 AND project_id IS NULL \
         AND side IS NULL AND milestone_id IS NULL AND parent_id IS NULL";
    until(&mut ui, "no project at all", async |_| {
        stack.count(OUT).await == 3
    })
    .await;
}

/// Another choice right after Undo. Nobody waits for the window to draw the undone state first, and
/// nobody else has touched the issue.
#[tokio::test]
async fn a_choice_right_after_undo_is_no_clash_with_it() {
    let stack = Stack::new().await;
    let home = Temp::new();
    stack.issue("One").await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "the issue", async |s| s.db.issues.len() == 1).await;
    let id = || vec!["Z-1".to_string()];
    let saved = async |what: &str, rev: i64| {
        let sql = format!(
            "SELECT count(*) FROM issues WHERE workspace_id=$1 AND number=1 AND rev={rev} AND {what}"
        );
        stack.count(&sql).await == 1
    };
    let mut rev = 1;
    // The second choice is queued behind the undo, or it comes when the server has just done it.
    // Each round ends elsewhere, or the undo would already bring what is chosen next.
    for (undone, st, prio, chosen, ranked) in [
        (
            false,
            St::Backlog,
            2,
            "status='backlog'",
            "priority='medium'",
        ),
        (true, St::Todo, 1, "status='todo'", "priority='low'"),
    ] {
        for (first, then, one, two, old) in [
            (
                Act::Status(id(), St::Working),
                Act::Status(id(), st),
                "status='in_progress'",
                chosen,
                "status<>'in_progress'",
            ),
            (
                Act::Priority(id(), 4),
                Act::Priority(id(), prio),
                "priority='urgent'",
                ranked,
                "priority<>'urgent'",
            ),
        ] {
            ui.state.apply(first);
            until(&mut ui, one, async |_| saved(one, rev + 1).await).await;
            ui.state.apply(Act::Undo { sure: true });
            if undone {
                until(&mut ui, old, async |_| saved(old, rev + 2).await).await;
            }
            ui.state.apply(then);
            until(&mut ui, two, async |s| {
                s.queued == 0 && saved(two, rev + 3).await
            })
            .await;
            assert!(ui.state.ov.is_none());
            rev += 3;
        }
    }
}

/// Two edits before the first receipt, while somebody else changes a third field: all of it stays.
#[tokio::test]
async fn edits_of_one_project_do_not_take_each_other_back() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let shop = Id::new_v4();
    let mut input = json!({"id": shop, "expected": "0", "name": "Shop", "slug": "shop",
        "tier": "firma", "goal": "Sell", "target_date": "2027-02-01", "health": "unknown",
        "archived": false});
    stack.op("project.save", input.clone()).await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "the project", async |s| {
        s.db.project("shop").is_some()
    })
    .await;
    let old = ui.state.db.project("shop").unwrap().remote.clone().unwrap();
    input["expected"] = json!(old.rev);
    input["health"] = json!("at_risk");
    stack.op("project.save", input).await;

    let live = ui.state.live.as_mut().unwrap();
    for change in [json!({"name": "Store"}), json!({"target_date": null})] {
        let mut input = change;
        (input["id"], input["expected"]) = (json!(old.id), json!(old.rev));
        live.send("project.save", old.rev.clone(), input);
    }
    const ALL: &str = "SELECT count(*) FROM projects WHERE workspace_id=$1 AND name='Store' \
         AND target_date IS NULL AND goal='Sell' AND health='at_risk' AND slug='shop'";
    until(&mut ui, "all three changes", async |_| {
        stack.count(ALL).await == 1
    })
    .await;
    until(&mut ui, "the window to show them", async |s| {
        s.db.project("shop")
            .is_some_and(|p| p.name == "Store" && p.target.is_empty())
    })
    .await;
    assert_eq!(ui.state.db.project("shop").unwrap().goal, "Sell");

    // A window that has not drawn our own receipts yet is nobody else. That holds for what it shows
    // now, and for the version from before the other person's change.
    let now = ui.state.db.project("shop").unwrap().remote.clone().unwrap();
    for (name, rev) in [
        ("Once", &old.rev),
        ("Twice", &old.rev),
        ("Thrice", &now.rev),
        ("Again", &old.rev),
    ] {
        let live = ui.state.live.as_mut().unwrap();
        let input = json!({"id": old.id, "expected": rev, "name": name});
        live.send("project.save", rev.clone(), input);
        let saved = format!(
            "SELECT count(*) FROM projects WHERE workspace_id=$1 AND name='{name}' \
             AND target_date IS NULL AND goal='Sell' AND health='at_risk'"
        );
        until(&mut ui, name, async |_| stack.count(&saved).await == 1).await;
    }
}

/// The receipt of a relation names no revision, so the second one always starts from an old one.
#[tokio::test]
async fn one_issue_can_block_two_at_once() {
    let stack = Stack::new().await;
    let home = Temp::new();
    for title in ["Wall", "Left", "Right"] {
        stack.issue(title).await;
    }
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "three issues", async |s| s.db.issues.len() == 3).await;
    let id = |title: &str| {
        let i = ui.state.db.issues.iter().find(|i| i.title == title);
        i.unwrap().id.clone()
    };
    let (wall, left, right) = (id("Wall"), id("Left"), id("Right"));
    for one in [&left, &right] {
        ui.state.apply(Act::Block(one.clone(), wall.clone()));
    }
    const EDGES: &str = "SELECT count(*) FROM issue_relations WHERE workspace_id=$1";
    until(&mut ui, "both relations", async |_| {
        stack.count(EDGES).await == 2
    })
    .await;
    until(&mut ui, "the window to have both", async |s| {
        s.queued == 0 && s.db.issue(&wall).is_some_and(|i| i.blocks.len() == 2)
    })
    .await;
}

/// The server refuses to undo what changed nothing, or what somebody else has put back by now. For the
/// person both are undone: nothing to retry, nothing to compare.
#[tokio::test]
async fn an_undo_with_nothing_left_to_do_is_done() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let first = text(&stack.issue("One").await["id"]).to_string();
    let second = text(&stack.issue("Two").await["id"]).to_string();
    let set = async |id: &str, rev: &str, prio: &str| {
        let input = json!({"id": id, "expected": rev, "patch": {"priority": prio}});
        stack.op("issue.update", input).await;
    };
    set(&first, "1", "urgent").await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "both issues", async |s| {
        s.db.issue("Z-1").is_some_and(|i| i.prio == 4) && s.db.issue("Z-2").is_some()
    })
    .await;
    let urgent = async |n: i64| {
        const URGENT: &str =
            "SELECT count(*) FROM issues WHERE workspace_id=$1 AND priority='urgent'";
        stack.count(URGENT).await == n
    };
    let undone = async |ui: &mut rune::Runtime<zack_app::state::State>, what: &str| {
        until(ui, what, async |s| {
            let said = s.toast.as_ref().is_some_and(|t| t.text == "Undone");
            said && s.queued == 0 && urgent(1).await
        })
        .await;
        assert!(ui.state.ov.is_none());
    };

    // One of the two already had it.
    let both = vec!["Z-1".into(), "Z-2".into()];
    ui.state.apply(Act::Priority(both, 4));
    until(&mut ui, "both urgent", async |s| {
        s.queued == 0 && urgent(2).await
    })
    .await;
    ui.state.apply(Act::Undo { sure: true });
    undone(&mut ui, "one of them").await;

    // Somebody else was faster.
    ui.state.apply(Act::Priority(vec!["Z-2".into()], 4));
    until(&mut ui, "urgent again", async |_| urgent(2).await).await;
    let rev = stack.op("issue.get", json!({"ref": "Z-2"})).await;
    set(&second, text(&rev["rev"]), "none").await;
    ui.state.apply(Act::Undo { sure: true });
    undone(&mut ui, "already back").await;
}
