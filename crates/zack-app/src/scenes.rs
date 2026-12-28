//! Named still states for `--scene`. Each one is reached through the same actions a person would use.
use crate::state::contacts::ContactAct;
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
    ("vault-dark", |s| at(s, [Act::OpenVault])),
    ("contacts-list", |s| contacts(s, [])),
    ("contacts-board", |s| contacts(s, [ContactAct::Board(true)])),
    ("contacts-open", |s| {
        contacts(s, [ContactAct::Open("lena".into())])
    }),
];
