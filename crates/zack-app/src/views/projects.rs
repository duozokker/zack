//! Projects: overview, roadmap, cycles, project page.
use super::contacts;
use super::issues::groups;
use super::widgets::*;
use super::{lists, plan};
use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
use crate::state::plan::Do;
use crate::state::{Act, PTab, Screen, State};
use rune::{Cx, El, col, el, row};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    if let Some(p) = s.proj.as_ref().and_then(|p| s.db.project(p)) {
        return page(s, p, cx);
    }
    let t = &s.t;
    let tabs = [
        ("Overview", PTab::Overview),
        ("Roadmap", PTab::Roadmap),
        ("Cycles", PTab::Cycles),
    ];
    let tabs = tabs
        .into_iter()
        .map(|(l, v)| (l.to_string(), s.ptab == v, Act::ProjectTab(v)))
        .collect();
    let new = |label, key: &str, act| {
        button(t, Kind::Secondary, Some(&icons::PLUS), label, "", act).key(key.to_string())
    };
    let tools = match s.ptab {
        PTab::Overview => vec![],
        PTab::Roadmap => vec![plan::zoom(s)],
        PTab::Cycles => {
            let act = Act::Plan(Do::NewCycle(String::new()));
            vec![new("New cycle", "new-cycle", act)]
        }
    };
    let tools = if s.ptab == PTab::Cycles {
        tools
    } else {
        let project = new("New project", "new-project", Act::NewProject);
        tools.into_iter().chain([project]).collect()
    };
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(t, "Projects", tabs, tools))
        .child(match s.ptab {
            PTab::Overview => overview(s),
            PTab::Roadmap => roadmap(s, cx),
            PTab::Cycles => cycles(s, cx),
        })
}

/// Centered page column: 28 above, 32 beside, at most `w` wide.
pub fn sheet(key: &str, w: f32) -> (El, El) {
    (
        scroll(key).items_center(),
        col().w_full().max_w(w).px(32.0).pt(28.0).pb(64.0),
    )
}

fn overview(s: &State) -> El {
    let t = &s.t;
    let today = s.db.timeline.today;
    let heads = [
        ("Project", 0.3),
        ("Health", 0.17),
        ("Progress", 0.16),
        ("Next milestone", 0.37),
        ("Lead", 130.0),
        ("Target", 84.0),
    ];
    let rows = s.db.active().map(|p| {
        let (d, n) = s.db.progress(&p.id);
        let next = p.ms.iter().find(|m| m.day >= today).or(p.ms.last());
        let next = match next {
            Some(m) => {
                row()
                    .child(cut(&m.name, BODY, t.ink))
                    .child(txt(&m.date, num(BODY), t.ink3))
            }
            None => row().child(txt("None yet", BODY, t.ink3)),
        };
        let target = match (s.ends(p).1, p.health) {
            (None, _) => txt("No date", BODY, t.ink3),
            (Some(d), Health::Off) => txt(s.say_day(d), num(BODY), t.needs.ink),
            (Some(d), _) => txt(s.say_day(d), num(BODY), t.ink2),
        };
        let e = table_row(t)
            .hover_fill(t.hover)
            .child(cell(
                0.3,
                row()
                    .child(bead(t, p.bead))
                    .child(cut(&p.name, MEDIUM, t.ink)),
            ))
            .child(cell(
                0.17,
                row()
                    .child(health_dot(t, p.health))
                    .child(txt(p.health.name(), BODY, t.ink)),
            ))
            .child(cell(
                0.16,
                row().child(progress_ring(t, d, n)).child(txt(
                    match n {
                        0 => "No issues".into(),
                        _ => format!("{d} of {n}"),
                    },
                    num(BODY),
                    if n == 0 { t.ink3 } else { t.ink },
                )),
            ))
            .child(cell(0.37, next))
            .child(cell(
                130.0,
                row()
                    .child(badge(s, &p.lead))
                    .child(cut(s.db.name(&p.lead), BODY, t.ink)),
            ))
            .child(cell(84.0, row().justify_end().child(target)).pr(0.0));
        let id = p.id.clone();
        let e = focusable(
            e.key(format!("project-{}", p.id))
                .role("button")
                .label(&*p.name)
                .on_press(on(Act::OpenProject(p.id.clone()))),
            t,
        );
        actions::menu(e, move |_| On::Project(id.clone()))
    });
    let (outer, inner) = tables("projects");
    let inner = if s.db.active().next().is_some() {
        inner.child(table_head(t, &heads)).children(rows)
    } else {
        inner.child(empty(
            t,
            "No projects yet",
            "A project holds the issues of one goal, with a lead and a day.",
            None,
        ))
    };
    outer.child(inner.children(plan::archived(s)))
}

// ── Roadmap ────────────────────────────────────────────────────────────────

const ROW_H: f32 = 52.0;
const BAR_H: f32 = 24.0;
const MARK: f32 = 12.0;
const PROJECT_W: f32 = 136.0;
const HEALTH_W: f32 = 92.0;
const NEXT_W: f32 = 156.0;

/// Name above date, always in the same column, so the axis carries marks and nothing else.
fn next_milestone(s: &State, p: &Project, next: Option<&Milestone>) -> El {
    let t = &s.t;
    let e = col().w(NEXT_W).pr(12.0);
    let Some(m) = next else {
        let words = match s.ends(p).1 {
            None => "No target date".to_string(),
            Some(d) => format!("Target {}", s.say_day(d)),
        };
        return e.child(cut(words, BODY, t.ink3));
    };
    let mut date = row().gap(6.0).child(txt(&m.date, num(META), t.ink3));
    let late = s.db.timeline.today - m.day;
    if late > 0 {
        let days = if late == 1 { "day" } else { "days" };
        date = date.child(txt(format!("{late} {days} late"), num(META_M), t.needs.ink));
    }
    e.child(cut(&m.name, BODY, t.ink)).child(date)
}

/// Room for the widest month name in English or German, with its gap on both sides.
pub const MONTH_W: f32 = 44.0;
const AXIS_H: f32 = 32.0;
/// What the narrowest window leaves beside the names.
const CHART_MIN: f32 = 320.0;
const CYCLE_H: f32 = 32.0;
/// The label of today stands left of its line and is this wide.
const TODAY_W: f32 = 62.0;

/// How wide the chart is drawn: what the names leave, and never too narrow to read.
fn chart_width(s: &State, window: f32) -> f32 {
    let side = if s.mini { 52.0 } else { 220.0 };
    let names = PROJECT_W + HEALTH_W + NEXT_W;
    (window - side - 8.0 - 2.0 - 32.0 - names).max(CHART_MIN)
}

fn roadmap(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    let tl = &s.db.timeline;
    let (months, end) = s.months();
    let span = end.max(1) as f32;
    let width = chart_width(s, cx.window_size().0);
    let x = move |d: i32| d as f32 / span;
    let hit = |p: &Project, m: &Milestone| m.day < tl.today && p.health != Health::Off;
    // Those of the whole workspace stand here once. A project has its own on its page.
    let band: Vec<&Cycle> =
        s.db.cycles
            .iter()
            .filter(|c| c.project.is_empty() && c.to >= 0 && c.from < end)
            .collect();
    let first = AXIS_H + if band.is_empty() { 0.0 } else { CYCLE_H };

    let title = |w: f32, l: &str| txt(l, META, t.ink3).w(w);
    let names = col()
        .child(
            row()
                .h(32.0)
                .pt(6.0)
                .items_start()
                .child(title(PROJECT_W, "Project"))
                .child(title(HEALTH_W, "Health"))
                .child(title(NEXT_W, "Next milestone")),
        )
        .children((!band.is_empty()).then(|| {
            row()
                .h(CYCLE_H)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .child(txt("Cycles", BODY, t.ink3))
        }))
        .children(s.db.active().map(|p| {
            let e = row()
                .h(ROW_H)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .hover_fill(t.hover)
                .child(
                    row()
                        .w(PROJECT_W)
                        .pr(12.0)
                        .gap(8.0)
                        .items_center()
                        .child(bead(t, p.bead))
                        .child(cut(&p.name, MEDIUM, t.ink)),
                )
                .child(
                    row()
                        .w(HEALTH_W)
                        .gap(8.0)
                        .items_center()
                        .child(health_dot(t, p.health))
                        .child(txt(p.health.name(), BODY, t.ink)),
                )
                .child(next_milestone(s, p, p.ms.iter().find(|m| !hit(p, m))));
            let id = p.id.clone();
            let e = focusable(
                e.role("button")
                    .label(format!("{}, {}", p.name, p.health.name()))
                    .on_press(on(Act::OpenProject(p.id.clone()))),
                t,
            );
            actions::menu(e, move |_| On::Project(id.clone()))
        }));

    let bottom = first + ROW_H * s.db.active().count() as f32;
    let mut chart = el()
        .key("chart")
        .grow(1.0)
        .min_w(CHART_MIN)
        .h(bottom)
        .clip_x();
    // Every month has its line. Names are left out before they would touch, or lie under today's.
    // February is the narrowest one.
    let step = (MONTH_W / (x(28) * width)).ceil().max(1.0) as usize;
    let now = x(tl.today) * width;
    for (n, (at, d)) in months.iter().enumerate() {
        let left = x(*d) * width + 8.0;
        let covered = left < now && left + MONTH_W - 12.0 > now - TODAY_W - 4.0;
        if n % step == 0 && !covered {
            chart = chart.child(
                txt(at.format("%b").to_string(), META, t.ink3)
                    .key(format!("month-{n}"))
                    .pin(None, Some(6.0), None, None)
                    .left_frac(x(*d))
                    .ml(8.0),
            );
        }
        chart = chart.child(
            el().key(format!("line-{n}"))
                .pin(None, Some(32.0), None, Some(0.0))
                .left_frac(x(*d))
                .w(1.0)
                .fill(t.line),
        );
    }
    let runs = band.iter().any(|c| c.from <= tl.today && tl.today <= c.to);
    if !band.is_empty() {
        chart = chart.child(
            el().key("band")
                .pin(Some(0.0), Some(first - 1.0), Some(0.0), None)
                .h(1.0)
                .fill(t.line),
        );
    }
    for c in band {
        // The last day belongs to it.
        let (from, to) = (c.from.max(0), (c.to + 1).min(end));
        let name = format!("{}, {}", c.name, c.dates);
        let mut e = row()
            .key(format!("band-{}", c.id))
            .pin(None, Some(AXIS_H + 6.0), None, None)
            .left_frac(x(from))
            .w_frac(x(to - from))
            .h(20.0)
            .px(6.0)
            .items_center()
            .radius(5.0)
            .border(1.0, t.line2)
            .hover_fill(t.hover);
        if c.from <= tl.today && tl.today <= c.to {
            e = e.fill(t.plate);
        }
        // A name that would be cut to two letters says nothing. The hint has it.
        if x(to - from) * width > (12.0 + 5.9 * c.name.chars().count() as f32).min(60.0) {
            e = e.child(cut(&c.name, META, t.ink2));
        }
        let e = e.role("button").label(&*name).help(name);
        chart = chart.child(focusable(e.on_press(on(Act::ProjectTab(PTab::Cycles))), t));
    }
    for (n, p) in s.db.active().enumerate() {
        let top = first + ROW_H * n as f32;
        let (start, target) = s.ends(p);
        let from = start.map_or(p.from, |d| s.day_at(d));
        let to = target.map(|d| s.day_at(d));
        chart = chart.child(
            el().key(format!("lane-{}", p.id))
                .pin(Some(0.0), Some(top + ROW_H - 1.0), Some(0.0), None)
                .h(1.0)
                .fill(t.line),
        );
        let (d, total) = s.db.progress(&p.id);
        if let Some(to) = to.filter(|to| *to > from) {
            let share = if total == 0 {
                0.0
            } else {
                d as f32 / total as f32
            };
            let bar = el()
                .pin(None, Some(top + 14.0), None, None)
                .left_frac(x(from))
                .w_frac(x(to - from))
                .h(BAR_H)
                .radius(6.0)
                .fill(t.plate)
                .border(1.0, t.line2)
                .clip_rounded(6.0)
                .child(
                    el().absolute(0.0, 0.0)
                        .h(BAR_H)
                        .w_frac(share)
                        .fill(t.progress),
                );
            let bar = bar
                .key(format!("bar-{}", p.id))
                .role("button")
                .label(format!("{}, {}", p.name, plan::done_of(d, total)));
            chart = chart.child(focusable(
                bar.on_press(on(Act::OpenProject(p.id.clone()))),
                t,
            ));
        }
        // Overdue is one calm line from the missed date to today. The words stand in the column.
        if p.health == Health::Off
            && let Some(to) = to.filter(|to| *to < tl.today)
        {
            chart = chart.child(
                row()
                    .key(format!("late-{}", p.id))
                    .pin(None, Some(top + ROW_H / 2.0 - 1.0), None, None)
                    .left_frac(x(to))
                    .w_frac(x(tl.today - to))
                    .pl(MARK / 2.0 + 3.0)
                    .pr(4.0)
                    .child(el().h(2.0).grow(1.0).radius(1.0).fill(t.needs.glyph))
                    .inert(),
            );
        }
        // The middle of every mark is its date, also at the end of a bar.
        for m in &p.ms {
            let e = diamond(t, hit(p, m), MARK)
                .pin(None, Some(top + (ROW_H - MARK) / 2.0), None, None)
                .left_frac(x(m.day))
                .ml(-MARK / 2.0);
            let name = format!("{}, {}", m.name, m.date);
            let e = e.key(format!("mark-{}", m.id));
            chart = chart.child(e.role("image").label(&*name).help(name));
        }
    }
    // The line steps aside for the name of the cycle that runs.
    let line = |key: &str, top: f32| {
        el().key(key.to_string())
            .pin(None, Some(top), None, None)
            .left_frac(x(tl.today))
            .ml(-0.75)
            .w(1.5)
            .fill(t.ink)
            .inert()
    };
    let start = if runs { AXIS_H + 26.0 } else { 8.0 };
    chart = chart
        .children(runs.then(|| line("today-top", 8.0).h(AXIS_H - 2.0)))
        .child(line("today", start).h(bottom - start))
        .child(
            row()
                .key("today-label")
                .pin(None, Some(5.0), None, None)
                .left_frac(x(tl.today))
                // Wide enough to cover a month name it would otherwise cut.
                .ml(-TODAY_W - 4.0)
                .w(TODAY_W)
                .h(20.0)
                .items_center()
                .justify_end()
                .radius(4.0)
                .fill(t.panel_solid)
                .child(txt(&tl.today_label, num(META_M), t.ink)),
        );
    let key = |g: El, l: &str| {
        row()
            .gap(6.0)
            .items_center()
            .child(g)
            .child(txt(l, META, t.ink3))
    };
    let share = el()
        .size(16.0, 10.0)
        .radius(3.0)
        .fill(t.plate)
        .border(1.0, t.line2)
        .clip_rounded(3.0);
    let share = share.child(el().absolute(0.0, 0.0).size(9.0, 10.0).fill(t.progress));
    scroll("roadmap")
        .child(row().px(16.0).pt(12.0).pb(12.0).child(names).child(chart))
        .child(
            row()
                .px(16.0)
                .pb(24.0)
                .gap(16.0)
                .child(key(diamond(t, true, 10.0), "Milestone reached"))
                .child(key(diamond(t, false, 10.0), "Milestone ahead"))
                .child(key(share, "Share of issues done")),
        )
}

// ── Cycles ─────────────────────────────────────────────────────────────────

fn cycles(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    let Some(c) = &s.db.cycle else {
        if s.db.cycles.is_empty() {
            let hint = "Two weeks with a start and an end, for one project or for everybody.";
            return empty(t, "No cycles yet", hint, None);
        }
        let none = txt("No cycle is running", LEAD, t.ink2);
        return scroll("cycles")
            .pb(48.0)
            .child(row().px(16.0).pt(24.0).pb(8.0).child(none))
            .child(plan::other_cycles(s));
    };
    let pool = s.pool();
    let n = |st: St| pool.iter().filter(|i| i.st == st).count() as f32;
    let (done, work) = (n(St::Done), n(St::Working));
    let rest = (pool.len() as f32 - done - work).max(0.0);
    let part = |share: f32, c| el().h(6.0).w(0.0).grow(share).fill(c);
    let head = col()
        .px(24.0)
        .pt(24.0)
        .pb(16.0)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(plan::cycle_press(
                    s,
                    c,
                    row()
                        .min_w(0.0)
                        .shrink()
                        .px(6.0)
                        .mx(-6.0)
                        .radius(6.0)
                        .gap(8.0)
                        .items_center()
                        .child(cut(&c.name, LEAD.lh(20.0), t.ink))
                        .child(txt(format!("{}, {}", c.dates, c.note), num(BODY), t.ink3)),
                ))
                .child(gap())
                .child(txt(
                    plan::done_of(done as usize, pool.len()),
                    num(BODY),
                    t.ink2,
                )),
        )
        .child(
            row()
                .mt(12.0)
                .h(6.0)
                .gap(2.0)
                .radius(3.0)
                .clip_rounded(3.0)
                .children(
                    [(done, t.ink2), (work, t.idle), (rest, t.line2)]
                        .into_iter()
                        .filter(|x| x.0 > 0.0)
                        .map(|(v, c)| part(v, c)),
                ),
        );
    let id = c.id.clone();
    let head = actions::menu(head, move |_| On::Cycle(id.clone()));
    scroll("cycles")
        .pb(48.0)
        .child(head)
        .child(groups(s, cx))
        .child(plan::other_cycles(s))
}

// ── Project page ───────────────────────────────────────────────────────────

fn page(s: &State, p: &Project, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    let (d, n) = s.db.progress(&p.id);
    let health = Health::SET
        .map(|h| {
            (
                if p.health == h {
                    Some(health_dot(t, h))
                } else {
                    None
                },
                h.name().to_string(),
                p.health == h,
                Act::Health(h),
            )
        })
        .to_vec();
    let top = head(t)
        .child(link(t, "Projects", t.ink2, Act::Go(Screen::Projects)))
        .child(txt("/", BODY, t.ink3))
        .child(bead(t, p.bead))
        .child(cut(&p.name, BOLD, t.ink));
    let top = contacts::header_end(s, p, top);
    if s.contacts.on {
        return col()
            .grow(1.0)
            .min_h(0.0)
            .child(top)
            .child(contacts::view(s, cx));
    }
    let facts = row()
        .flex_wrap()
        .gap(20.0)
        .mt(20.0)
        .items_center()
        .child(segment(t, "Health", health))
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(progress_ring(t, d, n))
                .child(txt(
                    plan::done_of(d, n),
                    num(BODY),
                    if n == 0 { t.ink3 } else { t.ink },
                )),
        )
        .children(plan::facts(s, p));
    let mut inner = col()
        .w_full()
        .max_w(824.0)
        .px(32.0)
        .pt(28.0)
        .pb(20.0)
        .child(plan::title(s, p))
        .child(facts)
        .children(plan::settings(s, p))
        .children(plan::milestones(s, p))
        .children(plan::own_cycles(s, p));
    if p.product {
        inner = inner.child(row().mt(28.0).child(lists::sides(s)));
    }
    col().grow(1.0).min_h(0.0).child(top).child(
        scroll(&format!("project-{}", p.id))
            .items_center()
            .child(inner)
            .child(
                col()
                    .w_full()
                    .max_w(824.0)
                    .px(16.0)
                    .pb(64.0)
                    .child(groups(s, cx)),
            ),
    )
}
