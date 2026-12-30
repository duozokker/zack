//! Access: who may use what, until when, and one press that ends it. The things come from the server,
//! see `zack_proto::access`. The map shows the same as a picture.
use super::Room;
use super::widgets::*;
use crate::actions::{self, On};
use crate::icons;
use crate::state::{AccessTab, Act, State, left};
use crate::theme::Tokens;
use chrono::{DateTime, Utc};
use rune::{Cx, El, Icon, col, el, row};
use std::borrow::Cow;
use zack_i18n::{t, tn, worded};
use zack_proto::access::{End, Reads, Receiver, Stands, Thing, Way, What};
use zack_proto::parts::Part;

/// The same columns under every title, so the eye goes down one line.
const WHAT_W: f32 = 0.34;
const WHO_W: f32 = 0.25;
const MAY_W: f32 = 0.27;
const ENDS_W: f32 = 0.14;
/// The longest question fits into it: remove now, or keep.
const ACTS_W: f32 = 212.0;
const HEADS: [(&str, f32); 5] = [
    ("What", WHAT_W),
    ("Who", WHO_W),
    ("What they may do", MAY_W),
    ("Ends in", ENDS_W),
    ("", ACTS_W),
];
/// The button that adds one: its picture, its words, its key, and what it does.
type Add = (&'static Icon, &'static str, &'static str, fn() -> Act);
/// What kinds of things there are, in English: [`worded`] where they are drawn. One without a sentence is only there with a thing of it.
struct Section {
    kind: What,
    title: &'static str,
    /// What it is, for whoever sees it for the first time.
    about: &'static str,
    add: Option<Add>,
}
const SECTIONS: [Section; 6] = [
    Section {
        kind: What::Machine,
        title: "Computers",
        about: "Your computers. Each one decides which of the others it lets in. Adding one opens a terminal that shows how.",
        add: Some((&icons::PLUS, "Add a computer", "add-computer", || {
            Act::AddComputer
        })),
    },
    Section {
        kind: What::Screen,
        title: "Screens",
        about: "",
        add: None,
    },
    Section {
        kind: What::Service,
        title: "Services",
        about: "Services like Railway that agents use without seeing the sign-in.",
        add: Some((&icons::PLUG, "Connect a service", "services", || {
            Act::Services
        })),
    },
    Section {
        kind: What::Shelf,
        title: "Folders",
        about: "Google Drive and folders of a computer that agents read, and colleagues ask you for.",
        add: Some((&icons::FOLDER, "Open in browser", "folders", || {
            Act::Folders
        })),
    },
    Section {
        kind: What::Visit,
        title: "Visitors",
        about: "Somebody outside shows you their screen while you help. They can stop it at any time.",
        add: Some((&icons::SCREEN, "Help a customer", "help", || {
            Act::Help(String::new())
        })),
    },
    Section {
        kind: What::Key,
        title: "Keys",
        about: "Keys that agents can use right now. You open one when an agent asks for it.",
        add: None,
    },
];

pub fn view(s: &State, cx: &mut Cx<State>, room: Room) -> El {
    let tab = |l: &str, v| (l.to_string(), s.access_tab == v, Act::AccessTab(v));
    let tabs = vec![
        tab(t!("access.list"), AccessTab::List),
        tab(t!("access.map"), AccessTab::Map),
    ];
    let (tools, body) = match s.access_tab {
        AccessTab::List => (vec![], list(s)),
        AccessTab::Map => (super::map::tools(s), super::map::view(s, cx, room)),
    };
    col()
        .grow(1.0)
        .min_h(0.0)
        .child(header(&s.t, t!("access.access"), tabs, tools))
        .child(body)
}

fn list(s: &State) -> El {
    let (outer, inner) = tables("access");
    let none = s.allowed.is_none();
    let missing = (none || s.access_old).then(|| {
        let words = match (s.access_old, s.offline) {
            (false, false) => t!("access.not_here_yet"),
            _ => old(s),
        };
        para(
            words,
            BODY,
            if s.access_old {
                s.t.needs.ink
            } else {
                s.t.ink3
            },
        )
        .px(8.0)
        .py(12.0)
        .key("access-missing")
    });
    let there = SECTIONS.iter().filter(|_| !none);
    // The names of the columns stand once, above the first line there is.
    let mut named = false;
    let sections: Vec<_> = there
        .enumerate()
        .filter_map(|(n, x)| section(s, x, n == 0, &mut named))
        .collect();
    outer.child(
        inner
            .children(missing)
            .children(sections)
            .child(outside(&s.t)),
    )
}
/// People without an account here, who came by a link. What is open to them stands in the browser.
fn outside(t: &Tokens) -> El {
    let open = button(
        t,
        Kind::Secondary,
        None,
        t!("hub.app_open"),
        "",
        Act::Outside(On::App),
    );
    let about = para(t!("rooms.app_about"), BODY, t.ink3);
    table_title(t, t!("rooms.people_outside"))
        .min_h(44.0)
        .py(6.0)
        .mt(28.0)
        .child(about.grow(1.0).w(0.0).min_w(0.0))
        .child(open.key("outside"))
}
/// What is there may not be true any more, or there is nothing yet.
pub fn old(s: &State) -> &'static str {
    match (s.offline, s.allowed.is_some()) {
        (true, false) => t!("access.no_connection"),
        (true, true) => t!("access.no_connection_old"),
        (false, false) => t!("access.not_loaded"),
        (false, true) => t!("access.not_loaded_old"),
    }
}
fn section(s: &State, x: &Section, first: bool, named: &mut bool) -> Option<El> {
    let t = &s.t;
    let now = s.db.now();
    let things: Vec<&Thing> = s
        .things()
        .iter()
        .filter(|a| a.kind == x.kind && !a.over(now))
        .collect();
    // Nothing of a part that the company does not use, except what is open there.
    let off = x.kind == What::Service && s.off(Part::Services);
    if things.is_empty() && (x.about.is_empty() || off) {
        return None;
    }
    // Whoever has one knows what it is.
    let about = if things.is_empty() {
        worded(x.about)
    } else {
        "".into()
    };
    let mut title = table_title(t, &worded(x.title))
        .min_h(44.0)
        .py(6.0)
        .child(para(about, BODY, t.ink3).grow(1.0).w(0.0).min_w(0.0));
    if let Some((icon, words, key, act)) = x.add.as_ref().filter(|_| !off) {
        title = title
            .child(button(t, Kind::Secondary, Some(icon), &worded(words), "", act()).key(*key));
    }
    let mut table = col().key(format!("access-{}", x.title)).child(title);
    if x.kind == What::Machine {
        table = table.children(super::screens::switch(s));
    }
    if x.kind == What::Shelf {
        table = table.children(shared(s));
    }
    if !first {
        table = table.mt(28.0);
    }
    if things.is_empty() {
        return Some(table);
    }
    // Whoever turns agents off there or takes the computer out also ends what it hands out.
    let hands_out = x.kind == What::Machine
        && (!s.shell.shared.is_empty() || s.things().iter().any(|a| a.kind == What::Shelf));
    let rows = things.into_iter().flat_map(|thing| rows(s, thing, now));
    Some(
        table
            .children((!std::mem::replace(named, true)).then(|| heads(t)))
            .children(rows)
            .children(hands_out.then(|| {
                let words = para(t!("road.shares_end"), META, t.ink3);
                words.px(8.0).py(8.0).key("shares-end")
            })),
    )
}

/// The folders that this computer hands out itself. A press ends that here, without a server.
fn shared(s: &State) -> impl Iterator<Item = El> {
    let t = &s.t;
    s.shell.shared.iter().enumerate().map(move |(n, one)| {
        let act = Act::StopShare(one.clone());
        let stop = button(t, Kind::Secondary, None, t!("files.app_stop"), "", act);
        let about = t!("files.app_shared", folder = one.folder);
        row()
            .min_h(36.0)
            .px(8.0)
            .gap(8.0)
            .items_center()
            .child(cut(about, BODY, t.ink))
            .child(gap())
            .child(stop.key(format!("stop-{n}")))
    })
}

/// One line for each who may use it. The first one names the thing.
fn rows(s: &State, thing: &Thing, now: DateTime<Utc>) -> Vec<El> {
    let t = &s.t;
    let ways: Vec<&Way> = thing.open(now).collect();
    // What was pressed is over when the server says so. Until then it is still open.
    let press = |way| {
        let end = End {
            kind: thing.kind,
            thing: thing.id,
            way,
        };
        let failed = if s.unconfirmed_ends.contains(&end) {
            Some(Cow::from(t!("access.not_confirmed")))
        } else {
            let refused = s.still_open.contains(&end);
            refused.then(|| t!("access.refused").into())
        };
        (end, s.ending.contains(&end), failed)
    };
    let waits = |id| {
        let words = txt(t!("access.ending"), META_M, t.ink3);
        words.key(format!("ending-{id}"))
    };
    let line = |n: usize, cells: Vec<El>, end: Option<El>| {
        let id = ways.get(n).map_or(thing.id, |w| w.id);
        let mut acts = row().w(ACTS_W).gap(8.0).items_center().justify_end();
        let sure = format!("c:{}", thing.id);
        let asks = s.sure.as_ref() == Some(&sure);
        let whole = n == 0 && thing.removable;
        let (all, leaving, _) = press(None);
        if whole && leaving {
            acts = acts.child(waits(thing.id));
        } else if whole && asks {
            acts = acts
                .child(
                    edged(t, t!("access.remove_now"), t.needs.ink, Act::End(all)).key("remove-now"),
                )
                .child(edged(t, t!("access.keep"), t.ink2, Act::Sure(None)).key("keep"));
        } else {
            acts = acts.children(end);
            let more = n == 0 && !actions::rows(s, &actions::On::Thing(thing.id)).is_empty();
            let menu = more.then(|| {
                let press = Act::ThingMenu(thing.id);
                icon_button(t, &icons::MORE, t!("linear-lists.more_actions"), press)
                    .key(format!("thing-{}", thing.id))
            });
            acts = acts.child(menu.unwrap_or_else(|| el().size(28.0, 28.0)));
        }
        table_row(t)
            .key(format!("access-{}-{id}", thing.id))
            .child(match n {
                0 => cell(WHAT_W, what(s, thing)),
                _ => cell(WHAT_W, row()),
            })
            .children(spread(cells))
            .child(acts)
    };
    let stays = press(None).2;
    if ways.is_empty() {
        let words = stays.unwrap_or_else(|| match thing.state {
            Stands::Closed | Stands::Leaving => worded(thing.says()),
            _ => t!("access.nobody").into(),
        });
        let words = row().child(cut(&*words, BODY, t.ink3).help_when_truncated(&*words));
        return vec![line(0, vec![words], None)];
    }
    let each = ways.iter().enumerate().map(|(n, way)| {
        let (end, waiting, refused) = press(Some(way.id));
        let button = || {
            edged(t, t!("access.end"), t.ink2, Act::End(end))
                .label(t!("access.end_for", what = title(thing), who = to(&way.to)))
                .key(format!("end-{}", way.id))
        };
        let end = way
            .ends
            .then(|| if waiting { waits(way.id) } else { button() });
        let refused = refused.or_else(|| stays.clone().filter(|_| n == 0));
        let ink = if refused.is_some() {
            t.needs.ink
        } else {
            t.ink2
        };
        let may = refused.unwrap_or_else(|| may(thing, way));
        let mut cells = vec![
            who(s, &way.to),
            row().child(cut(&*may, BODY, ink).help_when_truncated(&*may)),
        ];
        // When something ends that was asked to, nobody knows.
        cells.extend((!way.ending).then(|| row().child(ends(t, way, now))));
        line(n, cells, end)
    });
    each.collect()
}
/// The columns between the name and the buttons. The last cell has the room of those that are missing.
fn spread(cells: Vec<El>) -> impl Iterator<Item = El> {
    let widths = [WHO_W, MAY_W, ENDS_W];
    let last = cells.len() - 1;
    cells.into_iter().enumerate().map(move |(n, e)| match n {
        // Each column keeps its gap, so that the others stay in line.
        n if n == last => {
            let rest = &widths[n..];
            cell(rest.iter().sum(), e).pr(12.0 * rest.len() as f32)
        }
        n => cell(widths[n], e),
    })
}
/// What somebody may do with it, or what keeps an end from being true.
fn may(thing: &Thing, way: &Way) -> Cow<'static, str> {
    // What a computer has to hear of first is not over yet.
    if way.ending {
        return worded(thing.asked()).into_owned().into();
    }
    if thing.state == Stands::Waiting {
        return worded(thing.says()).into_owned().into();
    }
    let level = worded(thing.may(way.level));
    match (&way.part, thing.kind) {
        (_, What::Key) => {
            let machine = thing.at.as_deref().unwrap_or_default();
            match thing.reads() {
                Reads::All => t!("access.key_on", machine = machine),
                Reads::Some => {
                    let sealed = thing.sealed.join(", ");
                    t!("access.key_some_on", machine = machine, sealed = sealed)
                }
                Reads::Nothing => t!("access.key_used_on", machine = machine),
            }
            .into()
        }
        (Some(part), _) => t!("access.only", may = level, part = part).into(),
        _ => level.into_owned().into(),
    }
}
fn heads(t: &Tokens) -> El {
    let words = HEADS.map(|(words, _)| worded(words));
    let cells: Vec<_> = words.iter().zip(HEADS).map(|(l, x)| (&**l, x.1)).collect();
    table_head(t, &cells)
}
/// The name of a thing as it was written, or words where nobody here knows one.
fn title(thing: &Thing) -> Cow<'_, str> {
    match thing.name.is_empty() {
        true => worded(thing.title()),
        false => thing.title().into(),
    }
}
/// To whom. A name stays as it was written.
fn to(to: &Receiver) -> String {
    let words = to.words();
    match to {
        Receiver::Person {
            me: false,
            agents: false,
            ..
        } => words,
        _ => worded(&words).into_owned(),
    }
}
/// Its picture, whether it is there right now, and its name, which leads to where more is decided.
fn what(s: &State, thing: &Thing) -> El {
    let t = &s.t;
    let (named, plain) = match thing.kind {
        // The system of a computer has the logo, its name is what a person called it.
        What::Machine | What::Screen => (&*thing.about, &icons::MONITOR),
        What::Shelf => (&*thing.name, &icons::FOLDER),
        What::Visit => ("", &icons::SCREEN),
        What::Service => (&*thing.name, &icons::PLUG),
        What::Key => (&*thing.name, &icons::KEY),
    };
    let icon = logo(t, named, plain);
    let light = match thing.state {
        Stands::On => dot(8.0, t.working.glyph),
        Stands::SignIn => dot(8.0, t.needs.glyph),
        _ => el().size(8.0, 8.0).radius(4.0).border(1.5, t.idle),
    };
    let name = match &thing.page {
        Some(page) => focusable(
            row()
                .radius(4.0)
                .hover_fill(t.hover)
                .child(cut(title(thing), MEDIUM, t.ink))
                .role("button")
                .label(t!("access.open_name", name = title(thing)))
                .on_press(on(Act::Thing(page.clone()))),
            t,
        ),
        None => {
            let face = if thing.kind == What::Key {
                MONO
            } else {
                MEDIUM
            };
            row().child(cut(title(thing), face, t.ink).help_when_truncated(title(thing)))
        }
    };
    // A state that is not what one would expect says so. The rest is what the thing is.
    let (about, ink) = match thing.state {
        Stands::SignIn => (thing.says(), t.needs.ink),
        _ if thing.kind == What::Visit => (thing.says(), t.ink3),
        _ => (&*thing.about, t.ink3),
    };
    let about = worded(about);
    let label = match thing.says() {
        "" => title(thing).into_owned(),
        says => format!("{}, {}", title(thing), worded(says)),
    };
    row()
        .label(label)
        .child(light)
        .child(icon)
        .child(name.shrink().min_w(0.0))
        .child(
            cut(&*about, BODY, ink)
                .grow(1.0)
                .w(0.0)
                .help_when_truncated(&*about),
        )
}
fn who(s: &State, receiver: &Receiver) -> El {
    let t = &s.t;
    let words = to(receiver);
    let face = match receiver {
        Receiver::Person { me: true, .. } => Some(s.db.me.clone()),
        Receiver::Person { name, .. } | Receiver::Agent { name, .. } => {
            let known = s.db.who.iter().find(|w| w.name == *name);
            known.map(|w| w.id.clone())
        }
        _ => None,
    };
    let face = match face {
        Some(id) => badge(s, &id),
        None => ic(&icons::USERS, 14.0, t.ink2),
    };
    row()
        .child(face)
        .child(cut(&*words, BODY, t.ink).help_when_truncated(&*words))
}
fn ends(t: &Tokens, way: &Way, now: DateTime<Utc>) -> El {
    let Some(until) = way.until else {
        let words = match way.issue {
            Some(n) => t!(
                "access.when_the_issue_closes",
                issue = way.issue_key.clone().unwrap_or_else(|| format!("Z-{n}"))
            ),
            None => t!("access.no_end").into(),
        };
        return cut(words, BODY, t.ink3);
    };
    let min = (until - now).num_minutes().max(0);
    let words = match min / (24 * 60) {
        0 => left(min),
        days => tn!("access.days", days),
    };
    txt(words, num(BODY), if min < 10 { t.needs.ink } else { t.ink })
}
