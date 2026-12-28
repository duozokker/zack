//! Puts Zack on a device and takes it off again, on Linux and Windows. macOS needs neither, the app
//! is one bundle in Applications.
//!
//! rune-update brings an installer too, but it removes and replaces whole folders. This one only
//! touches what is on the receipt of [`super::owned`], and uses Rune for the parts of the system: the
//! registry, shortcuts, the desktop entry. An update stays Rune's work. Before it swaps the folders,
//! [`before_the_swap`] makes sure that nothing in the old one is anybody else's.
//!
//! Zack lives in a folder within a folder of its own, `zack-app/app` or `Zack\app`. Rune keeps its
//! downloads and half-finished swaps beside the inner one, so never beside somebody's files.
use super::{owned, update};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The inner folder.
const HOME: &str = "app";

/// Steps of an installer or a running update, which are this same binary with a flag. They exit.
pub(super) fn boot() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str()).unwrap_or_default();
    if first == "--apply-update"
        && let Err(e) = before_the_swap(&args)
    {
        eprintln!("zack-app: not updated: {e}");
        std::process::exit(1);
    }
    #[cfg(any(target_os = "linux", windows))]
    if let Some(done) = os::run(first, &args) {
        std::process::exit(match done {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(e) => {
                eprintln!("zack-app: {e}");
                1
            }
        });
    }
}

fn before_the_swap(args: &[OsString]) -> Result<(), String> {
    use rune_update::apply;
    let dir = crate::app::data_dir().ok_or("there is no data folder")?;
    super::leave::hold(&dir)?;
    #[cfg(target_os = "linux")]
    if let Some(a) = apply::parse_linux_apply_argv(args).filter(|a| a.unpacked) {
        return owned::hand_over(&a.dest, &a.ready_dir.join(&a.staged_name), &a.version);
    }
    #[cfg(windows)]
    if let Some(a) = apply::parse_windows_apply_argv(args) {
        return owned::hand_over(&a.root, &a.staged, &a.version);
    }
    #[cfg(target_os = "macos")]
    if let Some(a) = apply::parse_macos_apply_argv(args) {
        return bundle(&a.dest);
    }
    let _ = args;
    Ok(())
}
#[cfg(target_os = "macos")]
fn bundle(app: &Path) -> Result<(), String> {
    let mut check = std::process::Command::new("/usr/bin/codesign");
    check.args(["--verify", "--deep", "--strict"]).arg(app);
    let checked = check
        .output()
        .map_err(|e| format!("codesign does not start: {e}"))?;
    owned::exact_bundle(app, checked.status.success())
}

/// Whether the updater may replace this copy as a whole: it is exactly what was installed. Otherwise
/// a sentence that says why not. Reads every file.
pub(super) fn whole(exe: &Path) -> Result<(), String> {
    if let Some(p) = alone(exe) {
        return Err(p);
    }
    #[cfg(target_os = "macos")]
    if let Some(app) = exe.ancestors().nth(3) {
        return bundle(app);
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(root) = root(exe) {
        return owned::exact(&root).map(drop);
    }
    // An AppImage is one file.
    Ok(())
}
/// The first thing beside this copy that the updater would take for its own.
pub(super) fn alone(exe: &Path) -> Option<String> {
    let app = app(exe)?;
    let other = if cfg!(windows) {
        super::bench::beside_on_windows(&update::dir()?, &app)?
    } else {
        owned::beside(&app)?
    };
    let name = other.file_name().unwrap_or_default().to_string_lossy();
    Some(format!(
        "{name} is in the way beside Zack, so Zack does not replace itself"
    ))
}

/// What the updater replaces: the bundle, the AppImage or the folder.
pub(super) fn app(exe: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return exe.ancestors().nth(3).map(Path::to_path_buf);
    }
    let image = std::env::var_os("APPIMAGE").map(PathBuf::from);
    image.or_else(|| root(exe))
}

/// The folder this program is installed in, if [`super::owned`] has a receipt for it.
pub(super) fn root(exe: &Path) -> Option<PathBuf> {
    let exe = exe.canonicalize().ok()?;
    let up = if cfg!(windows) { 1 } else { 2 };
    let root = exe.ancestors().nth(up)?.to_path_buf();
    owned::Record::of(&root).map(|_| root)
}

/// What is still there after Zack is gone, in words: one line for each, and a last one about the
/// whole. `zack setup uninstall` says all but the last.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn gone(root: &Path, left: &owned::Left) -> String {
    let mut lines: Vec<String> = left.outside.iter().map(|path| yours(root, path)).collect();
    if !left.inside.is_empty() {
        let (n, at) = (left.inside.len(), root.display());
        lines.push(format!("{n} files in {at} are not from Zack and stay."));
    }
    lines.push(match lines.len() {
        0 => "Zack is removed. Your settings and unsent edits stay.".into(),
        _ => "The app is gone. What is named above stays.".into(),
    });
    lines.join("\n")
}
fn yours(root: &Path, path: &Path) -> String {
    let at = path.display();
    if !owned::starts(path, root) {
        return format!("Your own version of a file of Zack stays in {at}.");
    }
    let quoted = at.to_string().replace('\'', r"'\''");
    format!(
        "Your own version of the menu entry stays in {at} and leads to nothing now. To remove it, run: rm '{quoted}'"
    )
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use crate::platform::{APP_ID, VERSION};
    use rune_update::linux::{unpacked, xdg};
    use std::fs;
    use std::process::{Command, Stdio};

    const BIN: &str = "zack-app";

    pub(super) fn run(first: &str, args: &[OsString]) -> Option<Result<String, String>> {
        let done = match first {
            "--install-linux" => options(&args[1..]).and_then(|(prefix, xdg)| {
                let at = place(prefix)?;
                install(
                    &at,
                    &std::env::current_exe().map_err(|e| e.to_string())?,
                    xdg,
                )?;
                Ok(format!("Zack {VERSION} is installed in {}", at.display()))
            }),
            "--uninstall-linux" => options(&args[1..]).and_then(|(prefix, _)| {
                let at = place(prefix)?;
                uninstall(&at).map(|left| gone(&at, &left))
            }),
            _ => return None,
        };
        Some(done)
    }
    fn options(args: &[OsString]) -> Result<(Option<PathBuf>, bool), String> {
        let (mut prefix, mut xdg) = (None, true);
        let mut args = args.iter();
        while let Some(a) = args.next() {
            let text = a.to_str().unwrap_or_default();
            if text == "--no-xdg" {
                xdg = false;
            } else if text == "--prefix" {
                prefix = Some(args.next().ok_or("--prefix needs a folder")?.into());
            } else if let Some(p) = text.strip_prefix("--prefix=") {
                prefix = Some(p.into());
            } else {
                return Err(format!("unknown flag {}", a.display()));
            }
        }
        Ok((prefix, xdg))
    }
    /// The installed folder for a prefix, or for none.
    fn place(prefix: Option<PathBuf>) -> Result<PathBuf, String> {
        let around = match prefix {
            Some(p) => std::path::absolute(p).map_err(|e| e.to_string())?,
            None => xdg::default_prefix(&update::linux()).ok_or("there is no home folder")?,
        };
        let root = around.join(HOME);
        if unpacked::is_forbidden_prefix(&root, &update::linux()) {
            return Err(format!("Zack does not install into {}", around.display()));
        }
        Ok(root)
    }

    /// The files of the package this program was started from: a folder with `bin` and `share`.
    fn package(exe: &Path) -> Vec<(PathBuf, String)> {
        let exe = exe.canonicalize().unwrap_or(exe.into());
        let mut out = vec![(exe.clone(), format!("bin/{BIN}"))];
        let Some(top) = exe.ancestors().nth(2) else {
            return out;
        };
        let mut add = |rel: String| {
            let from = top.join(&rel);
            if from.is_file() {
                out.push((from, rel));
            }
        };
        // By name, because the program may lie in a folder with other people's files.
        add("bin/zack".into());
        add(format!("share/applications/{APP_ID}.desktop"));
        for size in icon_sizes(top) {
            add(format!("share/icons/hicolor/{size}/apps/{BIN}.png"));
            add(format!("share/icons/hicolor/{size}/apps/{BIN}.svg"));
        }
        out
    }
    fn icon_sizes(top: &Path) -> Vec<String> {
        let dir = fs::read_dir(top.join("share/icons/hicolor"));
        let names = dir.into_iter().flatten().flatten();
        names
            .filter_map(|e| e.file_name().into_string().ok())
            .collect()
    }

    pub(super) fn install(root: &Path, exe: &Path, show: bool) -> Result<(), String> {
        let chose = xdg::default_prefix(&update::linux()).as_deref() != root.parent();
        owned::may_take(root, chose)?;
        let (_alone, made) = owned::lock(root).map_err(|e| e.to_string())?;
        let package = files(exe).map_err(|e| format!("the package cannot be read: {e}"))?;
        owned::install(root, &package, VERSION, made)?;
        command(root);
        if show {
            owned::show(root, entries(root)).map_err(|e| e.to_string())?;
            tell();
        }
        Ok(())
    }
    fn files(exe: &Path) -> std::io::Result<Vec<owned::File>> {
        let mut out = vec![];
        for (from, rel) in package(exe) {
            let program = rel.starts_with("bin/");
            out.push((rel, fs::read(from)?, program));
        }
        // Rune's note. It would write and remove those files elsewhere by name, `owned::show` does
        // it by digest.
        let cfg = update::linux();
        let channel = cfg.normalize_channel(cfg.effective_build_channel());
        let note = serde_json::json!({"schema": unpacked::INSTALL_SCHEMA, "channel": channel,
            "installed_at": 0, "xdg_registered": false, "installed_icons": []});
        out.push((owned::NOTE.into(), serde_json::to_vec(&note)?, false));
        Ok(out)
    }

    /// `~/.local/bin/zack-app`, unless something else has that name.
    fn command(root: &Path) {
        let Some(link) = xdg::local_bin_dir().map(|d| d.join(BIN)) else {
            return;
        };
        match owned::link(root, &link, &root.join("bin").join(BIN)) {
            Ok(true) => {}
            Ok(false) => eprintln!("{} is not from Zack and stays", link.display()),
            Err(e) => eprintln!("{}: {e}", link.display()),
        }
    }

    /// The desktop entry and the icons, for the menu, the dock and `zack://`.
    fn entries(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let Some(share) = xdg::xdg_data_home() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(text) = xdg::desktop_entry_content(root, &update::linux()) {
            let text = text.replace("=Development;", "=Office;ProjectManagement;");
            let at = share.join(format!("applications/{APP_ID}.desktop"));
            out.push((at, text.into_bytes()));
        }
        for size in icon_sizes(root) {
            let rel = format!("icons/hicolor/{size}/apps/{BIN}.png");
            if let Ok(bytes) = fs::read(root.join("share").join(&rel)) {
                out.push((share.join(rel), bytes));
            }
        }
        out
    }
    /// The desktop reads its caches, not the files. Without these programs it has no caches or renews
    /// them itself, so nothing here is an error.
    fn tell() {
        let Some(share) = xdg::xdg_data_home() else {
            return;
        };
        for (tool, flags, dir) in [
            ("update-desktop-database", &["-q"][..], "applications"),
            (
                "gtk-update-icon-cache",
                &["-q", "-t", "-f"],
                "icons/hicolor",
            ),
        ] {
            let mut run = Command::new(tool);
            run.args(flags).arg(share.join(dir));
            let _ = run.stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
    /// After an update, the files outside the folder follow.
    pub(in crate::platform) fn refresh() {
        let Some(root) = std::env::current_exe().ok().and_then(|e| super::root(&e)) else {
            return;
        };
        let old = owned::Record::of(&root).is_some_and(|r| !r.outside.is_empty() && r.stale());
        if !old {
            return;
        }
        match owned::show(&root, entries(&root)) {
            Ok(()) => tell(),
            Err(e) => tracing::warn!("desktop entry not updated: {e}"),
        }
    }

    pub(super) fn uninstall(root: &Path) -> Result<owned::Left, String> {
        if owned::Record::of(root).is_none() {
            return Err(format!(
                "there is no Zack in {}. Nothing was changed.",
                root.display()
            ));
        }
        let _alone = owned::lock(root).map_err(|e| e.to_string())?;
        let left = owned::remove(root)?;
        tell();
        Ok(left)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_app_goes_where_the_command_line_looks_for_it() {
            let at = place(None).unwrap();
            assert!(at.ends_with(zack_proto::place::LINUX_APP), "{at:?}");
            assert!(at.starts_with(std::env::var_os("HOME").unwrap()), "{at:?}");
        }

        /// The whole way with the real program of this test, below a folder of its own.
        #[test]
        fn installed_twice_and_removed_it_leaves_only_what_it_did_not_bring() {
            let lab = std::env::temp_dir().join(format!("zack-install-{}", uuid::Uuid::new_v4()));
            let share = lab.join("download/share/icons/hicolor/64x64/apps");
            fs::create_dir_all(&share).unwrap();
            fs::create_dir_all(lab.join("download/bin")).unwrap();
            fs::write(share.join("zack-app.png"), "icon").unwrap();
            fs::write(lab.join("download/bin/other"), "not ours").unwrap();
            let exe = lab.join("download/bin/zack-app");
            fs::write(&exe, "program").unwrap();
            let root = place(Some(lab.join("opt/zack"))).unwrap();
            install(&root, &exe, false).unwrap();
            assert!(!root.join("bin/other").exists());
            assert!(super::super::root(&root.join("bin/zack-app")).is_some());
            // Rune reads its note. Without it there is no update in place.
            assert!(unpacked::read_install_receipt(&root).is_some());
            fs::write(root.join("notes.txt"), "mine").unwrap();
            fs::write(lab.join("opt/zack/.app.rollback-notes"), "mine").unwrap();
            install(&root, &exe, false).unwrap();
            assert_eq!(
                uninstall(&root).unwrap().inside,
                [PathBuf::from("notes.txt")]
            );
            assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "mine");
            assert!(lab.join("opt/zack/.app.rollback-notes").exists());
            assert!(!root.join("bin").exists() && !root.join("share").exists());
            // An entry that somebody changed is named, with the way to remove it.
            install(&root, &exe, false).unwrap();
            let entry = lab.join("it's/zack.desktop");
            let text = format!("Exec={}/bin/zack-app %U\n", root.display());
            owned::show(&root, vec![(entry.clone(), text.clone().into_bytes())]).unwrap();
            fs::write(&entry, text + "Comment=mine\n").unwrap();
            let said = gone(&root, &uninstall(&root).unwrap());
            let rm = format!(
                "run: rm '{}'\n",
                entry.display().to_string().replace('\'', r"'\''")
            );
            assert!(
                said.contains(&rm) && said.contains("leads to nothing"),
                "{said}"
            );
            assert!(
                !said.contains("Zack is removed") && entry.exists(),
                "{said}"
            );
            // Rune's own note alone proves nothing.
            let theirs = lab.join("theirs/app");
            fs::create_dir_all(theirs.join("bin")).unwrap();
            for (name, bytes, _) in files(&exe).unwrap() {
                let at = theirs.join(name);
                fs::create_dir_all(at.parent().unwrap()).unwrap();
                fs::write(at, bytes).unwrap();
            }
            assert!(install(&theirs, &exe, false).is_err() && uninstall(&theirs).is_err());
            assert!(theirs.join("bin/zack-app").exists());
            fs::remove_dir_all(lab).unwrap();
        }
    }
}
#[cfg(target_os = "linux")]
pub(super) use os::refresh;
#[cfg(windows)]
pub(super) use os::tidy;

#[cfg(windows)]
mod os {
    use super::*;
    use crate::platform::{bench, desk};
    use crate::signin;
    use rune_update::win_install::{self as win, ProductSpec};
    use std::fs;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    const EXE: &str = "zack-app.exe";

    #[derive(Default)]
    struct Flags {
        root: Option<PathBuf>,
        payload: Option<PathBuf>,
        wait: Option<u32>,
        desktop: bool,
        stay: bool,
        quiet: bool,
        anyway: bool,
    }
    fn flags(args: &[OsString]) -> Result<Flags, String> {
        let mut f = Flags::default();
        let mut args = args.iter();
        while let Some(a) = args.next() {
            let mut value = || args.next().ok_or(format!("{} needs a value", a.display()));
            match a.to_str().unwrap_or_default() {
                "--root" => f.root = Some(value()?.into()),
                "--payload" => f.payload = Some(value()?.into()),
                "--wait" => f.wait = value()?.to_str().and_then(|v| v.parse().ok()),
                "--desktop-shortcut" => f.desktop = true,
                "--no-launch" => f.stay = true,
                "--quiet" => f.quiet = true,
                // The person read what stays and wants the app gone all the same.
                "--anyway" => f.anyway = true,
                // Zack never removes what a person wrote.
                "--purge" => {}
                _ => return Err(format!("unknown flag {}", a.display())),
            }
        }
        Ok(f)
    }

    pub(super) fn run(first: &str, args: &[OsString]) -> Option<Result<String, String>> {
        // `rune bundle` looks for this mark before it makes a setup of a program.
        std::hint::black_box(&win::WIN_INSTALL_MARKER);
        let mode = ["--install-windows", "--uninstall", "--uninstall-cleanup"].contains(&first);
        let flags = match flags(&args[usize::from(mode)..]) {
            Ok(f) => f,
            Err(e) if mode => return Some(Err(e)),
            Err(_) => return None,
        };
        let quiet = flags.quiet;
        let done = match first {
            "--uninstall" => uninstall(flags),
            "--uninstall-cleanup" => clean(flags),
            _ => match install(flags) {
                // A plain start of the app.
                Ok(None) if !mode => return None,
                done => done.map(|text| text.unwrap_or_else(|| "There is no package".into())),
            },
        };
        // A person who double-clicked sees no console.
        if !quiet && let Err(e) = &done {
            use rune_update::dialog::{Kind, alert};
            alert(Kind::Error, "Zack", e);
        }
        if first == "--uninstall-cleanup" {
            forget();
        }
        Some(done)
    }
    /// This copy of the program was only there to remove the installed one. It cannot remove itself.
    fn forget() {
        use std::os::windows::process::CommandExt as _;
        let exe = std::env::current_exe().unwrap_or_default();
        let name = exe.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with(COPY) {
            let mut run = signin::behind("cmd.exe");
            run.raw_arg(r#"/d /c ping -n 4 127.0.0.1 >nul & del "%ZACK_COPY%""#);
            let _ = run
                .env("ZACK_COPY", &exe)
                .current_dir(std::env::temp_dir())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
    }
    const COPY: &str = "zack-uninstall-";

    /// `package.sh` writes another last word into the setup. One that was cut off has lost its package,
    /// but still knows what it is.
    static KIND: [u8; 16] = *b"zack-app is: app";

    /// The setup is this program with the package behind it.
    fn install(f: Flags) -> Result<Option<String>, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let packed = win::read_overlay_from_path(&exe);
        if f.payload.is_none() && !matches!(packed, Ok(Some(_))) {
            return match std::hint::black_box(&KIND).ends_with(b"set") {
                true => Err("This download is not complete. Download it again.".into()),
                false => Ok(None),
            };
        }
        let packed = packed?;
        let mut spec = update::product();
        if let Some(p) = &packed {
            spec.version.clone_from(&p.meta.version);
        }
        let chosen = f.root.as_deref().map(|r| r.join(HOME));
        let at = win::InstallLocation::resolve(&spec, chosen.as_deref())?;
        let root = at.root().to_path_buf();
        owned::may_take(&root, chosen.is_some())?;
        let (_alone, made) = owned::lock(&root).map_err(|e| e.to_string())?;
        if !close_app(&root) {
            return Err("Zack is still running. Quit it and start the installer again.".into());
        }
        let tree = root.with_file_name(format!(".new-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&tree).map_err(|e| format!("{}: {e}", tree.display()))?;
        let unpacked = match (&f.payload, &packed) {
            (Some(file), _) => win::extract_archive(file, &tree),
            (None, Some(p)) => fs::File::open(&exe)
                .map_err(|e| e.to_string())
                .and_then(|mut file| win::extract_overlay_payload(&mut file, p, &tree)),
            (None, None) => Err("there is no package".into()),
        };
        let done = unpacked.and_then(|()| {
            let top = top(&tree).ok_or("the package holds no Zack")?;
            at.revalidate(&spec)?;
            note(&spec, &top, &root)?;
            let package = files(&top).map_err(|e| format!("{}: {e}", top.display()))?;
            owned::install(&root, &package, &spec.version, made)
        });
        // Made a moment ago, under a name nobody else has.
        win::remove_dir(&tree);
        done.map_err(|e| format!("Zack was not installed: {e}"))?;
        owned::sweep_old(&root);
        enter(spec, &root, f.desktop)?;
        if !f.stay {
            let mut start = Command::new(root.join(EXE));
            start.current_dir(win::folders::profile().unwrap_or(std::env::temp_dir()));
            start.spawn().map_err(|e| e.to_string())?;
        }
        Ok(Some(format!("Zack is installed in {}", root.display())))
    }
    /// Rune's note about the installation at `root`, among the files that go there. Rune itself
    /// would write over whatever has that name later.
    fn note(spec: &ProductSpec, tree: &Path, root: &Path) -> Result<(), String> {
        win::write_receipt(spec, tree)?;
        let at = tree.join(owned::NOTE);
        let read = || -> std::io::Result<()> {
            let mut note: serde_json::Value = serde_json::from_slice(&fs::read(&at)?)?;
            note["root"] = root.to_string_lossy().into();
            fs::write(&at, serde_json::to_vec(&note)?)
        };
        read().map_err(|e| format!("{}: {e}", at.display()))
    }
    fn files(top: &Path) -> std::io::Result<Vec<owned::File>> {
        let mut out = vec![];
        for rel in owned::leaves(top) {
            let name: Vec<_> = rel.iter().map(|p| p.to_string_lossy()).collect();
            out.push((name.join("/"), fs::read(top.join(&rel))?, false));
        }
        // What comes first is written last, and that is the app.
        out.sort_by_key(|(name, ..)| (name != EXE, !name.ends_with(".exe")));
        Ok(out)
    }
    /// The archive holds the files, or one folder with them.
    fn top(tree: &Path) -> Option<PathBuf> {
        let below = fs::read_dir(tree).ok()?.flatten().map(|e| e.path());
        std::iter::once(tree.to_path_buf())
            .chain(below)
            .find(|d| d.join(EXE).is_file())
    }
    /// Tells Windows about the installation: the Start menu, Apps & features, links, the search path.
    fn enter(spec: ProductSpec, root: &Path, desktop: bool) -> Result<(), String> {
        let io = |e: std::io::Error| format!("{}: {e}", root.display());
        let mut r = owned::Record::of(root).ok_or("the receipt is gone")?;
        let exe = root.join(EXE);
        let dirs = [
            win::folders::programs(),
            win::folders::desktop().filter(|_| desktop),
        ];
        let links = |name: &str| -> Vec<PathBuf> {
            let dirs = dirs.iter().flatten();
            dirs.map(|dir| dir.join(format!("{name}.lnk"))).collect()
        };
        // A name that is free or Zack's.
        let free = |link: &PathBuf| {
            !owned::there(link) || r.desk.shortcuts.contains(link) && desk::leads(link, &exe)
        };
        let name = names()
            .find(|name| links(name).iter().all(free))
            .ok_or("every name for a shortcut is taken")?;
        r.desk.shortcuts.extend(links(&name));
        r.write(root).map_err(io)?;
        // One that is there already may have a hotkey or a flag of the person by now.
        for link in links(&name).iter().filter(|link| !owned::there(link)) {
            let (id, clsid) = (&spec.app_id, spec.toast_activator());
            let start = win::folders::profile().unwrap_or(root.into());
            win::shortcut::create(link, &exe, id, Some(&clsid), &spec.name, &start)?;
        }
        win::registry::write_entry(&spec, root, 0)?;
        win::refresh(&spec.with_shortcut_basename(name), root)?;
        if let Err(e) = desk::claim(&desk::Hive::default(), root, EXE) {
            eprintln!("zack-app: links or the search path: {e}");
        }
        win::folders::associations_changed();
        Ok(())
    }
    fn names() -> impl Iterator<Item = String> {
        let more = (2..100).map(|n| format!("Zack (app {n})"));
        [crate::platform::NAME.into(), "Zack (app)".into()]
            .into_iter()
            .chain(more)
    }

    /// At the start of the installed app: what ran while its place was needed may have ended.
    pub fn tidy() {
        let exe = std::env::current_exe().unwrap_or_default();
        if let Some(root) = exe
            .parent()
            .filter(|root| owned::Record::of(root).is_some())
        {
            owned::sweep_old(root);
        }
    }

    /// Only the window. Whoever has an agent open keeps it, and its `zack.exe` goes on running.
    fn close_app(root: &Path) -> bool {
        let app = root.join(EXE);
        // Nothing lies below a file, so this names the one program.
        win::close_for_install(&app, Some(&app), Duration::from_secs(10), true)
    }

    fn uninstall(f: Flags) -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let root = f
            .root
            .clone()
            .or_else(|| win::installed_root(&update::product()))
            .or_else(|| exe.parent().map(Path::to_path_buf))
            .ok_or("there is no Zack here")?;
        if owned::Record::of(&root).is_none() {
            return clean(Flags {
                root: Some(root),
                ..f
            });
        }
        let inside = |p: &Path| p.ancestors().any(|a| win::same_path(a, &root));
        if !inside(&exe) {
            return clean(Flags {
                root: Some(root),
                ..f
            });
        }
        // A running program cannot be deleted, so a copy does it.
        let pid = std::process::id();
        let copy = std::env::temp_dir().join(format!("{COPY}{pid}.exe"));
        fs::copy(&exe, &copy).map_err(|e| e.to_string())?;
        let mut run = Command::new(copy);
        run.args(["--uninstall-cleanup", "--wait", &pid.to_string(), "--root"])
            .arg(&root)
            .current_dir(std::env::temp_dir());
        for (yes, flag) in [(f.quiet, "--quiet"), (f.anyway, "--anyway")] {
            if yes {
                run.arg(flag);
            }
        }
        run.spawn().map_err(|e| e.to_string())?;
        Ok("Zack is being removed".into())
    }
    fn clean(f: Flags) -> Result<String, String> {
        if let Some(pid) = f.wait {
            for _ in 0..300 {
                if win::process_gone(pid) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let root = f.root.ok_or("--root is missing")?;
        let Some(record) = owned::Record::of(&root) else {
            return Err(format!(
                "There is no Zack in {}. Nothing was changed.",
                root.display()
            ));
        };
        let alone = owned::lock(&root).map_err(|e| e.to_string())?;
        // The agents first. Only the command knows what it wrote for them, and it is in this folder.
        let mut said = match disconnect(&root, &record) {
            Ok(text) => text,
            Err(why) if f.anyway => why,
            Err(why) if f.quiet => return Err(why),
            Err(why) => {
                let ask =
                    format!("{why}\n\nRemove the app all the same? What is named above stays.");
                if !rune_update::dialog::confirm("Zack", &ask, "Remove the app", "Keep Zack") {
                    return Ok("Zack is still installed".into());
                }
                why
            }
        };
        if !said.is_empty() {
            said.push('\n');
        }
        if !close_app(&root) {
            return Err("Zack is still running. Quit it and try again.".into());
        }
        // What the updater left beside the folder, such as a version that waits.
        for left in update::dir()
            .iter()
            .flat_map(|d| bench::leftovers(d, &root))
        {
            let _ = match left.is_dir() {
                true => {
                    // An agent may still run the command of the version before.
                    for rel in owned::leaves(&left) {
                        let file = left.join(rel);
                        if !file.is_file() {
                            continue;
                        }
                        let _ = owned::discard(&file, root.parent());
                    }
                    win::remove_dir(&left)
                }
                false => fs::remove_file(left).is_ok(),
            };
        }
        // The files first. If one cannot go, Zack is still in Apps & features for another try.
        let left = owned::remove(&root)?;
        desk::release(&desk::Hive::default(), &record.desk, &root.join(EXE));
        // Shortcuts are done, so Rune gets a name that none has.
        let spec = update::product().with_shortcut_basename(uuid::Uuid::new_v4().to_string());
        win::unregister(&spec, &root);
        drop(alone);
        owned::sweep_around(&root, &record);
        if left != owned::Left::default() && !f.quiet {
            use rune_update::dialog::{Kind, alert};
            alert(Kind::Info, "Zack", &gone(&root, &left));
        }
        Ok(said + &gone(&root, &left))
    }
    /// Lets the command take back what it set up on this computer: the entries of agents, the helper
    /// in the background and its start. Err is what stays and why.
    fn disconnect(root: &Path, record: &owned::Record) -> Result<String, String> {
        const CLI: &str = "zack.exe";
        const LIMIT: Duration = Duration::from_secs(180);
        match record.has(root, CLI) {
            None => return Ok(String::new()),
            Some(true) => {}
            Some(false) => {
                return Err(format!(
                    "{} is missing or was changed, so what Zack set up for agents stays.",
                    root.join(CLI).display()
                ));
            }
        }
        let data = crate::app::data_dir().ok_or("there is no data folder")?;
        let mut run = signin::behind(root.join(CLI));
        run.args(["setup", "uninstall", "--data"]).arg(data);
        run.current_dir(std::env::temp_dir()).stdin(Stdio::null());
        run.stdout(Stdio::piped()).stderr(Stdio::piped());
        let failed = |e: std::io::Error| format!("The agents are still connected: {e}");
        let child = run.spawn().map_err(failed)?;
        let (tell, done) = std::sync::mpsc::channel();
        std::thread::spawn(move || tell.send(child.wait_with_output()));
        let done = done.recv_timeout(LIMIT);
        let done =
            done.map_err(|_| "The agents are still connected: the command does not answer")?;
        let done = done.map_err(failed)?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
        let said = format!("{}\n{}", text(&done.stdout), text(&done.stderr));
        let said = said.trim().to_owned();
        match (done.status.success(), said.is_empty()) {
            (true, _) => Ok(said),
            (false, false) => Err(said),
            (false, true) => Err(format!("The agents are still connected: {}", done.status)),
        }
    }
}
