//! The wiki driven like a person drives it: real key events through a headless Rune runtime.
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};
use zack_app::document::edit::{Editor, Pick};
use zack_app::model::Arc;
use zack_app::state::wiki::Do;
use zack_app::state::{Act, MenuItem, State};
use zack_app::theme::{Accent, Theme};
use zack_app::{keys, views};

struct Ui(Runtime<State>, f64);
impl Ui {
    fn of(md: &str) -> Self {
        let mut db = zack_app::demo::db();
        db.page_mut("payments").unwrap().md = md.into();
        let mut s = State::new(db, Theme::Dark, Accent::Steel);
        s.apply(Act::OpenPage("payments".into()));
        let mut rt = Runtime::new(s, views::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.hooks.on_key_capture = Some(keys::capture);
        rt.enable_key_warnings();
        let mut ui = Self(rt, 0.0);
        ui.frames();
        ui
    }
    /// A few frames, so focus that waits for a new block arrives.
    fn frames(&mut self) {
        // Many steps here change the state without an event.
        self.0.invalidate();
        for _ in 0..4 {
            self.1 += 1.0 / 60.0;
            self.0.frame(self.1);
        }
    }
    fn press(&mut self, key: Key, mods: Mods) {
        self.0.key(KeyEvent { key, mods });
        self.frames();
    }
    fn key(&mut self, key: Key) {
        self.press(key, Mods::default());
    }
    fn cmd(&mut self, c: char) {
        let mods = Mods {
            ctrl: !cfg!(target_os = "macos"),
            cmd: true,
            ..Mods::default()
        };
        self.press(Key::Command(c), mods);
    }
    fn shift(&mut self, key: Key) {
        let mods = Mods {
            shift: true,
            ..Mods::default()
        };
        self.press(key, mods);
    }
    /// Letters one at a time, `\n` as Enter and `\t` as Tab.
    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.key(match c {
                '\n' => Key::Enter,
                '\t' => Key::Tab,
                c => Key::Text(c.to_string()),
            });
        }
    }
    fn click(&mut self, key: &str) {
        let (x, y) = self
            .0
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not on screen"));
        self.0.pointer_down(x, y);
        self.0.pointer_up(x, y);
        self.frames();
    }
    fn block(&self, n: usize) -> u64 {
        self.0.state.wiki.ed.doc.blocks[n].id
    }
    /// Put the caret at the end of a block.
    fn enter(&mut self, n: usize) {
        let id = self.block(n);
        self.0.update(|s, tx| s.run(Act::Wiki(Do::Write(id)), tx));
        self.frames();
        self.click(&format!("text-{id}"));
        self.key(Key::End);
    }
    /// What is saved now, without waiting for the pause.
    fn md(&mut self) -> String {
        self.0.state.wiki_save();
        let page = self.0.state.page.clone();
        self.0.state.db.page(&page).unwrap().md.clone()
    }
}

const PAGE: &str = "# Title #\n\nFirst line\nsecond line  \nthird\n\n1. one\n   - [ ] deep\n   - [x] done\n2. two\n\n```rust\nfn main() {\n\n    ok();\n}\n```\n\n| a | b |\n|:--|--:|\n| 1 | 2 |\n\n> said\n> so\n\n***\n![pic](a.png)\n\nLast";

#[test]
fn editing_one_block_leaves_every_other_byte() {
    let mut ui = Ui::of(PAGE);
    ui.enter(1);
    ui.write("X");
    let md = ui.md();
    let at = md.find('X').unwrap();
    assert_eq!([&md[..at], &md[at + 1..]].concat(), PAGE);
}

#[test]
fn looking_at_a_block_changes_nothing() {
    let mut ui = Ui::of(PAGE);
    for n in 0..5 {
        ui.enter(n);
    }
    ui.key(Key::Escape);
    ui.key(Key::Escape);
    assert_eq!(ui.md(), PAGE);
    assert!(!ui.0.state.wiki_unsaved());
}

#[test]
fn a_new_title_leaves_the_text_alone() {
    let mut ui = Ui::of(PAGE);
    ui.click("wiki-title");
    ui.cmd('a');
    ui.write("Money");
    assert_eq!(ui.md(), PAGE);
    assert_eq!(ui.0.state.db.page("payments").unwrap().name, "Money");
}

#[test]
fn a_page_is_written_without_leaving_the_keyboard() {
    let mut ui = Ui::of("");
    ui.enter(0);
    ui.write("# Plan\nFirst step\n- one\n\ttwo\n\n\n[] call Zoë\n\n> said\n\n```rust\n");
    ui.write("let a = 1;");
    assert_eq!(
        ui.md(),
        "# Plan\n\nFirst step\n\n- one\n  - two\n\n- [ ] call Zoë\n\n> said\n\n```rust\nlet a = 1;\n```"
    );
}

/// A slow machine hands over several keys before it draws again.
#[test]
fn keys_that_come_faster_than_frames_are_all_kept() {
    let text = "Eins\n- one\n\ttwo\n\n\n[] do\n\n> said\n\n# Head\nend";
    let want = "Eins\n\n- one\n  - two\n\n- [ ] do\n\n> said\n\n# Head\n\nend";
    for at_once in [1, 2, 3, 7, 1000] {
        let mut ui = Ui::of("");
        ui.enter(0);
        for keys in text.chars().collect::<Vec<_>>().chunks(at_once) {
            for c in keys {
                let key = match c {
                    '\n' => Key::Enter,
                    '\t' => Key::Tab,
                    c => Key::Text(c.to_string()),
                };
                ui.0.key(KeyEvent {
                    key,
                    mods: Mods::default(),
                });
            }
            ui.1 += 1.0 / 60.0;
            ui.0.frame(ui.1);
        }
        ui.frames();
        assert_eq!(ui.md(), want, "{at_once} keys a frame");
    }
}

#[test]
fn undo_goes_back_to_the_first_byte_and_redo_returns() {
    let mut ui = Ui::of(PAGE);
    ui.enter(1);
    ui.write(" more\nnext");
    let after = ui.md();
    for _ in 0..12 {
        ui.cmd('z');
    }
    assert_eq!(ui.md(), PAGE);
    for _ in 0..12 {
        ui.cmd('y');
    }
    assert_eq!(ui.md(), after);
}

#[test]
fn the_first_save_of_a_new_page_leaves_caret_and_menu_alone() {
    for mark in ["/", "[["] {
        let mut ui = Ui::of("");
        ui.click("page-new");
        ui.write("Zahlungen\nHello\n");
        ui.write(mark);
        for n in 0..90 {
            ui.1 += 1.0 / 60.0;
            if n == 20 {
                // Every timer is due, the one that saves as well.
                ui.0.update(|s, tx| _ = s.poll(f64::MAX, tx));
            }
            ui.0.frame(ui.1);
            assert!(ui.0.find("caret-menu").is_some(), "{mark} frame {n}");
        }
        assert_eq!(ui.0.state.page, "zahlungen");
        assert!(!ui.0.state.wiki_unsaved());
        ui.write("x");
        assert_eq!(ui.md(), format!("Hello\n\n{mark}x"));
    }
}

#[test]
fn the_menu_at_the_caret_makes_blocks_and_links() {
    let mut ui = Ui::of("Start\n");
    ui.enter(0);
    ui.write("\n/head");
    assert!(ui.0.find("caret-menu").is_some());
    ui.key(Key::Down);
    ui.write("\nTwo\nsee [[");
    assert!(ui.0.find("caret-menu").is_some());
    let first = ui.0.state.wiki_choices()[0].2.clone();
    ui.write("\n.");
    let zack_app::state::wiki::Choice::Page(slug) = first else {
        panic!("{first:?}")
    };
    assert_eq!(ui.md(), format!("Start\n\n## Two\n\nsee [[{slug}]].\n"));
    assert!(
        ui.0.state
            .db
            .page(&slug)
            .unwrap()
            .back
            .contains(&"payments".into())
    );
}

#[test]
fn whole_blocks_are_picked_moved_and_removed_with_keys() {
    let mut ui = Ui::of("a\n\nb\n\nc\n");
    ui.enter(0);
    ui.shift(Key::Down);
    ui.key(Key::Backspace);
    assert_eq!(ui.md(), "c\n");
    ui.cmd('z');
    assert_eq!(ui.md(), "a\n\nb\n\nc\n");
}

/// The page as somebody else saved it in the meantime.
fn theirs(ui: &mut Ui, md: &str) {
    let mut db = ui.0.state.db.clone();
    db.page_mut("payments").unwrap().md = md.into();
    ui.0.state.replace_db(db);
    ui.frames();
}

#[test]
fn a_change_from_elsewhere_joins_the_one_being_written() {
    let mut ui = Ui::of("one\n\ntwo\n");
    ui.enter(0);
    ui.write("!");
    theirs(&mut ui, "one\n\ntwo\n\nthree\n");
    ui.write("?");
    assert_eq!(ui.md(), "one!?\n\ntwo\n\nthree\n");
}

#[test]
fn two_versions_of_a_line_wait_for_a_person() {
    let mut ui = Ui::of("one\n\ntwo\n");
    ui.enter(0);
    ui.write("!");
    theirs(&mut ui, "ONE\n\ntwo\n");
    assert!(ui.0.state.disputed());
    // Neither version is written over the other one.
    assert_eq!(ui.md(), "ONE\n\ntwo\n");
    ui.0.state.apply(Act::Wiki(Do::Settle(0, Pick::Both)));
    let md = ui.md();
    assert!(md.contains("ONE") && md.contains("one!"), "{md}");
}

#[test]
fn pages_are_made_moved_and_archived_with_undo() {
    let mut ui = Ui::of("x\n");
    ui.click("page-new");
    ui.write("Über Größe\nText");
    ui.md();
    assert_eq!(ui.0.state.page, "ueber-groesse");
    let p = ui.0.state.db.page(&ui.0.state.page).unwrap();
    assert_eq!((&*p.name, &*p.md), ("Über Größe", "Text"));
    let parent = Some("payments".to_string());
    ui.0.state
        .apply(Act::Wiki(Do::Move("ueber-groesse".into(), parent.clone())));
    assert_eq!(ui.0.state.page, "payments/ueber-groesse");
    assert_eq!(ui.0.state.db.page(&ui.0.state.page).unwrap().parent, parent);
    ui.0.state.apply(Act::Wiki(Do::Archive("payments".into())));
    assert!(ui.0.state.db.page("payments").is_none());
    let top = ui.0.state.db.page("payments/ueber-groesse").unwrap();
    assert_eq!(top.parent, None);
    for _ in 0..2 {
        ui.0.state.undo(true);
    }
    assert_eq!(ui.0.state.db.page("payments").unwrap().md, "x\n");
    let p = ui.0.state.db.page("ueber-groesse").unwrap();
    assert_eq!((&*p.name, &*p.md, &p.parent), ("Über Größe", "Text", &None));
}

fn long(lines: usize) -> String {
    let mut md = String::from("# Long\n\n");
    for n in 0..lines / 5 {
        md += &match n % 5 {
            0 => format!("## Part {n}\n\nSome **bold** words about [[brand]] and Z-42.\n\n"),
            1 => format!("- one {n}\n  - two\n- three\n\n"),
            2 => format!("```rust\nlet part = {n};\n```\n\n"),
            3 => format!("1. first {n}\n2. second\n3. third\n\n"),
            _ => {
                format!("A paragraph with `code` and a [link](https://a.example/{n}).\nMore.\n\n\n")
            }
        };
    }
    md
}

#[test]
fn five_thousand_lines_only_build_what_is_on_screen() {
    let md = long(5000);
    assert!(md.lines().count() >= 4000);
    let mut ui = Ui::of(&md);
    let shown = |ui: &Ui| {
        let e = ui.0.elements();
        let keys = e.iter().filter_map(|e| e.key.as_deref());
        keys.filter(|k| k.starts_with("body-")).count()
    };
    assert!((10..150).contains(&shown(&ui)), "{} rows", shown(&ui));
    ui.enter(1);
    let mut worst = 0.0_f64;
    for c in "schnell getippt".chars() {
        let start = std::time::Instant::now();
        let key = Key::Text(c.to_string());
        ui.0.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        ui.1 += 1.0 / 60.0;
        ui.0.frame(ui.1);
        worst = worst.max(start.elapsed().as_secs_f64() * 1000.0);
    }
    eprintln!("slowest letter: {worst:.1} ms");
    // The last block is reached without walking there.
    let last = ui.0.state.wiki.ed.doc.blocks.len() - 1;
    let id = ui.block(last);
    ui.0.update(|s, tx| s.run(Act::Wiki(Do::Write(id)), tx));
    ui.frames();
    ui.write("!");
    assert!(ui.md().trim_end().ends_with('!'));
    assert!(shown(&ui) < 150);
}

impl Ui {
    fn middle(&self, key: &str) -> (f32, f32) {
        self.0
            .find(key)
            .unwrap_or_else(|| panic!("{key} is not on screen"))
    }
    /// Press on one element, go to another in steps and let go there.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.0.pointer_move(from.0, from.1);
        self.frames();
        self.0.pointer_down(from.0, from.1);
        self.frames();
        for n in 1..=8 {
            let at = |a: f32, b: f32| a + (b - a) * n as f32 / 8.0;
            self.0.pointer_move(at(from.0, to.0), at(from.1, to.1));
            self.frames();
        }
        self.0.pointer_up(to.0, to.1);
        self.frames();
    }
}

#[test]
fn a_composition_is_text_only_when_it_is_done() {
    let mut ui = Ui::of("");
    ui.enter(0);
    ui.0.ime(Ime::Enabled);
    for (text, at) in [("に", 3), ("にほ", 6), ("日本", 6)] {
        ui.0.ime(Ime::Preedit(text.into(), Some((at, at)), vec![]));
        ui.frames();
        assert_eq!(ui.md(), "");
    }
    // Enter chooses a word here. It must not split the paragraph.
    ui.0.ime(Ime::Preedit(String::new(), None, vec![]));
    ui.0.ime(Ime::Commit("日本".into()));
    ui.frames();
    ui.write(" äöü ß 🦀");
    assert_eq!(ui.md(), "日本 äöü ß 🦀");
}

#[test]
fn markdown_and_web_pages_are_pasted_as_blocks() {
    let mut ui = Ui::of("start\n");
    ui.enter(0);
    ui.key(Key::Enter);
    ui.0.paste("## Head\n\n- a\n- b\n\n> q");
    ui.frames();
    assert_eq!(ui.md(), "start\n\n## Head\n\n- a\n- b\n\n> q\n");
    ui.cmd('z');
    assert_eq!(ui.md().trim_end(), "start");
    let html = "<h2>Web</h2><p>is <b>bold</b></p>";
    let c = rune::ClipboardContent::new("Web\nis bold").with_html(html);
    ui.0.paste_content(c);
    ui.frames();
    assert_eq!(ui.md(), "start\n\n## Web\n\nis **bold**\n");
}

#[test]
fn the_mouse_selects_across_blocks_and_moves_one() {
    let mut ui = Ui::of("alpha\n\nbravo\n\ncharlie\n\ndelta\n");
    let key = |ui: &Ui, n: usize, what: &str| format!("{what}-{}", ui.block(n));
    let (a, c) = (key(&ui, 0, "text"), key(&ui, 2, "text"));
    let (from, to) = (ui.middle(&a), ui.middle(&c));
    ui.drag(from, to);
    let ids = (ui.block(0), ui.block(2));
    assert_eq!(ui.0.state.wiki.ed.picked, Some(ids));
    ui.key(Key::Escape);
    // The last block by its handle to the top.
    let (d, a) = (key(&ui, 3, "handle"), key(&ui, 0, "text"));
    let (from, to) = (ui.middle(&d), ui.middle(&a));
    ui.drag(from, (to.0, to.1 - 10.0));
    assert_eq!(ui.md(), "delta\n\nalpha\n\nbravo\n\ncharlie\n");
    assert_eq!(ui.0.state.wiki.gap, None);
}

#[test]
fn a_diagram_that_does_not_parse_says_so() {
    let mut ui = Ui::of(
        "```mermaid\nflowchart LR\n a --> \n```\n\n```mermaid\nflowchart LR\n a --> b\n```\n",
    );
    let words = |ui: &Ui| {
        let e = ui.0.elements();
        e.iter()
            .filter_map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join("|")
    };
    assert_eq!(words(&ui).matches("Not a diagram yet").count(), 1);
    let id = ui.block(1);
    ui.0.update(|s, tx| s.run(Act::Wiki(Do::Source(id, true)), tx));
    ui.frames();
    ui.click(&format!("text-{id}"));
    ui.key(Key::End);
    ui.write(";");
    assert!(ui.md().contains(';'));
}

#[test]
fn a_page_moves_by_dragging_it_in_the_tree() {
    let mut ui = Ui::of("x\n");
    let other = "import";
    let (from, to) = (
        ui.middle("page-payments"),
        ui.middle(&format!("page-{other}")),
    );
    ui.drag(from, to);
    assert_eq!(ui.0.state.page, format!("{other}/payments"));
    ui.0.state.undo(true);
    assert_eq!(ui.0.state.page, "payments");
}

// ── What people do every day must not lose or change a word ────────────────

/// Every kind of block, the ones that are easy to lose first.
const ALL: &str = "# Rota\n\nSee [the *plan*](https://plan.example/a_b) and [[import]].\n\n| Owner | Time |\n|:------|-----:|\n| Ops   | 14:00 \\| 15:00 |\n| QA    | 16:00 |\n\n- [ ] open\n  - [x] done\n    1. deep\n- plain\n\n```sh\nzack   deploy --to \"previous\"\n\n  indented\n```\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n> said\n> twice\n\n***\n\n![pic](https://a.example/p.png)\n\n<div>raw</div>\n\nLast `code_` &amp; ~~old~~ words";

impl Ui {
    fn board(&mut self) -> rune::clipboard::MemoryClipboard {
        let board = rune::clipboard::memory();
        self.0.use_clipboard(&board);
        board
    }
    /// Every block of the page picked, no caret.
    fn pick_all(&mut self) {
        self.enter(0);
        self.key(Key::Escape);
        self.cmd('a');
    }
    fn open(&mut self, page: &str) {
        self.0.update(|s, tx| s.run(Act::OpenPage(page.into()), tx));
        self.frames();
    }
    /// The page gets an id as on a real server, and a second page to go to.
    fn live(md: &str) -> Self {
        let mut ui = Self::of(md);
        let mut db = ui.0.state.db.clone();
        for (n, p) in db.pages.iter_mut().map(Arc::make_mut).enumerate() {
            p.remote = Some(zack_app::model::Remote {
                id: format!("id-{n}"),
                rev: "1".into(),
            });
        }
        ui.0.state = State::new(db, Theme::Dark, Accent::Steel);
        ui.open("payments");
        ui
    }
    fn change(&mut self, f: impl FnOnce(&mut zack_app::model::Db)) {
        self.md();
        let mut db = self.0.state.db.clone();
        f(&mut db);
        self.0.state.replace_db(db);
        self.frames();
    }
}

#[test]
fn cut_and_paste_of_a_whole_page_changes_nothing() {
    let mut ui = Ui::of(ALL);
    ui.board();
    ui.pick_all();
    ui.cmd('x');
    assert_eq!(ui.md().trim(), "");
    ui.cmd('v');
    assert_eq!(ui.md(), ALL);
    // The same into a new page, from a copy.
    ui.pick_all();
    ui.cmd('c');
    ui.click("page-new");
    ui.write("Copy\n");
    ui.cmd('v');
    assert_eq!(ui.md().trim_end(), ALL);
    assert_eq!(ui.0.state.page, "copy");
}

#[test]
fn picked_blocks_are_replaced_by_what_is_pasted() {
    let md = "one\n\ntwo\n\nthree\n";
    let mut ui = Ui::of(md);
    let board = ui.board();
    board.set_text("Friday");
    ui.enter(0);
    ui.key(Key::Escape);
    ui.shift(Key::Down);
    ui.cmd('v');
    assert_eq!(ui.md(), "Friday\n\nthree\n");
    ui.write("!");
    assert_eq!(ui.md(), "Friday!\n\nthree\n");
    ui.cmd('z');
    ui.cmd('z');
    assert_eq!(ui.md(), md);
}

const LETTERS: &str =
    "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZäöüß漢 1234567890.,-+=[]/?#";

type Place = (String, Box<dyn Fn(&mut Ui)>);
/// Every place somebody can be in on the page: each block, a cell, several blocks, the title, none.
fn places(ui: &Ui) -> Vec<Place> {
    let mut all: Vec<Place> = vec![];
    for (n, b) in ui.0.state.wiki.ed.doc.blocks.iter().enumerate() {
        let id = b.id;
        let write = move |ui: &mut Ui| {
            ui.0.update(|s, tx| s.run(Act::Wiki(Do::Write(id)), tx));
            ui.frames();
        };
        let name = format!("block {n}, {:?}", b.kind);
        all.push((name.clone(), Box::new(write)));
        all.push((
            format!("{name}, picked"),
            Box::new(move |ui| {
                ui.0.update(|s, tx| s.run(Act::Wiki(Do::Pick(id)), tx));
                ui.frames();
            }),
        ));
        for up in [false, true] {
            all.push((
                format!("{name} and its neighbour, up: {up}"),
                Box::new(move |ui| {
                    write(ui);
                    ui.key(Key::Escape);
                    ui.shift(if up { Key::Up } else { Key::Down });
                }),
            ));
        }
    }
    all.push(("all of it".into(), Box::new(Ui::pick_all)));
    all.push(("the title".into(), Box::new(|ui| ui.click("wiki-title"))));
    all.push(("nowhere".into(), Box::new(|_| {})));
    all
}

/// Esc leaves the text. No letter after it is a word in the page, wherever somebody was. Each place gets
/// other letters, and all of them come up several times.
#[test]
fn letters_after_esc_change_no_text() {
    let count = places(&Ui::of(ALL)).len();
    assert!(count > 40, "{count}");
    let mut letters = LETTERS.chars().cycle();
    for n in 0..count {
        for escs in [1, 2] {
            let mut ui = Ui::of(ALL);
            let (name, go) = places(&ui).swap_remove(n);
            go(&mut ui);
            for _ in 0..escs {
                ui.key(Key::Escape);
            }
            let word: String = letters.by_ref().take(3).collect();
            ui.write(&word);
            ui.0.state.wiki_save();
            let p = ui.0.state.db.page("payments").unwrap();
            assert_eq!(p.md, ALL, "{name}, {escs} times Esc, {word}");
            assert_eq!(p.name, "Payments", "{name}, {escs} times Esc, {word}");
        }
    }
}

/// All blocks picked with Cmd A and no caret anywhere.
#[test]
fn letters_after_everything_is_picked_change_no_text() {
    for word in ["x", "gi", "c", "zz", "Weg damit"] {
        let mut ui = Ui::of(ALL);
        ui.pick_all();
        ui.write(word);
        ui.0.state.wiki_save();
        assert_eq!(ui.0.state.db.page("payments").unwrap().md, ALL, "{word}");
    }
}

/// With a block picked the keys do what they do everywhere: Z undoes and leaves no caret behind, C
/// opens a new issue. Enter, Delete and Backspace still mean the block.
#[test]
fn keys_mean_the_same_with_a_block_picked() {
    use zack_app::state::Overlay;
    for escs in [1, 2] {
        let mut ui = Ui::of("one\n\ntwo\n");
        ui.enter(0);
        ui.write("word");
        for _ in 0..escs {
            ui.key(Key::Escape);
        }
        assert_eq!(ui.md(), "oneword\n\ntwo\n");
        ui.write("z");
        assert_eq!(ui.md(), "one\n\ntwo\n");
        assert_eq!(ui.0.state.wiki.ed.picked.is_some(), escs == 1);
        ui.write("c");
        assert!(matches!(ui.0.state.ov, Some(Overlay::NewIssue)));
        assert_eq!(ui.md(), "one\n\ntwo\n");
    }
    let picked = || {
        let mut ui = Ui::of("one\n\ntwo\n");
        ui.enter(0);
        ui.key(Key::Escape);
        ui
    };
    let mut ui = picked();
    ui.write("c");
    assert!(matches!(ui.0.state.ov, Some(Overlay::NewIssue)));
    for key in [Key::Backspace, Key::Delete] {
        let mut ui = picked();
        ui.key(key);
        assert_eq!(ui.md(), "two\n");
    }
    let mut ui = picked();
    ui.key(Key::Enter);
    ui.write("!");
    assert_eq!(ui.md(), "one!\n\ntwo\n");
}

fn two_branches() -> Ui {
    let mut ui = Ui::live("x\n");
    ui.change(|db| {
        db.page_mut("regions").unwrap().parent = Some("import".into());
        db.sort_pages();
    });
    ui
}

#[test]
fn an_arrow_changes_the_tree_without_opening_a_page() {
    let mut ui = two_branches();
    ui.click("branch-import");
    assert_eq!(ui.0.state.page, "payments");
    assert!(ui.0.find("page-regions").is_some());
    ui.click("page-import");
    ui.click("page-import");
    assert_eq!(ui.0.state.page, "import");
    assert!(ui.0.find("page-regions").is_some());
    assert!(ui.0.find("page-refunds").is_some());
    ui.0.update(|_, tx| tx.focus("page-payments", true));
    ui.frames();
    ui.0.update(|_, tx| assert_eq!(tx.focused(), Some("page-payments")));
    ui.key(Key::Left);
    assert!(ui.0.find("page-refunds").is_none());
    ui.key(Key::Right);
    assert!(ui.0.find("page-refunds").is_some());
    assert_eq!(ui.0.state.page, "import");
}

#[test]
fn an_arrow_in_feedback_moves_the_caret_without_folding_the_tree() {
    use zack_app::state::feedback;
    let mut ui = two_branches();
    ui.click("branch-import");
    ui.0.update(|_, tx| tx.focus("page-import", true));
    ui.frames();
    ui.0.update(|s, tx| s.run(feedback::Do::Open.into(), tx));
    ui.frames();
    ui.write("ac");
    ui.key(Key::Left);
    ui.write("b");
    assert_eq!(ui.0.state.feedback.text.text, "abc");
    ui.key(Key::Escape);
    assert!(ui.0.find("page-regions").is_some());
    assert_eq!(ui.0.state.page, "payments");
}

#[test]
fn a_fold_above_the_open_page_survives_sync_until_a_link_leads_back() {
    use zack_app::document::inline::Style;
    let mut ui = two_branches();
    ui.open("refunds");
    ui.click("branch-payments");
    ui.change(|_| {});
    assert_eq!(ui.0.state.page, "refunds");
    assert!(ui.0.find("page-refunds").is_none());
    ui.open("regions");
    ui.0.update(|s, tx| s.open_link(Style::Page("refunds".into()), tx));
    ui.frames();
    assert_eq!(ui.0.state.page, "refunds");
    assert!(ui.0.find("page-refunds").is_some());
    assert!(ui.0.find("page-regions").is_some());
    ui.click("branch-import");
    ui.change(|db| {
        db.page_mut("refunds").unwrap().parent = Some("import".into());
        db.sort_pages();
    });
    assert!(ui.0.find("page-refunds").is_some());
}

#[test]
fn tree_tools_change_branches_and_leave_the_editor_alone() {
    let mut ui = two_branches();
    ui.open("refunds");
    let branches = |ui: &Ui| ["page-refunds", "page-regions"].map(|key| ui.0.find(key).is_some());
    ui.click("tree-unfold");
    assert_eq!(branches(&ui), [true, true]);
    ui.click("tree-fold");
    assert_eq!(branches(&ui), [false, false]);
    ui.click("tree-show");
    assert_eq!(branches(&ui), [true, false]);
    assert_eq!(ui.0.state.page, "refunds");
    ui.click("tree-unfold");
    ui.click("tree-auto");
    assert_eq!(branches(&ui), [true, false]);
    ui.open("regions");
    assert_eq!(branches(&ui), [false, true]);
    ui.click("tree-auto");
    assert_eq!(branches(&ui), [false, true]);
    ui.open("refunds");
    assert_eq!(branches(&ui), [true, true]);
}

#[test]
fn showing_a_distant_page_only_draws_the_rows_near_it() {
    let mut ui = Ui::of("x\n");
    ui.change(|db| {
        let sample = db.page("refunds").unwrap().clone();
        for n in db.pages.len()..1400 {
            let mut p = sample.clone();
            p.id = format!("item-{n}");
            p.name = format!("Item {n:04}");
            db.pages.push(p.into());
        }
        db.sort_pages();
    });
    ui.open("item-1399");
    ui.click("tree-fold");
    ui.click("tree-unfold");
    let rows =
        ui.0.elements()
            .iter()
            .filter(|e| e.role == "treeitem")
            .count();
    assert!((2..100).contains(&rows), "{rows} rows drawn");
    ui.click("tree-fold");
    ui.click("tree-show");
    let (_, y) = ui.middle("page-item-1399");
    assert!((0.0..900.0).contains(&y));
}

#[test]
fn the_tree_unfolds_on_the_way_to_the_open_page() {
    let mut ui = Ui::of("x\n");
    let rows = |ui: &Ui| -> Vec<String> {
        let pages = ui.0.state.db.pages.iter();
        let there = pages.filter(|p| ui.0.find(&format!("page-{}", p.id)).is_some());
        there.map(|p| p.id.clone()).collect()
    };
    let all = [
        "payments", "webhooks", "refunds", "import", "regions", "release",
    ];
    assert_eq!(rows(&ui), all);
    ui.open("import");
    assert_eq!(rows(&ui), all);
    ui.open("refunds");
    assert_eq!(rows(&ui), all);
    // A page never goes below one that stands below it.
    let into = Some("refunds".to_string());
    ui.0.state
        .apply(Act::Wiki(Do::Move("payments".into(), into)));
    assert_eq!(ui.0.state.db.page("payments").unwrap().parent, None);
}

#[test]
fn the_clipboard_goes_into_code_and_cells_as_it_is() {
    let web = rune::ClipboardContent::new("a | b\n  c").with_html("<p><b>a | b</b></p><p>c</p>");
    let mut ui = Ui::of("```\nx\n```\n");
    ui.enter(0);
    ui.0.paste_content(web);
    ui.frames();
    assert_eq!(ui.md(), "```\nxa | b\n  c\n```\n");
}

#[test]
fn undo_waits_until_somebody_comes_back_to_the_page() {
    let mut ui = Ui::live("base\n\nother\n");
    ui.enter(0);
    ui.write("word");
    ui.open("import");
    // Meanwhile somebody else writes in another part of it.
    ui.change(|db| db.page_mut("payments").unwrap().md = "baseword\n\nother, theirs\n".into());
    ui.open("payments");
    assert_eq!(ui.md(), "baseword\n\nother, theirs\n");
    ui.write("z");
    assert_eq!(ui.md(), "base\n\nother, theirs\n");
}

#[test]
fn z_takes_back_whatever_was_done_last() {
    let mut ui = Ui::live("base\n");
    ui.enter(0);
    ui.write("word");
    ui.key(Key::Escape);
    ui.key(Key::Escape);
    ui.md();
    ui.0.state.apply(Act::Wiki(Do::Move(
        "payments".into(),
        Some("import".into()),
    )));
    ui.frames();
    assert_eq!(ui.0.state.page, "import/payments");
    ui.write("z");
    assert_eq!(ui.0.state.page, "payments");
    assert_eq!(ui.md(), "baseword\n");
    ui.write("z");
    assert_eq!(ui.md(), "base\n");
}

#[test]
fn an_open_choice_looks_the_same_every_time() {
    let mut ui = Ui::live("base\n\nother\n");
    ui.enter(0);
    ui.write(" mine");
    let theirs = "base theirs\n\nother\n\nREMOTE\n";
    let mut db = ui.0.state.db.clone();
    db.page_mut("payments").unwrap().md = theirs.into();
    ui.0.state.replace_db(db);
    ui.frames();
    assert!(ui.0.state.disputed());
    let look = |ui: &Ui| {
        let ed = &ui.0.state.wiki.ed;
        let theirs: Vec<String> = ed.disputes.iter().map(|d| d.theirs.clone()).collect();
        (ed.doc.markdown(), theirs)
    };
    let first = look(&ui);
    assert_eq!(first.0.matches("REMOTE").count(), 1);
    for n in 0..10 {
        // Once with the editor put aside, once from what is on the disk.
        ui.open("import");
        if n % 2 == 1 {
            let kept = ui.0.state.wiki.kept.clone();
            let db = ui.0.state.db.clone();
            ui.0.state = State::new(db, Theme::Dark, Accent::Steel);
            ui.open("import");
            ui.0.state.wiki.kept = kept;
        }
        ui.open("payments");
        assert_eq!(look(&ui), first, "opened {n} times");
    }
    // The block of mine is gone, the choice is not.
    let id = ui.block(0);
    ui.0.state.wiki.ed.pick(id, id);
    ui.0.state.apply(Act::Wiki(Do::Delete));
    ui.frames();
    assert!(ui.0.state.disputed());
    ui.words("Take theirs");
    ui.0.state.apply(Act::Wiki(Do::Settle(0, Pick::Theirs)));
    assert_eq!(ui.md(), theirs);
}

#[test]
fn words_of_a_page_that_is_gone_are_found_again() {
    let lose = || {
        let mut ui = Ui::live("base\n\nsecret of theirs\n");
        ui.enter(0);
        ui.write(" and mine");
        let mut db = ui.0.state.db.clone();
        db.pages.retain(|p| p.id != "payments");
        ui.0.state.replace_db(db);
        ui.frames();
        let page = ui.0.state.not_saved()[0].page.clone();
        ui.click(&format!("not-saved-{page}"));
        ui
    };
    let mut ui = lose();
    let board = ui.board();
    ui.press_button("Copy");
    let copied = board.text().unwrap().to_string();
    assert_eq!(copied, "base and mine\n\nsecret of theirs\n");
    // Shown is what this person wrote, each block of it whole.
    ui.words("base and mine");
    let all = ui.0.elements();
    assert!(
        !all.iter()
            .any(|e| e.text.as_deref() == Some("secret of theirs"))
    );
    ui.press_button("Discard");
    assert!(ui.0.find("not-saved").is_none());
    ui.0.state.undo(true);
    ui.frames();
    ui.press_button("Save as a new page");
    assert_eq!(ui.md(), "base and mine\n\nsecret of theirs\n");
    assert!(ui.0.find("not-saved").is_none());
}

/// Words that also stood in the old text, a block that stands there twice, only the title, or only
/// something taken out: whatever the edit was, all of it can be copied and saved.
#[test]
fn every_edit_of_a_lost_page_can_be_copied_and_saved() {
    let old = "The deploy is not ready to ship today.\n\nSecond\n";
    for (title, md, shown) in [
        ("Payments", "ship today\n\nSecond\n", "ship today"),
        ("Payments", "Second\n\nSecond\n", "Second"),
        (
            "New name",
            old,
            "The title was Payments, now it is New name.",
        ),
        (
            "Payments",
            "Second\n",
            "Not saved. This page is no longer there. You only took text out of it.",
        ),
    ] {
        let mut ui = Ui::live(old);
        ui.0.state.db.page_mut("payments").unwrap().name = "Payments".into();
        ui.open("import");
        ui.open("payments");
        ui.0.state.wiki.ed = Editor::open(md);
        ui.0.state.wiki.title = rune::TextEdit::new(title.to_string());
        let id = ui.block(0);
        ui.0.update(|s, tx| s.wiki_typed(id.into(), tx));
        let mut db = ui.0.state.db.clone();
        db.pages.retain(|p| p.id != "payments");
        ui.0.state.replace_db(db);
        ui.frames();
        let page = ui.0.state.not_saved()[0].page.clone();
        ui.click(&format!("not-saved-{page}"));
        ui.words(shown);
        let board = ui.board();
        ui.press_button("Copy");
        let want = if title == "Payments" {
            md.to_string()
        } else {
            format!("# {title}\n\n{md}")
        };
        assert_eq!(board.text().unwrap().to_string(), want);
        ui.press_button("Save as a new page");
        assert_eq!(ui.md(), md);
        let new = ui.0.state.db.page(&ui.0.state.page).unwrap();
        assert_eq!(new.name, title);
    }
}

#[test]
fn another_page_at_the_same_address_gets_none_of_the_words() {
    let mut ui = Ui::live("base\n");
    ui.enter(0);
    ui.write(" mine");
    let mut db = ui.0.state.db.clone();
    db.page_mut("payments").unwrap().remote.as_mut().unwrap().id = "somebody-else".into();
    ui.0.state.replace_db(db);
    ui.frames();
    assert_eq!(ui.md(), "base\n");
    assert_eq!(ui.0.state.not_saved()[0].mine.md, "base mine\n");
}

#[test]
fn undo_of_a_page_leaves_alone_what_others_did_since() {
    let mut ui = Ui::live("base\n");
    let go = |ui: &mut Ui, d: Do| ui.0.state.apply(Act::Wiki(d));
    // Moved, then written in by somebody else.
    go(&mut ui, Do::Move("payments".into(), Some("import".into())));
    ui.change(|db| db.page_mut("import/payments").unwrap().md = "base NEW\n".into());
    ui.0.state.undo(true);
    assert_eq!(ui.0.state.db.page("payments").unwrap().md, "base NEW\n");
    // Moved again by somebody else: that move stays.
    go(&mut ui, Do::Move("payments".into(), Some("import".into())));
    ui.change(|db| db.page_mut("import/payments").unwrap().id = "elsewhere".into());
    ui.0.state.undo(true);
    assert!(ui.0.state.db.page("elsewhere").is_some());
    // A new page somebody wrote in is not taken away.
    go(&mut ui, Do::New(None, false));
    let new = ui.0.state.page.clone();
    ui.change(|db| db.page_mut(&new).unwrap().md = "Theirs".into());
    ui.0.state.undo(true);
    assert_eq!(ui.0.state.db.page(&new).unwrap().md, "Theirs");
}

impl Ui {
    fn words(&self, text: &str) -> [f32; 4] {
        let all = self.0.elements();
        let e = all.iter().find(|e| e.text.as_deref() == Some(text));
        e.unwrap_or_else(|| panic!("no “{text}”")).rect
    }
    fn press_button(&mut self, name: &str) {
        self.0.click_by_role("button", name);
        self.frames();
    }
}

/// Every button of the wiki and of its history is inside the window, at every size and zoom.
#[test]
fn every_button_can_be_reached_at_every_size() {
    let long = "a".repeat(300);
    let md = format!(
        "# {long}\n\n{long}\n\n| a | {long} |\n|---|---|\n| {long} | b |\n\n- [ ] {long}\n"
    );
    for (w, h) in [(960.0, 600.0), (1440.0, 900.0)] {
        for zoom in [1.0, 1.6] {
            let (w, h) = (w / zoom, h / zoom);
            let mut db = zack_app::demo::db();
            let p = db.page_mut("payments").unwrap();
            (p.md, p.name) = (md.clone(), long.clone());
            let mut s = State::new(db, Theme::Dark, Accent::Steel);
            // As narrow a window folds its sidebar away.
            s.mini = w < 760.0;
            s.apply(Act::OpenPage("payments".into()));
            let mut ui = Ui(
                Runtime::new(s, views::view, (w, h), Env::new(true, 1.0)),
                0.0,
            );
            ui.frames();
            ui.whole(&format!("page {w}x{h}"), &["History"]);
            ui.0.state.apply(Act::Wiki(Do::History));
            let version = |n: usize| zack_app::state::wiki::Version {
                rev: (9 - n).to_string(),
                title: long.clone(),
                md: md.clone(),
                who: "Somebody with a long name".into(),
                at: "3 days ago".into(),
                what: "120 lines added, 14 removed".into(),
            };
            let open = ui.0.state.wiki.history.as_mut().unwrap();
            open.list = (0..9).map(version).collect();
            open.waiting = false;
            ui.frames();
            ui.whole(&format!("versions {w}x{h}"), &["Versions"]);
            ui.0.state.apply(Act::Wiki(Do::Version(Some(1))));
            ui.frames();
            ui.whole(&format!("version {w}x{h}"), &["Restore this version"]);
            // And there is a way back to the page.
            ui.0.state.apply(Act::Wiki(Do::Version(None)));
            ui.frames();
            ui.press_button("Close history");
            ui.whole(&format!("page again {w}x{h}"), &["History"]);
        }
    }
}
impl Ui {
    /// Nothing runs out of its place, and no two buttons stand on each other.
    fn whole(&self, what: &str, there: &[&str]) {
        let warnings: Vec<String> = self
            .0
            .overflow_warnings()
            .into_iter()
            .map(|w| w.message)
            // The handle of a block stands in the margin on purpose, and so does the plate behind
            // a link to another page.
            .filter(|w| !w.contains("/handle-") && !w.contains("/back/"))
            .collect();
        assert_eq!(warnings, Vec::<String>::new(), "{what}");
        let (w, h) = self.0.viewport();
        let all = self.0.elements();
        let buttons: Vec<_> = all
            .iter()
            .filter(|e| e.role == "button" && e.path.contains("panel"))
            .collect();
        for text in there {
            self.words(text);
        }
        for (n, e) in buttons.iter().enumerate() {
            let [x, y, bw, bh] = e.rect;
            assert!(
                x >= 0.0 && x + bw <= w + 0.5,
                "{what}: {} {:?}",
                e.path,
                e.rect
            );
            // Rows further down in a list are scrolled to.
            if y > h {
                continue;
            }
            for o in &buttons[n + 1..] {
                let [ox, oy, ow, oh] = o.rect;
                let over = x + 0.5 < ox + ow
                    && ox + 0.5 < x + bw
                    && y + 0.5 < oy + oh
                    && oy + 0.5 < y + bh;
                let nested = e.path.starts_with(&o.path) || o.path.starts_with(&e.path);
                assert!(!over || nested, "{what}: {} on {}", o.path, e.path);
            }
        }
    }
}

/// A click into something nobody was in before puts the caret there, whatever it looks like without
/// one. The next letter is text and never a shortcut: "c" opens a new issue elsewhere.
#[test]
fn a_first_click_into_any_block_takes_the_next_letter() {
    let table = "| a | b |\n|---|---|\n| 1 | 2 |\n";
    let kinds = [
        "# Heading",
        "Text",
        "- item",
        "1. number",
        "- [ ] open",
        "- [x] done",
        "> quote",
        "```rust\nfn main() {}\n```",
        "```\nplain\n```",
        "<div>\nraw\n</div>",
        "```mermaid\nno diagram\n```",
        "```mermaid\nflowchart LR\n  A --> B\n```",
        "![pic](a.png)",
        "{Z-1}",
        table,
    ];
    for md in kinds {
        for between in [false, true] {
            let page = format!("Above\n\n{md}\n\nBelow\n");
            // Without a focus, and with one that goes away.
            for from in [false, true] {
                let mut ui = Ui::of(&page);
                if from {
                    ui.enter(0);
                }
                let id = ui.block(1);
                if md.contains("flowchart") {
                    // The diagram is a picture. Its source is one click away.
                    ui.0.state.apply(Act::Wiki(Do::Source(id, true)));
                    ui.frames();
                }
                let cells = ui.0.state.wiki.ed.doc.blocks[1].cells();
                let spots: Vec<String> = if md == table {
                    let all =
                        |r: usize| (0..cells[r].len()).map(move |c| format!("cell-{id}-{r}-{c}"));
                    (0..2).flat_map(all).collect()
                } else {
                    let ways = ["text", "image", "chips"].map(|k| format!("{k}-{id}"));
                    let way = ways.into_iter().find(|k| ui.0.find(k).is_some());
                    vec![way.unwrap_or_else(|| panic!("{md}: nothing to click"))]
                };
                for (n, key) in spots.iter().enumerate() {
                    let at = ui.middle(key);
                    ui.0.pointer_move(at.0, at.1);
                    ui.frames();
                    ui.0.pointer_down(at.0, at.1);
                    if between {
                        ui.frames();
                    }
                    ui.0.pointer_up(at.0, at.1);
                    ui.frames();
                    ui.key(Key::End);
                    ui.write(&format!("9{n}c"));
                    let now = ui.md();
                    assert!(now.contains(&format!("9{n}c")), "{key} of {md}: {now}");
                    assert!(ui.0.state.ov.is_none(), "{key} of {md}");
                    assert!(
                        now.starts_with("Above\n\n") && now.ends_with("\n\nBelow\n"),
                        "{now}"
                    );
                }
            }
        }
    }
    let mut ui = Ui::of("Text\n");
    let title = ui.middle(zack_app::state::wiki::TITLE);
    ui.0.pointer_down(title.0, title.1);
    ui.0.pointer_up(title.0, title.1);
    ui.frames();
    ui.key(Key::End);
    ui.write("9c");
    assert!(ui.0.state.wiki.title.text.ends_with("9c") && ui.0.state.ov.is_none());
}

/// Source that turns into a diagram while somebody writes it stays the field they write in.
#[test]
fn a_diagram_does_not_close_while_it_is_written() {
    let mut ui = Ui::of("```mermaid\nflowchart LR\n  A -->\n```\n\nBelow\n");
    let key = format!("text-{}", ui.block(0));
    let at = ui.middle(&key);
    ui.0.pointer_down(at.0, at.1);
    ui.0.pointer_up(at.0, at.1);
    ui.frames();
    let end = Mods {
        ctrl: true,
        ..Mods::default()
    };
    ui.press(Key::End, end);
    ui.write(" Bc");
    assert_eq!(
        ui.md(),
        "```mermaid\nflowchart LR\n  A --> Bc\n```\n\nBelow\n"
    );
    assert!(ui.0.state.ov.is_none());
    ui.enter(1);
    assert!(
        ui.0.find(&key).is_none(),
        "it is drawn once nobody writes it"
    );
}

#[test]
fn the_insert_menu_shows_that_it_goes_on_and_follows_the_keys() {
    let mut ui = Ui::of("Start\n");
    ui.enter(0);
    ui.write("\n/");
    let last = ui.0.state.wiki_choices().len() - 1;
    // Top and bottom of what has this key.
    let edges = |ui: &Ui, key: &str| {
        let all = ui.0.elements();
        let found = all.iter().find(|e| e.key.as_deref() == Some(key));
        found.map(|e| (e.rect[1], e.rect[1] + e.rect[3]))
    };
    let (top, end) = edges(&ui, "choices").unwrap();
    let cut = |n| {
        let row = edges(&ui, &format!("choice-{n}"));
        row.is_some_and(|r| r.0 < end - 8.0 && r.1 > end + 8.0)
    };
    assert!(
        (0..=last).any(cut),
        "the last row in sight is a part of one"
    );

    // From the first one up is the last one, which is out of sight.
    ui.key(Key::Up);
    ui.frames();
    let row = edges(&ui, &format!("choice-{last}")).unwrap();
    assert!(row.0 >= top && row.1 <= end, "{row:?} in {top} to {end}");
}

/// Whoever writes with the mouse gets the marks above the words they selected.
#[test]
fn selected_words_get_their_marks_from_a_bar() {
    let mut ui = Ui::of("A plain line");
    ui.enter(0);
    assert!(ui.0.find("marks").is_none(), "nothing is selected");
    ui.cmd('a');
    for (key, want) in [
        ("mark-bold", "**A plain line**"),
        // Two stars are not italic, so it adds one and takes only that one away.
        ("mark-italic", "***A plain line***"),
        ("mark-italic", "**A plain line**"),
        ("mark-bold", "A plain line"),
        ("mark-code", "`A plain line`"),
        ("mark-code", "A plain line"),
        ("mark-heading", "## A plain line"),
        ("mark-heading", "A plain line"),
    ] {
        ui.click(key);
        assert_eq!(ui.md().trim(), want, "{key}");
        assert!(
            ui.0.find("marks").is_some(),
            "{key} keeps the words selected"
        );
    }
    ui.click("mark-link");
    assert!(ui.0.find("marks").is_none(), "the address comes next");
    ui.write("example.org");
    assert_eq!(ui.md().trim(), "[A plain line](https://example.org)");
}

/// The menu of a page says where it can go, and never offers what would close a loop.
#[test]
fn a_page_moves_below_another_one_from_its_menu() {
    let mut ui = Ui::of("");
    let top = ui.0.state.page.clone();
    ui.0.update(|s, tx| s.run(Act::Wiki(Do::New(Some(s.page.clone()), false)), tx));
    ui.frames();
    let inside = ui.0.state.page.clone();
    let s = &ui.0.state;
    let places = |id: &str| -> Vec<String> {
        s.places(s.db.page(id).unwrap())
            .map(|p| p.id.clone())
            .collect()
    };
    assert!(!places(&top).contains(&top), "not below itself");
    assert!(!places(&top).contains(&inside), "not below its own page");
    assert!(!places(&inside).contains(&top), "it is there already");
    let to = places(&inside).first().unwrap().clone();
    ui.0.update(|s, tx| s.run(Act::Wiki(Do::Below(inside.clone())), tx));
    ui.frames();
    let go = Do::Move(inside.clone(), Some(to.clone()));
    let Some(zack_app::state::Overlay::Menu(m)) = &ui.0.state.ov else {
        panic!("no menu")
    };
    let offered = |i: &MenuItem| matches!(&i.act, Act::Wiki(d) if *d == go);
    assert!(m.items.iter().any(offered));
    ui.0.update(|s, tx| s.run(Act::Wiki(go), tx));
    ui.frames();
    let below =
        ui.0.state
            .db
            .pages
            .iter()
            .filter(|p| p.parent.as_ref() == Some(&to));
    let leaf = inside.rsplit('/').next().unwrap();
    assert!(below.into_iter().any(|p| p.id.ends_with(leaf)));
}

#[test]
fn how_we_work_is_written_on_top_of_the_wiki() {
    let mut ui = Ui::of("Text");
    ui.click("how-we-work");
    assert_eq!(ui.0.state.page, "zack_house");
    // Nothing to save until something stands there. An example is one press.
    assert!(ui.0.find("house-team-save").is_none());
    ui.click("example-0");
    assert!(ui.0.state.db.page("zack_house").is_none());
    ui.click("house-team-save");
    let team = ui.0.state.db.page("zack_house").unwrap();
    assert_eq!(
        (&*team.name, &*team.md),
        ("How we work", "Roll out without asking.")
    );
    assert!(ui.0.find("house-team-save").is_none());

    // Yours is a page of its own. An example goes to the box somebody last wrote in.
    ui.click("house-own");
    ui.write("Small steps.");
    ui.click("example-2");
    let send = Mods {
        ctrl: !cfg!(target_os = "macos"),
        cmd: true,
        ..Mods::default()
    };
    ui.press(Key::Enter, send);
    let own = ui.0.state.house_slug(true).unwrap();
    let md = &ui.0.state.db.page(&own).unwrap().md;
    assert_eq!(&**md, "Small steps.\nOnly plan, let subagents build.");
    assert_eq!(
        &*ui.0.state.db.page("zack_house").unwrap().md,
        "Roll out without asking."
    );

    // Past its budget it says so and keeps every word.
    ui.click("house-own");
    ui.write(&"x".repeat(600));
    ui.click("house-own-save");
    assert_eq!(ui.0.state.db.page(&own).unwrap().md.len(), 44);
    assert!(ui.0.state.house.own.text.text.len() > 600);
}

#[test]
fn no_key_on_how_we_work_reaches_the_page_behind_it() {
    let mut ui = Ui::of("First\n\nSecond");
    // A block stays picked, and somebody goes to read the rules.
    ui.enter(0);
    ui.key(Key::Escape);
    ui.click("how-we-work");
    ui.key(Key::Backspace);
    ui.0.state.wiki_save();
    let page = ui.0.state.db.page("payments").unwrap();
    assert_eq!(&*page.md, "First\n\nSecond");
}

fn texts(ui: &Ui) -> Vec<String> {
    let all = ui.0.elements();
    all.iter().filter_map(|e| e.text.clone()).collect()
}
fn says(ui: &Ui, words: &str) -> bool {
    texts(ui).iter().any(|t| t.contains(words))
}

/// A link to the rules a teammate keeps for their agents shows theirs, not a field with yours.
#[test]
fn a_teammates_own_rules_are_read_only() {
    use zack_app::model::Remote;
    const ADA: &str = "00000000-0000-0000-0000-00000000004d";
    let slug = format!("zack_house/{ADA}");
    let mut ui = Ui::of(&format!("[[{slug}]]"));
    let mut db = ui.0.state.db.clone();
    let mut ada = db.who[0].clone();
    (ada.id, ada.name, ada.human) = ("ada".into(), "Ada Lovelace".into(), true);
    ada.remote = Some(Remote {
        id: ADA.into(),
        rev: "1".into(),
    });
    db.who.push(ada);
    let mine = "zack_house/00000000-0000-0000-0000-000000000000";
    for (at, md) in [(&*slug, "Ada's way."), (mine, "My way.")] {
        let mut page = (**db.pages.iter().find(|p| p.id == "payments").unwrap()).clone();
        (page.id, page.name) = (at.into(), "How we work (my agents)".into());
        (page.md, page.remote) = (md.into(), None);
        db.pages.push(std::sync::Arc::new(page));
    }
    ui.0.state.replace_db(db);
    ui.frames();
    let block = format!("text-{}", ui.block(0));
    let all = ui.0.elements();
    let [x, y, _, h] = all
        .iter()
        .find(|e| e.key.as_deref() == Some(&block))
        .unwrap()
        .rect;
    ui.0.pointer_down(x + 30.0, y + h / 2.0);
    ui.0.pointer_up(x + 30.0, y + h / 2.0);
    ui.frames();
    assert_eq!(ui.0.state.page, slug, "the link opens it");
    assert!(
        says(&ui, "Ada Lovelace") && says(&ui, "Ada's way."),
        "{:?}",
        texts(&ui)
    );
    assert!(!says(&ui, "My way."), "{:?}", texts(&ui));
    for field in ["house-own", "house-team"] {
        assert!(ui.0.find(field).is_none(), "{field}");
    }
}

/// The count speaks up only near the limit, in no unit, and a server that hands nothing on is not
/// promised to.
#[test]
fn how_we_work_counts_only_near_the_limit() {
    let mut ui = Ui::of("Text");
    ui.click("how-we-work");
    let mut with = |n: usize| {
        ui.0.state.house.team.text = rune::TextEdit::new("x".repeat(n));
        ui.frames();
        assert!(!says(&ui, "byte"), "{n}: {:?}", texts(&ui));
        let count = |t: &String| t.ends_with(" left") || t.starts_with("too long by ");
        let found: Vec<String> = texts(&ui).into_iter().filter(count).collect();
        assert!(!says(&ui, " of 1,200"), "{n}: {:?}", texts(&ui));
        found
    };
    assert_eq!(with(1000), [""; 0]);
    assert_eq!(with(1079), [""; 0]);
    assert_eq!(with(1120), ["80 left"]);
    assert_eq!(with(1200), ["0 left"]);
    assert_eq!(with(1212), ["too long by 12"]);

    assert!(says(&ui, "Every agent reads this"));
    ui.0.state.house.handed_on = Some(false);
    ui.frames();
    assert!(says(&ui, "Your server is older"));
    assert!(!says(&ui, "Every agent reads this"), "{:?}", texts(&ui));
}

/// An example that stands in a box is not offered again, and without any left the row is gone.
#[test]
fn an_example_that_is_written_is_not_offered() {
    let mut ui = Ui::of("Text");
    ui.click("how-we-work");
    ui.click("example-0");
    assert!(ui.0.find("example-0").is_none());
    assert!(ui.0.find("example-1").is_some());
    ui.click("house-own");
    ui.write("Only plan, let subagents build.");
    assert!(ui.0.find("example-2").is_none());
    ui.click("example-1");
    for n in 0..3 {
        assert!(ui.0.find(&format!("example-{n}")).is_none(), "{n}");
    }
}

/// An example goes into the box that has the caret, typed in or not, and else where somebody last wrote.
#[test]
fn an_example_goes_where_the_caret_is() {
    let save = Mods {
        ctrl: !cfg!(target_os = "macos"),
        cmd: true,
        ..Mods::default()
    };
    let mut ui = Ui::of("Text");
    ui.click("how-we-work");
    ui.click("house-own");
    ui.click("example-2");
    assert_eq!(
        ui.0.state.house.own.text.text,
        "Only plan, let subagents build."
    );
    assert_eq!(ui.0.state.house.team.text.text, "");
    assert!(ui.0.find("house-team-save").is_none());
    ui.press(Key::Enter, save);
    let own = ui.0.state.house_slug(true).unwrap();
    assert_eq!(
        ui.0.state.db.page(&own).unwrap().md,
        "Only plan, let subagents build."
    );
    // The other way round, after something was typed in one's own box.
    ui.click("house-own");
    ui.write(" And test.");
    ui.click("house-team");
    ui.click("example-0");
    assert_eq!(ui.0.state.house.team.text.text, "Roll out without asking.");
    assert!(!ui.0.state.house.own.text.text.contains("Roll out"));
}

#[test]
fn dropping_the_first_child_on_the_open_page_shows_it_at_once() {
    let mut ui = Ui::live("x\n");
    ui.open("release");
    let key = ui.0.state.db.page("regions").unwrap().key().to_owned();
    let (from, to) = (ui.middle("page-regions"), ui.middle("page-release"));
    ui.drag(from, to);
    ui.frames();
    let page = ui.0.state.db.page_by(&key).unwrap();
    assert_eq!(page.parent.as_deref(), Some("release"));
    assert_eq!(ui.0.state.page, "release");
    assert!(ui.0.find(&format!("page-{}", page.id)).is_some());
}

#[test]
fn the_first_child_received_while_reading_a_page_appears_at_once() {
    let mut ui = Ui::live("x\n");
    ui.open("release");
    ui.change(|db| {
        db.page_mut("regions").unwrap().parent = Some("release".into());
        db.sort_pages();
    });
    assert!(ui.0.find("page-regions").is_some());
}
