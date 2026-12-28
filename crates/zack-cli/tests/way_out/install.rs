//! What `install.sh` puts in its place with the real command, and how it takes that back.
use super::{
    CURSOR, chmod,
    home::{COMMAND, Life, Step, VIEWER, plist, seal},
    mode,
};
use std::{fs, os::unix::fs::symlink, path::Path, process::Command};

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
        chmod(&bin, 0o755);
        if system == "Linux" {
            life.ok(&["--uninstall"]);
        } else {
            // Its app is gone, so the link leads nowhere.
            life.no(&["--uninstall"]);
            life.ok(&[]);
            life.ok(&["--uninstall"]);
        }
        assert!(life.left().is_empty(), "{:?}", life.left());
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
    fs::write(&path, whole.to_string()).unwrap();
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
/// whole. One more file in it is the person's, also in an app that the installer put there.
#[test]
fn an_app_from_the_disk_image_is_replaced_and_a_changed_one_is_not() {
    let info: &'static str = "apps/Zack.app/Contents/Info.plist";
    let mut life = Life::new("Darwin", &[(info, plist("io.github.duozokker.zack"))]);
    let app = life.home.join(APP);
    seal(&app);
    life.ok(&[]);
    assert!(app.join("Contents/MacOS/zack-app").exists());

    let notes = app.join("Contents/notes.txt");
    fs::write(&notes, "mine").unwrap();
    let before = super::home::tree(&app);
    assert!(life.no(&[]).contains("was changed or is not whole"));
    assert_eq!(super::home::tree(&app), before);
    let said = life.ok(&["--uninstall"]);
    assert!(said.contains(APP), "{said}");
    assert_eq!(super::home::tree(&app), before);
    // The same without a list.
    assert!(life.no(&[]).contains("was changed or is not whole"));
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

/// A whole app takes a while to delete. Whoever is stopped halfway has no half app in its place,
/// and the next run finishes without asking who changed it.
#[test]
fn half_of_a_deleted_app_is_finished_by_the_next_run() {
    for update in [false, true] {
        let mut life = Life::new("Darwin", &[]);
        life.ok(&[]);
        let app = life.home.join(APP);
        let locked = |at: &Path| at.join("Contents/Resources");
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
