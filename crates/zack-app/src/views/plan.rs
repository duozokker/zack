//! What can be changed about a project where it stands, its milestones and cycles, the small forms
//! for them, and the projects that were put away.
use super::overlays::{close, grow};
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
use crate::state::plan::{Do, End, Part, Said, Sheet, Typing, Zoom, days_left};
use crate::state::{Act, State};
use rune::{Align, El, Side as Edge, TextEdit, TextStyle, col, el, row, text_input};

fn act(d: Do) -> Act {
    Act::Plan(d)
}
/// Text that can be pressed to change it. Its fill reaches 6 past the words on both sides.
fn press(s: &State, e: El, key: &str, name: String, act: Act) -> El {
    let e = e.px(6.0).mx(-6.0).radius(6.0).hover_fill(s.t.hover);
    focusable(
        e.key(key.to_string())
            .role("button")
            .label(name)
            .on_press(on(act)),
        &s.t,
    )
}

// ── The header of a project page ───────────────────────────────────────────

fn typed(s: &State, key: &str, name: &str, hint: &str, style: TextStyle, ink: rune::Color) -> El {
    text_input(&s.plan.words, style)
        .key(key.to_string())
        .label(name.to_string())
        .placeholder(hint.to_string(), s.t.ink3)
        .color(ink)
        .wrap()
        .on_edit(|s: &mut State| &mut s.plan.words)
        .on_submit(|s: &mut State, tx| {
            tx.instant();
            s.commit_inspector();
            tx.blur();
        })
}
/// Name and goal. Each is a field from the moment somebody presses it.
pub fn title(s: &State, p: &Project) -> El {
    let t = &s.t;
    let typing = s.plan.typing.as_ref();
    let now = |x| typing.is_some_and(|(id, what)| *id == p.id && *what == x);
    let fixed = p.archived;
    let name = if now(Typing::Name) {
        typed(s, "plan-name", "Name", "Name", TITLE, t.ink)
    } else {
        let e = para(&p.name, TITLE, t.ink);
        let e = row().child(e.shrink().min_w(0.0).role("heading"));
        if fixed {
            e
        } else {
            let label = format!("Name: {}", p.name);
            press(s, e, "plan-name-text", label, act(Do::Name(p.id.clone()))).self_start()
        }
    };
    const HINT: &str = "What is true when it is done?";
    let goal = if now(Typing::Goal) {
        Some(typed(s, "plan-goal", "Goal", HINT, CONTEXT, t.ink2))
    } else if fixed {
        (!p.goal.is_empty()).then(|| para(&p.goal, CONTEXT, t.ink2))
    } else {
        let (text, ink, label) = match p.goal.as_str() {
            "" => ("Add a goal", t.ink3, "Add a goal".to_string()),
            g => (g, t.ink2, format!("Goal: {g}")),
        };
        let e = row().child(para(text, CONTEXT, ink).shrink().min_w(0.0));
        Some(press(s, e, "plan-goal-text", label, act(Do::Goal(p.id.clone()))).self_start())
    };
    col().child(name).children(goal.map(|g| g.mt(4.0)))
}
/// Lead, start and target.
pub fn facts(s: &State, p: &Project) -> [El; 2] {
    let t = &s.t;
    let fact = |e: El, key: &str, name: String, d: Do| {
        let e = e.h(28.0).items_center();
        if p.archived {
            e
        } else {
            press(s, e, key, name, act(d))
        }
    };
    let who = if p.lead.is_empty() {
        "No lead"
    } else {
        s.db.name(&p.lead)
    };
    let ink = if p.lead.is_empty() { t.ink3 } else { t.ink };
    let lead = row()
        .gap(8.0)
        .max_w(240.0)
        .child(badge(s, &p.lead))
        .child(cut(who, BODY, ink));
    let lead = fact(
        lead,
        "plan-lead",
        format!("Lead: {who}"),
        Do::LeadMenu(p.id.clone()),
    );
    let (start, target) = s.ends(p);
    let end = |d: Option<chrono::NaiveDate>, none: &str, key: &str, name: &str, end| {
        let (l, c) = match d {
            Some(d) => (s.say_day(d), t.ink2),
            None => (none.to_string(), t.ink3),
        };
        let e = row().child(txt(&l, num(BODY), c));
        fact(e, key, format!("{name}: {l}"), Do::Day(p.id.clone(), end))
    };
    let mut days = row()
        .gap(8.0)
        .items_center()
        .child(ic(&icons::CALENDAR, 14.0, t.ink2))
        .child(end(start, "No start", "plan-start", "Start", End::Start));
    days = if start.is_some() && target.is_some() {
        days.child(txt("to", BODY, t.ink3))
    } else {
        days.child(el().w(4.0))
    };
    let target = end(target, "No target", "plan-target", "Target", End::Target);
    [lead, days.child(target)]
}

/// Stands under the facts of a project page: why it is not in the lists.
pub fn settings(s: &State, p: &Project) -> Option<El> {
    let t = &s.t;
    p.archived.then(|| {
        row()
            .mt(20.0)
            .h(40.0)
            .pl(12.0)
            .pr(6.0)
            .gap(8.0)
            .items_center()
            .radius(8.0)
            .border(1.0, t.line2)
            .child(txt(away_since(p, "Archived"), BODY, t.ink2))
            .child(gap())
            .child(
                button(
                    t,
                    Kind::Secondary,
                    None,
                    "Restore",
                    "",
                    act(Do::Restore(p.id.clone())),
                )
                .key("plan-restore"),
            )
    })
}
fn away_since(p: &Project, word: &str) -> String {
    match (p.quiet_since.as_str(), word) {
        ("", _) => word.into(),
        (day, "") => format!("quiet since {day}"),
        (day, _) => format!("{word}, quiet since {day}"),
    }
}

/// What opens the form for a new one, at the end of its list.
fn add(s: &State, key: &str, label: &str, d: Do) -> El {
    let t = &s.t;
    let e = row()
        .h(32.0)
        .gap(8.0)
        .items_center()
        .hover_group()
        .child(
            row()
                .w(12.0)
                .justify_center()
                .child(ic(&icons::PLUS, 12.0, t.ink3).group_color(t.ink)),
        )
        .child(txt(label, BODY, t.ink3).group_color(t.ink));
    press(s, e, key, format!("New {}", label.to_lowercase()), act(d)).self_start()
}
/// The milestones of a project, each a row that opens what can be done with it.
pub fn milestones(s: &State, p: &Project) -> Option<El> {
    let t = &s.t;
    let today = s.db.timeline.today;
    let mut e = col().mt(24.0);
    if p.ms.len() + p.undated.len() > 0 {
        e = e.child(txt("Milestones", BOLD, t.ink).mb(8.0).role("heading"));
    } else if p.archived {
        return None;
    }
    for m in p.ms.iter().chain(&p.undated) {
        let dated = !m.date.is_empty();
        let past = dated && m.day < today;
        let late = past && p.health == Health::Off;
        let date = match (dated, today - m.day) {
            (false, _) => "No day".to_string(),
            (_, 1) if late => format!("{}, 1 day late", m.date),
            (_, n) if late => format!("{}, {n} days late", m.date),
            _ => s.say_day(s.date_at(m.day)),
        };
        let line = row()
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
                &date,
                num(BODY),
                if late { t.needs.ink } else { t.ink3 },
            ));
        if p.archived {
            e = e.child(line);
            continue;
        }
        let id = m.id.clone();
        let line = press(
            s,
            line,
            &format!("milestone-{id}"),
            format!("{}, {date}", m.name),
            act(Do::MilestoneMenu(id.clone())),
        );
        e = e.child(actions::menu(line, move |_| On::Milestone(id.clone())));
    }
    if !p.archived {
        let new = Do::NewMilestone(p.id.clone());
        e = e.child(add(s, "new-milestone", "Milestone", new));
    }
    Some(e)
}
/// The cycles that belong to one project. Those of the workspace stand once, with all projects.
pub fn own_cycles(s: &State, p: &Project) -> Option<El> {
    let mine: Vec<&Cycle> = s.db.cycles.iter().filter(|c| c.project == p.id).collect();
    if mine.is_empty() {
        return None;
    }
    let today = s.db.timeline.today;
    let (over, open): (Vec<&Cycle>, Vec<&Cycle>) = mine.into_iter().partition(|c| c.to < today);
    let e = col()
        .mt(24.0)
        .mx(-6.0)
        .child(txt("Cycles", BOLD, s.t.ink).mx(6.0).mb(8.0).role("heading"))
        .children(open.into_iter().map(|c| cycle_row(s, c, false, 6.0)));
    Some(e.children(earlier(s, over, false, 6.0)))
}

// ── Cycles ─────────────────────────────────────────────────────────────────

/// "3 of 8 done".
pub fn done_of(done: usize, total: usize) -> String {
    match total {
        0 => "No issues".into(),
        n => format!("{done} of {n} done"),
    }
}
/// The same for a cycle. The sample data brings the words for a cycle whose issues it does not have.
fn count(s: &State, c: &Cycle) -> String {
    match s.cycle_progress(&c.id) {
        (_, 0) if !c.note.is_empty() && c.to < s.db.timeline.today => c.note.clone(),
        (d, n) => done_of(d, n),
    }
}
/// What opens the actions of a cycle, on its row or its title.
pub fn cycle_press(s: &State, c: &Cycle, e: El) -> El {
    let id = c.id.clone();
    let e = focusable(
        e.key(format!("cycle-{id}"))
            .role("button")
            .label(format!("{}, {}, {}", c.name, c.dates, count(s, c)))
            .hover_fill(s.t.hover)
            .on_press(on(act(Do::CycleMenu(id.clone())))),
        &s.t,
    );
    actions::menu(e, move |_| On::Cycle(id.clone()))
}
fn cycle_row(s: &State, c: &Cycle, project: bool, pad: f32) -> El {
    let t = &s.t;
    let today = s.db.timeline.today;
    let mut e = row()
        .h(36.0)
        .px(pad)
        .gap(10.0)
        .items_center()
        .radius(6.0)
        .child(cut(&c.name, MEDIUM, t.ink));
    if let Some(p) = s.db.project(&c.project).filter(|_| project) {
        e = e
            .child(bead(t, p.bead))
            .child(cut(&p.name, BODY, t.ink3).ml(-2.0));
    }
    let when = match (c.from - today, c.to - today) {
        (_, left) if left < 0 => String::new(),
        (from, left) if from <= 0 => days_left(left),
        (1, _) => "Starts tomorrow".into(),
        (n, _) => format!("Starts in {n} days"),
    };
    let e = e
        .child(txt(&c.dates, num(BODY), t.ink3))
        .child(gap())
        .child(txt(when, num(BODY), t.ink3))
        .child(
            row()
                .w(104.0)
                .justify_end()
                .child(txt(count(s, c), num(BODY), t.ink3)),
        );
    cycle_press(s, c, e)
}
/// The cycles that are over, newest first, folded to one line.
fn earlier(s: &State, mut over: Vec<&Cycle>, project: bool, pad: f32) -> Option<El> {
    let t = &s.t;
    if over.is_empty() {
        return None;
    }
    over.reverse();
    let open = s.plan.earlier;
    let head = row()
        .h(32.0)
        .px(pad)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .child(txt("Earlier", MEDIUM, t.ink2))
        .child(txt(over.len().to_string(), num(BODY), t.ink3))
        .child(gap())
        .child(ic(
            if open { &icons::DOWN } else { &icons::CHEV },
            12.0,
            t.ink3,
        ));
    let head = focusable(
        head.key("cycles-earlier")
            .role("button")
            .label(format!("Earlier, {}", over.len()))
            .expanded(open)
            .on_press(on(act(Do::FoldEarlier))),
        t,
    );
    let mut e = col().mt(4.0).child(head);
    if open {
        e = e.children(over.into_iter().map(|c| cycle_row(s, c, project, pad)));
    }
    Some(e)
}
/// Under the running cycle: the others that run, what comes, and what is over.
pub fn other_cycles(s: &State) -> El {
    let t = &s.t;
    let today = s.db.timeline.today;
    let shown = s.db.cycle.as_ref().map(|c| c.id.as_str());
    let all = s.db.cycles.iter().filter(|c| Some(c.id.as_str()) != shown);
    let (over, open): (Vec<&Cycle>, Vec<&Cycle>) = all.partition(|c| c.to < today);
    let (now, ahead): (Vec<&Cycle>, Vec<&Cycle>) = open.into_iter().partition(|c| c.from <= today);
    let part = |name: &str, l: Vec<&Cycle>| {
        (!l.is_empty()).then(|| {
            let name = txt(name, MEDIUM, t.ink2).role("heading");
            col()
                .mt(4.0)
                .child(row().h(32.0).px(8.0).items_center().child(name))
                .children(l.into_iter().map(|c| cycle_row(s, c, true, 8.0)))
        })
    };
    col()
        .px(8.0)
        .mt(8.0)
        .children(part("Also running", now))
        .children(part("Ahead", ahead))
        .children(earlier(s, over, true, 8.0))
}

// ── Roadmap ────────────────────────────────────────────────────────────────

pub fn zoom(s: &State) -> El {
    let now = s.zoom();
    let part = |z: Zoom| (None, z.name().to_string(), now == z, act(Do::Zoom(z)));
    segment(&s.t, "Time shown", Zoom::ALL.map(part).to_vec())
}

// ── Projects that were put away ────────────────────────────────────────────

/// Stands under the table of projects.
pub fn archived(s: &State) -> Option<El> {
    let t = &s.t;
    let away: Vec<&Project> = s.db.projects.iter().filter(|p| p.archived).collect();
    if away.is_empty() {
        return None;
    }
    let open = s.plan.archived;
    let label = format!("{} archived", away.len());
    let head = row()
        .h(36.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .self_start()
        .radius(6.0)
        .hover_group()
        .child(txt(&label, num(BODY), t.ink3).group_color(t.ink))
        .child(ic(
            if open { &icons::DOWN } else { &icons::CHEV },
            12.0,
            t.ink3,
        ));
    let head = focusable(
        head.key("projects-archived")
            .role("button")
            .label(label)
            .expanded(open)
            .on_press(on(act(Do::FoldArchived))),
        t,
    );
    let rows = away.into_iter().filter(|_| open).map(|p| {
        let id = p.id.clone();
        let name = row()
            .gap(8.0)
            .min_w(0.0)
            .shrink()
            .items_center()
            .hover_group()
            .child(bead(t, p.bead).opacity(0.5))
            .child(cut(&p.name, BODY, t.ink2).group_color(t.ink));
        let name = focusable(
            name.key(format!("project-{id}"))
                .role("button")
                .label(&*p.name)
                .on_press(on(Act::OpenProject(id.clone()))),
            t,
        );
        let e = table_row(t)
            .gap(12.0)
            .child(name)
            .child(txt(away_since(p, ""), num(BODY), t.ink3))
            .child(gap())
            .child(
                ghost(t, "Restore", t.ink2, act(Do::Restore(id.clone())))
                    .key(format!("restore-{id}")),
            );
        actions::menu(e, move |_| On::Project(id.clone()))
    });
    Some(col().mt(8.0).child(head).children(rows))
}

// ── Forms ──────────────────────────────────────────────────────────────────

fn input(
    s: &State,
    key: &str,
    name: &str,
    hint: &str,
    edit: &TextEdit,
    of: for<'a> fn(&'a mut State) -> &'a mut TextEdit,
) -> El {
    let e = text_input(edit, BODY)
        .key(key.to_string())
        .label(name.to_string())
        .placeholder(hint.to_string(), s.t.ink3)
        .color(s.t.ink)
        .single_line()
        .on_edit(of)
        .on_submit(on(act(Do::Save)));
    field(&s.t, e, edit.focused)
}
/// The small form on the thing it changes: a title, a field, and what Enter will do.
pub fn sheet(s: &State, x: &Sheet) -> El {
    let t = &s.t;
    let project = |id: &str| s.db.project(id).map(|p| p.name.clone()).unwrap_or_default();
    let (title, hint) = match x {
        Sheet::Day { end, .. } => match end {
            End::Start => ("Start", "friday"),
            End::Target => ("Target", "jan 30"),
        },
        Sheet::NewMilestone { .. } => ("New milestone", "Beta friday"),
        Sheet::Milestone { part, .. } => match part {
            Part::Name => ("Rename milestone", "Name"),
            Part::Day => ("Day of the milestone", "friday"),
        },
        Sheet::NewCycle { .. } => ("New cycle", "Name"),
        Sheet::Cycle { part, .. } => match part {
            Part::Name => ("Rename cycle", "Name"),
            Part::Day => ("Days of the cycle", "jan 4 to jan 17"),
        },
        Sheet::Sides { .. } => ("Change kind", ""),
    };
    let long = |d: chrono::NaiveDate| {
        let day = d.format("%a").to_string();
        format!("{day}, {}", s.say_day(d))
    };
    let said = s.said(x);
    let (line, ok) = match (&said, x) {
        (_, Sheet::Sides { project, .. }) => (sides(s, project), true),
        (Said::No(why), _) => (why.clone(), false),
        (Said::Nothing, _) => (String::new(), true),
        (Said::Day(d), _) => (long(*d), true),
        (Said::Named(name, Some(d)), _) => (
            format!("{}, {}", crate::state::plan::brief(name), long(*d)),
            true,
        ),
        (Said::Named(..), Sheet::NewMilestone { .. }) => ("No day yet".into(), true),
        (Said::Named(..), _) => (String::new(), true),
        (Said::Span(_, a, b), _) => {
            let n = (*b - *a).num_days() + 1;
            (format!("{} to {}, {n} days", long(*a), long(*b)), true)
        }
    };
    let mut e = col().key("plan-sheet").w(320.0).padding(12.0).gap(8.0);
    e = e.child(txt(title, META_M, t.ink2).role("heading"));
    let sides = matches!(x, Sheet::Sides { .. });
    if !sides {
        e = e.child(input(s, "plan-input", title, hint, &s.plan.text, |s| {
            &mut s.plan.text
        }));
    }
    if let Sheet::NewCycle { project: id, own } = x {
        e = e.child(input(
            s,
            "plan-days",
            "First and last day",
            "jan 4 to jan 17",
            &s.plan.days,
            |s| &mut s.plan.days,
        ));
        if !id.is_empty() {
            let name = project(id);
            let name = match name.chars().count() {
                0..=16 => name,
                _ => format!("{}…", name.chars().take(15).collect::<String>().trim_end()),
            };
            let part = |l: String, v: bool| (None, l, *own == v, act(Do::Own(v)));
            let who = segment(
                t,
                "Belongs to",
                vec![part(name, true), part("Whole workspace".into(), false)],
            );
            e = e.child(row().child(who));
        }
    }
    if !line.is_empty() {
        let (style, ink) = match (sides, ok) {
            (true, _) => (BODY, t.ink),
            (_, true) => (META, t.ink3),
            _ => (META, t.needs.ink),
        };
        e = e.child(para(line, num(style), ink).key("plan-said"));
    } else if !matches!(
        x,
        Sheet::Milestone {
            part: Part::Name,
            ..
        } | Sheet::Cycle {
            part: Part::Name,
            ..
        }
    ) {
        // The answer comes here with the first letter, and nothing jumps.
        e = e.child(el().h(META.line_height));
    }
    let set = match x {
        Sheet::Day { project, end } => s.db.project(project).is_some_and(|p| {
            let (a, b) = s.ends(p);
            if *end == End::Start { a } else { b }.is_some()
        }),
        Sheet::Milestone {
            id,
            part: Part::Day,
        } => s.milestone(id).is_some_and(|(_, m)| !m.date.is_empty()),
        _ => false,
    };
    let mut foot = row().gap(4.0).items_center();
    if set {
        foot =
            foot.child(button(t, Kind::Quiet, None, "No day", "", act(Do::NoDay)).key("plan-none"));
    }
    foot = foot.child(gap());
    if sides {
        let no = button(t, Kind::Quiet, None, "Cancel", "", Act::CloseOverlay);
        foot = foot.child(no.key("plan-cancel"));
    }
    let word = match x {
        Sheet::NewMilestone { .. } | Sheet::NewCycle { .. } => "Add",
        Sheet::Sides { .. } => "Clear and change",
        _ => "Save",
    };
    let mut save = button(t, Kind::Primary, None, word, "ret", act(Do::Save)).key("plan-save");
    if !ok {
        save = save.opacity(0.4).disabled(true);
    }
    let e = overlay(t, e.child(foot.child(save)))
        .role("dialog")
        .label(title);
    grow(
        s,
        e.modal_tx(true, close)
            .anchored(x.anchor(), Edge::Bottom, Align::Start, 4.0),
    )
}
fn sides(s: &State, project: &str) -> String {
    match s.sided(project).len() {
        1 => "1 issue is marked Sales or Product. Clear it?".into(),
        n => format!("{n} issues are marked Sales or Product. Clear them?"),
    }
}
