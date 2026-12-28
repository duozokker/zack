//! Named still states for `--scene`. Each one is reached through the same actions a person would use.
use crate::state::contacts::ContactAct;
use crate::state::plan::{Do, End, Part, Tier, Zoom};
use crate::state::*;
use crate::theme::{Accent, Theme};
use rune::TextEdit;

fn at(s: &mut State, acts: impl IntoIterator<Item = Act>) {
    for a in acts {
        s.apply(a);
    }
    s.pointer = false;
    s.freeze();
}
fn issues(s: &mut State) {
    at(s, [Act::Go(Screen::Issues)]);
}
fn palette(s: &mut State, q: &str) {
    issues(s);
    at(s, [Act::OpenPalette]);
    s.query = TextEdit::new(q);
}
/// The open handoff, with nothing over it. The launch film cuts between these.
fn theme(s: &mut State, t: Theme) {
    at(s, [Act::Go(Screen::Inbox), Act::Theme(t)]);
}
fn theme_popover(s: &mut State, t: Theme) {
    theme(s, t);
    at(s, [Act::ThemePicker]);
}
fn accent(s: &mut State, a: Accent) {
    at(s, [Act::Go(Screen::Inbox), Act::Accent(a)]);
}
fn projects(s: &mut State, t: PTab) {
    at(s, [Act::Go(Screen::Projects), Act::ProjectTab(t)]);
}

/// The page of a project, with one of its small forms and what is typed in it.
fn plan(s: &mut State, act: Do, text: &str) {
    at(s, [Act::OpenProject("checkout".into()), Act::Plan(act)]);
    if !text.is_empty() {
        s.plan.text = TextEdit::new(text);
    }
}

fn contacts(s: &mut State, acts: impl IntoIterator<Item = ContactAct>) {
    at(s, [Act::OpenProject("checkout".into())]);
    let acts = [ContactAct::Tab(true)].into_iter().chain(acts);
    at(s, acts.map(Act::Contact));
}

type Scene = (&'static str, fn(&mut State));

pub static SCENES: &[Scene] = &[
    ("inbox-dark", |s| at(s, [Act::Go(Screen::Inbox)])),
    ("inbox-released", |s| at(s, [Act::Choose("i1".into(), 0)])),
    ("issues-dark", issues),
    ("issues-cursor-dark", |s| {
        issues(s);
        s.cur = "Z-45".into();
        s.sel.extend(["Z-45".to_string(), "Z-53".to_string()]);
    }),
    ("board-dark", |s| {
        at(s, [Act::Go(Screen::Issues), Act::Board(true)])
    }),
    ("palette-1", |s| palette(s, "")),
    ("palette-2", |s| palette(s, "str")),
    ("palette-3", |s| palette(s, "stripe")),
    ("peek-dark", |s| {
        issues(s);
        s.ov = Some(Overlay::Peek { id: "Z-42".into() });
    }),
    ("theme-light", |s| theme(s, Theme::Light)),
    ("theme-obsidian", |s| theme(s, Theme::Dark)),
    ("theme-black", |s| theme(s, Theme::Black)),
    ("theme-glass", |s| theme(s, Theme::Glass)),
    ("theme-popover-glass", |s| theme_popover(s, Theme::Glass)),
    ("theme-popover-light", |s| theme_popover(s, Theme::Light)),
    ("accent-ember", |s| accent(s, Accent::Ember)),
    ("accent-cobalt", |s| accent(s, Accent::Cobalt)),
    ("accent-emerald", |s| accent(s, Accent::Emerald)),
    ("accent-indigo", |s| accent(s, Accent::Indigo)),
    ("wiki-payments", |s| {
        at(s, [Act::OpenPage("payments".into())])
    }),
    ("wiki-facts", |s| {
        at(s, [Act::OpenPage("payments".into())]);
        s.scene_scroll = Some("facts");
    }),
    ("agents-connect", |s| at(s, [Act::Go(Screen::Agents)])),
    ("agents-connected", |s| {
        at(s, [Act::Go(Screen::Agents), Act::CopyPrompt]);
        s.connect_studio();
    }),
    ("projects-overview", |s| projects(s, PTab::Overview)),
    ("projects-roadmap", |s| projects(s, PTab::Roadmap)),
    ("projects-year", |s| {
        projects(s, PTab::Roadmap);
        at(s, [Act::Plan(Do::Zoom(Zoom::Year))]);
    }),
    ("projects-quarter", |s| {
        projects(s, PTab::Roadmap);
        at(s, [Act::Plan(Do::Zoom(Zoom::Quarter))]);
    }),
    ("projects-cycles", |s| {
        projects(s, PTab::Cycles);
        at(s, [Act::Plan(Do::FoldEarlier)]);
    }),
    ("projects-archived", |s| {
        let away = Do::Archive("importer".into());
        at(s, [Act::Go(Screen::Projects), Act::Plan(away)]);
        at(s, [Act::Plan(Do::FoldArchived)]);
        s.toast = None;
    }),
    ("project-page", |s| {
        at(s, [Act::OpenProject("checkout".into())])
    }),
    ("project-away", |s| {
        at(s, [Act::Plan(Do::Archive("importer".into()))]);
        at(s, [Act::OpenProject("importer".into())]);
        s.toast = None;
    }),
    ("project-menu", |s| plan(s, Do::Menu("checkout".into()), "")),
    ("project-name", |s| plan(s, Do::Name("checkout".into()), "")),
    ("project-lead", |s| {
        plan(s, Do::LeadMenu("checkout".into()), "")
    }),
    ("project-day", |s| {
        plan(s, Do::Day("checkout".into(), End::Start), "feb 20")
    }),
    ("project-milestone", |s| {
        plan(s, Do::NewMilestone("checkout".into()), "Beta friday")
    }),
    ("project-milestone-menu", |s| {
        let id = s.db.projects[0].ms[1].id.clone();
        plan(s, Do::MilestoneMenu(id), "")
    }),
    ("project-milestone-day", |s| {
        let id = s.db.projects[0].ms[1].id.clone();
        plan(s, Do::EditMilestone(id, Part::Day), "")
    }),
    ("project-cycle", |s| {
        plan(s, Do::NewCycle("checkout".into()), "")
    }),
    ("project-kind", |s| {
        plan(s, Do::Kind("checkout".into(), Tier::Company), "")
    }),
    ("vault-dark", |s| at(s, [Act::OpenVault])),
    ("contacts-list", |s| contacts(s, [])),
    ("contacts-board", |s| contacts(s, [ContactAct::Board(true)])),
    ("contacts-open", |s| {
        contacts(s, [ContactAct::Open("lena".into())])
    }),
];
