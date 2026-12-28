//! Closing is not discarding. A real window over a real store: whatever closes a dialog, its text is
//! on the disk at once, also if the app dies right after, and back when the same dialog opens again.
use super::*;
use crate::document::edit::Spot;
use crate::state::Overlay;
use crate::state::wiki::Do;
use rune::{Key, KeyEvent, Mods, TextEdit};

const WORDS: &str = "Half a thought";

/// A dialog to type in: what opens it, its first field and what sends it.
type Dialog = (&'static str, fn() -> Act, fn(&mut State) -> &mut TextEdit);
fn needs(issue: &str) -> Act {
    Act::Status(vec![issue.into()], crate::model::St::Needs)
}
const DIALOGS: [Dialog; 3] = [
    (
        "new issue",
        || Act::New(String::new()),
        |s| &mut s.draft.title,
    ),
    ("new project", || Act::NewProject, |s| &mut s.draft.title),
    ("question", || needs("Z-42"), |s| &mut s.question),
];
fn send_of(name: &str) -> Act {
    match name {
        "new issue" => Act::Create,
        "new project" => Act::CreateProject,
        _ => Act::Ask("Z-42".into()),
    }
}

/// Everything that closes a dialog. Each ends with no dialog on screen.
type Way = (&'static str, fn(&mut Window));
const WAYS: [Way; 7] = [
    ("a click beside it", |ui| {
        // The sidebar, under the scrim.
        ui.pointer_down(40.0, 700.0);
        ui.pointer_up(40.0, 700.0);
    }),
    ("Esc", |ui| press(ui, Key::Escape)),
    ("its button", |ui| {
        let all = ui.elements();
        let close = |e: &&rune::ElementInfo| {
            e.role == "button" && e.accessible_name.as_deref() == Some("Close")
        };
        let [x, y, w, h] = all.iter().rfind(close).expect("no Close button").rect;
        ui.pointer_down(x + w / 2.0, y + h / 2.0);
        ui.pointer_up(x + w / 2.0, y + h / 2.0);
    }),
    ("a link", |ui| {
        ui.update(|s, tx| crate::platform::links::opened(s, "zack://wiki", tx));
    }),
    ("the menu bar", |ui| {
        ui.update(|s, tx| s.run(Act::Go(crate::state::Screen::Projects), tx));
    }),
    ("the search", |ui| {
        ui.update(|s, tx| {
            s.run(Act::Palette, tx);
            s.run(Act::CloseOverlay, tx);
        });
    }),
    ("another dialog", |ui| {
        ui.update(|s, tx| {
            s.run(Act::Connect, tx);
            s.run(Act::CloseOverlay, tx);
        });
    }),
];

fn desk(device: &Device) -> Window {
    let mut ui = window(device);
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    wait(&mut ui, "a list", |s| {
        s.db.issue("Z-42").is_some() && s.current
    });
    ui
}
fn run(ui: &mut Window, act: Act) {
    ui.update(|s, tx| s.run(act, tx));
    ui.frame(0.0);
    ui.frame(0.5);
}
/// The next frame takes the key.
fn press(ui: &mut Window, key: Key) {
    let mods = Mods::default();
    ui.key(KeyEvent { key, mods });
    ui.frame(1.0 / 60.0);
}
/// What lies on the disk. The file is read by somebody else, as after a crash.
fn stored(device: &Device) -> String {
    let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    let row = "SELECT coalesce((SELECT local FROM conflicts WHERE key='drafts'),'')";
    db.query_row(row, [], |r| r.get(0)).unwrap()
}
fn lands(device: &Device, what: &str, f: impl Fn(&str) -> bool) {
    let end = Instant::now() + Wait::from_secs(10);
    while !f(&stored(device)) {
        assert!(Instant::now() < end, "{what}: {}", stored(device));
        std::thread::sleep(Wait::from_millis(5));
    }
}
/// The same without a connection: the list is the one from the disk.
fn died_offline(device: &Device, ui: Window) -> Window {
    drop(ui);
    let mut ui = window(device);
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    wait(&mut ui, "a list", |s| s.db.issue("Z-42").is_some());
    ui
}
/// The app is gone without a chance to save anything.
fn died(device: &Device, ui: Window) -> Window {
    drop(ui);
    desk(device)
}
fn button(ui: &mut Window, name: &str) -> bool {
    ui.frame(0.0);
    let all = ui.elements();
    all.iter()
        .any(|e| e.role == "button" && e.accessible_name.as_deref() == Some(name))
}
fn typed_into(ui: &mut Window, open: Act, field: fn(&mut State) -> &mut TextEdit, words: &str) {
    run(ui, open);
    assert_eq!(field(&mut ui.state).text, "", "somebody else's words");
    assert!(!button(ui, "Discard draft"), "nothing was kept yet");
    types(ui, words);
    assert_eq!(field(&mut ui.state).text, words);
}
/// A person types, so the field has the caret.
fn types(ui: &mut Window, words: &str) {
    for c in words.chars() {
        press(ui, Key::Text(c.to_string()));
    }
}
fn comes_back(ui: &mut Window, open: Act, field: fn(&mut State) -> &mut TextEdit, what: &str) {
    run(ui, open);
    let edit = field(&mut ui.state);
    assert_eq!(edit.text, WORDS, "{what}");
    let caret = (edit.anchor, edit.focus);
    assert_eq!(caret, (WORDS.len(), WORDS.len()), "{what}: the caret");
    assert!(button(ui, "Discard draft"), "{what}");
}

#[test]
fn whatever_closes_a_dialog_keeps_its_text_here_and_on_the_disk() {
    for (name, open, field) in DIALOGS {
        let (origin, _fake) = serve();
        for (way, close) in WAYS {
            let what = format!("{name}, {way}");
            let device = Device::new(&origin);
            let mut ui = desk(&device);
            typed_into(&mut ui, open(), field, WORDS);
            close(&mut ui);
            ui.frame(1.0);
            assert!(ui.state.ov.is_none(), "{what}: {:?}", ui.state.ov);
            assert!(!on_screen(&mut ui, WORDS), "{what}");
            lands(&device, &what, |d| d.contains(WORDS));
            comes_back(&mut ui, open(), field, &what);

            // Closed again, and the app dies. The next one opens without the dialog, and has it.
            run(&mut ui, Act::CloseOverlay);
            lands(&device, &what, |d| d.contains("\"shut\":true"));
            let mut ui = died(&device, ui);
            assert!(ui.state.ov.is_none(), "{what}: it opened by itself");
            comes_back(&mut ui, open(), field, &what);

            // Quit with the dialog open: it is on screen again, and closes like any other.
            assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
            let mut ui = died(&device, ui);
            wait(&mut ui, "the dialog", |s| s.holding());
            assert_eq!(field(&mut ui.state).text, WORDS, "{what}");
            ui.frame(0.0);
            ui.frame(0.5);
            close(&mut ui);
            ui.frame(2.0);
            lands(&device, &what, |d| d.contains("\"shut\":true"));
            comes_back(&mut ui, open(), field, &what);

            // Sent, it is gone everywhere.
            run(&mut ui, send_of(name));
            lands(&device, &what, str::is_empty);
            run(&mut ui, open());
            assert_eq!(field(&mut ui.state).text, "", "{what}: sent");
            let mut ui = died(&device, ui);
            run(&mut ui, open());
            assert_eq!(field(&mut ui.state).text, "", "{what}: sent, restarted");
        }
    }
}

#[test]
fn discarding_is_one_act_and_undo_takes_it_back() {
    for (name, open, field) in DIALOGS {
        let (origin, _fake) = serve();
        let device = Device::new(&origin);
        let mut ui = desk(&device);
        typed_into(&mut ui, open(), field, WORDS);
        run(&mut ui, Act::CloseOverlay);
        comes_back(&mut ui, open(), field, name);
        for _ in 0..2 {
            run(&mut ui, Act::DropDraft);
            assert!(ui.state.ov.is_none() && toasted(&ui.state, "Draft discarded"));
            lands(&device, name, str::is_empty);
            assert!(button(&mut ui, "Undo"));
            // The key beside the word in the notice.
            press(&mut ui, Key::Text("z".into()));
            ui.frame(1.0);
            assert!(ui.state.holding(), "{name}");
            assert_eq!(field(&mut ui.state).text, WORDS, "{name}");
            lands(&device, name, |d| d.contains(WORDS));
        }
        run(&mut ui, Act::DropDraft);
        lands(&device, name, str::is_empty);
        run(&mut ui, open());
        assert_eq!(field(&mut ui.state).text, "", "{name}");
        assert!(!button(&mut ui, "Discard draft"), "{name}");
        run(&mut ui, Act::CloseOverlay);
        assert!(!toasted(&ui.state, "kept"), "{name}: nothing was typed");
        let mut ui = died(&device, ui);
        run(&mut ui, open());
        assert_eq!(field(&mut ui.state).text, "", "{name}");
    }
}

/// Two drafts of one kind, and a question for each issue.
#[test]
fn no_draft_takes_the_place_of_another() {
    let (origin, _fake) = serve();
    let device = Device::new(&origin);
    let mut ui = desk(&device);
    run(&mut ui, Act::New("First".into()));
    // The search starts another one with a title of its own.
    run(&mut ui, Act::New("Second".into()));
    assert_eq!(ui.state.draft.title.text, "Second");
    let other = ui.state.db.issues.iter().find(|i| i.id != "Z-42");
    let other = other.unwrap().id.clone();
    for (issue, words) in [("Z-42", "Mine"), (&other, "Theirs")] {
        run(&mut ui, needs(issue));
        assert_eq!(ui.state.question.text, "", "{issue}");
        ui.update(|s, _| s.question = TextEdit::new(words));
    }
    run(&mut ui, Act::CloseOverlay);
    lands(&device, "all of it", |d| {
        ["First", "Second", "Mine", "Theirs"].map(|w| d.contains(w)) == [true; 4]
    });
    let mut ui = died(&device, ui);
    run(&mut ui, needs("Z-42"));
    assert_eq!(ui.state.question.text, "Mine");
    run(&mut ui, needs(&other));
    assert_eq!(ui.state.question.text, "Theirs");
    // The search lists what waits, and opens it.
    run(&mut ui, Act::Palette);
    assert!(on_screen(&mut ui, "Continue new issue: First"));
    run(&mut ui, Act::CloseOverlay);
    for title in ["Second", "First", ""] {
        run(&mut ui, Act::New(String::new()));
        assert_eq!(ui.state.draft.title.text, title);
        run(&mut ui, Act::Create);
        run(&mut ui, Act::CloseOverlay);
    }
}

/// Both windows are of one person on one device. Neither takes a draft of the other from the disk.
#[test]
fn two_windows_keep_the_drafts_of_both() {
    let (origin, _fake) = serve();
    let device = Device::new(&origin);
    let [mut one, mut two] = [desk(&device), desk(&device)];
    run(&mut one, Act::New("From one".into()));
    run(&mut one, Act::CloseOverlay);
    lands(&device, "one", |d| d.contains("From one"));
    run(&mut two, Act::New("From two".into()));
    run(&mut two, Act::CloseOverlay);
    lands(&device, "two", |d| {
        d.contains("From one") && d.contains("From two")
    });
    // What the first one sends is gone, and only that.
    run(&mut one, Act::New(String::new()));
    assert_eq!(one.state.draft.title.text, "From one");
    run(&mut one, Act::Create);
    lands(&device, "sent", |d| {
        !d.contains("From one") && d.contains("From two")
    });
    for ui in [&mut one, &mut two] {
        assert_eq!(quit(ui).1, rune::QuitResponse::Quit);
    }
    drop(one);
    let mut ui = died(&device, two);
    run(&mut ui, Act::New(String::new()));
    assert_eq!(ui.state.draft.title.text, "From two");
}

/// A closed draft opens only for who wrote it, in the workspace it is about.
#[test]
fn a_draft_opens_for_nobody_else_and_nowhere_else() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let mut ui = desk(&device);
    for (_, open, field) in DIALOGS {
        typed_into(&mut ui, open(), field, WORDS);
        run(&mut ui, Act::CloseOverlay);
    }
    // Another person, and the same person in another workspace. First in the window that is open.
    for (token, ids, file) in [
        ("other-token", [1, 9, 9], "person.sqlite3"),
        ("elsewhere", [7, 2, 8], "workspace.sqlite3"),
    ] {
        fake.lock().unwrap().who.insert(token.into(), ids);
        device.sign_in_as(&origin, token, ids);
        let theirs = Some(device.0.join(file));
        let live = start(device.login(), theirs.clone(), || {}).unwrap();
        ui.update(|s, _| s.signed_in(|| Ok(live), &[], None));
        for restarted in [false, true] {
            if restarted {
                let live = start(device.login(), theirs.clone(), || {}).unwrap();
                ui = window_of(live);
            }
            wait(&mut ui, "their list", |s| {
                s.current && s.db.issue("Z-42").is_some()
            });
            assert!(ui.state.ov.is_none(), "{token}");
            for (name, open, field) in DIALOGS {
                run(&mut ui, open());
                assert_eq!(field(&mut ui.state).text, "", "{token}, {name}");
                assert!(!button(&mut ui, "Discard draft"), "{token}, {name}");
                run(&mut ui, Act::CloseOverlay);
            }
            run(&mut ui, Act::Palette);
            assert!(!on_screen(&mut ui, WORDS), "{token}");
            run(&mut ui, Act::CloseOverlay);
        }
    }
    device.sign_in(&origin, "old-token");
    let mut ui = died(&device, ui);
    for (name, open, field) in DIALOGS {
        comes_back(&mut ui, open(), field, name);
        run(&mut ui, Act::CloseOverlay);
    }
}

fn with_an_agent() -> (Arc<Mutex<Fake>>, Device) {
    let (origin, fake) = serve();
    let bot = uuid::Uuid::from_u128(12);
    {
        let mut f = fake.lock().unwrap();
        f.who.insert("bot".into(), [1, 12, 3]);
        let data = json!({"kind": "agent", "name": "Bot", "handle": "bot"});
        f.more = vec![row("actor", &bot.to_string(), "1", data)];
    }
    let device = Device::new(&origin);
    device.sign_in_as(&origin, "bot", [1, 12, 3]);
    (fake, device)
}
/// An agent says why it changes something. What it typed for that waits like any other text, and the
/// change is sent once, with the evidence, or not at all.
#[test]
fn evidence_waits_with_its_change() {
    let (fake, device) = with_an_agent();
    let note = |s: &mut State| s.evidence = TextEdit::new(WORDS);
    let open = |s: &State| matches!(s.ov, Some(Overlay::Evidence));

    // A new title.
    let mut ui = desk(&device);
    run(&mut ui, Act::Open("Z-42".into()));
    ui.update(|s, _| s.title_edit = TextEdit::new("Retitled"));
    run(&mut ui, Act::Close);
    assert!(open(&ui.state));
    ui.update(|s, _| note(s));
    ui.update(|s, tx| crate::platform::links::opened(s, "zack://wiki", tx));
    assert!(ui.state.ov.is_none() && toasted(&ui.state, "Not sent"));
    lands(&device, "the change", |d| {
        d.contains(WORDS) && d.contains("Retitled")
    });
    let mut ui = died(&device, ui);
    assert!(ui.state.ov.is_none(), "{:?}", ui.state.ov);
    run(&mut ui, Act::Palette);
    assert!(on_screen(
        &mut ui,
        &format!("Continue evidence: Retitled, {WORDS}")
    ));
    let at = first_of(&ui.state, "Continue evidence");
    run(&mut ui, Act::PaletteRun(at));
    assert!(open(&ui.state) && button(&mut ui, "Discard draft"));
    assert_eq!(ui.state.evidence.text, WORDS);
    run(&mut ui, Act::DropDraft);
    lands(&device, "discarded", str::is_empty);
    run(&mut ui, Act::Undo { sure: true });
    assert_eq!(ui.state.evidence.text, WORDS);
    ui.update(|s, _| s.source_ref = TextEdit::new("Z-1"));
    run(&mut ui, Act::SubmitEvidence);
    lands(&device, "sent", str::is_empty);
    wait(&mut ui, "sent", |s| {
        s.queued == 0 && !posts(&fake).is_empty()
    });
    let f = fake.lock().unwrap();
    let mut bodies = f.seen.iter().filter(|s| s.line.contains(UPDATE));
    let body = bodies.next().unwrap().body.to_string();
    assert!(body.contains("Retitled") && body.contains(WORDS), "{body}");
    assert!(bodies.next().is_none(), "sent twice");
    drop(f);

    // A new issue: evidence and issue wait as one.
    run(&mut ui, Act::New("From a bot".into()));
    run(&mut ui, Act::Create);
    assert!(open(&ui.state));
    ui.update(|s, _| note(s));
    run(&mut ui, Act::Go(crate::state::Screen::Wiki));
    assert!(ui.state.ov.is_none());
    lands(&device, "the issue", |d| {
        d.contains("From a bot") && d.contains(WORDS)
    });
    let mut ui = died(&device, ui);
    run(&mut ui, Act::New(String::new()));
    assert_eq!(ui.state.draft.title.text, "From a bot");
    run(&mut ui, Act::Create);
    assert!(open(&ui.state) && ui.state.evidence.text == WORDS);
}
/// The disk has a closed form as closed from the first moment. Whoever dies right then finds it once,
/// and nothing opens by itself.
#[test]
fn a_closed_form_for_evidence_is_never_there_as_an_open_one() {
    let (_fake, device) = with_an_agent();
    let mut ui = desk(&device);
    run(&mut ui, Act::Open("Z-42".into()));
    ui.update(|s, _| s.title_edit = TextEdit::new("Retitled"));
    run(&mut ui, Act::Close);
    give(&mut ui, WORDS);
    // No action follows, so nothing is written after the form has closed.
    ui.update(|s, _| assert!(s.lay_all()));
    let mut ui = died(&device, ui);
    assert!(ui.state.ov.is_none(), "{:?}", ui.state.ov);
    let kept = stored(&device);
    assert_eq!(kept.matches("Retitled").count(), 1, "{kept}");
    run(&mut ui, Act::Palette);
    let at = first_of(&ui.state, "Continue evidence: Retitled");
    run(&mut ui, Act::PaletteRun(at));
    assert_eq!(ui.state.evidence.text, WORDS);
}
fn first_of(s: &State, text: &str) -> String {
    let rows = s.results();
    let mut items = rows.iter().flatten();
    items.find(|i| i.text.starts_with(text)).unwrap().id()
}

/// An agent writes in block `n` of the open page, or its title, and sends it. That asks for evidence.
fn rewrite(ui: &mut Window, n: Option<usize>, words: &str) {
    ui.update(|s, tx| match n {
        Some(n) => {
            let spot = Spot::from(s.wiki.ed.doc.blocks[n].id);
            *s.wiki.ed.field(spot).unwrap() = TextEdit::new(words);
            s.wiki_typed(spot, tx);
        }
        None => {
            s.wiki.title = TextEdit::new(words);
            s.wiki_titled(tx);
        }
    });
    run(ui, Act::Wiki(Do::Again));
    assert!(matches!(ui.state.ov, Some(Overlay::Evidence)), "{words}");
}
fn give(ui: &mut Window, note: &str) {
    ui.update(|s, _| s.evidence = TextEdit::new(note));
}
fn submit(ui: &mut Window) {
    ui.update(|s, _| s.source_ref = TextEdit::new("Z-1"));
    run(ui, Act::SubmitEvidence);
}
/// The server has refused the text of the open page, and the evidence is back with it. An edit is kept
/// before that too, while its evidence is still missing, and a slow machine tells the window so late
/// that the form is already sent.
fn refused(ui: &mut Window) {
    let back = |s: &State| s.kept().is_some_and(|k| k.proof.is_some());
    wait(ui, "the refusal", back);
}
/// What reached the server for this operation. All of it is settled, too: a change sent while another
/// one is on its way follows that one, and does not say any more what it was written for.
fn arrived(ui: &mut Window, fake: &Mutex<Fake>, op: &str, count: usize) -> Vec<Value> {
    let bodies = || -> Vec<Value> {
        let f = fake.lock().unwrap();
        let hits = f.seen.iter().filter(|s| s.line.ends_with(op));
        hits.map(|s| s.body.clone()).collect()
    };
    let end = Instant::now() + Wait::from_secs(10);
    let settled = |s: &State| s.queued == 0 && s.live.as_ref().is_some_and(|l| l.confirmed());
    while !settled(&ui.state) || bodies().len() != count {
        ui.update(|s, tx| _ = s.poll(0.0, tx));
        let said = ui.state.toast.as_ref().map(|t| t.text.clone());
        let queued = ui.state.queued;
        let late = Instant::now() > end;
        assert!(!late, "{op}: {:?}, {queued} waiting, {said:?}", bodies());
        std::thread::sleep(Wait::from_millis(5));
    }
    bodies()
}
fn a_page(ui: &mut Window) {
    let page = ui.state.db.pages.iter().find(|p| p.remote.is_some());
    let page = page.unwrap().id.clone();
    run(ui, Act::OpenPage(page));
}

/// A page is sent whole, with every edit that waited, and its evidence is asked for once.
#[test]
fn a_second_edit_of_a_page_takes_the_waiting_one_along() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    rewrite(&mut ui, Some(0), "FirstWords");
    give(&mut ui, WORDS);
    run(&mut ui, Act::CloseOverlay);
    lands(&device, "the first", |d| d.contains("FirstWords"));
    for (n, words) in [(Some(1), "SecondWords"), (None, "ThirdWords")] {
        rewrite(&mut ui, n, words);
        assert_eq!(ui.state.evidence.text, WORDS, "{words}");
        run(&mut ui, Act::CloseOverlay);
        lands(&device, words, |d| {
            d.contains("FirstWords") && d.contains(words)
        });
        ui = died(&device, ui);
        a_page(&mut ui);
    }
    run(&mut ui, Act::Palette);
    let at = first_of(&ui.state, "Continue evidence: ThirdWords");
    run(&mut ui, Act::PaletteRun(at));
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "page.save", 1).remove(0);
    let text = sent["markdown"].as_str().unwrap();
    assert!(text.starts_with("FirstWords\n\n"), "{text}");
    assert!(text.contains("SecondWords"), "{text}");
    assert_eq!(sent["title"], "ThirdWords");
    assert!(ui.state.not_saved().is_empty());
    lands(&device, "sent", str::is_empty);
}

/// Evidence for the end of a page is none for its text, and a page whose archiving waits is still there.
#[test]
fn evidence_for_archiving_a_page_is_none_for_its_text() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    let was = ui.state.page.clone();
    run(&mut ui, Act::Wiki(Do::Archive(was.clone())));
    assert!(matches!(ui.state.ov, Some(Overlay::Evidence)));
    give(&mut ui, "Because it is old");
    run(&mut ui, Act::CloseOverlay);
    wait(&mut ui, "the page is back", |s| s.db.page(&was).is_some());
    a_page(&mut ui);
    rewrite(&mut ui, Some(0), "FirstWords");
    assert_eq!(ui.state.evidence.text, "");
    give(&mut ui, WORDS);
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "page.save", 1).remove(0);
    assert!(sent["markdown"].as_str().unwrap().contains("FirstWords"));
    assert_eq!(sent["evidence"]["note"], WORDS);
    lands(&device, "the end", |d| {
        d.contains("Because it is old") && !d.contains(WORDS)
    });
}

/// The server refuses it. The page has its text again, and the dialog what was typed for it. Once it is
/// taken, the next edit starts with an empty one.
#[test]
fn refused_evidence_for_a_page_is_still_typed() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    let denied = ("bot".into(), "page.save", 400, "invalid_input");
    fake.lock().unwrap().denied.push(denied);
    rewrite(&mut ui, Some(0), "FirstWords");
    give(&mut ui, WORDS);
    submit(&mut ui);
    refused(&mut ui);
    fake.lock().unwrap().denied.clear();
    run(&mut ui, Act::Wiki(Do::Again));
    assert_eq!(ui.state.evidence.text, WORDS);
    assert_eq!(ui.state.source_ref.text, "Z-1");
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "page.save", 2).remove(1);
    assert!(sent["markdown"].as_str().unwrap().contains("FirstWords"));
    rewrite(&mut ui, Some(0), "SecondWords");
    assert_eq!(ui.state.evidence.text, "");
}

/// Refuses this operation for the agent from now on.
fn refuse(fake: &Mutex<Fake>, op: &'static str) {
    let denied = ("bot".into(), op, 400, "invalid_input");
    fake.lock().unwrap().denied.push(denied);
}
/// Both fields of the form that is open.
fn given(ui: &Window) -> [&str; 2] {
    let s = &ui.state;
    assert!(matches!(s.ov, Some(Overlay::Evidence)), "no form");
    [&s.evidence.text, &s.source_ref.text]
}
/// Another title, saved by itself as after a pause.
fn retitle(ui: &mut Window, title: &str) {
    ui.update(|s, tx| {
        s.wiki.title = TextEdit::new(title);
        s.wiki_titled(tx);
        s.keep_text().unwrap();
    });
}

/// The source had a typo. The evidence waits with the text of its page, whatever is written there and
/// however often the app starts, until it is sent or thrown away. Nothing sends it by itself.
#[test]
fn refused_evidence_stays_while_its_page_is_written_on() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    refuse(&fake, "page.save");
    rewrite(&mut ui, Some(0), "FirstWords");
    give(&mut ui, WORDS);
    ui.update(|s, _| s.source_ref = TextEdit::new("Z-98765"));
    run(&mut ui, Act::SubmitEvidence);
    refused(&mut ui);
    let why = ui.state.kept().unwrap().why.clone().unwrap();
    fake.lock().unwrap().denied.clear();
    let both = [WORDS, "Z-98765"];
    // Nobody opens the form before the third start, so nothing else keeps what was typed in it.
    for title in ["One", "Another", ""] {
        ui = died(&device, ui);
        wait(&mut ui, "why", |s| toasted(s, &why));
        a_page(&mut ui);
        let k = ui.state.kept().unwrap();
        assert_eq!(k.why.as_ref(), Some(&why));
        assert_eq!(k.proof, Some(both.map(String::from)), "before {title}");
        if !title.is_empty() {
            retitle(&mut ui, title);
        }
    }
    assert_eq!(arrived(&mut ui, &fake, "page.save", 1).len(), 1);

    // Thrown away, and that taken back.
    for back in [true, false] {
        run(&mut ui, Act::Wiki(Do::Again));
        assert_eq!(given(&ui), both);
        run(&mut ui, Act::DropDraft);
        if back {
            run(&mut ui, Act::Undo { sure: true });
            assert_eq!(given(&ui), both);
            run(&mut ui, Act::CloseOverlay);
        }
        ui.update(|s, _| s.keep_text().unwrap());
        ui = died(&device, ui);
        a_page(&mut ui);
    }
    assert_eq!(ui.state.kept().unwrap().mine.title, "Another");
    run(&mut ui, Act::Wiki(Do::Again));
    assert_eq!(given(&ui), ["", ""]);
    give(&mut ui, "Other reasons");
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "page.save", 2).remove(1);
    assert_eq!(sent["title"], "Another");
    assert!(sent["markdown"].as_str().unwrap().contains("FirstWords"));
    assert_eq!(sent["evidence"]["note"], "Other reasons");
}

/// Sent without a connection, and the page is written on before anybody hears that it was refused.
#[test]
fn evidence_refused_after_a_start_without_a_connection_is_still_there() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    fake.lock().unwrap().down = true;
    rewrite(&mut ui, Some(0), "FirstWords");
    give(&mut ui, WORDS);
    submit(&mut ui);
    let mut ui = died_offline(&device, ui);
    a_page(&mut ui);
    retitle(&mut ui, "Later");
    assert_eq!(
        ui.state.kept().unwrap().proof,
        None,
        "that one is on its way"
    );
    let mut ui = died_offline(&device, ui);
    refuse(&fake, "page.save");
    fake.lock().unwrap().down = false;
    round_now(&mut ui);
    wait(&mut ui, "the refusal", |s| {
        let mut all = s.wiki.kept.values();
        all.any(|k| k.proof.is_some())
    });
    a_page(&mut ui);
    let k = ui.state.kept().unwrap();
    assert!(k.mine.title == "Later" && k.mine.md.contains("FirstWords"));
    run(&mut ui, Act::Wiki(Do::Again));
    assert_eq!(given(&ui), [WORDS, "Z-1"]);
}

/// The same for an issue and a project: after a start the form is there again, and says why.
#[test]
fn refused_evidence_for_an_issue_or_a_project_says_why_after_a_start() {
    for op in ["issue.update", "project.save"] {
        let (fake, device) = with_an_agent();
        let mut ui = desk(&device);
        refuse(&fake, op);
        if op == "issue.update" {
            run(&mut ui, Act::Open("Z-42".into()));
            ui.update(|s, _| s.title_edit = TextEdit::new("Retitled"));
            run(&mut ui, Act::Close);
        } else {
            let project = ui.state.db.projects[0].id.clone();
            run(&mut ui, Act::OpenProject(project));
            run(&mut ui, Act::Health(crate::model::Health::Risk));
        }
        give(&mut ui, WORDS);
        submit(&mut ui);
        wait(&mut ui, "the refusal", |s| s.ov.is_some());
        let mut ui = died(&device, ui);
        wait(&mut ui, "the form", |s| s.ov.is_some());
        assert_eq!(given(&ui), [WORDS, "Z-1"], "{op}");
        let why = "Not saved: This credential is refused.";
        assert!(toasted(&ui.state, why), "{op}");
    }
}

/// Two versions of a page were settled. An agent still has to say what supports the result, and what it
/// had typed for that is there. When nothing of its own text is left, that is said, with a way back.
#[test]
fn evidence_outlives_the_choice_between_two_versions() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    refuse(&fake, "page.save");
    rewrite(&mut ui, Some(0), "FirstWords");
    give(&mut ui, WORDS);
    submit(&mut ui);
    refused(&mut ui);
    fake.lock().unwrap().denied.clear();
    let both = Some([WORDS, "Z-1"].map(String::from));
    let page = ui.state.kept().unwrap().page.clone();
    let settled = |ui: &mut Window| {
        ui.state.wiki.kept.get_mut(&page).unwrap().why = None;
    };
    settled(&mut ui);
    retitle(&mut ui, "Mine");
    let k = ui.state.kept().unwrap();
    assert!(k.why.is_some() && k.proof == both);
    assert!(ui.state.ov.is_none(), "nobody asked for a form");

    settled(&mut ui);
    let base = ui.state.kept().unwrap().base.clone();
    ui.update(|s, tx| {
        let id = s.wiki.ed.doc.blocks[0].id;
        s.wiki.ed.doc = crate::document::Doc::parse(&base.md);
        s.wiki.title = TextEdit::new(&base.title);
        s.wiki_typed(Spot::from(id), tx);
        s.keep_text().unwrap();
    });
    assert!(ui.state.kept().is_none());
    assert!(toasted(&ui.state, "Your evidence for"));
    run(&mut ui, Act::Undo { sure: true });
    assert_eq!(ui.state.kept().unwrap().proof, both);
}

/// The evidence for a new project waits with its form, also when the server refused both.
#[test]
fn evidence_for_a_new_project_waits_with_its_form() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    let filled = |s: &State| {
        matches!(s.ov, Some(Overlay::NewProject))
            && s.draft.title.text == "Harbor"
            && s.draft.desc.text == "Ships"
    };
    run(&mut ui, Act::NewProject);
    ui.update(|s, _| {
        s.draft.title = TextEdit::new("Harbor");
        s.draft.desc = TextEdit::new("Ships");
    });
    run(&mut ui, Act::CreateProject);
    assert!(matches!(ui.state.ov, Some(Overlay::Evidence)));
    give(&mut ui, WORDS);
    run(&mut ui, Act::CloseOverlay);
    assert!(filled(&ui.state));
    run(&mut ui, Act::CloseOverlay);
    assert!(ui.state.ov.is_none());
    lands(&device, "both", |d| {
        d.contains("Harbor") && d.contains(WORDS)
    });
    let mut ui = died(&device, ui);
    run(&mut ui, Act::NewProject);
    assert!(filled(&ui.state));
    run(&mut ui, Act::CreateProject);
    assert_eq!(ui.state.evidence.text, WORDS);
    let denied = ("bot".into(), "project.save", 400, "invalid_input");
    fake.lock().unwrap().denied.push(denied);
    submit(&mut ui);
    wait(&mut ui, "the refusal", |s| {
        matches!(s.ov, Some(Overlay::Evidence)) && s.evidence.text == WORDS
    });
    fake.lock().unwrap().denied.clear();
    run(&mut ui, Act::CloseOverlay);
    assert!(filled(&ui.state));
    run(&mut ui, Act::CreateProject);
    assert_eq!(ui.state.evidence.text, WORDS);
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "project.save", 2).remove(1);
    assert_eq!([&sent["name"], &sent["goal"]], ["Harbor", "Ships"]);
    lands(&device, "sent", str::is_empty);
}

/// Evidence that a project is at risk is none for calling it on track.
#[test]
fn evidence_for_one_health_is_none_for_another() {
    use crate::model::Health;
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    let project = ui.state.db.projects[0].id.clone();
    run(&mut ui, Act::OpenProject(project));
    let to = Act::Health;
    run(&mut ui, to(Health::Risk));
    assert!(matches!(ui.state.ov, Some(Overlay::Evidence)));
    give(&mut ui, "It is late");
    run(&mut ui, Act::CloseOverlay);
    run(&mut ui, to(Health::On));
    assert_eq!(ui.state.evidence.text, "");
    run(&mut ui, Act::CloseOverlay);
    run(&mut ui, to(Health::Risk));
    assert_eq!(ui.state.evidence.text, "It is late");
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "project.save", 1).remove(0);
    assert_eq!(sent["health"], Health::Risk.wire());
}

/// A new page of an agent asks for evidence at once, and that question stays open.
#[test]
fn a_new_page_asks_for_its_evidence() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    run(&mut ui, Act::Wiki(Do::New(None)));
    assert!(matches!(ui.state.ov, Some(Overlay::Evidence)));
    give(&mut ui, WORDS);
    submit(&mut ui);
    let sent = arrived(&mut ui, &fake, "page.save", 1).remove(0);
    assert_eq!(sent["evidence"]["note"], WORDS);
}

/// Two versions of the same words. Both wait, each with its own evidence, also over a restart. The one
/// that is sent last says which version it was written for, so the server can ask.
#[test]
fn two_versions_of_the_same_words_both_wait() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    let op = "issue.update";
    for (words, note) in [("OneWay", "Because one"), ("AnotherWay", "Because two")] {
        run(&mut ui, Act::Open("Z-42".into()));
        ui.update(|s, _| s.title_edit = TextEdit::new(words));
        run(&mut ui, Act::Close);
        assert_eq!(ui.state.evidence.text, "", "evidence for other words");
        give(&mut ui, note);
        run(&mut ui, Act::CloseOverlay);
    }
    lands(&device, op, |d| {
        ["OneWay", "Because one", "AnotherWay", "Because two"].map(|w| d.contains(w)) == [true; 4]
    });
    let mut ui = died(&device, ui);
    for (count, words) in [(1, "Because two"), (2, "Because one")] {
        ui.update(|s, tx| {
            s.run(Act::Palette, tx);
            s.query = TextEdit::new(words);
        });
        let at = first_of(&ui.state, "Continue evidence");
        run(&mut ui, Act::PaletteRun(at));
        assert_eq!(ui.state.evidence.text, words);
        submit(&mut ui);
        let sent = arrived(&mut ui, &fake, op, count);
        assert_eq!(sent[count - 1]["expected"], "4", "{words}");
    }
    let sent = arrived(&mut ui, &fake, op, 2);
    assert!(sent[0].to_string().contains("AnotherWay"));
    assert!(sent[1].to_string().contains("OneWay"));
}

/// Without a connection somebody adds issues. Returns their lasting IDs. The server knows none of them.
fn added(ui: &mut Window, fake: &Mutex<Fake>, titles: &[&str]) -> Vec<String> {
    fake.lock().unwrap().down = true;
    let add = |title: &&str| {
        run(ui, Act::New((*title).into()));
        run(ui, Act::Create);
        // At once where it stays, and with nothing that nobody wrote.
        let new = ui.state.db.issues.iter().find(|i| i.title == **title);
        let new = new.map(|i| (i.stored, i.desc.as_str()));
        assert_eq!(new, Some((Stored::Triage, "")), "{title}");
        wait(ui, title, |s| {
            s.db.issues.iter().any(|i| i.title == **title)
        });
        let i = ui.state.db.issues.iter().find(|i| i.title == **title);
        assert_eq!(i.unwrap().number(), "New", "{title}");
        i.unwrap().remote.clone().unwrap().id
    };
    titles.iter().map(add).collect()
}
/// The server is back and has numbered them, from Z-7 on.
fn numbered(ui: &mut Window, fake: &Mutex<Fake>, ids: &[String]) {
    let mut f = fake.lock().unwrap();
    for (n, id) in ids.iter().enumerate() {
        let title = &ui.state.db.issue(id).unwrap().title;
        let data = json!({"id": id, "rev": "1", "creator": U1, "updated_at": AT, "number": 7 + n,
            "title": title, "status": "triage", "priority": "none", "scope": "workspace"});
        f.more.push(row("issue", id, "1", data));
    }
    f.rev += 1;
    f.down = false;
    drop(f);
    round_now(ui);
    let last = format!("Z-{}", 6 + ids.len());
    wait(ui, "the numbers", |s| {
        s.queued == 0 && s.db.issues.iter().any(|i| i.id == last)
    });
}
/// A question typed for a new issue belongs to that issue, whatever it is called when it is sent, and
/// whatever else is new as well.
#[test]
fn a_question_finds_its_issue_after_it_got_a_number() {
    for (closed, restarted) in [(false, false), (true, false), (true, true), (false, true)] {
        let what = format!("closed: {closed}, restarted: {restarted}");
        let (origin, fake) = serve();
        // Whoever asks is the one who answers, so the workspace has to know them.
        let me = uuid::Uuid::from_u128(2).to_string();
        let data = json!({"kind": "human", "name": "Me", "handle": "me"});
        fake.lock().unwrap().more = vec![row("actor", &me, "1", data)];
        let device = Device::new(&origin);
        let mut ui = desk(&device);
        let ids = added(&mut ui, &fake, &["Another", "Mine", "Third"]);
        run(&mut ui, needs(&ids[1]));
        assert!(on_screen(&mut ui, "“Mine” waits in your inbox"), "{what}");
        types(&mut ui, WORDS);
        if closed {
            run(&mut ui, Act::CloseOverlay);
            lands(&device, &what, |d| d.contains(WORDS) && d.contains(&ids[1]));
            // The others are "New" too.
            run(&mut ui, needs(&ids[0]));
            assert_eq!(ui.state.question.text, "", "{what}");
            run(&mut ui, Act::CloseOverlay);
        }
        if restarted {
            assert_eq!(quit(&mut ui).1, rune::QuitResponse::Quit);
            ui = died_offline(&device, ui);
        }
        numbered(&mut ui, &fake, &ids);
        if closed {
            for other in ["Z-7", "Z-9"] {
                run(&mut ui, needs(other));
                assert_eq!(ui.state.question.text, "", "{what}: {other}");
                run(&mut ui, Act::CloseOverlay);
            }
            run(&mut ui, needs("Z-8"));
        }
        assert_eq!(ui.state.question.text, WORDS, "{what}");
        assert!(on_screen(&mut ui, "Z-8 waits in your inbox"), "{what}");
        press(&mut ui, Key::Enter);
        ui.frame(0.5);
        let said = ui.state.toast.as_ref().map(|t| t.text.clone());
        assert!(!ui.state.holding(), "{what}: {said:?}");
        let sent = arrived(&mut ui, &fake, "request.ask", 1);
        assert_eq!(sent[0]["issue"], *ids[1], "{what}");
        assert_eq!(sent[0]["question"], WORDS, "{what}");
        assert_eq!(sent[0]["to"], *me, "{what}");
        lands(&device, &what, str::is_empty);
    }
}
/// The issue is gone. Its question is not sent without it, and not lost.
#[test]
fn a_question_without_its_issue_stays() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let mut ui = desk(&device);
    let ids = added(&mut ui, &fake, &["Mine"]);
    numbered(&mut ui, &fake, &ids);
    run(&mut ui, needs("Z-7"));
    types(&mut ui, WORDS);
    {
        let mut f = fake.lock().unwrap();
        (f.more, f.deleted) = (vec![], ids.clone());
        f.rev += 1;
    }
    round_now(&mut ui);
    wait(&mut ui, "the issue to go", |s| {
        s.db.issue(&ids[0]).is_none()
    });
    for restarted in [false, true] {
        if restarted {
            run(&mut ui, Act::CloseOverlay);
            ui = died(&device, ui);
            ui.update(|s, tx| {
                s.run(Act::Palette, tx);
                s.query = TextEdit::new("half thought");
            });
            let at = first_of(&ui.state, "Continue question");
            run(&mut ui, Act::PaletteRun(at));
        }
        press(&mut ui, Key::Enter);
        ui.frame(0.5);
        assert!(toasted(&ui.state, "not in your workspace now"));
        assert_eq!(ui.state.question.text, WORDS);
        assert!(ui.state.holding(), "the dialog closed");
        lands(&device, "kept", |d| d.contains(WORDS));
    }
    round_now(&mut ui);
    let f = fake.lock().unwrap();
    assert!(!f.seen.iter().any(|s| s.line.ends_with("request.ask")));
}
/// What is open about a new issue stays open and about it: the issue with its comment, a menu with
/// the issues that block it.
#[test]
fn what_is_open_about_a_new_issue_follows_it_to_its_number() {
    let (origin, fake) = serve();
    let device = Device::new(&origin);
    let mut ui = desk(&device);
    let ids = added(&mut ui, &fake, &["Another", "Mine"]);
    run(&mut ui, Act::Go(crate::state::Screen::Issues));
    run(&mut ui, Act::Open(ids[1].clone()));
    ui.update(|s, _| s.comment = TextEdit::new(WORDS));
    ui.update(|s, tx| {
        s.run(Act::Pick(ids[1].clone()), tx);
        s.run(
            Act::Status(vec![ids[1].clone()], crate::model::St::Blocked),
            tx,
        );
    });
    let at = |s: &State| match &s.ov {
        Some(Overlay::Menu(m)) => m.items.iter().position(|i| i.text.ends_with("Another")),
        _ => None,
    };
    let at = at(&ui.state).expect("no menu");
    numbered(&mut ui, &fake, &ids);
    let s = &ui.state;
    assert_eq!((s.open.as_deref(), &*s.cur), (Some("Z-8"), "Z-8"));
    assert!(s.sel.contains("Z-8") && s.sel.len() == 1);
    assert_eq!(s.comment.text, WORDS);
    run(&mut ui, Act::MenuRun(at));
    let sent = arrived(&mut ui, &fake, "issue.relate", 1);
    assert_eq!([&sent[0]["id"], &sent[0]["to"]], [&*ids[0], &*ids[1]]);
    run(&mut ui, Act::Comment);
    let sent = arrived(&mut ui, &fake, "issue.comment", 1);
    assert_eq!([&sent[0]["issue"], &sent[0]["body"]], [&*ids[1], WORDS]);
    assert_eq!(ui.state.comment.text, "");
}
/// An issue for a project that is as new as the issue, and one for a project that is gone.
#[test]
fn a_new_issue_keeps_its_project_or_says_that_it_is_gone() {
    for restarted in [false, true] {
        let (origin, fake) = serve();
        let device = Device::new(&origin);
        let mut ui = desk(&device);
        fake.lock().unwrap().down = true;
        run(&mut ui, Act::NewProject);
        ui.update(|s, _| s.draft.title = TextEdit::new("Moon"));
        run(&mut ui, Act::CreateProject);
        ui.frame(0.5);
        wait(&mut ui, "the project", |s| {
            s.queued == 1 && s.db.projects.iter().any(|p| p.name == "Moon")
        });
        let new = ui.state.db.projects.iter().find(|p| p.name == "Moon");
        let id = new.unwrap().remote.clone().unwrap().id;
        let of = |s: &State, project: &str| s.db.lasting_project(project) == id;
        let open = ui.state.proj.clone().unwrap();
        assert!(of(&ui.state, &open), "it is not open");
        run(&mut ui, Act::New("Land".into()));
        assert!(of(&ui.state, &ui.state.draft.project));
        if restarted {
            run(&mut ui, Act::CloseOverlay);
            lands(&device, "the draft", |d| d.contains(&id));
            ui = died_offline(&device, ui);
        }
        let moon = |name: &str, archived| {
            let data = json!({"id": id, "rev": "1", "archived": archived, "slug": name, "name": "Moon",
                "health": "unknown", "tier": "produkt", "lead_id": U1});
            row("project", &id, "1", data)
        };
        {
            let mut f = fake.lock().unwrap();
            (f.more, f.down) = (vec![moon("luna", false)], false);
            f.rev += 1;
        }
        round_now(&mut ui);
        wait(&mut ui, "its short name", |s| {
            s.queued == 0 && s.db.projects.iter().any(|p| p.id == "luna")
        });
        if restarted {
            run(&mut ui, Act::New(String::new()));
        } else {
            assert_eq!(ui.state.proj.as_deref(), Some("luna"));
        }
        assert_eq!(ui.state.draft.project, "luna");

        // Somebody archives it while the dialog is open.
        for (rev, archived) in [(2, true), (3, false)] {
            let mut f = fake.lock().unwrap();
            f.more = vec![moon("apollo", archived)];
            f.more[0].rev = format!("{rev}");
            f.more[0].data["rev"] = json!(f.more[0].rev);
            f.rev += 1;
            drop(f);
            round_now(&mut ui);
            wait(&mut ui, "the change", |s| {
                s.db.project(&id).is_none() == archived
            });
            if archived {
                assert!(on_screen(&mut ui, "Choose a project"));
                run(&mut ui, Act::Create);
                assert!(toasted(&ui.state, "This project is not in your workspace"));
                assert!(ui.state.holding() && ui.state.draft.title.text == "Land");
            }
        }
        run(&mut ui, Act::Create);
        let sent = arrived(&mut ui, &fake, "issue.create", 1);
        assert_eq!(sent[0]["fields"]["project"], id, "restarted: {restarted}");
    }
}
/// What somebody types about the draft of an agent belongs to the issue it becomes.
#[test]
fn a_comment_on_a_draft_waits_for_its_issue() {
    let (origin, fake) = serve();
    let proposal = |state: &str, rev: &str| {
        let data = json!({"id": R1, "rev": rev, "kind": "draft", "state": state, "author": A1, "reviewer": U1,
            "op": "issue.create", "expires_at": "2027-12-27T09:00:00Z",
            "input": {"id": I9, "mode": "draft", "fields": {"title": "Drafted"}}});
        row("proposal", R1, rev, data)
    };
    fake.lock().unwrap().more = vec![proposal("pending", "1")];
    let device = Device::new(&origin);
    let mut ui = desk(&device);
    run(&mut ui, Act::Open(I9.into()));
    let draft = format!("draft-{R1}");
    assert_eq!(ui.state.open.as_ref(), Some(&draft));
    ui.update(|s, _| s.comment = TextEdit::new(WORDS));
    run(&mut ui, Act::Comment);
    assert!(toasted(&ui.state, "Approve the draft first"));
    assert_eq!(ui.state.comment.text, WORDS);
    lands(&device, "the comment", |d| d.contains(WORDS));
    // Somebody approves it on another device.
    {
        let mut f = fake.lock().unwrap();
        let data = json!({"id": I9, "rev": "1", "creator": A1, "updated_at": AT, "number": 9,
            "title": "Drafted", "status": "todo", "priority": "none", "scope": "workspace"});
        f.more = vec![proposal("accepted", "2"), row("issue", I9, "1", data)];
        f.rev += 1;
    }
    round_now(&mut ui);
    wait(&mut ui, "the issue", |s| s.open.as_deref() == Some("Z-9"));
    assert_eq!(ui.state.comment.text, WORDS);
    run(&mut ui, Act::Comment);
    let sent = arrived(&mut ui, &fake, "issue.comment", 1);
    assert_eq!([&sent[0]["issue"], &sent[0]["body"]], [I9, WORDS]);
}

/// "Kept" is said once it is on the disk. A disk that takes nothing closes no dialog.
#[test]
fn a_dialog_stays_open_until_the_disk_has_its_text() {
    for (name, open, field) in DIALOGS {
        for (way, close) in WAYS {
            let what = format!("{name}, {way}");
            let (_fake, device, mut ui) = open_window();
            ui.hooks.on_key_capture = Some(crate::keys::capture);
            wait(&mut ui, "a list", |s| s.current);
            run(&mut ui, open());
            ui.update(|s, _| *field(s) = TextEdit::new(WORDS));
            ui.frame(0.5);
            let screen = ui.state.screen;
            let disk = full_disk(&device);
            close(&mut ui);
            ui.frame(1.0);
            assert!(ui.state.holding(), "{what}: closed");
            assert_eq!(field(&mut ui.state).text, WORDS, "{what}");
            assert_eq!(ui.state.screen, screen, "{what}: something else opened");
            assert!(toasted(&ui.state, "The dialog stays open"), "{what}");
            assert!(!toasted(&ui.state, "kept"), "{what}");
            disk.execute_batch("DROP TRIGGER full; DROP TRIGGER full_drafts")
                .unwrap();
            run(&mut ui, Act::CloseOverlay);
            assert!(ui.state.ov.is_none(), "{what}");
            assert!(stored(&device).contains(WORDS), "{what}: said too early");
            // The notice leads back.
            assert!(button(&mut ui, "Continue"), "{what}");
            run(&mut ui, Act::Resume(usize::MAX));
            assert_eq!(field(&mut ui.state).text, WORDS, "{what}");
        }
    }
}

/// Fields that lie on a screen and not in a dialog: whatever comes after typing puts them on the
/// disk, without a quit.
#[test]
fn a_field_on_a_screen_is_on_the_disk_after_the_next_action() {
    let (_fake, device, mut ui) = open_window();
    wait(&mut ui, "a list", |s| s.current);
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    ui.update(|s, tx| {
        s.comment = TextEdit::new("TypedComment");
        s.run(Act::Go(crate::state::Screen::Inbox), tx);
    });
    lands(&device, "the comment", |d| d.contains("TypedComment"));
    ui.update(|s, _| _ = s.reply.insert("ask".into(), TextEdit::new("TypedAnswer")));
    run(&mut ui, Act::OpenProject("checkout".into()));
    lands(&device, "the answer", |d| d.contains("TypedAnswer"));
    run(&mut ui, Act::Contact(ContactAct::Start));
    ui.frame(1.0);
    ui.update(|s, _| s.contacts.add = TextEdit::new("TypedContact"));
    // Esc leaves the field.
    press(&mut ui, Key::Escape);
    lands(&device, "the contact", |d| {
        ["TypedComment", "TypedAnswer", "TypedContact"].map(|w| d.contains(w)) == [true; 3]
    });
}
/// The caret stands in this field, at the end, and a person types. Then they pause, and no action of
/// any kind follows. The app hears every handler, as the real one does.
fn types_and_pauses(ui: &mut Window, key: &'static str, words: &str) {
    ui.poll = Some(State::poll);
    ui.frame(0.0);
    ui.update(|_, tx| tx.focus(key, false));
    ui.frame(1.0 / 60.0);
    types(ui, words);
    for _ in 0..90 {
        ui.frame(1.0 / 60.0);
    }
    ui.poll = None;
}
/// The app can end at any moment. What somebody typed is there again, although nothing happened after
/// the last letter: no click, no Esc and no other screen.
#[test]
fn what_somebody_types_outlives_a_crash_without_another_action() {
    let answer = |s: &State| s.reply.values().next().map(|e| e.text.clone());
    for (n, (name, open, field)) in DIALOGS.into_iter().enumerate() {
        let (_fake, device, mut ui) = open_window();
        ui.hooks.on_key_capture = Some(crate::keys::capture);
        wait(&mut ui, "a list", |s| s.current);
        run(&mut ui, open());
        let key = ["new-title", "newp-title", "question-input"][n];
        types_and_pauses(&mut ui, key, WORDS);
        assert_eq!(field(&mut ui.state).text, WORDS, "{name}");
        lands(&device, name, |d| d.contains(WORDS));
        let mut ui = died(&device, ui);
        wait(&mut ui, name, |s| s.ov.is_some());
        assert_eq!(field(&mut ui.state).text, WORDS, "{name}");
    }

    let (_fake, device, mut ui) = with_lena();
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    run(&mut ui, Act::Contact(ContactAct::Open(C1.into())));
    types_and_pauses(&mut ui, "contact-note", "TypedNote");
    lands(&device, "the note", |d| d.contains("TypedNote"));
    run(&mut ui, Act::Open("Z-42".into()));
    types_and_pauses(&mut ui, "comment", "TypedComment");
    lands(&device, "the comment", |d| d.contains("TypedComment"));
    run(&mut ui, Act::Go(crate::state::Screen::Inbox));
    types_and_pauses(&mut ui, "reply", "TypedAnswer");
    lands(&device, "the answer", |d| d.contains("TypedAnswer"));
    let mut ui = died(&device, ui);
    assert_eq!(answer(&ui.state).as_deref(), Some("TypedAnswer"));
    run(&mut ui, Act::Open("Z-42".into()));
    assert_eq!(ui.state.comment.text, "TypedComment");
    run(&mut ui, Act::OpenProject("checkout".into()));
    run(&mut ui, Act::Contact(ContactAct::Open(C1.into())));
    assert_eq!(ui.state.contacts.note.text, "TypedNote");
}
/// A title, a description and the details of a contact are saved once their field is left. A crash
/// leaves it too: the next start saves the words, once, and says so.
#[test]
fn a_field_left_by_a_crash_is_saved_at_the_next_start() {
    let (fake, device, mut ui) = with_lena();
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    run(&mut ui, Act::Open("Z-42".into()));
    types_and_pauses(&mut ui, "issue-title", " TypedTitle");
    types_and_pauses(&mut ui, "issue-desc", " TypedText");
    lands(&device, "the issue", |d| {
        d.contains("TypedTitle") && d.contains("TypedText")
    });
    assert!(sent::<Value>(&fake, "issue.update").is_empty(), "too early");
    let mut ui = died(&device, ui);
    wait(&mut ui, "the issue", |s| {
        s.queued == 0 && !sent::<Value>(&fake, "issue.update").is_empty()
    });
    assert!(toasted(&ui.state, "Z-42 edited"));
    lands(&device, "nothing twice", str::is_empty);
    let all: Vec<Value> = sent(&fake, "issue.update");
    assert_eq!(all.len(), 1, "{all:?}");
    let [title, body] = ["title", "body"].map(|k| all[0]["patch"][k].as_str().unwrap());
    assert!(title.ends_with(" TypedTitle") && title.starts_with(|c: char| c != ' '));
    assert!(body.contains("TypedText"), "{body}");
    assert_eq!(all[0]["expected"], "4", "the version it was typed on");

    run(&mut ui, Act::OpenProject("checkout".into()));
    run(&mut ui, Act::Contact(ContactAct::Open(C1.into())));
    types_and_pauses(&mut ui, "contact-name", " TypedName");
    lands(&device, "the contact", |d| d.contains("TypedName"));
    assert!(sent::<Value>(&fake, "contact.save").is_empty(), "too early");
    let mut ui = died(&device, ui);
    wait(&mut ui, "the contact", |s| {
        s.queued == 0 && !sent::<Value>(&fake, "contact.save").is_empty()
    });
    lands(&device, "nothing twice", str::is_empty);
    let all: Vec<Value> = sent(&fake, "contact.save");
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0]["name"], "Lena Vogt TypedName");
    assert!(
        all[0].get("company").is_none(),
        "only what was typed: {all:?}"
    );
    // The next start has nothing left to do.
    let ui = died(&device, ui);
    assert_eq!(sent::<Value>(&fake, "contact.save").len(), 1);
    drop(ui);
}
/// The answer to the last save is still on its way, for up to half a minute, and the person types on
/// in the same field. The disk does not wait for the network.
#[test]
fn what_is_typed_after_a_save_is_on_the_disk_before_its_answer() {
    let (fake, device, mut ui) = with_lena();
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    run(&mut ui, Act::Open("Z-42".into()));
    fake.lock().unwrap().hold = Some("issue.update");
    types_and_pauses(&mut ui, "issue-desc", " SecondLastWord");
    ui.update(|s, _| s.commit_inspector());
    wait(&mut ui, "the first save on its way", |_| {
        !fake.lock().unwrap().hung.is_empty()
    });
    types_and_pauses(&mut ui, "issue-desc", " NowAfter");
    lands(&device, "the words after the save", |d| {
        d.contains("SecondLastWord NowAfter")
    });
    fake.lock().unwrap().hold = None;
    let mut ui = died(&device, ui);
    let last = |f: &Mutex<Fake>| sent::<Value>(f, "issue.update").pop();
    wait(&mut ui, "both saves", |s| {
        s.queued == 0 && last(&fake).is_some_and(|w| w["patch"].to_string().contains("NowAfter"))
    });
    lands(&device, "nothing twice", str::is_empty);
}
/// The words are what the issue says by now, because another window saved them. Nothing is sent, and
/// they do not wait for a later start, when the issue may say something newer.
#[test]
fn a_field_that_needs_no_save_any_more_is_forgotten_at_once() {
    let (fake, device, mut ui) = with_lena();
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    let issue = ui.state.db.issue("Z-42").unwrap();
    let (r, title) = (issue.remote.clone().unwrap(), issue.title.clone());
    let lena = ui.state.db.contact(C1).unwrap().name.clone();
    drop(ui);
    let fields = json!([
        {"issue": r.id, "on": [r.id, r.rev], "patch": {"title": title}, "seen": null},
        {"contact": C1, "fields": [lena, null, null, null], "seen": null}]);
    let local = json!({"op": "drafts", "input": {"fields": fields}, "joins": null});
    let db = rusqlite::Connection::open(device.0.join("replica.sqlite3")).unwrap();
    let row = "INSERT OR REPLACE INTO conflicts(key,local,remote) VALUES('drafts',?1,'{}')";
    db.execute(row, [local.to_string()]).unwrap();
    drop(db);
    let mut ui = window(&device);
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    wait(&mut ui, "a list", |s| {
        s.db.issue("Z-42").is_some() && s.current
    });
    lands(&device, "nothing", str::is_empty);
    for op in ["issue.update", "contact.save"] {
        assert!(sent::<Value>(&fake, op).is_empty(), "{op}");
    }
}
/// The source of refused evidence is corrected in the open form. The newest words win over those the
/// refusal brought.
#[test]
fn corrected_evidence_outlives_a_crash_in_its_open_form() {
    let (fake, device) = with_an_agent();
    let mut ui = desk(&device);
    a_page(&mut ui);
    refuse(&fake, "page.save");
    rewrite(&mut ui, Some(0), "FirstWords");
    give(&mut ui, WORDS);
    submit(&mut ui);
    refused(&mut ui);
    run(&mut ui, Act::Wiki(Do::Again));
    assert_eq!(given(&ui), [WORDS, "Z-1"]);
    let form = format!("{:?}", ui.state.ov);
    types_and_pauses(&mut ui, "proof-note", " corrected");
    assert_eq!(format!("{:?}", ui.state.ov), form);
    let typed = ui.state.evidence.text.clone();
    assert!(typed.contains("corrected"), "{typed}");
    lands(&device, "the correction", |d| d.contains("corrected"));
    let mut ui = died(&device, ui);
    if ui.state.ov.is_none() {
        wait(&mut ui, "the refusal", |s| {
            s.ov.is_some() || s.kept().is_some_and(|k| k.proof.is_some())
        });
    }
    if ui.state.ov.is_none() {
        run(&mut ui, Act::Wiki(Do::Again));
    }
    assert_eq!(given(&ui), [&*typed, "Z-1"]);
}
/// Somebody who only looks at a field, or has stopped typing, wakes nothing.
#[test]
fn a_caret_alone_writes_nothing_and_wakes_nothing() {
    let (_fake, device, mut ui) = open_window();
    ui.hooks.on_key_capture = Some(crate::keys::capture);
    wait(&mut ui, "a list", |s| s.current);
    run(&mut ui, Act::Open("Z-42".into()));
    types_and_pauses(&mut ui, "comment", "TypedComment");
    lands(&device, "the comment", |d| d.contains("TypedComment"));
    let idle = |s: &State| !s.waits_for_drafts();
    assert!(idle(&ui.state), "it was written and asks again");
    ui.poll = Some(State::poll);
    for _ in 0..90 {
        ui.frame(1.0 / 60.0);
        assert!(idle(&ui.state));
    }
}
