//! Frame: sidebar, main panel, and the layers above it.
pub mod agents;
pub mod capture;
pub mod contacts;
pub mod history;
pub mod inbox;
pub mod inspector;
pub mod issues;
pub mod lists;
pub mod motion;
pub mod new_issue;
pub mod overlays;
pub mod palette;
pub mod plan;
pub mod projects;
pub mod props;
pub mod welcome;
pub mod widgets;
pub mod wiki;

use crate::icons;
use crate::model::*;
use crate::state::{Act, Screen, State};
use crate::store::Legacy;
use crate::theme::{Theme, Tokens};
use rune::{Cx, El, HelpLook, Icon, Shape, Side, col, el, row};
use widgets::*;

/// The mirrored dotted wordmark, read from the brand file so its geometry can never drift.
const WORDMARK: &str = include_str!("../../../../docs/brand/wordmark.svg");

fn dots() -> &'static [[f32; 5]] {
    static DOTS: std::sync::OnceLock<Vec<[f32; 5]>> = std::sync::OnceLock::new();
    DOTS.get_or_init(|| {
        let attr = |r: &str, k: &str| {
            r.split_once(&format!(" {k}=\""))
                .and_then(|x| x.1.split('"').next()?.parse().ok())
                .unwrap_or(0.0)
        };
        WORDMARK
            .split("<rect")
            .skip(1)
            .map(|r| {
                [
                    attr(r, "x"),
                    attr(r, "y"),
                    attr(r, "width"),
                    attr(r, "height"),
                    attr(r, "rx"),
                ]
            })
            .collect()
    })
}
/// The wordmark at a given height. `letter` keeps only the first glyph, 76 × 76 of the drawing.
pub fn wordmark(t: &crate::theme::Tokens, height: f32, letter: bool) -> El {
    let k = height / 76.0;
    let width = if letter { height } else { 344.95 * k };
    let mut s = Shape::new();
    for [x, y, w, h, r] in dots().iter().filter(|d| !letter || d[0] + d[2] <= 76.5) {
        let g = rune::shape::Gradient::vertical(t.wm_top, t.wm_bottom);
        s = s.rounded_rect_gradient([x * k, y * k, w * k, h * k], r * k, g);
    }
    rune::canvas(s)
        .size(width, height)
        .role("image")
        .label("Zack")
}

/// Our own tooltip: the surface of every other overlay, small text, keys as caps.
fn help(t: &Tokens) -> HelpLook {
    let mut look = HelpLook::system(t.theme != Theme::Light);
    (look.fill, look.ink, look.font) = (t.elevated_solid, t.ink, META);
    look.ring = Some((1.0, t.line2));
    (look.radius, look.padding) = (6.0, [8.0, 4.0]);
    look.key.fill = t.plate;
    (look.key.ink, look.key.font) = (t.ink3, KEY);
    look
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    // No paragraph ends on a lone short word.
    rune::text::set_pretty_wrap(true);
    cx.help_look(help(t));
    let size = cx.window_size();
    let mut root = row().size(size.0, size.1).font(BODY).color(t.ink);
    root = match t.ground {
        Some([top, bottom]) => root.gradient(top, bottom),
        None => root.fill(t.canvas),
    };
    if s.welcome.is_some() {
        return root
            .child(welcome::view(s, size))
            .children(overlays::view(s, size))
            .children(overlays::toast(s));
    }
    let content = match s.screen {
        _ if s.locked.is_some() => empty(
            t,
            "Workspace closed",
            s.locked.as_deref().unwrap_or_default(),
            Some(
                col()
                    .items_center()
                    .gap(14.0)
                    .children(inbox::interrupted_alone(s))
                    .child(button(
                        t,
                        Kind::Primary,
                        None,
                        "Sign in again",
                        "",
                        Act::SignIn,
                    )),
            ),
        )
        .role("status"),
        // Every workspace has at least you in it. Until then nothing can be said about it.
        _ if s.live.is_some() && s.db.who.is_empty() => {
            let title = if s.offline {
                "No connection yet"
            } else {
                "Connecting"
            };
            empty(
                t,
                title,
                "Your workspace shows up here as soon as the server answers.",
                None,
            )
        }
        Screen::Inbox => inbox::view(s, cx.window_size().0),
        Screen::My | Screen::Issues => issues::view(s, cx),
        Screen::Projects => projects::view(s, cx),
        Screen::Views => lists::saved_views(s),
        Screen::Wiki => wiki::view(s, cx),
        Screen::Agents => agents::view(s),
    };
    let mut panel = col()
        .key("panel")
        .grow(1.0)
        .min_h(0.0)
        .radius(10.0)
        .fill(t.panel)
        .border(1.0, t.line)
        .clip_rounded(10.0)
        .child(content);
    if s.open.is_some() {
        panel = panel.child(inspector::view(s));
    }
    root = root.child(sidebar(s)).child(sheen(
        t,
        col()
            .grow(1.0)
            .min_w(0.0)
            .mt(8.0)
            .mr(8.0)
            .mb(8.0)
            .children(s.agents_open.as_deref().map(|text| agents_open(t, text)))
            .children(s.legacy.iter().enumerate().map(|(n, l)| legacy(t, n, l)))
            .child(panel),
    ));
    if s.team {
        root = root.child(overlays::team(s));
    }
    root = root.children(overlays::view(s, size));
    if let Some(x) = overlays::toast(s) {
        root = root.child(x);
    }
    root
}

/// A line above the panel that stays until the person did something about it.
fn notice(t: &Tokens, key: String, text: &str, more: Option<String>, action: El) -> El {
    let more = more.map(|more| para(more, META, t.ink2));
    row()
        .key(key)
        .mb(8.0)
        .pl(14.0)
        .pr(8.0)
        .py(8.0)
        .gap(10.0)
        .items_center()
        .radius(10.0)
        .fill(t.panel)
        .border(1.0, t.line)
        .role("status")
        .label(text)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(para(text, MEDIUM, t.ink))
                .children(more),
        )
        .child(action)
}
/// Edits an older version left behind. Nothing sends them, so this says where they are.
fn legacy(t: &Tokens, n: usize, l: &Legacy) -> El {
    let read = format!("Read them with zack-app --unsent \"{}\"", l.path.display());
    let hide = icon_button(
        t,
        &icons::X,
        "Hide until the next start",
        Act::HideLegacy(n),
    );
    notice(t, format!("legacy-{n}"), &l.notice(), Some(read), hide)
}
/// The sign-in ended without a clear answer about the agents.
fn agents_open(t: &Tokens, text: &str) -> El {
    let again = button(t, Kind::Secondary, None, "Try again", "", Act::SignIn);
    let more = "You approve once more in your browser.".to_string();
    notice(t, "agents-open".into(), text, Some(more), again)
}

fn nav(s: &State, i: &'static Icon, name: &str, keys: &str, active: bool, act: Act) -> El {
    let t = &s.t;
    let mut e = row()
        .h(30.0)
        .mb(1.0)
        .px(8.0)
        .gap(9.0)
        .items_center()
        .radius(6.0)
        .hover_fill(t.hover)
        .held(t.pressed);
    if active {
        e = e.fill(t.selected).hover_fill(t.selected);
    }
    if s.mini {
        e = e.px(0.0).justify_center();
    }
    e = e.child(ic(i, 16.0, if active { t.ink } else { t.ink3 }));
    if !s.mini {
        e = e.child(cut(name, BODY, if active { t.ink } else { t.ink2 }).grow(1.0));
    }
    // An open sidebar says it all. A folded one says it beside the icon.
    if s.mini {
        e = tip(e, &format!("{name}, {keys}")).help_side(Side::Right);
    }
    focusable(
        e.key(format!("nav-{name}"))
            .role("button")
            .label(name)
            .checked(active)
            .on_press(on(act)),
        t,
    )
}

fn sidebar(s: &State) -> El {
    let t = &s.t;
    let d = &s.db;
    let go = |i, name, keys, to: Screen| {
        nav(
            s,
            i,
            name,
            keys,
            s.screen == to && !(to == Screen::Projects && s.proj.is_some()),
            Act::Go(to),
        )
    };
    let mut e = col()
        .key("sidebar")
        .w(if s.mini { 52.0 } else { 220.0 })
        .px(8.0)
        .pb(8.0)
        .min_h(0.0);
    // Header.
    e = e.child(if s.mini {
        row()
            .h(52.0)
            .items_center()
            .justify_center()
            .child(focusable(
                el().size(36.0, 32.0)
                    .radius(6.0)
                    .items_center()
                    .justify_center()
                    .hover_fill(t.hover)
                    .child(wordmark(t, 18.0, true))
                    .role("button")
                    .label("Expand sidebar")
                    .help("Expand sidebar")
                    .help_keys(["["])
                    .help_side(Side::Right)
                    .on_press(on(Act::Mini)),
                t,
            ))
    } else {
        row()
            .h(52.0)
            .pl(8.0)
            .gap(2.0)
            .items_center()
            .child(wordmark(t, 16.0, false))
            .child(gap())
            .child(icon_button(
                t,
                &icons::PLUS,
                "New issue, C",
                Act::New(String::new()),
            ))
            .child(icon_button(
                t,
                &icons::PANEL,
                "Collapse sidebar, [",
                Act::Mini,
            ))
    });
    // Search pill.
    let mut find = row()
        .h(32.0)
        .mb(10.0)
        .gap(10.0)
        .items_center()
        .fill(t.field)
        .border(1.0, t.line2)
        .hover_fill(t.hover)
        .held(t.pressed)
        .child(ic(&icons::SEARCH, 16.0, t.ink3));
    find = if s.mini {
        find.radius(8.0).justify_center()
    } else {
        find.radius(16.0)
            .pl(9.0)
            .pr(7.0)
            .child(txt("Search or run", BODY, t.ink3).grow(1.0))
            .children(caps(t, "cmd"))
    };
    let find = find
        .key("search")
        .role("button")
        .label("Search or run a command")
        .on_press(on(Act::OpenPalette));
    e = e.child(focusable(find, t));
    // Workspace.
    let mut inbox = go(&icons::INBOX, "Inbox", "G I", Screen::Inbox);
    if !d.inbox.is_empty() {
        let n = d.inbox.len();
        let count = row()
            .key("inbox-count")
            .items_center()
            .justify_center()
            .fill(t.needs.solid)
            .role("status")
            .label(format!("{n} waiting for you"));
        inbox = inbox.child(if s.mini {
            count
                .pin(None, Some(-2.0), Some(0.0), None)
                .min_w(14.0)
                .h(14.0)
                .px(3.0)
                .radius(7.0)
                .child(txt(
                    n.to_string(),
                    num(rune::TextStyle::new(9.0, 600.0).lh(12.0)),
                    t.on,
                ))
        } else {
            count
                .min_w(18.0)
                .h(18.0)
                .px(5.0)
                .radius(9.0)
                .child(txt(n.to_string(), COUNT, t.on))
        });
    }
    e = e
        .child(inbox)
        .child(go(&icons::USER, "My Issues", "G M", Screen::My))
        .child(go(&icons::ISSUES, "All Issues", "G A", Screen::Issues))
        .child(el().h(12.0))
        .child(go(&icons::PROJECT, "Projects", "G P", Screen::Projects));
    if !s.mini {
        for p in d.active() {
            let active = s.screen == Screen::Projects && s.proj.as_ref() == Some(&p.id);
            let mut k = row()
                .h(28.0)
                .mb(1.0)
                .px(8.0)
                .gap(9.0)
                .items_center()
                .radius(6.0)
                .hover_fill(t.hover)
                .held(t.pressed);
            if active {
                k = k.fill(t.selected).hover_fill(t.selected);
            }
            k = k
                .child(bead16(t, p.bead))
                .child(cut(&p.name, BODY, if active { t.ink } else { t.ink2 }).grow(1.0));
            // Only a slipping project speaks up, and in words.
            if matches!(p.health, Health::Risk | Health::Off) {
                k = k.child(low(txt(p.health.name(), META, health_ink(t, p.health))));
            }
            let k = k
                .key(format!("nav-project-{}", p.id))
                .role("button")
                .label(format!("{}, {}", p.name, p.health.name()))
                .checked(active)
                .on_press(on(Act::OpenProject(p.id.clone())));
            let to = lists::Place::Project(p.id.clone());
            e = e.child(lists::place(s, focusable(k, t), to));
        }
    }
    e = e
        .child(el().h(12.0))
        .child(go(&icons::VIEWS, "Views", "G V", Screen::Views))
        .child(go(&icons::WIKI, "Wiki & Memory", "G W", Screen::Wiki))
        .child(el().grow(1.0));
    // Dock.
    if s.demo {
        let mut o = row()
            .key("demo")
            .h(28.0)
            .mb(6.0)
            .px(10.0)
            .gap(7.0)
            .items_center()
            .radius(14.0)
            .border(1.0, t.line2)
            .hover_fill(t.hover)
            .child(ic(&icons::PLUG, 14.0, t.ink3));
        o = if s.mini {
            o.px(0.0).justify_center()
        } else {
            o.child(cut("Sample data · Sign in", META, t.ink2))
        };
        let o = o
            .role("button")
            .label("Sample data. Sign in")
            .help("Everything here is invented. Sign in to see your own workspace")
            .on_press(on(Act::SignIn));
        e = e.child(focusable(o, t));
    }
    if s.offline {
        let mut o = row()
            .h(28.0)
            .px(8.0)
            .gap(7.0)
            .items_center()
            .role("status")
            .child(ic(&icons::OFF, 14.0, t.ink2));
        if !s.mini {
            let n = s.queued;
            let queue = if n == 1 {
                "1 change queued".into()
            } else {
                format!("{n} changes queued")
            };
            o = o.child(cut(
                if s.unconfirmed && n > 0 {
                    format!("{n} unconfirmed · retrying")
                } else if n == 0 {
                    "Offline".into()
                } else {
                    format!("Offline, {queue}")
                },
                META,
                t.ink2,
            ));
        }
        e = e.child(o);
    }
    let mut theme = nav(
        s,
        &icons::PALETTE,
        "Theme",
        "Shift V",
        false,
        Act::ThemePicker,
    );
    if !s.mini {
        theme = theme.children(caps(t, "Shift V"));
    }
    e.child(go(&icons::KEY, "Agents & Vault", "G K", Screen::Agents))
        .child(theme)
        .child(presence(s))
}

/// Up to three agents, waiting ones first, and what they are doing in words.
fn presence(s: &State) -> El {
    let t = &s.t;
    let d = &s.db;
    let (wait, work) = (d.waiting().count(), d.working().count());
    let shown = if s.mini { 1 } else { 3 };
    let lead: Vec<_> = d.waiting().chain(d.working()).take(shown).collect();
    let mut badges = row().gap(3.0).items_center();
    for a in &lead {
        let c = if a.state == AgentState::Waiting {
            t.needs.glyph
        } else {
            t.working.glyph
        };
        // The cutout ring takes the sidebar's own color, so the dot reads as cut into the badge.
        let mark = el()
            .absolute(12.0, 15.0)
            .size(9.0, 9.0)
            .radius(4.5)
            .fill(t.av_side)
            .child(dot(6.0, c).absolute(1.5, 1.5));
        // The box holds the badge and its dot, so 3 between boxes keeps every dot off its neighbor.
        badges = badges.child(
            el().size(21.0, 24.0)
                .child(badge(s, &a.id).absolute(0.0, 3.0))
                .child(mark),
        );
    }
    if lead.is_empty() {
        badges = badges.child(badge(s, &d.me));
    }
    let words = match (wait, work) {
        (0, 0) => "All quiet".to_string(),
        (w, 0) => format!("{w} waiting"),
        (0, w) => format!("{w} active"),
        (a, b) => format!("{a} waiting · {b} active"),
    };
    let mut e = row()
        .key("presence")
        .h(42.0)
        .mt(6.0)
        .px(8.0)
        .gap(if lead.is_empty() { 7.0 } else { 6.0 })
        .items_center()
        .radius(8.0)
        .border(1.0, t.line)
        .hover_fill(t.hover)
        .child(badges);
    if s.mini {
        e = e.px(0.0).justify_center();
    } else {
        e = e.child(cut(words, num(META), t.ink2).grow(1.0));
    }
    let label = format!("{work} working, {wait} waiting for you. Open team.");
    focusable(
        e.role("button")
            .label(label)
            .expanded(s.team)
            .on_press(on(Act::Team)),
        t,
    )
}
