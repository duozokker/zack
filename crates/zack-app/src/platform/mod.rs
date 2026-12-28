//! What makes Zack an app of the desktop it runs on: the window frame, the menu bar, notifications,
//! `zack://` links, the remembered window, updates and context menus.
//!
//! Views and state know as little of this as possible. [`Shell`] is the one field they carry.
mod alone;
mod bench;
pub mod context;
mod desk;
pub mod frame;
mod install;
pub mod leave;
pub mod links;
pub mod menu;
pub mod notify;
mod owned;
pub mod update;
pub mod window;

use crate::state::State;
use rune::{App, ChromeInsets, Tx, WindowHandle};
use std::path::PathBuf;

/// Bundle id, taskbar identity and desktop entry. The id v1 shipped with, so the system treats an
/// installed v2 as the same app.
pub use zack_proto::place::APP_ID;
pub const NAME: &str = "Zack";
pub const SCHEME: &str = "zack";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Everything the desktop side remembers between two frames.
#[derive(Default)]
pub struct Shell {
    /// Insets of another platform, for snapshots and tests. See [`frame::pretend`].
    pub pretend: Option<ChromeInsets>,
    pub notes: notify::Notes,
    pub rehearsal: notify::Rehearsal,
    pub update: update::Update,
    /// The context menu Rune asks us to draw where the system has none.
    pub menu: Option<context::Open>,
    pub(crate) window: Option<WindowHandle>,
    /// The window has the keyboard, so the person is looking at it.
    pub focused: bool,
    /// A link that arrived before the workspace did.
    pub(crate) link: Option<links::Link>,
    pub(crate) leave: leave::Leave,
    /// Light or dark, as the system last heard it.
    scheme: Option<rune::ColorScheme>,
    zoom: window::Zoom,
    place: window::Place,
}

impl Shell {
    pub fn zoom(&self) -> f32 {
        self.zoom.factor()
    }
}

/// Runs in every process first, before flags are read, and before there is a second thread. An installer
/// or updater step ends it here.
pub fn boot() {
    leave::boot();
    // Whatever this process starts must not take them for its own: a second Zack would end at once.
    // SAFETY: the first thing `main` does, no other thread runs yet.
    unsafe { rune::handoff::Handoff::new().init_scrubbing() };
    update::boot();
    rune::set_app_id(APP_ID);
    rune::url_schemes([SCHEME]);
}

/// `zack-app --listener <rest>` is what Windows starts at login: `zack.exe <rest>` from the folder of
/// this program, without the black window it would open by itself. It waits for nothing.
#[cfg(windows)]
pub fn listener() -> Option<std::process::ExitCode> {
    use std::process::{ExitCode, Stdio};
    let mut args = std::env::args_os().skip(1);
    if args.next()? != "--listener" {
        return None;
    }
    let started = std::env::current_exe().and_then(|exe| {
        crate::signin::behind(exe.with_file_name("zack.exe"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    });
    Some(ExitCode::from(u8::from(started.is_err())))
}

/// Flags for pictures and tests must not depend on this device, nor leave anything on it.
pub fn still() -> bool {
    rune::is_headless()
        || std::env::args()
            .any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--scene" | "--script"))
}

/// True if this process may open a window. `what` names its workspace. A second launch for the same
/// one hands its link to the first. The sample of `--mock` has none and always gets a window.
/// An error says why not, and the person has seen it.
pub fn claim(what: Option<&str>, dir: Option<&std::path::Path>) -> Result<bool, String> {
    if still() {
        return Ok(true);
    }
    let first = leave::enter(dir).and_then(|here| match what {
        Some(w) if here => alone::claim(w, dir),
        _ => Ok(here),
    });
    let first = first.inspect_err(|e| {
        rune_update::dialog::alert(rune_update::dialog::Kind::Error, NAME, e);
    })?;
    if !first {
        return Ok(false);
    }
    notify::register();
    Ok(true)
}

/// Adds the desktop to the app. `dir` is where the window is remembered.
pub fn attach(app: App<State>, dir: Option<PathBuf>) -> App<State> {
    let mut app = menu::add(app.titlebar(frame::titlebar()))
        .on_open_url(links::opened)
        .on_popup_menu(context::fallback);
    if still() {
        return app;
    }
    let place = window::Place::load(dir.clone());
    if let Some(p) = place.placement() {
        app = app.window_placement(p);
    }
    if cfg!(target_os = "macos") {
        // The red button hides the window. The Dock icon brings it back.
        app = app.keep_running().on_close_request(leave::hide);
    }
    #[cfg(target_os = "linux")]
    std::thread::spawn(install::refresh);
    #[cfg(windows)]
    std::thread::spawn(install::tidy);
    let handle = app.handle();
    notify::on_click(handle.clone());
    alone::listen(&handle);
    leave::on_signal(handle.clone());
    let here = leave::entered();
    let shell = handle.clone();
    app.on_window(move |w| {
        let w = w.clone();
        #[cfg(windows)]
        if let Some((at, size)) = w.placement().and_then(|p| place.fit(&p)) {
            w.resize_instant(size);
            w.set_position(at);
        }
        let (place, updates, here) = (place.clone(), shell.clone(), here.clone());
        shell.update(move |s: &mut State, _: &mut Tx| {
            s.shell.leave = here;
            s.shell.zoom = place.zoom();
            s.shell.place = place;
            s.shell.window = Some(w);
            s.shell.update.start(updates);
        });
    })
    .on_ready(|_| rune::handoff::signal_ready())
    .on_focus(|s, focused, _| focus(s, focused))
    .on_placement(window::moved)
    .on_quit_request_with_reason(leave::quit)
    .on_quit(|s, _| {
        // Whoever did not ask first, such as a relaunch.
        let _ = leave::save(s);
        window::save(s);
        s.shell.update.quitting();
        alone::done();
    })
}

fn focus(s: &mut State, focused: bool) {
    s.shell.focused = focused;
    s.shell.update.focused(focused);
}

/// Runs after every poll of the state, also while the window is hidden.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    // macOS says nothing about the focus of a window the red button hides. Without this question
    // Zack would believe somebody is looking and keep every notification to itself.
    let asks = cfg!(target_os = "macos") && s.shell.window.is_some();
    if asks && s.shell.focused && !rune_notify::app_focused() {
        focus(s, false);
    }
    window::poll(s, now);
    frame::dress(s, tx);
    let linked = links::poll(s, tx);
    let updated = update::poll(s, tx);
    let asked = notify::rehearse(s, now, tx);
    notify::poll(s);
    let ended = leave::poll(s);
    linked | updated | asked | ended
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The message boxes come from a library Windows only gives to a program that names it here.
    /// Without this it does not start at all, the installer included.
    #[test]
    fn the_windows_manifest_names_what_the_message_boxes_need() {
        let manifest = include_str!("../../assets/zack-app.manifest");
        assert!(manifest.contains("Microsoft.Windows.Common-Controls\" version=\"6."));
    }

    #[test]
    fn the_desktop_side_outlives_the_workspace_on_screen() {
        let mut s = State::mock();
        s.shell.focused = true;
        let offer = update::Offer::Restart("9.9.9".into());
        s.shell.update.pretend(offer.clone());
        s.lock("Somebody else signed in".into());
        assert!(s.shell.focused && s.shell.update.offer() == Some(&offer));
        // Nothing listens there, so the workspace never arrives.
        let login = crate::sync::Login {
            origin: "http://127.0.0.1:1".into(),
            token: "t".into(),
            key: None,
            profile: None,
        };
        s.signed_in(|| crate::sync::start(login, None, || {}), &[], None);
        assert!(s.live.is_some());
        assert!(s.shell.focused && s.shell.update.offer() == Some(&offer));
        for act in [crate::state::Act::Sample, crate::state::Act::ResetDemo] {
            s.apply(act);
            assert!(s.shell.focused && s.shell.update.offer() == Some(&offer));
        }
    }
}
