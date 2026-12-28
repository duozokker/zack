//! Properties of issues in the window against the real server: for one and for three at once,
//! without a connection, and taken back with one undo.
use super::contacts::{until, window};
use super::writes::relay;
use super::*;
use chrono::NaiveDate;
use zack_app::model::Stored;
use zack_app::state::props::{Do, Link};
use zack_app::state::{Act, State};

type Window = rune::Runtime<State>;

fn ids(all: &[&str]) -> Vec<String> {
    all.iter().map(|x| x.to_string()).collect()
}
/// One project with a milestone and a cycle, and `titles` in it.
async fn shop(stack: &Stack, titles: &[&str]) -> (Id, Id) {
    let (shop, launch, cycle) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    for (op, input) in [
        (
            "project.save",
            json!({"id": shop, "expected": "0", "name": "Shop", "slug": "shop",
                "tier": "firma", "health": "unknown", "archived": false}),
        ),
        (
            "milestone.save",
            json!({"id": launch, "expected": "0", "project": shop, "name": "Launch"}),
        ),
        (
            "cycle.save",
            json!({"id": cycle, "expected": "0", "name": "All year",
                "start": "2026-12-01", "end": "2028-12-01"}),
        ),
    ] {
        stack.op(op, input).await;
    }
    for title in titles {
        let fields = json!({"title": title, "project": shop});
        let input = json!({"id": Id::new_v4(), "mode": "commit", "fields": fields});
        stack.op("issue.create", input).await;
    }
    (launch, cycle)
}
async fn count(stack: &Stack, what: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM issues i WHERE workspace_id=$1 AND {what}");
    stack.count(&sql).await
}
/// Nothing waits, and the window knows the newest revision of every issue.
async fn settled(stack: &Stack, ui: &mut Window, what: &str) {
    const REVS: &str = "SELECT coalesce(sum(rev),0)::bigint FROM issues WHERE workspace_id=$1";
    until(ui, what, async |s| {
        let remotes = s.db.issues.iter().filter_map(|i| i.remote.as_ref());
        let known: i64 = remotes.map(|r| r.rev.parse::<i64>().unwrap()).sum();
        s.queued == 0 && !s.offline && known == stack.count(REVS).await
    })
    .await;
}

/// Each property on one issue and on three, and back again.
#[tokio::test]
async fn each_property_reaches_the_server_and_comes_back() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let (launch, cycle) = shop(&stack, &["One", "Two", "Three", "Four"]).await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "four issues", async |s| {
        s.db.issues.len() == 4 && !s.db.me.is_empty()
    })
    .await;
    let label = stack
        .op(
            "label.save",
            json!({"id": Id::new_v4(), "expected": "0", "name": "ops", "color": "blue"}),
        )
        .await;
    assert!(!label.is_null());
    until(&mut ui, "the label", async |s| s.db.labels.len() == 1).await;

    let monday = NaiveDate::from_ymd_opt(2027, 1, 4);
    let blocked = "EXISTS(SELECT 1 FROM issue_relations r WHERE r.to_id=i.id)";
    type Make<'a> = Box<dyn Fn(Vec<String>) -> Do + 'a>;
    let changes: Vec<(&str, Make)> = vec![
        ("due_on='2027-01-04'", Box::new(|x| Do::Due(x, monday))),
        (
            "milestone_id IS NOT NULL",
            Box::new(|x| Do::Milestone(x, launch.to_string())),
        ),
        (
            "cycle_id IS NOT NULL",
            Box::new(|x| Do::Cycle(x, cycle.to_string())),
        ),
        ("status='todo'", Box::new(|x| Do::Status(x, Stored::Todo))),
        (
            "status='in_review'",
            Box::new(|x| Do::Status(x, Stored::InReview)),
        ),
        (
            "status='canceled'",
            Box::new(|x| Do::Status(x, Stored::Canceled)),
        ),
        ("scope='private'", Box::new(|x| Do::Private(x, true))),
        (
            "parent_id IS NOT NULL",
            Box::new(|x| Do::Parent(x, "Z-4".into())),
        ),
        (
            "EXISTS(SELECT 1 FROM issue_labels l WHERE l.issue_id=i.id)",
            Box::new(|x| Do::Label(x, "ops".into())),
        ),
        (
            blocked,
            Box::new(|x| Do::Relate {
                link: Link::Blocks,
                from: ids(&["Z-4"]),
                to: x,
                remove: false,
            }),
        ),
    ];
    for some in [&["Z-1"][..], &["Z-1", "Z-2", "Z-3"]] {
        let n = some.len() as i64;
        for (what, make) in &changes {
            assert_eq!(count(&stack, what).await, 0, "{what} before");
            ui.state.apply(Act::Props(make(ids(some))));
            until(&mut ui, what, async |_| count(&stack, what).await == n).await;
            settled(&stack, &mut ui, what).await;
            // One undo for all of them.
            ui.state.apply(Act::Undo { sure: true });
            until(&mut ui, &format!("undo {what}"), async |_| {
                count(&stack, what).await == 0
            })
            .await;
        }
    }
}

/// Done opens as Todo before it is worked on again, and one that is blocked stays where it is.
#[tokio::test]
async fn a_status_takes_the_way_the_server_allows() {
    let stack = Stack::new().await;
    let home = Temp::new();
    shop(&stack, &["One", "Two"]).await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "two issues", async |s| s.db.issues.len() == 2).await;
    let to = async |ui: &mut Window, stored: Stored, sql: &str| {
        let act = Do::Status(ids(&["Z-1"]), stored);
        ui.state.apply(Act::Props(act));
        until(ui, sql, async |_| count(&stack, sql).await == 1).await;
        settled(&stack, ui, sql).await;
    };
    to(&mut ui, Stored::Done, "status='done'").await;
    to(&mut ui, Stored::InProgress, "status='in_progress'").await;
    to(&mut ui, Stored::Canceled, "status='canceled'").await;
    to(&mut ui, Stored::Backlog, "status='backlog'").await;

    let blocks = |from: &str, to: &str| Do::Relate {
        link: Link::Blocks,
        from: ids(&[from]),
        to: ids(&[to]),
        remove: false,
    };
    ui.state.apply(Act::Props(blocks("Z-2", "Z-1")));
    settled(&stack, &mut ui, "the relation").await;
    let act = Do::Status(ids(&["Z-1"]), Stored::InProgress);
    ui.state.apply(Act::Props(act));
    assert_eq!(ui.state.queued, 0);
    let said = ui.state.toast.as_ref().unwrap().text.clone();
    assert_eq!(said, "Z-1 is blocked by Z-2");
}

/// Everything a person can do on a train. It arrives in the order it was made.
#[tokio::test]
async fn what_was_made_offline_arrives_in_order() {
    let stack = Stack::new().await;
    shop(&stack, &["One", "Two", "Three"]).await;
    let (key, tokens) = stack.desktop().await;
    let (port, proxy) = relay(&stack.origin, 0).await;
    let login = zack_app::sync::Login {
        origin: format!("http://127.0.0.1:{port}"),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let home = Temp::new();
    let file = home.0.join("replica.sqlite3");
    let start = || {
        let handle = zack_app::sync::start(login.clone(), Some(file.clone()), || {}).unwrap();
        Window::new(
            State::live(handle),
            zack_app::views::view,
            (1440., 900.),
            rune::Env::new(true, 1.),
        )
    };
    let mut ui = start();
    until(&mut ui, "three issues", async |s| s.db.issues.len() == 3).await;
    proxy.abort();
    assert!(proxy.await.unwrap_err().is_cancelled());

    // A label nobody else knows yet, on two issues, then renamed.
    ui.state.apply(Act::Props(Do::NewLabel(
        ids(&["Z-1", "Z-2"]),
        "infra".into(),
    )));
    let label = ui.state.db.labels[0].id.clone();
    ui.state
        .apply(Act::Props(Do::Label(ids(&["Z-3"]), "infra".into())));
    ui.state
        .apply(Act::Props(Do::Rename(label, "platform".into())));
    // Two relations of one issue, which the server confirms without its new revision.
    let both = Do::Relate {
        link: Link::Blocks,
        from: ids(&["Z-1"]),
        to: ids(&["Z-2", "Z-3"]),
        remove: false,
    };
    ui.state.apply(Act::Props(both));
    ui.state.props.sub.text = "Below".into();
    ui.state.apply(Act::Props(Do::AddSub("Z-1".into())));
    let day = NaiveDate::from_ymd_opt(2027, 1, 4);
    ui.state.apply(Act::Props(Do::Due(ids(&["Z-1"]), day)));
    until(&mut ui, "all of it queued", async |s| {
        s.offline && s.queued >= 9
    })
    .await;

    let (_, _proxy) = relay(&stack.origin, port).await;
    until(&mut ui, "back online", async |s| {
        !s.offline && s.queued == 0
    })
    .await;
    let labeled = "EXISTS(SELECT 1 FROM issue_labels x JOIN labels l ON l.id=x.label_id \
        WHERE x.issue_id=i.id AND l.name='platform')";
    assert_eq!(count(&stack, labeled).await, 3);
    let blocked = "EXISTS(SELECT 1 FROM issue_relations r WHERE r.to_id=i.id)";
    assert_eq!(count(&stack, blocked).await, 2);
    assert_eq!(
        count(&stack, "parent_id IS NOT NULL AND title='Below'").await,
        1
    );
    assert_eq!(count(&stack, "due_on='2027-01-04'").await, 1);
}

/// The colour of a label belongs to the server. A new name must not change it.
#[tokio::test]
async fn a_new_name_leaves_the_label_its_colour() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let id = Id::new_v4();
    let input = json!({"id": id, "expected": "0", "name": "ops", "color": "blue"});
    stack.op("label.save", input).await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "the label", async |s| s.db.labels.len() == 1).await;
    ui.state
        .apply(Act::Props(Do::Rename(id.to_string(), "platform".into())));
    let sql =
        "SELECT count(*) FROM labels WHERE workspace_id=$1 AND name='platform' AND color='blue'";
    until(&mut ui, "the new name", async |_| {
        stack.count(sql).await == 1
    })
    .await;
}

/// Five picked issues, two of them with the value already. One undo brings all of them back, and
/// nothing is said to have failed.
#[tokio::test]
async fn an_undo_does_not_stumble_over_what_was_right_already() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let names = ["One", "Two", "Three", "Four", "Five"];
    shop(&stack, &names).await;
    let mut ui = window(&stack, &home).await;
    until(&mut ui, "five issues", async |s| s.db.issues.len() == 5).await;
    let all = ids(&["Z-1", "Z-2", "Z-3", "Z-4", "Z-5"]);
    let as_before = "priority=(ARRAY['urgent','high','high','medium','medium'])[i.number]::text";
    for (id, prio) in all.iter().zip([4, 3, 3, 2, 2]) {
        ui.state.apply(Act::Priority(vec![id.clone()], prio));
    }
    until(&mut ui, "five priorities", async |_| {
        count(&stack, as_before).await == 5
    })
    .await;
    settled(&stack, &mut ui, "the start").await;

    ui.state.apply(Act::Priority(all.clone(), 2));
    until(&mut ui, "all medium", async |_| {
        count(&stack, "priority='medium'").await == 5
    })
    .await;
    settled(&stack, &mut ui, "all medium").await;
    ui.state.apply(Act::Undo { sure: true });
    until(&mut ui, "all as before", async |s| {
        let said = s.toast.as_ref().map_or("", |t| t.text.as_str());
        assert!(!said.starts_with("Could not undo"), "{said}");
        count(&stack, as_before).await == 5
    })
    .await;
    settled(&stack, &mut ui, "the undo").await;
    let said = ui.state.toast.as_ref().map(|t| t.text.clone());
    assert!(said.is_none_or(|t| !t.starts_with("Could not undo")));
}

/// Half a title is on this device before anybody pressed Enter.
#[tokio::test]
async fn half_a_title_is_still_there_after_a_restart() {
    let stack = Stack::new().await;
    let home = Temp::new();
    shop(&stack, &["One", "Two"]).await;
    let (key, tokens) = stack.desktop().await;
    let login = zack_app::sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let file = home.0.join("replica.sqlite3");
    let start = || {
        let handle = zack_app::sync::start(login.clone(), Some(file.clone()), || {}).unwrap();
        let env = rune::Env::new(true, 1.);
        let mut ui = Window::new(
            State::live(handle),
            zack_app::views::view,
            (1440., 900.),
            env,
        );
        ui.hooks.on_key_capture = Some(zack_app::keys::capture);
        ui
    };
    let draw = |ui: &mut Window| {
        for _ in 0..3 {
            ui.frame(1. / 60.);
        }
    };
    let mut ui = start();
    until(&mut ui, "two issues", async |s| s.db.issues.len() == 2).await;
    ui.update(|s, tx| s.run(Act::Props(Do::Adding("Z-1".into())), tx));
    draw(&mut ui);
    for c in "Half".chars() {
        let key = rune::Key::Text(c.into());
        let mods = rune::Mods::default();
        ui.key(rune::KeyEvent { key, mods });
        draw(&mut ui);
    }
    assert_eq!(ui.state.begun("Z-1").as_deref(), Some("Half"));
    drop(ui);

    let mut ui = start();
    until(&mut ui, "the half title", async |s| {
        s.db.issues.len() == 2 && s.begun("Z-1").is_some()
    })
    .await;
    assert_eq!(ui.state.begun("Z-1").as_deref(), Some("Half"));
    assert_eq!(ui.state.begun("Z-2"), None);
    ui.state.apply(Act::Props(Do::Adding("Z-1".into())));
    assert_eq!(ui.state.props.sub.text, "Half");
    ui.state.apply(Act::Props(Do::AddSub("Z-1".into())));
    until(&mut ui, "the sub-issue", async |s| {
        s.queued == 0 && count(&stack, "parent_id IS NOT NULL AND title='Half'").await == 1
    })
    .await;
    assert_eq!(ui.state.begun("Z-1"), None);
}
