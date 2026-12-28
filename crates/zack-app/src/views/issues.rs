//! All Issues and My Issues: list, board, filters, selection.
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{Act, Prop, Screen, State};
use crate::theme::Tokens;
use rune::{Cx, El, GrowthSpec, col, el, row};
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;

pub fn view(s: &State, cx: &mut Cx<State>, room: super::Room) -> El {
    let t = &s.t;
    let my = s.screen == Screen::My;
    let mut tabs = if my {
        vec![]
    } else {
        ["All", "Active"]
            .into_iter()
            .map(String::from)
            .chain(s.db.views.iter().map(|v| v.name.clone()))
            .map(|v| (v.clone(), s.view == v, Act::View(v)))
            .collect()
    };
    let mut tools = vec![];
    // Beside an open issue the names come first, and in little room only the view that is on. Alone
    // the list keeps all of its views and its layouts, however small the window or large the zoom.
    let tight = room.list() < if my { TIGHT } else { ROOMY };
    if room.covered > 0.0 && room.list() < TIGHT {
        tabs.retain(|x: &(String, bool, Act)| x.1);
    }
    if !my && tight {
        tools.push(icon_button(t, &icons::FILTER, "Filter", Act::FilterMenu).key("filter"));
    } else if !my {
        tools.push(
            button(
                t,
                Kind::Quiet,
                Some(&icons::FILTER),
                "Filter",
                "",
                Act::FilterMenu,
            )
            .key("filter"),
        );
    }
    let part = |i, name: &str, board| {
        let c = if s.board == board { t.ink } else { t.ink3 };
        (
            Some(ic(i, 14.0, c)),
            name.to_string(),
            s.board == board,
            Act::Board(board),
        )
    };
    let parts = vec![
        part(&icons::LIST, "List", false),
        part(&icons::BOARD, "Board", true),
    ];
    tools.extend(layouts(s, tight, parts));
    let title = if my { "My Issues" } else { "All Issues" };
    // Beside the views stand the title, a divider, the tools and the space between them.
    let beside = match (tight, s.open.is_some()) {
        (false, _) => 390.0,
        (true, false) => 240.0,
        (true, true) => 180.0,
    };
    let left = room.list() - beside;
    let head = header_in(t, title, tabs, tools, left).pr(10.0 + room.covered);
    let mut e = col().grow(1.0).min_h(0.0).child(head);
    let saved = s.db.views.iter().any(|v| v.filter == s.filter);
    let parts = s.filter_parts();
    if !my && !s.filter.is_empty() && !saved {
        let bar = row()
            .min_h(40.0)
            .py(6.0)
            .pl(16.0)
            .pr(10.0 + room.covered)
            .gap(6.0)
            .flex_wrap()
            .items_center()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .children(parts.into_iter().map(|(name, rest)| {
                let chip = row()
                    .h(22.0)
                    .max_w_full()
                    .px(8.0)
                    .gap(5.0)
                    .items_center()
                    .radius(11.0)
                    .border(1.0, t.line2)
                    .hover_fill(t.hover)
                    .child(cut(&name, META, t.ink2))
                    .child(ic(&icons::X, 12.0, t.ink2));
                let chip = chip.role("button").label(format!("Remove filter {name}"));
                focusable(chip.on_press(on(Act::SetFilter(rest))), t)
            }))
            .child(gap())
            .child(if s.can_save_view() {
                button(t, Kind::Quiet, None, "Save view", "", Act::SaveView)
            } else {
                txt("This filter can’t be saved", META, t.ink3)
            });
        e = e.child(bar);
    }
    let list = if s.board {
        board(s, room.list()).mr(room.covered)
    } else {
        scroll("issues")
            .role("listbox")
            .label("Issues")
            .mr(room.covered)
            .pb(72.0)
            .child(groups(s, cx, room.list()))
    };
    e = e.child(list);
    if !s.sel.is_empty() {
        e = e.child(capsule(s));
    }
    e
}

/// List or board. With little room only their icons, and beside an open issue its names come first.
pub(super) fn layouts(
    s: &State,
    tight: bool,
    parts: Vec<(Option<El>, String, bool, Act)>,
) -> Option<El> {
    match (tight, s.open.is_some()) {
        (false, _) => Some(segment(&s.t, "Layout", parts)),
        (true, false) => Some(segment_icons(&s.t, "Layout", parts)),
        (true, true) => None,
    }
}

/// Where the lists start below the window's top: the panel's margin and its header.
const BAR: f32 = 52.0;

/// Below this a row has no room for its labels, its pull request and its project.
pub(super) const ROOMY: f32 = 640.0;
/// Below this a list shows what is what and nothing else.
pub(super) const TIGHT: f32 = 420.0;

/// Grouped rows, used by the issue lists, project pages and cycles. `width` is what they have.
pub fn groups(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    let t = &s.t;
    let height = cx.window_size().1;
    let pool = s.by_state();
    if pool.iter().all(Vec::is_empty) {
        let clear = link(t, "Clear filters", t.ink2, Act::ClearFilter);
        return match (s.screen, &s.proj) {
            (Screen::My, _) => empty(t, "Nothing assigned to you", "Press C to add one.", None),
            (Screen::Projects, _) => empty(t, "No issues yet", "Press C to add one.", None),
            _ => empty(t, "No issue matches", "", Some(clear)),
        };
    }
    // One list for all groups: a list of its own per group would build a whole view of rows for
    // every group below the fold.
    let (mut lines, mut heads, mut of) = (vec![], vec![], 0);
    for (st, list) in St::ORDER.into_iter().zip(pool) {
        if list.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(Line::Space(st));
        }
        let stuck = sticks(s, cx, &head_key(st), BAR);
        heads.push(lines.len());
        lines.push(Line::Head(st, list.len(), stuck));
        if !s.fold.contains(&st) {
            let n = list.len();
            lines.extend(list.into_iter().zip(of..).map(|(at, n)| Line::Issue(at, n)));
            of += n;
        }
    }
    let tall: Rc<[f32]> = lines.iter().map(Line::height).collect();
    rows(
        "groups".into(),
        lines,
        of,
        36.0,
        move |s, line| match line {
            Line::Head(st, n, stuck) => {
                let stuck = stuck.then_some(height);
                state_head(&s.t, *st, *n).group(s, stuck, BAR, 40.0, s.fold.contains(st))
            }
            Line::Issue(at, _) => {
                s.db.issues
                    .get(*at)
                    .map_or_else(el, |i| issue_row(s, i, width))
            }
            Line::Space(_) => el().h(SPACE),
        },
    )
    .virtual_row_heights(move |_: &State, n| tall[n])
    .virtual_sticky_headers(heads)
}

fn head_key(st: St) -> String {
    format!("group-{st:?}")
}

fn state_head(t: &Tokens, st: St, count: usize) -> Head {
    Head {
        key: head_key(st),
        mark: ring(t, st),
        name: st.name(),
        count,
        fold: Act::Fold(st),
    }
}

/// One line of a long list. An issue is its place in the database and its place in the list.
#[derive(Clone, Copy)]
enum Line {
    Head(St, usize, bool),
    Issue(usize, usize),
    Space(St),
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
/// the same with fifty issues and with five thousand. `of` is how many issues a screen reader hears.
fn rows(
    key: String,
    lines: Vec<Line>,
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
                    Line::Head(st, ..) => write!(name, "group-{st:?}"),
                    Line::Space(st) => write!(name, "space-{st:?}"),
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
pub(super) struct Head {
    pub key: String,
    pub mark: El,
    pub name: &'static str,
    pub count: usize,
    pub fold: Act,
}
impl Head {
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
            .child(txt(self.name, MEDIUM, t.ink2))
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
                .label(format!("{}, {}", self.name, self.count))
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
            .child(txt(self.name, META_M, t.ink2))
            .child(txt(self.count.to_string(), num(BODY), t.ink3))
            .child(ic(&icons::CHEV, 14.0, t.ink3))
            .self_start()
            .role("button")
            .label(format!("{}, {}. Show column", self.name, self.count))
            .help(format!("Show {}", self.name.to_lowercase()))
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
            .child(txt(self.name, MEDIUM, t.ink2))
            .child(txt(self.count.to_string(), num(BODY), t.ink3));
        if folds {
            head = head.child(gap()).child(ic(&icons::CHEV, 14.0, t.ink3));
            head = head
                .role("button")
                .label(format!("Hide {}", self.name.to_lowercase()))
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

fn hover_cursor(id: String) -> impl Fn(&mut State, bool, &mut rune::Tx) + 'static {
    move |s, over, tx| {
        tx.instant();
        // Hover moves the cursor, so Space always peeks what you look at. A menu keeps its row, and
        // a lifted card keeps the cursor instead of handing it to whatever it passes.
        if over && s.ov.is_none() && s.lift.is_none() {
            s.cur = id.clone();
        }
    }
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
        s.run_on_row(act, tx);
    }
}

/// What picks an issue: the small box, and more room around it for the press. It keeps its key.
fn pick(s: &State, i: &Issue, shown: bool) -> El {
    let (t, sel) = (&s.t, s.sel.contains(&i.id));
    let e = row()
        .key(format!("pick-{}", i.id))
        .radius(6.0)
        .items_center()
        .children(shown.then(|| checkbox(t, sel).key(format!("box-{}", i.id))))
        .role("checkbox")
        .checked(sel)
        .label(format!("Select {}", i.number()))
        .on_press(on(Act::Pick(i.id.clone())));
    if shown {
        focusable(e, t)
    } else {
        e.focusable(false)
    }
}
/// The left edge of a row, up to its status and as high as the row, picks it and never opens it.
/// The box in it shows only when it is `shown`. The edge is always there and keeps its key, so a
/// press that arrives together with the pointer ends on what it began on.
fn pick_edge(s: &State, i: &Issue, shown: bool) -> El {
    pick(s, i, shown)
        .pin(Some(0.0), Some(0.0), None, Some(0.0))
        .w(32.0)
        .pl(8.0)
}
/// The box on a card, left of the badge. What takes the press is 28 px wide and high, so a press
/// beside the small box picks too and never opens the card.
fn pick_corner(s: &State, i: &Issue) -> El {
    pick(s, i, true)
        .pin(None, Some(6.0), Some(32.0), None)
        .size(28.0, 28.0)
        .justify_center()
}
pub fn issue_row(s: &State, i: &Issue, width: f32) -> El {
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
        .child(cut(&i.title, style, ink));
    let roomy = width >= ROOMY;
    // The dashed frame still says that it is a draft. The open issue has the button as well.
    let tight = width < TIGHT;
    if i.draft && !tight {
        e = e.child(low(cut(format!("by {}", s.db.name(&i.who)), META, t.ink3)));
    }
    e = e.child(gap());
    if i.draft && !tight {
        e = e.child(approve(s, i));
    } else if roomy {
        e = e.children(i.labels.iter().map(|l| tag(t, l).max_w(120.0)));
    }
    if let Some((n, st)) = i.pr.filter(|_| roomy) {
        e = e.child(pr_chip(t, n, st, false));
    }
    if roomy && (s.screen != Screen::Projects || s.proj.is_none()) {
        let p = s.db.project(&i.project);
        let mut c = row().w(92.0).gap(7.0).items_center();
        if let Some(p) = p {
            c = c
                .child(bead(t, p.bead))
                .child(low(cut(&p.name, META, t.ink3)));
        }
        e = e.child(c);
    }
    if !tight {
        e = e.child(prio(t, i.prio)).child(badge(s, &i.who)).child(
            row()
                .w(34.0)
                .justify_end()
                .child(low(txt(ago(&i.up), num(META), t.ink3))),
        );
    }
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
    e.key(format!("row-{}", i.id))
        .role("option")
        .held(t.pressed)
        .label(format!("{} {}, {}", i.number(), i.title, i.st.name()))
        .checked(sel)
        .on_hover_change(hover_cursor(i.id.clone()))
        .on_press(open(i.id.clone()))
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
pub(super) fn title_width(width: f32, columns: usize, rail: bool) -> f32 {
    let n = columns as f32;
    let inner = width - 24.0 - 8.0 * (n - 1.0);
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
    let line = title_width(width, St::ORDER.len(), s.fold.contains(&St::Done));
    columns("board").children(St::ORDER.into_iter().zip(s.by_state()).map(|(st, list)| {
        let over = s.drop_on == Some(st);
        let head = state_head(t, st, list.len());
        let mut e = col().key(format!("col-{st:?}")).radius(8.0);
        if over {
            e = e.fill(t.hover);
        }
        e = e
            .on_payload_hover(move |s: &mut State, h, tx| {
                tx.instant();
                let inside = !h.left();
                if inside {
                    s.drop_on = Some(st);
                } else if s.drop_on == Some(st) {
                    s.drop_on = None;
                }
            })
            .on_payload_drop_as::<State, String>(move |s, id, _, tx| {
                s.drop_on = None;
                s.pointer = true;
                tx.instant();
                if s.db.issue(id).is_some_and(|i| i.st != st) {
                    s.landing = Some((id.clone(), st));
                    s.run(Act::Status(vec![id.clone()], st), tx);
                    // It lands where you see it, also in a column that is scrolled.
                    tx.scroll_into_view_in(format!("cards-{st:?}"), format!("row-{id}"));
                }
            });
        if st == St::Done && s.fold.contains(&st) {
            return head.rail(t, e);
        }
        let of = list.len();
        let cards = list.into_iter().zip(0..).map(|(at, n)| Line::Issue(at, n));
        let deck = format!("deck-{st:?}");
        let cards = rows(deck, cards.collect(), of, 120.0, move |s, l| match l {
            // The card's own margin becomes part of the row.
            Line::Issue(at, _) => col().children(s.db.issues.get(*at).map(|i| card(s, i, line))),
            _ => el(),
        });
        let cards = scroll(&format!("cards-{st:?}")).child(cards);
        head.column(t, e, st == St::Done, cards)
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
    let sel = s.sel.contains(&i.id);
    if sel {
        e = e.fill(t.accent.tint);
    }
    if !s.sel.is_empty() {
        // Last and with a key, so the rest of the card keeps its place and its identity.
        e = e.child(pick_corner(s, i));
    }
    let edge = if s.cur == i.id { t.accent.mark } else { t.line };
    e = if i.draft {
        e.border(1.0, t.draft).border_dash(2.0, 3.0)
    } else {
        e.border(1.0, edge)
    };
    if !i.draft {
        e = lifts(s, e, &i.id);
    }
    e.key(format!("row-{}", i.id))
        .role("option")
        .label(format!("{} {}, {}", i.number(), i.title, i.st.name()))
        .checked(sel)
        .on_hover_change(hover_cursor(i.id.clone()))
        .on_press(open(i.id.clone()))
}

/// Floating bar for the selection.
pub fn capsule(s: &State) -> El {
    let t = &s.t;
    let b = |l: &str, p: Prop| {
        button(t, Kind::Quiet, None, l, "", Act::BulkMenu(p)).key(format!("bulk-{p:?}"))
    };
    let bar = row()
        .key("capsule")
        .h(44.0)
        .pl(14.0)
        .pr(8.0)
        .gap(6.0)
        .items_center()
        .role("toolbar")
        .label("Selection")
        .child(txt(format!("{} selected", s.sel.len()), num(BOLD), t.ink).mr(6.0))
        .child(b("Status", Prop::Status))
        .child(b("Assign", Prop::Who))
        .child(b("Priority", Prop::Priority))
        .child(b("Project", Prop::Project))
        .child(icon_button(
            t,
            &icons::X,
            "Clear selection, Esc",
            Act::Unselect,
        ));
    row()
        .pin(Some(0.0), None, Some(0.0), Some(16.0))
        .justify_center()
        .raise()
        .child(sheen(t, solid(overlay(t, bar))))
}
