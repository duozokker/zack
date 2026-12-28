//! Building blocks shared by every screen. Sizes come from DESIGN_SYSTEM §2, §6 and §7.
pub use super::motion::{self, Held};
use crate::icons;
use crate::model::*;
use crate::state::{Act, Glyph, State};
pub use crate::sync::ago;
use crate::theme::{Bead, Status, Tokens};
use rune::{Color, El, Icon, ScrollSpec, Shape, TextStyle, col, el, icon, row, text};

const TNUM: &str = "'tnum' 1";

// ── Type scale: size / line, weight, tracking in points ────────────────────
pub const PAGE: TextStyle = TextStyle::new(24.0, 600.0).lh(32.0).tracking(-0.48);
pub const TITLE: TextStyle = TextStyle::new(20.0, 600.0).lh(28.0).tracking(-0.30);
pub const QUESTION: TextStyle = TextStyle::new(18.0, 600.0).lh(26.0).tracking(-0.22);
pub const SECTION: TextStyle = TextStyle::new(16.0, 600.0).lh(24.0).tracking(-0.16);
pub const LEAD: TextStyle = TextStyle::new(15.0, 600.0).lh(24.0).tracking(-0.09);
pub const READ: TextStyle = TextStyle::new(15.0, 400.0).lh(25.0).tracking(-0.09);
pub const CONTEXT: TextStyle = TextStyle::new(14.0, 400.0).lh(22.0).tracking(-0.08);
pub const BODY: TextStyle = TextStyle::new(13.0, 400.0).lh(20.0).tracking(-0.08);
pub const MEDIUM: TextStyle = TextStyle::new(13.0, 500.0).lh(20.0).tracking(-0.08);
pub const BOLD: TextStyle = TextStyle::new(13.0, 600.0).lh(20.0).tracking(-0.08);
pub const META: TextStyle = TextStyle::new(12.0, 400.0).lh(18.0).tracking(-0.07);
pub const META_M: TextStyle = TextStyle::new(12.0, 500.0).lh(18.0).tracking(-0.07);
pub const KEY: TextStyle = TextStyle::new(11.0, 500.0).lh(16.0);
pub const COUNT: TextStyle = TextStyle::new(11.0, 600.0).lh(16.0).features(TNUM);
pub const MONO: TextStyle = TextStyle::new(12.0, 400.0).lh(18.0).mono();

/// Tabular numbers.
pub const fn num(s: TextStyle) -> TextStyle {
    s.features(TNUM)
}
pub fn txt(s: impl Into<String>, style: TextStyle, c: Color) -> El {
    text(s.into()).font(style).color(c)
}
/// One line, cut with an ellipsis when it has to shrink.
pub fn cut(s: impl Into<String>, style: TextStyle, c: Color) -> El {
    txt(s, style, c).min_w(0.0).shrink().truncate()
}
/// 12 pt text in a centered row beside 13 pt text: half a point lower, so both stand on one line.
pub fn low(e: El) -> El {
    e.pt(1.0)
}
/// The same where both have a line of 20.
pub fn low20(e: El) -> El {
    e.pt(0.5)
}
pub fn para(s: impl Into<String>, style: TextStyle, c: Color) -> El {
    txt(s, style, c).wrap()
}
pub fn gap() -> El {
    el().grow(1.0).min_w(0.0)
}
pub fn hair(c: Color) -> El {
    el().h(1.0).w_full().fill(c)
}
pub fn on(act: Act) -> impl Fn(&mut State, &mut rune::Tx) + 'static {
    move |s, tx| {
        // Enter and Space on a focused control count as keyboard, so nothing moves at all.
        s.pointer = !tx.by_keys();
        tx.instant();
        s.run(act.clone(), tx);
    }
}
pub fn ic(i: &'static Icon, size: f32, c: Color) -> El {
    icon(i, size).color(c)
}
/// A scrolling column that takes the remaining space.
pub fn scroll(key: &str) -> El {
    pane(key).grow(1.0)
}
/// Goes with several virtual lists in one window, a board for one. Rune (fe9b5cf) skips what did not
/// change between two frames, and looks up virtual lists there as if their nodes stood in the order
/// they were made. After a list, a board and a list again they do not. A debug build then stops with
/// "clean span own mismatch" (keep_scan.rs:526), a release build may keep an old picture. While
/// anything in the window asks for its place on the screen, Rune looks at every node instead.
pub fn several_lists() -> El {
    el().absolute(0.0, 0.0)
        .size(0.0, 0.0)
        .inert()
        .screen_box(true)
}
/// A scrolling column that keeps its own size. `grow(0.0)` would also zero its basis.
pub fn pane(key: &str) -> El {
    col()
        .key(key)
        .min_h(0.0)
        .min_w(0.0)
        .scroll(ScrollSpec::default())
}

// ── Glyphs ─────────────────────────────────────────────────────────────────
pub fn status(t: &Tokens, s: St) -> Option<Status> {
    match s {
        St::Needs => Some(t.needs),
        St::Working => Some(t.working),
        St::Blocked => Some(t.blocked),
        St::Done => Some(t.done),
        St::Todo | St::Backlog => None,
    }
}
/// Status ring, 14 × 14. The shape carries the state without color.
pub fn ring(t: &Tokens, s: St) -> El {
    let c = status(t, s).map_or(t.idle, |s| s.glyph);
    let g = match s {
        St::Needs => &icons::RING_NEEDS,
        St::Working => &icons::RING_WORKING,
        St::Blocked => &icons::RING_BLOCKED,
        St::Todo => &icons::RING_TODO,
        St::Backlog => &icons::RING_BACKLOG,
        St::Done => return disc(t, c, &icons::DISC_CHECK).role("image").label("Done"),
    };
    ic(g, 14.0, c).role("image").label(s.name())
}
fn disc(t: &Tokens, c: Color, mark: &'static Icon) -> El {
    el().size(14.0, 14.0)
        .child(ic(&icons::DISC, 14.0, c))
        .child(ic(mark, 14.0, t.check).absolute(0.0, 0.0))
}
/// The ring of an issue. Canceled work sits in Done as a gray disc with a cross.
pub fn issue_ring(t: &Tokens, i: &Issue) -> El {
    if i.canceled() {
        disc(t, t.idle, &icons::DISC_CROSS)
            .role("image")
            .label("Canceled")
    } else {
        ring(t, i.st)
    }
}
pub fn prio(t: &Tokens, p: u8) -> El {
    let bars = |on: &'static Icon, off: Option<&'static Icon>| {
        let mut e = el().size(16.0, 16.0).child(ic(on, 16.0, t.ink2));
        if let Some(o) = off {
            e = e.child(ic(o, 16.0, t.line2).absolute(0.0, 0.0));
        }
        e
    };
    let e = match p {
        4 => el()
            .size(16.0, 16.0)
            .child(
                el().absolute(1.5, 1.5)
                    .size(13.0, 13.0)
                    .radius(3.5)
                    .fill(t.needs.solid),
            )
            .child(ic(&icons::PRIO_MARK, 16.0, t.on).absolute(0.0, 0.0)),
        3 => bars(&icons::PRIO_ON_3, None),
        2 => bars(&icons::PRIO_ON_2, Some(&icons::PRIO_OFF_2)),
        1 => bars(&icons::PRIO_ON_1, Some(&icons::PRIO_OFF_1)),
        _ => ic(&icons::PRIO_NONE, 16.0, t.idle),
    };
    e.role("image").label(PRIORITY[p.min(4) as usize])
}
/// Project identity: a square, never a round dot.
pub fn bead(t: &Tokens, b: Bead) -> El {
    el().size(8.0, 8.0).radius(2.5).fill(t.bead(b))
}
pub fn bead16(t: &Tokens, b: Bead) -> El {
    el().size(16.0, 16.0)
        .items_center()
        .justify_center()
        .child(bead(t, b))
}
pub fn project_bead(s: &State, id: &str) -> El {
    s.db.project(id).map_or_else(el, |p| bead(&s.t, p.bead))
}
pub fn dot(size: f32, c: Color) -> El {
    el().size(size, size).radius(size / 2.0).fill(c)
}
pub fn health_dot(t: &Tokens, h: Health) -> El {
    let e = match h {
        Health::On => dot(6.0, t.done.glyph),
        Health::Risk => dot(6.0, t.blocked.glyph),
        Health::Off => dot(6.0, t.needs.glyph),
        Health::Unknown => el().size(6.0, 6.0).radius(3.0).border(1.5, t.idle),
    };
    e.role("image").label(h.name())
}
/// Marks the row the keyboard is on. The parent row is at least 36 high.
pub fn tick(t: &Tokens) -> El {
    el().pin(Some(0.0), Some(8.0), None, Some(8.0))
        .w(2.0)
        .radius(1.0)
        .fill(t.accent.mark)
        .inert()
}
pub fn health_ink(t: &Tokens, h: Health) -> Color {
    match h {
        Health::On => t.done.ink,
        Health::Risk => t.blocked.ink,
        Health::Off => t.needs.ink,
        Health::Unknown => t.ink3,
    }
}
pub fn diamond(t: &Tokens, reached: bool, size: f32) -> El {
    if reached {
        return ic(&icons::DIAMOND_FULL, size, t.ink);
    }
    // Filled inside, so a bar's edge never runs through a mark that sits on it.
    el().size(size, size)
        .child(ic(&icons::DIAMOND_FULL, size, t.plate))
        .child(ic(&icons::DIAMOND, size, t.ink).absolute(0.0, 0.0))
}
/// Share of issues done, always beside the words.
pub fn progress_ring(t: &Tokens, done: usize, total: usize) -> El {
    let (track, ink) = (t.line2, t.ink2);
    let v = if total == 0 {
        0.0
    } else {
        done as f32 / total as f32
    };
    let arc = |from: f32, to: f32| {
        // Polyline fine enough for a 12 pt circle at any scale.
        let n = 48;
        (0..=n)
            .map(|k| {
                let a = (from + (to - from) * k as f32 / n as f32) * std::f32::consts::TAU
                    - std::f32::consts::FRAC_PI_2;
                format!(
                    "{}{:.3} {:.3}",
                    if k == 0 { "M" } else { "L" },
                    8.0 + 6.0 * a.cos(),
                    8.0 + 6.0 * a.sin()
                )
            })
            .collect::<String>()
    };
    let mut shape = Shape::new().stroke_svg(&arc(0.0, 1.0), 2.0, rune::LineCap::Butt, track);
    if v > 0.0 {
        shape = shape.stroke_svg(&arc(0.0, v), 2.0, rune::LineCap::Round, ink);
    }
    rune::canvas(shape).size(16.0, 16.0)
}
/// How far a contact is: a ring that fills up, then the two ways it ends.
pub fn stage_mark(t: &Tokens, s: Stage) -> El {
    let e = match s {
        Stage::Won => ring(t, St::Done),
        Stage::Lost => disc(t, t.idle, &icons::DISC_CROSS),
        open => {
            return progress_ring(t, open as usize, 3)
                .role("image")
                .label(s.name());
        }
    };
    row()
        .size(16.0, 16.0)
        .items_center()
        .justify_center()
        .child(e.role("image").label(s.name()))
}
pub fn glyph(s: &State, g: &Glyph) -> Option<El> {
    let t = &s.t;
    Some(match g {
        Glyph::None => return None,
        Glyph::Icon(i) => ic(i, 16.0, t.ink3),
        Glyph::Ring(st) => ring(t, *st),
        Glyph::Stage(x) => stage_mark(t, *x),
        Glyph::Prio(p) => prio(t, *p),
        Glyph::Badge(w) => badge(s, w),
        Glyph::Bead(b) => bead16(t, *b),
    })
}

// ── Badges ─────────────────────────────────────────────────────────────────
/// Person: circle, one letter. Agent: square, two letters.
pub fn badge(s: &State, who: &str) -> El {
    badge_sized(s, who, 18.0)
}
pub fn badge_sized(s: &State, who: &str, size: f32) -> El {
    let t = &s.t;
    let (human, short, name) = match s.db.person(who) {
        Some(w) => (w.human, w.short.as_str(), w.name.as_str()),
        None => (true, "–", "Nobody"),
    };
    let large = size > 20.0;
    let font = TextStyle::new(if large { 12.0 } else { 9.5 }, 600.0)
        .lh(if large { 14.0 } else { 11.0 })
        .tracking(if human { 0.0 } else { -0.19 });
    let radius = match (human, large) {
        (true, _) => size / 2.0,
        (_, true) => 7.0,
        _ => 5.0,
    };
    el().size(size, size)
        .items_center()
        .justify_center()
        .radius(radius)
        .fill(t.plate)
        .border(1.0, t.line2)
        .child(txt(short, font, t.ink2))
        .role("image")
        .label(if human {
            name.to_string()
        } else {
            format!("{name} (agent)")
        })
}
/// "Draft" stands where the number will be.
pub fn draft_badge(t: &Tokens) -> El {
    row()
        .h(18.0)
        .items_center()
        .px(5.0)
        .radius(4.0)
        .border(1.0, t.line2)
        .child(txt("Draft", KEY, t.ink2))
}
pub fn number(t: &Tokens, i: &Issue, style: TextStyle, c: Color) -> El {
    if i.draft {
        draft_badge(t)
    } else {
        let e = txt(i.number(), num(style), c);
        if style.size < BODY.size { low(e) } else { e }
    }
}

// ── Controls ───────────────────────────────────────────────────────────────
pub enum Cap<'a> {
    T(&'a str),
    I(&'static Icon),
}
pub fn cap(t: &Tokens, c: Cap, on_solid: bool) -> El {
    let (ink, line) = if on_solid {
        (t.on, t.on_line)
    } else {
        (t.ink3, t.line)
    };
    let e = row()
        .h(18.0)
        .min_w(18.0)
        .px(5.0)
        .items_center()
        .justify_center()
        .radius(4.0)
        .border(1.0, line);
    match c {
        Cap::T(s) => e.child(txt(s, KEY, ink)),
        Cap::I(i) => e.child(ic(i, 10.0, ink)),
    }
}
/// Key caps written as in the shortcut table: "cmd", "ret", "shift V", or plain keys.
pub fn caps(t: &Tokens, keys: &str) -> Vec<El> {
    let pair = |i, k| {
        row()
            .h(18.0)
            .px(4.0)
            .gap(1.0)
            .items_center()
            .radius(4.0)
            .border(1.0, t.line)
            .child(ic(i, 10.0, t.ink3))
            .child(txt(k, KEY, t.ink3))
    };
    match keys {
        "" => vec![],
        "cmd" if cfg!(target_os = "macos") => vec![pair(&icons::CMD, "K")],
        "cmd" => vec![cap(t, Cap::T("Ctrl K"), false)],
        "copy" if cfg!(target_os = "macos") => vec![pair(&icons::CMD, "C")],
        "copy" => vec![cap(t, Cap::T("Ctrl C"), false)],
        "Shift V" if cfg!(target_os = "macos") => vec![pair(&icons::SHIFT, "V")],
        "Shift V" => vec![cap(t, Cap::T("Shift V"), false)],
        "ret" => vec![cap(t, Cap::I(&icons::REPLY), false)],
        k => k.split(' ').map(|k| cap(t, Cap::T(k), false)).collect(),
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Secondary,
    Quiet,
    Primary,
}
pub fn focusable(e: El, t: &Tokens) -> El {
    e.focus_ring(2.0, 1.0, t.accent.mark)
}
/// 28 high button with optional icon and key cap.
pub fn button(
    t: &Tokens,
    kind: Kind,
    icon_: Option<&'static Icon>,
    label: &str,
    keys: &str,
    act: Act,
) -> El {
    button_press(t, kind, icon_, label, keys, on(act))
}

pub(super) fn button_press(
    t: &Tokens,
    kind: Kind,
    icon_: Option<&'static Icon>,
    label: &str,
    keys: &str,
    press: impl Fn(&mut State, &mut rune::Tx) + 'static,
) -> El {
    let (ink, glyph) = match kind {
        Kind::Primary => (t.on, t.on),
        Kind::Secondary => (t.ink, t.ink2),
        Kind::Quiet => (t.ink2, t.ink2),
    };
    let mut e = motion::press(row())
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(6.0);
    e = match kind {
        Kind::Primary => e.fill(t.accent.solid).hover_fill(t.accent.hover),
        Kind::Secondary => e.fill(t.control).border(1.0, t.line2).hover_fill(t.hover),
        Kind::Quiet => e.hover_fill(t.hover),
    };
    if let Some(i) = icon_ {
        e = e.child(ic(i, 14.0, glyph));
    }
    e = e.child(txt(label, MEDIUM, ink));
    if kind == Kind::Primary && keys == "ret" {
        e = e.child(cap(t, Cap::I(&icons::REPLY), true));
    } else {
        e = e.children(caps(t, keys));
    }
    focusable(e.role("button").label(label).on_press(press), t)
}
/// 22 high, inside a row or card. Only "Approve" on drafts.
pub fn micro(t: &Tokens, label: &str, name: String, act: Act) -> El {
    let e = motion::press(row())
        .h(22.0)
        .px(8.0)
        .items_center()
        .radius(6.0)
        .fill(t.control)
        .border(1.0, t.line2)
        .hover_fill(t.hover)
        .child(txt(label, META_M, t.ink));
    focusable(e.role("button").label(name).on_press(on(act)), t)
}
/// Quiet action in a table row or header. No edge at all, a fill under the pointer.
pub fn ghost(t: &Tokens, label: &str, c: Color, act: Act) -> El {
    let e = motion::press(row())
        .h(24.0)
        .px(8.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .child(txt(label, META_M, c));
    focusable(e.role("button").label(label).on_press(on(act)), t)
}
pub fn icon_button(t: &Tokens, i: &'static Icon, name: &str, act: Act) -> El {
    let e = motion::press(el())
        .size(28.0, 28.0)
        .radius(6.0)
        .items_center()
        .justify_center()
        .hover_fill(t.hover)
        .hover_group()
        .child(ic(i, 16.0, t.ink3).group_color(t.ink));
    let e = e.role("button").label(name);
    focusable(tip(e, name).on_press(on(act)), t)
}
/// The tooltip of "New issue, C": the words, then the keys as caps.
pub fn tip(e: El, name: &str) -> El {
    let (words, keys) = name.rsplit_once(", ").unwrap_or((name, ""));
    e.help(words)
        .help_keys(keys.split(' ').filter(|k| !k.is_empty()))
}
/// A text action in tables and headers.
pub fn link(t: &Tokens, label: &str, c: Color, act: Act) -> El {
    let e = row()
        .radius(4.0)
        .hover_group()
        .child(txt(label, MEDIUM, c).group_color(t.ink));
    focusable(e.role("button").label(label).on_press(on(act)), t)
}
/// 28 high segmented control: one edge around all parts, a fill behind the active one, never accent.
pub fn segment(t: &Tokens, name: &str, parts: Vec<(Option<El>, String, bool, Act)>) -> El {
    parts_of(t, name, parts, true).h(28.0)
}
/// The same with icons only. Their names are read out and shown under the pointer.
pub fn segment_icons(t: &Tokens, name: &str, parts: Vec<(Option<El>, String, bool, Act)>) -> El {
    parts_of(t, name, parts, false).h(28.0)
}
/// The same where it may have less room than its parts need. They go on in a second line.
pub fn segments(t: &Tokens, name: &str, parts: Vec<(Option<El>, String, bool, Act)>) -> El {
    parts_of(t, name, parts, true)
        .py(2.0)
        .max_w_full()
        .flex_wrap()
}
fn parts_of(
    t: &Tokens,
    name: &str,
    parts: Vec<(Option<El>, String, bool, Act)>,
    words: bool,
) -> El {
    row()
        .px(2.0)
        .gap(2.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line2)
        .role("radiogroup")
        .label(name)
        .children(parts.into_iter().map(|(g, label, active, act)| {
            let mut e = row().h(22.0).px(9.0).gap(6.0).items_center().radius(3.0);
            e = if active {
                e.fill(t.selected)
            } else {
                e.hover_fill(t.hover).held(t.pressed)
            };
            if let Some(g) = g {
                e = e.child(g);
            }
            let c = if active { t.ink } else { t.ink3 };
            e = if words {
                e.child(txt(&label, num(MEDIUM), c))
            } else {
                e.help(&*label)
            };
            focusable(
                e.role("radio")
                    .checked(active)
                    .label(label)
                    .on_press(on(act)),
                t,
            )
        }))
}
pub fn checkbox(t: &Tokens, checked: bool) -> El {
    let e = el()
        .size(14.0, 14.0)
        .radius(4.0)
        .items_center()
        .justify_center();
    if checked {
        e.fill(t.accent.solid).child(ic(&icons::TICK, 10.0, t.on))
    } else {
        e.border(1.5, t.idle)
    }
}
/// Issue label, gray and without a dot.
pub fn tag(t: &Tokens, s: &str) -> El {
    row()
        .h(18.0)
        .px(5.0)
        .items_center()
        .radius(4.0)
        .fill(t.plate)
        .child(low(cut(s, META, t.ink3)))
}
pub fn pr_chip(t: &Tokens, n: u32, st: PrState, words: bool) -> El {
    let i = if st == PrState::Merged {
        &icons::MERGED
    } else {
        &icons::PR
    };
    let mut e = row()
        .h(22.0)
        .px(7.0)
        .gap(5.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line2)
        .child(ic(i, 12.0, t.ink2))
        .child(low(txt(format!("#{n}"), num(META), t.ink2)));
    if words {
        e = e.child(low(txt(st.name(), META, t.ink2)));
    }
    e
}
/// Ring, ID, title. Shows the live status wherever it stands.
pub fn issue_chip(s: &State, id: &str, title: bool) -> El {
    let t = &s.t;
    let Some(i) = s.db.issue(id) else { return el() };
    let mut e = row()
        .h(24.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .border(1.0, t.line2)
        .hover_fill(t.hover)
        .max_w_full()
        .child(issue_ring(t, i))
        .child(number(t, i, MEDIUM, t.ink));
    if title {
        e = e.child(cut(&i.title, MEDIUM, t.ink)).min_w(0.0).shrink();
    }
    focusable(
        e.role("button")
            .label(format!("{} {}", i.number(), i.title))
            .on_press(on(Act::Open(id.into()))),
        t,
    )
}
/// Border, focus halo and padding around a text input.
pub fn field(t: &Tokens, input: El, focused: bool) -> El {
    let e = row()
        // A click beside the text goes into the text too.
        .role("textbox")
        .min_h(36.0)
        .pl(12.0)
        .pr(8.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(t.field);
    let e = if focused {
        e.border(1.0, t.accent.mark)
            .outline(3.0, 0.0, t.accent.tint)
    } else {
        e.border(1.0, t.line2)
    };
    motion::still(e.child(input.grow(1.0).min_w(0.0)))
}

// ── Surfaces ───────────────────────────────────────────────────────────────
/// The 1 pt specular line along the top edge of a glass pane. Draws nothing in other themes.
pub fn sheen(t: &Tokens, e: El) -> El {
    if !t.glass() {
        return e;
    }
    e.child(
        el().pin(Some(10.0), Some(0.0), Some(10.0), None)
            .h(1.0)
            .linear_gradient(std::f32::consts::FRAC_PI_2, t.specular())
            .inert(),
    )
}
/// Fill, edge, blur, top light and shadow of everything that floats.
pub fn overlay(t: &Tokens, e: El) -> El {
    let mut e = e.fill(t.overlay).border(1.0, t.line2).radius(12.0);
    if t.glass() {
        e = e.backdrop_blur(t.overlay_blur());
    }
    for s in t.overlay_shadow() {
        e = e.box_shadow(s);
    }
    e
}
/// A surface that floats above others without being a dialog: a press, a wheel turn or the pointer
/// on it reaches nothing below. Only its own buttons act.
pub fn solid(e: El) -> El {
    // With `hit` alone Rune still lets a press through.
    e.hit().on_hover(|_: &mut State| {})
}
/// 44 high header: title, divider and tabs, tools on the right.
pub fn header(t: &Tokens, title: &str, tabs: Vec<(String, bool, Act)>, tools: Vec<El>) -> El {
    header_in(t, title, tabs, tools, f32::MAX)
}
/// The same where people name the tabs. `room` is what is left for them, about.
pub fn header_in(
    t: &Tokens,
    title: &str,
    tabs: Vec<(String, bool, Act)>,
    tools: Vec<El>,
    room: f32,
) -> El {
    let mut e = head(t)
        .pr(16.0)
        .child(txt(title, BOLD, t.ink).role("heading"));
    if !tabs.is_empty() {
        e = e.children(tab_strip(t, tabs, room));
    }
    e.child(gap()).children(tools)
}
/// The divider and the tabs of a header. Long names end with an ellipsis. With so many of them in
/// `room` that nothing of a name would be left, they keep their width and are reached sideways.
pub fn tab_strip(t: &Tokens, tabs: Vec<(String, bool, Act)>, room: f32) -> [El; 2] {
    // A name wider than `LONG` may shrink, and to be worth reading it needs `LEAST`.
    const LONG: f32 = 80.0;
    const LEAST: f32 = 64.0;
    let wide = |l: &str| rune::text::measure(l, &[], MEDIUM, None).0.ceil() + 18.0;
    let long = |l: &str| wide(l) > LONG;
    let least = tabs.iter().map(|x| match &x.0 {
        l if long(l) => LEAST + 2.0,
        l => wide(l) + 2.0,
    });
    let many = least.sum::<f32>() > room;
    let mut strip = row().gap(2.0).py(4.0);
    if many || tabs.iter().any(|x| long(&x.0)) {
        strip = strip.min_w(0.0).shrink();
    }
    let strip = if many {
        strip.key("tabs").scroll_x()
    } else {
        strip.key("tabs").clip_x()
    };
    [
        el().size(1.0, 16.0).ml(6.0).mr(2.0).fill(t.line2),
        strip.children(tabs.into_iter().map(|(l, active, act)| {
            let mut x = row().h(26.0).px(9.0).items_center().radius(6.0);
            if !many && long(&l) {
                x = x.min_w(0.0).shrink();
            }
            let x = if active {
                x.fill(t.selected)
            } else {
                x.hover_fill(t.hover).held(t.pressed)
            };
            let c = if active { t.ink } else { t.ink3 };
            focusable(
                x.child(cut(&l, MEDIUM, c))
                    .role("tab")
                    .checked(active)
                    .label(l)
                    .on_press(on(act)),
                t,
            )
        })),
    ]
}
pub fn head(t: &Tokens) -> El {
    row()
        .h(44.0)
        .window_drag()
        .pl(16.0)
        .pr(10.0)
        .gap(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
}
/// Handles stay in one piece when a line wraps: their hyphens become non-breaking ones.
pub fn whole(s: &State, text: &str) -> String {
    s.db.who
        .iter()
        .filter(|w| !w.human && w.name.contains('-') && text.contains(&w.name))
        .fold(text.to_string(), |t, w| {
            t.replace(&w.name, &w.name.replace('-', "\u{2011}"))
        })
}
/// Agents write Markdown. A row in a list has room for a few words, so the signs around bold words and
/// before a heading go. Only for a glance: whoever agrees to a text sees it as it is.
pub fn glance(text: &str) -> String {
    let marks = text.len() - text.trim_start_matches('#').len();
    let heading = text[marks..].strip_prefix(' ');
    let mut rest = heading.filter(|_| (1..=6).contains(&marks)).unwrap_or(text);
    let mut out = String::new();
    while let Some(at) = rest.find("**") {
        let before = rest[..at].chars().next_back();
        let before = before.or_else(|| out.chars().next_back());
        let after = &rest[at + 2..];
        // "2**10**2" is no bold word, and neither is a part of "src/**/*.rs and dist/**/*.js".
        let end = after.find("**").filter(|end| {
            let (word, next) = (&after[..*end], after[end + 2..].chars().next());
            !word.is_empty()
                && word.trim() == word
                && before.is_none_or(|c| c.is_whitespace() || "(\"'„“‚‘".contains(c))
                && next.is_none_or(|c| c.is_whitespace() || ".,:;!?)\"'“”‘’".contains(c))
        });
        out.push_str(&rest[..at]);
        match end {
            Some(end) => {
                out.push_str(&after[..end]);
                rest = &after[end + 2..];
            }
            None => {
                out.push_str("**");
                rest = after;
            }
        }
    }
    let all = out + rest;
    all.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Table screens: flush with the header's title, 8 beside the rows, which pad 8 themselves.
pub fn tables(key: &str) -> (El, El) {
    (
        scroll(key),
        col().w_full().max_w(1400.0).px(8.0).pt(12.0).pb(64.0),
    )
}
/// Title line above a table, on the same left edge as its cells.
pub fn table_title(t: &Tokens, title: &str) -> El {
    row()
        .min_h(40.0)
        .px(8.0)
        .gap(8.0)
        .items_center()
        .child(txt(title, BOLD, t.ink).role("heading"))
}
pub fn empty(t: &Tokens, title: &str, body: &str, more: Option<El>) -> El {
    col()
        .w_full()
        .py(96.0)
        .items_center()
        .child(txt(title, LEAD, t.ink))
        .child(
            para(body, BODY, t.ink3)
                .align(rune::Align::Center)
                .max_w(320.0),
        )
        .children(more.map(|m| m.mt(6.0)))
}
/// Table head cells and rows share these widths. Zero means "take the rest", below 1 is a share of
/// what the fixed columns leave.
pub fn table_head(t: &Tokens, cells: &[(&str, f32)]) -> El {
    row()
        .h(27.0)
        .px(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .children(cells.iter().enumerate().map(|(n, (c, w))| {
            let e = cell(*w, row().child(txt(*c, META, t.ink3)));
            // The last column is right-aligned, like its values.
            if n + 1 == cells.len() {
                e.pr(0.0).justify_end()
            } else {
                e
            }
        }))
}
pub fn cell(w: f32, e: El) -> El {
    let e = e.items_center().gap(8.0).pr(12.0);
    if w == 0.0 {
        e.grow(1.0).min_w(0.0)
    } else if w < 1.0 {
        e.grow(w * 10.0).w(0.0).min_w(0.0)
    } else {
        e.w(w)
    }
}
pub fn table_row(t: &Tokens) -> El {
    row()
        .h(45.0)
        .px(8.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
}
