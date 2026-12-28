//! Projects: overview, roadmap, cycles, project page. Also the list of saved views.
use super::contacts;
use super::issues::{TIGHT, capsule, groups};
use super::widgets::*;
use crate::icons;
use crate::model::*;
use crate::state::{Act, PTab, Screen, State};
use rune::{Cx, El, col, el, row};

pub fn view(s: &State, cx: &mut Cx<State>, room: super::Room) -> El {
    if let Some(p) = s.proj.as_ref().and_then(|p| s.db.project(p)) {
        return page(s, p, cx, room);
    }
    let t = &s.t;
    let mut tabs = vec![("Overview", PTab::Overview), ("Roadmap", PTab::Roadmap)];
    if s.db.cycle.is_some() {
        tabs.push(("Cycles", PTab::Cycles));
    }
    let mut tabs: Vec<_> = tabs
        .into_iter()
        .map(|(l, v)| (l.to_string(), s.ptab == v, Act::ProjectTab(v)))
        .collect();
    let new = button(
        t,
        Kind::Secondary,
        Some(&icons::PLUS),
        "New project",
        "",
        Act::NewProject,
    );
    // Of the three only the cycle is a list that goes on beside an open issue.
    let covered = match s.ptab {
        PTab::Cycles => room.covered,
        _ => 0.0,
    };
    let tight = covered > 0.0 && room.list() < TIGHT;
    let new = (!tight).then_some(new);
    if tight {
        tabs.retain(|x: &(String, bool, Act)| x.1);
    }
    let head = header(t, "Projects", tabs, new.into_iter().collect());
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(head.pr(10.0 + covered))
        .child(match s.ptab {
            PTab::Overview => overview(s),
            PTab::Roadmap => roadmap(s, room.width),
            PTab::Cycles => cycles(s, cx, room),
        })
        .children((!s.sel.is_empty()).then(|| capsule(s)))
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
        ("Target", 70.0),
    ];
    let rows = s.db.projects.iter().map(|p| {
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
        let target = match (p.target.as_str(), p.health) {
            ("", _) => txt("No date", BODY, t.ink3),
            (d, Health::Off) => txt(d, num(BODY), t.needs.ink),
            (d, _) => txt(d, num(BODY), t.ink2),
        };
        let e = table_row(t)
            .hover_fill(t.hover)
            .held(t.pressed)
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
                    format!("{d} of {n}"),
                    num(BODY),
                    t.ink,
                )),
            ))
            .child(cell(0.37, next))
            .child(cell(
                130.0,
                row()
                    .child(badge(s, &p.lead))
                    .child(cut(s.db.name(&p.lead), BODY, t.ink)),
            ))
            .child(cell(70.0, row().justify_end().child(target)).pr(0.0));
        focusable(
            e.key(format!("project-{}", p.id))
                .role("button")
                .label(&*p.name)
                .on_press(on(Act::OpenProject(p.id.clone()))),
            t,
        )
    });
    let (outer, inner) = tables("projects");
    outer.child(inner.child(table_head(t, &heads)).children(rows))
}

// ── Roadmap ────────────────────────────────────────────────────────────────

const ROW_H: f32 = 52.0;
const BAR_H: f32 = 24.0;
const MARK: f32 = 12.0;
const PROJECT_W: f32 = 136.0;
const HEALTH_W: f32 = 84.0;
const NEXT_W: f32 = 156.0;
const CHART_W: f32 = 380.0;
/// Day and month of today.
const TODAY_W: f32 = 44.0;

/// Name above date, always in the same column, so the axis carries marks and nothing else.
fn next_milestone(s: &State, p: &Project, next: Option<&Milestone>) -> El {
    let t = &s.t;
    let e = col().w(NEXT_W).pr(12.0);
    let Some(m) = next else {
        let words = match p.target.as_str() {
            "" => "No target date".to_string(),
            d => format!("Target {d}"),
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

fn roadmap(s: &State, width: f32) -> El {
    let t = &s.t;
    let tl = &s.db.timeline;
    let span = tl.span.max(1) as f32;
    let x = move |d: i32| d as f32 / span;
    let hit = |p: &Project, m: &Milestone| m.day < tl.today && p.health != Health::Off;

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
        .children(s.db.projects.iter().map(|p| {
            let e = row()
                .h(ROW_H)
                .items_center()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .hover_fill(t.hover)
                .held(t.pressed)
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
            focusable(
                e.role("button")
                    .label(format!("{}, {}", p.name, p.health.name()))
                    .on_press(on(Act::OpenProject(p.id.clone()))),
                t,
            )
        }));

    let mut chart = el()
        .key("chart")
        .grow(1.0)
        .min_w(CHART_W)
        .h(32.0 + ROW_H * s.db.projects.len() as f32)
        .clip_x();
    // Today stands left of its line, or right of it when the month has just begun, so it never
    // covers the month before or after. It names its own month, whose name goes where it would touch.
    let wide = (width - 32.0 - PROJECT_W - HEALTH_W - NEXT_W).max(CHART_W);
    let month = tl.months.iter().map(|m| m.1).filter(|d| *d <= tl.today);
    let month = month.max();
    let since = x(tl.today - month.unwrap_or(0)) * wide;
    let left = since >= TODAY_W - 8.0;
    let room = left && since >= 2.0 * TODAY_W;
    for (name, d) in &tl.months {
        if room || Some(*d) != month {
            chart = chart.child(
                txt(name, META, t.ink3)
                    .pin(None, Some(6.0), None, None)
                    .left_frac(x(*d))
                    .ml(8.0),
            );
        }
        chart = chart.child(
            el().pin(None, Some(32.0), None, Some(0.0))
                .left_frac(x(*d))
                .w(1.0)
                .fill(t.line),
        );
    }
    for (n, p) in s.db.projects.iter().enumerate() {
        let top = 32.0 + ROW_H * n as f32;
        chart = chart.child(
            el().pin(Some(0.0), Some(top + ROW_H - 1.0), Some(0.0), None)
                .h(1.0)
                .fill(t.line),
        );
        let (d, total) = s.db.progress(&p.id);
        if p.to > p.from {
            let share = if total == 0 {
                0.0
            } else {
                d as f32 / total as f32
            };
            let bar = el()
                .pin(None, Some(top + 14.0), None, None)
                .left_frac(x(p.from))
                .w_frac(x(p.to - p.from))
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
                .role("button")
                .label(format!("{}, {d} of {total} done", p.name));
            chart = chart.child(focusable(
                bar.on_press(on(Act::OpenProject(p.id.clone()))),
                t,
            ));
        }
        // Overdue is one calm line from the missed date to today. The words stand in the column.
        if p.health == Health::Off && p.to > 0 && p.to < tl.today {
            chart = chart.child(
                row()
                    .pin(None, Some(top + ROW_H / 2.0 - 1.0), None, None)
                    .left_frac(x(p.to))
                    .w_frac(x(tl.today - p.to))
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
            chart = chart.child(e.role("image").label(&*name).help(name));
        }
    }
    chart = chart
        .child(
            el().pin(None, Some(8.0), None, Some(0.0))
                .left_frac(x(tl.today))
                .ml(-0.75)
                .w(1.5)
                .fill(t.ink)
                .inert(),
        )
        .child(
            row()
                .pin(None, Some(5.0), None, None)
                .left_frac(x(tl.today))
                .ml(if left { -4.0 - TODAY_W } else { 4.0 })
                .w(TODAY_W)
                .h(20.0)
                .items_center()
                .child(gap().grow(if left { 1.0 } else { 0.0 }))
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

fn cycles(s: &State, cx: &mut Cx<State>, room: super::Room) -> El {
    let t = &s.t;
    let Some(c) = &s.db.cycle else {
        return empty(t, "No cycle is running", "", None);
    };
    let pool: Vec<_> = s.db.issues.iter().filter(|i| s.shows(i)).collect();
    let n = |st: St| pool.iter().filter(|i| i.st == st).count() as f32;
    let (done, work) = (n(St::Done), n(St::Working));
    let rest = (pool.len() as f32 - done - work).max(0.0);
    let part = |share: f32, c| el().h(6.0).w(0.0).grow(share).fill(c);
    // Beside a panel in a small window how far it is matters more than its days.
    let tight = room.list() < TIGHT;
    let days = (!tight).then(|| cut(format!("{}, {}", c.dates, c.note), num(BODY), t.ink3));
    let head = col()
        .px(if tight { 16.0 } else { 24.0 })
        .pt(24.0)
        .pb(16.0)
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(cut(&c.name, LEAD.lh(20.0), t.ink))
                .children(days)
                .child(gap())
                .child(txt(
                    format!("{} of {} done", done as usize, pool.len()),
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
    let mut e = scroll("cycles")
        .mr(room.covered)
        .pb(48.0)
        .child(head)
        .child(groups(s, cx, room.list()));
    if !s.db.earlier.is_empty() {
        e = e.child(
            row()
                .h(32.0)
                .mt(12.0)
                .px(16.0)
                .items_center()
                .child(txt("Earlier", MEDIUM, t.ink2)),
        );
    }
    e.children(s.db.earlier.iter().map(|c| {
        row()
            .h(36.0)
            .px(16.0)
            .gap(10.0)
            .items_center()
            .child(cut(&c.name, MEDIUM, t.ink))
            .children((!tight).then(|| cut(&c.dates, num(BODY), t.ink3)))
            .child(gap())
            .child(txt(&c.note, num(BODY), t.ink3))
    }))
}

// ── Project page ───────────────────────────────────────────────────────────

fn page(s: &State, p: &Project, cx: &mut Cx<State>, room: super::Room) -> El {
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
    // The panel of an issue covers the header as well, that of a contact begins below it.
    let covered = if s.open.is_some() { room.covered } else { 0.0 };
    let top = contacts::header_end(s, p, top, room.width - covered).pr(10.0 + covered);
    if s.contacts.on {
        return col()
            .grow(1.0)
            .min_h(0.0)
            .child(top)
            .child(contacts::view(s, cx, room));
    }
    let facts = row()
        .flex_wrap()
        .gap(20.0)
        .mt(20.0)
        .items_center()
        .child(segments(t, "Health", health))
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(progress_ring(t, d, n))
                .child(txt(format!("{d} of {n} done"), num(BODY), t.ink)),
        )
        .child(
            row()
                .gap(8.0)
                .max_w_full()
                .items_center()
                .child(badge(s, &p.lead))
                .child(cut(s.db.name(&p.lead), BODY, t.ink)),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(ic(&icons::CALENDAR, 14.0, t.ink2))
                .child(txt(
                    if p.target.is_empty() {
                        "No date"
                    } else {
                        &p.target
                    },
                    num(BODY),
                    t.ink2,
                )),
        );
    let mut inner = col()
        .w_full()
        .max_w(824.0)
        .px(if room.list() < TIGHT { 16.0 } else { 32.0 })
        .pt(28.0)
        .pb(20.0)
        .child(para(&p.name, TITLE, t.ink).role("heading"))
        .child(para(&p.goal, CONTEXT, t.ink2).mt(4.0))
        .child(facts);
    if !p.ms.is_empty() {
        let today = s.db.timeline.today;
        inner = inner.child(
            col()
                .mt(24.0)
                .child(txt("Milestones", BOLD, t.ink).mb(8.0))
                .children(p.ms.iter().map(|m| {
                    let past = m.day < today;
                    let late = past && p.health == Health::Off;
                    let date = if late {
                        format!("{}, {} days late", m.date, today - m.day)
                    } else {
                        m.date.clone()
                    };
                    row()
                        .h(32.0)
                        .gap(8.0)
                        .items_center()
                        .child(diamond(t, past && !late, 12.0))
                        .child(cut(
                            &m.name,
                            BODY,
                            if past && !late { t.ink3 } else { t.ink },
                        ))
                        .child(gap())
                        .child(txt(
                            date,
                            num(BODY),
                            if late { t.needs.ink } else { t.ink3 },
                        ))
                })),
        );
    }
    if p.product {
        let part = |x: Side, l: &str| (None, l.to_string(), s.side == x, Act::Side(x));
        inner = inner.child(row().mt(28.0).child(segment(
            t,
            "Side",
            vec![part(Side::Sales, "Sales"), part(Side::Product, "Product")],
        )));
    }
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(top)
        .child(
            scroll(&format!("project-{}", p.id))
                .mr(room.covered)
                .items_center()
                .child(inner)
                .child(col().w_full().max_w(824.0).px(16.0).pb(64.0).child(groups(
                    s,
                    cx,
                    room.list().min(824.0) - 32.0,
                ))),
        )
        .children((!s.sel.is_empty()).then(|| capsule(s)))
}

pub fn saved_views(s: &State) -> El {
    let t = &s.t;
    let rows = s.db.views.iter().map(|v| {
        let n =
            s.db.issues
                .iter()
                .filter(|i| s.db.matches(i, &v.filter))
                .count();
        let e = table_row(t)
            .hover_fill(t.hover)
            .held(t.pressed)
            .child(cell(240.0, row().child(cut(&v.name, MEDIUM, t.ink))))
            .child(cell(0.0, row().child(cut(&v.caption, BODY, t.ink2))))
            .child(
                cell(
                    60.0,
                    row()
                        .justify_end()
                        .child(txt(n.to_string(), num(BODY), t.ink)),
                )
                .pr(0.0),
            );
        focusable(
            e.role("button")
                .label(&*v.name)
                .on_press(on(Act::View(v.name.clone()))),
            t,
        )
    });
    let (outer, inner) = tables("views");
    let head = table_head(t, &[("View", 240.0), ("Shows", 0.0), ("Issues", 60.0)]);
    let hint = txt("Filter any issue list, then press Save view.", META, t.ink3)
        .px(8.0)
        .mt(14.0);
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(t, "Views", vec![], vec![]))
        .child(outer.child(inner.child(head).children(rows).child(hint)))
}
