//! All Issues and My Issues: list, board, filters, selection.
use super::lists;
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
use crate::state::lists::{Do, Over, Part};
use crate::state::{Act, Screen, State, props};
use crate::theme::Tokens;
use rune::{Cx, El, GrowthSpec, col, el, row};
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    let my = s.screen == Screen::My;
    let mut tools = lists::tools(s);
    let part = |i, name: &str, board| {
        let c = if s.board == board { t.ink } else { t.ink3 };
        (
            Some(ic(i, 14.0, c)),
            name.to_string(),
            s.board == board,
            Act::Board(board),
        )
    };
    if !s.is_archived() {
        tools.push(segment(
            t,
            "Layout",
            vec![
                part(&icons::LIST, "List", false),
                part(&icons::BOARD, "Board", true),
            ],
        ));
    }
    let title = if my {
        "My Issues"
    } else if s.is_archived() {
        "Archived issues"
    } else {
        "All Issues"
    };
    let mut top = head(t)
        .pr(16.0)
        .child(txt(title, BOLD, t.ink).role("heading"));
    if !my {
        let line = el().size(1.0, 16.0).ml(6.0).mr(2.0).fill(t.line2);
        top = top.child(line).child(lists::tabs(s));
    }
    let top = top.child(gap()).children(tools);
    let e = col().grow(1.0).min_h(0.0).child(top);
    if s.is_archived() {
        return e.child(lists::archived(s));
    }
    let mut e = e.children(lists::chips(s)).child(if s.board {
        board(s, cx.window_size().0)
    } else {
        // Another order starts at its top.
        let (group, sort) = s.how();
        scroll(&format!("issues-{group:?}-{sort:?}"))
            .role("listbox")
            .label("Issues")
            .pb(72.0)
            .child(groups(s, cx))
    });
    if !s.sel.is_empty() {
        e = e.child(capsule(s, cx.window_size().0));
    }
    e
}

/// Where the lists start below the window's top: the panel's margin and its header.
const BAR: f32 = 52.0;

/// Grouped rows, used by the issue lists, project pages and cycles.
pub fn groups(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    let height = cx.window_size().1;
    let all = s.arrange();
    if all.parts.iter().all(|p| p.1.is_empty()) {
        let sifted = !s.sieve().0.is_empty() || s.sieve().1.is_some();
        let clear = link(t, "Clear filters", t.ink2, Act::ClearFilter);
        return match (s.screen, &s.proj) {
            (Screen::My, _) if !sifted => {
                empty(t, "Nothing assigned to you", "Press C to add one.", None)
            }
            (Screen::Projects, _) => empty(t, "No issues yet", "Press C to add one.", None),
            _ => empty(t, "No issue matches", "", sifted.then_some(clear)),
        };
    }
    // One list for all groups: a list of its own per group would build a whole view of rows for
    // every group below the fold.
    let names: Rc<[String]> = all.parts.iter().map(|p| p.0.key()).collect();
    let (mut lines, mut heads, mut of) = (vec![], vec![], 0);
    for (n, (part, list)) in all.parts.iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(Line::Space(n));
        }
        if *part != Part::All {
            let stuck = sticks(s, cx, &format!("group-{}", names[n]), BAR);
            heads.push(lines.len());
            lines.push(Line::Head(n, stuck));
        }
        if !s.is_folded(part) {
            let places = list.iter().zip(of..);
            lines.extend(places.map(|(at, n)| Line::Issue(*at, n)));
            of += list.len();
        }
    }
    let tall: Rc<[f32]> = lines.iter().map(Line::height).collect();
    rows(
        "groups".into(),
        lines,
        names,
        of,
        36.0,
        move |s, line| match line {
            Line::Head(n, stuck) => {
                let (part, list) = &all.parts[*n];
                group_head(s, part, list.len(), stuck.then_some(height))
            }
            Line::Issue(at, _) => s.db.issues.get(*at).map_or_else(el, |i| issue_row(s, i)),
            Line::Space(_) => el().h(SPACE),
        },
    )
    .virtual_row_heights(move |_: &State, n| tall[n])
    .virtual_sticky_headers(heads)
}

/// What stands above a group: its mark and its name.
fn part_face(s: &State, part: &Part) -> (El, String) {
    let t = &s.t;
    let none = |i, name: &str| (ic(i, 14.0, t.ink3), name.to_string());
    match part {
        Part::Status(st) => (ring(t, *st), st.name().into()),
        Part::Priority(p) => (prio(t, *p), PRIORITY[*p as usize].into()),
        Part::Person(id) if id.is_empty() => none(&icons::USER, "Nobody"),
        Part::Person(id) => (badge(s, id), s.db.name(id).into()),
        Part::Project(id) => match s.db.project(id) {
            Some(p) => (bead16(t, p.bead), p.name.clone()),
            None => none(&icons::PROJECT, "No project"),
        },
        Part::Milestone(id) => match s.milestone(id) {
            Some(m) => {
                let reached = m.day < s.db.timeline.today && !m.date.is_empty();
                // Two projects may both have a "Launch".
                let same = |p: &&Project| p.ms.iter().chain(&p.undated).any(|x| x.id == *id);
                let home = s.db.projects.iter().find(same).map(|p| &p.name);
                let name = match home {
                    Some(p) if s.proj.is_none() => format!("{}, {p}", m.name),
                    _ => m.name.clone(),
                };
                (diamond(t, reached, 12.0), name)
            }
            None => none(&icons::CALENDAR, "No milestone"),
        },
        Part::All => (el(), String::new()),
    }
}

/// The header of a group. `stuck` is the window's height while the header covers rows on glass.
fn group_head(s: &State, part: &Part, count: usize, stuck: Option<f32>) -> El {
    let (mark, name) = part_face(s, part);
    let head = Head {
        key: format!("group-{}", part.key()),
        mark,
        name,
        count,
        fold: Act::Lists(Do::Fold(part.clone())),
    };
    let mut e = head.group(s, stuck, BAR, 40.0, s.is_folded(part));
    if lists::is_aimed(s, part) {
        e = e.fill(s.t.selected);
    }
    let over = Over::Part(part.clone());
    let e = lists::takes(e, move |_| over.clone());
    // How the list is grouped and sorted.
    actions::menu(e, |_| On::Nothing)
}

/// One line of a long list. An issue is its place in the database and its place in the list, a
/// group its place in [`Arranged::parts`](crate::state::lists::Arranged).
#[derive(Clone, Copy)]
enum Line {
    Head(usize, bool),
    Issue(usize, usize),
    Space(usize),
}
impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Head(..) => HEAD,
            Line::Issue(..) => 36.0,
            Line::Space(_) => SPACE,
        }
    }
}
const HEAD: f32 = 32.0;
/// The air above every group but the first.
const SPACE: f32 = 12.0;

/// A long list. Rune builds the lines in sight and half a view around them, so a key press costs
/// the same with fifty issues and with five thousand. `names` are the groups, `of` is how many
/// issues a screen reader hears.
fn rows(
    key: String,
    lines: Vec<Line>,
    names: Rc<[String]>,
    of: usize,
    height: f32,
    build: impl Fn(&State, &Line) -> El + 'static,
) -> El {
    let lines: Rc<[Line]> = lines.into();
    let (keys, places) = (lines.clone(), lines.clone());
    // One buffer for all names: this runs for every issue, in sight or not.
    let name = RefCell::new(String::new());
    col()
        .key(key)
        .growth(GrowthSpec::default())
        .virtual_rows_key_with(
            lines.len(),
            height,
            move |s: &State, n, emit| {
                let mut name = name.borrow_mut();
                name.clear();
                let _ = match keys[n] {
                    Line::Head(n, _) => write!(name, "group-{}", names[n]),
                    Line::Space(n) => write!(name, "space-{}", names[n]),
                    Line::Issue(at, _) => match s.db.issues.get(at) {
                        Some(i) => write!(name, "row-{}", i.id),
                        None => Ok(()),
                    },
                };
                emit(&name);
            },
            move |s: &State, n| build(s, &lines[n]),
        )
        // At the top a new line shows itself. Further down the list stays where you read.
        .scroll_anchor_off_top()
        .virtual_overscan(0.5, 0.25)
        .virtual_row_set_pos(move |n| match places[n] {
            Line::Issue(_, at) => Some((at + 1, Some(of))),
            _ => None,
        })
}

/// On glass only a header that sticks (or is about to) covers rows. Elsewhere the pane shows through.
pub(super) fn sticks(s: &State, cx: &mut Cx<State>, key: &str, bar: f32) -> bool {
    s.t.glass() && cx.window_layout_with(key, move |r| r[1] < bar + HEAD) == Some(true)
}
/// What stands above a group of a list, and above a column of a board.
pub(super) struct Head<N = &'static str> {
    pub key: String,
    pub mark: El,
    pub name: N,
    pub count: usize,
    pub fold: Act,
}
impl<N: AsRef<str>> Head<N> {
    /// `stuck` is the window's height while the header covers rows, see [`sticks`]. `bar` is where the
    /// list starts below the window's top, `left` lines the mark up with the rows.
    pub fn group(self, s: &State, stuck: Option<f32>, bar: f32, left: f32, folded: bool) -> El {
        let t = &s.t;
        let mut head = row()
            .h(HEAD)
            .pl(left)
            .pr(16.0)
            .gap(10.0)
            .items_center()
            .fill(t.group)
            .child(self.mark)
            .child(cut(self.name.as_ref(), MEDIUM, t.ink2))
            .child(txt(self.count.to_string(), num(BODY), t.ink3))
            .child(gap());
        if folded {
            head = head.child(ic(&icons::CHEV, 14.0, t.ink3));
        }
        if let Some(height) = stuck {
            let [top, bottom] = t.sticky(bar, HEAD, height);
            head = head.gradient(top, bottom);
        }
        focusable(
            head.key(self.key)
                .sticky_top(0.0)
                .role("button")
                .label(format!("{}, {}", self.name.as_ref(), self.count))
                .expanded(!folded)
                .on_press(on(self.fold)),
            t,
        )
    }
    /// A column folded to its edge. `e` is the empty column with what it does on a drop.
    pub fn rail(self, t: &Tokens, e: El) -> El {
        let rail = e
            .w(44.0)
            .py(9.0)
            .gap(6.0)
            .items_center()
            .border(1.0, t.line)
            .hover_fill(t.hover)
            .child(self.mark)
            .child(txt(self.name.as_ref(), META_M, t.ink2))
            .child(txt(self.count.to_string(), num(BODY), t.ink3))
            .child(ic(&icons::CHEV, 14.0, t.ink3))
            .self_start()
            .role("button")
            .label(format!(
                "{}, {}. Show column",
                self.name.as_ref(),
                self.count
            ))
            .help(format!("Show {}", self.name.as_ref().to_lowercase()))
            .on_press(on(self.fold));
        focusable(rail, t)
    }
    /// A column with its cards. Only one that `folds` can go back to its edge.
    pub fn column(self, t: &Tokens, e: El, folds: bool, cards: El) -> El {
        let mut head = row()
            .h(32.0)
            .px(8.0)
            .gap(10.0)
            .items_center()
            .child(self.mark)
            .child(cut(self.name.as_ref(), MEDIUM, t.ink2))
            .child(txt(self.count.to_string(), num(BODY), t.ink3));
        if folds {
            head = head.child(gap()).child(ic(&icons::CHEV, 14.0, t.ink3));
            head = head
                .role("button")
                .label(format!("Hide {}", self.name.as_ref().to_lowercase()))
                .on_press(on(self.fold));
        }
        // Equal shares of the panel, never narrower than 216.
        e.w(0.0)
            .grow(1.0)
            .min_w(216.0)
            .min_h(0.0)
            .child(head)
            .child(cards)
    }
}

/// The mouse moves the cursor, so Space always peeks what you look at.
fn cursor(e: El, id: &str) -> El {
    let id = id.to_string();
    lists::under_mouse(e, move |s| {
        // A menu keeps its row.
        let moves = s.ov.is_none() && s.cur != id;
        if moves {
            s.cur.clone_from(&id);
        }
        moves
    })
}
fn open(id: String) -> impl Fn(&mut State, &mut rune::Tx) + 'static {
    move |s, tx| {
        s.pointer = true;
        tx.instant();
        let act = if tx.mods().shift {
            Act::PickTo(id.clone())
        } else {
            Act::Open(id.clone())
        };
        s.run(act, tx);
    }
}

/// More labels than this are a number in the list. The issue itself shows all of them.
const LABELS: usize = 3;

/// The left edge of a row, up to its status and as high as the row, picks it and never opens it.
/// The box in it shows only when it is `shown`. The edge is always there and keeps its key, so a
/// press that arrives together with the pointer ends on what it began on.
fn pick_edge(s: &State, i: &Issue, shown: bool) -> El {
    let (t, sel) = (&s.t, s.sel.contains(&i.id));
    let e = row()
        .key(format!("pick-{}", i.id))
        .pin(Some(0.0), Some(0.0), None, Some(0.0))
        .w(32.0)
        .pl(8.0)
        .radius(6.0)
        .items_center()
        .children(shown.then(|| checkbox(t, sel).key(format!("box-{}", i.id))))
        .role("checkbox")
        .checked(sel)
        .label(format!("Select {} {}", i.number(), i.title))
        .on_press(on(Act::Pick(i.id.clone())));
    if shown {
        focusable(e, t)
    } else {
        e.focusable(false)
    }
}
pub fn issue_row(s: &State, i: &Issue) -> El {
    let t = &s.t;
    let (cur, sel) = (s.cur == i.id, s.sel.contains(&i.id));
    let done = i.st == St::Done;
    let mut e = row()
        .h(36.0)
        .mx(8.0)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(6.0);
    if sel {
        e = e.fill(t.accent.tint);
    } else if cur {
        e = e.fill(t.cursor);
    }
    let (style, ink) = if done {
        (BODY, t.ink3)
    } else {
        (MEDIUM, t.ink)
    };
    e = e
        // Every row reserves the checkbox, so nothing moves when it appears.
        .child(el().size(14.0, 14.0))
        .child(issue_ring(t, i))
        .child(
            row()
                .w(38.0)
                .items_center()
                .child(number(t, i, META, t.ink3)),
        )
        // However long the labels are, the title is what the row is about.
        .child(cut(&i.title, style, ink).min_w_frac(0.4));
    if i.draft {
        e = e.child(low(txt(format!("by {}", s.db.name(&i.who)), META, t.ink3)));
    }
    e = e.child(gap());
    if i.draft {
        e = e.child(approve(s, i));
    } else {
        let more = i.labels.len().saturating_sub(LABELS);
        let few = i.labels.iter().take(LABELS);
        // They give way before the title does.
        e = e.children(few.map(|l| {
            row()
                .h(20.0)
                .px(6.0)
                .min_w(24.0)
                .max_w(160.0)
                .shrink()
                .items_center()
                .radius(4.0)
                .border(1.0, t.line)
                .child(cut(l, META, t.ink3))
        }));
        e = e.children((more > 0).then(|| txt(format!("+{more}"), num(META), t.ink3)));
    }
    if let Some((n, st)) = i.pr {
        e = e.child(pr_chip(t, n, st, false));
    }
    if s.screen != Screen::Projects || s.proj.is_none() {
        let p = s.db.project(&i.project);
        let mut c = row().w(92.0).gap(7.0).items_center();
        if let Some(p) = p {
            c = c
                .child(bead(t, p.bead))
                .child(low(cut(&p.name, META, t.ink3)));
        }
        e = e.child(c);
    }
    e = e.child(prio(t, i.prio)).child(badge(s, &i.who)).child(
        row()
            .w(34.0)
            .justify_end()
            .child(low(txt(&i.up, num(META), t.ink3))),
    );
    if i.draft {
        e = e.child(
            dashed(s)
                .pin(Some(0.0), Some(4.0), Some(0.0), Some(4.0))
                .radius(6.0),
        );
    }
    e = e.child(pick_edge(s, i, sel || cur || !s.sel.is_empty()));
    if cur {
        // Keyboard focus. The fill alone is too faint on some themes. Last and with a key, so the
        // rest of the row keeps its place and its identity.
        e = e.child(tick(t).key("tick"));
    }
    let e = lists::grip(s, e.children(lists::line(s, &i.id, 1.0)), i, true);
    let e = over(e, &i.id)
        .key(format!("row-{}", i.id))
        .role("option")
        .held(t.pressed)
        .label(format!("{} {}, {}", i.number(), i.title, i.st.name()))
        .checked(sel)
        .on_press(open(i.id.clone()));
    menu(cursor(e, &i.id), i.id.clone())
}
/// Issues that fall on this one land above or below it.
fn over(e: El, id: &str) -> El {
    let id = id.to_string();
    lists::takes(e, move |low| Over::Issue(id.clone(), low))
}
fn dashed(s: &State) -> El {
    el().border(1.0, s.t.draft).border_dash(2.0, 3.0).inert()
}
fn approve(s: &State, i: &Issue) -> El {
    micro(
        &s.t,
        "Approve",
        format!("Approve: {}", i.title),
        Act::Approve(i.id.clone()),
    )
    .key(format!("approve-{}", i.id))
}

// ── Board ──────────────────────────────────────────────────────────────────

/// The room for a title on a card: the same shares as the layout below, so it can be cut between
/// words before it is drawn.
pub(super) fn title_width(s: &State, width: f32, columns: usize, rail: bool) -> f32 {
    let n = columns as f32;
    let side = if s.mini { 52.0 } else { 220.0 };
    let inner = width - side - 8.0 - 2.0 - 24.0 - 8.0 * (n - 1.0);
    let share = if rail {
        (inner - 44.0) / (n - 1.0)
    } else {
        inner / n
    };
    share.max(216.0) - 8.0 - 28.0
}
pub(super) fn columns(key: &str) -> El {
    row()
        .key(key)
        .grow(1.0)
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0)
        .scroll_x()
        .child(several_lists())
}

fn board(s: &State, width: f32) -> El {
    let t = &s.t;
    let all = s.arrange();
    let done = |p: &Part| *p == Part::Status(St::Done) && s.is_folded(p);
    let rail = all.parts.iter().any(|p| done(&p.0));
    let line = title_width(s, width, all.parts.len(), rail);
    columns("board").children(all.parts.iter().map(|(part, list)| {
        let (mark, name) = part_face(s, part);
        let key = part.key();
        let head = Head {
            key: String::new(),
            mark,
            name,
            count: list.len(),
            fold: Act::Lists(Do::Fold(part.clone())),
        };
        let mut e = col().key(format!("col-{key}")).radius(8.0);
        if lists::is_aimed(s, part) {
            e = e.fill(t.hover);
        }
        let over = Over::Part(part.clone());
        let e = lists::takes(e, move |_| over.clone());
        if done(part) {
            return head.rail(t, e);
        }
        let of = list.len();
        let cards = list.iter().zip(0..).map(|(at, n)| Line::Issue(*at, n));
        let cards = rows(
            format!("deck-{key}"),
            cards.collect(),
            Rc::new([]),
            of,
            120.0,
            move |s, l| match l {
                Line::Issue(at, _) => s.db.issues.get(*at).map_or_else(el, |i| card(s, i, line)),
                _ => el(),
            },
        );
        let cards = scroll(&format!("cards-{key}")).child(cards);
        head.column(t, e, *part == Part::Status(St::Done), cards)
    }))
}

/// At most `lines` lines, ending on a whole word. Rune's own line clamp cuts inside words.
pub(super) fn clamp(title: &str, width: f32, lines: f32) -> String {
    let fits = |s: &str| {
        rune::text::measure(s, &[], MEDIUM, Some(width)).1 <= MEDIUM.line_height * lines + 0.5
    };
    if fits(title) {
        return title.to_string();
    }
    let mut end = title.len();
    while let Some(at) = title[..end].rfind(' ') {
        end = at;
        let cut = format!("{}…", title[..end].trim_end_matches([',', '.', ';', ':']));
        if fits(&cut) {
            return cut;
        }
    }
    title.to_string()
}

pub(super) fn blank_card(t: &Tokens) -> El {
    col()
        .mx(4.0)
        .mb(6.0)
        .px(13.0)
        .py(11.0)
        .radius(8.0)
        .fill(t.elevated)
}

/// A card that can be dragged. In the hand it is solid, and the place it left is a hollow.
pub(super) fn lifts(s: &State, e: El, id: &str) -> El {
    let own = id.to_string();
    let e = e
        .drag_payload(own.clone())
        .drag_preview_opacity(1.0)
        .on_payload_drag_start(move |s: &mut State, _, tx| {
            tx.instant();
            s.lift = Some(own.clone());
        })
        .on_payload_drag_end(|s: &mut State, _, tx| {
            tx.instant();
            s.lift = None;
        });
    if s.lift.as_deref() == Some(id) {
        e.opacity(0.4)
    } else {
        e
    }
}

fn card(s: &State, i: &Issue, line: f32) -> El {
    let t = &s.t;
    let mut foot = row().h(22.0).gap(7.0).items_center().child(prio(t, i.prio));
    if let Some(p) = s.db.project(&i.project) {
        foot = foot
            .child(bead(t, p.bead))
            .child(cut(&p.name, META, t.ink3));
    }
    foot = foot.child(gap());
    if i.draft {
        foot = foot.child(approve(s, i));
    } else if let Some((n, st)) = i.pr {
        foot = foot.child(pr_chip(t, n, st, false));
    }
    let mut e = blank_card(t)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(number(t, i, META, t.ink3))
                .child(gap())
                .child(badge(s, &i.who)),
        )
        .child(
            para(clamp(&i.title, line, 3.0), MEDIUM, t.ink)
                .max_lines(3)
                .mt(4.0)
                .mb(8.0),
        )
        .child(foot);
    let edge = if s.cur == i.id { t.accent.mark } else { t.line };
    e = if i.draft {
        e.border(1.0, t.draft).border_dash(2.0, 3.0)
    } else {
        e.border(1.0, edge)
    };
    let e = lists::grip(s, e.children(lists::line(s, &i.id, 4.0)), i, false);
    let e = over(e, &i.id);
    let e = e
        .key(format!("row-{}", i.id))
        .role("option")
        .label(format!("{} {}, {}", i.number(), i.title, i.st.name()))
        .on_press(open(i.id.clone()));
    menu(cursor(e, &i.id), i.id.clone())
}

/// What a right-click on a row is about: the whole selection, when the row is part of it.
fn menu(e: El, id: String) -> El {
    super::props::menu(e, move |s| {
        if s.sel.contains(&id) {
            s.sel.iter().cloned().collect()
        } else {
            vec![id.clone()]
        }
    })
}

/// How many of these buttons fit beside the count, "More" and the ×.
fn fitting(names: &[&str], count: &str, room: f32) -> usize {
    let wide = |s: &str, style| rune::text::measure(s, &[], style, None).0.ceil();
    // Border, padding, the count and the two icons, then each button with its gap.
    let mut used = 2.0 + 22.0 + wide(count, num(BOLD)) + 6.0 + 2.0 * 34.0;
    let fits = names.iter().take_while(|n| {
        used += wide(n, MEDIUM) + 20.0 + 6.0;
        used <= room
    });
    fits.count()
}

/// Floating bar for the selection.
fn capsule(s: &State, width: f32) -> El {
    let t = &s.t;
    // An open issue covers the right side of the list.
    let side = if s.mini { 52.0 } else { 220.0 };
    let drawer = if s.open.is_some() { 480.0 } else { 0.0 };
    let room = width - side - 8.0 - drawer - 24.0;
    let count = format!("{} selected", s.sel.len());
    let mut shown = s.bar();
    let names: Vec<&str> = shown.iter().map(|b| b.1).collect();
    let rest = shown.split_off(fitting(&names, &count, room));
    let shown = shown
        .into_iter()
        .map(|(key, name, act)| button(t, Kind::Quiet, None, name, "", act).key(key));
    // The windows of the buttons without room hang on the last one, also when a key opens them.
    let rest = rest
        .into_iter()
        .map(|(key, ..)| el().absolute(0.0, 0.0).size(28.0, 28.0).inert().key(key));
    let ids = s.sel.iter().cloned().collect();
    let more = Act::Props(props::Do::Open(props::Kind::Menu, ids));
    let bar = row()
        .key("capsule")
        .h(44.0)
        .pl(14.0)
        .pr(8.0)
        .gap(6.0)
        .items_center()
        .role("toolbar")
        .label("Selection")
        .child(txt(count, num(BOLD), t.ink).mr(6.0))
        .children(shown)
        // As high as the bar, so that every window that hangs on it stands above the bar.
        .child(
            row()
                .key("bulk-more")
                .h(44.0)
                .items_center()
                .child(icon_button(t, &icons::MORE, "More", more).children(rest)),
        )
        .child(icon_button(
            t,
            &icons::X,
            "Clear selection, Esc",
            Act::Unselect,
        ));
    row()
        .pin(Some(0.0), None, Some(drawer), Some(16.0))
        .justify_center()
        .raise()
        .child(sheen(t, overlay(t, bar)))
}
