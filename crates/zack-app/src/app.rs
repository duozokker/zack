//! Window, fonts and wiring.
use crate::state::{State, capture};
use crate::sync::Login;
use crate::{keys, scenes, store, sync, views};
use rune::{App, AppHandle, AppSpec, Tx, Waker};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Inter for words, Geist Mono for keys. Bundled, so every machine renders the same.
static FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/GeistMono.ttf"),
];

#[derive(Debug, PartialEq)]
pub struct Args {
    pub mock: bool,
    pub url: Option<String>,
    pub token: Option<String>,
    pub profile: Option<PathBuf>,
    /// Print the unsent edits of this cache file and leave it as it is. No window, no server.
    pub unsent: Option<PathBuf>,
}
/// What the window opens with.
pub enum Start {
    /// The demo workspace, asked for by a flag. Always looks the same.
    Mock,
    /// Nothing is connected yet: the demo workspace, and it says so. With what went wrong, if anything did.
    Demo(Option<String>),
    Live(Box<Login>),
}
impl Args {
    /// Reads our own flags. Everything else belongs to Rune (`--scene`, `--snap`, …).
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut out = Self {
            mock: false,
            url: None,
            token: None,
            profile: None,
            unsent: None,
        };
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            let mut value = || {
                it.next()
                    .filter(|v| !v.starts_with("--"))
                    .ok_or(format!("{a} needs a value"))
            };
            match a.as_str() {
                "--mock" => out.mock = true,
                "--url" => out.url = Some(value()?),
                "--token" => out.token = Some(value()?),
                "--profile" => out.profile = Some(value()?.into()),
                "--unsent" => out.unsent = Some(value()?.into()),
                _ => {}
            }
        }
        Ok(out)
    }
    /// Flags win. Without any, the workspace `zack connect` saved on this device opens. `still` is
    /// set for scenes and snapshots, which must not depend on this device.
    pub fn start(
        self,
        still: bool,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Start, String> {
        if self.mock {
            return Ok(Start::Mock);
        }
        if let Some(p) = &self.profile {
            let login = Login::from_profile(p)?;
            if let Some(url) = self.url {
                let url = sync::canonical_origin(&url)?;
                if url != login.origin {
                    return Err(format!(
                        "--url {url} is not the server of this profile, {}. Leave out --url or choose another --profile.",
                        login.origin
                    ));
                }
            }
            return Ok(Start::Live(login.into()));
        }
        let Some(origin) = self.url else {
            if self.token.is_some() {
                return Err("--token needs --url".into());
            }
            if still {
                return Ok(Start::Mock);
            }
            return Ok(match discover(env) {
                Ok(Some(login)) => Start::Live(login.into()),
                Ok(None) => Start::Demo(None),
                Err(e) => Start::Demo(Some(e)),
            });
        };
        let origin = sync::canonical_origin(&origin)?;
        let token = self
            .token
            .or_else(|| env("ZACK_TOKEN")?.into_string().ok())
            .filter(|t| !t.is_empty());
        let token = token.ok_or("--url needs --profile, --token or ZACK_TOKEN")?;
        let login = Login {
            origin,
            token,
            key: None,
            profile: None,
        };
        Ok(Start::Live(login.into()))
    }
}

/// The profile `zack connect` saved here, looked up in the same places as the CLI.
fn discover(env: impl Fn(&str) -> Option<OsString>) -> Result<Option<Login>, String> {
    let dir = |k: &str, tail: &str| {
        env(k)
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(v).join(tail))
    };
    let homes = match dir("ZACK_HOME", "") {
        Some(home) => vec![home],
        None => [
            dir("XDG_CONFIG_HOME", "zack"),
            dir("HOME", ".config/zack"),
            dir("HOME", ".zack"),
        ]
        .into_iter()
        .flatten()
        .collect(),
    };
    for home in homes {
        if let Some(file) = saved(&home)? {
            return Login::from_profile(&file).map(Some);
        }
    }
    Ok(None)
}
/// The default profile below `home`, or the only one. The CLI writes `default-profile` and
/// `profiles/<id>/profile.json`; the flat `default` and `profiles/<id>.json` work too.
fn saved(home: &Path) -> Result<Option<PathBuf>, String> {
    let entries = std::fs::read_dir(home.join("profiles"));
    let mut found: BTreeMap<OsString, PathBuf> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let id = path.file_stem()?.to_owned();
            let file = if path.is_dir() {
                path.join("profile.json")
            } else {
                path
            };
            (file.is_file() && file.extension()? == "json").then_some((id, file))
        })
        .collect();
    for name in ["default-profile", "default"] {
        if let Ok(id) = std::fs::read_to_string(home.join(name))
            && let Some(file) = found.remove(OsStr::new(id.trim()))
        {
            return Ok(Some(file));
        }
    }
    match found.len() {
        0 | 1 => Ok(found.into_values().next()),
        n => Err(format!(
            "{n} saved workspaces, none is the default. Start with --profile <file>."
        )),
    }
}

fn data_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        env("APPDATA")?
    } else {
        env("XDG_DATA_HOME").or_else(|| Some(env("HOME")?.join(".local/share")))?
    };
    Some(base.join("zack-app"))
}
/// One replica per server, workspace, actor and connection, wherever the profile file is.
fn replica(login: &Login) -> Option<PathBuf> {
    Some(data_dir()?.join(login.identity().file_name()))
}

static WAKER: OnceLock<Waker> = OnceLock::new();

fn setup(_: &mut State, waker: Waker) {
    // The first poll arms timers and drains what the worker already has.
    waker();
    let _ = WAKER.set(waker);
}
/// Asks whether the desktop gave us the global shortcut.
static HANDLE: OnceLock<AppHandle<State>> = OnceLock::new();

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let refused = HANDLE
        .get()
        .is_some_and(|h| !h.take_shortcut_errors().is_empty());
    if refused {
        s.shortcut_taken();
    }
    s.poll(now, tx) || refused
}

pub fn spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some((960.0, 600.0)),
        scenes: scenes::SCENES,
        fonts: &FONTS,
        families: ("Inter", "Geist Mono"),
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("Zack", (1440.0, 900.0), State::mock, views::view)
    }
}

/// The queued writes of a cache file as JSON, for a person to read or keep.
fn export(file: &Path) -> Result<String, String> {
    let broken = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let edits: Vec<_> = store::unsent(file)
        .map_err(|e| broken(&e))?
        .into_iter()
        .map(|p| {
            serde_json::json!({"key": p.key, "op": p.op, "input": p.input, "base_rev": p.base_rev})
        })
        .collect();
    serde_json::to_string_pretty(&edits).map_err(|e| broken(&e))
}

pub fn run(args: Args) -> Result<(), String> {
    if let Some(file) = &args.unsent {
        // A closed pipe is an error like any other, not a panic.
        return writeln!(std::io::stdout(), "{}", export(file)?).map_err(|e| e.to_string());
    }
    // Snapshots and scripts must not depend on this machine's saved theme.
    let still = std::env::args()
        .any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--scene" | "--script"));
    let prefs = data_dir().filter(|_| !still).map(|d| d.join("theme"));
    let mut state = match args.start(still, |k| std::env::var_os(k))? {
        Start::Mock => State::mock(),
        Start::Demo(problem) => State::demo(problem),
        Start::Live(login) => {
            let path = replica(&login);
            let handle = sync::start(*login, path, || {
                if let Some(w) = WAKER.get() {
                    w();
                }
            })?;
            State::live(handle)
        }
    };
    if let Some(p) = prefs {
        state = state.with_prefs(p);
    }
    let app = App::new(spec())
        .with_state(state)
        .on_key_capture(keys::capture)
        .global_shortcut_named(
            capture::SHORTCUT,
            "quick-capture",
            "Quick capture",
            views::capture::show,
        );
    let _ = HANDLE.set(app.handle());
    app.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(s: &str) -> Args {
        Args::parse(s.split_whitespace().map(String::from)).unwrap()
    }
    /// A `$ZACK_HOME` of its own, removed at the end.
    struct Home(PathBuf);
    impl Home {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("zack-app-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        /// A profile the way `zack connect` writes it. Nothing listens at its origin.
        fn profile(&self, path: &str, token: &str, key: &str) {
            self.profile_as(path, token, key, "http://127.0.0.1:1", [1, 2, 3]);
        }
        /// `ids` are workspace, actor and connection.
        fn profile_as(&self, path: &str, token: &str, key: &str, origin: &str, ids: [u128; 3]) {
            let [workspace, actor, connection] = ids.map(uuid::Uuid::from_u128);
            let v = serde_json::json!({"origin": origin, "access_token": token,
                "workspace_id": workspace, "actor_id": actor, "connection_id": connection,
                "proof_private_key_b64": key});
            self.write(path, &v.to_string());
        }
        fn start(&self, flags: &str) -> Start {
            let home = self.0.clone().into_os_string();
            args(flags)
                .start(false, |k| (k == "ZACK_HOME").then(|| home.clone()))
                .unwrap()
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn live(start: Start) -> Login {
        match start {
            Start::Live(l) => *l,
            Start::Mock => panic!("mock"),
            Start::Demo(e) => panic!("demo: {e:?}"),
        }
    }
    /// 32 bytes of 7.
    const KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

    #[test]
    fn a_bare_launch_opens_the_saved_workspace() {
        let home = Home::new();
        home.profile("profiles/one-00000001/profile.json", "first", KEY);
        // The only profile needs no default.
        assert_eq!(live(home.start("")).token, "first");
        home.profile("profiles/two-00000002/profile.json", "second", KEY);
        assert!(matches!(home.start(""), Start::Demo(Some(e)) if e.contains("--profile")));
        home.write("default-profile", "two-00000002");
        let login = live(home.start(""));
        assert_eq!(
            (login.token.as_str(), login.key.is_some()),
            ("second", true)
        );
        let s = State::live(sync::start(login, None, || {}).unwrap());
        assert!(s.live.is_some() && s.bound && !s.demo);
    }
    #[test]
    fn flat_profiles_work_and_no_installation_key_means_unbound() {
        let home = Home::new();
        home.profile("profiles/work.json", "flat", "");
        home.profile("profiles/other.json", "other", KEY);
        home.write("default", "work\n");
        let login = live(home.start(""));
        assert_eq!(login.token, "flat");
        let s = State::live(sync::start(login, None, || {}).unwrap());
        assert!(s.live.is_some() && !s.bound);
    }
    #[test]
    fn without_a_profile_the_demo_says_so() {
        let home = Home::new();
        // Zack v1 kept its files in the same folder.
        home.write("config.json", "{}");
        assert!(matches!(home.start(""), Start::Demo(None)));
        assert!(State::demo(None).demo);
        home.write("profiles/bad.json", "{");
        assert!(matches!(home.start(""), Start::Demo(Some(e)) if e.contains("bad.json")));
    }
    #[test]
    fn mock_and_scenes_never_look_at_this_device() {
        let home = Home::new();
        home.profile("profiles/work.json", "t", KEY);
        assert!(matches!(home.start("--mock"), Start::Mock));
        assert!(matches!(
            home.start("--mock --url https://z.example"),
            Start::Mock
        ));
        let env = |_: &str| -> Option<OsString> { panic!("read the environment") };
        let scene = args("--settle --scene inbox-dark").start(true, env);
        assert!(matches!(scene, Ok(Start::Mock)));
        assert!(!State::mock().demo);
    }
    #[test]
    fn a_replica_belongs_to_an_identity_not_to_a_file_name() {
        const FILE: &str = "profiles/work.json";
        let origin = "https://z.example";
        let open = |origin: &str, ids| {
            let home = Home::new();
            home.profile_as(FILE, "t", KEY, origin, ids);
            replica(&live(home.start(""))).unwrap()
        };
        let mine = open(origin, [1, 2, 3]);
        // Another spelling of the same server in another home is still the same login.
        assert_eq!(mine, open("https://Z.example:443/", [1, 2, 3]));
        let mut files = vec![
            mine,
            open(origin, [9, 2, 3]),
            open(origin, [1, 9, 3]),
            open(origin, [1, 2, 9]),
            // One lossy name before: every character but letters and digits became a dash.
            open("https://z-example", [1, 2, 3]),
        ];
        for token in ["one", "two"] {
            let start = args(&format!("--url {origin} --token {token}")).start(false, |_| None);
            files.push(replica(&live(start.unwrap())).unwrap());
        }
        files.sort();
        files.dedup();
        assert_eq!(files.len(), 7);

        let home = Home::new();
        home.write(
            FILE,
            r#"{"origin": "https://z.example", "access_token": "t"}"#,
        );
        assert!(matches!(home.start(""), Start::Demo(Some(e)) if e.contains("no workspace_id")));
    }
    #[test]
    fn a_profile_keeps_its_server_and_cleartext_stays_on_this_machine() {
        let none = |_: &str| None;
        let home = Home::new();
        home.profile("work.json", "t", KEY);
        home.profile_as("remote.json", "t", KEY, "http://example.com", [1, 2, 3]);
        let start = |file: &str, more: &str| {
            let file = home.0.join(file);
            args(&format!("--profile {} {more}", file.display())).start(false, none)
        };
        for same in ["", "--url http://127.0.0.1:1", "--url http://127.0.0.1:1/"] {
            assert_eq!(
                live(start("work.json", same).unwrap()).origin,
                "http://127.0.0.1:1"
            );
        }
        for other in [
            "https://z.example",
            "http://127.0.0.1:2",
            "http://localhost:1",
        ] {
            let e = start("work.json", &format!("--url {other}")).err().unwrap();
            assert!(e.contains("not the server of this profile"), "{e}");
        }
        let cleartext = "--url http://example.com";
        for refused in [
            start("work.json", cleartext),
            start("remote.json", ""),
            start("remote.json", cleartext),
            args(&format!("{cleartext} --token t")).start(false, none),
        ] {
            assert!(refused.err().unwrap().contains("Use https"));
        }
    }
    #[test]
    fn the_edits_of_a_cache_file_can_be_exported() {
        let home = Home::new();
        let file = home.0.join("old cache.sqlite3");
        let write = store::Pending {
            key: "k".into(),
            op: "issue.update".into(),
            input: serde_json::json!({"id": "i1", "patch": {"title": "Kept"}}),
            base_rev: "4".into(),
        };
        store::Store::open(Some(&file))
            .unwrap()
            .push(&write)
            .unwrap();
        let flags = ["--unsent".into(), file.display().to_string()];
        let asked = Args::parse(flags).unwrap().unsent.unwrap();
        let text = export(&asked).unwrap();
        let edits: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (&edits[0]["op"], &edits[0]["input"]),
            (&"issue.update".into(), &write.input)
        );
        // A wrong name is an error, not a new empty file.
        let missing = home.0.join("missing.sqlite3");
        assert!(export(&missing).is_err() && !missing.exists());
    }
    #[test]
    fn a_url_needs_a_login() {
        let none = |_: &str| None;
        let l = live(
            args("--url https://z.example --token abc")
                .start(false, none)
                .unwrap(),
        );
        assert!(l.origin == "https://z.example" && l.key.is_none());
        assert!(args("--url https://z.example").start(false, none).is_err());
        assert!(args("--token abc").start(false, none).is_err());
        assert!(Args::parse(["--url".into(), "--mock".into()]).is_err());
    }
}
