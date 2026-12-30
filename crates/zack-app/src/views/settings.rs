//! Settings: everything somebody sets once, on four pages. Nothing here is anywhere else in the
//! window but in Cmd K, and the look in its popover.
use super::widgets::*;
use crate::icons;
use crate::state::feedback;
use crate::state::settings::{Do, Known, LeStack, Page, Slack};
use crate::state::{Act, Screen, State};
use crate::theme::Tokens;
use rune::{El, col, row};
use zack_i18n::{Choice, worded};
use zack_proto::parts::Part;

/// A line of text is read to its end at this width.
const WIDTH: f32 = 680.0;
const ISSUES: &str = "https://github.com/duozokker/zack/issues/new";
/// Whoever answers with the light icon wants to know where it shows.
const LIGHT: &str = if cfg!(target_os = "macos") {
    "In the Dock while Zack is open."
} else if cfg!(windows) {
    "In the taskbar while Zack is open."
} else {
    "In the menu and the dock of an installed Zack."
};

fn act(act: Do) -> Act {
    Act::Settings(act)
}

/// The title and the pages.
pub(super) fn top(s: &State, width: f32) -> El {
    let page = s.settings.page;
    let tab = |name: &str, p| {
        let on = page == p;
        (name.to_string(), on, act(Do::Show(p)))
    };
    let tabs = vec![
        tab(t!("company.you"), Page::You),
        tab(t!("company.look"), Page::Look),
        tab(t!("company.this_computer"), Page::Computer),
        tab(t!("overlays.team"), Page::Team),
    ];
    let title = t!("company.settings");
    header_in(&s.t, title, tabs, vec![], width - 130.0)
}

pub fn view(s: &State) -> El {
    let page = s.settings.page;
    let (outer, inner) = tables("settings");
    let inner = inner.max_w(WIDTH).children(match page {
        Page::You => you(s),
        Page::Look => look(s),
        Page::Computer => computer(s),
        Page::Team => team(s),
    });
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(top(s, f32::MAX))
        .child(outer.child(inner))
}

/// A name, what it means, and what can be done about it.
fn line(t: &Tokens, name: &str, text: impl Into<String>, end: Option<El>) -> El {
    row()
        .min_h(52.0)
        .px(8.0)
        .py(8.0)
        .gap(16.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .child(para(name, MEDIUM, t.ink))
                .child(para(text, META, t.ink3)),
        )
        .children(end)
}
/// The same as one switch. The whole line takes the press.
fn switch(t: &Tokens, key: &str, name: &str, text: &str, on_: bool, to: Option<Act>) -> El {
    let e = line(t, name, text, Some(checkbox(t, on_)))
        .key(format!("set-{key}"))
        .role("switch")
        .label(name)
        .checked(on_);
    match to {
        Some(to) => focusable(e.hover_fill(t.hover).held(t.pressed).on_press(on(to)), t),
        None => e.opacity(0.6),
    }
}
fn group(t: &Tokens, name: &str) -> El {
    table_title(t, name).mt(8.0)
}
fn open(t: &Tokens, label: &str, url: String) -> El {
    button(t, Kind::Secondary, None, label, "", Act::OpenUrl(url))
}
/// A page of the server this window is connected to.
fn page(s: &State, label: &str, path: &str) -> Option<El> {
    let live = s.live.as_ref()?;
    Some(open(&s.t, label, format!("{}{path}", live.origin)))
}

/// What only the server knows. Until it answers, one line says so.
fn known(s: &State, lines: impl FnOnce(&Known) -> Vec<El>) -> Vec<El> {
    let t = &s.t;
    match (&s.settings.known, &s.settings.failed) {
        (Some(known), _) => lines(known),
        (None, Some(why)) => {
            let again = Act::Go(Screen::Settings);
            let again = button(t, Kind::Secondary, None, t!("mod.try_again"), "", again);
            vec![line(t, t!("company.not_loaded"), why, Some(again)).role("status")]
        }
        (None, None) => vec![
            line(
                t,
                t!("company.loading"),
                t!("company.asking_your_server"),
                None,
            )
            .role("status"),
        ],
    }
}

fn you(s: &State) -> Vec<El> {
    let t = &s.t;
    let mut all = vec![group(t, t!("company.account"))];
    all.extend(known(s, |k| {
        let role = match &*k.role {
            "owner" => t!("people.owner"),
            "admin" => t!("people.admin"),
            _ => t!("people.member"),
        };
        let who = match &*k.email {
            "" => role.to_string(),
            mail => format!("{mail} · {role}"),
        };
        vec![line(t, &k.name, who, None)]
    }));
    let server = match &s.live {
        Some(live) => live.origin.trim_start_matches("https://").to_string(),
        None => t!("company.sample_data").into(),
    };
    let other = button(
        t,
        Kind::Secondary,
        None,
        t!("company.use_another"),
        "",
        Act::Connect,
    );
    all.push(line(t, t!("overlays.server"), server, Some(other)));
    let part = |name: &str, to| (None, name.to_string(), s.language == to, Act::Language(to));
    let languages = segment(
        t,
        t!("wiki.language"),
        vec![
            part(t!("company.language_system"), Choice::System),
            part(t!("company.language_english"), Choice::English),
            part(t!("company.language_german"), Choice::German),
        ],
    );
    all.push(line(
        t,
        t!("wiki.language"),
        t!("company.language_text"),
        Some(languages),
    ));

    all.push(group(t, t!("company.how_you_hear")));
    let here = t!("company.notifications_text");
    let system = button(
        t,
        Kind::Secondary,
        None,
        t!("company.system_settings"),
        "",
        act(Do::System),
    );
    all.push(line(
        t,
        t!("company.notifications_here"),
        here,
        Some(system),
    ));
    let sounds = t!("company.sounds_text");
    all.push(switch(
        t,
        "sounds",
        t!("overlays.sounds"),
        sounds,
        s.sounds,
        Some(Act::Sounds),
    ));
    all.push(switch(
        t,
        "clicks",
        t!("first-morning.clicks"),
        t!("company.clicks_text"),
        s.sounds && s.clicks,
        Some(Act::Clicks),
    ));
    all.extend(known(s, |k| {
        let mail = if k.mail {
            t!("company.morning_mail_text")
        } else {
            t!("company.no_mail")
        };
        let to = (k.mail && !s.offline).then(|| act(Do::Digest(!k.digest)));
        let slack = match k.slack {
            Slack::None => t!("company.slack_none"),
            Slack::Unknown => t!("company.slack_unknown"),
            Slack::Muted => t!("company.slack_muted"),
            Slack::On => t!("company.slack_on"),
        };
        let slack = page(s, t!("actions.open"), "/slack").map(|b| line(t, "Slack", slack, Some(b)));
        let digest = switch(t, "digest", t!("company.morning_mail"), mail, k.digest, to);
        std::iter::once(digest).chain(slack).collect()
    }));
    let phone = t!("company.phone_text");
    // Without a server there is no such page, and a row that leads nowhere looks broken.
    let open = page(s, t!("actions.open"), "/notifications");
    all.extend(open.map(|b| line(t, t!("contacts.phone"), phone, Some(b))));
    all
}

fn look(s: &State) -> Vec<El> {
    // The same controls as in the popover, which is a short way here.
    let choices = super::overlays::look(s, true);
    vec![col().px(8.0).max_w(320.0).children(choices)]
}

/// The two icons, in the look window and here.
pub fn icon(s: &State) -> El {
    let t = &s.t;
    let light = s.settings.light;
    let part = |name: &str, on_: bool| (None, name.to_string(), light == on_, act(Do::Light(on_)));
    col()
        .px(6.0)
        .gap(4.0)
        .child(txt(t!("company.app_icon"), META, t.ink3))
        .child(row().child(segment(
            t,
            t!("company.app_icon"),
            vec![
                part(t!("company.dark"), false),
                part(t!("company.light"), true),
            ],
        )))
        .child(para(worded(LIGHT), META, t.ink3))
}

fn computer(s: &State) -> Vec<El> {
    let t = &s.t;
    let mut all = vec![group(t, t!("state.agents")), lestack(s), group(t, "Zack")];
    let here = crate::platform::VERSION;
    let version = match (&s.settings.known, s.shell.update.offer()) {
        (_, Some(new)) => t!("company.version_new", here = here, new = new.version()),
        (Some(k), None) if !k.server.is_empty() => {
            t!("company.version_both", here = here, server = k.server)
        }
        _ => t!("company.version_here", here = here),
    };
    let check = button(
        t,
        Kind::Secondary,
        None,
        t!("actions.check_for_updates"),
        "",
        Act::CheckUpdates,
    );
    all.push(line(t, t!("company.version"), version, Some(check)));
    let write = button(
        t,
        Kind::Secondary,
        None,
        t!("feedback.write"),
        "",
        feedback::Do::Open.into(),
    );
    let text = t!("feedback.settings_text");
    all.push(line(t, t!("feedback.give"), text, Some(write)));
    let what = t!("company.report_text");
    all.push(match &s.settings.report {
        None => {
            let show = button(
                t,
                Kind::Secondary,
                None,
                t!("keys.show"),
                "",
                act(Do::Report),
            );
            line(t, t!("company.report"), what, Some(show))
        }
        Some(text) => {
            let hide = button(
                t,
                Kind::Quiet,
                None,
                t!("overlays.close"),
                "",
                act(Do::HideReport),
            );
            col()
                .child(
                    line(t, t!("company.report"), what, Some(hide)).border_sides([0.0; 4], t.line),
                )
                .child(
                    col()
                        .key("report")
                        .mx(8.0)
                        .padding(12.0)
                        .radius(8.0)
                        .fill(t.field)
                        .border(1.0, t.line2)
                        .children(text.lines().map(|l| para(l, MONO, t.ink2))),
                )
                .child(
                    row()
                        .px(8.0)
                        .py(10.0)
                        .gap(8.0)
                        .child(button(
                            t,
                            Kind::Primary,
                            Some(&icons::COPY),
                            t!("inbox.copy"),
                            "",
                            act(Do::CopyReport),
                        ))
                        .child(open(t, t!("company.new_issue_on_github"), ISSUES.into())),
                )
        }
    });
    all
}
fn lestack(s: &State) -> El {
    let (on_, to, text) = match s.settings.lestack {
        LeStack::Unknown => (false, None, t!("company.lestack_no_agent")),
        LeStack::Busy => (true, None, t!("company.lestack_busy")),
        LeStack::Off => (false, Some(true), t!("company.lestack_text")),
        LeStack::On => (true, Some(false), t!("company.lestack_text")),
    };
    let to = to.map(|to| act(Do::LeStack(to)));
    switch(&s.t, "lestack", "LeStack", text, on_, to)
}

fn team(s: &State) -> Vec<El> {
    let t = &s.t;
    let people = s.db.who.iter().filter(|w| w.human && !w.gone).count();
    let people = match people {
        1 => t!("company.only_you").to_string(),
        n => t!("company.people", count = n),
    };
    let mut all = vec![];
    if let Some(invite) = page(s, t!("people.invite_somebody"), "/people") {
        all.push(group(t, t!("overlays.team")));
        all.push(line(t, t!("state.people"), people, Some(invite)));
    }
    all.push(group(t, t!("company.parts")));
    all.extend(known(s, |k| {
        let note = if k.admin() {
            t!("company.parts_admin")
        } else {
            t!("company.parts_member")
        };
        let one = |part: Part| {
            let on_ = !k.off.contains(&part);
            let (name, text) = match part {
                Part::Contacts => (t!("state.contacts"), t!("company.contacts_text")),
                Part::Time => (t!("company.time"), t!("company.time_text")),
                Part::Wiki => (t!("actions.wiki_memory"), t!("company.wiki_text")),
                Part::Cycles => (t!("projects.cycles"), t!("company.cycles_text")),
                Part::Services => (t!("rune.services"), t!("company.services_text")),
                Part::Expiry => (t!("company.keep"), t!("company.keep_text")),
            };
            let to = (k.admin() && !s.offline).then(|| act(Do::Part(part, !on_)));
            // This one is on when the clock is off.
            let shown = on_ != (part == Part::Expiry);
            switch(t, part.name(), name, text, shown, to)
        };
        let note = para(note, META, t.ink3).px(8.0).pb(8.0);
        let parts = Part::ALL.into_iter().filter(|p| *p != Part::Expiry);
        let mut all: Vec<El> = std::iter::once(note).chain(parts.map(one)).collect();
        if k.expiry {
            all.extend([group(t, t!("state.issues")), one(Part::Expiry)]);
        }
        all
    }));
    if s.has_crm() {
        all.push(group(t, t!("crm_app.customers")));
        all.push(line(
            t,
            "HubSpot",
            t!("crm_bring.settings_text"),
            Some(button(
                t,
                Kind::Secondary,
                Some(&icons::ARROWDOWN),
                t!("crm_bring.import"),
                "",
                Act::Go(Screen::CrmImport),
            )),
        ));
    }
    all
}
