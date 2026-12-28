//! One Zack on this computer. Finds the copies that earlier versions left, proves that they are
//! Zack, asks the open ones to quit and moves them to the trash. Texts, sign-ins and data stay.
//!
//! It looks at the places where people put apps, and asks the system for more. It never walks
//! through a disk, and where macOS would ask the person for access first, it does not look.
//! Everything that only one system can do is in `mac.rs` and `linux.rs`.
use crate::{
    adapters::Homes,
    commands, connect,
    dir::Dir,
    door::{is_there, trash, writable},
    error::{Error, Result},
    legacy::{self, KEPT},
    profile::Store,
    receipt::Receipt,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
use zack_proto::place::{APP_ID, LINUX_APP};

mod linux;
mod mac;

/// How long an open Zack has to save its text and leave.
const LEAVE: Duration = Duration::from_secs(10);
/// The names of the app's own program, in every version.
const APPS: [&str; 2] = ["zack-app", "zack-desktop"];
const COMMAND: &str = "zack";
/// Words that only a program of Zack has in it: every app since version 1, every native command and
/// app since 0.1.0, and the command of version 1.
const MARKS: [&str; 4] = [
    APP_ID,
    "ZACK_RESUME_UPDATE",
    "X-Zack-Proof",
    "__zack-request-hook",
];
/// What is in a package of Zack beside the programs.
const PACKED: [&str; 8] = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.txt",
    "OFL-GeistMono.txt",
    "OFL-InstrumentSans.txt",
    "io.github.duozokker.zack.png",
    "io.github.duozokker.zack.desktop",
    "zack-files.json",
    ".DS_Store",
];
/// What an update or an install of version 1 made beside the app, and forgot when it was stopped.
const HALF: [&str; 2] = [".zack-update-", ".zack-install."];
const HALVES: [&str; 14] = [
    "release.archive",
    "release.json",
    "ready",
    "resume.json",
    "previous",
    "finished",
    "update-failed",
    "finish-update",
    "Zack.zip",
    "unpacked",
    "previous.app",
    "failed.app",
    "Zack.app",
    ".DS_Store",
];

/// The value of a key in the property list of an app, if there is exactly one.
pub fn key(app: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let mut plain = String::new();
    let mut rest = &*text;
    while let Some((head, comment)) = rest.split_once("<!--") {
        plain += head;
        rest = comment.split_once("-->")?.1;
    }
    plain += rest;
    let key = format!("<key>{key}</key>");
    let (_, value) = plain.split_once(&key)?;
    if value.contains(&key) || plain.contains("<![CDATA[") {
        return None;
    }
    let value = value.trim_start().strip_prefix("<string>")?;
    Some(value.split_once("</string>")?.0.to_owned())
}
/// By its identifier. Some computers have one with another identifier, from before there was a
/// public one. That one is called Zack and starts a program that only Zack ever had.
pub fn is_app(app: &Path) -> bool {
    let is = |name: &str, of: &[&str]| key(app, name).is_some_and(|now| of.contains(&&*now));
    is("CFBundleIdentifier", &[APP_ID])
        || is("CFBundleName", &["Zack"]) && is("CFBundleExecutable", &APPS)
}
/// Version 1 had another program in the app.
pub fn is_version_1(app: &Path) -> bool {
    is_app(app) && key(app, "CFBundleExecutable").as_deref() == Some(APPS[1])
}
/// A program, or a script of version 1, with one of the `MARKS` in it.
fn is_program(file: &Path) -> bool {
    let named = |name: &str| APPS.contains(&name) || [COMMAND, "zack.mjs"].contains(&name);
    if !fs::symlink_metadata(file).is_ok_and(|m| m.is_file()) || !named(&name(file)) {
        return false;
    }
    let bytes = fs::read(file).unwrap_or_default();
    let starts = [
        &b"\x7fELF"[..],
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"#!",
    ];
    starts.iter().any(|s| bytes.starts_with(s)) && MARKS.iter().any(|m| has(&bytes, m.as_bytes()))
}
fn has(bytes: &[u8], word: &[u8]) -> bool {
    let mut rest = bytes;
    while let Some(at) = rest.iter().position(|b| *b == word[0]) {
        if rest[at..].starts_with(word) {
            return true;
        }
        rest = &rest[at + 1..];
    }
    false
}
fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
/// Without links on the way, also when nothing has this name yet.
fn real(path: &Path) -> PathBuf {
    let above = || Some(real(path.parent()?).join(path.file_name()?));
    let there = fs::canonicalize(path).ok();
    there.or_else(above).unwrap_or(path.into())
}
fn entries(dir: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = all.map(|e| e.path()).collect();
    all.sort();
    all
}
fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// A command `zack` that Zack put there, or a link to one.
fn is_command(path: &Path) -> bool {
    let Ok(to) = fs::canonicalize(path) else {
        // Version 1 is gone, and its link leads nowhere.
        return fs::read_link(path).is_ok_and(|to| name(&to) == "zack.mjs");
    };
    is_program(&to)
}
/// A folder with nothing in it but what Zack packed.
fn is_package(dir: &Path) -> bool {
    entries(dir).iter().all(|path| {
        let name = name(path);
        let picture = ["zack-app.png", "zack-app.svg"].contains(&&*name);
        match is_dir(path) {
            true if name.ends_with(".app") => is_app(path),
            true => is_package(path),
            false => PACKED.contains(&&*name) || picture || is_program(path),
        }
    })
}
/// The rest of an update that was cut short, with the names that version 1 gave.
fn is_half(dir: &Path) -> bool {
    let inside = entries(dir);
    let known = |p: &PathBuf| HALVES.contains(&&*name(p)) || name(p).starts_with("verified-");
    HALF.iter().any(|h| name(dir).starts_with(h)) && !inside.is_empty() && inside.iter().all(known)
}

/// What a run knows about the person and the Zack that stays.
pub struct Here {
    pub home: PathBuf,
    /// `Zack.app`, the folder of the app on Linux, or only the command.
    pub stays: PathBuf,
    /// The command that starts it.
    pub command: PathBuf,
}
impl Here {
    fn mac(&self) -> bool {
        self.stays.extension().is_some_and(|x| x == "app")
    }
    /// The Zack that this program belongs to, if it is where an installed one is. Not on a disk
    /// image, in Downloads or in a build.
    pub fn of(home: &Path) -> Option<Self> {
        let exe = fs::canonicalize(env::current_exe().ok()?).ok()?;
        Self::at(home, &exe, Path::new("/Applications"))
    }
    fn at(home: &Path, exe: &Path, all: &Path) -> Option<Self> {
        let home = fs::canonicalize(home).ok()?;
        let own = home.join("Applications");
        let app = exe.ancestors().nth(4).unwrap_or(exe);
        let here = |stays: &Path| Self {
            home: home.clone(),
            stays: stays.into(),
            command: exe.into(),
        };
        if exe.ends_with("Zack.app/Contents/Resources/bin/zack") {
            // With two of them, the one for everybody stays. It tidies up when it is opened.
            let other = all.join("Zack.app");
            let first = is_app(&other) && !is_version_1(&other);
            let proper = app.parent() == Some(all) || app.parent() == Some(&own) && !first;
            return proper.then(|| here(app));
        }
        let app = home.join(LINUX_APP);
        exe.starts_with(&app).then(|| here(&app))
    }
    /// A folder with source code, or what somebody built from it.
    fn is_source(&self, path: &Path) -> bool {
        let built = |c: Component| c.as_os_str() == "target";
        let marks = [".git", "Cargo.toml", "CACHEDIR.TAG"];
        path.components().any(built)
            || path
                .ancestors()
                .skip(1)
                .take_while(|dir| *dir != self.home && dir.starts_with(&self.home))
                .any(|dir| marks.iter().any(|mark| is_there(&dir.join(mark))))
    }
    /// Only what is the person's, or in the folder of apps. No other disk and no other home, no
    /// hidden folder, where caches and backups are, and not the Zack that stays.
    fn may_go(&self, path: &Path) -> bool {
        let Some(real) = fs::canonicalize(path.parent().unwrap_or(path)).ok() else {
            return false;
        };
        let real = real.join(name(path));
        let exe = env::current_exe().and_then(fs::canonicalize);
        let below = |dir: &Path| real.strip_prefix(dir).ok().map(Path::to_path_buf);
        let place = below(Path::new("/Applications"))
            .or_else(|| below(self.stays.parent().filter(|_| self.mac())?))
            .or_else(|| below(&self.home).filter(|rest| !rest.starts_with("Library")));
        let hidden = |c: Component| c.as_os_str().to_string_lossy().starts_with('.');
        let open = |rest: &Path| rest.parent().is_some_and(|p| !p.components().any(hidden));
        place.is_some_and(|rest| open(&rest))
            && !self.stays.starts_with(&real)
            && !real.starts_with(&self.stays)
            && !exe.is_ok_and(|exe| exe.starts_with(&real))
            && !self.is_source(&real)
    }
    /// Every copy below a folder. Only folders that are called Zack are opened.
    fn copies(&self, dir: &Path, deep: u8, out: &mut BTreeSet<PathBuf>) {
        for path in entries(dir) {
            let (name, folder) = (name(&path), is_dir(&path));
            let called = name.to_lowercase().starts_with("zack");
            if folder && name.ends_with(".app") {
                if called && is_app(&path) && self.may_go(&path) {
                    out.insert(path);
                }
            } else if folder && is_half(&path) && self.may_go(&path) {
                out.insert(path);
            } else if folder && called && deep > 0 && self.may_go(&path) {
                let mut inside = BTreeSet::new();
                self.copies(&path, deep - 1, &mut inside);
                self.copies(&path.join("bin"), 0, &mut inside);
                match !inside.is_empty() && is_package(&path) {
                    true => drop(out.insert(path)),
                    false => out.extend(inside),
                }
            } else if !folder && self.may_go(&path) && is_program(&path) {
                out.insert(path);
            }
        }
    }
    /// After `sudo` the PATH can lead into the home of somebody else.
    fn is_elsewhere(&self, dir: &Path) -> bool {
        let real = real(dir);
        let homes = self.home.parent().filter(|dir| dir.parent().is_some());
        let mut homes = homes
            .into_iter()
            .chain([Path::new("/home"), Path::new("/Users")]);
        !real.starts_with(&self.home) && homes.any(|homes| real.starts_with(homes))
    }
    /// The commands `zack` of this person, in the order in which a terminal looks for them.
    fn commands(&self) -> Vec<PathBuf> {
        let path = env::var_os("PATH").unwrap_or_default();
        let mut dirs: Vec<PathBuf> = env::split_paths(&path)
            .filter(|d| d.is_absolute())
            .collect();
        let usual = [
            ".local/bin",
            "bin",
            ".cargo/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".volta/bin",
        ];
        dirs.extend(usual.map(|dir| self.home.join(dir)));
        dirs.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
        let nodes = entries(&self.home.join(".nvm/versions/node"));
        dirs.extend(nodes.iter().map(|node| node.join("bin")));
        let mut seen = BTreeSet::new();
        dirs.retain(|dir| !self.is_elsewhere(dir) && seen.insert(real(dir)));
        dirs.iter().map(|dir| dir.join(COMMAND)).collect()
    }
    fn is_ours_now(&self, command: &Path) -> bool {
        let to = real(command);
        to.starts_with(&self.stays) || to == real(&self.command)
    }
    /// Whether an old command may go. One that leads into source code is somebody's work.
    fn is_old_command(&self, path: &Path) -> bool {
        let to = fs::canonicalize(path).unwrap_or_default();
        let bought = to.components().any(|c| c.as_os_str() == "node_modules");
        is_command(path) && (bought || !self.is_source(&to)) && !self.is_ours_now(path)
    }
}

/// One run, and what the person hears about it.
pub struct Tidy<'a> {
    here: Here,
    /// Zack's own folder, for a computer that has no trash.
    own: Option<&'a Dir>,
    gone: BTreeSet<PathBuf>,
    trashed: usize,
    kept: usize,
    /// What stays, and what the person can do about it.
    notes: Vec<String>,
    /// Things of others with the same name. Nobody needs to hear that every time.
    others: Vec<String>,
    /// Places that nobody looked at.
    closed: Vec<&'static str>,
    /// Another run may finish it.
    again: bool,
    /// The command of version 1 went, which was a script.
    script: bool,
}
impl<'a> Tidy<'a> {
    pub fn new(here: Here, own: Option<&'a Dir>) -> Self {
        let here = Here {
            home: real(&here.home),
            stays: real(&here.stays),
            command: here.command,
        };
        Self {
            here,
            own,
            gone: BTreeSet::new(),
            trashed: 0,
            kept: 0,
            notes: vec![],
            others: vec![],
            closed: vec![],
            again: false,
            script: false,
        }
    }
    /// Whether this is an old command or app of Zack that `clear` can move away.
    pub fn is_old(&self, path: &Path) -> bool {
        let program = is_program(path) && !self.here.is_source(path);
        self.here.is_old_command(path) || program || is_dir(path) && is_app(path)
    }
    /// Makes room for the Zack that stays. The error says why the old one is still there.
    pub fn clear(&mut self, path: &Path) -> Result<()> {
        let open = self.leave(&[path.into()]);
        if open.contains(path) {
            return Err(Error::invalid(format!(
                "An older Zack is still open: {}. Quit it, then run this again",
                path.display()
            )));
        }
        self.away(path).map_err(|why| {
            Error::invalid(format!(
                "An older Zack is still in {}: {why}. Move it to the Trash, then run this again",
                path.display()
            ))
        })
    }
    /// Everything else. Whatever does not work is named and stops nothing.
    pub fn rest(&mut self, receipt: Option<&Receipt>) {
        let mut found = self.find();
        let open = self.leave(&found);
        // Whoever quits takes the half of an update along.
        found.retain(|path| !open.contains(path) && is_there(path));
        for path in &open {
            self.again = true;
            self.notes.push(format!(
                "An older Zack is still open: {}. Quit it, then run zack doctor",
                path.display()
            ));
        }
        for path in found {
            if let Err(why) = self.away(&path) {
                self.notes.push(format!(
                    "An older Zack is still in {}: {why}. Move it to the Trash yourself",
                    path.display()
                ));
            }
        }
        self.commands(receipt);
        self.menu(receipt);
    }
    /// Before the new app writes its own entry in the menu. Only Linux has files for that.
    pub fn menu(&mut self, receipt: Option<&Receipt>) {
        if self.here.mac() {
            if !self.gone.is_empty() {
                mac::point(&self.here.stays, &self.gone);
            }
        } else if let Some(receipt) = receipt {
            for path in linux::menu(&self.here, &self.gone) {
                if let Err(why) = self.put(&path) {
                    let at = path.display();
                    let text = format!("The old menu entry is still in {at}: {why}");
                    self.notes.push(text);
                }
            }
            self.notes
                .extend(linux::login(&self.here, &self.gone, receipt));
        }
    }
    fn find(&mut self) -> Vec<PathBuf> {
        let home = &self.here.home;
        let mut found = BTreeSet::new();
        let mut places = vec![home.join("Applications")];
        let mut known = vec![];
        if self.here.mac() {
            places.push("/Applications".into());
            places.extend(self.here.stays.parent().map(Path::to_path_buf));
            let looked = mac::look(home);
            places.extend(looked.open);
            self.closed = looked.closed.iter().map(|(name, _)| *name).collect();
            // Of one that nobody may open, only the system can say what it is.
            let plain = |c: Component| {
                let name = c.as_os_str().to_string_lossy();
                name != "target" && !name.starts_with('.')
            };
            let closed = |p: &PathBuf| looked.closed.iter().any(|(_, dir)| p.starts_with(dir));
            known.extend(looked.named.into_iter().filter(|p| !closed(p)));
            for path in looked.known {
                match looked.closed.iter().find(|(_, dir)| path.starts_with(dir)) {
                    Some(_) if !path.components().all(plain) => {}
                    Some((place, _)) => self.notes.push(format!(
                        "An older Zack stays in {place}, because macOS would ask you first: {}. Move it to the Trash yourself",
                        path.display()
                    )),
                    None => known.push(path),
                }
            }
        } else {
            places.extend(linux::places(home));
        }
        for dir in places {
            self.here.copies(&dir, 2, &mut found);
            let other = dir.join("Zack.app");
            if is_dir(&other) && !is_app(&other) {
                self.others.push(format!(
                    "{} is another app with the name Zack, so it stays",
                    other.display()
                ));
            }
        }
        let known = known.into_iter().filter(|p| is_dir(p) && is_app(p));
        found.extend(known.filter(|p| self.here.may_go(p)));
        // Programs that somebody put among the commands.
        for command in self.here.commands() {
            let apps = APPS.map(|app| command.with_file_name(app));
            found.extend(apps.into_iter().filter(|p| self.here.is_old_command(p)));
        }
        let all = found.clone();
        let inside = |p: &PathBuf| p.ancestors().skip(1).any(|dir| all.contains(dir));
        found.retain(|p| !inside(p));
        // Links go last. By then it is clear whether what they lead to is a copy of its own.
        let mut found: Vec<PathBuf> = found.into_iter().collect();
        found.sort_by_key(|p| p.is_symlink());
        found
    }
    /// Asks what is open to quit and waits. Returns what did not.
    fn leave(&self, paths: &[PathBuf]) -> BTreeSet<PathBuf> {
        // macOS starts an app from Downloads in a copy that nobody sees.
        let copied = |program: &Path| {
            let app = program.ancestors().nth(3).unwrap_or(program);
            let hidden = |c: Component| c.as_os_str() == "AppTranslocation";
            app.components().any(hidden) && is_app(app)
        };
        let of = |program: &Path| {
            let own = paths.iter().filter(|p| program.starts_with(p)).cloned();
            let mut of: Vec<PathBuf> = own.collect();
            if of.is_empty() && copied(program) {
                let loose = |p: &&PathBuf| !p.starts_with("/Applications");
                of.extend(paths.iter().filter(loose).cloned());
            }
            of
        };
        let open = || {
            let all = if self.here.mac() {
                mac::running()
            } else {
                linux::running()
            };
            let mut open = BTreeMap::new();
            for (pid, program) in all {
                // The command works on from the trash. Whoever started it gets the new one next time.
                let of = match &*name(&program) {
                    COMMAND => vec![],
                    _ => of(&program),
                };
                if !of.is_empty() {
                    open.insert(pid, of);
                }
            }
            open
        };
        let mut now = open();
        if !now.is_empty() && self.here.mac() {
            mac::quit(now.keys());
            let until = Instant::now() + LEAVE;
            while !now.is_empty() && Instant::now() < until {
                sleep(Duration::from_millis(250));
                now = open();
            }
        }
        now.into_values().flatten().collect()
    }
    /// Moves a copy away and counts it. A link to another copy is none.
    fn away(&mut self, path: &Path) -> Result<(), String> {
        let led = path.is_symlink() && (self.led(path) || !is_command(path));
        let trash = self.put(path)?;
        if !led {
            *(if trash {
                &mut self.trashed
            } else {
                &mut self.kept
            }) += 1;
        }
        self.gone.insert(path.into());
        Ok(())
    }
    /// Whether this is a link to something that is gone since this run.
    fn led(&self, link: &Path) -> bool {
        let to = fs::read_link(link).map(|to| link.with_file_name("").join(to));
        to.is_ok_and(|to| {
            self.gone
                .iter()
                .any(|gone| real(&to).starts_with(real(gone)))
        })
    }
    /// `false`: there is no trash, so it is in Zack's own folder.
    fn put(&self, path: &Path) -> Result<bool, String> {
        if !path.parent().is_some_and(writable) {
            return Err("the folder cannot be changed".into());
        }
        let said = |e: std::io::Error| e.to_string();
        let done = match self.here.mac() {
            true => mac::trash(path)?,
            false => linux::trash(&self.here.home, path).map_err(said)?,
        };
        if !done {
            let own = self.own.ok_or("this computer has no trash")?;
            let dir = own.private_child(KEPT).map_err(|e| e.to_string())?;
            trash::keep(path, dir.path()).map_err(said)?;
        }
        Ok(done)
    }
    fn commands(&mut self, receipt: Option<&Receipt>) {
        let all = self.here.commands();
        let all: Vec<PathBuf> = all.into_iter().filter(|c| is_there(c)).collect();
        let on_path = env::var_os("PATH").unwrap_or_default();
        let on_path: Vec<PathBuf> = env::split_paths(&on_path).collect();
        let reached = |c: &PathBuf| on_path.iter().any(|dir| c.parent() == Some(dir));
        let mut new = all.iter().any(|c| self.here.is_ours_now(c));
        let found = all.iter().any(|c| reached(c) && self.here.is_ours_now(c));
        let mut first = true;
        for path in all {
            if self.here.is_ours_now(&path) {
                first = false;
            } else if self.here.is_old_command(&path) || self.led(&path) {
                self.script |= fs::read(&path).is_ok_and(|bytes| bytes.starts_with(b"#!"));
                match self.away(&path) {
                    // Whoever had a command has one afterwards.
                    Ok(()) if !new => {
                        let link = |r: &Receipt| r.link(&path, &self.here.command);
                        new = receipt.map(link).is_some_and(|done| done.is_ok());
                    }
                    Ok(()) => {}
                    Err(_) => self.notes.push(format!(
                        "An older zack command is still there. Remove it with: sudo rm '{}'",
                        path.display()
                    )),
                }
            } else if first && found && reached(&path) {
                let profile = if self.here.mac() {
                    "~/.zprofile"
                } else {
                    "~/.profile"
                };
                self.notes.push(format!(
                    "{} is another program and starts before Zack's own command. To change that, run: echo 'export PATH=\"$HOME/.local/bin:$PATH\"' >> {profile}",
                    path.display()
                ));
            }
        }
    }
    /// What the person hears. Nothing, when there was nothing.
    pub fn said(&self) -> Vec<String> {
        let copies = |n: usize, place: &str| match n {
            0 => None,
            1 => Some(format!("1 older copy of Zack is in {place}.")),
            n => Some(format!("{n} older copies of Zack are in {place}.")),
        };
        let own = self.own.map(|own| own.path().join(KEPT));
        let own = own.unwrap_or_default().display().to_string();
        let mut lines: Vec<String> = copies(self.trashed, "the Trash").into_iter().collect();
        lines.extend(copies(self.kept, &own));
        if !lines.is_empty() {
            lines.extend(self.others.iter().cloned());
        }
        lines.extend(self.notes.iter().cloned());
        lines
    }
}

/// `zack setup tidy`, for the app after its first start and after an update. `json`: for a program.
pub async fn run(homes: &Homes, json: bool) -> Result<()> {
    // From any other place this was no look, so the next start needs one.
    let mut said = (vec![], true);
    if let Some(here) = Here::of(&homes.home) {
        let store = Store::from_env_for_setup(&homes.home)?;
        let _lock = store.lock_clients().await?;
        let receipt = Receipt::of(&store)?;
        let mut tidy = Tidy::new(here, Some(store.home()));
        tidy.rest(Some(&receipt));
        tidy.forget(&receipt)?;
        if tidy.script {
            // The hooks of version 1 start that script. `zack connect` does the rest.
            legacy::clean(homes, &receipt);
        }
        said = (tidy.said(), tidy.again);
        if tidy.gone.is_empty() && !store.made().is_empty() {
            // Zack's folder came with this look and is not needed.
            connect::sweep(store.home())?;
            receipt.close()?;
        }
    }
    let (lines, again) = said;
    if json {
        let text = lines.join(" ");
        return commands::print_line(&json!({"text": text, "again": again}).to_string());
    }
    lines.iter().try_for_each(|line| commands::print_line(line))
}
/// The same for `zack doctor`, which also names what nobody looked at.
pub async fn doctor(home: &Path, store: &Store) -> Result<()> {
    let Some(here) = Here::of(home) else {
        return Ok(());
    };
    let _lock = store.lock_clients().await?;
    let receipt = Receipt::of(store)?;
    let mut tidy = Tidy::new(here, Some(store.home()));
    tidy.rest(Some(&receipt));
    tidy.forget(&receipt)?;
    let mut lines = tidy.said();
    if tidy.trashed + tidy.kept == 0 {
        lines.extend(tidy.others.iter().cloned());
    }
    if !tidy.closed.is_empty() {
        lines.push(format!(
            "Zack did not look for older copies in {}, because macOS would ask you first",
            tidy.closed.join(" and ")
        ));
    }
    lines.iter().try_for_each(|line| commands::print_line(line))
}
impl Tidy<'_> {
    /// An app or a command that is gone is no longer on the list.
    pub fn forget(&self, receipt: &Receipt) -> Result<()> {
        receipt.note(|list| {
            for path in self.gone.iter().filter(|path| !is_there(path)) {
                list.files.remove(path);
                list.links.remove(path);
            }
        })
    }
}

/// What a program of the system says, unless it takes too long.
fn answer(command: &mut Command, limit: Duration) -> Option<String> {
    let command = command.stdin(Stdio::null()).stderr(Stdio::null());
    let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).map(|_| text)
    });
    let until = Instant::now() + limit;
    let good = loop {
        match child.try_wait().ok()? {
            Some(status) => break status.success(),
            None if Instant::now() > until => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => sleep(Duration::from_millis(10)),
        }
    };
    let text = reader.join().ok()?.ok()?;
    good.then_some(text)
}

#[cfg(test)]
mod tests;
