//! Named still states for `--scene`. Each one is reached through the same actions a person would use.
use crate::model::Project;
use crate::signin::{Agent, Step};
use crate::state::contacts::ContactAct;
use crate::state::plan::{Do, End, Part, Tier, Zoom};
use crate::state::*;
use crate::theme::{Accent, Bead, Theme};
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
/// Somebody else answers the handoff while a reply to it is being written.
fn interrupted(s: &mut State, t: Theme) {
    theme(s, t);
    let mut reply = TextEdit::new("Keep the old webhook until Friday");
    reply.focused = true;
    s.reply.insert("i1".into(), reply);
    let before = s.before_news();
    let mut db = s.db.clone();
    db.inbox.retain(|a| a.id != "i1");
    s.replace_db(db);
    s.after_news(before, false);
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

/// Names as long as people write them.
fn long(s: &mut State) {
    let p = &mut s.db.projects[0];
    p.name = "Checkout with cards, wallets and invoices for Germany and Austria".into();
    p.goal = "Take card payments in both countries without a third-party page, with refunds that need nobody from the team and a receipt every tax office accepts.".into();
    p.ms[1].name =
        "Pilot with three shops that sell furniture and one that sells long names".into();
}
fn light(s: &mut State) {
    at(s, [Act::Theme(Theme::Light)]);
    s.toast = None;
}

/// The first screen, without a workspace behind it.
fn welcome(s: &mut State, step: Step) {
    let t = s.t;
    *s = State::welcome(Some("https://zack.example".into()), None);
    s.t = t;
    if let Some(w) = &mut s.welcome {
        w.step = step;
    }
    s.freeze();
}
fn approve() -> Step {
    Step::Approve {
        link: "https://zack.example/connect/K7Q4-M2XD".into(),
        code: "K7Q4-M2XD".into(),
    }
}
fn agents(note: Option<&str>) -> Step {
    let agent = |name: &str, text: &str| Agent {
        name: name.into(),
        text: text.into(),
        ok: true,
    };
    let found = vec![
        agent("Claude Code", "connected, 13 old entries removed"),
        agent("Codex", "connected, 7 old entries removed"),
        agent("Cursor", "already connected"),
        agent("OpenCode", "connected"),
    ];
    Step::Agents(found, note.map(String::from))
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
    ("inbox-interrupted-dark", |s| interrupted(s, Theme::Dark)),
    ("inbox-interrupted-light", |s| interrupted(s, Theme::Light)),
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
    ("project-name", |s| {
        plan(s, Do::Name("checkout".into()), "");
        s.plan.words.focused = true;
    }),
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
    ("project-page-light", |s| {
        light(s);
        at(s, [Act::OpenProject("checkout".into())]);
    }),
    ("project-page-long", |s| {
        long(s);
        light(s);
        at(s, [Act::OpenProject("checkout".into())]);
    }),
    ("project-page-bare", |s| {
        let p = &mut s.db.projects[0];
        (p.goal, p.lead, p.target) = Default::default();
        p.ms.clear();
        s.db.issues.retain(|i| i.project != "checkout");
        at(s, [Act::OpenProject("checkout".into())]);
    }),
    ("project-milestone-light", |s| {
        light(s);
        plan(s, Do::NewMilestone("checkout".into()), "Beta friday");
    }),
    ("project-cycle-long", |s| {
        long(s);
        light(s);
        plan(s, Do::NewCycle("checkout".into()), "");
    }),
    ("projects-overview-long", |s| {
        long(s);
        light(s);
        projects(s, PTab::Overview);
    }),
    ("projects-roadmap-light", |s| {
        light(s);
        projects(s, PTab::Roadmap);
    }),
    ("projects-cycles-light", |s| {
        light(s);
        projects(s, PTab::Cycles);
    }),
    ("projects-many", |s| {
        for n in 5..41 {
            let p = Project::new(&format!("p{n}"), &format!("Project {n}"), Bead::Slate);
            s.db.projects.push(p);
        }
        let p = &mut s.db.projects[1];
        (p.target, p.to) = ("Dec 20 2028".into(), 780);
        projects(s, PTab::Roadmap);
        at(s, [Act::Plan(Do::Zoom(Zoom::Year))]);
    }),
    ("projects-empty", |s| {
        s.db.projects.clear();
        projects(s, PTab::Overview);
    }),
    ("projects-cycles-empty", |s| {
        s.db.cycles.clear();
        s.db.cycle = None;
        projects(s, PTab::Cycles);
    }),
    ("vault-dark", |s| at(s, [Act::OpenVault])),
    ("welcome-dark", |s| welcome(s, Step::Ready)),
    ("welcome-light", |s| {
        theme(s, Theme::Light);
        welcome(s, Step::Ready);
    }),
    ("welcome-address", |s| {
        *s = State::welcome(None, None);
        s.freeze();
    }),
    ("welcome-approve", |s| welcome(s, approve())),
    ("welcome-agents", |s| welcome(s, agents(None))),
    ("welcome-agents-switched", |s| {
        let note = "Your agents act for you now, no longer for Mara.";
        welcome(s, agents(Some(note)));
    }),
    ("welcome-failed", |s| {
        let why = "The code expired before it was approved.";
        welcome(s, Step::Failed(why.into()));
    }),
    ("agents-unknown", |s| {
        at(s, [Act::Go(Screen::Inbox)]);
        s.agents_open =
            Some("The agents on this computer may still belong to somebody else.".into());
    }),
    ("welcome-sample", |s| {
        *s = State::demo();
        at(s, [Act::Go(Screen::Inbox)]);
    }),
    ("contacts-list", |s| contacts(s, [])),
    ("contacts-board", |s| contacts(s, [ContactAct::Board(true)])),
    ("contacts-open", |s| {
        contacts(s, [ContactAct::Open("lena".into())])
    }),
];
