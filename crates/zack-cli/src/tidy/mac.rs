//! The part of `tidy.rs` that only macOS can answer or do.
use super::{APP_ID, answer};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const TOOL: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
/// Folders that macOS guards, with the right that opens each.
const GUARDED: [(&str, &str); 3] = [
    ("Downloads", "kTCCServiceSystemPolicyDownloadsFolder"),
    ("Desktop", "kTCCServiceSystemPolicyDesktopFolder"),
    ("Documents", "kTCCServiceSystemPolicyDocumentsFolder"),
];
const EVERYTHING: &str = "kTCCServiceSystemPolicyAllFiles";

fn ask(limit: u64, verb: &str, args: &[&str]) -> Option<Value> {
    let mut script = Command::new("osascript");
    script.args(["-l", "JavaScript", "-e", include_str!("mac.js"), verb]);
    let said = answer(script.args(args), Duration::from_secs(limit))?;
    serde_json::from_str(&said).ok()
}
fn text(path: &Path) -> &str {
    path.to_str().unwrap_or_default()
}

pub struct Looked {
    /// What Spotlight and LaunchServices know by the identifier.
    pub known: Vec<PathBuf>,
    /// What Spotlight knows by the name.
    pub named: Vec<PathBuf>,
    pub open: Vec<PathBuf>,
    /// Places where the person would have to answer a question first.
    pub closed: Vec<(&'static str, PathBuf)>,
}
pub fn look(home: &Path) -> Looked {
    let spotlight = |query: String| {
        let found = answer(Command::new("mdfind").arg(query), Duration::from_secs(2));
        let found = found.unwrap_or_default();
        found.lines().map(PathBuf::from).collect::<BTreeSet<_>>()
    };
    // At the same time, because each of them takes a moment.
    let (known, found, named, allowed) = std::thread::scope(|scope| {
        let known = scope.spawn(|| ask(2, "known", &[APP_ID]));
        let found = scope.spawn(|| spotlight(format!("kMDItemCFBundleIdentifier == '{APP_ID}'")));
        let named = scope.spawn(|| spotlight("kMDItemFSName == 'Zack.app'".into()));
        let rights = [GUARDED[0].1, GUARDED[1].1, GUARDED[2].1, EVERYTHING];
        let allowed = ask(2, "allowed", &rights);
        (known.join(), found.join(), named.join(), allowed)
    });
    let mut all = found.unwrap_or_default();
    let known = known.ok().flatten();
    let known = known.iter().filter_map(Value::as_array).flatten();
    all.extend(known.filter_map(Value::as_str).map(PathBuf::from));
    let yes = |n: usize| allowed.as_ref().is_some_and(|all| all[n] == true);
    let places = GUARDED.iter().enumerate();
    let (open, closed): (Vec<_>, Vec<_>) = places
        .map(|(n, (name, _))| (n, *name, home.join(name)))
        .partition(|(n, ..)| yes(*n) || yes(GUARDED.len()));
    Looked {
        known: all.into_iter().collect(),
        named: named.unwrap_or_default().into_iter().collect(),
        // Nobody keeps apps in Documents, so only what the system knows there counts.
        open: open.into_iter().filter(|p| p.0 < 2).map(|p| p.2).collect(),
        closed: closed
            .into_iter()
            .map(|(_, name, dir)| (name, dir))
            .collect(),
    }
}
/// Every process of this computer with its program.
pub fn running() -> Vec<(u32, PathBuf)> {
    let mut list = Command::new("ps");
    let all = answer(
        list.args(["-axww", "-o", "pid=", "-o", "comm="]),
        Duration::from_secs(2),
    );
    let all = all.unwrap_or_default();
    let one = |line: &str| {
        let (pid, program) = line.trim().split_once(' ')?;
        Some((pid.parse().ok()?, PathBuf::from(program.trim())))
    };
    all.lines().filter_map(one).collect()
}
pub fn quit<'a>(pids: impl Iterator<Item = &'a u32>) {
    let pids: Vec<String> = pids.map(u32::to_string).collect();
    let pids: Vec<&str> = pids.iter().map(String::as_str).collect();
    let _ = ask(5, "quit", &pids);
}
/// `false`: the disk has no trash.
pub fn trash(path: &Path) -> Result<bool, String> {
    /// `NSFeatureUnsupportedError`
    const NONE: i64 = 3328;
    let done = ask(20, "trash", &[text(path)]).ok_or("macOS did not answer")?;
    match done["code"].as_i64() {
        None => Ok(true),
        Some(NONE) => Ok(false),
        Some(_) => {
            let why = done["why"].as_str().unwrap_or("macOS refused");
            Err(why.trim_end_matches('.').into())
        }
    }
}
/// The Dock and `zack://` lead to the app that stays.
pub fn point(stays: &Path, gone: &BTreeSet<PathBuf>) {
    let limit = Duration::from_secs(5);
    let apps = gone
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x == "app"));
    let apps: Vec<&str> = apps.map(|p| text(p)).collect();
    if apps.is_empty() {
        return;
    }
    for app in apps.iter().filter(|app| Path::new(app) != stays) {
        let _ = answer(Command::new(TOOL).arg("-u").arg(app), limit);
    }
    let changed = ask(5, "dock", &[&[text(stays)], &*apps].concat());
    if changed.is_some_and(|n| n.as_u64() > Some(0)) {
        // It reads its list only when it starts, and macOS starts it again at once.
        let _ = answer(Command::new("killall").arg("Dock"), limit);
    }
}
