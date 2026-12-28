//! Cmd K: one field, everything it finds. And the sheet with every key.
use super::lists::under_mouse;
use super::overlays::dialog;
use super::widgets::*;
use crate::icons;
use crate::state::palette::{Do, Line, PalItem};
use crate::state::*;
use crate::theme::Tokens;
use rune::{El, Key, ScrollSpec, Span, TextStyle, Tx, col, rich, row, text_input};

const LIST_PAD: f32 = 6.0;
const TITLE_H: f32 = 30.0;
const ROW_H: f32 = 36.0;
/// With the sentence that matched under the title.
const TALL_H: f32 = 54.0;

/// Key caps for a shortcut in Rune's spelling: `g i`, `shift+v`, `mod+backspace`. One cap per press.
pub fn keycaps(t: &Tokens, keys: &str) -> Vec<El> {
    let mac = cfg!(target_os = "macos");
    let one = |press: &str| {
        let mut e = row()
            .h(18.0)
            .min_w(18.0)
            .px(5.0)
            .gap(1.0)
            .items_center()
            .justify_center()
            .radius(4.0)
            .border(1.0, t.line2);
        let mut words: Vec<String> = vec![];
        for part in press.split('+') {
            let word = match part {
                "mod" if mac => {
                    e = e.child(ic(&icons::CMD, 10.0, t.ink3));
                    continue;
                }
                "shift" if mac => {
                    e = e.child(ic(&icons::SHIFT, 10.0, t.ink3));
                    continue;
                }
                "enter" => {
                    e = e.child(ic(&icons::REPLY, 10.0, t.ink3));
                    continue;
                }
                "mod" => "Ctrl".into(),
                "alt" if mac => "Option".into(),
                "escape" => "Esc".into(),
                "up" => "↑".into(),
                "down" => "↓".into(),
                w => {
                    let mut c = w.chars();
                    let first = c.next().map(|c| c.to_uppercase().to_string());
                    first.unwrap_or_default() + c.as_str()
                }
            };
            words.push(word);
        }
        if !words.is_empty() {
            e = e.child(txt(words.join(" "), KEY, t.ink3));
        }
        e
    };
    keys.split(' ').filter(|k| !k.is_empty()).map(one).collect()
}

/// The part of an excerpt around the first match, on one line, and the bytes that matched. `title`
/// stands above it already.
fn sentence(excerpt: &str, title: &str) -> (String, Vec<(usize, usize)>) {
    let mut words: Vec<&str> = excerpt.split_whitespace().collect();
    // What a page says about itself between two `---`.
    if words.first() == Some(&"---")
        && let Some(end) = words[1..].iter().position(|w| *w == "---")
    {
        words.drain(..end + 2);
    }
    // Marks of Markdown say nothing here.
    words.retain(|w| {
        !w.chars()
            .all(|c| matches!(c, '#' | '-' | '>' | '|' | '*' | '`'))
    });
    let name: Vec<&str> = title.split_whitespace().collect();
    let same = |(w, n): (&&str, &&str)| w.replace("**", "") == **n;
    if words.len() > name.len() && words.iter().zip(&name).all(same) {
        words.drain(..name.len());
    }
    let line = words.join(" ");
    let mut from = 0;
    if let Some(at) = line.find("**")
        && let Some((n, _)) = line[..at].char_indices().rev().nth(36)
    {
        from = line[n..at].find(' ').map_or(n, |x| n + x + 1);
    }
    let mut out = String::new();
    // The server cuts in the middle of a sentence as well.
    let first = line[from..].trim_start_matches('*').chars().next();
    if from > 0 || first.is_some_and(char::is_lowercase) {
        out.push('…');
    }
    let mut marks = vec![];
    for (n, part) in line[from..].split("**").enumerate() {
        if n % 2 == 1 {
            marks.push((out.len(), out.len() + part.len()));
        }
        out.push_str(part);
    }
    if out.ends_with(|c: char| c.is_alphanumeric() || c == ',') {
        out.push('…');
    }
    (out, marks)
}

fn item(s: &State, i: PalItem, at: usize, sel: usize) -> El {
    let t = &s.t;
    let on_it = at == sel;
    let label = if i.number.is_empty() {
        i.text.clone()
    } else {
        format!("{} {}", i.number, i.text)
    };
    let mut top = row()
        .gap(10.0)
        .items_center()
        // Every text starts at the same place, with a mark in front of it or without.
        .child(
            row()
                .size(18.0, 18.0)
                .items_center()
                .justify_center()
                .children(glyph(s, &i.glyph)),
        );
    if i.draft {
        top = top.child(draft_badge(t));
    } else if !i.number.is_empty() {
        top = top.child(txt(&i.number, num(BODY), t.ink3));
    }
    // What you typed stands out, the rest steps back a little.
    let marks = hits(&i.text, &s.query.text.trim().to_lowercase(), t.ink);
    let ink = if marks.is_empty() { t.ink } else { t.ink2 };
    top = top.child(cut(&i.text, BODY, ink).spans(marks).grow(1.0));
    if !i.place.is_empty() {
        top = top.child(cut(&i.place, META, t.ink3).max_w(180.0));
    }
    if !i.more.is_empty() {
        top = top.child(ic(&icons::CHEV, 14.0, t.ink3));
    } else if on_it && i.keys.is_empty() {
        top = top.children(keycaps(t, "enter"));
    }
    if !i.keys.is_empty() {
        top = top.child(row().gap(4.0).children(keycaps(t, i.keys)));
    }
    let mut e = col().px(10.0).justify_center().radius(6.0);
    if on_it {
        e = e.fill(t.selected);
    }
    e = e.h(height(&i)).child(top);
    if !i.excerpt.is_empty() {
        let (text, marks) = sentence(&i.excerpt, &i.text);
        let spans = marks
            .into_iter()
            .map(|(a, b)| Span::new(a, b).weight(500.0).color(t.ink2))
            .collect();
        e = e.child(
            rich(text, spans)
                .font(META)
                .color(t.ink3)
                .ml(28.0)
                .min_w(0.0)
                .truncate(),
        );
    }
    let e = under_mouse(e, move |s| {
        let moves = !matches!(s.ov, Some(Overlay::Palette { sel }) if sel == at);
        if moves {
            s.ov = Some(Overlay::Palette { sel: at });
        }
        moves
    });
    e.key(format!("pal-{at}"))
        .role("option")
        .checked(on_it)
        .label(label)
        .on_press(on(Act::PaletteRun(at)))
}
fn height(i: &PalItem) -> f32 {
    if i.excerpt.is_empty() { ROW_H } else { TALL_H }
}

pub fn view(s: &State, size: (f32, f32)) -> El {
    let sel = match &s.ov {
        Some(Overlay::Palette { sel }) => *sel,
        _ => 0,
    };
    let t = &s.t;
    let input = text_input(&s.query, BODY.lh(22.0))
        .key("palette-input")
        .font(TextStyle::new(15.0, 400.0).lh(22.0).tracking(-0.09))
        .label("Search or run")
        // The thin space keeps the caret off the first letter.
        .placeholder("\u{2009}Search or run", t.ink3)
        .color(t.ink)
        .autofocus()
        .on_edit(|s: &mut State| &mut s.query)
        .on_input_change(|s: &mut State, tx| {
            if let Some(due) = s.palette_typed(tx.clock()) {
                tx.wake_at(due);
            }
        })
        .on_input_key(|s: &mut State, e, tx: &mut Tx| {
            // A key held down to clear the field stops at the empty field.
            let back = e.key == Key::Backspace
                && !tx.key_repeat()
                && s.query.text.is_empty()
                && s.palette_path().next().is_some();
            if back {
                tx.instant();
                s.run(Act::Palette(Do::Back), tx);
            }
            back
        });
    let path = s.palette_path().enumerate().map(|(n, name)| {
        row()
            .h(22.0)
            .px(8.0)
            .items_center()
            .radius(6.0)
            .fill(t.selected)
            .child(cut(name, META_M, t.ink2).max_w(160.0))
            .key(format!("palette-path-{n}"))
    });
    let top = row()
        .h(48.0)
        .px(14.0)
        .gap(10.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(ic(&icons::SEARCH, 16.0, t.ink3))
        .children(path)
        .child(input.grow(1.0).min_w(0.0))
        .children(keycaps(t, "escape"));
    let results = s.results();
    let query = s.query.text.trim().to_lowercase();
    // The list ends after a whole row, never inside one.
    let room = (size.1 * 0.6).min(430.0);
    let mut high = LIST_PAD;
    for r in &results {
        let next = high + r.as_ref().map_or(TITLE_H, height);
        if next > room {
            break;
        }
        high = next;
    }
    let mut n = 0;
    let rows = results.into_iter().map(|r| match r {
        Err(Line::Title(title)) => row()
            .h(TITLE_H)
            .px(10.0)
            .pt(4.0)
            .items_center()
            .child(cut(title, META, t.ink3)),
        Err(Line::Note(note)) => row()
            .h(TITLE_H)
            .px(10.0)
            .items_center()
            .child(cut(note, META, t.ink3))
            .key("palette-note")
            .role("status")
            .label(note),
        Ok(i) => {
            n += 1;
            item(s, i, n - 1, sel)
        }
    });
    let list = col()
        .key("palette-list")
        .max_h(high)
        .min_h(0.0)
        .px(6.0)
        .pt(LIST_PAD)
        .scroll(ScrollSpec::default())
        .role("listbox")
        .label("Results")
        .children(rows);
    dialog(
        s,
        size,
        "Search or run",
        600.0,
        // Its own key: what opens next from a row is another dialog in the same place.
        col().key("palette").pb(10.0).child(top).child(list),
    )
}

/// `?`: every key, first those of this screen.
pub fn sheet(s: &State, size: (f32, f32)) -> El {
    let t = &s.t;
    let group = |(title, keys): palette::Keys| {
        col()
            .child(txt(title, MEDIUM, t.ink).role("heading").mb(6.0))
            .children(keys.into_iter().map(|(name, k)| {
                row()
                    .h(26.0)
                    .gap(4.0)
                    .items_center()
                    .child(cut(&name, BODY, t.ink2).grow(1.0))
                    .children(keycaps(t, k))
                    .key(format!("key-{title}-{k}"))
                    .label(format!("{name}, {k}"))
            }))
    };
    // Two columns, each group on the shorter one. The order reads down, then right.
    let mut cols: [(usize, Vec<El>); 2] = [(0, vec![]), (0, vec![])];
    for g in s.sheet() {
        let to = usize::from(cols[1].0 < cols[0].0);
        cols[to].0 += g.1.len() + 2;
        cols[to].1.push(group(g));
    }
    let body = pane("shortcuts").shrink().px(24.0).py(20.0).child(
        row()
            .gap(40.0)
            .items_start()
            .children(cols.map(|(_, c)| col().w(0.0).grow(1.0).gap(20.0).children(c))),
    );
    dialog(s, size, "Keyboard shortcuts", 680.0, body)
}
