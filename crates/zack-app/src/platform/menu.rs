//! Commands of the menu bar. macOS shows them and handles their keys. Windows and Linux have no menu
//! bar over a drawn frame, so there [`keys`] answers the same keys in the window.
use super::{update, window};
use crate::state::{Act, Overlay, Screen, State};
use rune::{App, KeyEvent, MenuItem, Tx};
use zack_i18n::worded;

type Run = fn(&mut State, &mut Tx);
struct Command {
    menu: &'static str,
    title: &'static str,
    /// Letter, digit or sign pressed with ⌘ or Ctrl, with a leading `+` for Shift.
    key: &'static str,
    run: Run,
}
const APP: &str = "";
const LINE: Command = item("", "", "", |_, _| {});

const fn item(menu: &'static str, title: &'static str, key: &'static str, run: Run) -> Command {
    Command {
        menu,
        title,
        key,
        run,
    }
}
const fn line(menu: &'static str) -> Command {
    Command { menu, ..LINE }
}

/// AppKit adds the rest: About, Hide and Quit, the whole Edit and Window menus, full screen in View.
static COMMANDS: &[Command] = &[
    item(APP, "Check for Updates…", "", |s, tx| {
        update::check(s, tx)
    }),
    item(APP, "Settings…", ",", |s, tx| {
        act(s, tx, Act::Go(Screen::Settings))
    }),
    item(APP, "Notification Settings…", "", |s, tx| {
        if rune_notify::open_settings().is_err() {
            let text = "Open the notification settings of your system";
            s.say(text, crate::state::ToastAct::None);
            s.arm(tx);
        }
    }),
    item("File", "New Issue", "n", |s, tx| {
        act(s, tx, Act::New(String::new()))
    }),
    item("File", "New Project", "+n", |s, tx| {
        act(s, tx, Act::NewProject)
    }),
    line("File"),
    item("File", "Use Another Server…", "", |s, tx| {
        act(s, tx, Act::Connect)
    }),
    item("View", "Search or Run…", "k", |s, tx| {
        let open = matches!(s.ov, Some(Overlay::Palette { .. }));
        act(
            s,
            tx,
            if open {
                Act::CloseOverlay
            } else {
                Act::Palette
            },
        );
    }),
    // `[` does the same. ⌘B is bold.
    item("View", "Collapse or Expand Sidebar", "", |s, tx| {
        act(s, tx, Act::Mini)
    }),
    item("View", "Theme…", "", |s, tx| act(s, tx, Act::ThemePicker)),
    line("View"),
    item("View", "Actual Size", "0", |s, tx| window::zoom(s, 0, tx)),
    item("View", "Zoom In", "=", |s, tx| window::zoom(s, 1, tx)),
    item("View", "Zoom Out", "-", |s, tx| window::zoom(s, -1, tx)),
    line("View"),
    item("Go", "Inbox", "1", |s, tx| {
        act(s, tx, Act::Go(Screen::Inbox))
    }),
    item("Go", "Today", "", |s, tx| {
        act(s, tx, Act::Go(Screen::Today))
    }),
    item("Go", "My Issues", "2", |s, tx| {
        act(s, tx, Act::Go(Screen::My))
    }),
    item("Go", "All Issues", "3", |s, tx| {
        act(s, tx, Act::Go(Screen::Issues))
    }),
    item("Go", "Projects", "4", |s, tx| {
        act(s, tx, Act::Go(Screen::Projects))
    }),
    item("Go", "Views", "5", |s, tx| {
        act(s, tx, Act::Go(Screen::Views))
    }),
    item("Go", "Wiki & Memory", "6", |s, tx| {
        act(s, tx, Act::Go(Screen::Wiki))
    }),
    item("Go", "Access", "8", |s, tx| {
        act(s, tx, Act::Go(Screen::Access))
    }),
    item("Go", "Time", "9", |s, tx| act(s, tx, Act::Go(Screen::Time))),
    item("Go", "Agents & Vault", "7", |s, tx| {
        act(s, tx, Act::Go(Screen::Agents))
    }),
    // Every digit has a place already. This one has G and a letter, like all of them.
    line("Go"),
    item("Go", "Customers", "", |s, tx| {
        act(s, tx, Act::Go(Screen::Customers))
    }),
    item("Help", "Keyboard Shortcuts", "/", |s, tx| {
        act(s, tx, Act::Shortcuts)
    }),
    item("Help", "Report a Bug or Give Feedback", "", |s, tx| {
        act(s, tx, crate::state::feedback::Do::Open.into())
    }),
    item("Help", "Zack on GitHub", "", |s, tx| {
        act(
            s,
            tx,
            Act::OpenUrl("https://github.com/duozokker/zack".into()),
        )
    }),
];

/// Commands never animate. The next frame shows the result.
pub(super) fn act(s: &mut State, tx: &mut Tx, a: Act) {
    // The first screen has no workspace to do anything in.
    let anywhere = matches!(a, Act::Connect | Act::ThemePicker | Act::OpenUrl(_));
    if s.welcome.is_some() && !anywhere {
        s.say(t!("menu.sign_in_first"), crate::state::ToastAct::None);
        return s.arm(tx);
    }
    s.pointer = false;
    tx.instant();
    s.run(a, tx);
}
fn split(key: &str) -> (bool, &str) {
    match key.strip_prefix('+') {
        Some(k) => (true, k),
        None => (false, key),
    }
}

pub(super) fn add(app: App<State>) -> App<State> {
    // Rune asks again each time it shows one, so its words follow the language too.
    rune::set_labels(|l| Some(worded(&rune::labels::english(l)).into_owned()));
    COMMANDS.iter().fold(app.standard_menus(), |app, c| {
        let mut i = if c.title.is_empty() {
            MenuItem::separator()
        } else {
            MenuItem::new(worded(c.title), c.run)
        };
        if c.menu != APP {
            i = i.menu(c.menu);
        }
        if !c.key.is_empty() {
            let (shift, key) = split(c.key);
            let spec = format!("mod+{}{key}", if shift { "shift+" } else { "" });
            match spec.parse() {
                Ok(k) => i = i.key_equivalent(k),
                Err(e) => tracing::warn!("{spec}: {e}"),
            }
        }
        app.menu_item(i)
    })
}

/// The keys of the menu bar where there is none. True if one was used.
pub fn keys(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    // A second key for "New Issue", as a browser opens a tab. A menu shows only one.
    if e.is_command('t') && !e.mods.shift {
        act(s, tx, Act::New(String::new()));
        return true;
    }
    if cfg!(target_os = "macos") {
        return false;
    }
    let hit = COMMANDS.iter().find(|c| {
        let (shift, key) = split(c.key);
        let Some(k) = key.chars().next() else {
            return false;
        };
        // On most keyboards + needs Shift, on some it is a key of its own.
        let plus = k == '=' && e.is_command('+');
        plus || (e.is_command(k) && (e.mods.shift == shift || !k.is_ascii_alphanumeric()))
    });
    if let Some(c) = hit {
        (c.run)(s, tx);
    }
    hit.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Key, Mods};

    fn press(s: &mut State, key: char, shift: bool) -> bool {
        let mods = Mods {
            cmd: true,
            shift,
            ..Mods::default()
        };
        keys(
            s,
            &KeyEvent {
                key: Key::Command(key),
                mods,
            },
            &mut Tx::default(),
        )
    }

    #[test]
    fn every_key_is_valid_and_used_once() {
        let mut seen = std::collections::HashSet::new();
        for c in COMMANDS.iter().filter(|c| !c.key.is_empty()) {
            assert!(seen.insert(c.key), "{} twice", c.key);
            let (shift, key) = split(c.key);
            let spec = format!("mod+{}{key}", if shift { "shift+" } else { "" });
            assert!(spec.parse::<rune::Shortcut>().is_ok(), "{spec}");
        }
    }
    /// The menu bar takes its keys before any field does.
    #[test]
    fn no_command_takes_a_key_of_writing() {
        for c in COMMANDS {
            let (_, key) = split(c.key);
            // Bold, italic, underline, code, strike, undo, redo, duplicate, and the clipboard.
            let writes = !key.is_empty() && "biuesxzydacv".contains(key);
            assert!(!writes, "{}", c.title);
        }
    }
    #[test]
    fn t_makes_an_issue_as_a_browser_makes_a_tab() {
        let mut s = State::mock();
        assert!(press(&mut s, 't', false) && matches!(s.ov, Some(Overlay::NewIssue)));
    }
    #[test]
    #[cfg(not(target_os = "macos"))]
    fn without_a_menu_bar_the_keys_work_in_the_window() {
        let mut s = State::mock();
        assert!(press(&mut s, '3', false) && s.screen == Screen::Issues);
        assert!(press(&mut s, 'k', false) && matches!(s.ov, Some(Overlay::Palette { .. })));
        assert!(press(&mut s, 'k', false) && s.ov.is_none());
        assert!(press(&mut s, 'n', false) && matches!(s.ov, Some(Overlay::NewIssue)));
        assert!(press(&mut s, 'n', true) && matches!(s.ov, Some(Overlay::NewProject)));
        for (key, shift, zoom) in [
            ('=', false, 1.1),
            ('+', true, 1.25),
            ('-', false, 1.1),
            ('0', false, 1.0),
        ] {
            assert!(press(&mut s, key, shift));
            assert_eq!(s.shell.zoom(), zoom, "{key}");
        }
        assert!(!press(&mut s, 'j', false));
    }
    #[test]
    fn go_menu_opens_today() {
        let mut s = State::mock();
        let today = COMMANDS
            .iter()
            .find(|c| c.menu == "Go" && c.title == "Today")
            .unwrap();
        (today.run)(&mut s, &mut Tx::default());
        assert_eq!(s.screen, Screen::Today);
    }
    #[test]
    fn the_first_screen_opens_nothing_of_a_workspace() {
        for c in COMMANDS.iter().filter(|c| matches!(c.menu, "File" | "Go")) {
            let (mut s, mut tx) = (State::welcome(None, None), Tx::default());
            (c.run)(&mut s, &mut tx);
            assert!(s.welcome.is_some() && !s.holding(), "{}", c.title);
            assert!(matches!(s.ov, None | Some(Overlay::Connect)), "{}", c.title);
            assert_eq!(s.screen, Screen::Inbox, "{}", c.title);
        }
    }
}
