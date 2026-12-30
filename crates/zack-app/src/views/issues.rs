//! All Issues and My Issues: list, board, filters, selection.
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
use crate::platform::context::{self, Entry};
use crate::state::lists::{Aim, By, Do, Group, When};
use crate::state::{Act, Prop, Screen, State};
use crate::theme::Tokens;
use rune::{Cx, El, GrowthSpec, col, el, row};
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;
use zack_i18n::worded;

pub fn view(s: &State, cx: &mut Cx<State>, room: super::Room) -> El {
    let t = &s.t;
    let today = s.screen == Screen::Today;
    let my = today || s.screen == Screen::My;
    let mut tabs = if my {
        vec![]
    } else {
        ["All", "Active"]
            .into_iter()
            .map(String::from)
            .map(|v| (worded(&v).into_owned(), s.view == v, Act::View(v)))
            .chain(
                s.db.views
                    .iter()
                    .filter(|v| v.filter.list.is_none())
                    .map(|v| {
                        let id = v.id.clone();
                        (v.name.clone(), s.view == id, Act::View(id))
                    }),
            )
            .collect()
    };
    let mut tools = vec![];
    // Beside an open issue the names come first, and in little room only the view that is on. Alone
    // the list keeps all of its views and its layouts, however small the window or large the zoom.
    let tight = room.list() < if my { TIGHT } else { ROOMY };
    if room.covered > 0.0 && room.list() < TIGHT {
        tabs.retain(|x: &(String, bool, Act)| x.1);
    }
    // The tools give up their words before a tab leaves the strip.
    let words = !tight && tabs_fit(&tabs, room.list() - WORDS);
    tools.extend((!my).then(|| filter_button(s, words)));
    // In little room Cmd K groups and sorts.
    tools.extend((!tight && !today).then(|| arrange(s)));
    let part = |i, name: &str, board| {
        let c = if s.shape().board == board {
            t.ink
        } else {
            t.ink3
        };
        (
            Some(ic(i, 14.0, c)),
            name.to_string(),
            s.shape().board == board,
            Act::Board(board),
        )
    };
    let parts = vec![
        part(&icons::LIST, t!("contacts.list"), false),
        part(&icons::BOARD, t!("contacts.board"), true),
    ];
    if !today {
        tools.extend(layouts(s, tight, words, parts));
    }
    let title = if today {
        t!("time.today")
    } else if my {
        t!("actions.my_issues")
    } else {
        t!("actions.all_issues")
    };
    // Beside the views stand the title, a divider, the tools and the space between them.
    let beside = match (tight, s.open.is_some()) {
        _ if words => WORDS,
        (false, _) => 280.0,
        (true, false) => 240.0,
        (true, true) => 180.0,
    };
    let left = room.list() - beside;
    let head = header_in(t, title, tabs, tools, left).pr(10.0 + room.covered);
    let mut e = col().grow(1.0).min_h(0.0).child(head);
    let bar = if my { None } else { chips(s, room.covered) };
    e = e.children(bar);
    let list = scroll("issues").role("listbox").label(t!("state.issues"));
    e.children(rows_or_cards(s, cx, room, list))
}
/// Opens the parts of the filter. Without room for `words` only its picture.
pub(super) fn filter_button(s: &State, words: bool) -> El {
    let (t, name, act) = (&s.t, t!("actions.filter"), Act::FilterMenu);
    let e = match words {
        true => button(t, Kind::Quiet, Some(&icons::FILTER), name, "", act),
        false => icon_button(t, &icons::FILTER, name, act),
    };
    e.key("filter")
}
/// The list or the board that is on screen, and the bar for what is selected in it.
pub(super) fn rows_or_cards(
    s: &State,
    cx: &mut Cx<State>,
    room: super::Room,
    list: El,
) -> impl Iterator<Item = El> {
    let e = match s.is_board() {
        true => board(s, room.list()),
        false => list.pb(72.0).child(groups(s, cx, room.list())),
    };
    let bar = (!s.sel.is_empty()).then(|| capsule(s));
    std::iter::once(e.mr(room.covered)).chain(bar)
}

/// The parts of the filter, and how to keep them. Its name opens a part, the cross takes it away.
pub(super) fn chips(s: &State, covered: f32) -> Option<El> {
    let t = &s.t;
    let (saved, strayed) = (s.saved(), s.strayed());
    if !strayed && (saved.is_some() || s.asked().is_empty()) {
        return None;
    }
    let chips = s.filter_parts().into_iter().map(|p| {
        let name = row()
            .h(20.0)
            .min_w(0.0)
            .shrink()
            .pl(8.0)
            .pr(4.0)
            .items_center()
            .radius(10.0)
            .hover_fill(t.hover)
            .child(cut(&p.name, META, t.ink2))
            .role("button")
            .label(t!("linear-lists.change_filter", name = p.name))
            .on_press(on(Act::FilterBy(p.menu)));
        let away = row()
            .size(22.0, 20.0)
            .items_center()
            .justify_center()
            .radius(10.0)
            .hover_fill(t.hover)
            .child(ic(&icons::X, 12.0, t.ink2))
            .role("button")
            .label(t!("linear-lists.remove_filter", name = p.name))
            .on_press(on(Act::SetFilter(p.rest.into())));
        row()
            .key(format!("chip-{}", p.name))
            .h(22.0)
            .max_w_full()
            .items_center()
            .radius(11.0)
            .border(1.0, t.line2)
            .child(focusable(name, t))
            .child(focusable(away, t))
    });
    let quiet = |text: &str, act: Act| button(t, Kind::Quiet, None, text, "", act);
    let keep = match saved {
        _ if !s.can_save_view() => {
            vec![txt(t!("linear-lists.filter_cannot_be_saved"), META, t.ink3)]
        }
        Some(v) => vec![
            quiet(t!("linear-lists.save_as_new_view"), Do::Form(None).into()),
            quiet(
                t!("linear-lists.update_view"),
                Do::Update(v.id.clone()).into(),
            )
            .key("update-view"),
        ],
        None => vec![quiet(t!("issues.save_view"), Do::Form(None).into()).key("save-view")],
    };
    let bar = row()
        .key("chips")
        .min_h(40.0)
        .py(6.0)
        .pl(16.0)
        .pr(10.0 + covered)
        .gap(6.0)
        .flex_wrap()
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line);
    Some(bar.children(chips).child(gap()).children(keep))
}

/// Group by, sort by, and what else divides a list.
fn arrange(s: &State) -> El {
    let menu = |s: &mut State, tx: &mut rune::Tx| {
        tx.instant();
        context::open(tx, arranged(s), "arrange");
    };
    icon_press(&s.t, &icons::ARROWDOWN, t!("issues.group_and_sort"), menu).key("arrange")
}
/// The same entries on a right-click on the head of a group.
pub(crate) fn arranged(s: &State) -> Vec<Entry> {
    let x = s.shape();
    let all = |of: &[By], now, act: fn(By) -> Act| -> Vec<Entry> {
        let of = of.iter();
        of.map(|by| Entry::act(by.name(), act(*by)).checked(*by == now))
            .collect()
    };
    let lanes = if s.is_board() {
        t!("linear-lists.rows")
    } else {
        t!("linear-lists.then_group_by")
    };
    let groups = s.divisions();
    vec![
        Entry::more(t!("issues.group_by"), all(&groups, x.group, Act::GroupBy)),
        Entry::more(lanes, all(&groups, x.lanes, |by| Do::Lanes(by).into())),
        Entry::more(t!("issues.sort_by"), all(&By::SORTS, x.sort, Act::SortBy)),
        Entry::Line,
        Entry::act(
            t!("linear-lists.sub_issues_under_parent"),
            Do::Nest(!x.nest).into(),
        )
        .checked(x.nest),
    ]
}

/// List or board. Without room for `words` only their icons, and beside an open issue its names come
/// first.
pub(super) fn layouts(
    s: &State,
    tight: bool,
    words: bool,
    parts: Vec<(Option<El>, String, bool, Act)>,
) -> Option<El> {
    match words {
        true => Some(segment(&s.t, t!("issues.layout"), parts)),
        false if tight && s.open.is_some() => None,
        false => Some(segment_icons(&s.t, t!("issues.layout"), parts)),
    }
}
/// What stands beside the views of a list while its tools have their words.
pub(super) const WORDS: f32 = 426.0;

/// Where the lists start below the window's top: the panel's margin and its header.
const BAR: f32 = 52.0;

/// Below this a row has no room for its labels, its pull request and its project.
pub(super) const ROOMY: f32 = 640.0;
/// Below this a list shows what is what and nothing else.
pub(super) const TIGHT: f32 = 420.0;
/// What an agent does stands behind the title and never takes the title's room.
const LIFE: f32 = 240.0;
/// Below this the labels make room for it.
const LABELS: f32 = 900.0;

/// Grouped rows, used by the issue lists, project pages and cycles. `width` is what they have.
pub fn groups(s: &State, cx: &mut Cx<State>, width: f32) -> El {
    let t = &s.t;
    let height = cx.window_size().1;
    let groups = s.groups();
    let customers = s.on_customers();
    if customers && groups.iter().all(|(_, list)| list.is_empty()) {
        return super::crm::nothing(s);
    }
    // The line that adds a customer stands above them, and their rows begin with the name.
    let (bar, left) = match customers {
        true => (BAR + super::crm::ROW, 16.0),
        false => (BAR, 40.0),
    };
    if groups.iter().all(|(_, list)| list.is_empty()) {
        let clear = link(t, t!("issues.clear_filters"), t.ink2, Act::ClearFilter);
        return match (s.screen, &s.proj) {
            (Screen::Today, _) => empty(t, t!("today.empty"), t!("today.hint"), None),
            (Screen::My, _) => empty(
                t,
                t!("issues.nothing_assigned_to_you"),
                t!("issues.press_c_to_add_one"),
                None,
            ),
            (Screen::Projects, _) => empty(
                t,
                t!("issues.no_issues_yet"),
                t!("issues.press_c_to_add_one"),
                None,
            ),
            _ => empty(t, t!("issues.no_issue_matches"), "", Some(clear)),
        };
    }
    // One list for all groups: a list of its own per group would build a whole view of rows for
    // every group below the fold.
    let (mut lines, mut heads, mut of) = (vec![], vec![], 0);
    let mut names: Vec<Name> = vec![];
    let mut sums = vec![];
    let there = |(g, list): &(Group, Vec<usize>)| !list.is_empty() || s.stays_empty(g);
    for (g, list) in groups.into_iter().filter(there) {
        let at = names.len();
        if !lines.is_empty() {
            lines.push(Line::Space(at));
        }
        let stuck = sticks(s, cx, &format!("group-{}", g.key()), bar);
        heads.push(lines.len());
        lines.push(Line::Head(at, list.len(), stuck));
        names.push((g.clone(), None));
        sums.resize(names.len(), None);
        sums[at] = s.crm_sum(&list).filter(|_| customers);
        if s.folded(&g) {
            continue;
        }
        let depths = s.depths(&list);
        let mut lane = None;
        for (k, n) in list.iter().enumerate() {
            let now = s.lane_at(*n);
            if now.is_some() && now != lane {
                let same = |n: &&usize| s.lane_at(**n) == now;
                let count = list[k..].iter().take_while(same).count();
                lines.push(Line::Sub(names.len(), count));
                names.push((g.clone(), now.clone()));
                lane = now;
            }
            if !s.shut(lane.as_ref()) {
                lines.push(Line::Issue(*n, of, depths[k]));
                of += 1;
            }
        }
    }
    let names: Rc<[Name]> = names.into();
    let tall: Rc<[f32]> = lines.iter().map(Line::height).collect();
    rows(
        "groups".into(),
        names.clone(),
        lines,
        of,
        36.0,
        move |s, line| match line {
            Line::Head(at, n, stuck) => {
                let (g, stuck) = (names[*at].0.clone(), stuck.then_some(height));
                let folded = s.folded(&g);
                let mut head = group_head(s, g.clone(), *n);
                head.sum = customers.then(|| sums[*at].clone()).flatten();
                let head = head.group(s, stuck, bar, left, folded);
                let head = if aimed(s, &g, None) {
                    head.fill(s.t.selected)
                } else {
                    head
                };
                let head = actions::menu(head, On::Group(g.clone()));
                takes(head, move |_, _| Aim {
                    to: vec![g.clone()],
                    at: None,
                })
            }
            Line::Sub(at, n) => {
                let (g, lane) = names[*at].clone();
                sub_head(s, g, lane.unwrap_or(Group::All), *n)
            }
            Line::Issue(at, _, depth) => {
                if customers {
                    let c = s.row_at(*at).and_then(|id| s.db.customer_at(id));
                    return c.map_or_else(el, |c| super::crm::line(s, &c, width));
                }
                let i = s.db.issues.get(*at);
                i.map_or_else(el, |i| issue_line(s, i, width, *depth))
            }
            Line::Space(_) | Line::Cells(..) => el().h(SPACE),
        },
    )
    .virtual_row_heights(move |_: &State, n| tall[n])
    .virtual_sticky_headers(heads)
}
/// The head of a group inside a group.
fn sub_head(s: &State, g: Group, lane: Group, count: usize) -> El {
    let t = &s.t;
    let shut = s.shut(Some(&lane));
    let name = s.group_name(&lane);
    let head = group_head(s, lane.clone(), count);
    let e = row()
        .key(format!("sub-{}-{}", g.key(), lane.key()))
        .h(SUB)
        .pl(40.0)
        .pr(16.0)
        .gap(8.0)
        .items_center()
        .hover_fill(t.hover)
        .child(head.mark)
        .child(cut(&name, META_M, t.ink3))
        .child(txt(count.to_string(), num(META), t.ink3))
        .child(gap())
        .children(shut.then(|| ic(&icons::CHEV, 14.0, t.ink3)))
        .role("button")
        .label(format!("{name}, {count}"))
        .expanded(!shut)
        .on_press(on(Do::Lane(lane.clone()).into()));
    let e = if aimed(s, &g, Some(&lane)) {
        e.fill(t.selected)
    } else {
        e
    };
    let e = actions::menu(focusable(e, t), On::Cell(g.clone(), lane.clone()));
    takes(e, move |_, _| Aim {
        to: vec![g.clone(), lane.clone()],
        at: None,
    })
}
/// What can be done with a stage. It shows as soon as the pointer is on the head, and a right-click on
/// the head has the same.
fn stage_more(s: &State, g: &Group) -> Option<El> {
    let Group::Stage(x) = g else { return None };
    if s.stage_rows(x).is_empty() {
        return None;
    }
    let key = format!("stage-more-{x}");
    let (on, at) = (On::Group(g.clone()), key.clone());
    let e = row()
        .key(key)
        .size(24.0, 24.0)
        .items_center()
        .justify_center()
        .radius(6.0)
        .hover_fill(s.t.hover)
        .child(ic(&icons::MORE, 14.0, s.t.ink3.alpha(0.0)).group_color(s.t.ink3))
        .role("button")
        .label(t!("crm_stage.edit", name = s.group_name(g)))
        .on_press(move |s: &mut State, tx: &mut rune::Tx| {
            tx.instant();
            context::open(tx, actions::entries(s, &on), &at);
        });
    Some(focusable(e, &s.t))
}
fn group_head(s: &State, g: Group, count: usize) -> Head {
    let t = &s.t;
    let typed = match &g {
        Group::Stage(x) => super::crm::stage_name(s, x),
        _ => None,
    };
    let more = stage_more(s, &g).filter(|_| typed.is_none());
    Head {
        key: format!("group-{}", g.key()),
        mark: match &g {
            Group::Status(st) => ring(t, *st),
            Group::Priority(p) => prio(t, *p),
            Group::Who(w) => badge(s, w),
            Group::Project(p) => match s.db.project(p) {
                Some(p) => bead(t, p.bead),
                None => ic(&icons::PROJECT, 14.0, t.ink3),
            },
            Group::Customer(_) => ic(&icons::USERS, 14.0, t.ink3),
            Group::All => ic(&icons::LIST, 14.0, t.ink3),
            Group::Milestone(_) => ic(&icons::MILESTONE, 14.0, t.ink3),
            Group::Cycle(_) => ic(&icons::CYCLE, 14.0, t.ink3),
            Group::Label(_) => ic(&icons::TAG, 14.0, t.ink3),
            Group::Parent(p) => match s.db.issue(p) {
                Some(i) => issue_ring(t, i),
                None => ic(&icons::SUB, 14.0, t.ink3),
            },
            Group::Due(When::Overdue) => ic(&icons::CALENDAR, 14.0, t.needs.ink),
            Group::Deadline | Group::Planned | Group::Carried | Group::Due(_) => {
                ic(&icons::CALENDAR, 14.0, t.ink3)
            }
            Group::Stage(x) => super::crm::stage_ring(s, s.db.stage(x)),
        },
        name: s.group_name(&g),
        count,
        sum: None,
        refuses: None,
        fold: Act::Fold(g),
        typed,
        more,
    }
}

/// A group, or a group inside one.
type Name = (Group, Option<Group>);

/// One line of a long list. A head and the space above it go by the place of their name. An issue is
/// its place in the database, its place in the list and how deep it stands. A line of cells is its
/// lane and the how manieth card of each column it holds.
#[derive(Clone, Copy)]
enum Line {
    Head(usize, usize, bool),
    Sub(usize, usize),
    Issue(usize, usize, u8),
    Cells(usize, usize),
    Space(usize),
}
impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Head(..) => HEAD,
            Line::Sub(..) => SUB,
            Line::Issue(..) => 36.0,
            Line::Cells(..) => CELL,
            Line::Space(_) => SPACE,
        }
    }
}
const SUB: f32 = 28.0;
/// A card in a lane with the space below it. All are as high as the highest, so the columns of a
/// lane stay in step.
const CELL: f32 = 118.0;
const HEAD: f32 = 32.0;
/// The air above every group but the first.
pub(super) const SPACE: f32 = 12.0;

/// A long list. Rune builds the lines in sight and half a view around them, so a key press costs
/// the same with fifty issues and with five thousand. `of` is how many issues a screen reader hears.
fn rows(
    key: String,
    names: Rc<[Name]>,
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
                    Line::Head(at, ..) => write!(name, "group-{}", names[at].0.key()),
                    Line::Space(at) => write!(name, "space-{}", names[at].0.key()),
                    Line::Sub(at, _) => {
                        let (g, lane) = &names[at];
                        write!(name, "sub-{}-{:?}", g.key(), lane)
                    }
                    Line::Cells(at, k) => write!(name, "cells-{}-{k}", names[at].0.key()),
                    Line::Issue(at, ..) => match s.row_at(at) {
                        Some(id) => write!(name, "row-{id}"),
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
            Line::Issue(_, at, _) => Some((at + 1, Some(of))),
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
    pub name: String,
    pub count: usize,
    /// What the deals of a stage are worth together.
    pub sum: Option<String>,
    /// Why the lifted card cannot be dropped here.
    pub refuses: Option<&'static str>,
    pub fold: Act,
    /// The name while somebody types it, and what else can be done with the group.
    pub typed: Option<El>,
    pub more: Option<El>,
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
            .hover_group()
            .child(self.mark)
            .child((self.typed).unwrap_or_else(|| txt(&self.name, MEDIUM, t.ink2)))
            .child(txt(self.count.to_string(), num(BODY), t.ink3))
            .children(self.sum.map(|x| txt(x, num(META), t.ink3)))
            .child(gap())
            .children(self.more);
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
    pub fn rail(self, t: &Tokens, e: El, width: f32) -> El {
        let rail = e
            .w(width)
            .py(9.0)
            .gap(6.0)
            .items_center()
            .border(1.0, t.line)
            .hover_fill(t.hover)
            .child(self.mark)
            .child(txt(&self.name, META_M, t.ink2))
            .child(txt(self.count.to_string(), num(BODY), t.ink3))
            .child(ic(&icons::CHEV, 14.0, t.ink3))
            .self_start()
            .role("button")
            .label(t!(
                "issues.show_column",
                name = self.name,
                count = self.count
            ))
            .help(t!("issues.show", name = zack_i18n::lower(&self.name)))
            .on_press(on(self.fold));
        focusable(rail, t)
    }
    /// A column with its cards. Only one that `folds` can go back to its edge.
    pub fn column(self, t: &Tokens, e: El, folds: bool, least: f32, cards: El) -> El {
        let mut head = row()
            .h(32.0)
            .px(8.0)
            .gap(10.0)
            .items_center()
            .hover_group()
            .child(self.mark)
            .child((self.typed).unwrap_or_else(|| cut(&self.name, MEDIUM, t.ink2)))
            .child(match self.refuses {
                Some(why) => txt(why, META, t.ink),
                None => txt(self.count.to_string(), num(BODY), t.ink3),
            })
            .children(self.sum.map(|x| cut(x, num(META), t.ink3)))
            .child(gap())
            .children(self.more);
        if folds {
            head = head.child(ic(&icons::CHEV, 14.0, t.ink3));
            head = head
                .role("button")
                .label(t!("issues.hide", name = zack_i18n::lower(&self.name)))
                .on_press(on(self.fold));
        }
        // Equal shares of the panel, down to the least of `share`.
        e.w(0.0)
            .grow(1.0)
            .min_w(least)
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
fn pick(s: &State, (id, name): (&str, &str), shown: bool) -> El {
    let (t, sel) = (&s.t, s.sel.contains(id));
    let e = row()
        .key(format!("pick-{id}"))
        .radius(6.0)
        .items_center()
        .children(shown.then(|| checkbox(t, sel).key(format!("box-{id}"))))
        .role("checkbox")
        .checked(sel)
        .label(t!("issues.select", number = name))
        .on_press(on(Act::Pick(id.into())));
    if shown {
        focusable(e, t)
    } else {
        e.focusable(false)
    }
}
/// The left edge of a row, up to its status and as high as the row, picks it and never opens it.
/// The box in it shows only when it is `shown`. The edge is always there and keeps its key, so a
/// press that arrives together with the pointer ends on what it began on.
fn pick_edge(s: &State, on: (&str, &str), shown: bool) -> El {
    pick(s, on, shown)
        .pin(Some(0.0), Some(0.0), None, Some(0.0))
        .w(32.0)
        .pl(8.0)
}
/// The box on a card, left of the badge. What takes the press is 28 px wide and high, so a press
/// beside the small box picks too and never opens the card.
fn pick_corner(s: &State, on: (&str, &str)) -> El {
    pick(s, on, true)
        .pin(None, Some(6.0), Some(32.0), None)
        .size(28.0, 28.0)
        .justify_center()
}
/// A row with the mark for what would land beside it, `depth` steps in.
fn issue_line(s: &State, i: &Issue, width: f32, depth: u8) -> El {
    let e = issue_row(s, i, width, depth);
    let name = format!("{} {}", i.number(), i.title);
    grip(s, e.children(landing(s, &i.id, 1.0)), &i.id, Some(name))
}
/// What an issue has to do with others, as far as the list does not show it already.
fn kin(s: &State, i: &Issue, roomy: bool) -> Vec<El> {
    let t = &s.t;
    let mut out = vec![];
    let up = s.shape().group == By::Parent || s.shape().lanes == By::Parent;
    if roomy && !up && !i.parent.is_empty() {
        let up = s.db.issue(&i.parent);
        out.extend(up.map(|p| low(cut(format!("› {}", p.title), META, t.ink3)).max_w(200.0)));
    }
    if roomy && i.st == St::Blocked {
        let open = |b: &&Arc<Issue>| b.stored.plain() != St::Done && b.blocks.contains(&i.id);
        let by: Vec<_> =
            s.db.issues
                .iter()
                .filter(open)
                .map(|b| b.number())
                .collect();
        if !by.is_empty() {
            out.push(low(txt(
                t!("linear-lists.blocked_by", who = by.join(", ")),
                META,
                t.ink3,
            )));
        }
    }
    out
}
/// Whom the issue is for, in the room that nobody else needs: the title and what stands behind it
/// stay whole. Where only a letter or two of the name would be left, it is not there. Where the group
/// says it, nobody has to say it again.
fn customer(s: &State, i: &Issue, high: f32) -> Option<El> {
    const ICON: f32 = 13.0;
    const GAP: f32 = 5.0;
    let t = &s.t;
    let x = s.shape();
    if x.group == By::Customer || x.lanes == By::Customer {
        return None;
    }
    let name = s.customer_name(i)?;
    let whole = rune::text::measure(name, &[], META, None).0.ceil() + ICON + GAP;
    let e = row()
        .w(whole.min(96.0))
        .grow(1.0)
        .h(high)
        .gap(GAP)
        .items_center()
        .child(ic(&icons::USERS, ICON, t.ink3))
        .child(cut(name, META, t.ink3));
    // What does not fit behind the post goes to a second line, and that one is cut away.
    let e = row().flex_wrap().child(el().w(1.0).h(high)).child(e);
    let e = e.w(0.0).min_w(0.0).grow(1.0).h(high).clip_rounded(0.0);
    Some(e.key("customer"))
}
/// How many of its sub-issues are done.
fn progress(s: &State, i: &Issue) -> Option<El> {
    let t = &s.t;
    if i.subs.is_empty() {
        return None;
    }
    let done = i.subs.iter().filter_map(|id| s.db.issue(id));
    let done = done.filter(|i| i.st == St::Done).count();
    let all = i.subs.len();
    let e = row()
        .key("subs")
        .gap(4.0)
        .items_center()
        .child(ic(&icons::SUB, 12.0, t.ink3))
        .child(txt(format!("{done}/{all}"), num(META), t.ink3))
        .role("image")
        .label(t!("linear-lists.sub_issues_done", done = done, all = all));
    Some(low(e))
}

fn github_byline(t: &Tokens, i: &Issue) -> Option<El> {
    if i.draft {
        return None;
    }
    let login = zack_i18n::github::opened_by(&i.desc)?;
    Some(
        row()
            .gap(4.0)
            .items_center()
            .min_w(0.0)
            .max_w(130.0)
            .shrink()
            .child(crate::marks::one(&["github"], 13.0, t.ink3).label("GitHub"))
            .child(cut(login, META, t.ink3).label(t!("issues.by", who = login))),
    )
}

pub fn issue_row(s: &State, i: &Issue, width: f32, depth: u8) -> El {
    let t = &s.t;
    let done = i.st == St::Done;
    let mut e = blank_row(s, &i.id);
    let (style, ink) = if done {
        (BODY, t.ink3)
    } else {
        (MEDIUM, t.ink)
    };
    e = e
        .children((depth > 0).then(|| el().w(f32::from(depth.min(6)) * 20.0 - 10.0)))
        .child(issue_ring(t, i))
        .child(
            row()
                .min_w(38.0)
                .pr(if i.draft { 4.0 } else { 0.0 })
                .items_center()
                .child(number(t, i, META, t.ink3)),
        )
        .child(cut(&i.title, style, ink))
        .children(lock(t, i.private));
    let roomy = width >= ROOMY;
    // The dashed frame still says that it is a draft. The open issue has the button as well.
    let tight = width < TIGHT;
    if !tight {
        e = e.children(questions(s, i));
        let other = elsewhere(s, i).map(|who| low(cut(who, META, t.ink3)));
        e = e.children(other);
    }
    let line = life_of(s, i);
    if let Some(line) = line.as_ref().filter(|_| !tight) {
        let words = low(life(t, line));
        e = e.child(match line.age {
            // The name of a file can be cut, but not to nothing.
            Some(_) => words.max_w(LIFE).min_w(LIFE / 2.0).shrink(),
            None => words,
        });
    }
    if i.draft && !tight {
        e = e.child(low(cut(
            t!("issues.by", who = s.db.name(&i.who)),
            META,
            t.ink3,
        )));
    } else if roomy {
        e = e.children(github_byline(t, i));
    }
    if !tight {
        e = e.children(progress(s, i));
    }
    if depth == 0 {
        e = e.children(kin(s, i, roomy));
    }
    let whose = customer(s, i, 18.0).filter(|_| !tight);
    let whose = whose.map(|e| low(e.h(19.0)));
    e = e.child(whose.unwrap_or_else(gap));
    if i.draft && !tight {
        e = e.child(approve(s, i));
    } else if roomy && (line.is_none() || width >= LABELS) {
        e = e.children(i.labels.iter().map(|l| tag(t, l).max_w(120.0)));
    }
    if let Some((n, st)) = i.pr.filter(|_| roomy) {
        e = e.child(pr_chip(t, n, st, false));
    }
    if !tight {
        e = e.children(due(s, i));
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
        let who = badge(s, &i.who);
        e = e.child(prio(t, i.prio)).child(who).child(age(t, &i.up));
    }
    if i.draft {
        e = e.child(
            dashed(s)
                .pin(Some(0.0), Some(4.0), Some(0.0), Some(4.0))
                .radius(6.0),
        );
    }
    end_row(e, s, (&i.id, i.number()), said(s, i))
}
/// How long ago something was, at the end of a row.
pub(super) fn age(t: &Tokens, at: &str) -> El {
    let e = low(txt(worded(&ago(at)), num(META), t.ink3));
    row().w(40.0).justify_end().child(e)
}
/// A row of any list, up to what it says. Every row reserves the checkbox, so nothing moves when it
/// appears.
pub(super) fn blank_row(s: &State, id: &str) -> El {
    let t = &s.t;
    let e = row()
        .h(36.0)
        .mx(8.0)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(6.0);
    let e = match () {
        () if s.sel.contains(id) => e.fill(t.accent.tint),
        () if s.cur == id => e.fill(t.cursor),
        () => e,
    };
    e.child(el().size(14.0, 14.0))
}
/// The end of such a row: its box, the mark of the cursor and what it does. `on` is its ID and what
/// the box calls it.
pub(super) fn end_row(e: El, s: &State, on: (&str, &str), label: String) -> El {
    let cur = s.cur == on.0;
    let e = e.child(pick_edge(s, on, cur || !s.sel.is_empty()));
    // Keyboard focus. The fill alone is too faint on some themes. Last and with a key, so the rest of
    // the row keeps its place and its identity.
    let e = e.children(cur.then(|| tick(&s.t).key("tick")));
    interactive(e, s, on.0, label)
}
/// What a screen reader says for an issue.
fn said(s: &State, i: &Issue) -> String {
    let mut label = format!("{} {}, {}", i.number(), i.title, i.st.name());
    if let Some(line) = s.lives.issue(i) {
        label = format!("{label}, {}", line.said);
    }
    if let Some(name) = s.customer_name(i) {
        label = format!("{label}, {name}");
    }
    if s.screen == Screen::Today && i.due.is_some() && !i.due_time.is_empty() {
        let _ = write!(label, ", {}", i.due_time);
    }
    label
}
/// What a row and a card do.
fn interactive(e: El, s: &State, id: &str, label: String) -> El {
    let e = e
        .key(format!("row-{id}"))
        .role("option")
        .held(s.t.pressed)
        .label(label)
        .checked(s.sel.contains(id))
        .on_hover_change(hover_cursor(id.into()))
        .on_press(open(id.into()));
    actions::menu(e, s.on(vec![id.into()]))
}
/// When the issue is due, as long as it is not done.
fn due(s: &State, i: &Issue) -> Option<El> {
    let d = i.due.as_ref().filter(|_| i.st != St::Done)?;
    if s.screen == Screen::Today {
        let ink = if d.day < s.db.timeline.today {
            s.t.needs.ink
        } else {
            s.t.ink3
        };
        let mut label = worded(&d.label).into_owned();
        if !i.due_time.is_empty() {
            let _ = write!(label, " {}", i.due_time);
        }
        return Some(txt(label, num(META), ink));
    }
    Some(due_text(s, d, META))
}
fn dashed(s: &State) -> El {
    el().border(1.0, s.t.draft).border_dash(2.0, 3.0).inert()
}
fn approve(s: &State, i: &Issue) -> El {
    micro(
        &s.t,
        t!("actions.approve"),
        t!("issues.approve", title = i.title),
        Act::Approve(i.id.clone()),
    )
    .key(format!("approve-{}", i.id))
}

// ── Board ──────────────────────────────────────────────────────────────────

/// A folded column, wide enough for "Verloren".
const RAIL: f32 = 58.0;
/// The same of customers, wide enough for "Gewonnen".
const WIDE_RAIL: f32 = 78.0;
pub(super) fn columns(key: &str) -> El {
    row()
        .key(key)
        .grow(1.0)
        .min_h(0.0)
        .padding(12.0)
        .gap(8.0)
        .scroll_x()
        // Only an edge with more columns behind it is soft. A card brought into view stops before it.
        .scroll_edge_fade(48.0)
        .scroll_margin(48.0)
        .child(several_lists())
}

/// Whether letting go now would put them there.
fn aimed(s: &State, g: &Group, lane: Option<&Group>) -> bool {
    let to = s.lists.aim.as_ref().map_or(&[][..], |a| &a.to);
    to.first() == Some(g) && to.get(1) == lane
}
/// The thin line where they would land, `air` outside the edge of this issue.
fn landing(s: &State, id: &str, air: f32) -> Option<El> {
    let (at, below) = s.lists.aim.as_ref()?.at.as_ref()?;
    if at != id {
        return None;
    }
    let line = el().key("landing").h(2.0).radius(1.0).inert();
    let line = line.fill(s.t.accent.mark);
    let (top, bottom) = match below {
        true => (None, Some(-air)),
        false => (Some(-air), None),
    };
    Some(line.pin(Some(0.0), top, Some(0.0), bottom))
}
/// Lets issues fall on `e`. `aim` says where they are then, given whether it is the lower half. What
/// cannot be dropped there passes over it, and nothing lights up.
pub(super) fn takes(e: El, aim: impl Fn(&State, bool) -> Aim + Clone + 'static) -> El {
    let (may, over) = (aim.clone(), aim.clone());
    e.accepts_payload(move |s: &State, held| {
        if !held.is::<String>() || s.lift.is_none() {
            return false;
        }
        let [upper, lower] = [may(s, false), may(s, true)];
        // Asked on every move of the pointer. Where the hand is already, the answer is known.
        let known = |a: &Aim| *a == upper || *a == lower;
        s.lists.aim.as_ref().is_some_and(known)
            || s.may_drop(&upper)
            || upper != lower && s.may_drop(&lower)
    })
    .on_payload_hover(move |s: &mut State, h, tx| {
        tx.instant();
        if h.left() {
            let mine = [over(s, false), over(s, true)];
            if s.lists.aim.as_ref().is_some_and(|a| mine.contains(a)) {
                s.lists.aim = None;
            }
        } else if let Some(p) = h.point() {
            let aim = over(s, p.y > p.h / 2.0);
            s.hover(aim);
        }
    })
    .on_payload_drop_as::<State, String>(move |s, _, p, tx| {
        let aim = aim(s, p.y > p.h / 2.0);
        s.drop_here(aim, tx);
    })
}
/// The place of an issue: its group, its lane, and beside it as long as the order is made by hand.
fn beside(s: &State, id: &str, low: bool) -> Aim {
    let i = s.db.issue(id);
    let lane = i.and_then(|i| s.lane_of(i));
    let hand = i.is_some_and(|i| !i.draft) && s.shape().sort == By::Hand;
    Aim {
        to: s.group_at(id).into_iter().chain(lane).collect(),
        at: hand.then(|| (id.into(), low)),
    }
}
/// Lets the hand take `e`, and lets others land beside it. `label` follows the pointer, unless the
/// thing itself does.
pub(super) fn grip(s: &State, e: El, id: &str, label: Option<String>) -> El {
    let own = id.to_owned();
    let e = takes(e, move |s, low| beside(s, &own, low));
    if s.db.issue(id).is_some_and(|i| i.draft) {
        return e;
    }
    let e = lifts(s, e, id);
    match s.sel.len() {
        n if n > 1 && s.sel.contains(id) && s.on_customers() => {
            e.drag_preview_label(tn!("crm_table.several", n))
        }
        n if n > 1 && s.sel.contains(id) => e.drag_preview_label(tn!("linear-lists.issues", n)),
        _ => match label {
            Some(all) => {
                let title: String = all.chars().take(56).collect();
                let more = if title.len() < all.len() { "…" } else { "" };
                e.drag_preview_label(format!("{}{more}", title.trim_end()))
            }
            None => e,
        },
    }
}

/// What a column of `n` gets in this room. `rails` of them are folded to their edge.
fn share(s: &State, width: f32, n: usize, rails: usize) -> f32 {
    let inner = width - 24.0 - 8.0 * (n as f32 - 1.0) - rail(s) * rails as f32;
    (inner / n.saturating_sub(rails).max(1) as f32).max(least(s))
}
fn rail(s: &State) -> f32 {
    if s.on_customers() { WIDE_RAIL } else { RAIL }
}
/// The least a column gets. The usual five stages and the two folded ones fit a laptop.
fn least(s: &State) -> f32 {
    if s.on_customers() { 198.0 } else { 216.0 }
}
/// Why the lifted card cannot go to this column. It says so before it is dropped.
fn refused(s: &State, g: &Group) -> Option<&'static str> {
    s.refuses_it(g, s.lift.as_ref()?)
}

fn board(s: &State, width: f32) -> El {
    let t = &s.t;
    let groups = s.groups();
    if s.shape().lanes != By::None && s.shape().lanes != s.shape().group {
        return laned(s, width, groups);
    }
    let customers = s.on_customers();
    let rails = groups.iter().filter(|(g, _)| s.folded(g)).count();
    let line = share(s, width, groups.len(), rails) - 8.0 - 28.0;
    let columns_ = groups.into_iter().enumerate();
    columns("board").children(columns_.map(|(at, (g, list))| {
        let folds = match &g {
            Group::Stage(x) => s.db.stage(x).is_none_or(|x| x.kind != StageKind::Open),
            g => *g == Group::Status(St::Done),
        };
        let (key, folded) = (g.key(), s.folded(&g));
        let mut e = col().key(format!("col-{key}")).radius(8.0);
        if aimed(s, &g, None) {
            e = e.fill(t.hover);
        }
        let refuses = refused(s, &g);
        if refuses.is_some() {
            e = e.opacity(0.4);
        }
        let to = g.clone();
        e = takes(e, move |_, _| Aim {
            to: vec![to.clone()],
            at: None,
        });
        e = actions::menu(e, On::Group(g.clone()));
        let mut head = group_head(s, g, list.len());
        head.refuses = refuses;
        // An amount is never cut, so a narrow column has none.
        head.sum = (customers && line >= 190.0)
            .then(|| s.crm_sum(&list))
            .flatten();
        if folded {
            return head.rail(t, e, rail(s));
        }
        let of = list.len();
        let cards = list.into_iter().zip(0..);
        let cards = cards.map(|(at, n)| Line::Issue(at, n, 0));
        let deck = format!("deck-{key}");
        let none = Rc::new([]);
        let cards = rows(
            deck,
            none,
            cards.collect(),
            of,
            // The smallest card. With a larger guess the last one in sight comes a frame late.
            100.0,
            move |s, l| match l {
                // The card's own margin becomes part of the row.
                Line::Issue(at, ..) if customers => {
                    let c = s.row_at(*at).and_then(|id| s.db.customer_at(id));
                    col().children(c.map(|c| super::crm::card(s, &c, line)))
                }
                Line::Issue(at, ..) => {
                    col().children(s.db.issues.get(*at).map(|i| card(s, i, line, None)))
                }
                _ => el(),
            },
        );
        let cards = scroll(&format!("cards-{key}")).child(cards);
        // Whoever is added stands in the first column.
        let new = customers && at == 0;
        let cards = match new.then(|| super::crm::add_card(s)).flatten() {
            Some(new) => col().grow(1.0).min_h(0.0).child(new).child(cards),
            None => cards,
        };
        head.column(t, e, folds, least(s), cards)
    }))
}

/// A board with rows across its columns. The heads of the columns stay, the rows scroll below them.
fn laned(s: &State, width: f32, groups: Vec<(Group, Vec<usize>)>) -> El {
    let t = &s.t;
    let rails = groups.iter().filter(|(g, _)| s.folded(g)).count();
    let wide = share(s, width, groups.len(), rails);
    let columns_: Rc<[(Group, bool)]> = groups
        .iter()
        .map(|(g, _)| (g.clone(), s.folded(g)))
        .collect();
    let total: f32 = columns_
        .iter()
        .map(|c| if c.1 { RAIL } else { wide } + 8.0)
        .sum::<f32>()
        - 8.0;
    let heads = groups.iter().map(|(g, list)| {
        let folded = s.folded(g);
        let e = row()
            .key(format!("col-{}", g.key()))
            .w(if folded { RAIL } else { wide })
            .h(32.0)
            .px(8.0)
            .gap(10.0)
            .items_center()
            .radius(6.0)
            .hover_fill(t.hover);
        let refuses = refused(s, g);
        let e = if refuses.is_some() { e.opacity(0.4) } else { e };
        let head = group_head(s, g.clone(), list.len());
        let e = e.child(head.mark);
        let e = if folded {
            e.justify_center()
        } else {
            e.child(cut(&head.name, MEDIUM, t.ink2))
                .child(match refuses {
                    Some(why) => txt(why, META, t.ink),
                    None => txt(list.len().to_string(), num(BODY), t.ink3),
                })
        };
        let (name, n) = (&head.name, list.len());
        let label = match folded {
            true => t!("linear-lists.column_show", name = name, n = n),
            false => t!("linear-lists.column_hide", name = name, n = n),
        };
        let e = e.role("button").label(label).on_press(on(head.fold));
        actions::menu(focusable(e, t), On::Group(g.clone()))
    });
    // The cards of each lane, column by column.
    let mut cells: Vec<Vec<Vec<usize>>> = vec![];
    let (mut lines, mut names, mut sticky): (Vec<Line>, Vec<Name>, Vec<usize>) = Default::default();
    let lanes = s.lanes();
    let place = |g: Option<Group>| lanes.iter().position(|l| Some(&l.0) == g.as_ref());
    for _ in &lanes {
        cells.push(vec![vec![]; groups.len()]);
    }
    for (c, (_, list)) in groups.iter().enumerate().filter(|(c, _)| !columns_[*c].1) {
        for n in list {
            if let Some(l) = place(s.lane_at(*n)) {
                cells[l][c].push(*n);
            }
        }
    }
    for (l, (lane, count)) in lanes.iter().enumerate() {
        if l > 0 {
            lines.push(Line::Space(l));
        }
        sticky.push(lines.len());
        lines.push(Line::Head(l, *count, false));
        names.push((lane.clone(), None));
        if !s.shut(Some(lane)) {
            // A lane whose cards are all in hidden columns still takes what is dropped on it.
            let deep = cells[l].iter().map(Vec::len).max().unwrap_or(0).max(1);
            lines.extend((0..deep).map(|k| Line::Cells(l, k)));
        }
    }
    let tall: Rc<[f32]> = lines.iter().map(Line::height).collect();
    let (names, cells): (Rc<[Name]>, Rc<[_]>) = (names.into(), cells.into());
    let line = wide - 8.0 - 28.0;
    let build = names.clone();
    let body = rows("deck".into(), names, lines, 0, CELL, move |s, l| match l {
        Line::Head(at, n, _) => {
            let lane = build[*at].0.clone();
            let mut head = group_head(s, lane.clone(), *n);
            head.key = format!("lane-{}", lane.key());
            head.fold = Do::Lane(lane.clone()).into();
            let shut = s.shut(Some(&lane));
            let head = head.group(s, None, BAR, 8.0, shut).radius(6.0);
            actions::menu(head, On::Group(lane))
        }
        Line::Cells(at, k) => {
            let lane = &build[*at].0;
            let all = columns_.iter().enumerate().map(|(c, (g, folded))| {
                if *folded {
                    return el().w(RAIL);
                }
                let e = col().w(wide).h(CELL);
                let e = if aimed(s, g, Some(lane)) {
                    e.fill(s.t.hover)
                } else {
                    e
                };
                let to = vec![g.clone(), lane.clone()];
                let e = takes(e, move |_, _| Aim {
                    to: to.clone(),
                    at: None,
                });
                let i = cells[*at][c].get(*k).and_then(|n| s.db.issues.get(*n));
                e.children(i.map(|i| card(s, i, line, Some(CELL - 8.0))))
            });
            row().gap(8.0).pt(2.0).children(all)
        }
        _ => el().h(SPACE),
    })
    .virtual_row_heights(move |_: &State, n| tall[n])
    .virtual_sticky_headers(sticky);
    let inner = col()
        .w(total)
        .min_h(0.0)
        .gap(4.0)
        .child(row().gap(8.0).children(heads))
        .child(scroll("lanes").child(body));
    columns("board").child(inner)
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
            s.lists.aim = None;
        });
    let held = s.lift.as_deref() == Some(id)
        || s.sel.contains(id) && s.lift.as_ref().is_some_and(|l| s.sel.contains(l));
    if held { e.opacity(0.4) } else { e }
}

/// A card. In a lane all have the same `height`, and a title of two lines, or of one above what the
/// agent does.
fn card(s: &State, i: &Issue, line: f32, height: Option<f32>) -> El {
    let t = &s.t;
    let life_line = life_of(s, i);
    let high = match (height, &life_line) {
        (None, _) => 3,
        (_, None) => 2,
        _ => 1,
    };
    let mut foot = row().h(22.0).gap(7.0).items_center().child(prio(t, i.prio));
    if let Some(p) = s.db.project(&i.project) {
        foot = foot
            .child(bead(t, p.bead))
            .child(cut(&p.name, META, t.ink3));
    }
    foot = foot
        .children(progress(s, i))
        .child(gap())
        .children(due(s, i));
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
                .children(lock(t, i.private))
                .children(questions(s, i))
                .children(github_byline(t, i))
                .children(elsewhere(s, i).map(|who| cut(who, META, t.ink3)))
                .child(customer(s, i, 16.0).unwrap_or_else(gap))
                .child(badge(s, &i.who)),
        )
        .child(
            para(clamp(&i.title, line, high as f32), MEDIUM, t.ink)
                .max_lines(high)
                .mt(4.0)
                .mb(if life_line.is_some() { 4.0 } else { 8.0 }),
        )
        .children(life_line.map(|line| life(t, &line).mb(8.0)))
        .children(height.map(|_| gap()))
        .child(foot);
    if let Some(h) = height {
        e = e.h(h);
    }
    let e = end_card(e, s, (&i.id, i.number()), said(s, i));
    match i.draft {
        true => e.border(1.0, t.draft).border_dash(2.0, 3.0),
        false => e,
    }
}
/// The end of a card, as [`end_row`] is the one of a row.
pub(super) fn end_card(e: El, s: &State, on: (&str, &str), label: String) -> El {
    let (t, id) = (&s.t, on.0);
    let e = match s.sel.contains(id) {
        true => e.fill(t.accent.tint),
        false => e,
    };
    // Last and with a key, so the rest of the card keeps its place and its identity.
    let e = e.children((!s.sel.is_empty()).then(|| pick_corner(s, on)));
    let edge = if s.cur == id { t.accent.mark } else { t.line };
    let e = e.border(1.0, edge).children(landing(s, id, 4.0));
    interactive(grip(s, e, id, None), s, id, label)
}

/// Floating bar for the selection.
pub fn capsule(s: &State) -> El {
    let t = &s.t;
    let b = |l: &str, p: Prop| {
        let act = Act::PropMenu(p, s.sel.iter().cloned().collect());
        button(t, Kind::Quiet, None, l, "", act).key(format!("bulk-{p:?}"))
    };
    let mut props = vec![
        b(t!("actions.status"), Prop::Status),
        b(t!("issues.assign"), Prop::Who),
        b(t!("actions.priority"), Prop::Priority),
        b(t!("issues.due"), Prop::Due),
        b(t!("actions.project"), Prop::Project),
    ];
    if s.on_customers() {
        props[0] = b(t!("crm_rules.stage"), Prop::Status);
        props.drain(2..4);
    }
    let bar = row()
        .key("capsule")
        .h(44.0)
        .pl(14.0)
        .pr(8.0)
        .gap(6.0)
        .items_center()
        .role("toolbar")
        .label(t!("issues.selection"))
        .child(
            txt(
                t!("linear-lists.selected", n = s.sel.len()),
                num(BOLD),
                t.ink,
            )
            .mr(6.0),
        )
        .children(props)
        .child(
            icon_button(
                t,
                &icons::MORE,
                t!("linear-lists.more_actions"),
                Do::More(s.sel.iter().cloned().collect()).into(),
            )
            .key("bulk-more"),
        )
        .child(icon_button(
            t,
            &icons::X,
            t!("issues.clear_selection_esc"),
            Act::Unselect,
        ));
    row()
        .pin(Some(0.0), None, Some(0.0), Some(16.0))
        .justify_center()
        .raise()
        .child(sheen(t, solid(overlay(t, bar))))
}
