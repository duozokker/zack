//! What makes Zack a desktop app rather than a page: the remembered window, the Dock and
//! taskbar badge, the macOS menu bar and `zack://` links.

use crate::i18n::messages;
use crate::{State, i18n, state::Screen};
use rune::{App, MenuItem, Shortcut, Tx, WindowHandle, WindowPlacement};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;

thread_local! {
    static WINDOW: RefCell<Option<WindowHandle>> = const { RefCell::new(None) };
    static BADGE: RefCell<Option<(u32, i18n::Lang)>> = const { RefCell::new(None) };
}

#[derive(Serialize, Deserialize)]
struct Saved {
    position: (i32, i32),
    size: (u32, u32),
    scale: f64,
    maximized: bool,
    full_screen: bool,
}

fn placement_file() -> Option<std::path::PathBuf> {
    crate::config::dir().ok().map(|dir| dir.join("desktop-window.json"))
}

pub fn saved_placement() -> Option<WindowPlacement> {
    let saved: Saved = serde_json::from_slice(&std::fs::read(placement_file()?).ok()?).ok()?;
    // A size below the minimum or a broken scale means the file is not ours to trust.
    if saved.size.0 < 400 || saved.size.1 < 300 || !(0.5..=8.0).contains(&saved.scale) {
        return None;
    }
    Some(WindowPlacement {
        position: saved.position,
        content_size: saved.size,
        scale: saved.scale,
        maximized: saved.maximized,
        full_screen: saved.full_screen,
        ..WindowPlacement::default()
    })
}

pub fn remember(_: &mut State, placement: WindowPlacement, _: &mut Tx) -> bool {
    if placement.minimized {
        return false;
    }
    // While maximized, keep the frame the window restores to where the system knows it.
    let (position, size) = placement
        .restore
        .unwrap_or((placement.position, placement.content_size));
    let saved = Saved {
        position,
        size,
        scale: placement.scale,
        maximized: placement.maximized,
        full_screen: placement.full_screen,
    };
    if let (Some(path), Ok(json)) = (placement_file(), serde_json::to_vec(&saved)) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, json);
    }
    false
}

pub fn attach(window: &WindowHandle) {
    WINDOW.with(|slot| *slot.borrow_mut() = Some(window.clone()));
    BADGE.with(|badge| *badge.borrow_mut() = None);
    #[cfg(target_os = "macos")]
    macos::observe_activation();
}

pub fn activate_notification(activation: Option<String>) {
    rune_notify::bring_to_front();
    reveal(activation);
}

pub fn reveal(activation: Option<String>) {
    WINDOW.with(|slot| {
        if let Some(window) = slot.borrow().as_ref() {
            if let Some(token) = activation {
                window.activate(token);
            } else {
                window.open();
                window.focus();
            }
        }
    });
}

pub fn window_closed() {
    #[cfg(target_os = "macos")]
    macos::CLOSED.set(true);
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{cell::{Cell, RefCell}, ptr::NonNull};
    use objc2::{MainThreadMarker, rc::Retained, runtime::ProtocolObject};
    use objc2_app_kit::NSApplicationDidBecomeActiveNotification;
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSOperationQueue};

    thread_local! {
        pub(super) static CLOSED: Cell<bool> = const { Cell::new(false) };
        static OBSERVER: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>> = const { RefCell::new(None) };
    }

    pub(super) fn observe_activation() {
        let Some(_main) = MainThreadMarker::new() else { return };
        OBSERVER.with(|slot| {
            if slot.borrow().is_some() { return; }
            let center = NSNotificationCenter::defaultCenter();
            let callback = block2::RcBlock::new(|_: NonNull<NSNotification>| {
                if CLOSED.replace(false) {
                    super::reveal(None);
                }
            });
            // The main queue owns delivery. Keep the token for the app's lifetime.
            let observer = unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(NSApplicationDidBecomeActiveNotification), None,
                    Some(&NSOperationQueue::mainQueue()), &callback,
                )
            };
            *slot.borrow_mut() = Some(observer);
        });
    }
}

/// The inbox count on the Dock icon (macOS) or the taskbar button (Windows). Linux has no
/// standard badge; the notification for each new card does that job there.
pub fn badge(count: usize) {
    let count = count.min(u32::MAX as usize) as u32;
    let badge_state = Some((count, i18n::lang()));
    if BADGE.with(|badge| badge.replace(badge_state)) == badge_state {
        return;
    }
    WINDOW.with(|slot| {
        if let Some(window) = slot.borrow().as_ref() {
            let text = if count == 0 {
                String::new()
            } else {
                messages::desktop_native_inbox_badge(i64::from(count))
            };
            window.set_taskbar(rune::Taskbar::new().badge(count, text));
        }
    });
}

/// Where a `zack://` link points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Task(u32),
    InboxTask(u32),
    /// An Inbox card by its id (a request's notification): on top of the pile if it waits.
    /// An Inbox card by its item id (a notification), and the request it shows, if any: when
    /// the card left the pile, the request opens by its id as a link does.
    InboxCard(String, Option<String>),
    /// A request by its id (`zack://inbox/<id>`, the id of the web's `/inbox?r=<id>` that
    /// every `request.*` returns as `url`): its card on top and open, or how it ended.
    InboxRequest(String),
    Screen(Screen),
    Settings,
    Graph,
    Project(String),
    ProjectTab(String, crate::views::projects::Tab),
    Doc(String),
    /// A meeting by its id (`zack://meetings/<id>`): its page, if the person may see it.
    Meeting(String),
    Idea(u32),
    Asse { tab: Option<crate::views::asse::Tab>, asset: Option<String>, win: Option<String> },
    /// Heute with its routines (the web's `/?routinen=true`).
    Routines,
    Zeit(Option<crate::time::Tab>, Option<crate::time::ZeitLayout>, bool),
}

pub fn parse_idea_num(raw: &str) -> Option<u32> {
    let digits = raw
        .strip_prefix("I-")
        .or_else(|| raw.strip_prefix("i-"))
        .unwrap_or(raw);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|n| *n > 0)
}

fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

pub fn parse_link(url: &str) -> Option<Target> {
    let rest = url.strip_prefix("zack://")?.trim_end_matches('/');
    let (head, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let slug = |value: &str| {
        (!value.is_empty()
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
        .then(|| value.to_string())
    };
    match head {
        "task" => {
            let id = tail.trim_start_matches(['Z', 'z']).trim_start_matches('-');
            id.parse().ok().filter(|n| *n > 0).map(Target::Task)
        }
        "projekt" | "project" => {
            use crate::views::projects::Tab;
            match tail.split_once('/') {
                Some((project, "timeline")) => slug(project).map(|p| Target::ProjectTab(p, Tab::Timeline)),
                Some((project, "graph")) => slug(project).map(|p| Target::ProjectTab(p, Tab::Graph)),
                _ => slug(tail).map(Target::Project),
            }
        }
        "inbox" if is_uuid(tail) => Some(Target::InboxRequest(tail.to_ascii_lowercase())),
        "settings" | "einstellungen" if tail.is_empty() => Some(Target::Settings),
        "alle" if tail == "graph" => Some(Target::Graph),
        "wiki" if !tail.is_empty() => slug(tail).map(Target::Doc),
        "meetings" if !tail.is_empty() => slug(tail).map(Target::Meeting),
        "ideen" | "idea" if !tail.is_empty() => parse_idea_num(tail).map(Target::Idea),
        "heute" | "asse" if tail == "routinen" => Some(Target::Routines),
        "asse" => {
            if tail.is_empty() {
                Some(Target::Screen(Screen::Asse))
            } else if let Some((kind, id)) = tail.split_once('/') {
                match kind {
                    "ass" if !id.is_empty() => Some(Target::Asse { tab: None, asset: Some(id.into()), win: None }),
                    "erfolg" if !id.is_empty() => Some(Target::Asse { tab: Some(crate::views::asse::Tab::Erfolge), asset: None, win: Some(id.into()) }),
                    _ => None,
                }
            } else {
                crate::views::asse::Tab::from_key(tail).map(|tab| Target::Asse { tab: Some(tab), asset: None, win: None })
            }
        }
        "zeit" => {
            use crate::time::{Tab, ZeitLayout};
            let (tab, layout, settings) = match tail {
                "" | "meine-zeit" => (Some(Tab::MeineZeit), None, false),
                "tag" | "day" | "liste" => (Some(Tab::MeineZeit), Some(ZeitLayout::Liste), false),
                "woche" | "week" | "raster" => (Some(Tab::MeineZeit), Some(ZeitLayout::Raster), false),
                "kalender" | "calendar" => (Some(Tab::MeineZeit), Some(ZeitLayout::Kalender), false),
                "auswertung" | "report" => (Some(Tab::Auswertung), None, false),
                "team" => (Some(Tab::Team), None, false),
                "abrechnung" | "billing" => (Some(Tab::Abrechnung), None, false),
                "settings" | "einstellungen" => (Some(Tab::MeineZeit), None, true),
                _ => return None,
            };
            Some(Target::Zeit(tab, layout, settings))
        }
        _ => Screen::NAV.into_iter()
            .chain(Screen::MORE)
            .find(|screen| screen.key() == head || (head == "heute" && *screen == Screen::Today))
            .map(Target::Screen),
    }
}

impl Target {
    /// A notification without a link or task opens its own card.
    pub fn or_card(self, card: Option<&str>, request: Option<&str>) -> Self {
        match (self, card) {
            (Target::Screen(Screen::Inbox), Some(card)) if !card.is_empty() => {
                Target::InboxCard(card.into(), request.filter(|r| !r.is_empty()).map(str::to_string))
            }
            (target, _) => target,
        }
    }
}

pub fn notification_target(url: Option<&str>, task: Option<&str>) -> Target {
    url.and_then(parse_link)
        .or_else(|| task.and_then(|num| num.parse().ok()).filter(|num| *num > 0).map(Target::InboxTask))
        .unwrap_or(Target::Screen(Screen::Inbox))
}

fn key(spec: &str) -> Option<Shortcut> {
    spec.parse().ok()
}

fn item(title: &str, menu: &str, shortcut: &str, action: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    let item = MenuItem::new(title, action).menu(menu);
    match key(shortcut) {
        Some(shortcut) => item.key_equivalent(shortcut),
        None => item,
    }
}

/// The macOS menu bar: AppKit's own app menu (with Quit) stays, Rune adds Edit and Window,
/// and these items add Zack's commands. Windows with a drawn titlebar and Linux get none,
/// so every command here also has a key in the window.
pub fn menus(app: App<State>) -> App<State> {
    let mut app = app.standard_menus();
    #[cfg(target_os = "macos")]
    MENU_APP.with(|slot| *slot.borrow_mut() = Some(app.handle()));
    for item in menu_items(|screen| screen.area().is_none()) {
        app = app.menu_item(item);
    }
    app
}

#[cfg(target_os = "macos")]
thread_local! {
    static MENU_APP: RefCell<Option<rune::AppHandle<State>>> = const { RefCell::new(None) };
    static MENU_STATE: RefCell<Option<(i18n::Lang, Vec<Screen>)>> = const { RefCell::new(None) };
}

pub fn refresh_menus(state: &State) {
    if let Some(tray) = &state.tray {
        tray.refresh_language();
    }

    #[cfg(target_os = "macos")]
    {
        let visible = |screen: Screen| screen.area().is_none()
            || (state.model.data.is_some() && state.screen_visible(screen));
        let screens: Vec<_> = Screen::NAV.into_iter().chain(Screen::MORE)
            .filter(|screen| visible(*screen)).collect();
        let menu_state = Some((i18n::lang(), screens));
        let menu_changed = MENU_STATE.with(|previous| {
            let changed = *previous.borrow() != menu_state;
            if changed {
                previous.replace(menu_state);
            }
            changed
        });
        if menu_changed {
            MENU_APP.with(|slot| {
                if let Some(app) = slot.borrow().as_ref() {
                    let _ = app.set_menu(menu_items(visible));
                }
            });
        }
    }
}

fn menu_items(visible: impl Fn(Screen) -> bool) -> Vec<MenuItem<State>> {
    let mut items = vec![item(messages::desktop_native_new_task(), messages::desktop_native_file(), "mod+n", |s, tx| s.open_composer(tx))];
    // The timer is part of the time area; off, its menu item goes with it.
    if visible(Screen::Zeit) {
        items.push(item(messages::desktop_native_timer_toggle(), messages::desktop_native_file(), "shift+t", |s, tx| s.time_toggle_timer(tx)));
    }
    items.extend([
        item(messages::desktop_native_search(), messages::desktop_native_file(), "mod+k", |s, tx| s.open_palette(tx)),
        item(messages::desktop_native_open_browser(), messages::desktop_native_file(), "mod+shift+o", |s, tx| s.open_in_browser(tx)),
        MenuItem::separator().menu(messages::desktop_native_file()),
        item(messages::settings_sign_out(), messages::desktop_native_file(), "", |s, tx| s.sign_out(tx)),
    ]);
    for (index, screen) in Screen::NAV.into_iter().chain(Screen::MORE).enumerate() {
        if !visible(screen) { continue; }
        let shortcut = (index < 9).then(|| format!("mod+{}", index + 1));
        let entry = MenuItem::with_action(screen.label(), move |s: &mut State, tx: &mut Tx| {
            s.show(screen, tx)
        })
        .id(format!("go-{}", screen.key()))
        .menu(messages::desktop_native_go_to());
        items.push(match shortcut.as_deref().and_then(key) {
            Some(shortcut) => entry.key_equivalent(shortcut),
            None => entry,
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_labels_switch_language_with_the_same_action_ids() {
        for (language, open, quit) in [
            (i18n::Lang::En, "Open Zack", "Quit"),
            (i18n::Lang::De, "Zack öffnen", "Beenden"),
        ] {
            let items = Tray::menu(language);
            let [
                rune::TrayItem::Action { id: open_id, label: open_label, enabled: true },
                rune::TrayItem::Action { id: quit_id, label: quit_label, enabled: true },
            ] = items.as_slice() else {
                panic!("expected open and quit tray actions");
            };
            assert_eq!((open_id.as_str(), quit_id.as_str()), ("open", "quit"));
            assert_eq!((open_label.as_str(), quit_label.as_str()), (open, quit));
        }
    }

    #[test]
    fn notification_targets_open_admin_views_and_keep_the_inbox_default() {
        use crate::{api::Api, mock::Mock, views::projects::Tab};
        let mut state = State::new();
        let mut tx = Tx::default();
        state.model.data = None;
        state.go_to(notification_target(Some("zack://einstellungen"), None), &mut tx);
        assert_eq!(state.link.take(), Some(Target::Settings));
        let mut mock = Mock::new();
        state.model.data = mock.snapshot().ok();
        state.mock = Some(mock);
        for (target, screen) in [
            ("zack://agents", Screen::Agents),
            ("zack://projekte", Screen::Projects),
            ("zack://verlauf", Screen::Verlauf),
        ] {
            state.go_to(notification_target(Some(target), None), &mut tx);
            assert_eq!(state.model.screen, screen);
        }
        state.go_to(notification_target(Some("zack://einstellungen"), None), &mut tx);
        assert!(state.settings.is_some());
        state.go_to(notification_target(Some("zack://projekt/farnquadrat/timeline"), None), &mut tx);
        assert_eq!(state.model.screen, Screen::Project);
        assert_eq!(state.projects.tab, Tab::Timeline);
        state.go_to(notification_target(Some("zack://alle/graph"), None), &mut tx);
        assert!(state.graph_active());
        state.go_to(notification_target(None, Some("42")), &mut tx);
        assert_eq!(state.model.screen, Screen::Inbox);
        assert_eq!(state.panel.as_ref().map(|panel| panel.task.num), Some(42));
    }

    #[test]
    fn reads_task_screen_and_wiki_links() {
        assert_eq!(parse_link("zack://task/Z-12"), Some(Target::Task(12)));
        assert_eq!(parse_link("zack://task/12/"), Some(Target::Task(12)));
        assert_eq!(parse_link("zack://inbox"), Some(Target::Screen(Screen::Inbox)));
        assert_eq!(
            parse_link("zack://inbox/6B0C8F8E-3F2A-4A8E-9A39-2F3C1F0B7D21"),
            Some(Target::InboxRequest("6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21".into()))
        );
        // Not a request id: the Inbox itself, as any other screen ignores what follows it.
        assert_eq!(parse_link("zack://inbox/not-an-id"), Some(Target::Screen(Screen::Inbox)));
        assert_eq!(parse_link("zack://heute"), Some(Target::Screen(Screen::Today)));
        assert_eq!(parse_link("zack://agents"), Some(Target::Screen(Screen::Agents)));
        assert_eq!(parse_link("zack://projekte"), Some(Target::Screen(Screen::Projects)));
        assert_eq!(
            parse_link("zack://wiki/onboarding"),
            Some(Target::Doc("onboarding".into()))
        );
        assert_eq!(
            parse_link("zack://meetings/6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21"),
            Some(Target::Meeting("6b0c8f8e-3f2a-4a8e-9a39-2f3c1f0b7d21".into()))
        );
        assert_eq!(parse_link("zack://meetings/../etc"), None);
        assert_eq!(parse_link("zack://task/Z-0"), None);
        assert_eq!(parse_link("zack://wiki/../etc"), None);
        assert_eq!(parse_link("https://task/1"), None);
        assert_eq!(parse_link("zack://ideen"), Some(Target::Screen(Screen::Ideen)));
        assert_eq!(parse_link("zack://ideen/I-12"), Some(Target::Idea(12)));
        assert_eq!(parse_link("zack://ideen/12/"), Some(Target::Idea(12)));
        assert_eq!(parse_link("zack://idea/I-4"), Some(Target::Idea(4)));
        assert_eq!(parse_link("zack://ideen/I-0"), None);
        assert_eq!(parse_link("zack://ideen/i-7"), Some(Target::Idea(7)));
        for bad in ["-12", "I--12", "I-I-12", "II-12", "+12", "I-", "12abc", "I-99999999999"] {
            assert_eq!(parse_link(&format!("zack://ideen/{bad}")), None, "{bad}");
        }
    }
}

pub struct Tray {
    icon: rune::Tray,
    events: std::sync::mpsc::Receiver<rune::TrayEvent>,
    language: std::cell::Cell<i18n::Lang>,
}

impl Tray {
    pub fn new(waker: &rune::Waker) -> Option<Self> {
        if !cfg!(any(target_os = "linux", target_os = "windows")) {
            return None;
        }
        let icon = rune::TrayIcon::from_png_resized(crate::theme::ICON_PNG, 32).ok()?;
        let language = i18n::lang();
        let spec = rune::TraySpec::new(crate::APP_ID, "Zack", icon).menu(Self::menu(language));
        let (send, events) = std::sync::mpsc::channel();
        let wake = waker.clone();
        let icon = rune::Tray::new(spec, move |event| {
            if send.send(event).is_ok() {
                wake();
            }
        }).ok()?;
        Some(Self { icon, events, language: std::cell::Cell::new(language) })
    }

    fn menu(language: i18n::Lang) -> Vec<rune::TrayItem> {
        vec![
            rune::TrayItem::action("open", messages::desktop_native_open_zack_in(language)),
            rune::TrayItem::action("quit", messages::desktop_native_quit_in(language)),
        ]
    }

    fn refresh_language(&self) {
        let language = i18n::lang();
        if self.language.replace(language) != language {
            self.icon.set_menu(Self::menu(language));
        }
    }

    pub fn available(&self) -> bool {
        self.icon.host_shown() == Some(true)
    }

    pub fn next_event(&self) -> Option<rune::TrayEvent> {
        self.events.try_recv().ok()
    }
}

pub fn hide_to_tray() -> bool {
    WINDOW.with(|slot| {
        let handle = slot.borrow();
        let Some(window) = handle.as_ref() else { return false };
        window.hide();
        true
    })
}
