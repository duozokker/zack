//! Puts an unpacked release in its place and takes it away again. `install.sh` calls this after
//! it checked the signature. Everything here is on the receipt first.
use crate::{
    adapters::{self, Homes, Outcome},
    commands, connect,
    door::{
        Edit, Form, Ours, Rules, Spot, edit_file, is_there, shift, take, tree_digest, writable,
    },
    error::{Context, Error, Result},
    os,
    profile::Store,
    receipt::{Line, Receipt, State, What, digest},
};
use clap::{Args, Subcommand};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use zack_proto::{
    fork,
    place::{APP_ID as ID, APP_LIST, LINUX_APP, LINUX_AROUND},
};

#[derive(Subcommand)]
pub enum Setup {
    Install(Install),
    Uninstall {
        /// Where the app keeps its copy of the workspace.
        #[arg(long)]
        data: PathBuf,
    },
    /// Names what starts Zack here. Reads only the files of agents, and changes nothing.
    Look,
}
#[derive(Args)]
pub struct Install {
    /// `Zack.app`, a folder with `bin/zack` and `bin/zack-app`, or only the command.
    from: PathBuf,
    #[command(flatten)]
    places: Places,
    /// The server this release came from. Without one, the app asks for it on its first screen.
    #[arg(long)]
    origin: Option<String>,
}
/// Where the installer puts what it installs. The setup program for Windows does that itself.
#[derive(Args)]
struct Places {
    #[cfg_attr(unix, arg(long))]
    #[cfg_attr(windows, arg(skip))]
    bin: PathBuf,
    #[cfg_attr(unix, arg(long))]
    #[cfg_attr(windows, arg(skip))]
    apps: PathBuf,
    /// The profile of the person's shell.
    #[cfg_attr(unix, arg(long))]
    #[cfg_attr(windows, arg(skip))]
    shell: PathBuf,
}
pub async fn run(homes: &Homes, action: Setup) -> Result<()> {
    if matches!(action, Setup::Look) {
        let lines = adapters::look_for_entries(homes);
        return lines.iter().try_for_each(|line| commands::print_line(line));
    }
    let store = &Store::from_env_for_setup(&homes.home)?;
    match action {
        Setup::Look => Ok(()),
        Setup::Install(new) => install(store, &homes.home, &new).await,
        Setup::Uninstall { data } => uninstall(store, homes, &data).await,
    }
}

/// The identifier in the property list of an app. Nothing else in the file says whose app it is.
fn bundle_id(app: &Path) -> Option<String> {
    let text = fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let mut plain = String::new();
    let mut rest = &*text;
    while let Some((head, comment)) = rest.split_once("<!--") {
        plain += head;
        rest = comment.split_once("-->")?.1;
    }
    plain += rest;
    let (_, value) = plain.split_once("<key>CFBundleIdentifier</key>")?;
    if value.contains("<key>CFBundleIdentifier</key>") || plain.contains("<![CDATA[") {
        return None;
    }
    let value = value.trim_start().strip_prefix("<string>")?;
    Some(value.split_once("</string>")?.0.to_owned())
}
fn is_zack(app: &Path) -> bool {
    bundle_id(app).as_deref() == Some(ID)
}
/// Whether the app is as its maker signed it. One more file in it breaks the seal.
fn is_sealed(app: &Path) -> Result<bool> {
    let mut check = Command::new("codesign");
    let check = check.args(["--verify", "--strict"]).arg(app).output();
    Ok(check.at("codesign")?.status.success())
}
const STAGING: &str = ".zack-new-";
/// An app that nobody needs any more has this name in a folder of `STAGING`. It was looked at
/// before it got the name, and it got it in one step. So whoever stops halfway leaves no half app
/// in its place, and the next run deletes the rest without asking whose it is.
const OVER: &str = "over.app";
fn unique() -> String {
    format!("{STAGING}{}", uuid::Uuid::new_v4().simple())
}
/// The app for Linux installs itself, with its own list of icons and menu entries.
struct Viewer {
    link: PathBuf,
    program: PathBuf,
}
impl Viewer {
    fn at(home: &Path) -> Self {
        Self {
            link: home.join(".local/bin/zack-app"),
            program: home.join(LINUX_APP).join("bin/zack-app"),
        }
    }
    fn is_linked(&self) -> bool {
        fs::read_link(&self.link).is_ok_and(|to| to == self.program)
    }
    /// The app was installed without this installer, and its own list has the link.
    fn made_the_link(&self) -> bool {
        let own = Own::of(&self.program);
        let made = own.is_some_and(|own| own.links.get(&self.link) == Some(&self.program));
        made && self.is_linked()
    }
}
fn said(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

async fn install(store: &Store, home: &Path, new: &Install) -> Result<()> {
    let _lock = store.lock_clients().await?;
    let receipt = Receipt::of(store)?;
    let done = place(&receipt, store, home, new);
    if done.is_err() && !store.made().is_empty() {
        // Zack's folder came with this try, so it goes with it when nothing was installed.
        connect::sweep(store.home())?;
        receipt.close()?;
    }
    done
}
fn place(receipt: &Receipt, store: &Store, home: &Path, new: &Install) -> Result<()> {
    receipt.clear()?;
    if cfg!(windows) {
        return remember(receipt, store, new.origin.as_deref());
    }
    let bundle = new.from.extension().is_some_and(|x| x == "app");
    let command = new.places.bin.join("zack");
    let viewer = (!bundle && new.from.is_dir()).then(|| Viewer::at(home));

    // Before anything is in its place, so that an install is whole or not there.
    let taken = viewer.as_ref().filter(|v| !v.made_the_link());
    let taken = taken.map(|v| &v.link);
    for path in [&command].into_iter().chain(taken) {
        if receipt.state(path) == State::Theirs {
            return Err(Error::invalid(format!(
                "{} is not from this installer, so nothing was installed. Move it away, then run this again",
                path.display()
            )));
        }
    }
    let room = |dir: &Path| match receipt.folder(dir) {
        Ok(()) if writable(dir) => Ok(()),
        _ => Err(Error::invalid(format!(
            "{} cannot be written, so nothing was installed",
            dir.display()
        ))),
    };
    room(&new.places.bin)?;

    if bundle {
        let mut apps = new.places.apps.clone();
        if !writable(&apps) {
            apps = home.join("Applications");
            room(&apps)?;
        }
        place_bundle(receipt, &new.from, &apps)?;
        let app = apps.join("Zack.app");
        receipt.link(&command, &app.join("Contents/Resources/bin/zack"))?;
        commands::print_line(&format!("Zack is in {}", apps.display()))?;
        if let Err(why) = register(&app) {
            commands::print_line(&format!(
                "Links to Zack may open nothing until you open the app once. {why}"
            ))?;
        }
    } else if let Some(viewer) = viewer {
        place_viewer(receipt, home, &viewer, &new.from.join("bin/zack-app"))?;
        // The app brings the command and updates both together.
        receipt.link(&command, &viewer.program.with_file_name("zack"))?;
        commands::print_line("Zack is in your applications")?;
    } else {
        let bytes = fs::read(&new.from).at(new.from.display())?;
        receipt.place(What::Command, &command, &bytes, 0o755)?;
        commands::print_line(&format!("Installed {}", command.display()))?;
    }
    on_path(receipt, &new.places.shell, &new.places.bin)?;
    remember(receipt, store, new.origin.as_deref())
}
fn place_viewer(receipt: &Receipt, home: &Path, viewer: &Viewer, from: &Path) -> Result<()> {
    // `LINUX_AROUND` itself is the app's own.
    for path in [&viewer.link, &home.join(LINUX_AROUND)] {
        path.parent().map_or(Ok(()), |dir| receipt.folder(dir))?;
    }
    let new = fs::read(from).at(from.display())?;
    receipt.expect(What::App, &viewer.program, &digest(&new))?;
    receipt.note(|list| {
        let (link, program) = (viewer.link.clone(), viewer.program.clone());
        list.links.insert(link, program)
    })?;
    let out = fork::patiently(|| Command::new(from).arg("--install-linux").output());
    let out = out.at(from.display())?;
    receipt.settled(&viewer.program)?;
    if out.status.success() && viewer.is_linked() {
        return Ok(());
    }
    Err(Error::invalid(format!(
        "the app could not be installed. {}",
        said(&out.stderr)
    )))
}

/// Tells the system which app opens `zack://` links. It finds a new app at an old place by itself,
/// but nobody knows when, and until then such a link opens nothing.
fn register(app: &Path) -> Result<()> {
    const TOOL: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
    let done = Command::new(TOOL).arg("-f").arg(app).output();
    let done = done.at("lsregister")?;
    match done.status.success() {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "lsregister: {}",
            said(&[done.stdout, done.stderr].concat())
        ))),
    }
}

/// Also the modes, which the digest leaves out. A program that lost its own does not start.
fn is_same(one: &Path, other: &Path) -> std::io::Result<bool> {
    fn modes(root: &Path) -> std::io::Result<BTreeMap<PathBuf, u32>> {
        let (mut found, mut open) = (BTreeMap::new(), vec![root.to_path_buf()]);
        while let Some(path) = open.pop() {
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                for entry in fs::read_dir(&path)? {
                    open.push(entry?.path());
                }
            }
            if !meta.is_symlink() {
                let name = path.strip_prefix(root).unwrap_or(&path);
                found.insert(name.into(), os::mode(&meta) & 0o7777);
            }
        }
        Ok(found)
    }
    Ok(tree_digest(one)? == tree_digest(other)? && modes(one)? == modes(other)?)
}

/// Swaps the app in one rename, from a folder on the same disk. The same app stays where it is.
fn place_bundle(receipt: &Receipt, from: &Path, apps: &Path) -> Result<()> {
    clear_staging(receipt)?;
    let app = apps.join("Zack.app");
    let state = receipt.state(&app);
    if state == State::Theirs {
        let why = match is_zack(&app) {
            false => "is another app",
            true if !is_sealed(&app)? => "was changed or is not whole",
            true => "",
        };
        if !why.is_empty() {
            return Err(Error::invalid(format!(
                "{} {why}, so nothing was installed. Move it away, then run this again",
                app.display()
            )));
        }
        // Somebody dragged it out of the disk image. It is as Zack made it.
        let now = tree_digest(&app).at(app.display())?;
        receipt.expect(What::App, &app, &now)?;
    }
    if state != State::Gone && is_same(from, &app).at(app.display())? {
        return receipt.settled(&app);
    }
    let staging = apps.join(unique());
    receipt.note(|list| list.unfinished.insert(staging.clone()))?;
    let result = (|| {
        fs::create_dir(&staging).at(staging.display())?;
        let new = staging.join("Zack.app");
        // Keeps the signature and everything else that a plain copy would lose.
        let copied = Command::new("ditto").arg(from).arg(&new).output();
        let copied = copied.at("ditto")?;
        if !copied.status.success() || !is_zack(&new) {
            let why = format!("the app could not be unpacked. {}", said(&copied.stderr));
            return Err(Error::invalid(why.trim_end()));
        }
        let now = tree_digest(&new).at(new.display())?;
        receipt.expect(What::App, &app, &now)?;
        let ours = |now: &str| receipt.wrote(&app, now);
        let away = match state {
            State::Gone => Ok(true),
            _ => shift(&app, &staging.join("old.app"), &ours),
        };
        let why = match away.and_then(|away| Ok(away && shift(&new, &app, &ours)?)) {
            Ok(true) => return Ok(()),
            Ok(false) => "somebody changed it just now".into(),
            Err(e) => e.to_string(),
        };
        Err(Error::invalid(format!(
            "{} cannot be replaced, so it stays as it is: {why}",
            app.display()
        )))
    })();
    clear_staging(receipt)?;
    receipt.settled(&app)?;
    result
}
/// Ends an unfinished swap. The earlier app is there again, or its folder stays.
fn clear_staging(receipt: &Receipt) -> Result<()> {
    let all = receipt.list().unfinished.clone();
    for staging in all {
        let name = staging.file_name().unwrap_or_default().to_string_lossy();
        if !name.starts_with(STAGING) {
            continue;
        }
        let (app, old) = (staging.with_file_name("Zack.app"), staging.join("old.app"));
        if old.exists() && app.symlink_metadata().is_err() {
            let _ = shift(&old, &app, &|_| true);
        }
        let over = staging.join(OVER);
        if app.exists() {
            let _ = shift(&old, &over, &|now| receipt.wrote(&app, now));
        }
        // The other one never was in its place. Nobody but `ditto` wrote there.
        for rest in [over, staging.join("Zack.app")] {
            let _ = take(&rest, Ours::Tree);
        }
        if let Ok(true) = take(&staging, Ours::Empty) {
            receipt.note(|list| list.unfinished.remove(&staging))?;
        }
    }
    Ok(())
}

const MARK: &str = "# added by the Zack installer";
/// The rules for a shell profile, which nobody but its shell can read.
const PLAIN: Rules = Rules {
    form: Form::Text,
    without: &|_| {},
    ready: &|_| Ok(()),
};
fn on_path(receipt: &Receipt, shell: &Path, bin: &Path) -> Result<()> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&path).any(|dir| dir == bin) {
        return Ok(());
    }
    let command = bin.join("zack");
    let command = command.display();
    commands::print_line(&match add_line(receipt, shell, bin) {
        Ok(()) => format!("New terminals know the zack command. In this one it is {command}"),
        Err(e) => format!(
            "{} stays as it is, because it cannot be changed: {e}. The command is {command}",
            shell.display()
        ),
    })
}
fn add_line(receipt: &Receipt, shell: &Path, bin: &Path) -> Result<()> {
    let bin = bin
        .to_str()
        .filter(|b| !b.contains(['"', '$', '`', '\\', '\n']));
    let bin = bin.ok_or_else(|| Error::invalid("the folder of the command has a special name"))?;
    let line = format!("export PATH=\"{bin}:$PATH\" {MARK}");
    if let Some(dir) = shell.parent() {
        receipt.folder(dir)?;
    }
    let spot = Spot::of(shell)?;
    let created = !is_there(spot.place());
    // The person may have moved the file behind a link since.
    let known = {
        let now = |old: &Path| Spot::of(old).is_ok_and(|now| now.place() == spot.place());
        let list = receipt.list();
        let mut lines = list.lines.iter();
        let same = lines.find(|(old, _)| now(old));
        same.map(|(old, line)| (old.clone(), line.clone()))
    };
    edit_file(receipt, &spot, &PLAIN, |text, _| {
        // Also a line that the person has changed since is enough.
        let there = text.lines().any(|l| l == line);
        if there || known.is_some() && text.contains(MARK) {
            return Ok(Edit::Write(text.into(), Outcome::Unchanged));
        }
        // The first line feed ends a last line that has none.
        let end = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let ours = Line {
            text: format!("{end}\n{line}\n"),
            created,
        };
        let noted = receipt.note(|list| {
            if let Some((old, _)) = &known {
                list.lines.remove(old);
            }
            list.lines.insert(spot.place().into(), ours.clone())
        });
        noted.map_err(|e| e.to_string())?;
        Ok(Edit::Write(
            format!("{text}{}", ours.text),
            Outcome::Updated,
        ))
    })
    .map(drop)
}
/// The text as it would be without the line. `None`: the line is not there as it was written.
fn without_line(text: &str, ours: &str) -> Option<String> {
    let starts = |i: usize| i == 0 || text[..i].ends_with('\n');
    let join = |head: &str, tail: &str| {
        let open = !head.is_empty() && !head.ends_with('\n') && !tail.is_empty();
        [head, if open { "\n" } else { "" }, tail].concat()
    };
    let whole = |(i, _): &(usize, &str)| ours.starts_with("\n\n") || starts(*i);
    if let Some((i, _)) = text.match_indices(ours).find(whole) {
        return Some(join(&text[..i], &text[i + ours.len()..]));
    }
    // An editor took away an empty line around it.
    let line = ours.trim_matches('\n');
    let (i, _) = text.match_indices(line).find(|(i, _)| {
        let after = &text[i + line.len()..];
        starts(*i) && (after.is_empty() || after.starts_with('\n'))
    })?;
    let after = &text[i + line.len()..];
    Some(join(&text[..i], after.strip_prefix('\n').unwrap_or(after)))
}
fn take_line(
    receipt: &Receipt,
    shell: &Path,
    line: &Line,
    say: &mut dyn FnMut(bool, String),
) -> Result<()> {
    let at = shell.display();
    if is_there(shell) {
        // What the line does, for a person who wrote another one from it.
        let path = line.text.split('"').nth(1).unwrap_or(MARK);
        let path = path.strip_suffix(":$PATH").unwrap_or(path);
        let without = |text: &str, _: &_| {
            let same = |l: &&str| l.contains(MARK) || l.contains(path);
            Ok(match without_line(text, &line.text) {
                Some(text) => Edit::Write(text, Outcome::Updated),
                None => match text.lines().find(same) {
                    Some(theirs) => Edit::Collision(theirs.trim().into()),
                    None => Edit::Write(text.into(), Outcome::Unchanged),
                },
            })
        };
        let edited = Spot::of(shell).and_then(|spot| edit_file(receipt, &spot, &PLAIN, without));
        match edited {
            Err(e) => {
                say(
                    true,
                    format!("{at} still has the line that ends with {MARK}: {e}"),
                );
                return Ok(());
            }
            Ok(Outcome::Collision(theirs)) => {
                receipt.kept.set(true);
                say(
                    false,
                    format!("Your own version of a line of Zack stays in {at}: {theirs}"),
                );
            }
            // Only the file that Zack made, under its own name.
            Ok(Outcome::Updated)
                if line.created && Spot::of(shell).is_ok_and(|now| now.place() == shell) =>
            {
                take(shell, Ours::File(&|bytes| bytes.is_empty())).at(at)?;
            }
            Ok(_) => {}
        }
    }
    receipt.note(|list| list.lines.remove(shell))
}
/// The app and the command sign in at the server they came from.
fn remember(receipt: &Receipt, store: &Store, origin: Option<&str>) -> Result<()> {
    let Some(origin) = origin else {
        return Ok(());
    };
    let path = store.root().join(connect::SERVER_FILE);
    let text = format!("{origin}\n");
    match receipt.place(What::Server, &path, text.as_bytes(), 0o600) {
        Ok(Outcome::Collision(_)) if fs::read(&path).is_ok_and(|b| b != text.as_bytes()) => {
            commands::print_line(&format!("{} stays as you wrote it", path.display()))
        }
        placed => placed.map(drop),
    }
}

/// The command goes last, because only it can finish what did not work the first time. The list
/// goes behind it, so that a stop in between leaves the list and not a command without one.
async fn uninstall(store: &Store, homes: &Homes, data: &Path) -> Result<()> {
    let _lock = store.lock_clients().await?;
    let receipt = Receipt::of(store)?;
    let mut stays = connect::leave(store, homes, &receipt).await?.stays;
    if stays {
        return Err(Error::invalid(
            "Zack stays for now, because it is not disconnected yet. See above, then run this again",
        ));
    }
    let mut say = |stay: bool, text: String| {
        stays |= stay;
        // Whoever closed the terminal reads nothing, and Zack still goes.
        let _ = commands::print_line(&text);
    };
    let lines = receipt.list().lines.clone();
    for (shell, line) in &lines {
        take_line(&receipt, shell, line, &mut say)?;
    }
    if !lines.keys().all(|shell| is_there(shell)) {
        // The person put that file somewhere else, and only the list knows where the line was.
        for shell in [".profile", ".zprofile"].map(|name| homes.home.join(name)) {
            if fs::read_to_string(&shell).is_ok_and(|text| text.contains(MARK)) {
                let at = shell.display();
                receipt.kept.set(true);
                say(
                    false,
                    format!("{at} was moved, so the line that ends with {MARK} stays in it"),
                );
            }
        }
    }
    // The app takes the program away that these lead to, and without it there is no second try.
    let commands = receipt.list().files.clone().into_iter();
    let commands = commands.filter(|(_, placed)| placed.what == What::Command);
    let links = receipt.list().links.clone();
    for path in commands.map(|(path, _)| path).chain(links.into_keys()) {
        let dir = path.parent().unwrap_or(Path::new("/"));
        if receipt.state(&path) == State::Ours && !writable(dir) {
            let (at, dir) = (path.display(), dir.display());
            say(
                true,
                format!("{at} is still there, because {dir} cannot be changed"),
            );
        }
    }
    let unfinished = "Zack stays for now, because not everything can be removed yet. See above, then run this again";
    if stays {
        // The command is in the app, and the next try needs it.
        return Err(Error::invalid(unfinished));
    }
    let mut say = |stay: bool, text: String| {
        stays |= stay;
        let _ = commands::print_line(&text);
    };
    clear_staging(&receipt)?;
    let files = receipt.list().files.clone();
    for (app, _) in files.iter().filter(|(_, placed)| placed.what == What::App) {
        take_app(&receipt, app, &mut say)?;
    }
    if stays {
        return Err(Error::invalid(unfinished));
    }
    let mut say = |stay: bool, text: String| {
        stays |= stay;
        let _ = commands::print_line(&text);
    };
    for left in &receipt.list().unfinished {
        say(true, format!("{} is still there", left.display()));
    }
    receipt.take(What::Server, &mut say)?;
    if !connect::sweep(store.home())? {
        say(true, format!("{} is not empty", store.root().display()));
    }
    if data.exists() {
        let at = data.display();
        say(
            false,
            format!("The app's own files stay in {at}. Delete that folder when you want"),
        );
    }
    if stays {
        return Err(Error::invalid(unfinished));
    }
    let mut say = |stay: bool, text: String| {
        stays |= stay;
        let _ = commands::print_line(&text);
    };
    let links = receipt.list().links.clone();
    for path in links.keys() {
        receipt.take_one(path, "zack command", &mut say)?;
    }
    receipt.take(What::Command, &mut say)?;
    if stays {
        return Err(Error::invalid(unfinished));
    }
    let kept = receipt.kept.get();
    receipt.close()?;
    commands::print_line(if kept {
        "Everything else of Zack is gone. What is named above stays"
    } else {
        "Zack is removed"
    })
}
fn take_app(receipt: &Receipt, app: &Path, say: &mut dyn FnMut(bool, String)) -> Result<()> {
    if let Some(now) = updated(app) {
        receipt.expect(What::App, app, &now)?;
    }
    if app.extension().is_none() {
        match receipt.state(app) {
            State::Ours => {
                if let Err(why) = take_viewer(receipt, app, say) {
                    say(
                        true,
                        format!("The app is still in {}: {why}", app.display()),
                    );
                    return Ok(());
                }
            }
            // Nobody but this program knows what else there is.
            State::Gone if Own::of(app).is_some_and(|own| !own.files.is_empty()) => {
                let at = app.display();
                say(
                    true,
                    format!(
                        "{at} is missing, but the rest of the app is there. Install Zack again, then remove it"
                    ),
                );
                return Ok(());
            }
            _ => {}
        }
    } else if app.is_dir() && !app.is_symlink() {
        return take_bundle(receipt, app, say);
    }
    receipt.take_one(app, "app", say)
}
/// The app takes its icons and menu entries along. It says what stays in one line each, and in the
/// last one that it is gone. When it fails it is still there.
fn take_viewer(
    receipt: &Receipt,
    app: &Path,
    say: &mut dyn FnMut(bool, String),
) -> Result<(), String> {
    let out = fork::patiently(|| Command::new(app).arg("--uninstall-linux").output());
    let out = out.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(match said(&out.stderr) {
            why if why.is_empty() => format!("it ended with {}", out.status),
            why => why.trim_start_matches("zack-app: ").into(),
        });
    }
    let text = said(&out.stdout);
    if let Some((stays, _)) = text.rsplit_once('\n') {
        receipt.kept.set(true);
        stays.lines().for_each(|line| say(false, line.into()));
    }
    Ok(())
}
/// The list that the app for Linux has of itself.
#[derive(Deserialize)]
struct Own {
    product: String,
    root: PathBuf,
    files: BTreeMap<String, String>,
    #[serde(default)]
    links: BTreeMap<PathBuf, PathBuf>,
}
impl Own {
    /// A copy of it somewhere else says nothing.
    fn of(program: &Path) -> Option<Self> {
        let root = os::canonicalize(program.ancestors().nth(2)?).ok()?;
        let own: Self = serde_json::from_slice(&fs::read(root.join(APP_LIST)).ok()?).ok()?;
        (own.product == ID && own.root == root).then_some(own)
    }
}
/// The digest of an app for Linux, if its own list says that Zack put exactly this one there. It
/// updates itself, and then only that list knows.
fn updated(program: &Path) -> Option<String> {
    let own = Own::of(program)?;
    let name = program.strip_prefix(program.ancestors().nth(2)?).ok()?;
    let now = digest(&fs::read(program).ok()?);
    (own.files.get(name.to_str()?) == Some(&now)).then_some(now)
}
fn take_bundle(receipt: &Receipt, app: &Path, say: &mut dyn FnMut(bool, String)) -> Result<()> {
    if is_zack(app) && is_sealed(app)? {
        // A later one from the disk image is as Zack made it, too.
        let now = tree_digest(app).at(app.display())?;
        receipt.expect(What::App, app, &now)?;
    }
    let staging = app.with_file_name(unique());
    receipt.note(|list| list.unfinished.insert(staging.clone()))?;
    let ours = |now: &str| receipt.wrote(app, now);
    let moved = fs::create_dir(&staging).and_then(|()| shift(app, &staging.join(OVER), &ours));
    clear_staging(receipt)?;
    match moved {
        // One that somebody changed is named there, and it is theirs from now on.
        Ok(_) => receipt.take_one(app, "app", say),
        Err(e) => {
            say(true, format!("The app is still in {}: {e}", app.display()));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_line_goes_and_nothing_else_changes() {
        let line = "export PATH=\"/b:$PATH\" # added by the Zack installer";
        for before in ["", "a", "a\n", "a\n\n", "\n"] {
            let end = if before.is_empty() || before.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            let ours = format!("{end}\n{line}\n");
            for after in ["", "b", "b\n", "\nb\n"] {
                // What comes later starts on a line of its own.
                let open = !before.is_empty() && !before.ends_with('\n') && !after.is_empty();
                let clean = [before, if open { "\n" } else { "" }, after].concat();
                let text = [before, &ours, after].concat();
                assert_eq!(without_line(&text, &ours), Some(clean), "{text:?}");
            }
        }
        let ours = format!("\n{line}\n");
        assert_eq!(
            without_line(&format!("a\n{line}\nb"), &ours).unwrap(),
            "a\nb"
        );
        assert_eq!(
            without_line(&format!("a\n\n{line}"), &ours).unwrap(),
            "a\n\n"
        );
        for own in [
            format!("a\n#{line}\n"),
            format!("{line} # mine\n"),
            "b".into(),
        ] {
            assert_eq!(without_line(&own, &ours), None, "{own:?}");
        }
    }
    /// This system has no `codesign`. An app that nobody could check is not called changed.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_check_that_does_not_start_is_no_answer() {
        let why = is_sealed(Path::new("/Zack.app")).unwrap_err().to_string();
        assert!(why.starts_with("codesign: "), "{why}");
    }
    #[test]
    fn an_app_is_zack_by_its_identifier_only() {
        let dir = std::env::temp_dir().join(unique());
        fs::create_dir_all(dir.join("Contents")).unwrap();
        let key = |id: &str| format!("<key>CFBundleIdentifier</key>\n  <string>{id}</string>");
        for (text, ours) in [
            (key(ID), true),
            (format!("<!-- a -->{}", key(ID)), true),
            (key("io.github.duozokker.zack.notes"), false),
            (format!("{}<!--{}-->", key("org.example"), key(ID)), false),
            (format!("{}{}", key("org.example"), key(ID)), false),
            (format!("<key>Other</key><string>{ID}</string>"), false),
            (ID.into(), false),
        ] {
            fs::write(dir.join("Contents/Info.plist"), &text).unwrap();
            assert_eq!(is_zack(&dir), ours, "{text}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
