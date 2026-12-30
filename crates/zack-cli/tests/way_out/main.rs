//! What `zack disconnect` leaves behind: the person's files as if Zack had never been there. It
//! takes away only what Zack put there, and says what it could not take away.
#![allow(clippy::disallowed_methods)]
// Both run `install.sh`. Windows has a setup program and `install.ps1`, which have their own tests.
#[cfg(unix)]
mod home;
#[cfg(unix)]
mod install;
#[cfg(unix)]
#[path = "../common/script.rs"]
mod script;
#[allow(dead_code)]
#[cfg_attr(unix, path = "../common/unix.rs")]
#[cfg_attr(windows, path = "../common/windows.rs")]
mod system;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use system::{EXE, chmod, mode, symlink};
use zack_cli::{
    adapters::{self, Homes, Launch, Outcome},
    dir::Dir,
    document,
    door::{Edit, Form, Rules, Spot, edit_file, put},
    jsonc, legacy, os,
    profile::{Profile, Store},
    proof::ProofKey,
    receipt::{Receipt, What},
};
use zack_proto::{Id, Seq};

const PROFILE: &str = "test-0a1b2c3d";
const CODEX: &str = ".codex/config.toml";
const HERMES: &str = ".hermes/config.yaml";
const CURSOR: &str = ".cursor/mcp.json";
const OPENCODE: &str = ".config/opencode/opencode.json";

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("zo{:08x}", rand::random::<u32>()));
        system::private_folder(&path);
        Self(path)
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.at(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap()
    }
    fn root(&self) -> PathBuf {
        self.at("zack")
    }
    fn store(&self) -> Store {
        Store::open(self.root()).unwrap()
    }
    fn homes(&self) -> Homes {
        Homes::at(&self.0)
    }
    /// The part of `zack connect` that touches files. Every client has to be connected.
    fn connect(&self, old: bool) {
        let (homes, store) = (self.homes(), self.store());
        let mut launch = Launch::new(Path::new(EXE), PROFILE).unwrap();
        if old {
            // As versions with two sets of tools wrote it.
            launch.args.insert(1, "--code".into());
        }
        let receipt = Receipt::of(&store).unwrap();
        let reports = adapters::install_clients(&homes, &receipt, &launch);
        assert!(reports.iter().all(|r| r.ok()), "{reports:?}");
        legacy::clean(&homes, &receipt);
        adapters::install_skills(&homes, &receipt);
    }
    /// The whole command. Without a sign-in it asks no server.
    fn disconnect(&self) -> (bool, String) {
        let output = self.zack(&["disconnect"]);
        let text = [output.stdout, output.stderr].concat();
        let text = String::from_utf8(text).unwrap();
        (output.status.success(), slashes(&text))
    }
    fn zack(&self, args: &[&str]) -> Output {
        // Without this one Windows has no network.
        let system = std::env::var_os("SYSTEMROOT").map(|root| ("SYSTEMROOT", root));
        Command::new(env!("CARGO_BIN_EXE_zack"))
            .args(args)
            .env_clear()
            .env("ZACK_CREDENTIAL_STORE", "file")
            .envs(system)
            .env("ZACK_TEST_HOME", &self.0)
            .env("ZACK_HOME", self.root())
            .output()
            .unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
/// Saves a sign-in as `zack connect` would.
fn sign_in(store: &Store, origin: &str) {
    let key = ProofKey::generate();
    let now: zack_proto::Time = std::time::SystemTime::now().into();
    let profile = Profile {
        profile_id: PROFILE.into(),
        origin: origin.into(),
        label: "test".into(),
        workspace_id: Id::from_u128(1),
        actor_id: Id::from_u128(2),
        connection_id: Id::from_u128(3),
        access_token: "at".into(),
        refresh_token: "rt".into(),
        token_expires_at: now + chrono::Duration::hours(2),
        proof_private_key_b64: key.private_b64(),
        proof_public_key_b64: key.public_b64(),
        replica_seq: Seq::ZERO,
        briefing_seq: Seq::ZERO,
        signal_seq: Seq::ZERO,
        credential_store: Some(zack_credentials::Storage::File),
        refresh_unknown_since: None,
    };
    store.save(&profile).unwrap();
}
/// Every path with the strokes that the tests write, also one inside of JSON.
fn slashes(text: &str) -> String {
    match cfg!(windows) {
        true => text.replace("\\\\", "/").replace('\\', "/"),
        false => text.into(),
    }
}

#[test]
fn what_the_person_added_behind_the_entry_stays_whole() {
    let home = Home::new();
    // Neither file ends with a line break.
    let codex = home.write(CODEX, "model = \"o3\"");
    let hermes = home.write(HERMES, "name: bot");
    home.connect(false);
    home.connect(false);
    let table = "[profiles.test]\nmodel = \"o4\"\n";
    fs::write(&codex, home.read(CODEX) + table).unwrap();
    fs::write(&hermes, home.read(HERMES) + "language: en\n").unwrap();
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert_eq!(home.read(CODEX), format!("model = \"o3\"\n\n{table}"));
    assert_eq!(home.read(HERMES), "name: bot\nlanguage: en\n");
    // The copies from before stay, because these files are not as they were.
    let copies = home.root().join("config-backup");
    let line = format!(
        "Copies of your files from before Zack stay in {}",
        copies.display()
    );
    assert!(said.contains(&slashes(&line)), "{said}");
    let copy = |name: &str| fs::read_to_string(copies.join(name)).unwrap();
    assert_eq!(copy("config.toml"), "model = \"o3\"");
    assert_eq!(copy("config.yaml"), "name: bot");
    assert_eq!(
        (mode(&copies), mode(&copies.join("config.toml"))),
        (0o700, 0o600)
    );
}

#[test]
fn backups_of_somebody_else_are_not_read_replaced_or_removed() {
    let home = Home::new();
    let notes = [
        home.write(".claude/CLAUDE.md.zack.bak", "my notes"),
        home.write(".cursor/mcp.json.zack.bak", "my notes too"),
    ];
    home.write(CURSOR, "{\"theme\":1}");
    home.connect(false);
    let beside = |dir: &str| fs::read_dir(home.at(dir)).unwrap().count();
    assert_eq!(beside(".cursor"), 2, "Zack puts nothing next to the file");
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert_eq!(fs::read_to_string(&notes[0]).unwrap(), "my notes");
    assert_eq!(fs::read_to_string(&notes[1]).unwrap(), "my notes too");
    assert_eq!(home.read(CURSOR), "{\"theme\":1}");
    assert!(!home.root().exists(), "the copy went with the way back");
}

/// The person wrote into the copy, and it happens to be what the file is now.
#[test]
fn an_edited_copy_stays() {
    let home = Home::new();
    home.write(CURSOR, "{}");
    home.connect(false);
    let mut now = document::json(&home.read(CURSOR)).unwrap();
    now["theme"] = json!("custom");
    home.write(CURSOR, now.to_string());
    let copy = home.write("zack/config-backup/mcp.json", r#"{"theme":"custom"}"#);
    chmod(&copy, 0o600);
    let (gone, said) = home.disconnect();
    assert!(gone && said.contains("mcp.json of "), "{said}");
    assert_eq!(home.read(CURSOR), r#"{"theme":"custom"}"#);
    assert!(copy.exists());
}

/// The questions of Claude Code come from a hook in here.
const SETTINGS: &str = ".claude/settings.json";
/// Every file of a client that Zack writes into.
const CLIENTS: [&str; 10] = [
    ".claude.json",
    SETTINGS,
    CODEX,
    CURSOR,
    ".gemini/antigravity/mcp_config.json",
    ".gemini/config/mcp_config.json",
    ".gemini/settings.json",
    OPENCODE,
    ".config/opencode/opencode.jsonc",
    HERMES,
];
/// What a person has in such a file.
fn sample(file: &str) -> &'static str {
    match file {
        CODEX => "model = \"o3\"\n",
        HERMES => "name: bot\n",
        _ => "{\"theme\": 1}\n",
    }
}
/// The way from a file in the home to one in its folder `dot`, as people link their dotfiles.
fn way(file: &str, to: &str) -> PathBuf {
    Path::new(&"../".repeat(file.matches('/').count())).join(to)
}
/// Keeps the file in another folder from now on. Every second one behind two links.
fn move_behind_link(home: &Home, n: usize, file: &str) -> (PathBuf, PathBuf) {
    let to = home.at(&format!("dot/{n}"));
    fs::create_dir_all(home.at("dot")).unwrap();
    fs::rename(home.at(file), &to).unwrap();
    let mut target = way(file, &format!("dot/{n}"));
    if n % 2 == 1 {
        symlink(n.to_string(), home.at(&format!("dot/to-{n}"))).unwrap();
        target = home.at(&format!("dot/to-{n}"));
    }
    symlink(&target, home.at(file)).unwrap();
    (to, target)
}

#[test]
fn a_file_behind_a_link_changes_there_and_the_link_stays() {
    // A link before the first connect, after it, and with another connect behind that.
    for (before, again) in [(true, false), (true, true), (false, false), (false, true)] {
        // One of the two names of OpenCode at a time.
        for other in [OPENCODE, ".config/opencode/opencode.jsonc"] {
            let home = Home::new();
            let files = CLIENTS.into_iter().filter(|f| *f != other);
            let files: Vec<&str> = files.collect();
            for file in &files {
                home.write(file, sample(file));
            }
            let link = || -> Vec<_> {
                let all = files.iter().enumerate();
                all.map(|(n, file)| move_behind_link(&home, n, file))
                    .collect()
            };
            let links = if before {
                let links = link();
                home.connect(false);
                links
            } else {
                home.connect(false);
                link()
            };
            if again {
                home.connect(true);
            }
            for (file, (place, target)) in files.iter().zip(&links) {
                assert_eq!(fs::read_link(home.at(file)).unwrap(), *target, "{file}");
                let text = fs::read_to_string(place).unwrap();
                assert!(slashes(&text).contains(&slashes(EXE)), "{file}: {text}");
                // There was no hook in those versions.
                let code = again && *file != SETTINGS;
                assert_eq!(text.contains("--code"), code, "{file}: {text}");
            }
            let (gone, said) = home.disconnect();
            assert!(gone, "{said}");
            for (file, (place, target)) in files.iter().zip(&links) {
                assert_eq!(fs::read_link(home.at(file)).unwrap(), *target, "{file}");
                assert_eq!(fs::read_to_string(place).unwrap(), sample(file), "{file}");
            }
            // The copies are of the same files, so nobody needs them.
            assert!(!home.root().exists(), "{said}");
        }
    }
}
/// Zack made these files. Only as long as one is where Zack made it, it goes again. An empty file
/// anywhere else is the person's.
#[test]
fn an_empty_file_goes_only_where_zack_made_it() {
    let folders = CLIENTS.map(|f| Path::new(f).parent().unwrap());
    let rights = |at: &Path| mode(&os::canonicalize(at).unwrap());
    for case in ["untouched", "moved", "back", "linked", "own", "folder"] {
        for again in [false, true] {
            let what = format!("{case}, connected again: {again}");
            let home = Home::new();
            fs::create_dir(home.at(".claude")).unwrap();
            for dir in folders {
                fs::create_dir_all(home.at(dir.to_str().unwrap())).unwrap();
            }
            home.connect(false);
            let files = CLIENTS.into_iter().filter(|f| home.at(f).exists());
            let files: Vec<&str> = files.collect();
            assert_eq!(
                files.len(),
                7,
                "Zack makes one for each client but Gemini CLI"
            );
            fs::create_dir_all(home.at("dot")).unwrap();
            let (mut links, mut others) = (vec![], 0);
            for (n, file) in files.iter().enumerate() {
                let (at, empty) = (home.at(file), home.at(&format!("dot/{n}")));
                match case {
                    "moved" => links.push((at, move_behind_link(&home, n, file).1)),
                    "back" => {
                        move_behind_link(&home, n, file);
                    }
                    "linked" => {
                        fs::remove_file(&at).unwrap();
                        fs::write(&empty, "").unwrap();
                        chmod(&empty, 0o640);
                        others = rights(&empty);
                        symlink(&empty, &at).unwrap();
                        links.push((at, empty));
                    }
                    "own" => {
                        fs::remove_file(&at).unwrap();
                        fs::write(&at, "").unwrap();
                        chmod(&at, 0o640);
                        others = rights(&at);
                    }
                    _ => {}
                }
            }
            if case == "folder" {
                for dir in [
                    ".claude",
                    ".codex",
                    ".cursor",
                    ".gemini",
                    ".hermes",
                    ".config/opencode",
                ] {
                    let to = home.at("dot").join(dir.replace('/', "-"));
                    fs::rename(home.at(dir), &to).unwrap();
                    symlink(&to, home.at(dir)).unwrap();
                    links.push((home.at(dir), to));
                }
            }
            if case == "back" {
                for (n, file) in files.iter().enumerate() {
                    fs::remove_file(home.at(file)).unwrap();
                    fs::rename(home.at(&format!("dot/{n}")), home.at(file)).unwrap();
                }
            }
            if again {
                home.connect(true);
            }
            let (gone, said) = home.disconnect();
            assert!(gone, "{what}: {said}");
            for file in &files {
                let at = home.at(file);
                let stays = match case {
                    // Back in its place it is the file of the list again.
                    "untouched" | "back" => false,
                    "folder" => file.contains('/'),
                    _ => true,
                };
                assert_eq!(at.exists(), stays, "{what}: {file}");
                if stays {
                    assert_eq!(fs::read(&at).unwrap(), b"", "{what}: {file}");
                }
                if matches!(case, "linked" | "own") {
                    // Somebody else may read it, and that stays.
                    assert_eq!(rights(&at), others, "{what}: {file}");
                    assert_ne!(others, 0o600);
                }
            }
            for (link, target) in links {
                assert_eq!(fs::read_link(&link).unwrap(), target, "{what}");
            }
        }
    }
}
/// The list followed a file to the other place, and then the person took it back. No list says
/// that this entry is Zack's, so it stays and is named.
#[test]
fn an_entry_that_was_moved_twice_stays_and_is_named() {
    let home = Home::new();
    home.write(CURSOR, sample(CURSOR));
    let (place, _) = move_behind_link(&home, 0, CURSOR);
    home.connect(false);
    fs::remove_file(home.at(CURSOR)).unwrap();
    fs::rename(&place, home.at(CURSOR)).unwrap();
    let before = home.read(CURSOR);
    let (gone, said) = home.disconnect();
    assert!(!gone, "{said}");
    assert!(said.contains("Cursor still starts Zack"), "{said}");
    assert_eq!(home.read(CURSOR), before);
}
/// The person moves the file or its link while Zack works on it.
#[test]
fn a_link_that_changes_in_between_stops_the_edit() {
    let home = Home::new();
    let store = home.store();
    let receipt = Receipt::of(&store).unwrap();
    let rules = Rules {
        form: Form::Text,
        without: &|_| {},
        ready: &|_| Ok(()),
    };
    let (one, two) = (home.write("dot/one", "1"), home.write("dot/two", "1"));
    let name = home.at("name");
    for link in [true, false] {
        let _ = fs::remove_file(&name);
        if link {
            symlink(&one, &name).unwrap();
        } else {
            fs::write(&name, "1").unwrap();
        }
        let spot = Spot::of(&name).unwrap();
        let done = edit_file(&receipt, &spot, &rules, |_, _| {
            fs::remove_file(&name).unwrap();
            symlink(&two, &name).unwrap();
            Ok(Edit::Write("2".into(), Outcome::Updated))
        });
        assert!(done.is_err(), "{link}");
        assert_eq!(fs::read_link(&name).unwrap(), two);
        for file in [&one, &two] {
            assert_eq!(fs::read_to_string(file).unwrap(), "1");
        }
    }
    // Whoever puts a whole file somewhere does not replace a link either.
    assert!(put(&receipt, &name, b"2", 0o600, |_| Ok(true)).is_err());
    assert_eq!(fs::read_link(&name).unwrap(), two);
    let left = fs::read_dir(&home.0).unwrap().count();
    assert_eq!(left, 3, "no half of a file is left");
}
/// The instructions and hooks of version 1, wherever it wrote them.
#[test]
fn old_instructions_and_hooks_behind_links_go_and_the_links_stay() {
    let block = "head\n<!-- zack:begin v4 -->\nnotes\n<!-- zack:end -->\nfoot\n";
    let hook = |at: &str| {
        let hook = json!({"type":"command","command":format!("node /opt/bin/zack hook stop {at}")});
        json!({"theme":1,"hooks":{"Stop":[{"hooks":[hook]}]}}).to_string()
    };
    let home = Home::new();
    let texts = [
        ".claude/CLAUDE.md",
        ".codex/AGENTS.md",
        ".codex/AGENTS.override.md",
        ".gemini/GEMINI.md",
    ];
    for file in texts {
        home.write(file, block);
    }
    home.write(".claude/settings.json", hook("claude"));
    home.write(".codex/hooks.json", hook("codex"));
    let all = texts
        .into_iter()
        .chain([".claude/settings.json", ".codex/hooks.json"]);
    let all: Vec<&str> = all.collect();
    let links = all.iter().enumerate();
    let links = links.map(|(n, file)| move_behind_link(&home, n, file));
    let links: Vec<_> = links.collect();
    home.connect(false);
    for step in ["connect", "disconnect"] {
        for (file, (place, target)) in all.iter().zip(&links) {
            assert_eq!(
                fs::read_link(home.at(file)).unwrap(),
                *target,
                "{step} {file}"
            );
            let text = fs::read_to_string(place).unwrap();
            match texts.contains(file) {
                true => assert_eq!(text, "head\nfoot\n", "{step} {file}"),
                false => assert!(!text.contains("hook stop"), "{step} {file}: {text}"),
            }
        }
        let (gone, said) = home.disconnect();
        assert!(gone, "{said}");
    }
}
/// Version 1 kept no list of the files that it made. What is left of one is empty and stays.
#[test]
fn a_file_with_only_old_things_in_it_stays_without_them() {
    let block = "<!-- zack:begin v4 -->\nnotes\n<!-- zack:end -->\n";
    let texts = [
        ".claude/CLAUDE.md",
        ".codex/AGENTS.md",
        ".codex/AGENTS.override.md",
        ".gemini/GEMINI.md",
    ];
    let own = ".cursor/rules/zack.mdc";
    for link in [false, true] {
        let home = Home::new();
        let mut all = vec![];
        for (n, file) in texts.into_iter().chain([own]).enumerate() {
            home.write(file, block);
            all.push((file, link.then(|| move_behind_link(&home, n, file).1)));
        }
        for (n, (file, client)) in [
            (".claude/settings.json", "claude"),
            (".codex/hooks.json", "codex"),
        ]
        .into_iter()
        .enumerate()
        {
            let hook = json!({"type":"command","command":format!("node /opt/bin/zack hook stop {client}")});
            let hooks = json!({"hooks":{"Stop":[{"hooks":[hook]}]}});
            home.write(file, hooks.to_string());
            all.push((file, link.then(|| move_behind_link(&home, 10 + n, file).1)));
        }
        home.connect(false);
        let (gone, said) = home.disconnect();
        assert!(gone, "{said}");
        for (file, target) in all {
            let at = home.at(file);
            assert_eq!(fs::read_link(&at).ok(), target, "{file}");
            // This name is Zack's own.
            assert_eq!(at.exists(), link || file != own, "{file}");
            if at.exists() {
                let json = file.ends_with(".json");
                assert_eq!(
                    home.read(file).trim(),
                    if json { "{}" } else { "" },
                    "{file}"
                );
            }
        }
    }
}
#[test]
fn a_link_that_leads_nowhere_stays_and_is_named() {
    for (target, why) in [
        ("../dot/none", "it is a link to a file that is missing"),
        ("mcp.json", "it is a link that leads nowhere"),
    ] {
        let home = Home::new();
        home.write(CURSOR, "{}");
        home.write(".codex/AGENTS.md", "");
        home.connect(false);
        let with = home.read(CURSOR);
        fs::remove_file(home.at(".codex/AGENTS.md")).unwrap();
        let md = if target == "mcp.json" {
            "AGENTS.md"
        } else {
            target
        };
        symlink(md, home.at(".codex/AGENTS.md")).unwrap();
        fs::remove_file(home.at(CURSOR)).unwrap();
        symlink(target, home.at(CURSOR)).unwrap();

        let (homes, store) = (home.homes(), home.store());
        let launch = Launch::new(Path::new(EXE), PROFILE).unwrap();
        {
            let receipt = Receipt::of(&store).unwrap();
            let reports = adapters::install_clients(&homes, &receipt, &launch);
            let cursor = reports.iter().find(|r| r.name == "Cursor").unwrap();
            assert!(!cursor.ok() && cursor.to_string().contains(why), "{cursor}");
            let cleaned = legacy::clean(&homes, &receipt);
            assert!(cleaned[0].kept[0].contains(why), "{cleaned:?}");
        }
        for _ in 0..2 {
            let (gone, said) = home.disconnect();
            assert!(
                !gone && said.contains(why) && said.contains(CURSOR),
                "{said}"
            );
            assert_eq!(fs::read_link(home.at(CURSOR)).unwrap(), Path::new(target));
        }
        // The file is back, for example with its disk.
        if target != "mcp.json" {
            home.write("dot/none", with);
            let (gone, said) = home.disconnect();
            assert!(gone, "{said}");
            assert_eq!(home.read("dot/none"), "{}");
        }
    }
}
/// The person brings the whole folder from another computer, or writes the same by hand.
#[test]
fn an_entry_that_the_person_wrote_is_never_ours() {
    for mine in CLIENTS {
        let home = Home::new();
        // Another home of the same person has it.
        let other = Home::new();
        other.write(mine, sample(mine));
        other.connect(false);
        let text = other.read(mine);
        let first = if mine == CURSOR { CODEX } else { CURSOR };
        home.write(first, sample(first));
        home.connect(false);
        let text = format!("{text}\n");
        home.write(mine, &text);
        home.connect(false);
        home.connect(false);
        let list = slashes(&home.read("zack/receipt.json"));
        assert!(!list.contains(mine) && list.contains(first), "{list}");
        let (gone, said) = home.disconnect();
        assert!(!gone && said.contains(mine), "{said}");
        assert!(said.contains("still starts Zack"), "{said}");
        assert_eq!(home.read(mine), text);
        assert_eq!(home.read(first), sample(first));
        fs::remove_file(home.at(mine)).unwrap();
        assert!(home.disconnect().0);
    }
}
/// Without a list every file is read as leniently as its client reads it.
#[test]
fn no_form_of_a_file_hides_an_entry_without_a_list() {
    for file in CLIENTS {
        let home = Home::new();
        home.write(file, sample(file));
        home.connect(false);
        let plain = home.read(file);
        fs::remove_file(home.root().join("receipt.json")).unwrap();
        let mut forms = vec![
            format!("\u{feff}{plain}"),
            plain.replace('\n', "\r\n"),
            format!("\u{feff}{}", plain.replace('\n', "\r\n")),
        ];
        if !matches!(file, CODEX | HERMES) {
            forms.push(format!("// mine\n{plain}"));
        }
        for text in forms {
            home.write(file, &text);
            let (gone, said) = home.disconnect();
            assert!(!gone && said.contains(file), "{file} {text:?}: {said}");
            assert_eq!(home.read(file), text);
        }
        // OpenCode has two names for its file, and the other one may be empty.
        if file.contains("opencode") {
            let both = [OPENCODE, ".config/opencode/opencode.jsonc"];
            let other = both.into_iter().find(|f| *f != file).unwrap();
            home.write(other, "{}");
            home.write(file, &plain);
            let (gone, said) = home.disconnect();
            assert!(!gone && said.contains(file), "{file}: {said}");
        }
    }
}
/// The file of the listener cannot go for a while.
#[test]
fn a_listener_that_cannot_go_yet_goes_with_the_next_try() {
    for file in system::LISTENERS {
        for profile in [true, false] {
            let home = Home::new();
            home.write(CURSOR, "{}");
            home.connect(false);
            {
                let store = home.store();
                sign_in(&store, "http://127.0.0.1:1");
                let receipt = Receipt::of(&store).unwrap();
                let text = b"starts zack";
                let done = receipt.place(What::Listener, &home.at(file), text, 0o644);
                assert!(done.is_ok());
            }
            if !profile {
                fs::remove_dir_all(home.root().join("profiles").join(PROFILE)).unwrap();
            }
            let kept = system::keep(&home.at(file));
            for _ in 0..2 {
                let (gone, said) = home.disconnect();
                assert!(!gone && said.contains(file), "{said}");
                assert!(said.contains(system::KEPT), "{said}");
                assert!(!said.contains("not as Zack left it"), "{said}");
                assert_eq!(home.read(file), "starts zack");
                assert_eq!(home.read(CURSOR), "{}");
            }
            drop(kept);
            let (gone, said) = home.disconnect();
            assert!(gone, "{said}");
            assert!(!home.at(file).exists() && !home.root().exists(), "{said}");
        }
    }
}

/// Whoever loses the list still learns which clients start Zack.
#[test]
fn entries_without_a_list_are_named_and_not_touched() {
    let home = Home::new();
    for file in [CODEX, HERMES, CURSOR, OPENCODE] {
        home.write(file, "");
    }
    // Somebody's own server of that name.
    let own = r#"{"mcpServers":{"zack":{"command":"/opt/zack","args":["serve"]}}}"#;
    home.write(".claude/settings.json", "{}");
    home.connect(false);
    home.write(".claude.json", own);
    let with = [CODEX, HERMES, CURSOR, OPENCODE].map(|file| home.read(file));
    fs::remove_file(home.root().join("receipt.json")).unwrap();
    let (gone, said) = home.disconnect();
    assert!(!gone, "{said}");
    for (file, with) in [CODEX, HERMES, CURSOR, OPENCODE].into_iter().zip(with) {
        assert!(said.contains(file), "{file}: {said}");
        assert_eq!(home.read(file), with);
    }
    assert!(!said.contains(".claude.json"), "{said}");
}

/// Both ways to set the listener up ask the same list.
#[test]
fn a_changed_listener_stays() {
    let home = Home::new();
    sign_in(&home.store(), "http://127.0.0.1:1");
    let file = system::LISTENERS[usize::from(cfg!(target_os = "macos"))];
    let install = || home.zack(&["daemon", "--install-service"]);
    assert!(install().status.success() && install().status.success());
    let changed = home.read(file) + "# my change\n";
    home.write(file, &changed);
    let output = install();
    assert!(!output.status.success());
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains("is not as Zack left it"), "{said}");
    assert_eq!(home.read(file), changed);
    let (gone, said) = home.disconnect();
    assert!(!gone && said.contains(file), "{said}");
    assert_eq!(home.read(file), changed);
}

/// Old instructions break agents, so a block of version 1 goes also when somebody wrote into it.
/// Then the whole file is kept beside it. Another marker is not one of version 1.
#[test]
fn a_changed_block_goes_and_the_file_is_kept_beside() {
    let home = Home::new();
    let block = "head\n<!-- zack:begin v4 -->\nmy notes\n<!-- zack:end -->\nfoot\n";
    let other = "head\n<!-- zack:begin v8 personal example -->\nmy notes\n<!-- zack:end -->\n";
    let file = home.write(".codex/AGENTS.md", block);
    home.write(".claude/CLAUDE.md", other);
    home.write(".codex/AGENTS.md.zack-old", "an older one");
    let store = home.store();
    let receipt = Receipt::of(&store).unwrap();
    let cleaned = legacy::clean(&home.homes(), &receipt);
    assert_eq!(cleaned.len(), 1, "{cleaned:?}");
    let place = os::canonicalize(&file).unwrap();
    let copy = format!("{}.zack-old.2", place.display());
    assert!(cleaned[0].kept[0].contains(&copy), "{cleaned:?}");
    assert_eq!(home.read(".codex/AGENTS.md"), "head\nfoot\n");
    assert_eq!(home.read(".claude/CLAUDE.md"), other);
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert_eq!(home.read(".codex/AGENTS.md.zack-old"), "an older one");
    assert_eq!(fs::read_to_string(copy).unwrap(), block);
}

#[test]
fn an_unreadable_earlier_copy_is_never_replaced() {
    let home = Home::new();
    let store = home.store();
    let name = "ops-0123456789abcdef01234567.json";
    let kept = home.root().join("v1-backup");
    let retire = || {
        let dir = Dir::open(store.root()).unwrap();
        legacy::retire(&home.homes(), &dir)
    };
    home.write(&format!("zack/{name}"), "old");
    assert!(matches!(retire(), Some(Ok(_))));
    chmod(&kept.join(name), 0o000);
    let source = home.write(&format!("zack/{name}"), "new");
    assert!(matches!(retire(), Some(Ok(_))));
    chmod(&kept.join(name), 0o600);
    let copy = |name: String| fs::read_to_string(kept.join(name)).unwrap();
    assert_eq!(copy(name.into()), "old");
    assert_eq!(copy(format!("{name}.2")), "new");
    assert!(!source.exists());

    // Whatever has the name is not followed.
    let outside = home.write("outside", "mine");
    fs::remove_file(kept.join(name)).unwrap();
    symlink(&outside, kept.join(name)).unwrap();
    home.write(&format!("zack/{name}"), "newer");
    retire();
    assert_eq!(home.read("outside"), "mine");
    assert_eq!(copy(format!("{name}.3")), "newer");
}

#[test]
fn own_settings_go_with_the_entry_and_are_named() {
    let home = Home::new();
    home.write(CURSOR, "{\n  \"theme\": 1\n}\n");
    home.write(CODEX, "model = \"o3\"\n");
    home.connect(false);
    let more = home
        .read(CURSOR)
        .replace("\"args\"", "\"timeout\": 123,\n      \"args\"");
    home.write(CURSOR, more);
    let more = home.read(CODEX) + "startup_timeout_sec = 45\n\n[mcp_servers.zack.env]\nA = \"1\"\n";
    home.write(CODEX, more);
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert!(
        said.contains("Cursor disconnected, with your own timeout setting\n"),
        "{said}"
    );
    let line = "Codex disconnected, with your own settings env, startup_timeout_sec\n";
    assert!(said.contains(line), "{said}");
    let cursor = document::json(&home.read(CURSOR)).unwrap();
    assert_eq!(cursor, json!({"theme":1}));
    let codex = document::toml(&home.read(CODEX)).unwrap();
    assert_eq!(
        codex,
        json!({"model":"o3"}),
        "nothing moved to another place"
    );
}

/// Release 0.1.0 wrote down its entries and skills, without the name of the client.
#[test]
fn the_lists_of_the_first_release_still_count() {
    let home = Home::new();
    home.write(CODEX, "");
    let cursor = home.write(CURSOR, "{\"theme\":1}");
    home.write(SETTINGS, "{}");
    home.connect(false);
    // That release had no hook.
    home.write(SETTINGS, "{}");
    let launch = json!({"command":EXE,"args":["mcp","--profile",PROFILE]});
    let real = |name: &str| {
        let path = os::canonicalize(&home.at(name)).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let skill = real(".claude/skills/zack/SKILL.md");
    let digest = zack_cli::receipt::digest(&fs::read(&skill).unwrap());
    let old = |name: &str, list: Value| {
        let path = home.write(&format!("zack/{name}"), list.to_string());
        chmod(&path, 0o600);
    };
    old(
        "installed-clients.json",
        json!({ (real(CODEX)): launch, (real(CURSOR)): launch }),
    );
    old("installed-skills.json", json!({ (skill.clone()): digest }));
    fs::remove_file(home.root().join("receipt.json")).unwrap();
    // That release would have listed this one too.
    fs::remove_file(home.at(".claude.json")).unwrap();
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert!(said.contains("Codex disconnected\n"), "{said}");
    assert_eq!(home.read(CODEX).trim(), "");
    let cursor = document::strict_json(&fs::read_to_string(cursor).unwrap()).unwrap();
    assert_eq!(cursor["mcpServers"]["zack"], Value::Null);
    assert!(!Path::new(&skill).exists());
}

#[test]
fn a_changed_entry_stays_and_is_named() {
    let home = Home::new();
    home.write(CODEX, "");
    home.connect(false);
    let mine = home.read(CODEX).replace(PROFILE, "other-0a1b2c3d");
    home.write(CODEX, &mine);
    let (gone, said) = home.disconnect();
    assert!(!gone, "{said}");
    let line = "Codex keeps its Zack entry, because it was changed. Remove it from ";
    assert!(said.contains(line) && said.contains(CODEX), "{said}");
    assert_eq!(home.read(CODEX), mine);
    // Once the person took it out, nothing is left to do.
    home.write(CODEX, "");
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
}

#[test]
fn a_byte_order_mark_does_not_hide_the_servers() {
    let home = Home::new();
    let before = "\u{feff}mcp_servers:\n  other:\n    url: https://x.test\n";
    home.write(HERMES, before);
    home.connect(false);
    let text = home.read(HERMES);
    assert_eq!(text.matches("mcp_servers:").count(), 1, "{text}");
    let data = document::yaml(text.strip_prefix('\u{feff}').unwrap()).unwrap();
    let servers: Vec<_> = data["mcp_servers"].as_object().unwrap().keys().collect();
    assert_eq!(servers, ["other", "zack"]);
    assert!(home.disconnect().0);
    assert_eq!(home.read(HERMES), before);
}

#[test]
fn both_files_of_opencode_are_looked_at() {
    let home = Home::new();
    home.write(OPENCODE, "{\"theme\":1}");
    home.connect(false);
    let newer = home.write(".config/opencode/opencode.jsonc", "{}");
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert_eq!(home.read(OPENCODE), "{\"theme\":1}");
    assert_eq!(fs::read_to_string(&newer).unwrap(), "{}");

    // Connected again in between, both have an entry and both lose it.
    fs::remove_file(&newer).unwrap();
    home.connect(false);
    fs::write(&newer, "{}").unwrap();
    home.connect(true);
    assert!(home.read(OPENCODE).contains("--code"));
    assert!(fs::read_to_string(&newer).unwrap().contains("--code"));
    assert!(home.disconnect().0);
    assert_eq!(home.read(OPENCODE), "{\"theme\":1}");
    assert_eq!(fs::read_to_string(&newer).unwrap(), "{}");
}

#[test]
fn disconnect_fails_as_long_as_something_stays() {
    let home = Home::new();
    let cursor = home.write(CURSOR, "{\"mcpServers\":{}}");
    home.write(CODEX, "");
    home.connect(false);
    chmod(&cursor, 0o444);
    for _ in 0..2 {
        let (gone, said) = home.disconnect();
        assert!(!gone, "{said}");
        assert!(said.contains("Cursor still has its Zack entry."), "{said}");
        assert!(said.contains("the file is read-only"), "{said}");
        assert!(said.contains("run zack disconnect again"), "{said}");
    }
    assert_eq!(home.read(CODEX), "", "the others go on");
    chmod(&cursor, 0o644);
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    assert_eq!(home.read(CURSOR), "{\"mcpServers\":{}}");
    assert!(!home.root().exists());

    // Without its list Zack can prove nothing, so it takes nothing and says so.
    home.connect(false);
    let list = home.read("zack/receipt.json");
    home.write("zack/receipt.json", "{ cut");
    let before = home.read(CURSOR);
    let (gone, said) = home.disconnect();
    assert!(!gone && said.contains("receipt.json"), "{said}");
    assert_eq!(home.read(CURSOR), before);
    home.write("zack/receipt.json", list);
    assert!(home.disconnect().0);
}

/// A person who writes the same name twice has a file that no parser reads.
#[test]
fn a_file_that_became_invalid_is_left_alone_until_it_is_repaired() {
    let home = Home::new();
    let twice = [
        (
            "Hermes",
            HERMES,
            "mcp_servers:\n  mine:\n    url: u\n",
            "  mine:\n    url: u\n",
        ),
        (
            "Codex",
            CODEX,
            "[mcp_servers.mine]\nurl = \"u\"\n",
            "[mcp_servers.mine]\nurl = \"u\"\n",
        ),
    ];
    for (_, file, text, _) in twice {
        home.write(file, text);
    }
    // JSON has a parser that reads this, but only the last of the two sections.
    let own = "{\"mcpServers\":{\"mine\":{\"url\":\"u\"}}}";
    home.write(CURSOR, own);
    home.connect(false);
    let cursor = home.read(CURSOR);
    let both = format!("{},{}", &own[..own.len() - 1], &cursor[1..]);
    home.write(CURSOR, &both);
    let good = twice.map(|(_, file, ..)| home.read(file));
    let broken = twice.map(|(_, file, _, again)| {
        home.write(file, home.read(file) + again);
        home.read(file)
    });
    let (gone, said) = home.disconnect();
    assert!(
        !gone && said.contains("Cursor still has its Zack entry."),
        "{said}"
    );
    assert_eq!(home.read(CURSOR), both);
    home.write(CURSOR, &cursor);
    for (n, (client, file, ..)) in twice.into_iter().enumerate() {
        let line = format!("{client} still has its Zack entry.");
        assert!(said.contains(&line), "{said}");
        assert_eq!(home.read(file), broken[n]);
        home.write(file, &good[n]);
    }
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    for (_, file, text, _) in twice {
        assert_eq!(home.read(file), text);
    }
    assert_eq!(home.read(CURSOR), own);
}

/// The same before Zack comes: nothing is written, and the line names the file and the reason.
#[test]
fn a_file_that_was_invalid_before_stays_byte_for_byte() {
    let home = Home::new();
    let broken = [
        (
            HERMES,
            "mcp_servers:\n  mine:\n    url: a\n  mine:\n    url: b\n",
        ),
        (
            CODEX,
            "[mcp_servers.mine]\nurl = \"a\"\n[mcp_servers.mine]\nurl = \"b\"\n",
        ),
        (
            CURSOR,
            "{\"mcpServers\":{\"mine\":{\"url\":\"a\"},\"mine\":{\"url\":\"b\"}}}\n",
        ),
    ];
    for (file, text) in broken {
        home.write(file, text);
    }
    let store = home.store();
    let launch = Launch::new(Path::new(EXE), PROFILE).unwrap();
    let receipt = Receipt::of(&store).unwrap();
    let reports = adapters::install_clients(&home.homes(), &receipt, &launch);
    for (file, text) in broken {
        let path = home.at(file);
        let report = reports.iter().find(|r| r.path == path).unwrap();
        let line = slashes(&report.to_string());
        assert!(!report.ok(), "{line}");
        let place = slashes(&format!("left unchanged. {}: ", path.display()));
        assert!(
            line.contains(&place) && line.contains("duplicate"),
            "{line}"
        );
        assert_eq!(home.read(file), text);
    }
}

/// Somebody emptied every file by hand. Nothing of Zack is in them, so nothing stays.
#[test]
fn an_emptied_file_is_done_and_stays_empty() {
    let home = Home::new();
    let files = [CODEX, HERMES, CURSOR, OPENCODE];
    for file in files {
        home.write(file, "");
    }
    home.connect(false);
    for (n, file) in files.into_iter().enumerate() {
        home.write(file, ["", "\n"][n % 2]);
    }
    let (gone, said) = home.disconnect();
    assert!(gone, "{said}");
    for file in files {
        assert_eq!(home.read(file).trim(), "", "{file}");
    }
}

/// The person's own group can write to the home, which is how some systems set it up. Windows has no
/// such group.
#[cfg(unix)]
#[test]
fn a_home_open_to_its_own_group_is_accepted_as_it_is() {
    let home = Home::new();
    let person = home.at("person");
    let config = person.join(".config");
    fs::create_dir_all(&config).unwrap();
    chmod(&config, 0o755);
    chmod(&person, 0o775);
    let zack = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_zack"));
        let command = command
            .args(args)
            .env_clear()
            .env("ZACK_CREDENTIAL_STORE", "file")
            .env("HOME", &person);
        String::from_utf8(command.output().unwrap().stderr).unwrap()
    };
    let meta = fs::metadata(&person).unwrap();
    use std::os::unix::fs::MetadataExt;
    if !zack_cli::dir::Accounts::here().only(meta.uid(), meta.gid()) {
        // For example a Mac, where every account has the group staff.
        assert!(zack(&["prime"]).contains("chmod go-w"));
        return;
    }
    // Setup gets as far as the server, and every other command as far as the missing sign-in.
    let said = zack(&["connect", "--url", "http://127.0.0.1:1"]);
    assert!(
        said.contains("127.0.0.1:1") && !said.contains("chmod"),
        "{said}"
    );
    // Offline it names the server and both ways on.
    let ways = "Try again:\nzack connect --url http://127.0.0.1:1\nOr use another server:";
    assert!(said.contains(ways), "{said}");
    let said = zack(&["prime"]);
    assert!(!said.contains("chmod"), "{said}");
    assert_eq!((mode(&person), mode(&config)), (0o775, 0o755));
    assert_eq!(mode(&config.join("zack")), 0o700);
}

// Any file, any edit

/// Small numbers from a seed, so that a failure can be repeated.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        // SplitMix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % sides
    }
    fn yes(&mut self) -> bool {
        self.roll(2) == 0
    }
    /// Some of the pieces, in their order.
    fn some(&mut self, pieces: &[&str]) -> String {
        let taken = pieces.iter().filter(|_| self.yes());
        taken.copied().collect()
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Json,
    Toml,
    Yaml,
}
impl Kind {
    fn section(self, file: &str) -> &'static str {
        match self {
            Kind::Json if file == OPENCODE => "mcp",
            Kind::Json => "mcpServers",
            _ => "mcp_servers",
        }
    }
    fn read(self, text: &str) -> Result<Value, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        match self {
            Kind::Json => document::json(text),
            Kind::Toml => document::toml(text),
            Kind::Yaml => document::yaml(text),
        }
    }
    fn data(self, text: &str) -> Value {
        self.read(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
    }
    /// A file that a person may have. `word` is something that an edit changes later.
    fn file(self, dice: &mut Dice, section: &str) -> String {
        let strict = !reads_comments(section);
        let mut text = match self {
            Kind::Json => {
                let servers = match dice.roll(5) {
                    0 => String::new(),
                    1 => format!("  \"{section}\": {{}},\n"),
                    2 => format!("  \"{section}\": {{\n  }},\n"),
                    3 => format!(
                        "  \"{section}\": {{\n    // mine\n    \"other\": {{ \"url\": \"u\", \"l\": [1, 2] }} // too\n  }},\n"
                    ),
                    _ => format!(
                        "  \"{section}\": {{\"a\": {{}}, \"zacky\": {{\"command\": \"zack\"}}}},\n"
                    ),
                };
                let first =
                    dice.some(&["  // top\n", "  \"word\": \"alpha\",\n", "  \"n\": 1.50,\n"]);
                let last = dice.some(&[
                    "  \"zack\": {\"x\": [\"zack\"]},\n",
                    "  /* block */\n",
                    "  \"t\": \"a // b, \\\" }\",\n",
                ]);
                let mut text = format!("{{\n{first}{servers}{last}}}\n");
                if strict {
                    for comment in ["  // top\n", "    // mine\n", " // too", "  /* block */\n"] {
                        text = text.replace(comment, "");
                    }
                }
                // JSON itself has no comma after the last member, and no comments.
                if (dice.yes() || strict)
                    && let Some(at) = text.rfind(",\n")
                {
                    text.remove(at);
                }
                match dice.roll(6) {
                    0 => String::new(),
                    1 => "{}".into(),
                    2 => json!({"word":"alpha", section:{"other":{"command":"x"}}}).to_string(),
                    _ => text,
                }
            }
            Kind::Toml => dice.some(&[
                "# top\n",
                "word = \"alpha\"\n",
                "at = 1979-05-27T07:32:00Z # when\n",
                "list = [\n  \"[mcp_servers.zack]\", # one\n  'b',\n]\n",
                "text = \"\"\"\n[mcp_servers.zack]\ncommand = 1\n\"\"\"\n",
                "\n",
                "[mcp_servers]\n",
                "[mcp_servers.other] # mine\ncommand = 'x'\n",
                "[mcp_servers.other.env]\nA = \"1\"\n\n",
                "\n# about fast\n",
                "[profiles.fast]\nf = 1.0\n",
                "[[rules]]\nx = { a = 1 }\n[[rules]]\n",
                "\n\n",
                "# end\n",
            ]),
            Kind::Yaml => {
                let servers = [
                    "mcp_servers:\n",
                    "mcp_servers: # mine\n  # first\n  other:\n    url: https://x.test\n",
                    "mcp_servers:\n    other:\n        command: x\n        args: [a, 'b # c']\n\n",
                    "mcp_servers:\n  zacky:\n    command: zack\n  # last\n",
                    "",
                ];
                let first = dice.some(&[
                    "# top\n",
                    "word: alpha\n",
                    "text: |\n  mcp_servers:\n    zack:\n      command: x\n\n",
                    "\n",
                ]);
                let last = dice.some(&[
                    "list:\n- a\n- zack: 1\n",
                    "\n# about n\n",
                    "n: 1.50\n",
                    "'q': \"a: # b\"\n",
                    "\n\n",
                ]);
                let servers = servers[dice.roll(5) as usize];
                format!("{first}{servers}{last}")
            }
        };
        if dice.roll(3) == 0 {
            text.truncate(text.trim_end().len());
        }
        if dice.roll(4) == 0 {
            text = text.replace('\n', "\r\n");
        }
        if dice.roll(4) == 0 {
            text.insert(0, '\u{feff}');
        }
        text
    }
    /// Something that a person does to the file, never inside our entry. It means the same in the
    /// file with and without us.
    fn edit(self, what: u64, text: &str, section: &str) -> String {
        let (mark, text) = match text.strip_prefix('\u{feff}') {
            Some(text) => ("\u{feff}", text),
            None => ("", text),
        };
        let windows = text.contains("\r\n");
        let mut text = text.replace("\r\n", "\n");
        let line_end = |text: &mut String| {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
        };
        // A second one of the same name would make the person's own file invalid.
        let there = match what {
            1 => text.contains("[later]") || text.contains("later:"),
            2 => text.contains("mcp_servers.mine]") || text.contains(" mine:"),
            _ => false,
        };
        match (what, self) {
            _ if there => {}
            (0, _) => text = text.replace("alpha", "beta"),
            (1, Kind::Json) => text = jsonc::set(&text, &["later"], &json!([1])).unwrap(),
            (1, _) => {
                line_end(&mut text);
                text += match self {
                    Kind::Toml => "[later]\nx = 1\n",
                    _ => "later: 1\n",
                };
            }
            (2, Kind::Json) => {
                text = jsonc::set(&text, &[section, "mine"], &json!({"url":"u"})).unwrap();
            }
            (2, Kind::Toml) => {
                line_end(&mut text);
                text += "[mcp_servers.mine]\nurl = \"u\"";
            }
            (2, Kind::Yaml) => {
                // Behind the header, as deep as the servers that are there.
                let lines: Vec<&str> = text.split_inclusive('\n').collect();
                let header = lines.iter().position(|l| l.starts_with("mcp_servers:"));
                match header {
                    None => {
                        line_end(&mut text);
                        text += "mcp_servers:\n  mine:\n    url: u\n";
                    }
                    Some(n) => {
                        let body = lines[n + 1..].iter();
                        let mut body =
                            body.filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#'));
                        let first = body.next().copied().unwrap_or_default();
                        let pad = match first.len() - first.trim_start().len() {
                            0 => 2,
                            pad => pad,
                        };
                        let pad = " ".repeat(pad);
                        let mut head = lines[..=n].concat();
                        line_end(&mut head);
                        text = format!(
                            "{head}{pad}mine:\n{pad}  url: u\n{}",
                            lines[n + 1..].concat()
                        );
                    }
                }
            }
            (3, Kind::Json) if !reads_comments(section) => {}
            (3, Kind::Json) => text = text.replacen('{', "{\n// new\n", 1),
            (3, _) => text = format!("# new\n{text}"),
            (4, Kind::Json) => text += "\n\n",
            (4, _) => {
                line_end(&mut text);
                text += "\n# last words";
            }
            (5, _) => text.truncate(text.trim_end().len()),
            (6, Kind::Json) => text = jsonc::remove(&text, section, "other", false).unwrap(),
            _ => {}
        }
        if windows != (what == 7) {
            text = text.replace('\n', "\r\n");
        }
        format!("{mark}{text}")
    }
}
/// Only OpenCode. The other JSON clients could not read their own file any more.
fn reads_comments(section: &str) -> bool {
    section == "mcp"
}
/// Everything but blanks, commas and the byte order mark, comments included.
fn words(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, ',' | '\u{feff}'))
        .collect()
}

#[test]
fn any_file_with_any_edit_reads_as_if_zack_had_never_been_there() {
    let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    // More of them: ZACK_CASES=5000 TMPDIR=/dev/shm cargo test --test way_out any_file
    let cases = number("ZACK_CASES").unwrap_or(300);
    let first = number("ZACK_SEED").unwrap_or(1);
    let files = [
        (CURSOR, Kind::Json),
        (OPENCODE, Kind::Json),
        (CODEX, Kind::Toml),
        (HERMES, Kind::Yaml),
    ];
    for seed in first..first + cases {
        let dice = &mut Dice(seed);
        let home = Home::new();
        // What the person has without Zack.
        let mut plain = files.map(|(file, kind)| {
            let text = kind.file(dice, kind.section(file));
            kind.data(&text);
            home.write(file, &text);
            text
        });
        let before = plain.clone();
        home.connect(dice.yes());
        let edits = dice.roll(4);
        let mut moved = [false; 4];
        for _ in 0..edits {
            if dice.roll(4) == 0 {
                home.connect(dice.yes());
            }
            for (n, (file, kind)) in files.into_iter().enumerate() {
                let mut what = dice.roll(9);
                let section = kind.section(file);
                let own = kind.data(&plain[n]);
                if matches!(kind, Kind::Json) && own.is_null() && matches!(what, 3 | 6) {
                    // A blank file has no braces to write a comment into, and no servers.
                    what = 8;
                }
                // Added into the section that Zack made, it stands elsewhere than without Zack.
                moved[n] |= what == 2 && own[section].is_null();
                plain[n] = kind.edit(what, &plain[n], section);
                // What the person writes is valid without us.
                kind.data(&plain[n]);
                home.write(file, kind.edit(what, &home.read(file), section));
            }
        }
        if dice.yes() {
            home.connect(dice.yes());
        }
        let with = files.map(|(file, _)| home.read(file));
        let (gone, said) = home.disconnect();
        assert!(gone, "seed {seed}: {said}\n{}", with.join("\n----\n"));
        for (n, (file, kind)) in files.into_iter().enumerate() {
            let left = home.read(file);
            let story = format!(
                "seed {seed}, {file}\nwith Zack:\n{}\nafter:\n{left}\nwithout:\n{}",
                with[n], plain[n]
            );
            let own = words(&plain[n]);
            if file == CURSOR && !own.is_empty() {
                document::strict_json(left.trim_start_matches('\u{feff}')).expect(&story);
            }
            // A blank JSON file that was edited in between may be left as `{}`, which says the same.
            if matches!(kind, Kind::Json) && own.is_empty() {
                assert!(["", "{}"].contains(&&*words(&left)), "{story}");
            } else {
                assert_eq!(kind.data(&left), kind.data(&plain[n]), "{story}");
                let sorted = |text: &str| {
                    let mut all: Vec<char> = text.chars().collect();
                    all.sort_unstable();
                    all
                };
                if moved[n] {
                    assert_eq!(sorted(&words(&left)), sorted(&own), "{story}");
                } else {
                    assert_eq!(words(&left), own, "{story}");
                }
            }
            if edits == 0 {
                assert_eq!(left, before[n], "{story}");
            }
        }
    }
}
