//! The ground the parts stand on: every field of the replica, one table of actions.
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::collections::HashSet;
use zack_app::actions::{self, On, Row as Action};
use zack_app::model::{Db, Filter, Side, St};
use zack_app::state::props::Has;
use zack_app::state::{Act, Overlay, Prop, Screen, State};
use zack_app::store::{Pending, Row};
use zack_app::{keys, sync, views};

fn row(kind: &str, id: &str, data: Value) -> Row {
    Row {
        kind: kind.into(),
        id: id.into(),
        rev: "3".into(),
        data,
    }
}
fn db(rows: Vec<Row>) -> Db {
    let today = NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
    sync::project(rows, today, None)
}
fn full() -> Vec<Row> {
    vec![
        row(
            "project",
            "p1",
            json!({"slug": "shop", "name": "Shop", "tier": "produkt", "side": "sales",
                "health": "unknown", "start_date": "2027-01-04", "archived": false}),
        ),
        row(
            "project",
            "p0",
            json!({"slug": "old", "name": "Old", "tier": "firma", "health": "unknown",
                "archived": true, "quiet": "2026-12-12"}),
        ),
        row(
            "milestone",
            "m1",
            json!({"project": "p1", "name": "Launch", "due_on": "2027-01-30"}),
        ),
        row(
            "milestone",
            "m2",
            json!({"project": "p1", "name": "Someday"}),
        ),
        row(
            "cycle",
            "c2",
            json!({"name": "Two", "project": "p1", "start": "2027-01-04", "end": "2027-01-17"}),
        ),
        row(
            "cycle",
            "c1",
            json!({"name": "One", "start": "2026-12-21", "end": "2027-01-03"}),
        ),
        row(
            "saved_view",
            "v1",
            json!({"name": "Mine", "filter": {}, "layout": "board", "visibility": "private"}),
        ),
        row(
            "issue",
            "i1",
            json!({"number": 1, "title": "Above", "status": "todo", "project": "p1"}),
        ),
        row(
            "issue",
            "i2",
            json!({"number": 2, "title": "Below", "status": "todo", "project": "p1",
                "parent": "i1", "milestone": "m1", "cycle": "c2", "scope": "private",
                "due_on": "2027-01-20", "planned_on": "2027-01-12",
                "expires_at": "2027-01-24T08:00:00Z", "position": 2.5}),
        ),
    ]
}

#[test]
fn a_replica_with_every_field_gives_every_field() {
    let db = db(full());
    let i = db.issue("Z-2").unwrap();
    let day = |d: &Option<zack_app::model::Due>| d.as_ref().unwrap().label.clone();
    assert_eq!((&*i.milestone, &*i.cycle, &*i.parent), ("m1", "c2", "Z-1"));
    assert_eq!(
        (day(&i.due), day(&i.planned)),
        ("Jan 20".into(), "Jan 12".into())
    );
    assert_eq!(
        (day(&i.expires), i.private, i.position),
        ("Jan 24".into(), true, 2.5)
    );
    assert_eq!(db.issue("Z-1").unwrap().subs, ["Z-2"]);

    let p = db.project("shop").unwrap();
    assert_eq!(
        (&*p.tier, p.side, &*p.start),
        ("produkt", Some(Side::Sales), "Jan 4 2027")
    );
    assert_eq!((&*p.ms[0].id, &*p.undated[0].id), ("m1", "m2"));
    assert_eq!(p.ms[0].remote.as_ref().unwrap().rev, "3");

    // Oldest first, and the running one is one of them.
    let ids: Vec<_> = db.cycles.iter().map(|c| (&*c.id, &*c.project)).collect();
    assert_eq!(ids, [("c1", ""), ("c2", "shop")]);
    assert_eq!(db.cycle.as_ref().unwrap().id, "c2");
    assert!(db.in_cycle.contains("Z-2"));

    let v = &db.views[0];
    assert_eq!((&*v.id, v.private, v.remote.is_some()), ("v1", true, true));
}

#[test]
fn an_archived_project_keeps_its_name_and_leaves_the_lists() {
    let db = db(full());
    let old = db.project("old").unwrap();
    assert!(old.archived && old.quiet);
    assert_eq!(old.quiet_since, "Dec 12");
    assert!(!db.project("shop").unwrap().quiet);
    let shown: Vec<_> = db.active().map(|p| &*p.id).collect();
    assert_eq!(shown, ["shop"]);
}

#[test]
fn what_belongs_to_an_archived_project_goes_with_it() {
    let contact = |id, project| {
        let data = json!({"project": project, "name": id, "stage": "lead", "scope": "workspace"});
        row("contact", id, data)
    };
    let mut rows = full();
    rows.extend([contact("Ada", "p1"), contact("Bob", "p0")]);
    let db = db(rows);
    let names: Vec<_> = db.contacts.iter().map(|c| &*c.name).collect();
    assert_eq!(names, ["Ada"]);
}

#[test]
fn a_cache_without_the_new_fields_still_loads() {
    let db = db(vec![
        row("project", "p1", json!({"slug": "shop", "name": "Shop"})),
        row("cycle", "c1", json!({"name": "No days"})),
        row("saved_view", "v1", json!({"name": "Mine"})),
        row(
            "issue",
            "i1",
            json!({"number": 1, "title": "Old", "status": "todo"}),
        ),
    ]);
    let i = db.issue("Z-1").unwrap();
    assert!(i.milestone.is_empty() && i.cycle.is_empty() && i.parent.is_empty());
    assert!(!i.private && i.planned.is_none() && i.expires.is_none());
    assert!(!db.project("shop").unwrap().archived);
    assert!(db.cycles.is_empty() && db.cycle.is_none());
}

fn queued(op: &str, input: Value) -> Pending {
    Pending {
        key: format!("k-{op}"),
        op: op.into(),
        input,
        base_rev: "0".into(),
    }
}

/// One of each kind, made without a connection, and one of each put away.
#[test]
fn what_is_made_offline_shows_at_once() {
    let new = [
        queued(
            "project.save",
            json!({"id": "p9", "expected": "0", "name": "New", "slug": "new", "archived": false}),
        ),
        queued(
            "milestone.save",
            json!({"id": "m9", "expected": "0", "project": "p1", "name": "Beta", "due_on": "2027-02-01"}),
        ),
        queued(
            "cycle.save",
            json!({"id": "c9", "expected": "0", "name": "Three", "start": "2027-01-18", "end": "2027-01-31"}),
        ),
        queued(
            "label.save",
            json!({"id": "l9", "expected": "0", "name": "bug", "color": "gray"}),
        ),
        queued(
            "view.save",
            json!({"id": "v9", "expected": "0", "name": "Urgent", "filter": {}, "layout": "list"}),
        ),
    ];
    let made = db(sync::overlay(full(), &new));
    assert!(made.project("new").is_some());
    assert!(
        made.project("shop")
            .unwrap()
            .ms
            .iter()
            .any(|m| m.id == "m9")
    );
    assert!(made.cycles.iter().any(|c| c.id == "c9"));
    assert!(made.label_ids.contains_key("bug"));
    assert!(made.views.iter().any(|v| v.id == "v9"));

    let away = [
        ("milestone.save", "m1"),
        ("cycle.save", "c1"),
        ("view.save", "v1"),
    ]
    .map(|(op, id)| queued(op, json!({"id": id, "expected": "3", "archived": true})));
    let mut away = Vec::from(away);
    away.push(queued(
        "issue.update",
        json!({"id": "i2", "expected": "3", "patch": {"archived": true}}),
    ));
    let gone = db(sync::overlay(full(), &away));
    assert!(gone.project("shop").unwrap().ms.is_empty());
    assert!(gone.cycles.iter().all(|c| c.id != "c1") && gone.views.is_empty());
    assert!(gone.issue("Z-2").is_none() && gone.issue("Z-1").unwrap().subs.is_empty());
}

#[test]
fn two_issues_made_offline_are_two() {
    let new = |id: &str, title: &str| {
        let fields = json!({"title": title, "priority": "low"});
        queued(
            "issue.create",
            json!({"id": id, "mode": "commit", "fields": fields}),
        )
    };
    let db = db(sync::overlay(full(), &[new("i8", "One"), new("i9", "Two")]));
    for title in ["One", "Two"] {
        let i = db.issues.iter().find(|i| i.title == title).unwrap();
        assert_eq!(db.issue(&i.id).unwrap().title, title);
    }
}

fn flat(rows: Vec<Action>) -> Vec<Action> {
    rows.into_iter()
        .flat_map(|r| {
            let more = flat(r.more.clone());
            std::iter::once(r).chain(more)
        })
        .collect()
}

#[test]
fn every_row_has_a_name_and_nothing_of_another_row() {
    let s = State::mock();
    let d = &s.db;
    let mut on = vec![
        On::Nothing,
        On::Issues(d.issues.iter().map(|i| i.id.clone()).collect()),
        On::Key("payments/NAME".into()),
    ];
    on.extend(d.issues.iter().map(|i| On::Issues(vec![i.id.clone()])));
    on.extend(d.projects.iter().map(|p| On::Project(p.id.clone())));
    on.extend(
        d.projects
            .iter()
            .flat_map(|p| &p.ms)
            .map(|m| On::Milestone(m.id.clone())),
    );
    on.extend(d.cycles.iter().map(|c| On::Cycle(c.id.clone())));
    on.extend(d.views.iter().map(|v| On::View(v.id.clone())));
    on.extend(d.pages.iter().map(|p| On::Page(p.id.clone())));
    on.extend(d.agents.iter().map(|a| On::Agent(a.id.clone())));
    for on in on {
        let rows = actions::rows(&s, &on);
        assert!(rows.is_sorted_by_key(|r| r.group), "{on:?}");
        let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
        for r in flat(rows) {
            assert!(!r.name.trim().is_empty(), "{on:?}: {}", r.id);
            assert!(ids.insert(r.id), "{on:?}: {} twice", r.id);
            if let Some(k) = r.keys {
                assert!(keys.insert(k), "{on:?}: {k} twice");
                assert!(actions::by_key(&s, &on, k).is_some());
            }
        }
    }
}

#[test]
fn a_move_leaves_nothing_of_the_old_project_behind() {
    let mut s = State::mock();
    let id =
        s.db.issues
            .iter()
            .find(|i| !i.draft && i.project == "checkout" && i.subs.is_empty() && i.st == St::Todo)
            .map(|i| i.id.clone())
            .expect("a plain issue in the sample data");
    let i = s.db.issue_mut(&id).unwrap();
    (i.milestone, i.parent) = ("m-launch".into(), "Z-42".into());
    let cycle = i.cycle.clone();
    s.apply(Act::Move(vec![id.clone()], "importer".into()));
    let i = s.db.issue(&id).unwrap();
    assert_eq!(
        (&*i.project, &*i.milestone, &*i.parent),
        ("importer", "", "")
    );
    // A cycle of the whole workspace goes along.
    assert_eq!(i.cycle, cycle);
    s.apply(Act::Undo { sure: true });
    assert_eq!(s.db.issue(&id).unwrap().milestone, "m-launch");
}

/// By mouse, by number and with the arrows, one issue and many.
#[test]
fn issues_can_leave_their_project() {
    let env = rune::Env::new(true, 1.0);
    let mut ui = rune::Runtime::new(State::mock(), views::view, (1440.0, 900.0), env);
    ui.hooks.on_key_capture = Some(keys::capture);
    ui.update(|s, tx| s.run(Act::Go(Screen::Issues), tx));
    ui.frame(0.0);
    let all: Vec<String> = ui
        .state
        .order()
        .iter()
        .filter_map(|id| ui.state.db.issue(id))
        .filter(|i| !i.draft && !i.project.is_empty() && i.subs.is_empty())
        .take(4)
        .map(|i| i.id.clone())
        .collect();
    assert_eq!(all.len(), 4);
    ui.update(|s, _| {
        let i = s.db.issue_mut(&all[0]).unwrap();
        (i.milestone, i.parent, i.cycle) = ("m-launch".into(), String::new(), String::new());
        i.sided = true;
    });
    let last = ui.state.db.active().count();
    assert!(last < 9, "the row has a number");
    let press = |ui: &mut rune::Runtime<State>, key: rune::Key| {
        let mods = rune::Mods::default();
        ui.key(rune::KeyEvent { key, mods });
        ui.frame(0.2);
    };
    // What the list says, and what is ticked in it.
    let offered = |s: &State| -> Vec<(String, bool)> {
        let Some(Overlay::Props(x)) = &s.ov else {
            panic!("no list");
        };
        let rows = s.choices(x).into_iter();
        rows.map(|c| (c.text, c.has == Has::All)).collect()
    };
    for (n, ids) in [&all[..1], &all[1..2], &all[2..]].into_iter().enumerate() {
        ui.update(|s, tx| s.run(Act::IssueMenu(Prop::Project, ids.to_vec()), tx));
        ui.frame(0.2);
        ui.frame(0.2);
        let rows = offered(&ui.state);
        assert_eq!(rows.len(), last + 1);
        assert!(!rows[last].1 && rows[last].0 == "No project");
        match n {
            0 => {
                let (x, y) = ui.find("choice-").unwrap();
                ui.pointer_down(x, y);
                ui.pointer_up(x, y);
                ui.frame(0.2);
            }
            1 => press(&mut ui, rune::Key::Text((last + 1).to_string())),
            _ => {
                for _ in 0..last {
                    press(&mut ui, rune::Key::Down);
                    let Some(Overlay::Props(x)) = &ui.state.ov else {
                        panic!("no list");
                    };
                    if x.sel.as_deref() == Some("") {
                        break;
                    }
                }
                press(&mut ui, rune::Key::Enter);
            }
        }
        for id in ids {
            let i = ui.state.db.issue(id).unwrap();
            assert_eq!((&*i.project, &*i.milestone), ("", ""), "{id}");
        }
        if n == 0 {
            let text = &ui.state.toast.as_ref().unwrap().text;
            let id = &all[0];
            assert_eq!(
                *text,
                format!("{id} taken out of the project, milestone and side cleared")
            );
        }
    }
    // Without a project there is nothing to leave, and one Undo brings both back.
    ui.update(|s, tx| s.run(Act::IssueMenu(Prop::Project, all[..1].to_vec()), tx));
    let rows = offered(&ui.state);
    assert!(rows.len() == last && rows.iter().all(|r| !r.1));
    ui.update(|s, tx| {
        s.run(Act::CloseOverlay, tx);
        s.run(Act::Undo { sure: true }, tx);
    });
    let back = |id: &String| !ui.state.db.issue(id).unwrap().project.is_empty();
    assert!(all[2..].iter().all(back) && !back(&all[1]));
}

#[test]
fn a_move_that_the_server_would_refuse_says_what_to_do() {
    let mut s = State::mock();
    let above = |s: &State| s.db.issues.iter().find(|i| !i.subs.is_empty()).cloned();
    let i = above(&s).expect("an issue with sub-issues in the sample data");
    let to = s.db.projects.iter().find(|p| p.id != i.project).unwrap();
    let to = to.id.clone();
    s.apply(Act::Move(vec![i.id.clone()], to.clone()));
    let text = s.toast.as_ref().unwrap().text.clone();
    assert_eq!(text, format!("Move the sub-issues of {} first", i.id));
    assert_eq!(s.db.issue(&i.id).unwrap().project, i.project);

    // Once they are gone, it goes too.
    s.apply(Act::Move(i.subs.clone(), to.clone()));
    assert!(s.db.issue(&i.id).unwrap().subs.is_empty());
    s.apply(Act::Move(vec![i.id.clone()], to.clone()));
    assert_eq!(s.db.issue(&i.id).unwrap().project, to);
}

#[test]
fn only_the_cycle_of_the_old_project_is_left_behind() {
    let mut s = State::mock();
    let ids: Vec<String> =
        s.db.issues
            .iter()
            .filter(|i| !i.draft && i.project == "checkout" && i.subs.is_empty())
            .take(2)
            .map(|i| i.id.clone())
            .collect();
    let mut own = s.db.cycles[0].clone();
    (own.id, own.project) = ("own".into(), "checkout".into());
    s.db.cycles.push(own);
    s.db.issue_mut(&ids[0]).unwrap().cycle = "own".into();
    s.db.issue_mut(&ids[1]).unwrap().cycle = "cycle-27".into();
    s.apply(Act::Move(ids.clone(), "importer".into()));
    let cycle = |id: &str| s.db.issue(id).unwrap().cycle.clone();
    assert_eq!((&*cycle(&ids[0]), &*cycle(&ids[1])), ("", "cycle-27"));
}

#[test]
fn moving_says_what_the_issue_lost() {
    let mut s = State::mock();
    let id =
        s.db.issues
            .iter()
            .find(|i| !i.draft && i.project == "checkout" && i.subs.is_empty())
            .map(|i| i.id.clone())
            .unwrap();
    let i = s.db.issue_mut(&id).unwrap();
    (i.milestone, i.parent, i.sided) = ("m-launch".into(), String::new(), true);
    let to = s.db.projects.iter_mut().find(|p| p.id == "importer");
    let to = to.unwrap();
    to.product = true;
    let name = to.name.clone();
    // Every product has sides.
    s.apply(Act::Move(vec![id.clone()], "importer".into()));
    let text = s.toast.as_ref().unwrap().text.clone();
    assert_eq!(text, format!("{id} moved to {name}, milestone cleared"));
    s.apply(Act::Undo { sure: true });
    let to = s.db.projects.iter_mut().find(|p| p.id == "importer");
    to.unwrap().product = false;
    s.apply(Act::Move(vec![id.clone()], "importer".into()));
    let text = s.toast.as_ref().unwrap().text.clone();
    let lost = "milestone and side cleared";
    assert_eq!(text, format!("{id} moved to {name}, {lost}"));
}

/// Right-click, Cmd K and the keys read one table, so a key never offers what the others do not.
#[test]
fn the_keys_offer_what_the_rows_offer() {
    let env = rune::Env::new(true, 1.0);
    let mut ui = rune::Runtime::new(State::mock(), views::view, (1440.0, 900.0), env);
    ui.hooks.on_key_capture = Some(keys::capture);
    let find = |ui: &rune::Runtime<State>, draft: bool| {
        let all = ui.state.db.issues.iter();
        all.clone().find(|i| i.draft == draft).unwrap().id.clone()
    };
    let (plain, draft) = (find(&ui, false), find(&ui, true));
    // On the row of a list, and with the issue open where there is no list.
    for (screen, open) in [(Screen::Issues, false), (Screen::Inbox, true)] {
        for (id, offered) in [(&plain, true), (&draft, false)] {
            for key in ["s", "p", "a"] {
                ui.update(|s, tx| {
                    s.run(Act::Go(screen), tx);
                    s.cur = id.clone();
                    if open {
                        s.run(Act::Open(id.clone()), tx);
                    }
                });
                ui.frame(0.2);
                ui.key(rune::KeyEvent {
                    key: rune::Key::Text(key.into()),
                    mods: rune::Mods::default(),
                });
                // A key waits for the next frame.
                ui.frame(0.2);
                let menu = matches!(&ui.state.ov, Some(Overlay::Props(_)));
                assert_eq!(menu, offered, "{key} on {id}, {screen:?}");
                ui.update(|s, tx| {
                    if s.ov.is_some() {
                        s.run(Act::CloseOverlay, tx);
                    }
                    s.run(Act::Close, tx);
                });
                ui.frame(0.2);
            }
        }
    }
}

#[test]
fn relations_labels_and_authors_come_from_the_replica() {
    let mut rows = full();
    let edge = |from, to, relation| json!({"from": from, "to": to, "relation": relation});
    rows.extend([
        row("actor", "a1", json!({"name": "Ada", "kind": "human"})),
        row("label", "l1", json!({"name": "unused"})),
        row("issue_relation", "e1", edge("i1", "i2", "duplicate")),
        row(
            "issue",
            "i3",
            json!({"number": 3, "title": "Sided", "status": "todo", "project": "p1",
                "side": "produkt", "creator": "a1", "updated_at": "2027-01-09T08:00:00Z"}),
        ),
    ]);
    let before = db(rows.clone());
    assert_eq!(before.labels[0].name, "unused");
    assert_eq!(before.issue("Z-1").unwrap().duplicate, "Z-2");
    let i = before.issue("Z-3").unwrap();
    assert!(i.sided && !before.issue("Z-1").unwrap().sided);
    assert_eq!((&*i.creator, i.changed), ("Ada", 1_799_481_600));

    // What is still on its way counts already.
    let relate = |to: &str, relation: &str, remove: bool| {
        queued(
            "issue.relate",
            json!({"id": "i1", "expected": "3", "to": to, "relation": relation, "remove": remove}),
        )
    };
    let queue = [
        relate("i2", "duplicate", true),
        relate("i3", "blocks", false),
    ];
    let after = db(sync::overlay(rows, &queue));
    let i = after.issue("Z-1").unwrap();
    assert_eq!((&*i.duplicate, &i.blocks[..]), ("", &["Z-3".into()][..]));
}

#[test]
fn a_date_that_was_taken_away_is_gone_before_the_receipt() {
    let mut rows = full();
    rows[0].data["target_date"] = json!("2027-02-01");
    assert!(!db(rows.clone()).project("shop").unwrap().target.is_empty());
    let mut input = rows[0].data.clone();
    input.as_object_mut().unwrap().remove("target_date");
    (input["id"], input["expected"]) = (json!("p1"), json!("3"));
    let p = db(sync::overlay(rows, &[queued("project.save", input)]));
    let p = p.project("shop").unwrap();
    assert!(p.target.is_empty() && p.to == 0);
    assert_eq!(p.start, "Jan 4 2027");
}

#[test]
fn the_cycle_of_the_workspace_comes_before_the_one_of_a_project() {
    let mut rows = full();
    rows.push(row(
        "cycle",
        "c3",
        json!({"name": "All", "start": "2027-01-04", "end": "2027-01-17"}),
    ));
    assert_eq!(db(rows).cycle.unwrap().id, "c3");
}

#[test]
fn every_part_of_a_filter_survives_the_server() {
    let mut rows = full();
    rows.push(row("actor", "a1", json!({"name": "Ada", "kind": "human"})));
    let d = db(rows.clone());
    let filter = Filter {
        project: Some("shop".into()),
        who: Some("Ada".into()),
        milestone: Some("m1".into()),
        cycle: Some("c2".into()),
        private: true,
        ..Filter::default()
    };
    let input = sync::view_input("All of it", &filter, false, &d);
    rows.push(row("saved_view", "v2", input));
    let d = db(rows);
    let v = d.views.iter().find(|v| v.id == "v2").unwrap();
    assert!(v.mine, "a new one is yours");
    assert_eq!(v.filter, filter);
    // Z-2 has everything but the person.
    let i = d.issue("Z-2").unwrap();
    assert!(!d.matches(i, &filter));
    assert!(d.matches(
        i,
        &Filter {
            who: None,
            ..filter
        }
    ));
}

#[test]
fn issues_of_an_archived_project_stay_out_of_the_lists() {
    let mut s = State::mock();
    s.apply(Act::Go(Screen::Issues));
    s.apply(Act::SetFilter(Filter::default()));
    let has = |s: &State| s.pool().iter().any(|i| i.project == "checkout");
    assert!(has(&s));
    let p = s.db.projects.iter_mut().find(|p| p.id == "checkout");
    p.unwrap().archived = true;
    assert!(!has(&s));
}

#[test]
fn an_undo_brings_the_stamp_back_with_the_data() {
    let mut s = State::mock();
    let i = s.db.issues.iter().find(|i| !i.draft).unwrap();
    let (id, other) = (i.id.clone(), (i.prio + 1) % 5);
    let old = s.db.stamp.0;
    s.apply(Act::Priority(vec![id], other));
    assert_ne!(s.db.stamp.0, old);
    s.apply(Act::Undo { sure: true });
    assert_eq!(s.db.stamp.0, old);
}

/// The menu hangs on a chip of the dialog. Without the dialog it had nowhere to be drawn.
#[test]
fn a_menu_of_a_dialog_is_on_the_screen_with_it() {
    let env = rune::Env::new(true, 1.0);
    let mut ui = rune::Runtime::new(State::mock(), views::view, (1440.0, 900.0), env);
    ui.hooks.on_key_capture = Some(keys::capture);
    ui.frame(0.0);
    let click = |ui: &mut rune::Runtime<State>, x: f32, y: f32| {
        ui.pointer_down(x, y);
        ui.pointer_up(x, y);
        ui.frame(0.2);
        ui.frame(0.2);
    };
    let key = |ui: &mut rune::Runtime<State>, text: &str| {
        ui.key(rune::KeyEvent {
            key: rune::Key::Text(text.into()),
            mods: rune::Mods::default(),
        });
        ui.frame(0.2);
    };
    key(&mut ui, "c");
    let in_dialog = |ui: &rune::Runtime<State>| matches!(ui.state.ov, Some(Overlay::NewIssue));
    assert!(in_dialog(&ui));

    let (x, y) = ui.find("new-Priority").unwrap();
    click(&mut ui, x, y);
    assert!(ui.find("menu-0").is_some() && ui.find("new-title").is_some());
    // A press beside it closes the menu, not the dialog.
    click(&mut ui, 720.0, 880.0);
    assert!(in_dialog(&ui) && ui.find("menu-0").is_none());

    // A number picks and is no text for the title behind it.
    let (x, y) = ui.find("new-Priority").unwrap();
    click(&mut ui, x, y);
    key(&mut ui, "1");
    assert!(in_dialog(&ui));
    assert_eq!(
        (ui.state.draft.prio, ui.state.draft.title.text.as_str()),
        (4, "")
    );

    // So does a press on the row.
    click(&mut ui, x, y);
    let (x, y) = ui.find("menu-3").unwrap();
    click(&mut ui, x, y);
    assert!(in_dialog(&ui));
    assert_eq!(ui.state.draft.prio, 1);
}
