use super::edit::*;
use super::tests::{page, runs, seed, soup};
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
    .seed(seed())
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
    .seed(seed())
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
    .seed(seed())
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

/// Tables with and without outer bars, with short rows, long rows and backslashes.
fn table() -> Gen<String> {
    const CELLS: &[&str] = &[
        "x",
        "",
        "a \\| b",
        "c:\\\\",
        "`1`",
        "<br>",
        "two words",
        "\\n",
    ];
    let row = gens::vec(gens::usize_range(0..=CELLS.len() - 1), 3..=5);
    gens::tuple((gens::vec(row, 1..=4), gens::usize_range(0..=3))).map(|(rows, how)| {
        let line = |cells: Vec<&str>| match how {
            0 => format!("| {} |", cells.join(" | ")),
            1 => format!("|{}|", cells.join("|")),
            2 => cells.join(" | "),
            _ => format!("|{}", cells.join(" | ")),
        };
        let mut out = vec![];
        for (n, r) in rows.iter().enumerate() {
            let mut r: Vec<&str> = r.iter().map(|n| CELLS[*n]).collect();
            if n == 0 {
                r = vec!["h1", "h2", "h3"];
            } else if how > 1 {
                // Without outer bars an empty first or last cell cannot be written at all.
                r[0] = "s";
                *r.last_mut().unwrap() = "e";
            }
            out.push(line(r));
            if n == 0 {
                out.push(line(vec!["---", ":-:", "--:"]));
            }
        }
        out.join("\n")
    })
}
/// The cells of a line as they are written, also those the head has no column for.
fn raw_cells(line: &str) -> Vec<String> {
    let wide = format!("{}\n{}", line, "|-".repeat(9));
    let mut b = Doc::parse("| a |\n|-|").blocks.remove(0);
    b.text = wide;
    b.cells().remove(0)
}

#[tear_pbt::test]
fn typing_in_a_cell_leaves_every_other_cell_alone() {
    const TEXT: &[&str] = &[
        "\\", "\\\\", "|", "\\|", "a", " ", "\n", "- x", "# ", "`|`", "1. ", "> ", "ä🙂", "<", "&",
        "---", ":-", "\u{a0}", "<br>", "`",
    ];
    let typed = gens::vec(gens::usize_range(0..=TEXT.len() - 1), 0..=6);
    let n = || gens::usize_range(0..=9);
    property(
        gens::tuple((table(), n(), n(), typed)),
        |_, (src, r, c, typed)| {
            let mut e = Editor::open(&format!("Above\n\n{src}\n\nBelow"));
            let id = e.doc.blocks[1].id;
            assume!(e.doc.blocks.len() == 3 && e.doc.blocks[1].kind == Kind::Table);
            let rows = e.doc.blocks[1].cells();
            let (r, c) = (r % rows.len(), c % rows[0].len());
            let spot = Spot {
                block: id,
                cell: Some((r, c)),
            };
            let others = |md: &str| -> Vec<Vec<String>> {
                let lines = md.lines().skip(2).take(rows.len() + 1).enumerate();
                lines
                    .map(|(n, l)| {
                        let mut cells = raw_cells(l);
                        if n == if r == 0 { 0 } else { r + 1 } {
                            cells.resize(cells.len().max(c + 1), String::new());
                            cells[c].clear();
                            // A short row grew up to the cell somebody wrote in.
                            cells.truncate(
                                cells
                                    .iter()
                                    .rposition(|x| !x.is_empty())
                                    .map_or(0, |n| n + 1),
                            );
                        }
                        cells
                    })
                    .collect()
            };
            let before = others(&e.doc.markdown());
            e.place(Caret {
                spot,
                anchor: 0,
                focus: usize::MAX,
            });
            // One letter after the other, as a person types.
            for (n, piece) in typed.iter().enumerate() {
                if n == 0 {
                    e.field(spot).unwrap().insert("");
                }
                for ch in TEXT[*piece].chars() {
                    e.field(spot).unwrap().insert(&ch.to_string());
                    e.typed(spot);
                    let md = e.doc.markdown();
                    let read = Doc::parse(&md);
                    let kinds: Vec<Kind> = read.blocks.iter().map(|b| b.kind.clone()).collect();
                    assert_eq!(kinds, [Kind::Text, Kind::Table, Kind::Text], "{md:?}");
                    assert_eq!(others(&md), before, "{md:?}");
                    let field = e.field(spot).unwrap().text.clone();
                    // Blanks at its edges are not part of a cell, line ends are.
                    let words = field.trim_matches(' ');
                    assert_eq!(read.blocks[1].cells()[r][c], words, "{md:?}");
                }
            }
            // Columns and rows come and go without taking anything else along.
            let all = |e: &Editor| -> Vec<Vec<String>> {
                e.doc
                    .markdown()
                    .lines()
                    .skip(2)
                    .take(rows.len() + 1)
                    .map(raw_cells)
                    .collect()
            };
            let old = all(&e);
            e.table_column(spot, true);
            for (was, now) in old.iter().zip(all(&e)) {
                assert!(
                    was.iter().all(|x| now.contains(x)),
                    "{was:?} became {now:?}"
                );
            }
        },
    )
    .seed(seed())
    .runs(runs(1500))
    .check();
}

/// A cell goes into the page and comes back as it was, whatever stands in it.
#[tear_pbt::test]
fn a_cell_comes_back_as_it_was() {
    const TEXT: &[&str] = &[
        "\\", "<br>", "|", "\n", "`", "a", " ", "<", "br>", "\\<br>", "<br/>", "ä🙂",
    ];
    let words = gens::vec(gens::usize_range(0..=TEXT.len() - 1), 0..=8);
    property(words, |_, words| {
        let text: String = words.iter().map(|n| TEXT[*n]).collect();
        let text = text.trim_matches(' ');
        let mut b = Doc::parse("|x|y|\n|---|---|\n|left|right|")
            .blocks
            .remove(0);
        for _ in 0..2 {
            b.set_cell(1, 0, text);
            let mut read = Doc::parse(&b.source()).blocks;
            assert_eq!(read.len(), 1, "{:?}", b.source());
            b = read.remove(0);
            assert_eq!(b.cells()[1], [text, "right"], "{:?}", b.source());
        }
    })
    .seed(seed())
    .runs(runs(3000))
    .check();
}
#[test]
fn somebodys_own_br_is_no_line_break() {
    let mut b = Doc::parse("|x|y|\n|---|---|\n|a<br>b|right|")
        .blocks
        .remove(0);
    assert_eq!(b.cells()[1][0], "a\nb");
    b.set_cell(1, 0, "left\\z<br>X");
    assert_eq!(b.source(), "|x|y|\n|---|---|\n|left\\z\\<br>X|right|");
    assert_eq!(b.cells()[1][0], "left\\z<br>X");
}

#[test]
fn a_backslash_does_not_eat_the_next_cell() {
    let mut b = Doc::parse("|x|y|\n|---|---|\n|left|right|")
        .blocks
        .remove(0);
    b.set_cell(1, 0, "left\\");
    assert_eq!(b.cells()[1], ["left\\", "right"]);
    b.set_cell(1, 0, "left\\z");
    assert_eq!(b.source(), "|x|y|\n|---|---|\n|left\\z |right|");
    let mut e = Editor::open("|a|b|\n|-|-|\n|1|2|SECRET|");
    let spot = Spot {
        block: e.doc.blocks[0].id,
        cell: Some((1, 0)),
    };
    e.table_column(spot, true);
    assert!(e.doc.markdown().contains("SECRET"));
}

#[tear_pbt::test]
fn the_clipboard_goes_into_a_line_as_it_is() {
    const TEXT: &[&str] = &[
        " two words ",
        "  ",
        "\tx",
        "# x",
        "- x",
        "1. x",
        "> x",
        "`a` ",
        " **b** ",
        "ä 🙂 ",
        "| a |",
        "[x](y) ",
        "\u{a0}n",
        "---",
    ];
    const INTO: &[&str] = &[
        "AB",
        "# AB",
        "- AB",
        "- [ ] AB",
        "> AB",
        "| h |\n|---|\n| AB |",
    ];
    let pick = |n: usize| gens::usize_range(0..=n - 1);
    property(
        gens::tuple((pick(TEXT.len()), pick(INTO.len()))),
        |_, (t, i)| {
            let mut e = Editor::open(INTO[i]);
            let cell = (e.doc.blocks[0].kind == Kind::Table).then_some((1, 0));
            let spot = Spot {
                block: e.doc.blocks[0].id,
                cell,
            };
            e.place(Caret {
                spot,
                anchor: 1,
                focus: 1,
            });
            e.paste(TEXT[t]);
            assert_eq!(e.text(spot).unwrap(), format!("A{}B", TEXT[t]));
            let caret = e.caret().unwrap();
            assert_eq!(caret.focus, 1 + TEXT[t].len());
            e.undo();
            assert_eq!(e.doc.markdown(), INTO[i]);
        },
    )
    .seed(seed())
    .runs(runs(300))
    .check();
}

#[test]
fn code_keeps_the_indentation_of_a_paste() {
    let mut e = Editor::open("```py\nif x:\n\n```");
    let id = e.doc.blocks[0].id;
    e.place(Caret::at(id, usize::MAX));
    e.paste("    a = 1\r\n\r\n        b\r\n");
    assert_eq!(
        e.doc.markdown(),
        "```py\nif x:\n    a = 1\n\n        b\n\n```"
    );
    // Lines of a paragraph lose their blanks when they are read, and the caret knows.
    let mut e = Editor::open("AB");
    let id = e.doc.blocks[0].id;
    e.place(Caret::at(id, 1));
    e.paste("one\n   two");
    assert_eq!(e.doc.markdown(), "Aone\n   twoB");
    e.enter();
    assert_eq!(e.doc.markdown(), "Aone\ntwo\n\nB");
}

#[test]
fn a_heading_right_below_a_link_definition_is_pasted_as_it_was() {
    let md = "- eins\r\n- zwei\r\n\n  [ref]: https://example.com 'Titel'\n  # Zahlungen";
    let mut e = Editor::open("");
    e.place(Caret::at(e.doc.blocks[0].id, 0));
    e.paste_from(md, Source::Zack);
    assert_eq!(e.doc.markdown(), md, "{:#?}", Doc::parse(md).blocks);
}

/// Every kind of block, cut out and put back.
#[tear_pbt::test]
fn cut_and_paste_gives_every_byte_back() {
    let any = gens::tuple((gens::usize_range(0..=2), page(), soup(), tidy()));
    let any = any.map(|(n, a, b, c)| [a, b, c][n].clone());
    let n = || gens::usize_range(0..=40);
    property(gens::tuple((any, n(), n())), |_, (src, a, b)| {
        let pick = |e: &mut Editor, all: bool| {
            let last = e.doc.blocks.len() - 1;
            let (a, b) = if all {
                (0, last)
            } else {
                (a.min(last), b.min(last))
            };
            e.pick(e.doc.blocks[a].id, e.doc.blocks[b].id);
        };
        for all in [true, false] {
            let mut e = Editor::open(&src);
            pick(&mut e, all);
            let md = e.cut();
            let without = e.doc.markdown();
            e.paste_from(&md, Source::Zack);
            assert_eq!(e.doc.markdown(), src, "all: {all}");
            e.undo();
            assert_eq!(e.doc.markdown(), without);
            e.undo();
            assert_eq!(e.doc.markdown(), src);
            // Into another page.
            let mut new = Editor::open("");
            new.place(Caret::at(new.doc.blocks[0].id, 0));
            new.paste_from(&md, Source::Zack);
            // White space alone is no page.
            assert!(
                new.doc.markdown() == md
                    || md.trim().is_empty()
                    || Doc::parse(&md).blocks.len() == 1,
                "{:?} is not {md:?}",
                new.doc.markdown()
            );
        }
    })
    .seed(seed())
    .runs(runs(1500))
    .check();
}

#[test]
fn a_part_of_a_page_goes_somewhere_else_as_it_is() {
    let src = "# T\n\n| a |\n|---|\n| [x](y) |\n\n- [x] done\n  - [ ] open\n\n```mermaid\nA-->B\n```\n\nEnd\n";
    let mut e = Editor::open(src);
    let id = |e: &Editor, n: usize| e.doc.blocks[n].id;
    e.pick(id(&e, 1), id(&e, 4));
    let md = e.copy();
    assert_eq!(
        md,
        "| a |\n|---|\n| [x](y) |\n\n- [x] done\n  - [ ] open\n\n```mermaid\nA-->B\n```"
    );
    let mut other = Editor::open("Top\n\n## Below ##\n");
    // At the start of a heading, which stays a heading.
    other.place(Caret::at(id(&other, 1), 0));
    other.paste_from(&md, Source::Zack);
    assert_eq!(
        other.doc.markdown(),
        format!("Top\n\n{md}\n\n## Below ##\n")
    );
    // Over blocks that are picked.
    other.pick(id(&other, 0), id(&other, 1));
    other.paste_from("Instead", Source::Zack);
    assert!(other.doc.markdown().starts_with("Instead\n\n- [x] done"));
    other.undo();
    assert_eq!(
        other.doc.markdown(),
        format!("Top\n\n{md}\n\n## Below ##\n")
    );
}

#[test]
fn typing_over_picked_blocks_replaces_them() {
    let src = "One\n\n- two\n- three\n  - deep\n\nLast\n";
    let mut e = Editor::open(src);
    e.pick(e.doc.blocks[1].id, e.doc.blocks[2].id);
    e.replace("F");
    let spot = e.focus.unwrap();
    for c in "riday".chars() {
        e.field(spot).unwrap().insert(&c.to_string());
        e.typed(spot);
    }
    assert_eq!(e.doc.markdown(), "One\n\n- Friday\n\nLast\n");
    e.undo();
    assert_eq!(e.doc.markdown(), src);
    // All of it.
    e.pick(e.doc.blocks[0].id, e.doc.blocks[4].id);
    e.paste("Tuesday");
    assert_eq!(e.doc.markdown(), "Tuesday\n");
    e.undo();
    assert_eq!(e.doc.markdown(), src);
}

/// Undo goes on working when somebody else's words arrive, and never takes those away.
#[tear_pbt::test]
fn undo_survives_a_merge_somewhere_else() {
    let n = || gens::usize_range(0..=9);
    let steps = gens::vec(gens::tuple((n(), n())), 1..=5);
    property(
        gens::tuple((tidy(), steps, n(), n())),
        |_, (src, steps, at, when)| {
            // The other one writes in one of the last lines, where nobody else does.
            let src = format!("{}\n\nmid\n\nlast 0\n\nlast 1\n", src.trim_end());
            let mut e = Editor::open(&src);
            let prose = |e: &Editor| -> Vec<usize> {
                let list = e.doc.blocks.iter().enumerate();
                let free = |t: &str| !t.is_empty() && !t.starts_with("last") && t != "mid";
                list.filter(|(_, b)| b.kind == Kind::Text && free(&b.text))
                    .map(|x| x.0)
                    .collect()
            };
            let mut words = vec![];
            let when = when % (steps.len() + 1);
            let mut merged = None;
            for (i, step) in steps.iter().map(Some).chain([None]).enumerate() {
                if i == when {
                    let line = format!("last {}", at % 2);
                    e.merge(&src, &src.replace(&line, "REMOTE"));
                    merged = Some(e.disputes.len());
                }
                let Some((what, at)) = step else { break };
                let list = prose(&e);
                assume!(!list.is_empty());
                let id = e.doc.blocks[list[at % list.len()]].id;
                assume!(e.block(id).is_some_and(|b| !b.text.contains("REMOTE")));
                e.place(Caret::at(id, usize::MAX));
                if what % 3 == 0 {
                    e.enter();
                }
                let word = format!("w{i}ort");
                let spot = e.focus.unwrap();
                e.field(spot).unwrap().insert(&format!(" {word}"));
                e.typed(spot);
                e.pause();
                words.push(word);
            }
            assert_eq!(merged, Some(0));
            assert!(e.doc.markdown().contains("REMOTE"));
            let clean = |e: &Editor| {
                words
                    .iter()
                    .filter(|w| e.doc.markdown().contains(&***w))
                    .count()
            };
            let all = clean(&e);
            assert_eq!(all, words.len());
            let full = e.doc.markdown();
            let mut seen = vec![full.clone()];
            while e.undo() {
                seen.push(e.doc.markdown());
                assert!(e.doc.markdown().contains("REMOTE"), "{seen:#?}");
            }
            assert_eq!(clean(&e), 0, "{:?}", e.doc.markdown());
            while e.redo() {}
            assert_eq!(clean(&e), all);
            assert_eq!(e.doc.markdown().trim_end(), full.trim_end());
        },
    )
    .seed(seed())
    .runs(runs(1500))
    .check();
}

#[test]
fn a_choice_stands_where_its_block_was() {
    let open = || {
        let mut e = Editor::open("Top\n\nmine\n\nEnd");
        e.merge("Top\n\nbase\n\nEnd", "Top\n\ntheirs\n\nEnd");
        assert_eq!(e.disputes.len(), 1);
        e
    };
    // Deleted: in front of what followed it. Undo brings it back above the block.
    let mut e = open();
    let (mine, end) = (e.doc.blocks[1].id, e.doc.blocks[2].id);
    e.pick(mine, mine);
    e.remove();
    let d = e.disputes[0].clone();
    assert_eq!((e.disputed(&d), d.before), (vec![], Some(end)));
    e.undo();
    assert_eq!(e.disputed(&e.disputes[0]), [mine]);
    e.redo();
    e.settle(0, Pick::Theirs);
    assert_eq!(e.doc.markdown(), "Top\n\ntheirs\n\nEnd");
    // The block behind it goes as well, and then the last one.
    let mut e = open();
    e.pick(mine, end);
    e.remove();
    e.pick(e.doc.blocks[0].id, e.doc.blocks[0].id);
    e.remove();
    e.settle(0, Pick::Theirs);
    assert!(e.doc.markdown().contains("theirs"));
    // Written over: what stands there now is mine.
    let mut e = open();
    e.pick(mine, mine);
    e.paste("other words");
    assert_eq!(e.disputed(&e.disputes[0]).len(), 1);
    e.settle(0, Pick::Theirs);
    assert_eq!(e.doc.markdown(), "Top\n\ntheirs\n\nEnd");
    // Split and moved apart: only my halves go, not what stands between them.
    let mut e = open();
    e.pick(mine, mine);
    e.move_to(3);
    e.settle(0, Pick::Theirs);
    assert_eq!(e.doc.markdown(), "Top\n\nEnd\n\ntheirs");
}

/// For Markdown the box of an empty task is text, and an empty number or one that is not the first goes
/// on with it.
#[test]
fn what_is_nested_in_an_empty_task_stays_there() {
    for below in ["1. ", "1. one", "2. two", "10. ten", "- ", "- one", "words"] {
        let mut d = Doc::parse(&format!("- [ ] task\n\n  {below}"));
        let was = seen(&d);
        assert_eq!(was.len(), 2, "{below:?}");
        d.blocks[0].set_plain("");
        let again = seen(&Doc::parse(&d.markdown()));
        assert_eq!(again[1..], was[1..], "{:?}", d.markdown());
    }
}
