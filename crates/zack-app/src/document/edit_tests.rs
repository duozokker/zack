use super::edit::*;
use super::tests::{page, runs, soup};
use super::*;
use tear_pbt::prelude::*;

/// Pages without the corners where Markdown reads one thing two ways.
fn tidy() -> Gen<String> {
    const PIECES: &[&str] = &[
        "# Zahlungen\n\n",
        "### Tief\n\n",
        "Ein Absatz mit **fett** und [[payments]].\n\n",
        "Zeile eins\nZeile zwei\n\n",
        "- eins\n- zwei\n- drei\n\n",
        "- a\n  - b\n    - c\n  - d\n- e\n\n",
        "1. eins\n2. zwei\n   - innen\n   - innen zwei\n3. drei\n\n",
        "- [ ] offen\n- [x] fertig\n  - [ ] darunter\n\n",
        "* eins\n\n  noch ein Absatz\n\n* zwei\n\n",
        "- mit Code\n\n  ```sh\n  ls -la\n\n  pwd\n  ```\n\n",
        "> Zitat\n> weiter\n\n",
        "```rust\nfn main() {\n\n    ok();\n}\n```\n\n",
        "| a | b |\n|:--|--:|\n| 1 | 2 |\n\n",
        "---\n\n",
        "<div>\nroh\n</div>\n\n",
    ];
    let piece = gens::usize_range(0..=PIECES.len() - 1);
    let end = gens::usize_range(0..=2);
    gens::tuple((gens::vec(piece, 1..=5), end)).map(|(l, end)| {
        let s: String = l.into_iter().map(|n| PIECES[n]).collect();
        match end {
            0 => s.trim_end().into(),
            1 => s.trim_end().to_string() + "\n",
            _ => s,
        }
    })
}

type Op = (usize, usize, usize);
fn ops() -> Gen<Vec<Op>> {
    let n = || gens::usize_range(0..=40);
    gens::vec(gens::tuple((gens::usize_range(0..=15), n(), n())), 1..=6)
}
/// Do one thing a person can do. Returns a word that has to be in the page afterwards.
fn act(e: &mut Editor, (op, at, how): Op) -> Option<&'static str> {
    let n = at % e.doc.blocks.len();
    let b = e.doc.blocks[n].clone();
    let (id, len) = (b.id, b.plain().len());
    // Only cells that are there. A table can be a single row.
    let rows = b.cells().len();
    let cell = (b.kind == Kind::Table).then(|| (how % 2 % rows.max(1), how % 2));
    let spot = Spot { block: id, cell };
    let caret = |at: usize| Caret {
        spot,
        anchor: at,
        focus: at,
    };
    const KINDS: &[Kind] = &[
        Kind::Text,
        Kind::Heading(2),
        Kind::Bullet,
        Kind::Number,
        Kind::Check(false),
        Kind::Quote,
    ];
    let end = (
        id,
        e.doc.blocks[(n + how % 3).min(e.doc.blocks.len() - 1)].id,
    );
    match op {
        0 => {
            e.place(caret(how % (len + 1)));
            e.enter();
        }
        1 => {
            e.place(caret(0));
            e.backspace();
        }
        2 => {
            e.place(caret(usize::MAX));
            e.delete();
        }
        3 | 4 => {
            e.place(caret(0));
            e.nest(op == 3);
        }
        5 if b.is_prose() => e.turn(id, KINDS[how % KINDS.len()].clone()),
        6 => {
            e.pick(end.0, end.1);
            e.remove();
        }
        7 => {
            e.pick(end.0, end.1);
            e.duplicate();
        }
        8 | 9 => {
            e.pick(end.0, end.1);
            e.move_to(how % (e.doc.blocks.len() + 1));
        }
        // What raw blocks mean is up to the person who writes them.
        10 | 11 if b.kind != Kind::Raw => {
            const PASTE: &[&str] = &[
                "- eingefügt\n  - tief\n- zwei",
                "eingefügt",
                "# eingefügt\n\nText",
                "```sh\neingefügt\n```",
            ];
            e.place(caret(how % (len + 1)));
            e.paste(PASTE[how % PASTE.len()]);
            return Some("eingefügt");
        }
        12 if b.is_prose() || cell.is_some() => {
            e.place(caret(usize::MAX));
            let f = e.field(spot)?;
            f.insert(" getippt");
            e.typed(spot);
            return Some("getippt");
        }
        13 => e.toggle(id),
        14 => {
            const NEW: &[Kind] = &[Kind::Rule, Kind::Table, Kind::Quote, Kind::Number];
            let kind = NEW.get(how % 5).cloned();
            e.add(id, fresh(kind.unwrap_or(Kind::Code("rust".into()))));
        }
        15 => e.set_language(id, "go"),
        _ => {}
    }
    None
}
/// What a person sees. Empty paragraphs only exist while the page is open.
fn seen(d: &Doc) -> Vec<(Kind, usize, String)> {
    d.blocks
        .iter()
        .filter(|b| b.kind != Kind::Text || !b.text.is_empty())
        .map(|b| (b.kind.clone(), b.depth, b.plain().trim_end().to_string()))
        .collect()
}

#[tear_pbt::test]
fn what_is_on_screen_is_what_is_saved() {
    property(gens::tuple((tidy(), ops())), |_, (src, ops)| {
        let mut e = Editor::open(&src);
        for op in ops {
            let word = act(&mut e, op);
            let md = e.doc.markdown();
            // The first paragraph in an empty item is the text of that item.
            let empty = |b: &Block| b.kind.is_item() && b.text.is_empty();
            let blocks = e.doc.blocks.windows(2);
            assume!(
                !blocks
                    .into_iter()
                    .any(|w| empty(&w[0]) && w[1].kind == Kind::Text && w[1].depth > w[0].depth)
            );
            assert_eq!(seen(&Doc::parse(&md)), seen(&e.doc), "{op:?} gave {md:?}");
            assert!(
                word.is_none_or(|w| md.contains(w)),
                "{op:?} lost {word:?}: {md:?}"
            );
        }
    })
    .runs(runs(2000))
    .check();
}

#[tear_pbt::test]
fn undo_gives_every_byte_back() {
    let any = gens::tuple((gens::usize_range(0..=2), page(), soup(), tidy()));
    let any = any.map(|(n, a, b, c)| [a, b, c][n].clone());
    property(gens::tuple((any, ops())), |_, (src, ops)| {
        if let Ok(f) = std::env::var("WIKI_CASE") {
            std::fs::write(f, format!("{src:?} {ops:?}")).unwrap();
        }
        let mut e = Editor::open(&src);
        let mut states = vec![src.clone()];
        for op in ops {
            act(&mut e, op);
            states.push(e.doc.markdown());
        }
        let last = e.doc.markdown();
        while e.undo() {
            let md = e.doc.markdown();
            assert!(states.contains(&md), "undo made up {md:?}");
        }
        assert_eq!(e.doc.markdown(), src);
        while e.redo() {}
        assert_eq!(e.doc.markdown(), last);
    })
    .runs(runs(1000))
    .check();
}

#[test]
fn an_edit_leaves_odd_nesting_elsewhere_alone() {
    let odd = "* *\n    code\n\nEnd";
    let mut e = Editor::open(odd);
    let last = e.doc.blocks.last().unwrap().id;
    e.pick(last, last);
    e.duplicate();
    assert_eq!(e.doc.markdown(), format!("{odd}\n\nEnd"));
}

#[tear_pbt::test]
fn blocks_far_from_an_edit_keep_their_bytes() {
    property(gens::tuple((page(), ops())), |_, (src, ops)| {
        let mut e = Editor::open(&src);
        let (op, at, how) = ops[0];
        // Moving and removing touch their neighbours' line ends at two places.
        assume!(!matches!(op, 3 | 4 | 6 | 8 | 9));
        let n = at % e.doc.blocks.len();
        let old = e.doc.clone();
        act(&mut e, (op, at, how));
        let md = e.doc.markdown();
        let before: String = old.blocks[..n.saturating_sub(1)]
            .iter()
            .map(Block::source)
            .collect();
        // Backspace may take the block above away, and then the one above that gets a blank line.
        let before = before.trim_end();
        assert!(
            md.starts_with(before),
            "{md:?} should start with {before:?}"
        );
        // Everything nested in the block and in the next one, which Delete joins to it.
        let tree = |n: usize| {
            let deep = old.blocks.get(n).map_or(0, |b| b.depth);
            let more = old.blocks.iter().skip(n + 1).take_while(|b| b.depth > deep);
            n + 1 + more.count()
        };
        let end = (tree(tree(n)) + 3).min(old.blocks.len());
        let after: String = old.blocks[end..].iter().map(Block::source).collect();
        assert!(md.ends_with(&after), "{md:?} should end with {after:?}");
    })
    .runs(runs(1000))
    .check();
}

#[test]
fn blanks_in_front_of_a_paragraph_do_not_move_the_caret() {
    let mut e = Editor::open("");
    let id = e.doc.blocks[0].id;
    e.place(Caret::at(id, 0));
    e.field(id.into()).unwrap().insert("  über uns");
    e.typed(id.into());
    e.place(Caret::at(id, "  über".len()));
    e.enter();
    assert_eq!(e.doc.markdown(), "über\n\nuns");
    let id = e.doc.blocks[0].id;
    e.place(Caret::at(id, 0));
    e.field(id.into()).unwrap().insert(" ");
    e.typed(id.into());
    assert!(!e.backspace(), "the field deletes its own blank");
}

#[test]
fn a_zero_width_heading_splits() {
    let mut e = Editor::open("#\u{200b}\n-");
    act(&mut e, (0, 0, 0));
    assert_eq!(Doc::parse("#\u{200b}\n-").blocks[0].text, "#\u{200b}");
}

#[test]
fn found_by_long_runs() {
    let cases: [(&str, &[Op]); 4] = [
        (
            "\\# kein Titel\n# Zahlungen\n\n- [ ] offen\n- [x] fertig\n- [X] auch fertig\n   \n![Bild](https://example.com/a.png \"Titel\")\n\n\n\n- eins\n- zwei\n- drei\n\r\n  Text[^1]\n\r\n\u{feff}BOM\n\r\n* *\r\n    eingerück",
            &[
                (11, 12, 24),
                (13, 15, 9),
                (2, 31, 8),
                (1, 0, 17),
                (9, 36, 7),
                (0, 14, 23),
            ],
        ),
        (
            "## Was offen ist ##\r\n\t\n\n* *   \n    eingerück\r\n<details>\n<summary>Mehr</summary>\n\nInhalt\n\n</details>\n\r\n1. eins\n2. zwei\n3. drei\n\r\nText[^1]\n\n\n\n\n\n ",
            &[
                (10, 38, 27),
                (14, 2, 37),
                (1, 4, 33),
                (15, 2, 22),
                (1, 25, 12),
                (4, 12, 28),
            ],
        ),
        ("", &[(12, 0, 0), (10, 0, 21), (10, 0, 29), (10, 0, 17)]),
        (">  -", &[(10, 0, 1), (10, 0, 21)]),
    ];
    for (src, ops) in cases {
        let mut e = Editor::open(src);
        for op in ops {
            act(&mut e, *op);
        }
        while e.undo() {}
        assert_eq!(e.doc.markdown(), src);
    }
}
