//! The order of the server, what a move sends, and views that name something archived.
use super::*;
use crate::model::Filter;
use crate::state::Screen;
use crate::state::lists::{Do, Over};

const IDS: [&str; 4] = ["a", "b", "c", "d"];

fn issue(id: &str, number: u32, position: f64) -> Row {
    let data = json!({"number": number, "title": id, "status": "todo", "priority": "high",
        "position": position});
    row("issue", id, "1", data)
}
/// Four issues in the order a, b, c, d. Their numbers run the other way, and one stands on zero.
fn four() -> Vec<Row> {
    let at = [-1.5, 0.0, 0.25, 7.0];
    let all = IDS.iter().zip(at).zip((1..5).rev());
    all.map(|((id, at), n)| issue(id, n, at)).collect()
}
fn db(rows: Vec<Row>) -> Db {
    super::project(rows, today(), None)
}
fn titles(db: &Db) -> Vec<&str> {
    db.issues.iter().map(|i| i.title.as_str()).collect()
}
fn patch(id: &str, patch: Value) -> Pending {
    Pending {
        key: format!("{id}{patch}"),
        op: "issue.update".into(),
        input: json!({"id": id, "expected": "1", "patch": patch}),
        base_rev: "1".into(),
    }
}
/// A window on these rows, and the end where its writes come out.
fn window(rows: Vec<Row>) -> (State, chan::UnboundedReceiver<Cmd>) {
    let (tx, cmds) = chan::unbounded_channel();
    let (_, rx) = mpsc::channel();
    let mut s = State::live(Handle {
        origin: String::new(),
        agents: None,
        legacy: vec![],
        tx,
        rx,
        sent: 0,
        frame: Frame::default(),
        hurry: Arc::new(Notify::new()),
        reported_stop: false,
    });
    s.db = db(rows);
    s.apply(Act::Go(Screen::Issues));
    s.apply(Act::View("All".into()));
    (s, cmds)
}
/// The patches that left, with the issue each one is for.
fn sent(cmds: &mut chan::UnboundedReceiver<Cmd>) -> Vec<(String, Value)> {
    let mut all = vec![];
    while let Ok(cmd) = cmds.try_recv() {
        if let Cmd::Write(p, ..) = cmd {
            all.push((p.subject().to_owned(), p.input["patch"].clone()));
        }
    }
    all
}

#[test]
fn issues_stand_by_priority_then_place_then_number() {
    let mut rows = four();
    rows.push(issue("e", 9, 0.25));
    rows.push(issue("f", 8, 99.0));
    rows[5].data["priority"] = json!("urgent");
    rows.reverse();
    let (s, _) = window(rows);
    let want = ["f", "a", "b", "c", "e", "d"];
    assert_eq!(titles(&s.db), want);
    let shown: Vec<&str> = s.ordered().iter().map(|i| i.title.as_str()).collect();
    assert_eq!(shown, want);
}

#[test]
fn a_move_names_its_neighbour() {
    let id = |s: &State, title: &str| {
        let i = s.db.issues.iter().find(|i| i.title == title);
        i.unwrap().id.clone()
    };
    let go = |held: &[&str], over: &str, low: bool| {
        let (mut s, mut cmds) = window(four());
        let held: Vec<String> = held.iter().map(|t| id(&s, t)).collect();
        let aim = s.aim(&held, &Over::Issue(id(&s, over), low)).unwrap();
        s.apply(aim.act);
        let shown: String = s.ordered().iter().map(|i| i.title.as_str()).collect();
        (shown, sent(&mut cmds))
    };
    let after = |id: &str, a: &str| (id.to_owned(), json!({"after": a}));
    let first = |id: &str| (id.to_owned(), json!({"first": true}));
    assert_eq!(
        go(&["d"], "b", false),
        ("adbc".into(), vec![after("d", "a")])
    );
    assert_eq!(
        go(&["a"], "d", true),
        ("bcda".into(), vec![after("a", "d")])
    );
    assert_eq!(go(&["c"], "a", false), ("cabd".into(), vec![first("c")]));
    // Several stay together, each behind the one before it.
    let both = vec![first("c"), after("d", "c")];
    assert_eq!(go(&["c", "d"], "a", false), ("cdab".into(), both));
}

#[test]
fn nothing_moves_behind_an_issue_the_server_does_not_know() {
    let (mut s, mut cmds) = window(four());
    let ids: Vec<String> = s.order();
    s.db.issues
        .iter_mut()
        .find(|i| i.id == ids[0])
        .unwrap()
        .remote = None;
    for (who, after) in [(&ids[3], &ids[0]), (&ids[0], &ids[3])] {
        s.apply(Act::Lists(Do::Place(
            vec![who.clone()],
            Some(after.clone()),
        )));
        assert_eq!(s.order(), ids);
        assert!(sent(&mut cmds).is_empty());
    }
}

/// A list that leaves issues out still names the true neighbour, so it lands where the line was.
#[test]
fn a_filtered_list_moves_past_nothing_it_does_not_show() {
    let mut rows = four();
    for n in [1, 3] {
        rows[n].data["scope"] = json!("private");
    }
    let (mut s, mut cmds) = window(rows);
    let private = Filter {
        private: true,
        ..Filter::default()
    };
    s.apply(Act::SetFilter(private));
    // Shown are b and d. Above b, but behind a, which is not in this list.
    let ids = s.order();
    let aim = s.aim(&ids[1..], &Over::Issue(ids[0].clone(), false));
    s.apply(aim.unwrap().act);
    assert_eq!(sent(&mut cmds), [("d".to_owned(), json!({"after": "a"}))]);
}

#[test]
fn a_waiting_move_holds_its_place() {
    let order = |queue: &[Pending]| titles(&db(overlay(four(), queue))).concat();
    assert_eq!(order(&[patch("d", json!({"after": "a"}))]), "adbc");
    assert_eq!(order(&[patch("d", json!({"first": true}))]), "dabc");
    let two = [
        patch("d", json!({"first": true})),
        patch("c", json!({"after": "d"})),
    ];
    assert_eq!(order(&two), "dcab");
    // The neighbour is gone: it stays where it was until the server says where it goes.
    assert_eq!(order(&[patch("a", json!({"after": "gone"}))]), "abcd");
    // Without a neighbour it only says that somebody moved it, not that it went to the top.
    assert_eq!(order(&[patch("d", json!({"after": null}))]), "abcd");
}

#[test]
fn a_view_stays_narrow_without_the_names() {
    let of = |filter: Value| {
        let mut rows = four();
        rows[0].data["labels"] = json!(["l1"]);
        rows.push(row("label", "l1", "1", json!({"name": "Bug"})));
        rows.push(row(
            "saved_view",
            "v",
            "1",
            json!({"name": "V", "filter": filter, "layout": "list", "visibility": "workspace"}),
        ));
        window(rows).0
    };
    let known = of(json!({"labels": ["l1"]}));
    assert_eq!(known.db.views[0].filter.label.as_deref(), Some("Bug"));
    for (filter, chip) in [
        (json!({"labels": ["archived-id"]}), "Label: archived"),
        (json!({"project": "hidden-id"}), "Project: not available"),
        (json!({"assignee": "gone-id"}), "Assignee: not available"),
    ] {
        let mut s = of(filter);
        s.apply(Act::View("v".into()));
        assert_eq!(s.filter_names(), [chip]);
        assert!(s.pool().is_empty(), "{chip} shows {:?}", s.order());
        assert!(!s.can_save_view(), "{chip}");
    }
    // Written back, the id is still the one it was.
    let s = of(json!({"labels": ["archived"]}));
    let input = view_input("V", &s.db.views[0].filter, false, &s.db);
    assert_eq!(input["filter"], json!({"labels": ["archived"]}));
}

#[test]
fn an_order_is_set_only_where_priority_sorts() {
    let (mut s, mut cmds) = window(four());
    s.apply(Act::Lists(Do::Sort(crate::state::lists::Sort::Newest)));
    let ids = s.order();
    assert!(
        s.aim(&ids[..1], &Over::Issue(ids[2].clone(), true))
            .is_none()
    );
    assert!(sent(&mut cmds).is_empty());
}
