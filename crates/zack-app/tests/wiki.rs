//! The wiki driven like a person drives it: real key events through a headless Rune runtime.
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};
use zack_app::document::edit::{Editor, Pick};
use zack_app::model::Arc;
use zack_app::state::wiki::Do;
use zack_app::state::{Act, State};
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
        ui.click("new-page");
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
    ui.click("new-page");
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
    let pages: Vec<String> = ui.0.state.db.pages.iter().map(|p| p.id.clone()).collect();
    let other = pages
        .iter()
        .find(|p| *p != "payments" && !p.contains('/'))
        .unwrap();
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
    ui.click("new-page");
    ui.write("Copy\n");
    ui.cmd('v');
    assert_eq!(ui.md().trim_end(), ALL);
    assert_eq!(ui.0.state.page, "copy");
}

#[test]
fn picked_blocks_are_replaced_by_what_is_typed_or_pasted() {
    let md = "one\n\ntwo\n\nthree\n";
    for pasted in [false, true] {
        let mut ui = Ui::of(md);
        let board = ui.board();
        board.set_text("Friday");
        ui.enter(0);
        ui.key(Key::Escape);
        ui.shift(Key::Down);
        if pasted {
            ui.cmd('v');
        } else {
            ui.write("Friday");
        }
        assert_eq!(ui.md(), "Friday\n\nthree\n", "pasted: {pasted}");
        ui.write("!");
        assert_eq!(ui.md(), "Friday!\n\nthree\n", "pasted: {pasted}");
        ui.cmd('z');
        if pasted {
            ui.cmd('z');
        }
        assert_eq!(ui.md(), md, "pasted: {pasted}");
    }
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
    go(&mut ui, Do::New(None));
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
