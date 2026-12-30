//! Frame: sidebar, main panel, and the layers above it.
pub mod access;
pub mod adding;
pub mod agents;
pub mod contacts;
mod crm;
pub mod crm_import;
pub mod crm_merge;
pub mod crm_record;
pub mod feedback;
pub mod files;
pub mod heard;
pub mod inbox;
pub mod inspector;
pub mod issues;
pub mod lists;
pub mod map;
pub mod motion;
pub mod now;
pub mod overlays;
pub mod pad;
pub mod plan;
pub mod projects;
pub mod props;
pub mod screens;
pub mod settings;
pub mod time;
pub mod timeline;
mod voice;
pub mod welcome;
pub mod widgets;
pub mod wiki;

use crate::actions::{self, On};
use crate::icons;
use crate::model::*;
use crate::now::AtWork;
use crate::platform::frame::Frame;
use crate::signin::Visitor;
use crate::state::lists::{Aim, Group};
use crate::state::{Act, Screen, State};
use crate::store::Legacy;
use crate::theme::{Theme, Tokens};
use rune::{Cx, El, HelpLook, Icon, Shape, Side, col, el, row};
use widgets::*;
use zack_i18n::worded;
use zack_proto::parts::Part;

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
        .label(t!("app.zack"))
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
        // With less left than this no list can be read beside the panel, so it stays whole below it.
        let drawer = inspector::DRAWER;
        let beside = s.open.is_some() && inner - drawer >= 200.0;
        Self {
            width: inner,
            height: height - f.down - f.top - 8.0 - 2.0 - notices_height(s, inner + 2.0),
            window: height,
            covered: if beside { drawer } else { 0.0 },
        }
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    crate::platform::glass::look(s, cx);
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
        let room = (size.0, size.1 - f.down);
        root = root
            .child(welcome::view(s, room))
            .children(overlays::view(s, room))
            .children(overlays::toast(s));
        return crate::platform::glass::below(s, size, root);
    }
    if s.wall && s.locked.is_none() && !s.connecting() {
        let root = root
            .child(now::view(s, (size.0, size.1 - f.down)))
            .children(overlays::view(s, size))
            .children(overlays::toast(s));
        return crate::platform::glass::below(s, size, root);
    }
    let room = Room::new(s, size, f);
    let content = match s.screen {
        _ if s.locked.is_some() => empty(
            t,
            t!("mod.workspace_closed"),
            &worded(s.locked.as_deref().unwrap_or_default()),
            Some(
                col()
                    .items_center()
                    .gap(14.0)
                    .children(inbox::interrupted_alone(s))
                    .child(button(
                        t,
                        Kind::Primary,
                        None,
                        t!("mod.sign_in_again"),
                        "",
                        Act::SignIn,
                    )),
            ),
        )
        .role("status"),
        // Every workspace has at least you in it. Until then nothing can be said about it.
        _ if s.connecting() => {
            let title = if s.offline {
                t!("mod.no_connection_yet")
            } else {
                t!("mod.connecting")
            };
            empty(t, title, t!("mod.your_workspace_shows_up_here"), None)
        }
        Screen::Inbox => inbox::view(s, room),
        Screen::Today | Screen::My | Screen::Issues => issues::view(s, cx, room),
        Screen::Projects => projects::view(s, cx, room),
        Screen::Views => lists::page(s),
        Screen::Wiki => wiki::view(s, cx, room.width),
        Screen::Access => access::view(s, cx, room),
        Screen::Time => time::view(s, room),
        Screen::Agents => agents::view(s, room.list()),
        Screen::Settings => settings::view(s),
        _ => crm::view(s, cx, room),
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
            .children(screens::notices(s, room.width + 2.0))
            .children(s.agents_here.iter().map(|agent| agent_here(t, agent)))
            .children(s.agents_open.as_deref().map(|text| agents_open(t, text)))
            .children(s.time.doubt.as_ref().map(|d| {
                let [text, what, _] = time::doubt_words(s, d);
                notice(t, "timer-doubt".into(), &text, what, time::doubt(s, d))
            }))
            .children(s.legacy.iter().enumerate().map(|(n, l)| legacy(t, n, l)))
            .children(s.asks_lestack().then(|| lestack(t)))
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
    } else if s.open.is_some() && s.ov.is_none() {
        // The panel of an issue is open and no field has the caret.
        root = root.on_paste_content(|s: &mut State, c, tx| {
            files::paste(s, c, tx, false);
        });
    }
    if s.screen == Screen::Inbox && s.ov.is_none() && s.locked.is_none() {
        // A picture from the clipboard goes along with the answer.
        root = root.on_paste_content(|s: &mut State, c, tx| {
            if s.clip_paste(c) {
                tx.instant();
            }
        });
    }
    if let Some(m) = crate::platform::context::view(s, size) {
        root = root.child(m);
    }
    crate::platform::glass::below(s, size, root)
}

const NOTICE_ICON: f32 = 16.0;

/// How high a notice gets in a column this wide, with the space below it. `action` is as wide as the
/// button beside the text.
fn notice_height(text: &str, more: &str, action: f32, width: f32) -> f32 {
    // The padding and the gap.
    let around = 14.0 + NOTICE_ICON + 10.0 + 10.0 + 8.0;
    let line = Some((width - around - action).max(1.0));
    let high = |text: &str, style| rune::text::measure(text, &[], style, line).1;
    high(text, MEDIUM) + 2.0 + high(more, META) + 16.0 + 8.0
}
fn notices_height(s: &State, width: f32) -> f32 {
    let old = s.legacy.iter();
    let old = old.map(|l| notice_height(&l.notice(), &how_to_read(l), 28.0, width));
    let agents = s.agents_open.as_deref().map(|text| {
        let button = rune::text::measure(&worded(AGAIN), &[], MEDIUM, None).0 + 20.0;
        notice_height(&worded(text), &worded(ONCE_MORE), button, width)
    });
    let here = s.agents_here.iter().map(|agent| {
        let button = rune::text::measure(t!("hands.stop"), &[], MEDIUM, None).0 + 20.0;
        notice_height(
            &works_here(agent),
            t!("hands.stop_ends_it_now"),
            button,
            width,
        )
    });
    let lestack = s.asks_lestack().then(|| {
        let word = |w| rune::text::measure(w, &[], MEDIUM, None).0 + 20.0;
        let buttons = word(t!("company.lestack_yes")) + 6.0 + word(t!("company.lestack_no"));
        let (ask, text) = (t!("company.lestack_ask"), t!("company.lestack_text"));
        notice_height(ask, text, buttons, width)
    });
    let doubt = s.time.doubt.as_ref().map(|d| {
        let [text, what, stop] = time::doubt_words(s, d);
        let wide = |x: &str| rune::text::measure(x, &[], MEDIUM, None).0 + 20.0;
        // The second button has an edge.
        let keep = if d.ahead {
            0.0
        } else {
            wide(time::keep()) + 6.0
        };
        notice_height(&text, &what, keep + wide(&stop), width)
    });
    let notes = old.chain(agents).chain(here).chain(lestack).chain(doubt);
    notes.sum::<f32>() + screens::height(s, width)
}
/// A line above the panel that stays until the person did something about it.
fn notice(t: &Tokens, key: String, text: &str, more: String, action: El) -> El {
    told(t, key, (&icons::WARN, t.needs.glyph), text, more, action)
}
/// The same with a sign and an edge of its own.
fn told(
    t: &Tokens,
    key: String,
    (sign, edge): (&'static Icon, rune::Color),
    text: &str,
    more: String,
    action: El,
) -> El {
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
        .border(1.0, edge)
        .role("status")
        .label(text)
        .child(ic(sign, NOTICE_ICON, edge))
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
        return t!("mod.check_the_file_and_its", display = l.path.display());
    }
    t!("mod.read_them_with_zack_app", display = l.path.display())
}
/// Edits an older version left behind. Nothing sends them, so this says where they are.
fn legacy(t: &Tokens, n: usize, l: &Legacy) -> El {
    let hide = icon_button(
        t,
        &icons::X,
        t!("mod.hide_until_the_next_start"),
        Act::HideLegacy(n),
    );
    notice(t, format!("legacy-{n}"), &l.notice(), how_to_read(l), hide)
}
fn works_here(agent: &Visitor) -> String {
    t!("hands.an_agent_works_here", name = agent.name)
}
/// An agent from another computer works on this one. It stays in sight on every screen until that ends.
fn agent_here(t: &Tokens, agent: &Visitor) -> El {
    let act = Act::StopAgents(agent.profile.clone());
    let stop = button(t, Kind::Secondary, None, t!("hands.stop"), "", act);
    let key = format!("agent-here-{}", agent.name);
    notice(
        t,
        key,
        &works_here(agent),
        t!("hands.stop_ends_it_now").into(),
        stop,
    )
}
const AGAIN: &str = "Try again";
const ONCE_MORE: &str = "You approve once more in your browser.";
/// The sign-in ended without a clear answer about the agents.
fn agents_open(t: &Tokens, text: &str) -> El {
    let again = button(t, Kind::Secondary, None, &worded(AGAIN), "", Act::SignIn);
    notice(
        t,
        "agents-open".into(),
        &worded(text),
        worded(ONCE_MORE).into(),
        again,
    )
}

/// The one question of the first start. Its answer is a switch in the Settings from then on.
fn lestack(t: &Tokens) -> El {
    use crate::state::settings::Do;
    let act = |to| Act::Settings(to);
    let both = row()
        .gap(6.0)
        .child(button(
            t,
            Kind::Quiet,
            None,
            t!("company.lestack_no"),
            "",
            act(Do::NoLeStack),
        ))
        .child(button(
            t,
            Kind::Primary,
            None,
            t!("company.lestack_yes"),
            "",
            act(Do::LeStack(true)),
        ));
    let sign = (&icons::PLUS, t.accent.mark);
    let more = t!("company.lestack_text").into();
    told(
        t,
        "lestack".into(),
        sign,
        t!("company.lestack_ask"),
        more,
        both,
    )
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
            s.screen == to && !(to == Screen::Projects && s.proj.is_some())
                || s.screen.crm() && to == Screen::Customers,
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
                        .label(t!("mod.expand_sidebar"))
                        .help(t!("mod.expand_sidebar"))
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
                t!("mod.new_issue_c"),
                Act::New(String::new()),
            ))
            .child(icon_button(
                t,
                &icons::PANEL,
                t!("mod.collapse_sidebar"),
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
            .child(txt(t!("mod.search_or_run"), BODY, t.ink3).grow(1.0))
            .children(caps(t, "cmd K", false))
    };
    let find = find
        .key("search")
        .role("button")
        .label(t!("mod.search_or_run_a_command"))
        .on_press(on(Act::Palette));
    e = e.child(focusable(find, t));
    // Workspace.
    let mut inbox = go(&icons::INBOX, t!("actions.inbox"), "G I", Screen::Inbox);
    if !d.inbox.is_empty() {
        let n = d.inbox.len();
        let count = row()
            .key("inbox-count")
            .items_center()
            .justify_center()
            .fill(t.needs.solid)
            .role("status")
            .label(tn!("mod.waiting_for_you", n));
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
    // In a low window the groups stand closer, so that the last place is whole.
    let apart = if height < 660.0 { 5.0 } else { 12.0 };
    let mut places = scroll("places")
        .mx(-8.0)
        .px(8.0)
        .mt(-2.0)
        .pt(2.0)
        .child(inbox)
        .child(go(&icons::CAL2, t!("time.today"), "G D", Screen::Today))
        .child(go(&icons::USER, t!("actions.my_issues"), "G M", Screen::My))
        .child(go(
            &icons::ISSUES,
            t!("actions.all_issues"),
            "G A",
            Screen::Issues,
        ))
        .child(el().h(apart))
        .child(go(
            &icons::PROJECT,
            t!("actions.projects"),
            "G P",
            Screen::Projects,
        ));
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
            // An issue can be dropped on the project it should go to.
            let to = Aim {
                to: vec![Group::Project(p.id.clone())],
                at: None,
            };
            if s.lists.aim.as_ref() == Some(&to) {
                k = k.fill(t.selected);
            }
            let k = issues::takes(k, move |_, _| to.clone());
            let k = actions::menu(k, On::Project(p.id.clone()))
                .key(format!("nav-project-{}", p.id))
                .role("button")
                .label(format!("{}, {}", p.name, p.health.name()))
                .checked(active)
                .on_press(on(Act::OpenProject(p.id.clone())));
            places = places.child(focusable(k, t));
        }
    }
    places = places.child(el().h(apart));
    if s.has_crm() {
        let customers = t!("crm_app.customers");
        places = places
            .child(go(&icons::USERS, customers, "G C", Screen::Customers))
            .children(crm_import::going(s).filter(|_| !mini));
    }
    places = places.child(go(&icons::VIEWS, t!("actions.views"), "G V", Screen::Views));
    if !s.off(Part::Wiki) {
        places = places.child(go(
            &icons::WIKI,
            t!("actions.wiki_memory"),
            "G W",
            Screen::Wiki,
        ));
    }
    if !s.off(Part::Time) {
        places = places.child(go(&icons::CLOCK, t!("time.time"), "G T", Screen::Time));
    }
    // Dock. In a low window only what cannot wait stays there, the rest follows the places.
    // An older server cannot say who may use what.
    let access =
        (!s.db.older).then(|| go(&icons::SHIELD, t!("access.access"), "G E", Screen::Access));
    let agents = go(
        &icons::KEY,
        t!("actions.agents_vault"),
        "G K",
        Screen::Agents,
    );
    let set = go(
        &icons::SETTINGS,
        t!("company.settings"),
        "G S",
        Screen::Settings,
    );
    let more = access.into_iter().chain([agents, set, presence(s, mini)]);
    let timer = time::timer(s, mini);
    let low = height < if timer.is_some() { 660.0 } else { 620.0 };
    let mut dock = vec![];
    if low {
        places = places.child(el().h(12.0)).children(more);
    } else {
        dock.extend(more);
    }
    e = e.child(places).child(el().h(8.0));
    e = e.children(timer);
    if let Some(offer) = s.shell.update.offer() {
        use crate::platform::update::{Offer, take};
        let v = offer.version();
        let (words, label) = match offer {
            Offer::Restart(_) => (
                t!("mod.restart_to_update"),
                t!("mod.restart_to_update_to_zack", v = v),
            ),
            Offer::Download(_) => (
                t!("mod.download_update"),
                t!("mod.zack_is_ready_download_it", v = v),
            ),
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
                Some(why) => t!("mod.zack_is_ready", v = v, why = why),
                None => t!("update.zack_is_ready", v = v),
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
            o.child(cut(t!("mod.sample_data_sign_in_2"), META, t.ink2))
        };
        let o = o
            .role("button")
            .label(t!("mod.sample_data_sign_in"))
            .help(t!("mod.everything_here_is_invented_sign"))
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
            let queue = tn!("mod.changes_queued", n);
            o = o.child(cut(
                if s.unconfirmed && n > 0 {
                    t!("mod.unconfirmed_retrying", n = n)
                } else if n == 0 {
                    t!("mod.offline_2").into()
                } else {
                    t!("mod.offline", queue = queue)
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
    let at = s.at_work();
    let shown = if mini { 1 } else { 3 };
    let mut lead: Vec<_> = d.waiting().chain(d.working()).collect();
    // The own ones first, as the words say it.
    lead.sort_by_key(|a| a.state != AgentState::Waiting && !d.is_mine(&a.id));
    lead.truncate(shown);
    // Next to two numbers of your own there is no room for a third one. The label and the open team
    // have it.
    let full = at.waiting > 0 && at.working > 0;
    let words = tally(AtWork {
        others: if full { 0 } else { at.others },
        ..at
    });
    // Each badge and its dot take 21. Two long numbers move them together, down to where the dots stand
    // on the edges of their neighbors.
    let need = rune::text::measure(&words, &[], num(META), None).0.ceil();
    let room = SIDEBAR - 16.0 - 18.0 - 6.0 - need;
    let many = lead.len().max(1) as f32 - 1.0;
    let apart = ((room - 21.0) / many.max(1.0)).clamp(12.0, 24.0).floor();
    let (mut badges, mut dots) = (el().size(many * apart + 21.0, 24.0), vec![]);
    for (n, a) in lead.iter().enumerate() {
        let c = if a.state == AgentState::Waiting {
            t.needs.glyph
        } else {
            t.working.glyph
        };
        // The cutout ring takes the sidebar's own color, so the dot reads as cut into the badge.
        let mark = el()
            .absolute(n as f32 * apart + 12.0, 15.0)
            .size(9.0, 9.0)
            .radius(4.5)
            .fill(t.av_side)
            .child(dot(6.0, c).absolute(1.5, 1.5));
        badges = badges.child(badge(s, &a.id).absolute(n as f32 * apart, 3.0));
        dots.push(mark);
    }
    badges = if lead.is_empty() {
        badge(s, &d.me)
    } else {
        badges.children(dots)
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
    let working = tn!("mod.working", at.working);
    let waiting = tn!("mod.waiting_for_you", at.waiting);
    let others = match at.others {
        0 => String::new(),
        n => format!(", {}", tn!("mod.of_others", n)),
    };
    let label = format!("{working}{others}, {waiting}. {}", t!("mod.open_team"));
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
    use crate::state::time::{Doubt, TimeAct};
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
                        s.settings.lestack = crate::state::settings::LeStack::Off;
                    }
                    let mut rt = Runtime::new(s, view, size, Env::new(true, 1.0));
                    rt.set_chrome_insets(frame::pretend(platform).unwrap());
                    rt.update(|s, tx| {
                        if old {
                            s.apply(Act::Time(TimeAct::Toggle(Some("Z-42".into()))));
                            s.time.doubt = s.running().map(|w| Doubt {
                                id: w.id.clone(),
                                end: w.start,
                                slept: true,
                                ahead: false,
                            });
                            assert!(s.time.doubt.is_some());
                        }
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
