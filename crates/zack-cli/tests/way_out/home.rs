//! A whole home folder instead of one file. The real `install.sh` and the real `zack` run in a
//! home full of files that are not Zack's, in and around every place that Zack touches. The person
//! works on in between. Afterwards everything of theirs is as they left it, down to the byte, the
//! mode and the link, and whatever of Zack is still there was named.
//!
//! Only programs that belong to another system or to the network are replaced.
use super::{CODEX, CURSOR, Dice, HERMES, Kind, OPENCODE, chmod, sign_in};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};
use zack_cli::profile::Store;
use zack_proto::Id;

const NEWER: &str = ".config/opencode/opencode.jsonc";
pub const COMMAND: &str = ".local/bin/zack";
pub const VIEWER: &str = ".local/bin/zack-app";
const SKILL: &str = ".claude/skills/zack/SKILL.md";
const HOOK: &str = "node /opt/bin/zack hook stop claude";

/// A signed release and stand-ins for the network and the other system.
struct Release {
    dir: PathBuf,
    /// A server that knows this sign-in.
    origin: String,
}
fn program(path: &Path, text: &str) {
    super::script::program(path, &format!("#!/bin/sh\n{text}\n"));
}
pub fn plist(id: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n<key>CFBundleName</key><string>Zack</string>\n<key>CFBundleIdentifier</key>\n<string>{id}</string>\n<key>CFBundleExecutable</key><string>zack-app</string>\n</dict></plist>\n"
    )
}
const SEAL: &str = "find . -type f ! -path '*/_CodeSignature/*' | sort | xargs sha256sum";
/// Signs an app the way that the stand-in for `codesign` checks it.
pub fn seal(app: &Path) {
    fs::create_dir_all(app.join("Contents/_CodeSignature")).unwrap();
    let line = format!("{SEAL} >Contents/_CodeSignature/CodeResources");
    sh(app, &line);
}
fn sh(dir: &Path, line: &str) -> String {
    let out = Command::new("sh")
        .args(["-ec", line])
        .current_dir(dir)
        .output();
    let out = out.unwrap();
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{line}: {why}");
    String::from_utf8(out.stdout).unwrap()
}
fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(&stream);
                let (mut first, mut length) = (String::new(), 0);
                let _ = reader.read_line(&mut first);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) < 3 {
                        break;
                    }
                    let line = line.to_lowercase();
                    if let Some(n) = line.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let _ = reader.take(length).read_to_end(&mut vec![]);
                let brief = json!({"actor":Id::from_u128(2),"through":"1","open":[],"unread":[],"changes":[],"more":false});
                let (status, body) = match first.split(' ').nth(1).unwrap_or_default() {
                    "/api/v1/op/prime" => (200, json!({"data":brief,"event_id":null,"seq":"1"})),
                    "/oauth/revoke" => (200, json!({})),
                    _ => (
                        404,
                        json!({"error":{"code":"not_found","message":"no","next_step":"no"}}),
                    ),
                };
                let body = body.to_string();
                let _ = write!(
                    &stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    origin
}
/// The new app, as it is on its disk image.
pub fn bundle() -> PathBuf {
    release().dir.join("release/mac/Zack.app")
}
fn release() -> &'static Release {
    static ONE: OnceLock<Release> = OnceLock::new();
    ONE.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("zack-release-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let release = dir.join("release");
        let zack = format!("exec '{}' \"$@\"", env!("CARGO_BIN_EXE_zack"));
        // Like the real one, it looks after its own files and refuses those of others.
        let app = r#"lib="$HOME/.local/lib/zack-app/app" bin="$HOME/.local/bin/zack-app"
case $1 in
--install-linux)
  mkdir -p "$lib/bin" "$HOME/.local/bin"; cp "$0" "$lib/bin/zack-app"; cp "${0%-app}" "$lib/bin/zack"
  if [ -e "$bin" ] && [ "$(readlink "$bin")" != "$lib/bin/zack-app" ]; then echo refusing >&2; exit 0; fi
  ln -sfn "$lib/bin/zack-app" "$bin";;
--uninstall-linux)
  if [ -e "$HOME/refuse" ]; then cat "$HOME/refuse" >&2; exit 1; fi
  if [ -e "$HOME/says" ]; then cat "$HOME/says"; fi
  if [ "$(readlink "$bin")" = "$lib/bin/zack-app" ]; then rm -f "$bin"; fi
  rm -rf "$HOME/.local/lib/zack-app"; rmdir "$HOME/.local/lib" 2>/dev/null || :;;
esac"#;
        for system in ["unknown-linux-gnu", "apple-darwin"] {
            program(&release.join(format!("zack-x86_64-{system}")), &zack);
        }
        program(&release.join("Zack/bin/zack"), &zack);
        program(&release.join("Zack/bin/zack-app"), app);
        let bundle = release.join("mac/Zack.app/Contents");
        program(&bundle.join("MacOS/zack-app"), app);
        program(&bundle.join("Resources/bin/zack"), &zack);
        fs::write(bundle.join("Info.plist"), plist("io.github.duozokker.zack")).unwrap();
        seal(&release.join("mac/Zack.app"));
        sh(
            &release,
            "tar -czf Zack-linux-x64.tar.gz Zack; tar -cf Zack-macos.zip -C mac Zack.app
             sha256sum zack-* Zack-* >SHA256SUMS
             openssl genpkey -algorithm ed25519 -out ../key.pem 2>/dev/null
             openssl pkeyutl -sign -inkey ../key.pem -rawin -in SHA256SUMS -out SHA256SUMS.sig",
        );
        let bin = dir.join("bin");
        program(
            &bin.join("curl"),
            &format!(
                "while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift;; https://*) url=$1;; esac; shift; done\ncp '{}'/\"${{url##*/}}\" \"$out\"",
                release.display()
            ),
        );
        // Like the real one, it sees a changed file and one that nobody sealed.
        program(
            &bin.join("codesign"),
            &format!("for app; do :; done; cd \"$app\" && [ \"$({SEAL})\" = \"$(cat Contents/_CodeSignature/CodeResources)\" ]"),
        );
        let system = "case $1 in -s) echo $SYSTEM;; *) echo x86_64;; esac";
        program(&bin.join("uname"), system);
        let ditto = "[ \"$1\" != -x ] || { mkdir -p \"$4\"; exec tar -xf \"$3\" -C \"$4\"; }\n[ ! -e \"$HOME/full\" ] || { echo 'ditto: No space left' >&2; exit 1; }\n[ \"$1\" != --noqtn ] || shift\nexec cp -R \"$1\" \"$2\"";
        program(&bin.join("ditto"), ditto);
        // The parts of macOS that `tidy/mac.js` asks. The script itself needs a Mac.
        let script = r#"shift 4; verb=$1; shift
case $verb in
known) echo '[]';;
allowed) if [ -e "$HOME/ask" ]; then echo '[false,false,false,false]'; else echo '[true,true,true,false]'; fi;;
trash)
  if [ -e "$HOME/locked" ]; then echo '{"why":"You have no permission."}'; exit; fi
  mkdir -p "$HOME/.Trash"; to=$HOME/.Trash/${1##*/}; while [ -e "$to" ]; do to=$to.2; done
  mv "$1" "$to" && [ ! -e "$HOME/dies" ] || kill -SEGV $$
  echo "{\"to\":\"$to\"}";;
esac"#;
        program(&bin.join("osascript"), script);
        let found = r#"[ ! -d "$HOME/Downloads" ] || find "$HOME/Downloads" -name Zack.app"#;
        program(&bin.join("mdfind"), found);
        // A sign-in shell has no path there.
        let ps = "[ ! -e \"$HOME/silent\" ] || exit 1; echo /sbin/launchd; echo -zsh; [ ! -e \"$HOME/open\" ] || cat \"$HOME/open\"";
        program(&bin.join("ps"), ps);
        for (name, text) in [("open", ""), ("nohup", ""), ("sysctl", "exit 1"), ("pgrep", "exit 1")] {
            program(&bin.join(name), text);
        }
        let key = sh(&dir, "openssl pkey -in key.pem -pubout");
        let origin = server();
        let text = include_str!("../../../zack-server/src/install.sh")
            .replace("@BASE@", "https://release.example")
            .replace("@KEY@", key.trim_end())
            .replace("@SSH_KEY@", "")
            .replace("@FROM@", &origin)
            .replace("@CODE@", "")
            .replace("@ORIGIN@", &origin);
        fs::write(dir.join("install.sh"), text).unwrap();
        Release { dir, origin }
    })
}

/// One thing of a home: a folder, a link or a file, with its mode and every byte.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Folder(u32),
    Link(PathBuf),
    File(u32, Vec<u8>),
}
pub type Tree = BTreeMap<String, Item>;
/// The folder itself is in it, as "". Whatever cannot be read is an error of the test.
pub fn tree(root: &Path) -> Tree {
    let mut found = Tree::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(path) = open.pop() {
        let meta = fs::symlink_metadata(&path).unwrap();
        let mode = meta.permissions().mode() & 0o7777;
        let item = if meta.is_symlink() {
            Item::Link(fs::read_link(&path).unwrap())
        } else if meta.is_dir() {
            open.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            Item::Folder(mode)
        } else {
            Item::File(mode, fs::read(&path).unwrap())
        };
        let name = path.strip_prefix(root).unwrap().to_str().unwrap();
        found.insert(name.into(), item);
    }
    found
}
/// The letters and digits of a text, sorted. A piece that is cut out of a file may begin anywhere
/// in itself: `"a":1,"b":2` without `"b":2` is also `"a":1` with `,"b":2` or `"b":2,` more.
fn letters(bytes: &[u8]) -> Vec<u8> {
    let mut all: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(u8::is_ascii_alphanumeric)
        .collect();
    all.sort_unstable();
    all
}
/// Whether two files are the same bytes but for one piece, and that piece is one of these.
fn is_only(with: &[u8], without: &[u8], pieces: &[String]) -> bool {
    let same = |a: &mut dyn Iterator<Item = (&u8, &u8)>| a.take_while(|(a, b)| a == b).count();
    let head = same(&mut with.iter().zip(without));
    let (with, without) = (&with[head..], &without[head..]);
    let tail = same(&mut with.iter().rev().zip(without.iter().rev()));
    let (more, less) = (&with[..with.len() - tail], &without[..without.len() - tail]);
    // The braces of an empty file have the piece in place of their blanks. In front of a comment
    // there was one comma more.
    let more = match less.trim_ascii() {
        b"" => Some(more),
        _ => more
            .strip_prefix(b",")
            .and_then(|more| more.strip_prefix(less)),
    };
    let more = more.map(letters);
    pieces
        .iter()
        .any(|piece| Some(letters(piece.as_bytes())) == more)
}
fn kind(path: &str) -> Option<Kind> {
    match path {
        CODEX => Some(Kind::Toml),
        HERMES => Some(Kind::Yaml),
        CURSOR
        | OPENCODE
        | NEWER
        | ".claude.json"
        | ".gemini/settings.json"
        | ".gemini/antigravity/mcp_config.json"
        | ".gemini/config/mcp_config.json" => Some(Kind::Json),
        _ => None,
    }
}
fn section(path: &str) -> &'static str {
    match path {
        OPENCODE | NEWER => "mcp",
        CODEX | HERMES => "mcp_servers",
        _ => "mcpServers",
    }
}

#[derive(Clone, Debug)]
pub enum Step {
    Install,
    Connect,
    /// One of the edits of `Kind::edit`, to a file of a client.
    Edit(&'static str, u64),
    /// More text at the end.
    More(&'static str),
    /// Another folder in the line that the installer wrote.
    Line,
    /// The person's own file, new or in place of the one that is there.
    Own(&'static str),
    /// The person moves the file to their dotfiles and leaves a link, or turns a link to those.
    Link(&'static str),
    /// Moves a file to the dotfiles and leaves a link to it.
    Move(&'static str),
    /// A link to an empty file of the person takes the place of the file.
    Empty(&'static str),
    Rename(&'static str, &'static str),
}
/// A home while a person works in it, with Zack and, in `own`, as it would be without.
pub struct Life {
    pub system: &'static str,
    pub home: PathBuf,
    pub own: Tree,
    /// Files that the person changed while an entry of Zack was in them. Their blanks around the
    /// entry are nobody's, so `own` does not know them. `run` watches every other byte.
    pub edited: Vec<String>,
    /// What a command did to things that the receipt does not name.
    pub wrong: Vec<String>,
    pub said: String,
    pub story: String,
}
impl Drop for Life {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}
impl Life {
    /// `before`: the files of the person, or a link for `-> target`.
    pub fn new(system: &'static str, before: &[(&'static str, String)]) -> Self {
        let home = std::env::temp_dir().join(format!("zh{:08x}", rand::random::<u32>()));
        fs::create_dir_all(home.join("apps")).unwrap();
        for (path, text) in before {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            match text.strip_prefix("-> ") {
                Some(target) => symlink(target, &path).unwrap(),
                None => fs::write(&path, text).unwrap(),
            }
        }
        // Zack's own folder is private, whoever made it.
        for (path, item) in tree(&home) {
            let private = path.starts_with(".config/zack");
            match item {
                Item::Folder(_) => chmod(&home.join(path), if private { 0o700 } else { 0o755 }),
                Item::File(..) => chmod(&home.join(path), if private { 0o600 } else { 0o644 }),
                Item::Link(_) => {}
            }
        }
        chmod(&home, 0o755);
        let own = tree(&home);
        Self {
            system,
            home,
            own,
            edited: vec![],
            wrong: vec![],
            said: String::new(),
            story: format!("{system}, before: {before:#?}\n"),
        }
    }
    fn profile(&self) -> &'static str {
        match self.system {
            "Darwin" => ".zprofile",
            _ => ".profile",
        }
    }
    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.home.join(path)).unwrap_or_default()
    }
    pub fn run(&mut self, command: &mut Command) -> bool {
        let release = release();
        let path = format!("{}:/usr/bin:/bin", release.dir.join("bin").display());
        let (before, mut pieces) = (tree(&self.home), self.pieces());
        let out = command
            .current_dir(&self.home)
            .env_clear()
            .env("ZACK_CREDENTIAL_STORE", "file")
            .env("HOME", &self.home)
            .env("ZACK_TEST_HOME", &self.home)
            .env("ZACK_HOME", self.home.join(".config/zack"))
            .env("ZACK_APPS_DIR", self.home.join("apps"))
            .env("ZACK_NO_CONNECT", "1")
            .env("SYSTEM", self.system)
            .env("DISPLAY", ":0")
            .env("PATH", path)
            .output()
            .unwrap();
        let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        self.story += &format!("{command:?}\n  {}\n{text}", out.status);
        self.said += &text;
        for (path, more) in self.pieces() {
            pieces.entry(path).or_default().extend(more);
        }
        let after = tree(&self.home);
        for path in self.own.keys() {
            let fine = match (before.get(path), after.get(path)) {
                (a, b) if a == b => true,
                (Some(Item::File(old, a)), Some(Item::File(new, b))) if old == new => {
                    let none = vec![];
                    let pieces = pieces.get(path).unwrap_or(&none);
                    is_only(a, b, pieces) || is_only(b, a, pieces)
                }
                _ => false,
            };
            if !fine {
                let (was, is) = (before.get(path), after.get(path));
                self.wrong
                    .push(format!("{command:?}: {path} was {was:?} and is {is:?}"));
            }
        }
        out.status.success()
    }
    /// What the receipt says that Zack put into files of the person, by file.
    fn pieces(&self) -> BTreeMap<String, Vec<String>> {
        let list = fs::read(self.home.join(".config/zack/receipt.json")).unwrap_or_default();
        let list: Value = serde_json::from_slice(&list).unwrap_or_default();
        let real = fs::canonicalize(&self.home).unwrap();
        let of = |field: &str| list[field].as_object().cloned().unwrap_or_default();
        let name = |path: &str| {
            // The person may have moved it behind a link since.
            let path = fs::canonicalize(path).unwrap_or_else(|_| path.into());
            let path = path.strip_prefix(&real);
            path.unwrap().to_str().unwrap().to_owned()
        };
        let mut found = BTreeMap::new();
        for (path, entry) in of("clients") {
            let launch = &entry["launch"];
            if launch["args"][0] == "hook" {
                // With as much around it as was not there yet.
                let one = format!(
                    "hooks type command command {} args {} timeout {}",
                    launch["command"],
                    launch["args"],
                    zack_cli::window::PATIENCE
                );
                let around = ["", "PermissionRequest", "hooks PermissionRequest"];
                found.insert(name(&path), around.map(|a| format!("{a} {one}")).into());
                continue;
            }
            let base = format!("zack command {} args {}", launch["command"], launch["args"]);
            // OpenCode has one list and two fields more.
            let one = format!(
                "zack type local enabled true command {} {}",
                launch["command"], launch["args"]
            );
            let sections = ["", "mcpServers", "mcp_servers", "mcp"];
            let all = [base, one];
            let all = all
                .iter()
                .flat_map(|e| sections.map(|s| format!("{s} {e}")));
            // In TOML the section is part of the name of the table.
            let all: Vec<String> = all.collect();
            // The person may have given the file the other name since.
            for other in [NEWER, OPENCODE]
                .iter()
                .filter(|_| path.contains("opencode"))
            {
                let other = real.join(other);
                found.insert(name(other.to_str().unwrap()), all.clone());
            }
            found.insert(name(&path), all);
        }
        for (path, line) in of("lines") {
            found.insert(name(&path), vec![line["text"].as_str().unwrap().into()]);
        }
        found
    }
    pub fn zack(&mut self, args: &[&str]) -> bool {
        self.run(Command::new(env!("CARGO_BIN_EXE_zack")).args(args))
    }
    pub fn script(&mut self, args: &[&str]) -> bool {
        self.run(
            Command::new("sh")
                .arg(release().dir.join("install.sh"))
                .args(args),
        )
    }
    /// Files on the disk and in `own` change in the same way.
    fn change(&mut self, path: &str, edit: impl Fn(&str) -> String) {
        let real = self.home.join(path);
        if real.is_file() {
            fs::write(&real, edit(&self.read(path))).unwrap();
        }
        let edit = |text: &[u8]| edit(std::str::from_utf8(text).unwrap()).into_bytes();
        // Through the link, if there is one.
        let mut name = path.to_owned();
        while let Some(Item::Link(to)) = self.own.get(&name) {
            name = to.to_str().unwrap().trim_start_matches("../").into();
        }
        if let Some(Item::File(_, text)) = self.own.get_mut(&name) {
            *text = edit(text);
        } else if self.home.join(&name).is_file() {
            // Zack made the file. From now on it holds something of the person.
            let mode = self.mode(&name);
            self.own.insert(name, Item::File(mode, edit(b"")));
        }
    }
    fn mode(&self, path: &str) -> u32 {
        let meta = fs::metadata(self.home.join(path)).unwrap();
        meta.permissions().mode() & 0o7777
    }
    pub fn step(&mut self, step: &Step) {
        self.story += &format!("{step:?}\n");
        match *step {
            Step::Install => {
                self.script(&[]);
            }
            Step::Connect => {
                if !self.home.join(".config/zack").exists() {
                    // Zack makes its folder itself, or it cannot know that it was its own.
                    self.zack(&["doctor"]);
                }
                let store = Store::open(self.home.join(".config/zack")).unwrap();
                if store.list().unwrap().is_empty() {
                    sign_in(&store, &release().origin);
                }
                self.zack(&["doctor"]);
            }
            Step::Edit(path, what) => {
                let kind = kind(path).unwrap();
                let there = |t: &Tree| matches!(t.get(path), Some(Item::File(..) | Item::Link(_)));
                if !there(&self.own) || !self.home.join(path).is_file() {
                    return;
                }
                let read = |t: &str| kind.read(t).ok();
                let own = match &self.own[path] {
                    Item::File(_, text) => String::from_utf8(text.clone()).unwrap(),
                    Item::Link(to) => {
                        let to = to.to_str().unwrap().trim_start_matches("../");
                        match self.own.get(to) {
                            Some(Item::File(_, text)) => String::from_utf8(text.clone()).unwrap(),
                            _ => self.read(path),
                        }
                    }
                    _ => self.read(path),
                };
                // What nobody can read, nobody edits by its structure either.
                let (Some(data), Some(_)) = (read(&own), read(&self.read(path))) else {
                    return;
                };
                let blank = kind == Kind::Json && data.is_null();
                // A strict reader knows no comments.
                let comment = kind == Kind::Json && what == 3 && section(path) != "mcp";
                if comment || blank && matches!(what, 3 | 6) {
                    return;
                }
                let real = fs::canonicalize(self.home.join(path)).unwrap();
                let real = real.strip_prefix(fs::canonicalize(&self.home).unwrap());
                let real = real.unwrap().to_str().unwrap().to_owned();
                if self.pieces().contains_key(&real) {
                    self.edited.push(real);
                }
                self.change(path, |text| kind.edit(what, text, section(path)));
            }
            Step::More(path) => self.change(path, |text| {
                let end = if text.is_empty() || text.ends_with('\n') {
                    ""
                } else {
                    "\n"
                };
                format!("{text}{end}export MORE=1\n")
            }),
            Step::Line => {
                let profile = self.profile();
                let before = self.read(profile);
                let after = before.replace("export PATH=\"", "export PATH=\"/opt/mytools:");
                if after != before {
                    fs::write(self.home.join(profile), &after).unwrap();
                    let mode = self.mode(profile);
                    let mut name = profile.to_owned();
                    while let Some(Item::Link(to)) = self.own.get(&name) {
                        name = to.to_str().unwrap().trim_start_matches("../").into();
                    }
                    self.own.insert(name, Item::File(mode, after.into_bytes()));
                }
            }
            Step::Own(path) => {
                let real = self.home.join(path);
                // Not into a folder that is not there, and not over a folder.
                if !real.parent().unwrap().is_dir() || real.is_dir() {
                    return;
                }
                let _ = fs::remove_file(&real);
                fs::write(&real, format!("my own {path}\n")).unwrap();
                chmod(&real, 0o600);
                let text = format!("my own {path}\n");
                self.own
                    .insert(path.into(), Item::File(0o600, text.into_bytes()));
                self.keep_folders(path);
            }
            Step::Link(path) => {
                let real = self.home.join(path);
                let name = format!("kept/{}", path.rsplit('/').next().unwrap());
                let kept = self.home.join(&name);
                if !real.is_file() || kept.exists() {
                    return;
                }
                fs::create_dir_all(self.home.join("kept")).unwrap();
                fs::copy(&real, &kept).unwrap();
                fs::remove_file(&real).unwrap();
                symlink(&kept, &real).unwrap();
                let item = Item::File(self.mode(&name), fs::read(&kept).unwrap());
                self.own.insert(name.clone(), item);
                self.own.insert(path.into(), Item::Link(kept));
                self.keep_folders(&name);
                self.keep_folders(path);
            }
            Step::Move(path) => {
                let old = self.home.join(path);
                let name = format!("dot/moved-{}", path.rsplit('/').next().unwrap());
                let new = self.home.join(&name);
                let plain = fs::symlink_metadata(&old).is_ok_and(|m| m.is_file());
                if !plain || new.exists() {
                    return;
                }
                fs::create_dir_all(new.parent().unwrap()).unwrap();
                fs::rename(&old, &new).unwrap();
                let up = "../".repeat(path.matches('/').count());
                let link = Path::new(&up).join(&name);
                symlink(&link, &old).unwrap();
                // One that Zack made is the person's from now on, without what Zack wrote.
                let none = Item::File(self.mode(&name), vec![]);
                let item = self.own.remove(path).unwrap_or(none);
                self.own.insert(name.clone(), item);
                self.own.insert(path.into(), Item::Link(link));
                if self.edited.iter().any(|e| e == path) {
                    self.edited.push(name.clone());
                }
                self.keep_folders(&name);
                self.keep_folders(path);
            }
            Step::Empty(path) => {
                let real = self.home.join(path);
                let name = format!("dot/empty-{}", path.rsplit('/').next().unwrap());
                let empty = self.home.join(&name);
                if !real.is_file() || empty.exists() {
                    return;
                }
                fs::create_dir_all(empty.parent().unwrap()).unwrap();
                fs::write(&empty, "").unwrap();
                chmod(&empty, 0o640);
                fs::remove_file(&real).unwrap();
                symlink(&empty, &real).unwrap();
                self.edited.retain(|e| e != path);
                self.own.insert(name.clone(), Item::File(0o640, vec![]));
                self.own.insert(path.into(), Item::Link(empty));
                self.keep_folders(&name);
                self.keep_folders(path);
            }
            Step::Rename(from, to) => {
                let (old, new) = (self.home.join(from), self.home.join(to));
                if old.is_file() && !new.exists() && self.own.contains_key(from) {
                    fs::rename(old, new).unwrap();
                    let item = self.own.remove(from).unwrap();
                    self.own.insert(to.into(), item);
                    if self.edited.iter().any(|e| e == from) {
                        self.edited.push(to.into());
                    }
                }
            }
        }
    }
    /// Every folder with a file of the person in it has to stay.
    fn keep_folders(&mut self, path: &str) {
        for dir in Path::new(path).ancestors().skip(1) {
            let name = dir.to_str().unwrap().to_owned();
            if !name.is_empty() && !self.own.contains_key(&name) {
                let mode = self.mode(&name);
                self.own.insert(name, Item::Folder(mode));
            }
        }
    }
    /// Ends it the way a person does. Everything that is wrong afterwards, one line each.
    fn end(mut self) -> Vec<String> {
        self.said.clear();
        self.zack(&["disconnect"]);
        let gone = self.script(&["--uninstall"]);
        let left = tree(&self.home);
        let still = self.pieces();
        let mut wrong = std::mem::take(&mut self.wrong);
        for (path, own) in &self.own {
            let now = left.get(path);
            // `run` has seen that nothing but the entry went, and now it has to be gone.
            let edited = self.edited.contains(path) && !still.contains_key(path);
            if now == Some(own) || edited {
                continue;
            }
            // The line may stay if Zack says so.
            if let (Some(Item::File(mode, now)), Item::File(was, own)) = (now, own)
                && let Some(line) = still.get(path)
                && mode == was
                && is_only(now, own, line)
                && self.said.contains("the line in ")
            {
                continue;
            }
            wrong.push(format!("{path} was {own:?} and is {now:?}"));
        }
        let root = self.home.to_str().unwrap();
        let named = |path: &str| {
            // Whoever names a folder names what is in it.
            Path::new(path)
                .ancestors()
                .take_while(|p| *p == Path::new(path) || p.components().count() > 1)
                .any(|p| self.said.contains(&format!("{root}/{}", p.display())))
        };
        // An agent that is still connected needs everything else.
        if !self.said.contains("Zack stays for now") {
            for (path, item) in &left {
                let folder = matches!(item, Item::Folder(_));
                let filled = left.keys().any(|k| k.starts_with(&format!("{path}/")));
                if !self.own.contains_key(path) && !(folder && filled) && !named(path) {
                    wrong.push(format!("{path} stayed and nobody said so"));
                }
            }
        }
        for line in self.said.lines() {
            if let Some((name, _)) = line.trim().split_once(" of /")
                && line.starts_with("  ")
                && !left.contains_key(&format!(".config/zack/config-backup/{name}"))
            {
                wrong.push(format!("the copy {name} was named and is gone"));
            }
        }
        // `gone` is a promise.
        if gone && left.contains_key(".config/zack/profiles/test-0a1b2c3d/profile.json") {
            wrong.push("the sign-in stayed".into());
        }
        if !wrong.is_empty() {
            wrong.push(std::mem::take(&mut self.story));
        }
        wrong
    }
    /// Bytes that are no text, and a link to them, as they lie in every home.
    fn strange(&mut self) {
        fs::write(self.home.join("raw"), [0xff, 0, b'\n']).unwrap();
        chmod(&self.home.join("raw"), 0o640);
        symlink("raw", self.home.join("to-raw")).unwrap();
        self.own = tree(&self.home);
    }
}
fn live(system: &'static str, before: &[(&'static str, &str)], steps: &[Step]) {
    let before: Vec<_> = before.iter().map(|(p, t)| (*p, t.to_string())).collect();
    let mut life = Life::new(system, &before);
    life.strange();
    for step in steps {
        life.step(step);
    }
    let wrong = life.end();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// What the reviews found, each as one life.

#[test]
fn a_file_with_a_name_twice_is_touched_by_no_path() {
    let text =
        format!(r#"{{"theme":"night","theme":"day","hooks":{{"Stop":[{{"command":"{HOOK}"}}]}}}}"#);
    let files = [".gemini/settings.json", ".claude/settings.json"].map(|p| (p, &*text));
    live("Linux", &files, &[Step::Connect]);
}
#[test]
fn text_that_looks_like_a_hook_stays_outside_of_the_hooks() {
    let example = format!(r#"[{{"command":"{HOOK}","name":"my sample"}}]"#);
    let files = [
        (CURSOR, format!(r#"{{"examples":{example},"theme":"blue"}}"#)),
        (
            ".claude/settings.json",
            format!(r#"{{"mine":{{"presets":{example}}},"theme":"dark"}}"#),
        ),
        (
            ".gemini/settings.json",
            r#"{"user_data":[{"command":"node","args":["/opt/bin/zack","hook","custom"]},{"command":"echo"}]}"#.into(),
        ),
    ];
    let files = files.each_ref().map(|(p, t)| (*p, t.as_str()));
    live("Linux", &files, &[Step::Connect]);
}
#[test]
fn a_copy_that_was_there_before_is_not_zacks() {
    let copy = ".config/zack/config-backup/mcp.json";
    live("Linux", &[(CURSOR, "{}"), (copy, "{}")], &[Step::Connect]);
}
#[test]
fn two_files_of_one_name_have_two_copies() {
    let (first, second) = (
        ".gemini/antigravity/mcp_config.json",
        ".gemini/config/mcp_config.json",
    );
    let steps = [Step::Connect, Step::Edit(first, 1)];
    live("Linux", &[(first, "{}"), (second, "{}")], &steps);
}
#[test]
fn an_edited_line_and_an_empty_profile_stay() {
    for system in ["Linux", "Darwin"] {
        for before in ["", "export A=1", "export A=1\n"] {
            let profile = if system == "Darwin" {
                ".zprofile"
            } else {
                ".profile"
            };
            live(system, &[(profile, before)], &[Step::Install, Step::Line]);
            live(system, &[(profile, before)], &[Step::Install]);
            live(
                system,
                &[(profile, before)],
                &[Step::Install, Step::More(profile)],
            );
        }
    }
}
#[test]
fn an_app_with_a_similar_name_stays() {
    let id = plist("io.github.duozokker.zack.notes");
    let note = "<!-- io.github.duozokker.zack -->";
    for folder in ["Applications", "apps"] {
        for text in [id.clone(), plist("org.example") + note] {
            let info: &'static str = format!("{folder}/Zack.app/Contents/Info.plist").leak();
            let notes: &'static str = format!("{folder}/Zack.app/Contents/notes").leak();
            let files = [(info, &*text), (notes, "personal")];
            live("Darwin", &files, &[]);
            live("Darwin", &files, &[Step::Install]);
        }
    }
}
#[test]
fn a_command_that_nobody_installed_stays() {
    for system in ["Linux", "Darwin"] {
        for place in [COMMAND, VIEWER] {
            live(system, &[(place, "my command")], &[]);
            live(system, &[(place, "my command")], &[Step::Install]);
        }
        live(system, &[], &[Step::Install, Step::Own(COMMAND)]);
    }
}
/// The bytes are still those of Zack, but the link is the person's.
#[test]
fn a_link_in_place_of_a_file_or_to_another_place_stays() {
    let before = [(".claude/settings.json", "{}")];
    for path in [SKILL, VIEWER, COMMAND] {
        live(
            "Linux",
            &before,
            &[Step::Install, Step::Connect, Step::Link(path)],
        );
    }
    live("Darwin", &before, &[Step::Install, Step::Link(COMMAND)]);
}
/// People keep their dotfiles in one folder, and some start with that after Zack is there.
#[test]
fn files_moved_behind_links_lose_what_zack_wrote_and_nothing_else() {
    for (system, profile) in [("Linux", ".profile"), ("Darwin", ".zprofile")] {
        let texts = [
            (CURSOR, "{\"theme\":1}"),
            (CODEX, "model = 1\n"),
            (profile, "a\n"),
        ];
        for before in [&texts[..], &texts[..2]] {
            let moves = [CURSOR, CODEX, profile].map(Step::Move);
            let [a, b, c] = moves;
            let steps = [Step::Install, Step::Connect, a, b, c];
            live(system, before, &steps);
            let [a, b, c] = [CURSOR, CODEX, profile].map(Step::Move);
            let more = [
                Step::Install,
                Step::Connect,
                a,
                b,
                c,
                Step::Install,
                Step::Connect,
            ];
            live(system, before, &more);
        }
    }
}
#[test]
fn own_files_in_zacks_folder_stay() {
    let names = [
        ".config/zack/profiles/notes.txt",
        ".config/zack/app/notes.txt",
        ".config/zack/default-profile/notes.txt",
        ".config/zack/daemon-notes.sock",
    ];
    live("Linux", &names.map(|n| (n, "text")), &[]);
    // Names that Zack uses too, with something else in them.
    let names = [
        ".config/zack/app/agents.json",
        ".config/zack/default-profile",
        ".config/zack/daemon-local-00000001.sock",
        ".config/zack/installed-clients.json",
        ".config/zack/installed-skills.json",
        ".config/zack/profiles/test-0a1b2c3d/journal.jsonl",
        ".local/share/zack-app/theme",
        ".local/share/zack-app/aa.sqlite3",
    ];
    let names = names.map(|n| (n, "mine"));
    live("Linux", &names, &[]);
    live("Linux", &names, &[Step::Install]);
    // A sign-in writes who is signed in, whatever stood there.
    let names = names
        .into_iter()
        .filter(|n| !n.0.ends_with("default-profile"));
    let names: Vec<_> = names.collect();
    live("Linux", &names, &[Step::Install, Step::Connect]);
}
/// Otherwise nobody knows what a green run is worth.
#[test]
fn the_judge_sees_every_kind_of_change() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 8] = [
        ("a byte", |h| {
            fs::write(h.join("raw"), [0xfe, 0, b'\n']).unwrap()
        }),
        ("a mode", |h| chmod(&h.join("raw"), 0o641)),
        ("a link", |h| {
            fs::remove_file(h.join("to-raw")).unwrap();
            symlink("other", h.join("to-raw")).unwrap();
        }),
        ("the home itself", |h| chmod(h, 0o711)),
        ("a blank in the file of a client", |h| {
            let text = fs::read_to_string(h.join(CURSOR)).unwrap();
            fs::write(h.join(CURSOR), text + " ").unwrap();
        }),
        ("a file gone", |h| fs::remove_file(h.join("raw")).unwrap()),
        ("a folder gone", |h| {
            fs::remove_dir(h.join("empty")).unwrap()
        }),
        ("a file more", |h| {
            fs::write(h.join(".local-file"), "").unwrap()
        }),
    ];
    for (what, change) in changes {
        let mut life = Life::new("Linux", &[(CURSOR, "{}".into())]);
        fs::create_dir(life.home.join("empty")).unwrap();
        life.strange();
        life.step(&Step::Install);
        life.step(&Step::Connect);
        change(&life.home);
        assert!(!life.end().is_empty(), "{what}");
    }
    let piece = ["zack command x".to_owned()];
    let with = br#"{"a": 1,"zack":{"command":"x"}}"#;
    assert!(is_only(with, br#"{"a": 1}"#, &piece));
    for other in [&br#"{"a":1}"#[..], br#"{"a": 2}"#, br#"{"b": 1}"#, b"{}"] {
        assert!(!is_only(with, other, &piece));
    }
}
#[test]
fn a_renamed_file_of_opencode_is_found_again() {
    live(
        "Linux",
        &[(NEWER, "{}")],
        &[Step::Connect, Step::Rename(NEWER, OPENCODE)],
    );
}

/// `ZACK_HOMES=500 ZACK_SEED=1 TMPDIR=/dev/shm cargo test --test way_out any_home`
#[test]
fn any_home_with_any_life_is_the_persons_again() {
    let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    let homes = number("ZACK_HOMES").unwrap_or(40);
    let first = number("ZACK_SEED").unwrap_or(1);
    release();
    let bad: Vec<String> = std::thread::scope(|scope| {
        let part = |n: u64| {
            let seeds = (first..first + homes).filter(move |s| s % 4 == n);
            seeds.filter_map(random).collect::<Vec<_>>()
        };
        let parts: Vec<_> = (0..4).map(|n| scope.spawn(move || part(n))).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });
    // All of them, so that one run shows every kind of failure.
    assert!(bad.is_empty(), "{} homes\n{}", bad.len(), bad.join("\n"));
}
fn random(seed: u64) -> Option<String> {
    let dice = &mut Dice(seed);
    let system = if dice.roll(3) == 0 { "Darwin" } else { "Linux" };
    let profile = if system == "Darwin" {
        ".zprofile"
    } else {
        ".profile"
    };
    let mut before: Vec<(&'static str, String)> = vec![];
    if dice.roll(4) > 0 {
        let texts = [
            "",
            "export A=1",
            "export A=1\n",
            "a\n\n",
            "# added by the Zack installer, says my note\n",
        ];
        let text = texts[dice.roll(5) as usize].to_owned();
        if dice.roll(4) == 0 {
            before.push(("dot/profile", text));
            before.push((profile, "-> dot/profile".into()));
        } else {
            before.push((profile, text));
        }
    }
    // The files of the clients: good ones, broken ones, and ones with something like a hook.
    let hook = [
        format!(r#""examples":[{{"command":"{HOOK}"}}]"#),
        format!(r#""hooks":{{"Mine":[{{"hooks":[{{"command":"{HOOK}"}}]}}]}}"#),
        format!(
            r#""hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"{HOOK}","note":"mine"}}]}}]}}"#
        ),
        r#""hooks":{"Stop":[{"hooks":[{"type":"command","command":"echo node zack hook"}]}]}"#
            .into(),
    ];
    let opencode = if dice.yes() { OPENCODE } else { NEWER };
    for path in [
        CODEX,
        HERMES,
        CURSOR,
        opencode,
        ".claude.json",
        ".gemini/settings.json",
        ".gemini/antigravity/mcp_config.json",
        ".gemini/config/mcp_config.json",
        ".claude/settings.json",
        ".cursor/hooks.json",
        ".codex/hooks.json",
    ] {
        let hook = &hook[dice.roll(4) as usize];
        let kind = kind(path).unwrap_or(Kind::Json);
        let text = match dice.roll(8) {
            0 | 1 => continue,
            2 if kind == Kind::Json => format!("{{\"word\":\"alpha\",\"word\":\"b\",{hook}}}"),
            2 => "word: [alpha\nword = 1\n".into(),
            3 if kind == Kind::Json => format!("{{\"word\":\"alpha\",{hook},}}"),
            4 if kind == Kind::Json => format!("{{\n  \"word\": \"alpha\",\n  {hook}\n}}"),
            5 => ["", "{}"][usize::from(kind == Kind::Json)].into(),
            _ if section(path) == "mcp" || kind != Kind::Json => kind.file(dice, section(path)),
            _ => json!({"word":"alpha", section(path):{"other":{"command":"x"}}}).to_string(),
        };
        if kind == Kind::Json && dice.roll(8) == 0 && path == CURSOR {
            before.push(("dot/mcp.json", text));
            before.push((path, "-> ../dot/mcp.json".into()));
        } else {
            before.push((path, text));
        }
    }
    // Names that Zack uses too.
    for (path, one_in) in [
        (COMMAND, 10),
        (VIEWER, 10),
        ("Applications/Zack.app/Contents/Info.plist", 5),
        ("apps/Zack.app/Contents/Info.plist", 10),
        ("apps/.zack-new.1/mine", 6),
        (".config/zack/notes.txt", 4),
        (".config/zack/profiles/notes.txt", 4),
        (".config/zack/app/notes.txt", 4),
        (".config/zack/daemon-notes.sock", 4),
        (".config/zack/config-backup/mcp.json", 3),
        (".config/zack/config-backup/config.toml", 3),
        (".config/zack/config-backup/mcp_config.json.2", 4),
        (".config/zack/v1-backup/mine", 4),
        (".config/systemd/user/zack-mine.service", 4),
        (".cursor/mcp.json.zack.bak", 4),
        (".claude/CLAUDE.md", 3),
        (".claude/skills/mine/SKILL.md", 3),
        (SKILL, 8),
        (".claude/skills/zack/mine.md", 5),
        (".codex/AGENTS.md", 3),
        (".local/share/zack-app/mine.txt", 4),
        (".local/share/zack-app/mine.sqlite3", 4),
    ] {
        if dice.roll(one_in) == 0 {
            let text = match path {
                p if p.ends_with(".plist") => plist("io.github.duozokker.zack.notes"),
                // The same bytes that Zack keeps, which prove nothing.
                p if p.contains("mcp") && dice.yes() => "{}".into(),
                p if p.contains("config.toml") && dice.yes() => String::new(),
                p if p.ends_with(".md") && dice.yes() => String::new(),
                p => format!("mine: {p}"),
            };
            before.push((path, text));
        }
    }
    let mut life = Life::new(system, &before);
    life.strange();
    let installed = dice.roll(4) > 0;
    if installed {
        life.step(&Step::Install);
    }
    if dice.roll(6) > 0 {
        life.step(&Step::Connect);
    }
    for _ in 0..dice.roll(6) {
        let files = [
            CODEX,
            HERMES,
            CURSOR,
            opencode,
            ".claude.json",
            ".gemini/settings.json",
        ];
        let step = match dice.roll(12) {
            0 if installed => Step::Install,
            1 => Step::Connect,
            2 => Step::Line,
            3 => Step::More(profile),
            4 => {
                let places = [
                    SKILL,
                    COMMAND,
                    ".claude/skills/zack/mine.md",
                    ".config/zack/app/later.txt",
                    ".config/zack/profiles/test-0a1b2c3d/later.txt",
                    ".config/zack/config-backup/later.txt",
                    ".codex/skills/zack/later.txt",
                ];
                Step::Own(places[dice.roll(7) as usize])
            }
            5 if opencode == NEWER => Step::Rename(NEWER, OPENCODE),
            6 => Step::Link([SKILL, COMMAND, VIEWER][dice.roll(3) as usize]),
            7 | 8 => Step::Move([&files[..], &[profile]].concat()[dice.roll(7) as usize]),
            9 => Step::Empty([&files[..], &[profile]].concat()[dice.roll(7) as usize]),
            _ => Step::Edit(files[dice.roll(6) as usize], dice.roll(9)),
        };
        life.step(&step);
    }
    let wrong = life.end();
    (!wrong.is_empty()).then(|| format!("seed {seed}: {}", wrong.join("\n")))
}
