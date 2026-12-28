//! What `install.sh` puts in its place with the real command, and how it takes that back.
use super::{
    CLIENTS, CODEX, CURSOR, HERMES, OPENCODE, chmod,
    home::{COMMAND, Life, Step, VIEWER, plist, seal},
    mode,
};
use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
    path::Path,
    process::Command,
};

const APP: &str = "apps/Zack.app";
impl Life {
    fn left(&self) -> Vec<String> {
        let tree = super::home::tree(&self.home);
        tree.into_keys()
            .filter(|p| !["", "apps"].contains(&p.as_str()))
            .collect()
    }
    fn ok(&mut self, args: &[&str]) -> String {
        self.said.clear();
        assert!(self.script(args), "{}", self.story);
        self.said.clone()
    }
    fn no(&mut self, args: &[&str]) -> String {
        self.said.clear();
        assert!(!self.script(args), "{}", self.story);
        self.said.clone()
    }
}

#[test]
fn an_install_is_an_update_in_place_and_leaves_nothing_behind() {
    for system in ["Linux", "Darwin"] {
        let mut life = Life::new(system, &[]);
        let said = life.ok(&[]);
        assert!(
            said.contains("New terminals know the zack command"),
            "{said}"
        );
        let once = super::home::tree(&life.home);
        let command = life.home.join(COMMAND);
        if system == "Darwin" {
            let app = life.home.join(APP);
            let target = app.join("Contents/Resources/bin/zack");
            assert_eq!(fs::read_link(&command).unwrap(), target);
            assert!(said.starts_with("Zack is in "), "{said}");
        } else {
            let program = fs::read_link(life.home.join(VIEWER)).unwrap();
            let target = program.with_file_name("zack");
            assert_eq!(fs::read_link(&command).unwrap(), target);
            assert_eq!(mode(&command), 0o755);
            assert!(life.home.join(VIEWER).is_file(), "{said}");
        }
        let root = life.home.join(".config/zack");
        assert_eq!((mode(&root), mode(&root.join("server"))), (0o700, 0o600));
        life.ok(&[]);
        assert_eq!(super::home::tree(&life.home), once, "the same again");
        assert!(life.ok(&["--uninstall"]).ends_with("Zack is removed\n"));
        assert!(life.left().is_empty(), "{:?}", life.left());
    }
}

/// The app's own folder may hold edits that never left this computer. The person decides.
#[test]
fn the_files_of_the_app_stay_and_are_named() {
    for (system, data) in [
        ("Linux", ".local/share/zack-app"),
        ("Darwin", "Library/Application Support/zack-app"),
    ] {
        let mut life = Life::new(system, &[]);
        life.ok(&[]);
        let data = life.home.join(data);
        fs::create_dir_all(&data).unwrap();
        for name in ["aa.sqlite3", "theme"] {
            fs::write(data.join(name), "x").unwrap();
        }
        // The second time nothing else is there, and that is no fault.
        for _ in 0..2 {
            let said = life.ok(&["--uninstall"]);
            let line = format!("stay in {}. Delete", data.display());
            assert!(said.contains(&line), "{said}");
        }
        assert_eq!(fs::read_dir(&data).unwrap().count(), 2);
    }
}

#[test]
fn what_cannot_be_changed_is_named_and_a_second_try_finishes() {
    // A read-only shell profile. The install goes on without it.
    let mut life = Life::new("Linux", &[(".profile", "umask 077\n".into())]);
    let profile = life.home.join(".profile");
    chmod(&profile, 0o444);
    let said = life.ok(&[]);
    let line = format!("{} stays as it is", profile.display());
    assert!(said.contains(&line), "{said}");
    assert_eq!(life.read(".profile"), "umask 077\n");
    // It became read-only later. The command waits until it can finish.
    chmod(&profile, 0o644);
    life.ok(&[]);
    let with = life.read(".profile");
    chmod(&profile, 0o444);
    let said = life.no(&["--uninstall"]);
    assert!(said.contains(&*profile.to_string_lossy()), "{said}");
    assert_eq!(life.read(".profile"), with);
    assert!(life.home.join(COMMAND).exists());
    chmod(&profile, 0o644);
    life.ok(&["--uninstall"]);
    assert_eq!(life.left(), [".profile"]);

    // A client file that cannot be changed keeps everything, or nobody could finish.
    let mut life = Life::new("Darwin", &[(CURSOR, "{}".into())]);
    life.ok(&[]);
    life.step(&Step::Connect);
    let cursor = life.home.join(CURSOR);
    chmod(&cursor, 0o444);
    let said = life.no(&["--uninstall"]);
    assert!(said.contains("Cursor still has its Zack entry."), "{said}");
    assert!(life.home.join(APP).exists() && life.home.join(COMMAND).exists());
    chmod(&cursor, 0o644);
    // So does an app in a folder that cannot be changed.
    let apps = life.home.join("apps");
    chmod(&apps, 0o555);
    let said = life.no(&["--uninstall"]);
    assert!(said.contains(APP), "{said}");
    assert!(life.home.join(APP).join("Contents/Info.plist").exists());
    chmod(&apps, 0o755);
    life.ok(&["--uninstall"]);
    assert_eq!(life.left(), [".cursor", CURSOR]);

    // And the command in one. It is not gone, so nobody says that it is.
    for system in ["Linux", "Darwin"] {
        let mut life = Life::new(system, &[]);
        life.ok(&[]);
        let bin = life.home.join(".local/bin");
        chmod(&bin, 0o555);
        let said = life.no(&["--uninstall"]);
        assert!(said.contains(COMMAND), "{said}");
        assert!(!said.contains("Zack is removed"), "{said}");
        // The link still leads to its app, so the second try needs no new installation.
        assert!(life.home.join(COMMAND).exists(), "{said}");
        chmod(&bin, 0o755);
        life.ok(&["--uninstall"]);
        assert!(life.left().is_empty(), "{:?}", life.left());
    }
}

/// The app takes away what only it knows. What it says about that reaches the person, and as long as
/// it fails everything is there for another try.
#[test]
fn the_app_says_what_stays_and_why_it_cannot_go() {
    let mut life = Life::new("Linux", &[]);
    life.ok(&[]);
    let before = super::home::tree(&life.home);
    let refuse = life.home.join("refuse");
    fs::write(
        &refuse,
        "zack-app: Zack is being installed or removed already\n",
    )
    .unwrap();
    let said = life.no(&["--uninstall"]);
    assert!(said.contains("removed already"), "{said}");
    assert!(!said.contains("Zack is removed"), "{said}");
    fs::remove_file(&refuse).unwrap();
    let after = super::home::tree(&life.home);
    for path in [COMMAND, VIEWER, ".config/zack/receipt.json"] {
        assert!(life.home.join(path).exists(), "{path}");
        assert!(before.contains_key(path) && after.contains_key(path));
    }
    // A menu entry that the person changed.
    let says = life.home.join("says");
    fs::write(
        &says,
        "Your own version of the menu entry stays\nThe app is gone.\n",
    )
    .unwrap();
    let said = life.ok(&["--uninstall"]);
    assert!(said.contains("menu entry stays\n"), "{said}");
    assert!(!said.contains("The app is gone"), "{said}");
    assert!(!said.contains("Zack is removed"), "{said}");
    assert!(said.ends_with("What is named above stays\n"), "{said}");
    fs::remove_file(&says).unwrap();
    assert!(life.left().is_empty(), "{:?}", life.left());
}

#[test]
fn an_app_that_cannot_be_unpacked_says_why() {
    let mut life = Life::new("Darwin", &[]);
    let full = life.home.join("full");
    fs::write(&full, "").unwrap();
    let said = life.no(&[]);
    assert!(
        said.contains("could not be unpacked. ditto: No space left"),
        "{said}"
    );
    fs::remove_file(&full).unwrap();
    assert!(life.left().is_empty(), "{:?}", life.left());
}

/// Without its program nobody can take the rest of the app away.
#[test]
fn an_app_without_its_program_is_not_called_removed() {
    let mut life = Life::new("Linux", &[]);
    life.ok(&[]);
    let program = fs::read_link(life.home.join(VIEWER)).unwrap();
    let root = program.ancestors().nth(2).unwrap();
    let list = |links: serde_json::Value| {
        serde_json::json!({ "product": "io.github.duozokker.zack", "root": root,
            "files": { "bin/zack-app": "0" }, "links": links })
        .to_string()
    };
    fs::write(root.join("zack-files.json"), list(serde_json::json!({}))).unwrap();
    fs::remove_file(&program).unwrap();
    let said = life.no(&["--uninstall"]);
    assert!(said.contains("Install Zack again"), "{said}");
    life.ok(&[]);
    life.ok(&["--uninstall"]);
    assert!(life.left().is_empty(), "{:?}", life.left());
}

/// A link of the same name to the same place was made by somebody, unless a list says that it is ours.
#[test]
fn a_link_to_the_app_that_was_there_before_is_not_zacks() {
    for listed in [false, true] {
        let mut life = Life::new("Linux", &[]);
        let (link, root) = (
            life.home.join(VIEWER),
            life.home.join(".local/lib/zack-app/app"),
        );
        let program = root.join("bin/zack-app");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(&program, &link).unwrap();
        if listed {
            // Somebody installed the app by hand.
            fs::create_dir_all(&root).unwrap();
            let list = serde_json::json!({ "product": "io.github.duozokker.zack", "root": root,
                "files": {}, "links": { link.to_str().unwrap(): program } });
            fs::write(root.join("zack-files.json"), list.to_string()).unwrap();
            life.ok(&[]);
            life.ok(&["--uninstall"]);
            assert!(!link.is_symlink());
            continue;
        }
        let said = life.no(&[]);
        assert!(
            said.contains(VIEWER) && said.contains("Move it away"),
            "{said}"
        );
        assert_eq!(fs::read_link(&link).unwrap(), program);
        assert_eq!(life.left(), [".local", ".local/bin", VIEWER]);
    }
}

/// Stopped after the command went and before the list did.
#[test]
fn a_list_without_its_command_is_finished_by_one_more_install() {
    for system in ["Linux", "Darwin"] {
        let mut life = Life::new(system, &[]);
        life.ok(&[]);
        fs::remove_file(life.home.join(COMMAND)).unwrap();
        let before = super::home::tree(&life.home);
        let said = life.no(&["--uninstall"]);
        assert!(said.contains("Run the install line once, then"), "{said}");
        assert_eq!(super::home::tree(&life.home), before);
        life.ok(&[]);
        life.ok(&["--uninstall"]);
        assert!(life.left().is_empty(), "{:?}", life.left());
    }
}

/// Nothing but these is left, and no list. Both kinds start Zack again after the next sign-in.
#[test]
fn a_listener_without_a_list_is_named_with_the_way_to_stop_it() {
    for (file, line) in [
        (
            ".config/systemd/user/zack-local-12345678.service",
            "systemctl --user disable --now zack-local-12345678.service",
        ),
        (
            "Library/LaunchAgents/io.github.duozokker.zack.listener.test-00000001.plist",
            "/io.github.duozokker.zack.listener.test-00000001\n",
        ),
    ] {
        let mut life = Life::new("Linux", &[(file, "x".into())]);
        let said = life.no(&["--uninstall"]);
        assert!(said.contains(file) && said.contains(line), "{said}");
        assert!(life.home.join(file).exists());
    }
}

/// A list of a later version, half of one, or one with more in it than this version knows.
#[test]
fn a_list_that_is_not_understood_changes_nothing() {
    let mut life = Life::new("Linux", &[]);
    life.ok(&[]);
    let path = life.home.join(".config/zack/receipt.json");
    let whole: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let change = |name: &str, value: serde_json::Value| {
        let mut list = whole.clone();
        list[name] = value;
        list.to_string()
    };
    let files = serde_json::json!({ "files": whole["files"] }).to_string();
    let mut unversioned = whole.clone();
    unversioned.as_object_mut().unwrap().remove("version");
    for (text, why) in [
        (change("version", 99.into()), "Update Zack first"),
        (change("future", "x".into()), "unknown field"),
        (change("files", ().into()), "invalid type"),
        (unversioned.to_string(), "missing field"),
        (files, "missing field"),
        ("{".into(), "EOF"),
    ] {
        fs::write(&path, text).unwrap();
        let before = super::home::tree(&life.home);
        life.no(&["--uninstall"]);
        life.no(&[]);
        life.said.clear();
        assert!(!life.zack(&["setup", "uninstall", "--data", "none"]));
        assert!(life.said.contains(why), "{}", life.said);
        assert_eq!(super::home::tree(&life.home), before);
    }
    fs::write(&path, serde_json::to_string_pretty(&whole).unwrap()).unwrap();
    life.ok(&["--uninstall"]);
    assert!(life.left().is_empty(), "{:?}", life.left());
}

#[test]
fn two_installs_at_once_and_one_that_died_leave_one_whole_app() {
    let mut life = Life::new("Darwin", &[]);
    life.ok(&[]);
    let whole = super::home::tree(&life.home);
    let mut second = Life {
        said: String::new(),
        story: String::new(),
        own: Default::default(),
        edited: vec![],
        wrong: vec![],
        home: life.home.clone(),
        ..life
    };
    std::thread::scope(|scope| {
        scope.spawn(|| second.ok(&[]));
        life.ok(&[]);
    });
    std::mem::forget(second);
    assert_eq!(super::home::tree(&life.home), whole);

    // The other one stopped where the old app is away and the new one is not there yet.
    let staging = life.home.join("apps/.zack-new-1");
    fs::create_dir(&staging).unwrap();
    fs::rename(life.home.join(APP), staging.join("old.app")).unwrap();
    let list = life.read(".config/zack/receipt.json");
    let other = life.home.join(".local/bin/.zack.0.tmp");
    fs::write(&other, "half of a comm").unwrap();
    let noted = format!(
        "\"unfinished\": [\"{}\",\"{}\"]",
        staging.display(),
        other.display()
    );
    let list = list.replace("\"unfinished\": []", &noted);
    fs::write(life.home.join(".config/zack/receipt.json"), list).unwrap();
    life.ok(&[]);
    assert_eq!(super::home::tree(&life.home), whole);
    life.ok(&["--uninstall"]);
    assert!(life.left().is_empty(), "{:?}", life.left());
}

/// Stopped for real, in the middle of writing the command. No name is a guess: the list has it.
#[test]
fn half_of_a_file_is_on_the_list_before_it_is_on_the_disk() {
    for again in [&[][..], &["--uninstall"]] {
        let mut life = Life::new("Linux", &[]);
        let big = life.home.with_extension("big");
        fs::write(&big, vec![b'x'; 1 << 20]).unwrap();
        // The system ends a program that writes a longer file than this.
        let line = "ulimit -f 64; exec \"$0\" setup install \"$1\" --bin \"$HOME/.local/bin\" \
                    --apps \"$HOME/apps\" --shell \"$HOME/.profile\" --origin http://127.0.0.1:1";
        let zack = env!("CARGO_BIN_EXE_zack");
        let ended = life.run(Command::new("sh").args(["-c", line, zack]).arg(&big));
        fs::remove_file(&big).unwrap();
        assert!(!ended);
        let half = life.left().into_iter().find(|p| p.ends_with(".tmp"));
        let half = half.unwrap_or_else(|| panic!("{}", life.story));
        assert!(life.read(".config/zack/receipt.json").contains(&half));
        if again.is_empty() {
            life.ok(again);
        } else {
            assert!(life.no(again).contains("Run the install line once"));
            life.ok(&[]);
        }
        assert!(!life.home.join(&half).exists(), "{}", life.story);
        life.ok(&["--uninstall"]);
        assert!(life.left().is_empty(), "{:?}", life.left());
    }
}

/// Some computers have the home folders on another disk, behind a link.
#[test]
fn a_home_behind_a_link_is_a_home() {
    let mut life = Life::new("Linux", &[(".profile", "export EDITOR=vi\n".into())]);
    let real = life.home.with_extension("real");
    let before = super::home::tree(&life.home);
    fs::rename(&life.home, &real).unwrap();
    symlink(&real, &life.home).unwrap();
    life.ok(&[]);
    life.ok(&["--uninstall"]);
    let after = super::home::tree(&real);
    let link = life.home.is_symlink();
    fs::remove_dir_all(&real).unwrap();
    assert_eq!(after, before);
    assert!(link);
}

/// A folder where the command should be is somebody else's, also behind a link.
#[test]
fn a_folder_with_the_name_of_the_command_stops_the_install() {
    for (system, place) in [("Linux", COMMAND), ("Linux", VIEWER), ("Darwin", COMMAND)] {
        for link in [false, true] {
            let mine = if link { "mine" } else { place };
            let notes: &'static str = format!("{mine}/notes").leak();
            let mut life = Life::new(system, &[(notes, "keep".into())]);
            let place = life.home.join(place);
            if link {
                fs::create_dir_all(place.parent().unwrap()).unwrap();
                symlink(life.home.join("mine"), &place).unwrap();
            }
            let before = super::home::tree(&life.home);
            let said = life.no(&[]);
            let why = format!("{} is not from this installer, so nothing", place.display());
            assert!(said.contains(&why), "{said}");
            assert_eq!(super::home::tree(&life.home), before);
            life.no(&["--uninstall"]);
            assert_eq!(life.read(notes), "keep");
            assert_eq!(place.is_symlink(), link);
        }
    }
}

/// Somebody dragged the app out of its disk image before. It is updated as long as its seal is
/// whole. With one more file in it, it goes to the trash as it is, also when the installer put it there.
#[test]
fn an_app_from_the_disk_image_is_replaced_and_a_changed_one_can_come_back() {
    let info: &'static str = "apps/Zack.app/Contents/Info.plist";
    let mut life = Life::new("Darwin", &[(info, plist("io.github.duozokker.zack"))]);
    let app = life.home.join(APP);
    seal(&app);
    let said = life.ok(&[]);
    assert!(app.join("Contents/MacOS/zack-app").exists());
    assert!(!said.contains("Trash"), "{said}");

    let whole = super::home::tree(&app);
    let notes = app.join("Contents/notes.txt");
    fs::write(&notes, "mine").unwrap();
    let before = super::home::tree(&app);
    let said = life.ok(&[]);
    assert!(
        said.contains("1 older copy of Zack is in the Trash."),
        "{said}"
    );
    assert_eq!(super::home::tree(&app), whole);
    assert_eq!(
        super::home::tree(&life.home.join(".Trash/Zack.app")),
        before
    );
    // Whoever takes Zack away keeps such an app.
    fs::write(&notes, "mine").unwrap();
    let said = life.ok(&["--uninstall"]);
    assert!(said.contains(APP), "{said}");
    assert_eq!(super::home::tree(&app), before);

    // Now another app has its name.
    fs::remove_dir_all(&app).unwrap();
    fs::create_dir_all(app.join("Contents")).unwrap();
    fs::write(life.home.join(info), plist("org.example")).unwrap();
    seal(&app);
    let said = life.no(&[]);
    assert!(said.contains("is another app"), "{said}");
    assert!(life.home.join(info).exists());
}

const PROGRAM: &str = "\x7fELF X-Zack-Proof";
fn version_1() -> String {
    let more = "<key>CFBundleExecutable</key><string>zack-desktop</string>\n</dict>";
    plist("io.github.duozokker.zack").replace("</dict>", more)
}
/// Copies of two earlier versions in all the places where people had them.
fn earlier(system: &str) -> Vec<(&'static str, String)> {
    let mut all = vec![
        ("Downloads/zack-v2-0.1.0/zack", PROGRAM.into()),
        ("Downloads/zack-v2-0.1.0/zack-app", PROGRAM.into()),
        (COMMAND, PROGRAM.into()),
        // These are somebody's.
        ("Downloads/zack/.git/HEAD", "ref".into()),
        ("Downloads/zack/target/release/zack-app", PROGRAM.into()),
        ("Downloads/Zack notes.txt", "mine".into()),
        (".config/zack/config.json", "{}".into()),
    ];
    if system == "Darwin" {
        let info = |at: &str| -> &'static str { format!("{at}/Contents/Info.plist").leak() };
        for place in [
            APP,
            "Applications/Zack.app",
            "Downloads/Zack-0.6.1/Zack.app",
        ] {
            all.push((info(place), version_1()));
        }
        all.push((info("Desktop/Zack.app"), plist("org.example")));
    } else {
        all.push(("Downloads/Zack/zack-desktop", PROGRAM.into()));
        all.push(("Downloads/Zack/LICENSE", "MIT".into()));
        all.push((VIEWER, PROGRAM.into()));
        let entry = "[Desktop Entry]\nName=Zack\nExec=zack-desktop %u\n";
        all.push((
            ".local/share/applications/io.github.duozokker.zack.desktop",
            entry.into(),
        ));
        all.push((".config/autostart/zack.desktop", entry.into()));
    }
    all
}
#[test]
fn after_an_install_there_is_one_zack_and_the_older_ones_are_in_the_trash() {
    for system in ["Linux", "Darwin"] {
        let mut life = Life::new(system, &earlier(system));
        let mine: Vec<_> = earlier(system)
            .into_iter()
            .filter(|(path, _)| {
                let theirs = [
                    "Downloads/zack/",
                    "Desktop/",
                    "Downloads/Zack notes",
                    ".config/zack/",
                ];
                theirs.iter().any(|dir| path.starts_with(dir))
            })
            .collect();
        let said = life.ok(&[]);
        let n = if system == "Darwin" { 5 } else { 4 };
        assert!(
            said.contains(&format!("{n} older copies of Zack are in the Trash.\n")),
            "{said}"
        );
        for (path, text) in &mine {
            assert_eq!(life.read(path), *text, "{path}");
        }
        assert!(!life.home.join("Downloads/zack-v2-0.1.0").exists());
        let command = fs::read_link(life.home.join(COMMAND)).unwrap();
        let (trash, all) = if system == "Darwin" {
            assert!(command.starts_with(life.home.join(APP)));
            assert!(life.home.join(APP).join("Contents/MacOS/zack-app").exists());
            assert!(!life.home.join("Applications/Zack.app").exists());
            assert!(said.contains("Desktop/Zack.app is another app"), "{said}");
            (".Trash", 5)
        } else {
            assert!(command.starts_with(life.home.join(".local/lib")));
            assert!(!life.home.join("Downloads/Zack").exists());
            let menu = ".local/share/applications/io.github.duozokker.zack.desktop";
            assert!(!life.home.join(menu).exists(), "the new app writes its own");
            let start = life.read(".config/autostart/zack.desktop");
            assert!(
                start.contains(".local/lib/zack-app/app/bin/zack-app %u"),
                "{start}"
            );
            (".local/share/Trash/files", 5)
        };
        assert_eq!(fs::read_dir(life.home.join(trash)).unwrap().count(), all);
        // The second time there is nothing to do and nothing to say.
        let once = super::home::tree(&life.home);
        let said = life.ok(&[]);
        assert!(
            !said.contains("older") && !said.contains("another app"),
            "{said}"
        );
        assert_eq!(super::home::tree(&life.home), once);
        life.ok(&["--uninstall"]);
        for (path, text) in &mine {
            assert_eq!(life.read(path), *text, "{path}");
        }
    }
}

/// A server without a desktop. Nobody ever looks into a trash there.
#[test]
fn without_a_trash_an_older_zack_is_kept_in_the_folder_of_zack() {
    let mut life = Life::new("Linux", &earlier("Linux"));
    fs::write(life.home.join("no-screen"), "").unwrap();
    let old = super::home::tree(&life.home.join("Downloads/zack-v2-0.1.0"));
    let said = life.ok(&[]);
    assert!(
        said.contains("4 older copies of Zack are in /") && said.contains("/v1-backup.\n"),
        "{said}"
    );
    let kept = life.home.join(".config/zack/v1-backup/zack-v2-0.1.0");
    assert_eq!(super::home::tree(&kept), old);
    assert!(!life.home.join(".local/share/Trash").exists());
}

/// macOS would ask the person whether this terminal may look into Downloads.
#[test]
fn where_macos_would_ask_nothing_is_touched_and_the_copy_is_named() {
    let mut life = Life::new("Darwin", &earlier("Darwin"));
    fs::write(life.home.join("ask"), "").unwrap();
    let before = super::home::tree(&life.home.join("Downloads"));
    let said = life.ok(&[]);
    assert!(
        said.contains("3 older copies of Zack are in the Trash."),
        "{said}"
    );
    let at = life.home.join("Downloads/Zack-0.6.1/Zack.app");
    let line = format!("because macOS would ask you first: {}.", at.display());
    assert!(said.contains(&line), "{said}");
    assert_eq!(super::home::tree(&life.home.join("Downloads")), before);
}

/// Somebody else looks after this computer. In the proper place nothing new can be installed then,
/// and everywhere else the install goes on.
#[test]
fn a_copy_that_macos_does_not_let_go_is_named() {
    let mut life = Life::new("Darwin", &earlier("Darwin"));
    fs::write(life.home.join("locked"), "").unwrap();
    let before = super::home::tree(&life.home.join("apps"));
    let said = life.no(&[]);
    assert!(
        said.contains("You have no permission. Move it to the Trash, then"),
        "{said}"
    );
    assert_eq!(super::home::tree(&life.home.join("apps")), before);
    fs::remove_dir_all(life.home.join(APP)).unwrap();
    fs::remove_file(life.home.join(COMMAND)).unwrap();
    let said = life.ok(&[]);
    let at = life.home.join("Applications/Zack.app");
    let line = format!("still in {}: You have no permission. Move", at.display());
    assert!(
        said.contains(&line) && !said.contains("in the Trash."),
        "{said}"
    );
}

/// A new folder in the old place is an app that the system does not know yet, and a running one loses
/// its files. So only another version is swapped, or one that lost a mode.
#[test]
fn the_same_app_stays_where_it_is() {
    let mut life = Life::new("Darwin", &[]);
    let said = life.ok(&[]);
    // This system has no such tool. That is said and stops nothing.
    assert!(
        said.contains("until you open the app once. lsregister: "),
        "{said}"
    );
    let app = life.home.join(APP);
    let place = || fs::metadata(&app).unwrap().ino();
    let (first, whole) = (place(), super::home::tree(&app));
    life.ok(&[]);
    assert_eq!(place(), first);

    chmod(&app.join("Contents/MacOS/zack-app"), 0o644);
    life.ok(&[]);
    assert_ne!(place(), first);
    assert_eq!(super::home::tree(&app), whole);
    life.ok(&["--uninstall"]);
    assert!(life.left().is_empty(), "{:?}", life.left());
}

/// A whole app takes a while to delete. Whoever is stopped halfway has no half app in its place,
/// and the next run finishes without asking who changed it.
#[test]
fn half_of_a_deleted_app_is_finished_by_the_next_run() {
    for update in [false, true] {
        let mut life = Life::new("Darwin", &[]);
        life.ok(&[]);
        let app = life.home.join(APP);
        let locked = |at: &Path| at.join("Contents/Resources");
        // The same app would stay where it is.
        chmod(&app.join("Contents/MacOS/zack-app"), 0o644);
        // This folder cannot be emptied, so the deletion stops there.
        chmod(&locked(&app), 0o555);
        let args = if update { &[][..] } else { &["--uninstall"] };
        let done = life.script(args);
        assert_eq!(done, update, "{}", life.story);
        let apps = fs::read_dir(life.home.join("apps")).unwrap();
        let rest = apps.map(|e| e.unwrap().path());
        let rest = rest.into_iter().find(|p| *p != app).unwrap();
        assert_eq!(app.exists(), update);
        assert!(rest.join("over.app").exists());
        assert!(
            life.read(".config/zack/receipt.json")
                .contains(rest.to_str().unwrap())
        );
        if !update {
            assert!(life.said.contains(rest.to_str().unwrap()), "{}", life.said);
        }
        chmod(&locked(&rest.join("over.app")), 0o755);
        life.ok(&[]);
        assert!(!rest.exists() && app.join("Contents/Info.plist").exists());
        life.ok(&["--uninstall"]);
        assert!(life.left().is_empty(), "{:?}", life.left());
    }
}

/// The shell profile that the installer made is the person's as soon as it is anywhere else.
#[test]
fn an_empty_profile_goes_only_where_the_installer_made_it() {
    for (system, name) in [("Linux", ".profile"), ("Darwin", ".zprofile")] {
        for case in ["untouched", "moved", "back", "linked", "own"] {
            for again in [false, true] {
                let what = format!("{system}, {case}, installed again: {again}");
                let mut life = Life::new(system, &[]);
                life.ok(&[]);
                let (at, other) = (life.home.join(name), life.home.join("dot"));
                match case {
                    "moved" | "back" => fs::rename(&at, &other).unwrap(),
                    "linked" | "own" => {
                        fs::remove_file(&at).unwrap();
                        let empty = if case == "own" { &at } else { &other };
                        fs::write(empty, "").unwrap();
                        chmod(empty, 0o640);
                    }
                    _ => {}
                }
                if other.exists() {
                    symlink("dot", &at).unwrap();
                }
                if case == "back" {
                    life.ok(&[]);
                    fs::remove_file(&at).unwrap();
                    fs::rename(&other, &at).unwrap();
                }
                if again {
                    life.ok(&[]);
                }
                life.ok(&["--uninstall"]);
                // Back in its place it is the file of the list again.
                let gone = matches!(case, "untouched" | "back");
                assert_eq!(at.exists(), !gone, "{what}");
                if at.exists() {
                    assert_eq!(fs::read(&at).unwrap(), b"", "{what}");
                }
                let link = matches!(case, "moved" | "linked");
                assert_eq!(at.is_symlink(), link, "{what}");
            }
        }
    }
}

/// The list has the other place, so the line is not ours to take.
#[test]
fn a_line_in_a_profile_that_was_moved_is_named() {
    let files = [
        (".profile", "-> dot/profile".into()),
        ("dot/profile", "a\n".into()),
    ];
    let mut life = Life::new("Linux", &files);
    life.ok(&[]);
    let at = life.home.join(".profile");
    fs::remove_file(&at).unwrap();
    fs::rename(life.home.join("dot/profile"), &at).unwrap();
    let before = life.read(".profile");
    let said = life.ok(&["--uninstall"]);
    let line = format!("{} was moved, so the line", at.display());
    assert!(said.contains(&line), "{said}");
    assert_eq!(life.read(".profile"), before);
}

/// The files of agents came back from a backup, and nothing else of Zack did. A command from the
/// release looks into them. Without one the script says what nobody checked.
#[test]
fn agents_that_start_zack_are_named_without_a_command_and_a_list() {
    let exe = "/home/x/.local/bin/zack";
    let args = ["mcp", "--code", "--profile", "example-01234567"];
    let entry = |file: &str| {
        let one = serde_json::json!({ "command": exe, "args": args });
        let all: Vec<&str> = [exe].into_iter().chain(args).collect();
        let text = match file {
            CODEX => format!("[mcp_servers.zack]\ncommand = {exe:?}\nargs = {args:?}\n"),
            HERMES => format!("mcp_servers:\n  zack:\n    command: {exe}\n    args: {args:?}\n"),
            f if f.contains("opencode") => {
                let one = serde_json::json!({"type":"local","enabled":true,"command":all});
                format!("// personal\n{}\n", serde_json::json!({"mcp":{"zack":one}}))
            }
            _ => format!("{}\n", serde_json::json!({"mcpServers":{"zack":one}})),
        };
        format!("\u{feff}{}", text.replace('\n', "\r\n"))
    };
    let raw = concat!(env!("CARGO_MANIFEST_DIR"), "/../zack-server/src/install.sh");
    for system in ["Linux", "Darwin"] {
        let files = CLIENTS.map(|f| (f, entry(f)));
        let mut life = Life::new(system, &files);
        for (n, file) in CLIENTS.into_iter().enumerate() {
            let to = life.home.join(format!("dot-{n}"));
            fs::rename(life.home.join(file), &to).unwrap();
            symlink(&to, life.home.join(file)).unwrap();
        }
        let before = super::home::tree(&life.home);
        let checked = life.no(&["--uninstall"]);
        life.said.clear();
        assert!(!life.run(Command::new("sh").args([raw, "--uninstall"])));
        for (said, has) in [
            (&checked, "Agents still start Zack"),
            (&life.said, "nobody checked them"),
        ] {
            assert!(
                said.contains(has) && !said.contains("Zack is removed"),
                "{said}"
            );
            for file in CLIENTS {
                let at = life.home.join(file).display().to_string();
                assert!(said.lines().any(|l| l.ends_with(&at)), "{file}: {said}");
            }
        }
        assert!(!checked.contains("nobody checked"), "{checked}");
        assert_eq!(super::home::tree(&life.home), before);

        // The word alone starts nothing, and nobody can tell with half of a file.
        let files = [
            (CURSOR, "{\"theme\": \"zack\"}".to_owned()),
            (OPENCODE, "{\"mcp\": {\"zack\": ".into()),
        ];
        let mut life = Life::new(system, &files);
        let said = life.no(&["--uninstall"]);
        assert!(said.contains("nobody can read"), "{said}");
        assert!(said.contains(OPENCODE) && !said.contains(CURSOR), "{said}");
        fs::remove_file(life.home.join(OPENCODE)).unwrap();
        let before = super::home::tree(&life.home);
        assert_eq!(life.ok(&["--uninstall"]), "Zack is removed\n");
        assert_eq!(super::home::tree(&life.home), before);
    }
}

/// The app for Linux replaces itself and writes that down in its own list. The installer's list still
/// has the first one.
#[test]
fn an_app_that_updated_itself_goes_and_a_changed_one_stays() {
    for case in ["updated", "changed", "changed after the update", "copied"] {
        let mut life = Life::new("Linux", &[]);
        life.ok(&[]);
        let program = fs::read_link(life.home.join(VIEWER)).unwrap();
        let root = program.ancestors().nth(2).unwrap();
        let mut bytes = fs::read(&program).unwrap();
        bytes.extend(b"# newer\n");
        fs::write(&program, &bytes).unwrap();
        if case != "changed" {
            let of = if case == "copied" {
                Path::new("/elsewhere")
            } else {
                root
            };
            let list = serde_json::json!({
                "product": "io.github.duozokker.zack",
                "root": of,
                "version": "9.9.9",
                "files": { "bin/zack-app": zack_cli::receipt::digest(&bytes) },
            });
            fs::write(root.join("zack-files.json"), list.to_string()).unwrap();
        }
        if case == "changed after the update" {
            bytes.extend(b"# mine\n");
            fs::write(&program, &bytes).unwrap();
        }
        let said = life.ok(&["--uninstall"]);
        let stays = format!("Your own version of the app stays in {}", program.display());
        assert_eq!(said.contains(&stays), case != "updated", "{case}: {said}");
        if case == "updated" {
            assert!(life.left().is_empty(), "{:?}", life.left());
        } else {
            assert_eq!(fs::read(&program).unwrap(), bytes, "{case}");
        }
    }
}

/// Agents and the listener start the link, which leads to the command of the app also after an
/// update. A command from before the app was a file, and it becomes the link.
#[test]
fn the_command_is_the_one_of_the_app() {
    let mut life = Life::new("Linux", &[(CURSOR, "{}".into())]);
    let bare = life.home.with_extension("bare");
    fs::copy(env!("CARGO_BIN_EXE_zack"), &bare).unwrap();
    let line = "exec \"$0\" setup install \"$0\" --bin \"$HOME/.local/bin\" --apps \"$HOME/apps\" \
                --shell \"$HOME/.profile\" --origin http://127.0.0.1:1";
    assert!(life.run(Command::new("sh").args(["-c", line]).arg(&bare)));
    let command = life.home.join(COMMAND);
    assert!(!command.is_symlink());
    life.ok(&[]);
    let program = fs::read_link(&command).unwrap();
    assert!(program.starts_with(life.home.join(".local/lib")));
    fs::rename(&bare, &program).unwrap();
    // Signs in with the command of the test, then the installed one looks after it.
    life.step(&Step::Connect);
    life.run(Command::new(&command).arg("doctor"));
    let entry: serde_json::Value = serde_json::from_str(&life.read(CURSOR)).unwrap();
    let entry = entry["mcpServers"]["zack"]["command"].as_str().unwrap();
    assert_eq!(Path::new(entry), command, "{}", life.story);
}
