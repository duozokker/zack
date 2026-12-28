//! Projects: overview, roadmap, cycles, project page. Also the list of saved views.
use super::contacts;
use super::issues::{capsule, groups};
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
    let tabs = tabs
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
    )
    .test_id("new-project");
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(t, "Projects", tabs, vec![new]))
        .child(match s.ptab {
            PTab::Overview => overview(s),
            PTab::Roadmap => roadmap(s),
            PTab::Cycles => cycles(s, cx),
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
            Some(m) => row()
                .child(cut(&m.name, BODY, t.ink).test_id(".milestone"))
                .child(txt(&m.date, num(BODY), t.ink3).test_id(".date")),
            None => row().child(txt("None yet", BODY, t.ink3).test_id(".milestone")),
        };
        let target = match (p.target.as_str(), p.health) {
            ("", _) => txt("No date", BODY, t.ink3),
            (d, Health::Off) => txt(d, num(BODY), t.needs.ink),
            (d, _) => txt(d, num(BODY), t.ink2),
        };
        let e = table_row(t)
            .hover_fill(t.hover)
            .test_id("project")
            .child(cell(
                0.3,
                row()
                    .child(bead(t, p.bead))
                    .child(cut(&p.name, MEDIUM, t.ink).test_id(".name")),
            ))
            .child(cell(
                0.17,
                row()
                    .child(health_dot(t, p.health))
                    .child(txt(p.health.name(), BODY, t.ink).test_id(".health")),
            ))
            .child(cell(
                0.16,
                row()
                    .child(progress_ring(t, d, n))
                    .child(txt(format!("{d} of {n}"), num(BODY), t.ink).test_id(".progress")),
            ))
            .child(cell(0.37, next))
            .child(cell(
                130.0,
                row()
                    .child(badge(s, &p.lead))
                    .child(cut(s.db.name(&p.lead), BODY, t.ink).test_id(".lead")),
            ))
            .child(cell(70.0, row().justify_end().child(target.test_id(".target"))).pr(0.0));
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

/// Name above date, always in the same column, so the axis carries marks and nothing else.
fn next_milestone(s: &State, p: &Project, next: Option<&Milestone>) -> El {
    let t = &s.t;
    let e = col().w(NEXT_W).pr(12.0);
    let Some(m) = next else {
        let words = match p.target.as_str() {
            "" => "No target date".to_string(),
            d => format!("Target {d}"),
        };
        return e.child(cut(words, BODY, t.ink3).test_id(".target"));
    };
    let mut date = row()
        .gap(6.0)
        .child(txt(&m.date, num(META), t.ink3).test_id(".date"));
    let late = s.db.timeline.today - m.day;
    if late > 0 {
        let days = if late == 1 { "day" } else { "days" };
        let words = txt(format!("{late} {days} late"), num(META_M), t.needs.ink);
        date = date.child(words.test_id(".late"));
    }
    e.child(cut(&m.name, BODY, t.ink).test_id(".milestone"))
        .child(date)
}

fn roadmap(s: &State) -> El {
    let t = &s.t;
    let tl = &s.db.timeline;
    let span = tl.span.max(1) as f32;
    let x = move |d: i32| d as f32 / span;
    let hit = |p: &Project, m: &Milestone| m.day < tl.today && p.health != Health::Off;

    let title = |w: f32, l: &str| {
        let name = format!("head-{}", l.to_lowercase().replace(' ', "-"));
        txt(l, META, t.ink3).w(w).test_id(name)
    };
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
                .child(
                    row()
                        .w(PROJECT_W)
                        .pr(12.0)
                        .gap(8.0)
                        .items_center()
                        .child(bead(t, p.bead))
                        .child(cut(&p.name, MEDIUM, t.ink).test_id(".name")),
                )
                .child(
                    row()
                        .w(HEALTH_W)
                        .gap(8.0)
                        .items_center()
                        .child(health_dot(t, p.health))
                        .child(txt(p.health.name(), BODY, t.ink).test_id(".health")),
                )
                .child(next_milestone(s, p, p.ms.iter().find(|m| !hit(p, m))))
                .test_id("roadmap-row");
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
        .min_w(380.0)
        .h(32.0 + ROW_H * s.db.projects.len() as f32)
        .clip_x();
    for (name, d) in &tl.months {
        chart = chart
            .child(
                txt(name, META, t.ink3)
                    .test_id("month")
                    .pin(None, Some(6.0), None, None)
                    .left_frac(x(*d))
                    .ml(8.0),
            )
            .child(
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
                .label(format!("{}, {d} of {total} done", p.name))
                .test_id("roadmap-bar");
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
            let e = e.role("image").label(&*name).help(name);
            chart = chart.child(e.test_id("milestone-mark"));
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
                // Wide enough to cover a month name it would otherwise cut.
                .ml(-66.0)
                .w(62.0)
                .h(20.0)
                .items_center()
                .justify_end()
                .radius(4.0)
                .fill(t.panel_solid)
                .test_id("today")
                .child(txt(&tl.today_label, num(META_M), t.ink)),
        );
    let key = |g: El, l: &str| {
        row()
            .gap(6.0)
            .items_center()
            .child(g)
            .child(txt(l, META, t.ink3))
            .test_id("legend")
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
        return empty(t, "No cycle is running", "", None);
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
                .child(txt(&c.name, LEAD.lh(20.0), t.ink).test_id("cycle-name"))
                .child(
                    txt(format!("{}, {}", c.dates, c.note), num(BODY), t.ink3)
                        .test_id("cycle-dates"),
                )
                .child(gap())
                .child(
                    txt(
                        format!("{} of {} done", done as usize, pool.len()),
                        num(BODY),
                        t.ink2,
                    )
                    .test_id("cycle-count"),
                ),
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
    let mut e = scroll("cycles").pb(48.0).child(head).child(groups(s, cx));
    if !s.db.earlier.is_empty() {
        e = e.child(
            row()
                .h(32.0)
                .mt(12.0)
                .px(16.0)
                .items_center()
                .child(txt("Earlier", MEDIUM, t.ink2))
                .test_id("earlier-head"),
        );
    }
    e.children(s.db.earlier.iter().map(|c| {
        row()
            .h(36.0)
            .px(16.0)
            .gap(10.0)
            .items_center()
            .child(txt(&c.name, MEDIUM, t.ink).test_id(".name"))
            .child(txt(&c.dates, num(BODY), t.ink3).test_id(".dates"))
            .child(gap())
            .child(txt(&c.note, num(BODY), t.ink3).test_id(".note"))
            .test_id("earlier-cycle")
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
        .child(link(t, "Projects", t.ink2, Act::Go(Screen::Projects)).test_id("project-crumb"))
        .child(txt("/", BODY, t.ink3).test_id("crumb-slash"))
        .child(bead(t, p.bead))
        .child(cut(&p.name, BOLD, t.ink).test_id("project-name"));
    let top = contacts::header_end(s, p, top);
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
        .child(segment(t, "Health", health).test_id("health-switch"))
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(progress_ring(t, d, n))
                .child(txt(format!("{d} of {n} done"), num(BODY), t.ink))
                .test_id("project-progress"),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(badge(s, &p.lead))
                .child(txt(s.db.name(&p.lead), BODY, t.ink).test_id(".name"))
                .test_id("project-lead"),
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
                ))
                .test_id("project-target"),
        );
    let mut inner = col()
        .w_full()
        .max_w(824.0)
        .px(32.0)
        .pt(28.0)
        .pb(20.0)
        .child(
            txt(&p.name, TITLE, t.ink)
                .role("heading")
                .test_id("project-title"),
        )
        .child(
            para(&p.goal, CONTEXT, t.ink2)
                .mt(4.0)
                .test_id("project-goal"),
        )
        .child(facts);
    if !p.ms.is_empty() {
        let today = s.db.timeline.today;
        inner = inner.child(
            col()
                .mt(24.0)
                .child(
                    txt("Milestones", BOLD, t.ink)
                        .mb(8.0)
                        .test_id("milestones-head"),
                )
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
                        .child(
                            txt(&m.name, BODY, if past && !late { t.ink3 } else { t.ink })
                                .test_id(".name"),
                        )
                        .child(gap())
                        .child(
                            txt(date, num(BODY), if late { t.needs.ink } else { t.ink3 })
                                .test_id(".date"),
                        )
                        .test_id("milestone")
                })),
        );
    }
    if p.product {
        let part = |x: Side, l: &str| (None, l.to_string(), s.side == x, Act::Side(x));
        let sides = vec![part(Side::Sales, "Sales"), part(Side::Product, "Product")];
        let sides = segment(t, "Side", sides).test_id("side-switch");
        inner = inner.child(row().mt(28.0).child(sides));
    }
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(top)
        .child(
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
            .test_id("saved-view")
            .child(cell(
                240.0,
                row().child(cut(&v.name, MEDIUM, t.ink).test_id(".name")),
            ))
            .child(cell(
                0.0,
                row().child(cut(&v.caption, BODY, t.ink2).test_id(".caption")),
            ))
            .child(
                cell(
                    60.0,
                    row()
                        .justify_end()
                        .child(txt(n.to_string(), num(BODY), t.ink).test_id(".count")),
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
        .mt(14.0)
        .test_id("views-hint");
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(t, "Views", vec![], vec![]))
        .child(outer.child(inner.child(head).children(rows).child(hint)))
}
