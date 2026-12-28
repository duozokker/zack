use super::*;
use std::os::unix::fs::{PermissionsExt, symlink};

const V1: &str = "io.github.duozokker.zack";
fn plist(id: &str, name: &str, program: &str) -> String {
    let one = |key: &str, value: &str| format!("<key>{key}</key>\n\t<string>{value}</string>\n");
    [
        one("CFBundleIdentifier", id),
        one("CFBundleName", name),
        one("CFBundleExecutable", program),
    ]
    .concat()
}
/// A computer with nothing on it but what a test puts there.
struct Computer(PathBuf);
impl Drop for Computer {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl Computer {
    fn new() -> Self {
        let dir = env::temp_dir().join(format!("zack-tidy-{:08x}", rand::random::<u32>()));
        fs::create_dir_all(dir.join("home/.local/share/Trash")).unwrap();
        Self(fs::canonicalize(dir).unwrap())
    }
    fn at(&self, path: &str) -> PathBuf {
        self.0.join("home").join(path)
    }
    fn put(&self, path: &str, text: &str) -> PathBuf {
        let at = self.at(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, text).unwrap();
        fs::set_permissions(&at, fs::Permissions::from_mode(0o755)).unwrap();
        at
    }
    fn program(&self, path: &str) -> PathBuf {
        self.put(path, "\x7fELF ... X-Zack-Proof ...")
    }
    fn app(&self, path: &str, id: &str, name: &str, program: &str) -> PathBuf {
        self.put(
            &format!("{path}/Contents/Info.plist"),
            &plist(id, name, program),
        );
        self.at(path)
    }
    fn here(&self, mac: bool) -> Here {
        let (stays, inner) = match mac {
            true => ("Applications/Zack.app", "Contents/Resources/bin/zack"),
            false => (LINUX_APP, "bin/zack"),
        };
        Here {
            home: self.at(""),
            stays: self.at(stays),
            command: self.at(stays).join(inner),
        }
    }
    fn copies(&self, mac: bool, dir: &str) -> Vec<String> {
        let mut out = BTreeSet::new();
        let here = Tidy::new(self.here(mac), None).here;
        here.copies(&self.at(dir), 2, &mut out);
        let home = self.at("");
        let names = out.iter().map(|p| p.strip_prefix(&home).unwrap());
        names.map(|p| p.to_str().unwrap().to_owned()).collect()
    }
    /// What is in the trash, by name.
    fn trash(&self) -> Vec<String> {
        let all = entries(&self.at(".local/share/Trash/files"));
        all.iter().map(|p| name(p)).collect()
    }
}

#[test]
fn an_app_is_zack_by_its_identifier_or_by_name_and_program() {
    let pc = Computer::new();
    let id = |id: &str| format!("<key>CFBundleIdentifier</key>\n  <string>{id}</string>");
    for (text, ours) in [
        (id(APP_ID), true),
        (format!("<!-- a -->{}", id(APP_ID)), true),
        (id("io.github.duozokker.zack.notes"), false),
        (format!("{}<!--{}-->", id("org.example"), id(APP_ID)), false),
        (format!("{}{}", id("org.example"), id(APP_ID)), false),
        (format!("<key>Other</key><string>{APP_ID}</string>"), false),
        (APP_ID.into(), false),
        // An identifier from before there was a public one.
        (plist("org.example.old", "Zack", "zack-desktop"), true),
        (plist("org.example.old", "Zack", "zack-app"), true),
        // Neither the name nor the program is enough.
        (plist("org.example.game", "Zack", "game"), false),
        (plist("org.example", "Notes", "zack-app"), false),
    ] {
        pc.put("A.app/Contents/Info.plist", &text);
        assert_eq!(is_app(&pc.at("A.app")), ours, "{text}");
    }
}

#[test]
fn a_program_needs_the_name_the_kind_and_a_word_of_zack() {
    let pc = Computer::new();
    for (path, text, ours) in [
        ("zack", "\x7fELF X-Zack-Proof", true),
        ("zack-app", "\x7fELF XX-Zack-Proof", true),
        ("zack-desktop", "\x7fELF ZACK_RESUME_UPDATE", true),
        ("zack", "#!/usr/bin/env node\n__zack-request-hook", true),
        ("zack", "#!/bin/sh\necho mine", false),
        ("zack", "notes about X-Zack-Proof", false),
        ("zacky", "\x7fELF X-Zack-Proof", false),
    ] {
        assert_eq!(is_program(&pc.put(path, text)), ours, "{path}: {text}");
    }
}

#[test]
fn finds_every_copy_in_the_usual_places_and_nothing_else() {
    let pc = Computer::new();
    let app = |at: &str| pc.app(at, V1, "Zack", "zack-desktop");
    app("Applications/Zack.app");
    app("Downloads/Zack.app");
    app("Downloads/Zack 2.app");
    app("Downloads/Zack-0.6.1/Zack.app");
    app("Downloads/.zack-update-ab12/verified-x/Zack.app");
    pc.put("Downloads/.zack-update-ab12/resume.json", "{}");
    // Somebody keeps something in a folder with such a name.
    pc.put("Downloads/.zack-update-mine/notes.txt", "mine");
    pc.program("Downloads/zack-v2-0.1.0/zack");
    pc.program("Downloads/zack-v2-0.1.0/zack-app");
    // The folder has more in it, so only the program goes.
    pc.program("Downloads/zack-mixed/zack-app");
    pc.put("Downloads/zack-mixed/notes.txt", "mine");
    pc.app("Downloads/Zackary.app", "org.example", "Zackary", "z");
    pc.put("Downloads/Zack.zip", "PK");
    assert_eq!(
        pc.copies(true, "Downloads"),
        [
            "Downloads/.zack-update-ab12",
            "Downloads/Zack 2.app",
            "Downloads/Zack-0.6.1",
            "Downloads/Zack.app",
            "Downloads/zack-mixed/zack-app",
            "Downloads/zack-v2-0.1.0",
        ]
    );
    // That is the one that stays.
    assert!(pc.copies(true, "Applications").is_empty());
}

#[test]
fn source_code_builds_and_backups_are_never_touched() {
    let pc = Computer::new();
    for mark in [".git", "Cargo.toml", "CACHEDIR.TAG"] {
        pc.put(&format!("Downloads/zack/{mark}"), "x");
        pc.program("Downloads/zack/zack-app");
        pc.app("Downloads/zack/out/Zack.app", V1, "Zack", "zack-app");
        assert!(pc.copies(true, "Downloads").is_empty(), "{mark}");
        fs::remove_dir_all(pc.at("Downloads")).unwrap();
    }
    let here = Tidy::new(pc.here(true), None).here;
    for (path, may) in [
        ("Downloads/Zack.app", true),
        ("Games/Zack.app", true),
        ("work/target/release/Zack.app", false),
        ("Library/Caches/Zack.app", false),
        (".Trash/Zack.app", false),
        (".config/zack/v1-backup/Zack.app", false),
        // The Zack that stays, and what is in it.
        ("Applications/Zack.app", false),
        ("Applications/Zack.app/Contents/Zack.app", false),
    ] {
        let at = pc.app(path, V1, "Zack", "zack-app");
        assert_eq!(here.may_go(&at), may, "{path}");
    }
    // Another disk and the home of somebody else.
    for path in ["../backup/Zack.app", "../other/Applications/Zack.app"] {
        let at = pc.app(path, V1, "Zack", "zack-app");
        assert!(!here.may_go(&at), "{path}");
    }
}

#[test]
fn an_old_command_is_told_from_the_new_one_and_from_the_work_of_somebody() {
    let pc = Computer::new();
    let here = Tidy::new(pc.here(false), None).here;
    let link = |to: &str, at: &str| {
        fs::create_dir_all(pc.at(at).parent().unwrap()).unwrap();
        symlink(pc.at(to), pc.at(at)).unwrap();
        pc.at(at)
    };
    pc.program(&format!("{LINUX_APP}/bin/zack"));
    let new = link(&format!("{LINUX_APP}/bin/zack"), ".local/bin/zack");
    assert!(!here.is_old_command(&new) && here.is_ours_now(&new));
    let script = "#!/usr/bin/env node\n__zack-request-hook";
    // npm and a version manager that is a checkout itself.
    pc.put(".nvm/.git", "x");
    let module = ".nvm/versions/node/v24/lib/node_modules/@zack/cli/zack.mjs";
    pc.put(module, script);
    let npm = link(module, ".nvm/versions/node/v24/bin/zack");
    assert!(here.is_old_command(&npm));
    assert!(here.commands().contains(&npm));
    assert!(here.is_old_command(&pc.program(".cargo/bin/zack")));
    let dead = link("gone/zack.mjs", "bin/zack");
    assert!(here.is_old_command(&dead));
    pc.put("code/.git", "x");
    pc.put("code/zack.mjs", script);
    let work = link("code/zack.mjs", ".bun/bin/zack");
    assert!(!here.is_old_command(&work));
    // The PATH of somebody else.
    for (dir, theirs) in [
        ("../other/.local/bin", true),
        (".local/bin", false),
        ("/home/other/bin", true),
        ("/Users/other/bin", true),
        ("/usr/local/bin", false),
    ] {
        assert_eq!(here.is_elsewhere(&pc.at(dir)), theirs, "{dir}");
    }
    let other = pc.put(".volta/bin/zack", "#!/bin/sh\necho mine");
    assert!(!here.is_old_command(&other));
}

#[test]
fn copies_go_to_the_trash_and_can_come_back() {
    let pc = Computer::new();
    let mut tidy = Tidy::new(pc.here(false), None);
    for text in ["one", "two"] {
        let at = pc.program("Down loads/zack/zack");
        pc.put("Down loads/zack/LICENSE", text);
        assert_eq!(tidy.put(at.parent().unwrap()), Ok(true));
        assert!(!at.exists());
    }
    assert_eq!(pc.trash(), ["zack", "zack.2"]);
    let read = |p: &str| fs::read_to_string(pc.at(p)).unwrap();
    assert_eq!(read(".local/share/Trash/files/zack.2/LICENSE"), "two");
    let info = read(".local/share/Trash/info/zack.2.trashinfo");
    let from = pc.at("Down loads/zack");
    let from = from.to_str().unwrap().replace(' ', "%20");
    assert!(
        info.contains(&format!("\nPath={from}\nDeletionDate=20")),
        "{info}"
    );
    // A link to a copy that is gone is not one more copy.
    let copy = pc.program("Downloads/zack-1/zack");
    fs::create_dir_all(pc.at("bin")).unwrap();
    symlink(&copy, pc.at("bin/zack")).unwrap();
    tidy.away(copy.parent().unwrap()).unwrap();
    assert!(tidy.led(&pc.at("bin/zack")));
    tidy.away(&pc.at("bin/zack")).unwrap();
    assert_eq!(tidy.said(), ["1 older copy of Zack is in the Trash."]);
    tidy.away(&pc.program("bin/zack-app")).unwrap();
    assert_eq!(tidy.said(), ["2 older copies of Zack are in the Trash."]);
}

#[test]
fn a_program_that_runs_stays_and_the_command_does_not_count() {
    let pc = Computer::new();
    let (dir, sleep) = (pc.at("Downloads/zack-1"), "/usr/bin/sleep");
    fs::create_dir_all(&dir).unwrap();
    let mut open = vec![];
    for name in ["zack-app", "zack"] {
        fs::copy(sleep, dir.join(name)).unwrap();
        let mut run = Command::new(dir.join(name));
        run.arg("30");
        open.push(zack_proto::fork::patiently(|| run.spawn()).unwrap());
    }
    let tidy = Tidy::new(pc.here(false), None);
    let left = |path: &Path| tidy.leave(&[path.into()]);
    assert_eq!(left(&dir), [dir.clone()].into());
    assert!(left(&dir.join("zack")).is_empty());
    for mut one in open {
        one.kill().unwrap();
        one.wait().unwrap();
    }
    assert!(left(&dir).is_empty());
}

#[test]
fn old_entries_go_and_the_sign_in_starts_the_new_app() {
    let pc = Computer::new();
    let gone = BTreeSet::from([pc.at("Downloads/zack-1")]);
    let entry = |name: &str, exec: &str| format!("[Desktop Entry]\nName={name}\nExec={exec}\n");
    let moved = format!("\"{}\" %u", pc.at("Downloads/zack-1/zack-app").display());
    let menu = ".local/share/applications";
    pc.put(
        &format!("{menu}/a.desktop"),
        &entry("Zack", "zack-desktop %u"),
    );
    pc.put(&format!("{menu}/b.desktop"), &entry("Mine", &moved));
    pc.put(&format!("{menu}/c.desktop"), &entry("Zack", "zack-game"));
    pc.put(
        &format!("{menu}/d.desktop"),
        &entry("Other", "zack-desktop"),
    );
    let here = pc.here(false);
    let found = linux::menu(&here, &gone);
    let found: Vec<String> = found.iter().map(|p| name(p)).collect();
    assert_eq!(found, ["a.desktop", "b.desktop"]);
}

#[test]
fn only_a_zack_in_its_proper_place_tidies_up() {
    let pc = Computer::new();
    let (home, all) = (pc.at(""), pc.at("../all"));
    let inner = "Contents/Resources/bin/zack";
    let is = |exe: PathBuf| Here::at(&home, &exe, &all).is_some();
    let all_app = pc.app("../all/Zack.app", V1, "Zack", "zack-desktop");
    let own = pc.at("Applications/Zack.app").join(inner);
    assert!(is(all.join("Zack.app").join(inner)));
    assert!(is(own.clone()), "the other one is of version 1");
    // The one for everybody stays, and it tidies up itself.
    pc.app("../all/Zack.app", V1, "Zack", "zack-app");
    assert!(all_app.exists() && !is(own));
    for place in [
        "Downloads/Zack.app",
        "../volume/Zack.app",
        "work/target/Zack.app",
    ] {
        assert!(!is(pc.at(place).join(inner)), "{place}");
    }
    assert!(is(pc.at(LINUX_APP).join("bin/zack")));
    assert!(!is(pc.at("Downloads/Zack/bin/zack")));
    assert!(!is(pc.at("work/target/debug/zack")));
}

#[test]
fn a_system_that_does_not_answer_holds_nobody_up() {
    let start = Instant::now();
    let limit = Duration::from_millis(100);
    assert_eq!(answer(Command::new("sleep").arg("60"), limit), None);
    assert!(start.elapsed() < Duration::from_secs(30));
    let said = answer(Command::new("echo").arg("yes"), Duration::from_secs(30));
    assert_eq!(said.as_deref(), Some("yes\n"));
}
