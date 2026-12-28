//! The part of `tidy.rs` that is different on a Linux desktop.
use super::{APPS, Here, answer, entries, name};
use crate::{
    adapters::Outcome,
    door::{Edit, Form, Rules, Spot, edit_file, trash::Desktop},
    receipt::Receipt,
};
use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

fn folder(home: &Path, name: &str, usual: &str) -> PathBuf {
    let set = env::var_os(name).map(PathBuf::from);
    set.filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(usual))
}
/// Where people unpack things. The names of these folders are in the person's language.
pub fn places(home: &Path) -> Vec<PathBuf> {
    let config = folder(home, "XDG_CONFIG_HOME", ".config");
    let list = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    let named = |key: &str, usual: &str| {
        let line = list.lines().find_map(|l| l.trim().strip_prefix(key));
        let dir = line.map(|l| {
            l.trim_matches('"')
                .replace("$HOME", &home.to_string_lossy())
        });
        let dir = dir.map(PathBuf::from).filter(|dir| dir.is_absolute());
        dir.unwrap_or_else(|| home.join(usual))
    };
    vec![
        named("XDG_DOWNLOAD_DIR=", "Downloads"),
        named("XDG_DESKTOP_DIR=", "Desktop"),
        home.join("opt"),
        home.to_path_buf(),
    ]
}
/// Every process of this person with its program.
pub fn running() -> Vec<(u32, PathBuf)> {
    let one = |dir: &PathBuf| {
        let pid = name(dir).parse().ok()?;
        Some((pid, fs::read_link(dir.join("exe")).ok()?))
    };
    entries(Path::new("/proc")).iter().filter_map(one).collect()
}
/// `false`: there is no desktop here, and so no trash.
pub fn trash(home: &Path, path: &Path) -> io::Result<bool> {
    let data = folder(home, "XDG_DATA_HOME", ".local/share");
    let screen = ["DISPLAY", "WAYLAND_DISPLAY"].map(env::var_os);
    let Some(desktop) = Desktop::of(&data, screen.iter().any(Option::is_some)) else {
        return Ok(false);
    };
    let mut date = Command::new("date");
    let now = answer(date.arg("+%Y-%m-%dT%H:%M:%S"), Duration::from_secs(2));
    let now = now.unwrap_or_default();
    desktop.take(path, now.trim()).map(|()| true)
}
/// The program that an entry starts, if it is one of an old Zack.
fn starts(text: &str, gone: &BTreeSet<PathBuf>) -> Option<String> {
    let line = text.lines().find_map(|l| l.strip_prefix("Exec="))?;
    let program = match line.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => line.split(' ').next()?,
    };
    let path = Path::new(program);
    let old = text.lines().any(|l| l == "Name=Zack") && name(path) == APPS[1];
    let moved = path.is_absolute() && gone.iter().any(|gone| path.starts_with(gone));
    (old || moved).then(|| program.to_owned())
}
/// Every entry in this folder that starts an old Zack, with the program it names.
fn old(dir: &Path, gone: &BTreeSet<PathBuf>) -> Vec<(PathBuf, String)> {
    let all = entries(dir).into_iter();
    let all = all.filter(|path| path.extension().is_some_and(|x| x == "desktop"));
    all.filter_map(|path| {
        let program = starts(&fs::read_to_string(&path).ok()?, gone)?;
        Some((path, program))
    })
    .collect()
}
/// Old entries in the menu go, because the app that stays has its own.
pub fn menu(here: &Here, gone: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
    let dir = folder(&here.home, "XDG_DATA_HOME", ".local/share").join("applications");
    old(&dir, gone).into_iter().map(|(path, _)| path).collect()
}
/// What starts an old Zack after the sign-in starts the one that stays.
pub fn login(here: &Here, gone: &BTreeSet<PathBuf>, receipt: &Receipt) -> Vec<String> {
    let app = here.stays.join("bin").join(APPS[0]);
    if !app.is_file() {
        return vec![];
    }
    let new = app.to_string_lossy();
    let dir = folder(&here.home, "XDG_CONFIG_HOME", ".config").join("autostart");
    let one = |(path, program): (PathBuf, String)| {
        let rules = Rules {
            form: Form::Text,
            without: &|_| {},
            ready: &|text| receipt.copy(&path, text.unwrap_or_default().as_bytes()),
        };
        let swap = |text: &str, _: &_| {
            let text = text.replacen(&program, &new, 1);
            Ok(Edit::Write(text, Outcome::Updated))
        };
        let edited = Spot::of(&path).and_then(|spot| edit_file(receipt, &spot, &rules, swap));
        let why = edited.err()?;
        Some(format!(
            "{} still starts an older Zack: {why}",
            path.display()
        ))
    };
    old(&dir, gone).into_iter().filter_map(one).collect()
}
