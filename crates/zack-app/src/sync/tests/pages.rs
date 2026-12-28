//! Words typed into a page, and everything that can happen before they are saved.
use super::*;
use crate::document::edit::{Caret, Spot};
use crate::state::wiki::Do;

/// Types at the start of the page, a moment before the window would save it.
fn type_words(ui: &mut Window, text: &str) {
    ui.update(|s, tx| {
        s.run(Act::OpenPage("payments".into()), tx);
        let spot = Spot::from(s.wiki.ed.doc.blocks[0].id);
        s.wiki.ed.place(Caret::at(spot.block, 0));
        s.wiki.ed.field(spot).unwrap().insert(text);
        s.wiki_typed(spot, tx);
    });
    assert!(ui.state.wiki_unsaved());
}
fn shows(s: &State, text: &str) -> bool {
    s.db.page("payments").is_some_and(|p| p.md.contains(text))
}
fn sign_out(fake: &Mutex<Fake>, ui: &mut Window) {
    deny(fake, "", 401, "unauthenticated");
    round_now(ui);
}
/// Everything of pages on this disk that no server has, as `zack-app --unsent` finds it.
fn on_disk(device: &Device) -> Vec<String> {
    let path = device.0.join("replica.sqlite3");
    let queued = store::unsent(&path).unwrap().into_iter().map(|p| p.input);
    let refused = store::refused(&path).unwrap();
    queued
        .chain(refused.into_iter().map(|mut c| c.1["input"].take()))
        .filter_map(|v| v["markdown"].as_str().map(String::from))
        .collect()
}

/// The login ends before the page was saved. Nobody else sees the words, and their writer finds them
/// again in the same window and after a restart.
#[test]
fn a_lock_keeps_the_words_of_a_page_for_their_writer() {
    for restart in [false, true] {
        let (fake, device, mut ui) = open_window();
        let origin = device.login().origin;
        type_words(&mut ui, "Typed ");
        sign_out(&fake, &mut ui);
        wait(&mut ui, "the lock", |s| s.locked.is_some());
        assert_closed(&mut ui, SIGNED_OUT);
        assert!(!words(&mut ui).iter().any(|w| w.contains("Typed")));
        assert!(on_disk(&device).iter().any(|w| w.starts_with("Typed ")));
        if restart {
            drop(ui);
            let who = ("other-token".to_string(), [1, 9, 9]);
            fake.lock().unwrap().who.extend([who]);
            device.sign_in_as(&origin, "other-token", [1, 9, 9]);
            let refused = device.start().err().unwrap();
            assert!(refused.contains("belongs to another login"), "{refused}");
            device.sign_in(&origin, "old-token");
            ui = window(&device);
        }
        // Signed in again, but the server takes no edit yet.
        {
            let mut f = fake.lock().unwrap();
            f.denied.clear();
            f.down = true;
        }
        round_now(&mut ui);
        wait(&mut ui, "the words", |s| shows(s, "Typed "));
        fake.lock().unwrap().down = false;
        round_now(&mut ui);
        wait(&mut ui, "the save", |_| {
            let f = fake.lock().unwrap();
            let mut saves = f.seen.iter().filter(|s| s.line.contains("page.save"));
            saves.any(|s| s.body["markdown"].as_str().unwrap().starts_with("Typed "))
        });
    }
}

/// The profile file names somebody else in the moment the page is saved.
#[test]
fn a_page_saved_under_another_login_stays_with_its_writer() {
    let (fake, device, mut ui) = open_window();
    let origin = device.login().origin;
    fake.lock().unwrap().down = true;
    let who = ("other-token".to_string(), [1, 9, 9]);
    fake.lock().unwrap().who.extend([who]);
    type_words(&mut ui, "Typed ");
    device.sign_in_as(&origin, "other-token", [1, 9, 9]);
    ui.update(|s, _| s.wiki_save());
    wait(&mut ui, "the lock", |s| s.locked.is_some());
    assert_closed(&mut ui, MISMATCH);
    assert!(on_disk(&device).iter().any(|w| w.starts_with("Typed ")));
    let sent = posts(&fake);
    assert!(sent.iter().all(|p| p.0 != "Bearer other-token"), "{sent:?}");
}

/// No room: the login ended and the page stays on screen until its words are on the disk. The same for
/// an edit that already waits for a person.
#[test]
fn a_lock_clears_no_page_the_disk_refuses() {
    for waits in [false, true] {
        let (fake, device, mut ui) = open_window();
        if waits {
            deny(&fake, "page.save", 400, "invalid_state");
            type_words(&mut ui, "First ");
            ui.update(|s, _| s.wiki_save());
            wait(&mut ui, "the refusal", |s| s.kept().is_some());
            fake.lock().unwrap().denied.clear();
        }
        let disk = full_disk(&device);
        type_words(&mut ui, "Typed ");
        sign_out(&fake, &mut ui);
        let start = Instant::now();
        let until = |ui: &mut Window, f: &dyn Fn(&State) -> bool| {
            while !f(&ui.state) {
                assert!(start.elapsed() < Wait::from_secs(20), "never");
                ui.update(|s, tx| {
                    s.poll(start.elapsed().as_secs_f64(), tx);
                });
                std::thread::sleep(Wait::from_millis(5));
            }
        };
        until(&mut ui, &|s| {
            toasted(s, SIGNED_OUT) && toasted(s, "disk space")
        });
        // Longer than it takes to try again.
        let more = start.elapsed() + Wait::from_secs(3);
        until(&mut ui, &|s| {
            assert!(s.locked.is_none());
            assert!(s.wiki.ed.doc.markdown().starts_with("Typed "));
            start.elapsed() > more
        });
        assert!(ui.state.keep_text().is_err());
        disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
            .unwrap();
        until(&mut ui, &|s| s.locked.is_some());
        assert!(!words(&mut ui).iter().any(|w| w.contains("Typed")));
        assert!(on_disk(&device).iter().any(|w| w.starts_with("Typed ")));
    }
}

/// The disk refuses the last word, and somebody closes the window or ends the app. Both wait until the
/// word is on the disk.
#[test]
fn a_window_stays_while_the_disk_refuses_the_last_word() {
    use rune::{QuitReason::*, QuitResponse};
    let (_fake, device, mut ui) = open_window();
    let disk = full_disk(&device);
    type_words(&mut ui, "Typed ");
    for why in [User, Update, SessionEnd, User] {
        assert_eq!(leave(&mut ui, why).1, QuitResponse::Defer);
    }
    assert!(toasted(&ui.state, "The window stays open"));
    assert!(ui.state.wiki.ed.doc.markdown().starts_with("Typed "));
    disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
        .unwrap();
    assert_eq!(quit(&mut ui).1, QuitResponse::Quit);
    drop(ui);
    assert!(on_disk(&device).iter().any(|w| w.starts_with("Typed ")));
}

/// What a person decided about a page is on the disk before the window goes, like every other change:
/// behind a question a closed window has asked, and while another request is on its way.
#[test]
fn a_window_that_goes_leaves_every_choice_about_a_page_on_the_disk() {
    for closed in [true, false] {
        for drops in [true, false] {
            let what = format!("closed: {closed}, drops: {drops}");
            let (fake, device, mut ui) = open_window();
            let k = refused_page(&fake, &mut ui);
            if closed {
                sign_out(&fake, &mut ui);
                wait(&mut ui, "the lock", |s| s.locked.is_some());
            }
            fake.lock().unwrap().hang = Some("");
            round_now(&mut ui);
            wait(&mut ui, "a request without an answer", |_| {
                !fake.lock().unwrap().hung.is_empty()
            });
            assert!(on_disk(&device)[0].starts_with("Typed "), "{what}");
            let mut k = k.clone();
            k.mine.md = "Later words".into();
            ui.update(|s, _| s.live.as_mut().unwrap().page(choice(k, drops)));
            let (took, answer) = quit(&mut ui);
            assert_eq!(answer, rune::QuitResponse::Quit, "{what}");
            assert!(took < Wait::from_secs(2), "{what}");
            let left: &[&str] = if drops { &[] } else { &["Later words"] };
            assert_eq!(on_disk(&device), left, "{what}");
        }
    }
}
/// The disk does not take the choice. Whoever leaves right after it hears that, and nothing is lost.
#[test]
fn a_choice_about_a_page_the_disk_refuses_is_told() {
    let (fake, device, mut ui) = open_window();
    let k = refused_page(&fake, &mut ui);
    let page = k.page.clone();
    let disk = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    disk.execute_batch(
        "CREATE TRIGGER e BEFORE DELETE ON conflicts BEGIN SELECT RAISE(ABORT,'full'); END;",
    )
    .unwrap();
    ui.update(|s, tx| s.run(Act::Wiki(Do::DropLost(page)), tx));
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Defer);
    assert!(toasted(&ui.state, "disk space"), "{:?}", ui.state.toast);
    assert!(on_disk(&device)[0].starts_with("Typed "));
    assert!(ui.state.wiki.kept.contains_key(&k.page));
    assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
}
/// An edit of the page that the server refused.
fn refused_page(fake: &Mutex<Fake>, ui: &mut Window) -> Kept {
    deny(fake, "page.save", 400, "invalid_state");
    type_words(ui, "Typed ");
    ui.update(|s, _| s.wiki_save());
    wait(ui, "the refusal", |s| s.kept().is_some());
    fake.lock().unwrap().denied.clear();
    ui.state.kept().unwrap().clone()
}
fn choice(k: Kept, drops: bool) -> PageCmd {
    if drops {
        PageCmd::Settle {
            page: k.page,
            key: k.key,
        }
    } else {
        PageCmd::Keep(k)
    }
}

/// The disk refuses the last word, and somebody signs in again over the open page. The new login waits
/// for the word.
#[test]
fn a_new_login_replaces_no_page_the_disk_refuses() {
    use crate::signin::Step;
    let (_fake, device, mut ui) = open_window();
    let disk = full_disk(&device);
    type_words(&mut ui, "Typed ");
    let login = device.login();
    ui.update(|s, _| {
        s.welcome = State::welcome(Some(login.origin.clone()), None).welcome;
        s.signed_in(|| panic!("opened"), &[], None);
    });
    let step = ui.state.welcome.as_ref().map(|w| w.step.clone());
    assert!(
        matches!(&step, Some(Step::Failed(why)) if why.contains("disk space")),
        "{step:?}"
    );
    assert!(ui.state.wiki.ed.doc.markdown().starts_with("Typed "));
    disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
        .unwrap();
    ui.update(|s, _| s.keep_text().unwrap());
    assert!(on_disk(&device).iter().any(|w| w.starts_with("Typed ")));
}

/// A full disk for a while is no reason to lose the page or to say it is saved.
#[test]
fn a_page_the_disk_refuses_is_saved_once_there_is_room() {
    let (fake, device, mut ui) = open_window();
    let disk = full_disk(&device);
    type_words(&mut ui, "Typed ");
    ui.update(|s, _| s.wiki_save());
    wait(&mut ui, "the reason", |s| toasted(s, "disk space"));
    round_now(&mut ui);
    wait(&mut ui, "a new list", |s| s.queued == 1);
    assert!(shows(&ui.state, "Typed ") && on_disk(&device).is_empty());
    disk.execute_batch("DROP TRIGGER full").unwrap();
    round_now(&mut ui);
    wait(&mut ui, "the save", |s| s.queued == 0);
    let f = fake.lock().unwrap();
    assert!(f.seen.iter().any(|s| s.line.contains("page.save")));
}

/// An edit of the page "payments" against its first revision.
fn edit(key: &str, from: &str, to: &str) -> Pending {
    let page = |md: &str| json!({"slug": "payments", "title": "Payments", "markdown": md});
    let mut input = page(to);
    input["base"] = page(from);
    input["id"] = json!(uuid::Uuid::from_u128(9));
    input["expected"] = json!("1");
    Pending {
        key: key.into(),
        op: "page.save".into(),
        input,
        base_rev: "1".into(),
    }
}
fn row_of(p: &Pending, rev: &str, md: &str) -> Row {
    Row {
        kind: "page".into(),
        id: p.subject().into(),
        rev: rev.into(),
        data: json!({"slug": "payments", "title": "Payments", "markdown": md}),
    }
}

/// Two programs with one replica. The first sends an edit, the second writes on in it before the
/// answer is there: only what was sent is done.
#[test]
fn the_queue_lets_go_of_nothing_that_was_not_sent() {
    let device = Device::new("https://z.example");
    let path = device.0.join("replica.sqlite3");
    let open = || store::Store::open(Some(&path)).unwrap();
    let (mut first, mut second) = (open(), open());
    let sent = edit("a", "base", "base one");
    let was = sent.input["base"].clone();
    let row = row_of(&sent, "2", "theirs\n\nbase one");
    first.push(&sent).unwrap();
    second
        .work(sent.subject(), |w| {
            w.queue[0].write.input["markdown"] = json!("base one two");
        })
        .unwrap();
    first
        .settle_page(&sent, None, &was, Some(&row), |_| {})
        .unwrap();
    let left = first.pending().unwrap();
    assert_eq!(left.len(), 1);
    assert_ne!(left[0].key, "a", "the server knows that request");
    assert_eq!(left[0].input["markdown"], "base one two");
    assert_eq!(left[0].input["base"], was);
    assert_eq!(first.rows().unwrap(), [Arc::new(row)]);
}

/// The program ends, or the disk is full, in the middle of a step: either all of it happened or
/// nothing did.
#[test]
fn a_page_is_never_between_two_places() {
    let device = Device::new("https://z.example");
    let path = device.0.join("replica.sqlite3");
    let mut s = store::Store::open(Some(&path)).unwrap();
    let (first, next) = (edit("a", "base", "mine"), edit("b", "mine", "mine too"));
    let rows = [row_of(&first, "1", "base")];
    s.replace(store::MAIN, &rows, "1", "1").unwrap();
    for p in [&first, &next] {
        s.push(p).unwrap();
    }
    let look = |s: &store::Store| {
        (
            s.pending().unwrap(),
            s.conflicts().unwrap(),
            s.rows().unwrap(),
        )
    };
    let before = look(&s);
    let disk = rusqlite::Connection::open(&path).unwrap();
    let new = row_of(&first, "2", "mine");
    for (step, on) in [
        ("keep", "INSERT ON conflicts"),
        ("keep", "DELETE ON pending"),
        ("settle", "DELETE ON pending"),
        ("settle", "UPDATE ON pending"),
    ] {
        disk.execute_batch(&format!(
            "CREATE TRIGGER stop BEFORE {on} BEGIN SELECT RAISE(ABORT,'stop'); END"
        ))
        .unwrap();
        let keep = |w: &mut store::Work| {
            let q = w.queue.remove(0);
            w.kept.push(store::Held {
                key: q.write.key,
                input: q.write.input,
                remote: json!({}),
            });
        };
        let later = |w: &mut store::Work| w.queue[1].write.base_rev = "2".into();
        let was = first.input["base"].clone();
        let failed = match step {
            "keep" => s.work(first.subject(), keep).is_err(),
            _ => s
                .settle_page(&first, None, &was, Some(&new), later)
                .is_err(),
        };
        assert!(failed, "{step} {on}");
        assert_eq!(look(&s), before, "{step} {on}");
        disk.execute_batch("DROP TRIGGER stop").unwrap();
    }
}

/// A kept edit and one that was written behind it, on the disk of a program that ended there. Whoever
/// opens it again finds both as one, from the oldest base to the newest words, and nothing is sent.
#[test]
fn what_was_written_behind_a_kept_edit_belongs_to_it() {
    for (one, two, all) in [
        ("P0_A||P1_A||P2", "P0_A||P1_A||P2_B", "P0_A||P1_A||P2_B"),
        ("P0_A||P1_A||P2", "P0_A||P1_AB||P2", "P0_A||P1_AB||P2"),
    ] {
        let [base, one, two, all] = ["P0||P1||P2", one, two, all].map(|s| s.replace("||", "\n\n"));
        let (fake, device, ui) = open_window();
        drop(ui);
        let mut s = store::Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
        let first = edit("a", &base, &one);
        s.push(&edit("b", &one, &two)).unwrap();
        s.work(first.subject(), |w| {
            w.kept.push(store::Held {
                key: "a".into(),
                input: first.input.clone(),
                remote: json!({"code": "stale_revision"}),
            });
        })
        .unwrap();
        drop(s);
        let mut ui = window(&device);
        wait(&mut ui, "the edit", |s| {
            let own = s.wiki.kept.values().next();
            s.queued == 0 && own.is_some_and(|k| k.mine.md == all && k.base.md == base)
        });
        assert_eq!(ui.state.wiki.kept.len(), 1);
        let f = fake.lock().unwrap();
        assert!(!f.seen.iter().any(|s| s.line.contains("page.save")));
        drop(f);
        assert_eq!(on_disk(&device), [all]);
    }
}
/// The server refused to put a page away that has a kept edit. Those are two things: the edit stays the
/// one the window knows, and whoever tries the archive again does not take the words along.
#[test]
fn a_refused_archive_is_no_part_of_a_kept_edit() {
    for again in ["edit", "archive"] {
        let mut s = store::Store::open(None).unwrap();
        let words = edit("words", "A", "A1");
        s.work(words.subject(), |w| {
            w.kept.push(store::Held {
                key: "words".into(),
                input: words.input.clone(),
                remote: json!({"message": "An agent has to say what supports it"}),
            });
        })
        .unwrap();
        let mut away = edit("away", "A", "A");
        away.input["archived"] = json!(true);
        s.push(&away).unwrap();
        s.conflict(&away, &json!({"code": "invalid_input"}))
            .unwrap();
        let keys = |s: &mut store::Store| {
            s.work(words.subject(), |w| {
                let keys = |l: &[store::Held]| l.iter().map(|k| k.key.clone()).collect::<Vec<_>>();
                (keys(&w.kept), keys(&w.other))
            })
            .unwrap()
        };
        let both = (vec!["words".to_string()], vec!["away".to_string()]);
        assert_eq!(keys(&mut s), both);
        let mut new = if again == "edit" {
            words.clone()
        } else {
            away.clone()
        };
        let old = std::mem::replace(&mut new.key, "new".into());
        new.input["evidence"] = json!({"note": "n", "source_ref": "Z-1"});
        let (_cmds, cmds) = chan::unbounded_channel();
        let (login, hurry) = (
            Device::new("http://127.0.0.1:9").login(),
            Arc::new(Notify::new()),
        );
        let wake = Box::new(|| {});
        let mut w = Worker::new(
            login,
            reqwest::Client::new(),
            s,
            mpsc::channel().0,
            wake,
            cmds,
            hurry,
        );
        w.queue_page(&new, Some(&old), &crate::sync::Seen::default())
            .unwrap();
        let left = match again {
            "edit" => (vec![], both.1),
            _ => (both.0, vec![]),
        };
        assert_eq!(keys(&mut w.store), left, "{again}");
        assert!(w.store.pending().unwrap().iter().any(|p| p.key == "new"));
    }
}

/// Any number of edits, kept or waiting, in one window or two: together they have every word.
#[test]
fn work_on_a_page_becomes_one_edit_with_every_word() {
    let held = |p: &Pending| store::Held {
        key: p.key.clone(),
        input: p.input.clone(),
        remote: json!({"code": "stale_revision"}),
    };
    let md = |s: &str| s.replace("||", "\n\n");
    for (kept, queue, mine) in [
        // One after the other.
        (&[("A", "A1")][..], &[("A1", "A12")][..], "A12"),
        (&[("A", "A1"), ("A1", "A12")], &[], "A12"),
        // Written by another window, which did not know of the first.
        (
            &[("A||B||C", "A1||B||C")],
            &[("A||B||C", "A||B||C2")],
            "A1||B||C2",
        ),
        (&[("A||B", "A1||B")], &[("A||B", "A2||B")], "A2||A1||B"),
        // A line that was there already, once more.
        (
            &[("A||M||B", "A||M||B||B")],
            &[("A||M||B", "A1||M||B")],
            "A1||M||B||B",
        ),
        // Typed back to what it was before the second edit.
        (&[("A", "A1")], &[("A1", "A12"), ("A12", "A1")], "A1"),
    ] {
        let mut s = store::Store::open(None).unwrap();
        let of = |(n, (from, to)): (usize, &(&str, &str))| edit(&n.to_string(), &md(from), &md(to));
        for p in queue.iter().enumerate().map(of) {
            s.push(&p).unwrap();
        }
        let list: Vec<_> = kept.iter().enumerate().map(of).collect();
        let id = list[0].subject().to_string();
        s.work(&id, |w| w.kept.extend(list.iter().map(held)))
            .unwrap();
        // A proof, a move and an archive are no words that could become part of another edit.
        let mut others = [
            edit("p", "A", "A!"),
            edit("m", "A", "A"),
            edit("x", "A", "A"),
        ];
        others[0].input["evidence"] = json!({"source_ref": "Z-1", "note": ""});
        others[1].input["slug"] = json!("elsewhere");
        others[2].input["archived"] = json!(true);
        for p in &others {
            s.push(p).unwrap();
        }
        s.work(&id, |w| w.fold()).unwrap();
        let all = s.conflicts().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].1["input"]["markdown"], md(mine));
        assert_eq!(all[0].1["input"]["base"]["markdown"], md(kept[0].0));
        let left = s.pending().unwrap();
        let left: Vec<_> = left.iter().map(|p| &*p.key).collect();
        assert_eq!(left, ["p", "m", "x"]);
        // Typed back to the beginning: nothing waits any more.
        s.push(&edit("back", &md(mine), &md(kept[0].0))).unwrap();
        assert!(s.work(&id, |w| w.fold()).unwrap());
        assert!(s.conflicts().unwrap().is_empty());
    }
}

/// Words of a page that is gone become a new one. Until the server has that, the kept edit is the one
/// place where they are, whether the program ends in between or the server refuses the page.
#[test]
fn rescued_words_are_neither_lost_nor_there_twice() {
    for refused in [false, true] {
        let (fake, device, ui) = open_window();
        drop(ui);
        let mut lost = edit("a", "old", "500 rescued words");
        lost.input["id"] = json!(uuid::Uuid::from_u128(77));
        let page = lost.subject().to_string();
        let mut s = store::Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
        s.work(&page, |w| {
            w.kept.push(store::Held {
                key: "a".into(),
                input: lost.input.clone(),
                remote: json!({"code": "not_found"}),
            });
        })
        .unwrap();
        drop(s);
        let mut ui = window(&device);
        wait(&mut ui, "the edit", |s| {
            s.wiki.kept.contains_key(&page) && s.queued == 0 && !s.offline
        });
        fake.lock().unwrap().down = true;
        ui.update(|s, tx| s.run(Act::Wiki(Do::SaveLost(page.clone())), tx));
        ui.update(|s, _| s.keep_text().unwrap());
        // Written on in the new page before it is anywhere.
        ui.update(|s, tx| {
            let spot = Spot::from(s.wiki.ed.doc.blocks[0].id);
            s.wiki.ed.place(Caret::at(spot.block, usize::MAX));
            s.wiki.ed.field(spot).unwrap().insert(" extra");
            s.wiki_typed(spot, tx);
            s.keep_text().unwrap();
        });
        drop(ui);
        let mut ui = window(&device);
        let saving = |s: &State| s.wiki.kept.get(&page).is_some_and(|k| k.saving);
        wait(&mut ui, "both", |s| {
            saving(s) && s.db.pages.iter().any(|p| p.md.contains("extra"))
        });
        ui.update(|s, tx| s.run(Act::Wiki(Do::Lost(page.clone())), tx));
        let shown = words(&mut ui);
        assert!(shown.iter().any(|w| w.contains("on its way as a new page")));
        if refused {
            deny(&fake, "page.save", 400, "invalid_state");
        }
        fake.lock().unwrap().down = false;
        round_now(&mut ui);
        let all = "500 rescued words extra";
        if refused {
            wait(&mut ui, "the refusal", |s| !saving(s) && s.queued == 0);
            assert_eq!(ui.state.wiki.kept.len(), 1);
            assert_eq!(ui.state.wiki.kept[&page].mine.md, all);
            assert_eq!(on_disk(&device), [all]);
        } else {
            wait(&mut ui, "the page", |s| {
                s.wiki.kept.is_empty() && on_disk(&device).is_empty()
            });
            let f = fake.lock().unwrap();
            let mut sent = f.seen.iter().filter(|s| s.line.contains("page.save"));
            let last = sent.next_back().unwrap();
            assert_eq!(last.body["markdown"], all);
            assert!(last.body.get("from").is_none() && last.body.get("base").is_none());
        }
    }
}

/// Each proof is about the edit it came with.
#[test]
fn two_edits_with_two_proofs_stay_two() {
    let (fake, device, mut ui) = open_window();
    fake.lock().unwrap().down = true;
    for n in ["one", "two"] {
        let mut p = edit(n, "base", n);
        p.input["evidence"] = json!({"source_ref": "Z-42", "note": n});
        ui.update(|s, _| {
            s.live
                .as_mut()
                .unwrap()
                .send("page.save", "1".into(), p.input);
        });
    }
    ui.update(|s, _| s.live.as_mut().unwrap().settle().unwrap());
    let queued = store::unsent(&device.0.join("replica.sqlite3")).unwrap();
    let said: Vec<_> = queued
        .iter()
        .map(|p| (&p.input["markdown"], &p.input["evidence"]["note"]))
        .collect();
    let [one, two] = ["one", "two"].map(|n| json!(n));
    assert_eq!(said, [(&one, &one), (&two, &two)]);
}

/// What another window hears or decides about a page is only on the disk. This one asks too, and stops
/// asking.
#[test]
fn a_question_about_a_page_is_the_same_in_every_window() {
    let (_fake, device, mut ui) = open_window();
    let refused = edit("a", "old", "Mine");
    let page = refused.subject().to_string();
    let mut s = store::Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
    s.work(&page, |w| {
        w.kept.push(store::Held {
            key: "a".into(),
            input: refused.input.clone(),
            remote: json!({"message": "Z-9 was not found"}),
        });
    })
    .unwrap();
    wait(&mut ui, "the question", |s| s.wiki.kept.contains_key(&page));
    s.work(&page, |w| w.kept.clear()).unwrap();
    wait(&mut ui, "the end of it", |s| s.not_saved().is_empty());
}

/// Both were refused, so there is one edit left. It has one source, and still every word of both.
#[test]
fn two_refused_proofs_become_one_with_every_word() {
    let proof = |source: &str, note: &str| json!({"source_ref": source, "note": note});
    for (one, two, all) in [
        (("Z-1", "First"), ("Z-1", "First"), ("Z-1", "First")),
        (
            ("Z-1", "First"),
            ("Z-1", "Second"),
            ("Z-1", "Second\n\nFirst"),
        ),
        (
            ("Z-1", "First"),
            ("Z-2", "Second"),
            ("Z-2", "Second\n\nZ-1: First"),
        ),
    ] {
        let mut s = store::Store::open(None).unwrap();
        let mut edits = [edit("a", "A", "A1"), edit("b", "A1", "A12")];
        for (p, (source, note)) in edits.iter_mut().zip([one, two]) {
            p.input["evidence"] = proof(source, note);
            s.push(p).unwrap();
            s.conflict(p, &json!({"code": "invalid_input"})).unwrap();
        }
        let kept = s.work(edits[0].subject(), |w| w.kept.clone()).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].input["markdown"], "A12");
        assert_eq!(kept[0].input["evidence"], proof(all.0, all.1));
    }
}

/// An old queue does not say what a page looked like before. The second save was written on top of the
/// first, so it follows its revision and nobody is asked.
#[test]
fn saves_from_an_old_queue_follow_each_other() {
    let (fake, device, ui) = open_window();
    drop(ui);
    let id = uuid::Uuid::from_u128(78);
    let mut s = store::Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
    for text in ["one", "one two"] {
        let input = json!({"id": id, "expected": "0", "slug": "old", "title": "Old",
            "markdown": text, "purpose": "knowledge", "scope": "workspace"});
        s.push(&Pending {
            key: text.into(),
            op: "page.save".into(),
            input,
            base_rev: "0".into(),
        })
        .unwrap();
    }
    drop(s);
    let mut ui = window(&device);
    wait(&mut ui, "both saves", |s| {
        let f = fake.lock().unwrap();
        let sent = f.seen.iter().filter(|s| s.line.contains("page.save"));
        sent.count() == 2 && s.queued == 0 && kept(&device) == (0, 0)
    });
    let f = fake.lock().unwrap();
    let sent = f.seen.iter().filter(|s| s.line.contains("page.save"));
    let sent: Vec<_> = sent
        .map(|s| [&s.body["expected"], &s.body["markdown"]])
        .collect();
    assert_eq!(sent, [["0", "one"], ["1", "one two"]]);
}

/// A page is brought up to date on this disk and goes out under a new name. If that request certainly
/// did not arrive, an undo needs no server. What another window sent may still arrive, and stays.
#[tokio::test]
async fn a_page_that_never_left_is_taken_back_here() {
    for elsewhere in [false, true] {
        let (device, fake, mut worker, other) = recovery_worker().await;
        worker.undo(vec![other.key]);
        // The other change is far enough away to be merged without a question.
        let base = "first\n\nmiddle\n\nlast";
        let mine = "first one\n\nmiddle\n\nlast";
        let mut p = edit("a", base, mine);
        p.input["purpose"] = json!("knowledge");
        p.input["scope"] = json!("workspace");
        let mut row = row_of(&p, "2", "first\n\nmiddle\n\nlast theirs");
        row.data["id"] = p.input["id"].clone();
        row.data["rev"] = json!("2");
        let news = edit("news", base, base);
        let was = news.input["base"].clone();
        let store = &mut worker.store;
        store
            .settle_page(&news, None, &was, Some(&row), |_| {})
            .unwrap();
        store.push(&p).unwrap();
        let connection = worker.login.identity().connection_id;
        let second = Store::open(Some(&device.0.join("replica.sqlite3"))).unwrap();
        if elsewhere {
            assert_eq!(second.sending(&p, "a", &connection).unwrap(), Some(true));
        }
        deny(&fake, "page.save", 429, "rate_limited");
        let done = worker.round().await;
        let refused = worker.store.conflicts().unwrap();
        assert!(!done && refused.is_empty(), "{refused:?}");
        let sent = |fake: &Mutex<Fake>| {
            let f = fake.lock().unwrap();
            let sent = f.seen.iter().filter(|s| s.line.contains("page.save"));
            sent.map(|s| s.body["markdown"].clone()).collect::<Vec<_>>()
        };
        let both = "first one\n\nmiddle\n\nlast theirs";
        let text = if elsewhere { mine } else { both };
        assert_eq!(sent(&fake), [text]);
        let marked = |w: &mut Worker| w.store.work(p.subject(), |w| w.queue[0].sent).unwrap();
        assert_eq!(marked(&mut worker), elsewhere);
        worker.undo(vec!["a".into()]);
        let left = second.pending().unwrap().len();
        assert_eq!(left, usize::from(elsewhere), "only what may have arrived");
        fake.lock().unwrap().denied.clear();
        assert!(worker.round().await);
        assert_eq!(sent(&fake).len(), 1 + usize::from(elsewhere));
    }
}

/// Everything a snapshot of the fake server has, with one page.
fn snapshot(page: &Row, restores: Option<&str>) -> (u16, Value) {
    let rows = rows();
    let objects: Vec<Value> = rows.iter().chain([page]).map(wire).collect();
    let mut all = json!({"mode": "snapshot", "objects": objects, "through": "9",
        "high_water": "9", "epoch": "1", "more": false});
    if let Some(n) = restores {
        all["restores"] = json!(n);
    }
    (200, all)
}
/// `edit` with everything the server asks for, and the page it is about at `rev`.
fn whole(key: &str, from: &str, to: &str, rev: &str, now: &str) -> (Pending, Row) {
    let mut p = edit(key, from, to);
    p.input["purpose"] = json!("knowledge");
    p.input["scope"] = json!("workspace");
    let mut data = p.input.clone();
    for k in ["base", "expected"] {
        data.as_object_mut().unwrap().remove(k);
    }
    for (k, v) in [
        ("markdown", json!(now)),
        ("rev", json!(rev)),
        ("author", json!(U1)),
        ("updated_at", json!(AT)),
        ("links", json!([])),
        ("backlinks", json!([])),
    ] {
        data[k] = v;
    }
    let row = Row {
        kind: "page".into(),
        id: p.subject().into(),
        rev: rev.into(),
        data,
    };
    (p, row)
}

/// A page was put away here, then the workspace went back to an earlier state. There the page was never
/// away, and somebody wrote in it until it had the same revision again. To take the archive back must
/// not write the old words over theirs. One case for each way to hear of the restore.
#[tokio::test]
async fn what_was_put_away_before_a_restore_is_no_base_for_anything() {
    for heard in ["snapshot", "cursor", "refusal"] {
        let (_device, fake, mut worker, other) = recovery_worker().await;
        worker.undo(vec![other.key.clone()]);
        let (mut p, row) = whole("away", "Old words", "Old words", "2", "Theirs");
        p.input["archived"] = json!(true);
        worker.store.push(&p).unwrap();
        assert!(worker.round().await);
        assert_eq!(worker.away[p.subject()]["rev"], "2", "{heard}");

        let counter = (heard == "snapshot").then_some("1");
        fake.lock().unwrap().pages = vec![snapshot(&row, counter)];
        match heard {
            // A snapshot has no epoch to continue from.
            "cursor" => deny(&fake, "&epoch=", 410, "cursor_expired"),
            "refusal" => {
                deny(&fake, "issue.update", 410, "cursor_expired");
                worker.store.push(&other).unwrap();
            }
            _ => {}
        }
        assert!(worker.round().await, "{heard}");
        fake.lock().unwrap().denied.clear();

        (p.key, p.input["archived"]) = ("back".into(), json!(false));
        worker.store.push(&p).unwrap();
        assert!(worker.round().await, "{heard}");
        let f = fake.lock().unwrap();
        let mut sent = f.seen.iter().filter(|s| s.line.contains("page.save"));
        let last = &sent.next_back().unwrap().body;
        assert_eq!(last["archived"], false, "{heard}");
        assert_eq!(
            (&last["markdown"], &last["expected"]),
            (&json!("Theirs"), &json!("2")),
            "{heard}"
        );
    }
}

/// An edit from before a restore waits for a person. Any answer goes out with the restore counter of
/// the rows on screen, so nobody is asked before the restored ones are there: not when the refusal comes,
/// not after a round that failed, and not after a start that finds the refusal on the disk.
#[tokio::test]
async fn a_page_is_asked_about_once_the_restored_rows_are_here() {
    let (_device, fake, mut worker, other) = recovery_worker().await;
    worker.undo(vec![other.key]);
    let (out, news) = mpsc::channel();
    worker.out = out;
    // In order: which restore the rows are from, and every question about a page.
    let told = || {
        let all = news.try_iter().filter_map(|(_, n, frame)| match n {
            News::Db(_) => Some(format!("rows {:?}", frame.restores)),
            News::Kept(k) => Some(k.mine.md),
            _ => None,
        });
        all.collect::<Vec<_>>()
    };
    let (p, row) = whole("a", "Words", "Mine", "1", "Words");
    worker.store.push(&p).unwrap();
    deny(&fake, "page.save", 410, "cursor_expired");
    deny(&fake, SYNC, 429, "rate_limited");
    assert!(!worker.round().await);
    assert_eq!(worker.store.conflicts().unwrap().len(), 1);
    assert!(!worker.round().await);
    // What a start does with an edit it finds on the disk.
    worker.tell_kept();
    assert!(!told().iter().any(|t| t == "Mine"));

    fake.lock().unwrap().denied.clear();
    fake.lock().unwrap().pages = vec![snapshot(&row, Some("1"))];
    assert!(worker.round().await);
    assert_eq!(told(), ["rows Some(\"1\")", "Mine"]);
    assert!(worker.round().await);
    assert!(!told().iter().any(|t| t == "Mine"), "asked once");
    // From here on it can be answered, so a start without a connection asks at once.
    worker.tell_kept();
    assert_eq!(told(), ["Mine"]);
}
