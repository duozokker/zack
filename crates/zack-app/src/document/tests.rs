use super::*;
use std::collections::HashMap;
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
    .seed(seed())
    .runs(runs(1000))
    .check();
}

#[tear_pbt::test]
fn any_text_at_all_survives() {
    property((soup(), gens::usize_range(0..=99)), |_, (src, pick)| {
        only_the_edit(&src, pick, "x")
    })
    .seed(seed())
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
    .seed(seed())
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

/// A page of blocks with names, and what somebody does to it by name.
#[derive(Clone)]
struct Named(Vec<(usize, String)>);
impl Named {
    /// False when the block is no longer there, or when `first` and nothing came of it. Whoever does
    /// what the other one did already changes nothing.
    fn act(
        &mut self,
        (what, at, to): (usize, usize, usize),
        n: usize,
        who: &str,
        first: bool,
    ) -> bool {
        let find = |s: &Self, id: usize| s.0.iter().position(|b| b.0 == id);
        let new = 100 * (n + 1) + usize::from(who == "mein") * 1000;
        if what == 0 {
            // Below everything when nothing is asked for.
            let place = find(self, at).map_or(self.0.len(), |n| n + 1);
            self.0.insert(place, (new, "- box".into()));
            return true;
        }
        let Some(place) = find(self, at) else {
            // Gone is gone, whoever took it out.
            return what == 1;
        };
        match what {
            1 => _ = self.0.remove(place),
            2 => {
                let before = self.md();
                let b = self.0.remove(place);
                let place = find(self, to).map_or(self.0.len(), |n| n + 1);
                self.0.insert(place, b);
                // Nobody can see that one of two equal lines went past the other.
                return !first || self.md() != before;
            }
            // Make it a line of a list, or a paragraph.
            3 | 5 => {
                let text = &mut self.0[place].1;
                let words = text.strip_prefix("- ").unwrap_or(text);
                let new = if what == 3 {
                    format!("- {words}")
                } else {
                    words.into()
                };
                let news = new != *text;
                *text = new;
                return !first || news;
            }
            _ => self.0[place].1 += who,
        }
        true
    }
    fn md(&self) -> String {
        let all: Vec<&str> = self.0.iter().map(|b| &*b.1).collect();
        all.join("\n\n")
    }
}
type Act = (usize, usize, usize);
/// The one thing a merge without a question has to be: what comes out when one of them does everything
/// first and the other one after that, whoever is first. True when it asks.
fn asks_or_is_one_after_the_other(page: &[usize], a: &[Act], b: &[Act]) -> bool {
    let words = page.iter().map(|n| WORDS[*n].to_string());
    let base = Named(words.enumerate().collect());
    let run = |from: &Named, acts: &[Act], who: &str, first: bool| {
        let mut page = from.clone();
        let mut whole = true;
        for (n, act) in acts.iter().enumerate() {
            whole &= page.act(*act, n, who, first);
        }
        (page, whole)
    };
    let ((mine, x), (theirs, y)) = (run(&base, a, " mein", true), run(&base, b, " dein", true));
    assume!(x && y);
    // Both put the same new line in the place of the same old one: that is one line, reworded alike.
    let (ours, others) = (rewritten(&base, &mine), rewritten(&base, &theirs));
    assume!(!ours.iter().any(|id| others.contains(id)));
    // Nor that something went away and came back.
    for acts in [a, b] {
        let built: Vec<_> = acts
            .iter()
            .copied()
            .filter(|act| act.0 < 4 || act.0 == 5)
            .collect();
        assume!(built.is_empty() || run(&base, &built, "", true).0.md() != base.md());
    }
    let (md, clashes) = merge(&base.md(), &mine.md(), &theirs.md());
    if !clashes.is_empty() {
        return true;
    }
    let ((one, x), (two, y)) = (
        run(&mine, b, " dein", false),
        run(&theirs, a, " mein", false),
    );
    let read = |s: &str| shape(s.trim_end());
    assert!(
        x && y,
        "{:?} {:?} {:?}: {md:?}",
        base.md(),
        mine.md(),
        theirs.md()
    );
    // Whoever ends up with the same page wants that page.
    if mine.md() == theirs.md() && md == mine.md() {
        return false;
    }
    let same = alike(&base, [(&mine, a), (&theirs, b)]);
    if same.is_some_and(|want| read(&md) == read(&want.md())) {
        return false;
    }
    for want in [one, two] {
        let (base, mine, theirs) = (base.md(), mine.md(), theirs.md());
        assert_eq!(read(&md), read(&want.md()), "{base:?} {mine:?} {theirs:?}");
    }
    false
}
/// Each took another one of some equal blocks, and apart from words elsewhere both pages look the same.
/// Whoever sees them sees two people who did one thing: they moved the same line past the equal ones,
/// or gave the same line other words. Nobody has to be asked about that. This is the page both have,
/// with the words each of them wrote. Never when a line was added, and never where both wrote words in
/// one block.
fn alike(base: &Named, [mine, theirs]: [(&Named, &[Act]); 2]) -> Option<Named> {
    let built = |acts: &[Act]| {
        let mut page = base.clone();
        for (n, act) in acts.iter().enumerate() {
            if act.0 < 4 || act.0 == 5 {
                page.act(*act, n, "", false);
            }
        }
        page.0.into_iter().map(|b| b.1).collect::<Vec<_>>()
    };
    let (page, other) = (built(mine.1), built(theirs.1));
    let was: Vec<_> = base.0.iter().map(|b| b.1.clone()).collect();
    let equal = |page: &[String]| {
        let many = |b: &&String| was.iter().filter(|x| x == b).count() > 1;
        page.iter().filter(many).cloned().collect::<Vec<_>>()
    };
    let moved = page.iter().all(|b| was.contains(b)) && equal(&page) == equal(&was);
    let mut lines = was.iter().zip(&page);
    let reworded = page.len() == was.len() && lines.all(|(o, n)| o == n || !was.contains(n));
    if page != other || !(moved || reworded) {
        return None;
    }
    let mut out = vec![];
    for (n, old) in page.into_iter().enumerate() {
        let (m, t) = (&mine.0.0[n].1, &theirs.0.0[n].1);
        out.push((n, field(&old, m, t).filter(|_| *m == old || *t == old)?));
    }
    Some(Named(out))
}
/// Lines somebody took out and wrote as many new ones in their place. For everybody who sees the pages
/// they are the old lines with other words, and two people who did the same agree.
fn rewritten(base: &Named, page: &Named) -> Vec<usize> {
    let (mut out, mut gone) = (vec![], vec![]);
    let place = |id: usize| page.0.iter().position(|b| b.0 == id);
    let mut from = 0;
    for id in base.0.iter().map(|b| Some(b.0)).chain([None]) {
        let to = id.map_or(Some(page.0.len()), place);
        let Some(to) = to else {
            gone.extend(id);
            continue;
        };
        let new = page.0.get(from..to).unwrap_or_default();
        if new.len() == gone.len() && new.iter().all(|b| b.0 >= 100) {
            out.append(&mut gone);
        }
        gone.clear();
        from = to + 1;
    }
    out
}
/// No list line has the words of a paragraph: made into one it would be that paragraph for everybody who
/// only sees the pages, and nobody could ask.
const WORDS: &[&str] = &[
    "A",
    "B",
    "- two",
    "- one",
    "C\n\n    D",
    "# E",
    "    code",
    "[r]: /x",
];
#[tear_pbt::test]
fn a_merge_is_one_after_the_other_or_a_question() {
    let n = |max| gens::usize_range(0..=max);
    let act = move || gens::tuple((n(9), n(8), n(8)));
    let side = move || gens::vec(act(), 1..=3);
    let page = move || gens::vec(n(WORDS.len() - 1), 1..=7);
    let merged = |(page, a, b): (Vec<usize>, Vec<Act>, Vec<Act>)| {
        // Two pieces of indented code in a row are one block, and here every name stands for its own.
        let blocks = |md: &str| Doc::parse(md).blocks.len();
        let one = |p: &Named| blocks(&p.md()) < p.0.iter().map(|b| blocks(&b.1)).sum::<usize>();
        let mut base = Named(vec![]);
        let mut apart: Vec<usize> = vec![];
        for n in page {
            base.0.push((apart.len(), WORDS[n].to_string()));
            apart.push(n);
            if one(&base) {
                (_, _) = (apart.pop(), base.0.pop());
            }
        }
        // Only what can be done to this page: throwing away the rest would leave next to nothing.
        let able = |acts: Vec<Act>| -> Vec<Act> {
            let mut now = base.clone();
            let near = acts.into_iter().map(|(what, at, to)| match what {
                0 => (what, at, to),
                _ => (what, at % apart.len(), to % apart.len()),
            });
            let done = near.filter(|act| {
                let mut next = now.clone();
                // Code moved right below other code is one block with it, and nobody sees that it moved.
                let done = next.act(*act, 0, "", true) && !one(&next);
                if done {
                    now = next;
                }
                done
            });
            let done: Vec<Act> = done.collect();
            // What somebody does to a line and then deletes it is nothing.
            let gone = |n: usize, at| done[n + 1..].iter().any(|act| act.0 == 1 && act.1 == at);
            let all = done.iter().enumerate();
            let left = all.filter(|(n, act)| act.0 == 0 || !gone(*n, act.1));
            left.map(|x| *x.1).collect()
        };
        asks_or_is_one_after_the_other(&apart, &able(a), &able(b));
    };
    for seed in seed()..seed() + 4 {
        property(gens::tuple((page(), side(), side())), move |_, x| merged(x))
            .seed(seed)
            .runs(runs(10_000))
            .check();
    }
}
/// What the random pages found once.
#[test]
fn what_went_wrong_before_is_asked() {
    let found: [(&[usize], &[Act], &[Act]); 7] = [
        // Both add the same line at the end, and one of them writes somewhere else.
        (&[0, 1], &[(0, 1, 0)], &[(4, 0, 0), (0, 1, 0)]),
        (&[1, 5, 0, 1, 3], &[(0, 4, 0)], &[(4, 1, 0), (0, 4, 0)]),
        // Both add the same line and nothing else.
        (&[0, 1], &[(0, 1, 0)], &[(0, 1, 0)]),
        // One of two equal blocks moved, and the other person wrote in one of them.
        (&[4, 0, 4, 0], &[(2, 0, 0)], &[(4, 0, 0)]),
        (&[4, 1, 4, 1], &[(4, 0, 0)], &[(2, 0, 0)]),
        // One writes in the first of two equal lines, the other one deletes it and adds another line.
        (&[2, 2], &[(4, 0, 0)], &[(0, 1, 0), (1, 0, 0)]),
        // Each moves another one of two equal lines, and both pages look the same.
        (&[0, 0, 1], &[(2, 1, 1)], &[(2, 0, 0)]),
    ];
    for (page, a, b) in found {
        assert!(
            asks_or_is_one_after_the_other(page, a, b),
            "{page:?} {a:?} {b:?}"
        );
        assert!(
            asks_or_is_one_after_the_other(page, b, a),
            "{page:?} {b:?} {a:?}"
        );
    }
}

/// A limit everybody should know: the same words typed into the same line are there once, also when it
/// was still empty. A line both added can be meant twice, so that is a question here. The app does not
/// come here when both pages are equal: then that page is taken, see `rebase` in `sync/pages.rs`.
#[test]
fn the_same_words_in_the_same_line_are_there_once() {
    for (base, both) in [
        ("One\n\nTwo", "One\n\nNew"),
        ("- one\n- ", "- one\n- new"),
        ("", "New"),
    ] {
        assert_eq!(merge(base, both, both), (both.into(), vec![]), "{base:?}");
    }
    let both = "One\n\nNew\n\nTwo";
    assert_eq!(merge("One\n\nTwo", both, both).1.len(), 1);
}

/// Two people did the same with blocks that are there twice, only each with another one of them. Nobody
/// can see that.
#[test]
fn what_looks_the_same_on_both_pages_is_no_question() {
    let found: [(&[usize], &[Act], &[Act]); 4] = [
        (&[4, 4, 0], &[(2, 1, 1)], &[(2, 0, 0)]),
        (&[4, 4, 4, 4, 7], &[(2, 3, 3)], &[(2, 0, 0)]),
        (&[4, 4, 0, 1, 5], &[(2, 1, 2), (4, 4, 0)], &[(2, 0, 2)]),
        // One deletes the first line and adds one, the other one writes it in the place of the second.
        (&[0, 0], &[(1, 0, 0), (0, 9, 0)], &[(1, 1, 0), (0, 9, 0)]),
    ];
    for (page, a, b) in found {
        for (a, b) in [(a, b), (b, a)] {
            assert!(
                !asks_or_is_one_after_the_other(page, a, b),
                "{page:?} {a:?} {b:?}"
            );
        }
    }
}

/// It is the same question whoever comes second.
#[test]
fn both_directions_ask() {
    for (base, one, two) in [
        ("A|B", "A|B|- 1 box", "A!|B|- 1 box"),
        ("A|A|A|B|C", "A|A|B|C", "A|A|B|C!"),
    ] {
        for (mine, theirs) in [(one, two), (two, one)] {
            let (_, asked) = merged(base, mine, theirs);
            assert_eq!(asked.len(), 1, "{base:?} {mine:?} {theirs:?}");
        }
    }
}

/// Two people who write in different paragraphs, and only write, are never asked. Unless the two were
/// equal: then nobody can say which is which.
#[tear_pbt::test]
fn words_in_different_blocks_need_no_question() {
    let pick = || gens::usize_range(0..=30);
    property(gens::tuple((page(), pick(), pick())), |_, (src, a, b)| {
        let doc = Doc::parse(&src);
        let (a, b) = (a % doc.blocks.len(), b % doc.blocks.len());
        assume!(a != b);
        let plain = |n: usize| {
            let b = &doc.blocks[n];
            (b.kind == Kind::Text || b.kind.is_item()) && !b.text.trim().is_empty()
        };
        assume!(plain(a) && plain(b));
        assume!(doc.blocks[a].source().trim_end() != doc.blocks[b].source().trim_end());
        // Two blocks in one line, as in `- # Title`, are one place.
        assume!(doc.blocks.windows(2).all(|w| w[0].source().ends_with('\n')));
        let edit = |list: &[(usize, &str)]| {
            let mut d = doc.clone();
            for (n, x) in list {
                d.blocks[*n].set_plain(x);
            }
            d.markdown()
        };
        let (mine, theirs) = (edit(&[(a, "Mein")]), edit(&[(b, "Dein")]));
        let kinds = |s: &str| -> Vec<(Kind, usize, String)> {
            let all = Doc::parse(s).blocks.into_iter();
            all.map(|b| (b.kind, b.depth, b.lead)).collect()
        };
        // An edit that turns a block into something else is not an edit of its words.
        assume!(kinds(&mine) == kinds(&src) && kinds(&theirs) == kinds(&src));
        let both = edit(&[(a, "Mein"), (b, "Dein")]);
        assert_eq!(merge(&src, &mine, &theirs), (both, vec![]));
    })
    .seed(seed())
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
    .seed(seed())
    .runs(runs(1000))
    .check();
}

/// Pages with the same line in several places, changed by two people in every way.
fn pair() -> Gen<(String, String, String)> {
    const WORDS: &[&str] = &[
        "A", "B", "A", "- A", "- B", "# A", "One\n===", "---", "", "C d e",
    ];
    let lines = || gens::vec(gens::usize_range(0..=WORDS.len() - 1), 0..=6);
    let edits = || {
        let n = || gens::usize_range(0..=9);
        gens::vec(gens::tuple((n(), n(), n())), 1..=3)
    };
    gens::tuple((lines(), edits(), edits(), page(), gens::usize_range(0..=2))).map(
        |(lines, a, b, page, how)| {
            let base: Vec<String> = lines.iter().map(|n| WORDS[*n].to_string()).collect();
            let change = |edits: Vec<(usize, usize, usize)>| {
                let mut l = base.clone();
                for (what, at, n) in edits {
                    let word = WORDS[n % WORDS.len()].to_string();
                    let at = at % (l.len() + 1);
                    match what % 3 {
                        0 if at < l.len() => _ = l.remove(at),
                        1 if at < l.len() => l[at] = word + "x",
                        _ => l.insert(at, word),
                    }
                }
                l.join("\n\n")
            };
            let (mine, theirs) = (change(a), change(b));
            // Now and then a real page around it.
            let around = |s: String| {
                if how == 0 {
                    format!("{page}\n\n{s}")
                } else {
                    s
                }
            };
            (around(base.join("\n\n")), around(mine), around(theirs))
        },
    )
}

/// What waits for a choice looks the same however often the page is opened, and what the others
/// wrote elsewhere is there once.
#[tear_pbt::test]
fn an_open_choice_is_the_same_every_time() {
    property(pair(), |_, (base, mine, theirs)| {
        let (md, clashes) = merge(&base, &mine, &theirs);
        let open = |c: &[Clash]| resolved(&theirs, c.iter().map(|c| (&c.there, &*c.base)));
        let (mut now, mut found) = (open(&clashes), clashes.clone());
        for n in 0..10 {
            let (again, more) = merge(&now, &md, &theirs);
            assert_eq!(again, md, "opened {n} times");
            let list = |c: &[Clash]| -> Vec<String> {
                c.iter().map(|c| c.theirs.trim().to_string()).collect()
            };
            assert_eq!(list(&more), list(&found), "opened {n} times: {now:?}");
            (now, found) = (open(&more), more);
        }
    })
    .seed(seed())
    .runs(runs(2000))
    .check();
}

/// `|` stands for a blank line. What is asked about comes out as the version of the others.
fn merged(base: &str, mine: &str, theirs: &str) -> (String, Vec<String>) {
    let [base, mine, theirs] = [base, mine, theirs].map(|s| s.replace('|', "\n\n"));
    let (md, c) = merge(&base, &mine, &theirs);
    let theirs = c.iter().map(|c| c.theirs.trim_end().replace("\n\n", "|"));
    (md.replace("\n\n", "|"), theirs.collect())
}

#[test]
fn what_nobody_can_decide_is_asked() {
    for (base, mine, theirs, asked) in [
        // One edits the first of two equal lines, the other one deletes one of them.
        ("A|A", "X|A", "A", "A"),
        // One deleted what the other one moved.
        ("A|B|C", "B|C|A", "B|C", "B|C"),
        // Each takes out one of three equal lines. Maybe both meant the same one.
        ("A|A|A|B|C", "A|A|B|C!", "A|A|B|C", "A|A"),
        // The second A has other words, or the first one is gone and there is a new line.
        ("A|A|B", "A!|A|B", "A|box|B", "A|box"),
        // The last A went to the top, or the first B to the end. One of the two B has new words.
        ("B|A|B|A", "A|B|A|B", "B!|A|B|A", "B!|A|B|A"),
        // Both moved it somewhere else.
        ("A|B|C|D", "B|C|A|D", "B|C|D|A", "B|C|D|A"),
        ("A|B|C|D|E", "D|A|B|C|E", "A|B|C|E|D", "A|B|C|E|D"),
        // Moved by one, rewritten by the other.
        ("A|B|C|D", "B|C|A|D", "A!|B|C|D", "A!|B|C"),
        // Two people add the same line: it can be meant once or twice.
        ("A|B|C", "A|- 1 box|B|C!", "A|- 1 box|B|C", "- 1 box"),
        ("A|B", "A|X|B", "A|X|BB", "X|BB"),
        ("A|B", "A|X|B!", "A|X|B", "X|B"),
        // Both add something, wherever that is.
        ("A|B|C", "X|A|B|C", "A|B|C|Y", "A|B|C|Y"),
        // One writes beside what the other one changes or takes out.
        ("A|B|C", "A|New|B|C", "A!|B|C", "A!"),
        ("A|B|C", "A|C", "A|B|C!", "B|C!"),
        // The line that made it a list line is gone.
        (
            "10. parent|    nested",
            "10. parent|    nested edited",
            "parent|    nested",
            "parent|    nested",
        ),
        (
            "10. parent|    one|    two",
            "10. parent|    one|    two edited",
            "parent|    one|    two",
            "parent|    one|    two",
        ),
        // Only the line under a heading changed, while the other renamed it.
        ("One\n===|Two", "One\n---|Two", "New\n===|Two", "New\n==="),
        // A definition other lines may hang on.
        (
            "See [s].|B|[s]: /a",
            "See the [s].|B|[s]: /a",
            "See [s].|B",
            "See [s].|B",
        ),
        ("A|<b>|C|D", "A|<i>|C|D", "A|<b>|C|D!", "<b>|C|D!"),
    ] {
        let (md, theirs) = merged(base, mine, theirs);
        assert_eq!((&*md, theirs), (mine, vec![asked.to_string()]), "{base:?}");
    }
}
#[test]
fn what_only_one_of_them_touched_is_merged() {
    for (base, mine, theirs, want) in [
        ("A|B|C", "A!|B|C", "A|B!|C", "A!|B!|C"),
        ("A|B|C|D|E", "B|C|A|D|E", "A|B|C|D|E!", "B|C|A|D|E!"),
        ("A|B|C|D", "A|C|D", "A|B|C|D!", "A|C|D!"),
        ("A|B|C|D", "A!|B|C|D", "A|B|C|New|D", "A!|B|C|New|D"),
        (
            "A|- 1 box|B",
            "A|- 1 box|B!",
            "A!|- 1 box|B",
            "A!|- 1 box|B!",
        ),
        // The same change by both, and nothing in it that could be meant twice.
        ("A|B|C|D", "A|C|D", "A|C|D!", "A|C|D!"),
        ("A|B|C|D", "A!|B|C|D", "A!|B|C|D!", "A!|B|C|D!"),
        ("A|B|C|D", "B|C|D", "B|C|D!", "B|C|D!"),
        // Equal lines far away from every change are no reason to ask.
        (
            "---|A|---|B",
            "---|A!|---|B",
            "---|A|---|B!",
            "---|A!|---|B!",
        ),
        // Two people tick two lines of a list.
        (
            "- [ ] a\n- [ ] b\n- [ ] c",
            "- [x] a\n- [ ] b\n- [ ] c",
            "- [ ] a\n- [x] b\n- [ ] c",
            "- [x] a\n- [x] b\n- [ ] c",
        ),
    ] {
        let got = merged(base, mine, theirs);
        assert_eq!(got, (want.to_string(), vec![]), "{base:?}");
    }
}

/// Two people move, edit and delete paragraphs. None of them ever stands twice, and none is gone that
/// nobody deleted, whichever version somebody takes in the end.
#[tear_pbt::test]
fn moved_paragraphs_stand_once_whatever_somebody_takes() {
    let side = || {
        let n = || gens::usize_range(0..=11);
        gens::vec(gens::tuple((n(), n(), n())), 1..=3)
    };
    let all = gens::tuple((gens::usize_range(2..=7), side(), side()));
    property(all, |_, (n, a, b)| {
        let base: Vec<String> = (0..n).map(|n| format!("wort{n}")).collect();
        let change = |edits: Vec<(usize, usize, usize)>, name: &str| {
            let (mut l, mut gone) = (base.clone(), vec![]);
            // A paragraph that was moved and rewritten at once is a new one for everybody else.
            let moves = edits.iter().any(|e| e.0 > 3);
            for (what, from, to) in edits {
                if l.is_empty() {
                    break;
                }
                let from = from % l.len();
                match what {
                    0 => gone.push(l.remove(from)[..5].to_string()),
                    1..=3 if moves => {}
                    1..=3 => l[from] += name,
                    _ => {
                        let x = l.remove(from);
                        l.insert(to % (l.len() + 1), x);
                    }
                }
            }
            (l.join("\n\n"), gone)
        };
        let ((mine, x), (theirs, y)) = (change(a, " mein"), change(b, " dein"));
        let (md, clashes) = merge(&base.join("\n\n"), &mine, &theirs);
        let mut taken = md.clone();
        for c in clashes.iter().rev() {
            taken.replace_range(c.at.clone(), &format!("\n\n{}\n\n", c.theirs));
        }
        for page in [&md, &taken] {
            for w in &base {
                let times = page.matches(&**w).count();
                assert!(times <= 1, "{w} {times} times: {page:?} {clashes:?}");
                let deleted = x.contains(w) || y.contains(w);
                assert!(times == 1 || deleted, "{w} is gone: {page:?} {clashes:?}");
            }
        }
    })
    .seed(seed())
    .runs(runs(3000))
    .check();
}

/// A line can only be gone when somebody took it out.
#[tear_pbt::test]
fn a_merge_drops_only_what_somebody_deleted() {
    property(pair(), |_, (base, mine, theirs)| {
        let count = |s: &str| {
            let mut n: HashMap<String, usize> = HashMap::new();
            for b in Doc::parse(s).blocks.iter().filter(|b| !b.text.is_empty()) {
                *n.entry(b.text.clone()).or_default() += 1;
            }
            n
        };
        let (md, clashes) = merge(&base, &mine, &theirs);
        let (b, out) = (count(&base), count(&md));
        // How many of the old ones each of them left alone. Another one somewhere else is new.
        let still = |side: &str| {
            let [b, s] = [&*base, side].map(|s| Doc::parse(s).blocks);
            let mut n: HashMap<String, usize> = HashMap::new();
            for (x, _) in super::merge::matches(&b, &s) {
                *n.entry(b[x].text.clone()).or_default() += 1;
            }
            n
        };
        let (m, t) = (still(&mine), still(&theirs));
        for (text, was) in b {
            let of = |x: &HashMap<String, usize>| x.get(&text).copied().unwrap_or(0);
            // Each of them can take out as many as are missing on that side.
            let gone = was.saturating_sub(of(&m)) + was.saturating_sub(of(&t));
            let shown = clashes
                .iter()
                .any(|c| c.theirs.contains(&text) || c.base.contains(&text));
            assert!(
                shown || of(&out) + gone >= was,
                "{text:?} is gone: {md:?} {clashes:?}"
            );
        }
    })
    .seed(seed())
    .runs(runs(2000))
    .check();
}

#[test]
fn every_block_somebody_wrote_is_shown_whole() {
    let own = |base: &str, mine: &str| -> Vec<String> {
        let [base, mine] = [base, mine].map(|s| Doc::parse(s).blocks);
        let own = added(&base, &mine).into_iter();
        own.map(|b| b.source().trim().to_string()).collect()
    };
    let base = "# Pay\n\nThe deploy is not ready to ship today.\n\n- one\n- two";
    let none: [&str; 0] = [];
    // Also when every word of it stood there before.
    let mine = "# Pay\n\nship today\n\n- one\n- two\n\n- one\n";
    assert_eq!(own(base, mine), ["ship today", "- one"]);
    assert_eq!(own(base, "- one\n- two\n\n# Pay"), none);
    assert_eq!(own(base, base), none);
    assert_eq!(own("", "A\n\nB"), ["A", "B"]);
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

/// Always the same ones, so a run is never red or green by luck. `WIKI_SEED=7` looks elsewhere.
pub fn seed() -> u64 {
    let other = std::env::var("WIKI_SEED").ok();
    other.and_then(|s| s.parse().ok()).unwrap_or(1)
}
/// `WIKI_RUNS=50000` looks longer.
pub fn runs(n: usize) -> usize {
    let more = std::env::var("WIKI_RUNS").ok();
    more.and_then(|r| r.parse().ok()).unwrap_or(n)
}
