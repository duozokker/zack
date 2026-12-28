//! Frame: sidebar, main panel, and the layers above it.
pub mod agents;
pub mod contacts;
pub mod inbox;
pub mod inspector;
pub mod issues;
pub mod motion;
pub mod overlays;
pub mod projects;
pub mod welcome;
pub mod widgets;
pub mod wiki;

use crate::icons;
use crate::model::*;
use crate::platform::frame::Frame;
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

/// In a window narrower than this the sidebar is always collapsed.
const NARROW: f32 = 760.0;
const SIDEBAR: f32 = 220.0;

fn rail(s: &State, width: f32) -> bool {
    s.mini || width < NARROW
}

/// What the panel has for its content. The one place that knows, so no screen guesses it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub width: f32,
    pub height: f32,
    /// Height of the whole window.
    pub window: f32,
    /// How much of the right side lies under the panel of an open issue or contact.
    pub covered: f32,
}
impl Room {
    /// The width a list has left. It ends where the panel over it begins.
    pub fn list(&self) -> f32 {
        self.width - self.covered
    }
    fn new(s: &State, (width, height): (f32, f32), f: Frame) -> Self {
        let side = if rail(s, width) { f.rail } else { SIDEBAR };
        // The panel's margin on the right, and its border.
        let inner = width - side - 8.0 - 2.0;
        let contact = s.contacts.open.as_ref().filter(|_| s.on_contacts());
        let contact = contact.is_some_and(|id| s.db.contact(id).is_some());
        // With less left than this no list can be read beside the panel, so it stays whole below it.
        let beside = (s.open.is_some() || contact) && inner - inspector::DRAWER >= 200.0;
        Self {
            width: inner,
            height: height - f.down - f.top - 8.0 - 2.0 - notices_height(s, inner + 2.0),
            window: height,
            covered: if beside { inspector::DRAWER } else { 0.0 },
        }
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = &s.t;
    // No paragraph ends on a lone short word.
    rune::text::set_pretty_wrap(true);
    cx.help_look(help(t));
    cx.zoom(s.shell.zoom());
    let size = cx.window_size();
    let f = Frame::new(
        s.shell.pretend.unwrap_or(cx.chrome_insets()),
        s.shell.zoom(),
    );
    let mut root = row()
        .size(size.0, size.1)
        .pt(f.down)
        .font(BODY)
        .color(t.ink);
    root = match t.ground {
        Some([top, bottom]) => root.gradient(top, bottom),
        None => root.fill(t.canvas),
    };
    if s.welcome.is_some() {
        let size = (size.0, size.1 - f.down);
        return root
            .child(welcome::view(s, size))
            .children(overlays::view(s, size))
            .children(overlays::toast(s));
    }
    let room = Room::new(s, size, f);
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
        _ if s.connecting() => {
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
        Screen::Inbox => inbox::view(s, room),
        Screen::My | Screen::Issues => issues::view(s, cx, room),
        Screen::Projects => projects::view(s, cx, room),
        Screen::Views => projects::saved_views(s),
        Screen::Wiki => wiki::view(s, cx, room.width),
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
    let main = sheen(
        t,
        col()
            .grow(1.0)
            .min_h(0.0)
            .mr(8.0)
            .mb(8.0)
            .children(s.agents_open.as_deref().map(|text| agents_open(t, text)))
            .children(s.legacy.iter().enumerate().map(|(n, l)| legacy(t, n, l)))
            .child(panel),
    );
    root = root.child(sidebar(s, f, size)).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            // Above the panel the window is empty. It moves the window, and caption buttons sit here.
            .child(el().key("band").h(f.top).window_drag())
            .child(main),
    );
    if s.team {
        root = root.child(overlays::team(s));
    }
    root = root.children(overlays::view(s, size));
    if let Some(x) = overlays::toast(s) {
        root = root.child(x);
    }
    if s.screen == Screen::Wiki {
        // Picked blocks hold no focus, and without one only the root hears of a paste.
        root = root.on_paste_content(|s: &mut State, c, tx| {
            if s.ov.is_none() && s.locked.is_none() && s.lost().is_none() {
                s.wiki_paste(c, tx);
            }
        });
    }
    if let Some(m) = crate::platform::context::view(s, size) {
        root = root.child(m);
    }
    root
}

/// How high a notice gets in a column this wide, with the space below it. `action` is as wide as the
/// button beside the text.
fn notice_height(text: &str, more: &str, action: f32, width: f32) -> f32 {
    // The padding and the gap.
    let line = Some((width - 14.0 - 8.0 - 10.0 - action).max(1.0));
    let high = |text: &str, style| rune::text::measure(text, &[], style, line).1;
    high(text, MEDIUM) + 2.0 + high(more, META) + 16.0 + 8.0
}
fn notices_height(s: &State, width: f32) -> f32 {
    let old = s.legacy.iter();
    let old = old.map(|l| notice_height(&l.notice(), &how_to_read(l), 28.0, width));
    let agents = s.agents_open.as_deref().map(|text| {
        let button = rune::text::measure(AGAIN, &[], MEDIUM, None).0 + 20.0;
        notice_height(text, ONCE_MORE, button, width)
    });
    old.chain(agents).sum()
}
/// A line above the panel that stays until the person did something about it.
fn notice(t: &Tokens, key: String, text: &str, more: String, action: El) -> El {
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
                .child(para(more, META, t.ink2)),
        )
        .child(action)
}
fn how_to_read(l: &Legacy) -> String {
    if l.unsent.is_none() {
        return format!(
            "Check the file and its read permissions, then restart Zack.\n{}",
            l.path.display()
        );
    }
    format!("Read them with zack-app --unsent \"{}\"", l.path.display())
}
/// Edits an older version left behind. Nothing sends them, so this says where they are.
fn legacy(t: &Tokens, n: usize, l: &Legacy) -> El {
    let hide = icon_button(
        t,
        &icons::X,
        "Hide until the next start",
        Act::HideLegacy(n),
    );
    notice(t, format!("legacy-{n}"), &l.notice(), how_to_read(l), hide)
}
const AGAIN: &str = "Try again";
const ONCE_MORE: &str = "You approve once more in your browser.";
/// The sign-in ended without a clear answer about the agents.
fn agents_open(t: &Tokens, text: &str) -> El {
    let again = button(t, Kind::Secondary, None, AGAIN, "", Act::SignIn);
    notice(t, "agents-open".into(), text, ONCE_MORE.into(), again)
}

fn nav(
    s: &State,
    mini: bool,
    i: &'static Icon,
    name: &str,
    keys: &str,
    active: bool,
    act: Act,
) -> El {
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
    if mini {
        e = e.px(0.0).justify_center();
    }
    e = e.child(ic(i, 16.0, if active { t.ink } else { t.ink3 }));
    if mini {
        // An open sidebar says it all. A folded one says it beside the icon.
        e = tip(e, &format!("{name}, {keys}")).help_side(Side::Right);
    } else {
        e = e.child(cut(name, BODY, if active { t.ink } else { t.ink2 }).grow(1.0));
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

fn sidebar(s: &State, f: Frame, (width, height): (f32, f32)) -> El {
    let mini = rail(s, width);
    let t = &s.t;
    let d = &s.db;
    let go = |i, name, keys, to: Screen| {
        nav(
            s,
            mini,
            i,
            name,
            keys,
            s.screen == to && !(to == Screen::Projects && s.proj.is_some()),
            Act::Go(to),
        )
    };
    let mut e = col()
        .key("sidebar")
        .w(if mini { f.rail } else { SIDEBAR })
        .px(8.0)
        .pb(8.0)
        .min_h(0.0);
    // Header. The traffic lights have the strip above it to themselves.
    if f.strip > 0.0 {
        e = e.child(el().key("strip").h(f.strip).mx(-8.0).window_drag());
    }
    e = e.child(if mini {
        let mark = el()
            .size(36.0, 32.0)
            .radius(6.0)
            .items_center()
            .justify_center()
            .child(wordmark(t, 18.0, true));
        row()
            .h(52.0)
            .window_drag()
            .items_center()
            .justify_center()
            // In a narrow window there is nothing to expand into.
            .child(if width < NARROW {
                mark
            } else {
                focusable(
                    mark.key("expand")
                        .hover_fill(t.hover)
                        .role("button")
                        .label("Expand sidebar")
                        .help("Expand sidebar")
                        .help_keys(["["])
                        .help_side(Side::Right)
                        .on_press(on(Act::Mini)),
                    t,
                )
            })
    } else {
        row()
            .h(52.0)
            .window_drag()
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
    find = if mini {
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
        .on_press(on(Act::Palette));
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
        inbox = inbox.child(if mini {
            count
                // Beside the icon, however wide the rail is.
                .pin(None, Some(-2.0), Some((f.rail - 52.0) / 2.0), None)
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
    // The places scroll, so a long list of projects never pushes the dock out of the window.
    // The count on the collapsed inbox sticks out by 2, and the region would cut it.
    let mut places = scroll("places")
        .mx(-8.0)
        .px(8.0)
        .mt(-2.0)
        .pt(2.0)
        .child(inbox)
        .child(go(&icons::USER, "My Issues", "G M", Screen::My))
        .child(go(&icons::ISSUES, "All Issues", "G A", Screen::Issues))
        .child(el().h(12.0))
        .child(go(&icons::PROJECT, "Projects", "G P", Screen::Projects));
    if !mini {
        for p in &d.projects {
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
            places = places.child(focusable(k, t));
        }
    }
    places = places
        .child(el().h(12.0))
        .child(go(&icons::VIEWS, "Views", "G V", Screen::Views))
        .child(go(&icons::WIKI, "Wiki & Memory", "G W", Screen::Wiki));
    // Dock. In a low window only what cannot wait stays there, the rest follows the places.
    let agents = go(&icons::KEY, "Agents & Vault", "G K", Screen::Agents);
    let mut theme = nav(
        s,
        mini,
        &icons::PALETTE,
        "Theme",
        "Shift V",
        false,
        Act::ThemePicker,
    );
    if !mini {
        theme = theme.children(caps(t, "Shift V"));
    }
    let more = [agents, theme, presence(s, mini)];
    let low = height < 520.0;
    let mut dock = vec![];
    if low {
        places = places.child(el().h(12.0)).children(more);
    } else {
        dock.extend(more);
    }
    e = e.child(places).child(el().h(8.0));
    if let Some(offer) = s.shell.update.offer() {
        use crate::platform::update::{Offer, take};
        let v = offer.version();
        let (words, label) = match offer {
            Offer::Restart(_) => (
                "Restart to update",
                format!("Restart to update to Zack {v}"),
            ),
            Offer::Download(_) => ("Download update", format!("Zack {v} is ready, download it")),
        };
        let mut o = row()
            .key("update")
            .h(28.0)
            .mb(6.0)
            .px(10.0)
            .gap(7.0)
            .items_center()
            .radius(14.0)
            .border(1.0, t.line2)
            .hover_fill(t.hover)
            .child(ic(&icons::CYCLE, 14.0, t.ink2));
        o = if mini {
            o.px(0.0).justify_center()
        } else {
            o.child(cut(words, META, t.ink))
        };
        let o = o
            .role("button")
            .label(label)
            .help(match s.shell.update.why() {
                Some(why) => format!("Zack {v} is ready. {why}"),
                None => format!("Zack {v} is ready"),
            })
            .on_press(take);
        e = e.child(focusable(o, t));
    }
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
        o = if mini {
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
        if !mini {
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
    e.children(dock)
}

/// Up to three agents, waiting ones first, and what they are doing in words.
fn presence(s: &State, mini: bool) -> El {
    let t = &s.t;
    let d = &s.db;
    let (wait, work) = (d.waiting().count(), d.working().count());
    let shown = if mini { 1 } else { 3 };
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
    if mini {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{frame, window};
    use rune::{Env, Runtime};

    #[test]
    fn only_a_readable_cache_offers_export() {
        let mut file = Legacy {
            path: "old.sqlite3".into(),
            unsent: None,
        };
        let notice = how_to_read(&file);
        assert!(notice.contains("old.sqlite3") && notice.contains("restart Zack"));
        assert!(!notice.contains("--unsent"));
        file.unsent = Some(2);
        assert!(how_to_read(&file).contains("--unsent"));
    }

    /// The board, the inbox and the wiki all cut their text for this width.
    #[test]
    fn the_room_a_screen_is_told_is_the_room_it_gets() {
        for platform in ["macos", "windows", "native"] {
            for size in [(1440.0, 900.0), (960.0, 600.0)] {
                for (mini, zoom, old) in [
                    (false, 0, false),
                    (true, 0, false),
                    (false, 4, false),
                    (false, -2, true),
                    (true, 4, true),
                ] {
                    let mut s = State::mock();
                    if old {
                        s.legacy.push(Legacy {
                            path: "/home/someone/.local/share/zack/an-old-workspace.sqlite".into(),
                            unsent: Some(3),
                        });
                        let text = "The agents on this computer may still belong to somebody else.";
                        s.agents_open = Some(text.into());
                    }
                    let mut rt = Runtime::new(s, view, size, Env::new(true, 1.0));
                    rt.set_chrome_insets(frame::pretend(platform).unwrap());
                    rt.update(|s, tx| {
                        s.mini = mini;
                        for _ in 0..i32::abs(zoom) {
                            window::zoom(s, zoom.signum(), tx);
                        }
                    });
                    for _ in 0..3 {
                        rt.frame(0.0);
                    }
                    let all = rt.elements();
                    let panel = all.iter().find(|e| e.key.as_deref() == Some("panel"));
                    let [x, y, w, h] = panel.unwrap().rect;
                    let k = rt.state.shell.zoom();
                    // The insets as the view got them: in our points.
                    let mut i = frame::pretend(platform).unwrap();
                    i.leading /= k;
                    i.trailing /= k;
                    i.height /= k;
                    let window = (size.0 / k, size.1 / k);
                    let room = Room::new(&rt.state, window, Frame::new(i, k));
                    let what = format!("{platform} {size:?} mini {mini} zoom {k} old {old}");
                    assert!((room.width - (w - 2.0)).abs() < 1.0, "{what}: {room:?} {w}");
                    assert!(
                        (room.height - (h - 2.0)).abs() < 1.0,
                        "{what}: {room:?} {h}"
                    );
                    assert!((x + w + 8.0 - window.0).abs() < 1.0, "{what}: {x} {w}");
                    assert!((y + h + 8.0 - window.1).abs() < 1.0, "{what}: {y} {h}");
                }
            }
        }
    }
}
