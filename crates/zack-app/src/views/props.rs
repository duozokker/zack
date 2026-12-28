//! Properties in the inspector, and the window that changes them.
use super::inspector::{line, section};
use super::motion;
use super::overlays::close;
use super::palette::keycaps;
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::props::{self, Choice, Do, Has, Kind, Link, Mark, Sheet};
use crate::state::{Act, Overlay, State};
use rune::{Align, Color, El, Icon, ScrollSpec, Side as Edge, Tx, col, el, row, text_input};
use zack_proto::when;

/// Three quarters full: done, except for somebody's look at it.
static RING_REVIEW: Icon = Icon {
    name: "ring-review",
    view: 14.0,
    body: r##"<circle cx="7" cy="7" r="5.75" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M7 3.5A3.5 3.5 0 1 1 3.5 7H7Z" fill="currentColor"/>"##,
};

fn icon_of(name: &str) -> &'static Icon {
    match name {
        "plus" => &icons::PLUS,
        "tag" => &icons::TAG,
        "signal" => &icons::SIGNAL,
        "user" => &icons::USER,
        "users" => &icons::USERS,
        "project" => &icons::PROJECT,
        "calendar" => &icons::CALENDAR,
        "milestone" => &icons::MILESTONE,
        "cycle" => &icons::CYCLE,
        "lock" => &icons::LOCK,
        "sub" => &icons::SUB,
        "block" => &icons::BLOCK,
        "copy" => &icons::COPY,
        _ => &icons::RIGHT,
    }
}
fn open(kind: Kind, i: &Issue) -> Act {
    Act::Props(Do::Open(kind, vec![i.id.clone()]))
}
/// The ring of a status somebody can choose. Review and canceled have one of their own.
fn stored_ring(s: &State, st: Stored) -> El {
    let t = &s.t;
    match st {
        Stored::InReview => ic(&RING_REVIEW, 14.0, t.working.glyph)
            .role("image")
            .label("In review"),
        Stored::Canceled => issue_ring(t, &Issue::new("", "", st)),
        st => ring(t, st.plain()),
    }
}

// ── In the inspector ───────────────────────────────────────────────────────

/// The row of chips under the title: only what is set, then a `+` for the rest.
pub fn chips(s: &State, i: &Issue) -> El {
    let t = &s.t;
    // What a draft has is settled with its yes or no.
    let chip = |key: &str, name: &str, mark: Option<El>, text: &str, ink: Color, kind: Kind| {
        let e = row()
            .h(26.0)
            .px(9.0)
            .gap(6.0)
            .items_center()
            .radius(6.0)
            .border(1.0, t.line)
            .max_w_full()
            .min_w(0.0)
            .children(mark)
            .child(cut(text, META_M, ink))
            .key(format!("prop-{key}"))
            .label(format!("{name}: {text}"));
        if i.draft {
            return e;
        }
        let e = e.hover_fill(t.hover).role("button");
        focusable(e.on_press(on(open(kind, i))), t)
    };
    let small = |g: &'static Icon| Some(ic(g, 14.0, t.ink3));
    let review = i.stored == Stored::InReview && i.st == St::Working;
    let (mark, name) = if i.canceled() {
        (issue_ring(t, i), "Canceled")
    } else if review {
        (stored_ring(s, i.stored), props::word(i.stored))
    } else {
        (issue_ring(t, i), i.st.name())
    };
    let mut e = row().flex_wrap().gap(6.0).child(chip(
        "Status",
        "Status",
        Some(mark),
        name,
        t.ink2,
        Kind::Status,
    ));
    if i.prio > 0 {
        let name = PRIORITY[i.prio.min(4) as usize];
        e = e.child(chip(
            "Priority",
            "Priority",
            Some(prio(t, i.prio)),
            name,
            t.ink2,
            Kind::Priority,
        ));
    }
    if !i.who.is_empty() {
        let (mark, name) = (badge(s, &i.who), s.db.name(&i.who));
        e = e.child(chip(
            "Who",
            "Assigned to",
            Some(mark),
            name,
            t.ink2,
            Kind::Who,
        ));
    }
    if let Some(p) = s.db.project(&i.project) {
        let mark = Some(bead(t, p.bead));
        e = e.child(chip(
            "Project",
            "Project",
            mark,
            &p.name,
            t.ink2,
            Kind::Project,
        ));
    }
    if let Some(d) = &i.due {
        let (name, ink) = if s.overdue(i) {
            ("Overdue since", t.needs.ink)
        } else {
            ("Due", t.ink2)
        };
        let mark = small(&icons::CALENDAR);
        e = e.child(chip("Due", name, mark, &d.label, ink, Kind::Due));
    }
    if !i.labels.is_empty() {
        let mark = small(&icons::TAG);
        let names = i.labels.join(", ");
        e = e.child(chip("Labels", "Labels", mark, &names, t.ink2, Kind::Labels));
    }
    let milestone = s.db.project(&i.project).and_then(|p| {
        let mut all = p.ms.iter().chain(&p.undated);
        all.find(|m| m.id == i.milestone)
    });
    if let Some(m) = milestone {
        let mark = small(&icons::MILESTONE);
        e = e.child(chip(
            "Milestone",
            "Milestone",
            mark,
            &m.name,
            t.ink2,
            Kind::Milestone,
        ));
    }
    if let Some(c) = s.db.cycles.iter().find(|c| c.id == i.cycle) {
        let mark = small(&icons::CYCLE);
        e = e.child(chip("Cycle", "Cycle", mark, &c.name, t.ink2, Kind::Cycle));
    }
    if i.private {
        let mark = small(&icons::LOCK);
        let c = chip(
            "Private",
            "Visible to",
            mark,
            "Private",
            t.ink2,
            Kind::Private,
        );
        e = e.child(c.help("Only you can see this"));
    }
    if !i.draft {
        let plus = el()
            .size(26.0, 26.0)
            .radius(6.0)
            .items_center()
            .justify_center()
            .hover_fill(t.hover)
            .hover_group()
            .child(ic(&icons::PLUS, 14.0, t.ink3).group_color(t.ink))
            .key("prop-more")
            .role("button")
            .label("Add a property")
            .help("Add a property");
        e = e.child(focusable(plus.on_press(on(open(Kind::More, i))), t));
    }
    col().mt(14.0).gap(8.0).child(e).children(runs_out(s, i))
}

/// Backlog nobody confirms goes away. Said shortly before, not all the time.
fn runs_out(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    let text = match s.runs_out(i)? {
        0 => "Canceled today".to_string(),
        1 => "Canceled tomorrow".into(),
        n => format!("Canceled in {n} days"),
    };
    let e = row()
        .key("runs-out")
        .gap(8.0)
        .items_center()
        .child(ic(&icons::CLOCK, 14.0, t.ink3))
        .child(txt(text, num(BODY), t.ink2));
    Some(if s.keeps_alive(i) {
        let act = Act::Props(Do::Keep(vec![i.id.clone()]));
        e.child(ghost(t, "Keep 7 days", t.ink, act).key("keep"))
    } else {
        e
    })
}

/// The issues inside this one, and those it depends on.
pub fn subs(s: &State, i: &Issue) -> Option<El> {
    let (a, b) = (children(s, i), relations(s, i));
    (a.is_some() || b.is_some()).then(|| {
        let e = col().key("subs");
        e.children(a.map(|a| a.key("children")))
            .children(b.map(|b| b.key("relations")))
    })
}

fn children(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    let adding = s.props.adding.as_ref() == Some(&i.id);
    let begun = s.begun(&i.id).filter(|_| !i.draft);
    if i.subs.is_empty() && !adding && begun.is_none() {
        return None;
    }
    let mut subs: Vec<&Issue> = i.subs.iter().filter_map(|x| s.db.issue(x)).collect();
    // As they were written down. One without a number is the newest.
    subs.sort_by_key(|x| x.id.trim_start_matches("Z-").parse().unwrap_or(u32::MAX));
    let done = subs.iter().filter(|x| x.st == St::Done).count();
    let note = if subs.is_empty() {
        String::new()
    } else {
        format!("{done} of {}", subs.len())
    };
    let mut e = section(s, "Sub-issues", &note).children(subs.iter().map(|x| {
        // With a key each, the field below keeps the focus when a line comes in above it.
        line(s, &x.id)
            .key(format!("sub-{}", x.id))
            .child(issue_ring(t, x))
            .child(number(t, x, BODY, t.ink3))
            .child(cut(&x.title, BODY, t.ink))
            .child(gap())
            .children((!x.who.is_empty()).then(|| badge(s, &x.who)))
    }));
    if i.draft {
        return Some(e);
    }
    let id = i.id.clone();
    e = e.child(if adding {
        let (add, left) = (id.clone(), id);
        let input = text_input(&s.props.sub, BODY)
            .key("sub-title")
            .label("New sub-issue")
            .placeholder("Title, Enter adds it", t.ink3)
            .color(t.ink)
            .on_edit(|s: &mut State| &mut s.props.sub)
            .on_input_change(|s: &mut State, _| s.keep_begun())
            .on_submit(move |s: &mut State, tx| {
                tx.instant();
                s.run(Act::Props(Do::AddSub(add.clone())), tx);
            })
            .on_focus_change(move |s: &mut State, on, _| {
                let mine = s.props.adding.as_ref() == Some(&left);
                // Left empty, it steps back to the quiet line. Typed text stays.
                if !on && mine && s.props.sub.text.trim().is_empty() {
                    s.props.adding = None;
                }
            });
        field(t, input, s.props.sub.focused)
            .key("sub-field")
            .mt(4.0)
    } else {
        let e = row()
            .key("sub-add")
            .h(32.0)
            .mx(-8.0)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .radius(6.0)
            .hover_fill(t.hover)
            .child(ic(&icons::PLUS, 14.0, t.ink3))
            .role("button");
        // A title somebody began here waits where it was typed.
        let e = match begun {
            Some(title) => e
                .label(format!("Go on with {title}, not added yet"))
                .child(cut(title, BODY, t.ink2))
                .child(gap())
                .child(txt("Not added yet", META, t.ink3)),
            None => e
                .label("Add sub-issue")
                .child(txt("Add sub-issue", BODY, t.ink3)),
        };
        focusable(e.on_press(on(Act::Props(Do::Adding(id)))), t)
    });
    Some(e)
}

fn relations(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    let me = || vec![i.id.clone()];
    let link = |link, from: Vec<String>, to: Vec<String>| Do::Relate {
        link,
        from,
        to,
        remove: true,
    };
    // A fixed name for the row, then what it says.
    let mut all: Vec<(&'static Icon, &str, &str, &Issue, Do)> = vec![];
    if let Some(x) = s.db.issue(&i.parent) {
        let act = Do::Parent(me(), String::new());
        all.push((&icons::SUB, "parent", "Part of", x, act));
    }
    for x in s.db.blockers(&i.id) {
        let act = link(Link::Blocks, vec![x.id.clone()], me());
        all.push((&icons::BLOCK, "blocked-by", "Blocked by", x, act));
    }
    for x in i.blocks.iter().filter_map(|x| s.db.issue(x)) {
        let act = link(Link::Blocks, me(), vec![x.id.clone()]);
        all.push((&icons::RIGHT, "blocks", "Blocks", x, act));
    }
    if let Some(x) = s.db.issue(&i.duplicate) {
        let act = link(Link::Duplicate, me(), vec![x.id.clone()]);
        all.push((&icons::COPY, "duplicate-of", "Duplicate of", x, act));
    }
    for x in s.db.issues.iter().filter(|x| x.duplicate == i.id) {
        let act = link(Link::Duplicate, vec![x.id.clone()], me());
        all.push((&icons::COPY, "duplicate", "Duplicate", x, act));
    }
    if all.is_empty() {
        return None;
    }
    let rows = all.into_iter().map(|(g, key, word, x, act)| {
        let name = format!("Remove “{word} {}”", x.id);
        let e = line(s, &x.id)
            .key(format!("relation-{key}-{}", x.id))
            .pr(2.0)
            .hover_group()
            .child(
                row()
                    .w(112.0)
                    .gap(6.0)
                    .items_center()
                    .child(ic(g, 14.0, t.ink3))
                    .child(cut(word, BODY, t.ink3)),
            )
            .child(issue_ring(t, x))
            .child(number(t, x, BODY, t.ink3))
            .child(cut(&x.title, BODY, t.ink).grow(1.0));
        if i.draft {
            return e;
        }
        // Quiet until somebody is at the line, by pointer or by key.
        e.child(
            icon_button(t, &icons::X, &name, Act::Props(act))
                .key(format!("unlink-{key}-{}", x.id))
                .group_opacity(0.0, 1.0),
        )
    });
    Some(section(s, "Relations", "").children(rows))
}

// ── The window ─────────────────────────────────────────────────────────────

/// The rows without scrolling, under a field.
const ROWS: f32 = 332.0;
/// And without one: enough for everything the `+` can offer.
const ALL: f32 = 460.0;
/// The menu in full. In a low window it scrolls.
const MENU: f32 = 720.0;

/// Right-click on `e`, and Shift F10 or the menu key on it: everything that can be done to `ids`.
pub fn menu(e: El, ids: impl Fn(&State) -> Vec<String> + 'static) -> El {
    e.on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
        s.pointer = !tx.by_keys();
        let ids = ids(s);
        s.run(Act::Props(Do::Menu(ids, [at.x, at.y])), tx);
    })
}

/// A list to choose from under the thing it changes, with a field when typing helps.
pub fn sheet(s: &State, size: (f32, f32), x: &Sheet) -> El {
    let t = &s.t;
    let list = s.choices(x);
    let chosen = s.chosen(x, &list);
    let menu = x.kind == Kind::Menu;
    // The selection and the open issue can be two different ones, so it says which it is for.
    let whom = props::what(&x.ids);
    let (title, whom) = match x.kind {
        Kind::Menu => (whom.as_str(), None),
        // A label is the same for all issues.
        Kind::Rename(_) => (x.title(), None),
        _ => (x.title(), Some(txt(&whom, num(META), t.ink3))),
    };
    let typing = x.field();
    // A window with a field keeps its width while the rows change with every letter.
    let wide: f32 = match x.kind {
        Kind::Parent | Kind::BlockedBy | Kind::Blocks | Kind::Duplicate => 380.0,
        _ => 280.0,
    };
    let mut e = col();
    if let Some(key) = typing {
        let input = text_input(&s.props.find, BODY)
            .key(key)
            .label(x.title())
            .placeholder(x.hint(), t.ink3)
            .color(t.ink)
            .autofocus()
            .on_edit(|s: &mut State| &mut s.props.find)
            .on_input_change(|s: &mut State, _| {
                s.keep_label();
                // The best hit is the one Enter takes.
                if let Some(Overlay::Props(x)) = &mut s.ov {
                    x.sel = None;
                }
            });
        e = e.child(
            row()
                .h(40.0)
                .px(12.0)
                .gap(8.0)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .child(input.grow(1.0).min_w(0.0))
                .children(whom),
        );
    } else {
        e = e.child(
            row()
                .px(12.0)
                .pt(10.0)
                .pb(2.0)
                .gap(8.0)
                .child(cut(title, META, t.ink3).grow(1.0))
                .children(whom),
        );
    }
    let rows = if list.is_empty() {
        vec![para(nothing(s, x), BODY, t.ink3).px(8.0).py(6.0)]
    } else {
        let mut n = 0;
        list.iter()
            .flat_map(|c| {
                n += 1;
                let sel = chosen.as_ref() == Some(&c.id);
                let line = c
                    .line
                    .then(|| hair(t.line).my(4.0).key(format!("above-{}", c.id)));
                let digit = (typing.is_none() && !menu && n < 10).then_some(n);
                line.into_iter().chain([choice(s, x, c, sel, digit)])
            })
            .collect()
    };
    let e = e.child(
        col()
            .key("choices")
            .padding(4.0)
            .max_h(match x.kind {
                Kind::Menu => MENU.min(size.1 - 120.0),
                _ if typing.is_some() => ROWS,
                _ => ALL,
            })
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .children(rows),
    );
    let anchor = x.anchor.clone();
    // The buttons of a selection sit inside its bar, and the bar is raised too.
    let gap = match anchor.as_str() {
        // As high as the bar itself.
        "bulk-more" => 4.0,
        a if a.starts_with("bulk-") => 12.0,
        _ => 4.0,
    };
    let corner = match anchor.starts_with("bulk-") {
        true => motion::Corner::BottomLeft,
        false => motion::Corner::TopLeft,
    };
    let e = col()
        .key("props-sheet")
        .w(wide.min(size.0 - 16.0))
        .child(motion::pop(s.pointer, e, corner));
    let e = overlay(t, e)
        .raise()
        .role("menu")
        .label(format!("{}, {}", x.title(), props::what(&x.ids)))
        .modal_tx(true, close)
        .on_layout_tx(move |s: &mut State, [x, y, _, h], tx| {
            // The menu may be too long for both sides of the pointer. Then it moves up.
            let y = if menu {
                y.min(size.1 - 8.0 - h).max(8.0)
            } else {
                y
            };
            if s.props.at.is_some() {
                s.props.top.get_or_insert([x, y]);
            } else {
                let row = anchor.clone();
                tx.read_layout(anchor.clone(), move |s: &mut State, at, tx| {
                    // The list still scrolls to its row. This runs again as soon as it is there.
                    if at.is_none() && s.lists_row(&row) {
                        return;
                    }
                    s.props.at = at;
                    s.props.top.get_or_insert([x, y]);
                    if at.is_none() {
                        // A key opened it, and the bar has no button for that or no room for it.
                        tx.read_layout("capsule", |s: &mut State, at, _| {
                            s.props.at = Some(at.unwrap_or([300.0, 120.0, 280.0, 0.0]));
                        });
                    }
                });
            }
        });
    let e = match (s.props.top, s.props.at) {
        // It opens with all its rows. Fewer are left with every letter, and the field stays put.
        (Some([x, y]), _) if menu || typing.is_some() => e
            .anchored_rect([x, y, 0.0, 0.0], Edge::Bottom, Align::Start, 0.0)
            .anchored_scope("capsule")
            .anchored_flip(false),
        // Of two raised ones either can be on top. The scope puts it above the selection's bar.
        (_, Some(at)) => e
            .anchored_rect(at, Edge::Bottom, Align::Start, gap)
            .anchored_scope("capsule"),
        _ => e.anchored(x.anchor.clone(), Edge::Bottom, Align::Start, gap),
    };
    // At the right edge it slides in, instead of jumping to the other side of the button.
    e.anchored_flip_align(false)
}

/// Says what to do when there is nothing to choose.
fn nothing(s: &State, x: &Sheet) -> &'static str {
    let text = s.props.find.text.trim();
    let typed = !text.is_empty();
    // Read as if it were long ago, a day that is over is a day too.
    let long_ago = chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap_or_default();
    match x.kind {
        Kind::Due if when::find(text, long_ago).is_some() => "That day is over",
        Kind::Due => "No day in that. Try friday or 9 jan",
        Kind::Labels => "No labels yet. Type a name to create one",
        Kind::Rename(_) => "Type the new name",
        _ if typed => "No issue like that",
        _ => "Nothing to choose",
    }
}

fn choice(s: &State, x: &Sheet, c: &Choice, sel: bool, digit: Option<usize>) -> El {
    let t = &s.t;
    let ink = match c.off {
        true => t.ink3,
        false if c.danger => t.needs.ink,
        false => t.ink,
    };
    let mark = match &c.mark {
        Mark::None => None,
        Mark::Icon(name) => Some(ic(icon_of(name), 16.0, t.ink3)),
        Mark::Status(st) => Some(stored_ring(s, *st)),
        Mark::Prio(p) => Some(prio(t, *p)),
        Mark::Badge(who) => Some(badge(s, who)),
        Mark::Bead(b) => Some(bead16(t, *b)),
        Mark::Issue(id) => s.db.issue(id).map(|i| {
            row()
                .gap(8.0)
                .items_center()
                .child(issue_ring(t, i))
                .child(number(t, i, BODY, t.ink3))
        }),
        // As wide as an icon, so the names stand in one line.
        Mark::Tick => Some(row().w(16.0).justify_center().child(match c.has {
            Has::Some => half(t),
            has => checkbox(t, has == Has::All),
        })),
    };
    let mark = mark.map(|m| if c.off { m.opacity(0.5) } else { m });
    // A reason is a sentence. It stands below, or it would leave no room for the name.
    let below = c.off && matches!(x.kind, Kind::Menu | Kind::More | Kind::Private);
    let mut e = row().px(8.0).gap(10.0).items_center().radius(6.0);
    e = if below { e.py(6.0) } else { e.h(32.0) };
    e = match (c.off, sel) {
        (true, _) => e,
        (_, true) => e.fill(t.selected),
        _ => e.hover_fill(t.hover),
    };
    e = e.children(mark);
    e = if below {
        let text = col().grow(1.0).w(0.0).min_w(0.0);
        e.child(
            text.child(cut(&c.text, BODY, ink))
                .child(para(&c.note, META, t.ink3)),
        )
    } else {
        e.child(cut(&c.text, BODY, ink).grow(1.0))
            .children((!c.note.is_empty()).then(|| txt(&c.note, num(META), t.ink3)))
    };
    if c.has == Has::All && c.mark != Mark::Tick {
        e = e.child(ic(&icons::CHECK, 14.0, t.ink3));
    } else if let Some(keys) = c.keys.filter(|_| !c.off) {
        e = e.child(row().gap(4.0).children(keycaps(t, keys)));
    } else if let Some(n) = digit.filter(|_| !c.off) {
        e = e.child(txt(n.to_string(), num(KEY), t.ink3));
    }
    let ticks = c.mark == Mark::Tick;
    if ticks {
        let act = Act::Props(Do::Open(Kind::Rename(c.id.clone()), x.ids.clone()));
        let more = icon_button(
            t,
            &icons::MORE,
            &format!("Rename {}, F2", c.text),
            act.clone(),
        );
        e = e
            .pr(2.0)
            .hover_group()
            .child(more.group_opacity(0.0, 1.0))
            .on_secondary_press(move |s: &mut State, _, tx| {
                s.pointer = true;
                s.run(act.clone(), tx);
            });
    }
    let label = if c.note.is_empty() {
        c.text.clone()
    } else {
        format!("{}, {}", c.text, c.note)
    };
    let e = e
        .key(format!("choice-{}", c.id))
        .role(if ticks {
            "menuitemcheckbox"
        } else {
            "menuitem"
        })
        .label(label);
    let e = match c.has {
        Has::Some => e.checked_mixed(),
        has => e.checked(has == Has::All),
    };
    if c.off {
        e.disabled(true)
    } else {
        let id = c.id.clone();
        e.on_press(move |s: &mut State, tx: &mut Tx| {
            s.pointer = !tx.by_keys();
            if tx.by_keys() {
                tx.instant();
            }
            props::pick(s, &id, tx);
        })
    }
}
/// Some of the issues have it: the same box with a dash.
fn half(t: &crate::theme::Tokens) -> El {
    el().size(14.0, 14.0)
        .radius(4.0)
        .items_center()
        .justify_center()
        .fill(t.accent.solid)
        .child(el().size(8.0, 1.5).radius(0.75).fill(t.on))
}
