use super::*;
use tear_pbt::prelude::*;

/// Pieces of real pages, each a block or a deliberately awkward part of one.
const PIECES: &[&str] = &[
    "# Zahlungen\n",
    "## Was offen ist ##\n",
    "###### Tief unten\n",
    "Titel\n=====\n",
    "Untertitel\n---\n",
    "Stripe ruft `POST /hooks/stripe` auf.\n",
    "Zeile eins  \nZeile zwei\\\nZeile drei\nZeile vier\n",
    "**Status:** läuft 🚀\n**Owner:** Jörg Müßig\n",
    "- eins\n- zwei\n- drei\n",
    "* stern\n* stern\n",
    "+ plus\n",
    "1. eins\n2. zwei\n3. drei\n",
    "7) sieben\n8) acht\n",
    "- a\n  - b\n    - c\n  - d\n- e\n",
    "1. a\n   - b\n   - c\n2. d\n",
    "- [ ] offen\n- [x] fertig\n- [X] auch fertig\n",
    "- eins\n\n  noch ein Absatz\n\n- zwei\n",
    "- mit Code\n\n  ```sh\n  ls -la\n  ```\n",
    "- lang\n  umbrochen\nfaul\n",
    "-\n- nach leer\n",
    "> Zitat\n> über zwei Zeilen\n",
    "> [!NOTE]\n> Hinweis\n",
    "> a\n>\n> - b\n>   > c\n",
    "```rust\nfn main() {\n\n    let x = 1;\n}\n```\n",
    "```\n```\n",
    "~~~~ python\n```\nprint()\n```\n~~~~\n",
    "```mermaid\nflowchart LR\n  A --> B\n```\n",
    "    eingerückt\n\n    weiter\n",
    "| Name | Wert |\n|:-----|-----:|\n| a \\| b | `1` |\n| c |\n",
    "---\n",
    "* * *\n",
    "![Bild](https://example.com/a.png \"Titel\")\n",
    "Siehe [[payments]] und [Link](https://example.com/?a=(b)) und {Z-42}.\n",
    "{Z-42}\n{Z-44}\n",
    "[ref]: https://example.com 'Titel'\n",
    "[ref]\n",
    "Text[^1]\n",
    "[^1]: Fußnote\n    zweite Zeile\n",
    "<details>\n<summary>Mehr</summary>\n\nInhalt\n\n</details>\n",
    "<!-- Kommentar -->\n",
    "日本語のテキスト、改行\n",
    "👩‍👩‍👧‍👦 family e\u{301}\n",
    "\u{a0}geschütztes Leerzeichen\n",
    "Tabs\tund\t Leerzeichen   \n",
    "\\# kein Titel\n",
    "\\- keine Liste\n",
    "#kein Titel\n",
    "$x^2$\n",
    "\u{feff}BOM\n",
];
const GAPS: &[&str] = &["", "\n", "\n", "\n", "\n\n\n", "   \n", "\t\n\n", "\r\n"];

pub(super) fn page() -> Gen<String> {
    let part = gens::tuple((
        gens::usize_range(0..=PIECES.len() - 1),
        gens::usize_range(0..=GAPS.len() - 1),
        gens::usize_range(0..=9),
    ));
    let end = gens::usize_range(0..=3);
    gens::tuple((gens::vec(part, 0..=9), end)).map(|(parts, end)| {
        let mut s = String::new();
        for (p, g, how) in parts {
            match how {
                0 => s.push_str(&PIECES[p].replace('\n', "\r\n")),
                // Half a piece, cut anywhere, as an unfinished edit leaves it.
                1 => s.extend(PIECES[p].chars().take(PIECES[p].chars().count() / 2)),
                2 => PIECES[p]
                    .lines()
                    .for_each(|l| s.push_str(&format!("  {l}\n"))),
                _ => s.push_str(PIECES[p]),
            }
            s.push_str(GAPS[g]);
        }
        match end {
            0 => s.trim_end().into(),
            1 => format!("{s}\n\n "),
            _ => s,
        }
    })
}
pub(super) fn soup() -> Gen<String> {
    const MARKS: &[&str] = &[
        "\n", "\n", " ", "  ", "    ", "\t", "-", "*", "+", "1.", "#", ">", "`", "```", "~~~", "|",
        "[", "]", "(", ")", "[[", "]]", "{Z-1}", "!", "<", ">", "=", "---", "\\", ":", "\r\n", "ä",
        "🙂", "word", "[^1]:", "[a]: b", "$", "&amp;", "\u{200b}",
    ];
    gens::vec(gens::usize_range(0..=MARKS.len() - 1), 0..=40)
        .map(|l| l.into_iter().map(|n| MARKS[n]).collect())
}

/// The rule the whole module exists for.
fn only_the_edit(src: &str, pick: usize, text: &str) {
    let doc = Doc::parse(src);
    assert_eq!(doc.markdown(), src, "a page nobody touched");
    let n = pick % doc.blocks.len();
    let mut new = doc.clone();
    new.blocks[n].set_plain(text);
    let before: String = doc.blocks[..n].iter().map(Block::source).collect();
    let after: String = doc.blocks[n + 1..].iter().map(Block::source).collect();
    let md = new.markdown();
    assert!(src.starts_with(&before) && src.ends_with(&after));
    assert_eq!(
        md.strip_prefix(&*before).map(|m| m.ends_with(&after)),
        Some(true)
    );
    // Marker, white space and closing marks of the edited block survive as well.
    let (old, now) = (&doc.blocks[n], &new.blocks[n]);
    if !matches!(old.kind, Kind::Code(_)) {
        // `-` alone needs a space before its first word.
        assert_eq!(now.lead.strip_prefix(&*old.lead).map(str::trim), Some(""));
        assert_eq!(now.tail, old.tail);
    }
    let line = matches!(now.kind, Kind::Heading(_)).then(|| text.replace('\n', " "));
    assert_eq!(now.plain(), line.as_deref().unwrap_or(text));
    // Putting the old text back gives the old page back: an edit that ends where it began is none.
    let mut same = doc.clone();
    let plain = same.blocks[n].plain();
    same.blocks[n].set_plain(&plain);
    assert_eq!(same.markdown(), src);
}

#[tear_pbt::test]
fn an_edit_changes_its_own_block_and_no_other_byte() {
    let text = gens::constant_from(vec![
        "Neu",
        "",
        "ä 🙂 é",
        "a\nb",
        "```\nx\n```",
        "~~~~~",
        "# x",
        "a | b",
    ]);
    property(
        (page(), gens::usize_range(0..=99), text),
        |cx, (src, pick, text)| {
            let doc = Doc::parse(&src);
            cx.collect(if doc.blocks.len() > 3 {
                "long"
            } else {
                "short"
            });
            only_the_edit(&src, pick, text);
        },
    )
    .runs(runs(1000))
    .check();
}

#[tear_pbt::test]
fn any_text_at_all_survives() {
    property((soup(), gens::usize_range(0..=99)), |_, (src, pick)| {
        only_the_edit(&src, pick, "x")
    })
    .runs(runs(1000))
    .check();
}

/// Typing a word into a paragraph, heading, item or cell of code leaves the shape of the page alone.
#[tear_pbt::test]
fn a_plain_word_never_changes_the_other_blocks() {
    property((page(), gens::usize_range(0..=99)), |_, (src, pick)| {
        let mut doc = Doc::parse(&src);
        let n = pick % doc.blocks.len();
        let kinds = |d: &Doc| d.blocks.iter().map(|b| b.kind.clone()).collect::<Vec<_>>();
        let old = kinds(&doc);
        let fits = !matches!(doc.blocks[n].kind, Kind::Table | Kind::Rule | Kind::Raw);
        assume!(fits && !doc.blocks[n].text.is_empty());
        doc.blocks[n].set_plain("Wort");
        assert_eq!(
            kinds(&Doc::parse(&doc.markdown())),
            old,
            "{src:?} became {:?}",
            doc.markdown()
        );
    })
    .runs(runs(1000))
    .check();
}

fn shape(src: &str) -> String {
    let doc = Doc::parse(src);
    assert_eq!(doc.markdown(), src);
    let line = |b: &Block| {
        let k = match &b.kind {
            Kind::Text => "p".into(),
            Kind::Heading(n) => format!("h{n}"),
            Kind::Bullet => "ul".into(),
            Kind::Number => format!("ol{}", b.ordinal),
            Kind::Check(x) => if *x { "done" } else { "todo" }.into(),
            Kind::Quote => "quote".into(),
            Kind::Code(l) => format!("code({l})"),
            Kind::Table => "table".into(),
            Kind::Rule => "hr".into(),
            Kind::Raw => "raw".into(),
        };
        format!("{}{k}:{}", ">".repeat(b.depth), b.text.replace('\n', "⏎"))
    };
    doc.blocks.iter().map(line).collect::<Vec<_>>().join(" ¦ ")
}

/// Each of these lost something in the app before the source was kept.
#[test]
fn nasty_pages_keep_their_shape() {
    for (src, want) in [
        ("", "p:"),
        ("\n\n", "p:"),
        ("1. a\n2. b\n3. c", "ol1:a ¦ ol2:b ¦ ol3:c"),
        ("3. a\n3. b\n", "ol3:a ¦ ol4:b"),
        ("- a\n  - b\n    1. c\n- d", "ul:a ¦ >ul:b ¦ >>ol1:c ¦ ul:d"),
        ("- [ ] a\n- [x] b\n", "todo:a ¦ done:b"),
        ("- a\n\n  b\n\n- c", "ul:a ¦ >p:b ¦ ul:c"),
        ("-\n- a", "ul: ¦ ul:a"),
        ("- ", "ul:"),
        ("# A\n### B ###\nC\n---\n", "h1:A ¦ h3:B ¦ h2:C"),
        ("#\n\nx", "h1: ¦ p:x"),
        ("> a\n> b\n\nc", "quote:a⏎> b ¦ p:c"),
        (">\n\nc", "quote: ¦ p:c"),
        ("```rust\na\n\nb\n```\nc", "code(rust):a⏎⏎b ¦ p:c"),
        ("```\n```", "code():"),
        ("```\n\n```", "code():"),
        ("```\nnever closed\n", "code():never closed"),
        ("````md\n```\na\n```\n````", "code(md):```⏎a⏎```"),
        (
            "- a\n  ```sh\n  ls\n  ```\n- b",
            "ul:a ¦ >code(sh):ls ¦ ul:b",
        ),
        ("    a\n    b\n\nc", "code():a⏎    b ¦ p:c"),
        (
            "a\n\n| x | y |\n|---|--:|\n| 1 | 2 |\n\nb",
            "p:a ¦ table:| x | y |⏎|---|--:|⏎| 1 | 2 | ¦ p:b",
        ),
        ("a\n\n***\n\nb", "p:a ¦ hr:*** ¦ p:b"),
        ("a  \nb\\\nc\nd", "p:a  ⏎b\\⏎c⏎d"),
        ("![x](y.png)", "p:![x](y.png)"),
        (
            "a\n\n[r]: http://x\n[s]: http://y\n\nb [r]",
            "p:a ¦ raw:[r]: http://x⏎[s]: http://y ¦ p:b [r]",
        ),
        ("[r]: http://x", "raw:[r]: http://x"),
        ("a[^1]\n\n[^1]: note", "p:a[^1] ¦ raw:[^1]: note"),
        ("<div>\nx\n</div>\n\na", "raw:<div>⏎x⏎</div> ¦ p:a"),
        (
            "---\nportable: true\n---\n# A",
            "raw:---⏎portable: true⏎--- ¦ h1:A",
        ),
        ("---\n\na", "hr:--- ¦ p:a"),
        ("a\r\nb\r\n\r\n- c\r\n", "p:a\r⏎b ¦ ul:c"),
        ("{Z-1}\n{Z-2}", "p:{Z-1}⏎{Z-2}"),
    ] {
        assert_eq!(shape(src), want, "{src:?}");
    }
}

#[test]
fn a_fence_grows_around_what_is_typed_into_it() {
    let mut d = Doc::parse("```sh\n```\n\nEnde");
    d.blocks[0].set_plain("ls");
    assert_eq!(d.markdown(), "```sh\nls\n```\n\nEnde");
    d.blocks[0].set_plain("```\nx\n```");
    assert_eq!(d.markdown(), "````sh\n```\nx\n```\n````\n\nEnde");
    assert_eq!(Doc::parse(&d.markdown()).blocks.len(), 2);
}

#[test]
fn markup_that_becomes_words_stays_its_own_block() {
    let mut d = Doc::parse("- one\n  more\n<!-- note -->\n\nEnd");
    d.blocks[1].set_plain("words");
    assert_eq!(d.markdown(), "- one\n  more\n\nwords\n\nEnd");
    let mut above = Doc::parse("<!-- note -->\n    code\n");
    above.blocks[0].set_plain("words");
    assert_eq!(above.markdown(), "words\n\n    code\n");
    d.blocks[1].set_plain("<!-- other -->");
    assert_eq!(d.markdown(), "- one\n  more\n<!-- other -->\n\nEnd");
}

#[test]
fn issue_lists_are_paragraphs_of_references() {
    let d = Doc::parse("{Z-1}\n{Z-22}\n\nSee {Z-1}\n\n{x}");
    assert_eq!(d.blocks[0].issues(), Some(vec!["Z-1", "Z-22"]));
    assert_eq!((d.blocks[1].issues(), d.blocks[2].issues()), (None, None));
}

/// Every piece of text two people added has to be somewhere afterwards.
fn all_of(md: &str, clashes: &[Clash]) -> String {
    let theirs: String = clashes.iter().map(|c| c.theirs.as_str()).collect();
    format!("{md}\n{theirs}")
}

#[tear_pbt::test]
fn edits_of_different_blocks_both_survive() {
    let pick = || gens::usize_range(0..=30);
    property(gens::tuple((page(), pick(), pick())), |_, (src, a, b)| {
        let doc = Doc::parse(&src);
        let (a, b) = (a % doc.blocks.len(), b % doc.blocks.len());
        assume!(a != b);
        // Two blocks in one line, as in `- # Title`, are one place. Those two edits are shown.
        assume!(doc.blocks.windows(2).all(|w| w[0].source().ends_with('\n')));
        assume!(![a, b].iter().any(|n| doc.blocks[*n].kind == Kind::Rule));
        let edit = |list: &[(usize, &str)]| {
            let mut d = doc.clone();
            for (n, x) in list {
                d.blocks[*n].set_plain(x);
            }
            d.markdown()
        };
        let (mine, theirs) = (edit(&[(a, "Mein")]), edit(&[(b, "Dein")]));
        let shape = |s: &str| Doc::parse(s).blocks.len();
        // An edit that turns its block into something else is not an edit of one block.
        assume!(shape(&mine) == doc.blocks.len() && shape(&theirs) == doc.blocks.len());
        let (md, clashes) = merge(&src, &mine, &theirs);
        let both = edit(&[(a, "Mein"), (b, "Dein")]);
        // Behind a fence nobody closed, the merge leaves a blank line. So does an edit above an
        // empty item, which could not stand there without one until the other edit filled it.
        let open = |n: usize| {
            let x = &doc.blocks[n];
            matches!(x.kind, Kind::Code(_)) && !x.tail.contains(['`', '~'])
                || x.kind.is_item() && x.text.is_empty()
        };
        let open = open(a) || open(b);
        let lines = |s: &str| -> Vec<String> {
            let all = s.split_inclusive('\n');
            all.filter(|l| !open || !l.trim().is_empty())
                .map(|l| l.trim_end().into())
                .collect()
        };
        assert_eq!((clashes, lines(&md)), (vec![], lines(&both)));
        assert!(open || md == both, "{md:?} is not {both:?}");
    })
    .runs(runs(1000))
    .check();
}

#[tear_pbt::test]
fn a_merge_never_loses_a_word() {
    let pick = || gens::usize_range(0..=30);
    let how = || gens::usize_range(0..=3);
    let side = move || gens::vec(gens::tuple((pick(), how())), 1..=4);
    property(
        gens::tuple((page(), side(), side())),
        |_, (src, mine, theirs)| {
            let change = |edits: Vec<(usize, usize)>, name: &str| {
                let mut doc = Doc::parse(&src);
                let mut words: Vec<String> = vec![];
                for (i, (at, how)) in edits.into_iter().enumerate() {
                    let at = at % doc.blocks.len();
                    let word = format!("{name}{i}wort");
                    match how {
                        0 if doc.blocks.len() > 1 => {
                            words.retain(|w| !doc.blocks[at].text.contains(&**w));
                            doc.blocks.remove(at);
                            continue;
                        }
                        1 => {
                            words.retain(|w| !doc.blocks[at].text.contains(&**w));
                            doc.blocks[at].set_plain(&word);
                        }
                        _ => {
                            let x = Doc::parse(&format!("\n\n{word}\n\n")).blocks.remove(0);
                            doc.blocks.insert(at + 1, x);
                        }
                    }
                    words.push(word);
                }
                (doc.markdown(), words)
            };
            let ((mine, a), (theirs, b)) = (change(mine, "mein"), change(theirs, "dein"));
            let (md, clashes) = merge(&src, &mine, &theirs);
            for c in &clashes {
                assert!(md.get(c.at.clone()).is_some());
            }
            let all = all_of(&md, &clashes);
            for w in a.iter().chain(&b) {
                assert!(all.contains(&**w), "{w} is gone: {md:?} {clashes:?}");
            }
            for w in &a {
                assert!(md.contains(&**w), "{w} has to be in the text itself");
            }
        },
    )
    .runs(runs(1000))
    .check();
}

#[test]
fn merging_by_block() {
    let base = "# T\n\nOne\n\nTwo\n\n- a\n- b\n";
    let case = |mine: &str, theirs: &str| {
        let (md, c) = merge(base, mine, theirs);
        (md, c.into_iter().map(|c| c.theirs).collect::<Vec<_>>())
    };
    let clean = |md: &str| (md.to_string(), vec![]);
    // Neighbours.
    assert_eq!(
        case(
            "# T\n\nOne!\n\nTwo\n\n- a\n- b\n",
            "# T\n\nOne\n\nTwo!\n\n- a\n- b\n"
        ),
        clean("# T\n\nOne!\n\nTwo!\n\n- a\n- b\n")
    );
    // One writes below a paragraph that the other rewrites.
    assert_eq!(
        case(
            "# T\n\nOne\n\nNew\n\nTwo\n\n- a\n- b\n",
            "# T\n\nOne!\n\nTwo\n\n- a\n- b\n"
        ),
        clean("# T\n\nOne!\n\nNew\n\nTwo\n\n- a\n- b\n")
    );
    // Both add to the end of a list, one of them without a line end.
    assert_eq!(
        case(&format!("{base}- mine"), &format!("{base}- theirs")),
        clean(&format!("{base}- theirs\n\n- mine"))
    );
    // Both rewrite the same paragraph.
    let (md, theirs) = case(
        "# T\n\nMine\n\nTwo\n\n- a\n- b\n",
        "# T\n\nTheirs\n\nTwo\n\n- a\n- b\n",
    );
    assert_eq!(md, "# T\n\nMine\n\nTwo\n\n- a\n- b\n");
    assert_eq!(theirs, ["Theirs\n\n"]);
    // One deletes what the other rewrites.
    let (md, theirs) = case(
        "# T\n\nTwo\n\n- a\n- b\n",
        "# T\n\nOne!\n\nTwo\n\n- a\n- b\n",
    );
    assert_eq!(md, "# T\n\nTwo\n\n- a\n- b\n");
    assert_eq!(theirs, ["One!\n\n"]);
}

#[test]
fn a_fence_in_a_list_grows_too_and_code_keeps_its_indentation() {
    let src = "- a\n\n  ```sh\n  if x\n        y\n  ```\n";
    let mut d = Doc::parse(src);
    assert_eq!(d.blocks[1].plain(), "if x\n      y");
    d.blocks[1].set_plain("if x\n      y\n```\nz");
    assert_eq!(
        d.markdown(),
        "- a\n\n  ````sh\n  if x\n        y\n  ```\n  z\n  ````\n"
    );
    assert_eq!(
        Doc::parse(&d.markdown()).blocks[1].plain(),
        d.blocks[1].plain()
    );
}

#[test]
fn a_text_does_not_run_into_the_next_one() {
    let mut d = Doc::parse("> a\n>\n> - \nTitel\n=====\n");
    d.blocks[0].set_plain("Wort");
    let kinds: Vec<Kind> = Doc::parse(&d.markdown())
        .blocks
        .into_iter()
        .map(|b| b.kind)
        .collect();
    assert_eq!(kinds, [Kind::Quote, Kind::Heading(1)]);
}

/// `WIKI_RUNS=50000` looks longer.
pub fn runs(n: usize) -> usize {
    let more = std::env::var("WIKI_RUNS").ok();
    more.and_then(|r| r.parse().ok()).unwrap_or(n)
}
