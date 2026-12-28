//! What a change costs. The worker keeps the parsed rows and the finished issues and touches only what
//! a change is about. Counted in rows and issues that are new objects, because time says more about the
//! machine than about the app.
use super::shown::Desk;
use super::*;

/// The window's end of a replica: what `Worker::publish` does, without a server.
struct Steps {
    store: Store,
    rows: Vec<Arc<Row>>,
    built: Built,
    db: Db,
}
/// How many rows were read again and how many issues were built again.
#[derive(Debug, PartialEq)]
struct Work {
    rows: usize,
    issues: usize,
}
impl Steps {
    fn new(store: Store) -> Self {
        let mut s = Self {
            store,
            rows: vec![],
            built: Built::default(),
            db: Db::empty(),
        };
        s.step();
        s
    }
    fn step(&mut self) -> Work {
        let view = self.store.view().unwrap();
        let news = |r: &&Arc<Row>| !self.rows.iter().any(|old| Arc::ptr_eq(old, r));
        let read = view.rows.iter().filter(news).count();
        let rows = overlay(view.rows.clone(), &view.pending);
        let db = project_rows(&rows, today(), None, &mut self.built);
        let same = |i: &&Arc<Issue>| self.db.issues.iter().any(|old| Arc::ptr_eq(old, i));
        let work = Work {
            rows: read,
            issues: db.issues.iter().filter(|i| !same(i)).count(),
        };
        assert_eq!(db, project(rows, today(), None));
        (self.rows, self.db) = (view.rows, db);
        work
    }
    fn apply(&mut self, d: Delta) -> Work {
        self.store.apply(store::MAIN, &[d], "2", "1").unwrap();
        self.step()
    }
}
fn id(kind: u32, n: u64) -> String {
    format!("{kind:08x}-0000-4000-8000-{n:012x}")
}
fn issue(n: u64, title: &str, more: Value) -> Row {
    let mut data = json!({"number": n, "title": title, "status": "todo", "priority": "medium",
        "project": P1, "assignee": U1, "updated_at": AT, "body": "Seen twice.", "labels": []});
    for (k, v) in more.as_object().into_iter().flatten() {
        data[k] = v.clone();
    }
    row("issue", &id(1, n), "1", data)
}
fn comment(n: u64, on: u64) -> Row {
    let at = format!("2026-12-{:02}T09:00:00Z", 1 + n % 26);
    let data = json!({"issue": id(1, on), "author": A1, "body": format!("Note {n}"), "at": at});
    row("comment", &id(2, n), "1", data)
}
fn blocks(n: u64, from: u64, to: u64) -> Row {
    let data =
        json!({"from": id(1, from), "to": id(1, to), "relation": "blocks", "removed": n % 7 == 0});
    row("issue_relation", &id(3, n), "1", data)
}
fn filled(n: u64) -> Vec<Row> {
    let mut all = rows();
    all.extend((100..100 + n).map(|k| issue(k, &format!("Issue {k}"), json!({}))));
    all.extend((0..n * 3 / 5).map(|k| comment(k, 100 + k * 7 % n)));
    all.extend((1..n / 30).map(|k| blocks(k, 100 + k, 101 + k)));
    all
}

#[test]
fn a_change_costs_what_it_changes() {
    for n in [50, 5000] {
        let mut store = Store::open(None).unwrap();
        store.replace(store::MAIN, &filled(n), "1", "1").unwrap();
        let mut s = Steps::new(store);
        let one = |rows, issues| Work { rows, issues };
        assert_eq!(s.step(), one(0, 0), "nothing happened");
        let title = issue(140, "Another title", json!({}));
        assert_eq!(s.apply(Delta::Upsert(title)), one(1, 1), "a title");
        let said = comment(90_000, 140);
        assert_eq!(s.apply(Delta::Upsert(said)), one(1, 1), "a comment");
        let new = issue(90_000, "New", json!({"parent": id(1, 141)}));
        assert_eq!(
            s.apply(Delta::Upsert(new)),
            one(1, 2),
            "a new part of an issue"
        );
        let (kind, gone) = ("comment".into(), id(2, 90_000));
        let gone = Delta::Remove { kind, id: gone };
        assert_eq!(s.apply(gone), one(0, 1), "a comment that goes");
        // Our own write: first on its way, then with its receipt.
        let input = json!({"id": id(1, 142), "expected": "1", "patch": {"title": "Mine"}});
        let write = Pending {
            key: "mine".into(),
            op: "issue.update".into(),
            input,
            base_rev: "1".into(),
        };
        s.store.push(&write).unwrap();
        assert_eq!(s.step(), one(0, 1), "a write on its way");
        let on = id(1, 142);
        let result = Some((&*on, "1", "2"));
        s.store.settle("mine", None, result).unwrap();
        assert_eq!(s.step(), one(1, 1), "its receipt");
        // An undo step keeps the row it changed and shares all others.
        let before = s.db.clone();
        s.db.issue_mut("Z-143").unwrap().prio = 4;
        s.db.derive();
        let own = before.issues.iter().zip(&s.db.issues);
        assert_eq!(own.filter(|(a, b)| !Arc::ptr_eq(a, b)).count(), 1);
    }
}

/// Whatever happens to a replica, the window gets step by step what a new start would build.
/// `Steps::step` compares the two every time.
#[test]
fn step_by_step_comes_out_like_a_new_start() {
    for seed in 1..=12u64 {
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = move |n: u64| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            r % n
        };
        let device = Device::new("https://z.example");
        let path = device.0.join("replica.sqlite3");
        let open = || Store::open(Some(&path)).unwrap();
        let mut store = open();
        store.replace(store::MAIN, &filled(30), "1", "1").unwrap();
        let mut s = Steps::new(store);
        for turn in 0..150u64 {
            let (a, b) = (100 + next(34), 100 + next(34));
            let write = |op: &str, input: Value| Pending {
                key: format!("w{turn}"),
                op: op.into(),
                input,
                base_rev: "1".into(),
            };
            let delta = match next(16) {
                0 | 1 => issue(a, &format!("Title {turn}"), json!({"parent": id(1, b)})),
                // The number comes later, and can be another one.
                2 => {
                    let number = [Value::Null, json!(a + 500)][next(2) as usize].clone();
                    issue(a, "New", json!({"number": number}))
                }
                3 | 4 => comment(next(40), a),
                5 => blocks(next(20), a, b),
                6 => {
                    let mut known = rows().swap_remove(next(3) as usize);
                    known.data["name"] = json!(format!("Name {turn}"));
                    known
                }
                7 => {
                    let mut d = json!({"op": "issue.create", "author": A1});
                    d["state"] = json!(["pending", "accepted"][next(2) as usize]);
                    d["input"] = json!({"id": id(5, a), "fields": {"title": "Suggested"}});
                    row("proposal", &id(4, a), "1", d)
                }
                8 | 9 => {
                    let (kind, n) = [
                        ("issue", a),
                        ("comment", next(40)),
                        ("issue_relation", next(20)),
                    ][next(3) as usize];
                    let at = ["issue", "comment", "issue_relation"]
                        .iter()
                        .position(|k| *k == kind);
                    let id = id(at.unwrap() as u32 + 1, n);
                    s.apply(Delta::Remove {
                        kind: kind.into(),
                        id,
                    });
                    continue;
                }
                10 => {
                    let patch = json!({"title": format!("Mine {turn}"), "parent": id(1, b)});
                    let input = json!({"id": id(1, a), "expected": "1", "patch": patch});
                    s.store.push(&write("issue.update", input)).unwrap();
                    s.step();
                    continue;
                }
                11 => {
                    let input =
                        json!({"id": id(6, turn), "mode": "commit", "fields": {"title": "Mine"}});
                    s.store.push(&write("issue.create", input)).unwrap();
                    s.step();
                    continue;
                }
                12 | 13 => {
                    // The oldest write gets its receipt, or the server refuses it.
                    let Some(p) = s.store.pending().unwrap().into_iter().next() else {
                        continue;
                    };
                    if next(2) == 0 {
                        s.store
                            .settle(&p.key, None, Some((p.subject(), "1", "1")))
                            .unwrap();
                    } else {
                        let no = json!({"code": "stale_revision"});
                        s.store.conflict(&p, &no).unwrap();
                    }
                    s.step();
                    continue;
                }
                14 => {
                    // Another window of the same person.
                    let theirs = Delta::Upsert(issue(a, &format!("Theirs {turn}"), json!({})));
                    open().apply(store::MAIN, &[theirs], "2", "1").unwrap();
                    s.step();
                    continue;
                }
                _ => {
                    let was = s.store.rows().unwrap();
                    s = Steps::new(open());
                    assert_eq!(s.rows, was, "a new start reads what was in memory");
                    continue;
                }
            };
            s.apply(Delta::Upsert(delta));
        }
        assert_eq!(s.rows, open().rows().unwrap());
    }
}

/// The worker says after every round how it stands with the server. Only news is a reason to draw.
#[test]
fn an_unchanged_link_draws_nothing() {
    let mut d = Desk::new("i1");
    let mut round = |offline, queued, closed| {
        let link = News::Link {
            offline,
            queued,
            unconfirmed: false,
        };
        for n in [link, News::VaultUnavailable(closed)] {
            d.tell_at(n, Frame::default());
        }
        d.ui.state.hear()
    };
    round(false, 0, false);
    assert!(!round(false, 0, false));
    assert!(round(false, 1, false));
    assert!(round(true, 1, false));
    assert!(!round(true, 1, false));
    assert!(round(true, 1, true));
}
