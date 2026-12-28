//! The wiki driven like a person drives it: real key events through a headless Rune runtime.
use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};
use zack_app::document::edit::Pick;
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
        self.0.state.apply(Act::Wiki(Do::Write(id)));
        self.0.state.wiki.ed.focus = None;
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
