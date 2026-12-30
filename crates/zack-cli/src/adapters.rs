//! Adds the managed `zack` MCP entry and the base skill to installed agent clients.
use crate::{
    door::{Edit, Form, Ours, Rules, Spot, edit_file, is_there, look, take},
    error::{Context, Error, Result},
    jsonc, legacy, os,
    profile::var,
    receipt::{Gone, Receipt, What, digest},
    t3::{self, Account},
    toml_section::{self, Entry},
    yaml_entry,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    path::{Path, PathBuf},
};

/// Where each client keeps its user configuration.
#[derive(Clone)]
pub struct Homes {
    pub home: PathBuf,
    pub claude_json: PathBuf,
    pub claude: PathBuf,
    pub codex: PathBuf,
    /// XDG configuration root.
    pub config: PathBuf,
    /// Where T3 Code keeps everything.
    pub t3: PathBuf,
    /// The folders of further accounts, as T3 Code names them.
    pub accounts: Vec<Place>,
    /// What the person said about the threads of T3 Code. Nobody asked means no.
    pub t3_wish: Wish,
    /// Set for test homes. No service manager is contacted.
    pub isolated: bool,
}
/// What is to happen with T3 Code, or with the folder of a further account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    SetUp,
    /// Nobody was asked. Only what an earlier Zack put there is kept working.
    Repair,
    LeaveOut,
}
#[derive(Clone, Debug)]
pub struct Place {
    pub account: Account,
    pub wish: Wish,
}
impl Place {
    fn file(&self) -> PathBuf {
        self.account.dir.join(match self.account.client {
            "Codex" => "config.toml",
            _ => ".claude.json",
        })
    }
    /// The file behind all links. The folder can have several names.
    pub fn real(&self) -> PathBuf {
        real(&self.file())
    }
}
fn real(file: &Path) -> PathBuf {
    Spot::of(file).map_or(file.into(), |spot| spot.place().to_owned())
}
impl Homes {
    pub fn at(home: impl Into<PathBuf>) -> Self {
        let mut homes = Self::usual(home.into());
        homes.find_accounts();
        homes
    }
    fn usual(home: PathBuf) -> Self {
        Self {
            claude_json: home.join(".claude.json"),
            claude: home.join(".claude"),
            codex: home.join(".codex"),
            config: home.join(".config"),
            t3: t3::folder(&home),
            accounts: vec![],
            t3_wish: Wish::Repair,
            isolated: true,
            home,
        }
    }
    /// `ZACK_TEST_HOME` replaces the home directory and every client-specific override.
    pub fn from_env() -> Result<Self> {
        if let Some(home) = var("ZACK_TEST_HOME") {
            return Ok(Self::at(home));
        }
        let home = os::home().ok_or_else(|| Error::invalid(format!("Set {}.", os::HOME)))?;
        let mut homes = Self::usual(home.into());
        homes.isolated = false;
        if let Some(dir) = var("CLAUDE_CONFIG_DIR") {
            homes.claude_json = dir.join(".claude.json");
            homes.claude = dir;
        }
        if let Some(dir) = var("CODEX_HOME") {
            homes.codex = dir;
        }
        if let Some(dir) = var("XDG_CONFIG_HOME") {
            homes.config = dir;
        }
        if let Some(dir) = t3::moved() {
            homes.t3 = dir;
        }
        homes.find_accounts();
        Ok(homes)
    }
    /// The files of the clients that T3 Code can use with several accounts.
    fn usual_files(&self) -> [(&'static str, PathBuf); 2] {
        [
            ("Claude Code", self.claude_json.clone()),
            ("Codex", self.codex.join("config.toml")),
        ]
    }
    /// Whether this usual file stands among the accounts, see `leave_out`.
    fn is_account(&self, file: &Path) -> bool {
        let file = real(file);
        self.accounts.iter().any(|place| place.real() == file)
    }
    /// Whether the usual folder of this client is one of the accounts.
    pub(crate) fn asks_about(&self, client: &str) -> bool {
        let mut usual = self.usual_files().into_iter();
        usual.any(|(name, file)| name == client && self.is_account(&file))
    }
    fn find_accounts(&mut self) {
        // One of the names can be the usual one.
        let usual = self.usual_files().map(|(_, file)| real(&file));
        let mut seen = Vec::from(usual);
        for account in t3::accounts(&self.t3, &self.home) {
            let wish = Wish::Repair;
            let place = Place { account, wish };
            let file = place.real();
            if place.account.dir.is_dir() && !seen.contains(&file) {
                seen.push(file);
                self.accounts.push(place);
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed,
    Updated,
    Unchanged,
    /// Someone else's entry. The file was not modified.
    Collision(String),
    Failed(String),
}
#[derive(Debug)]
pub struct Report {
    pub name: &'static str,
    pub path: PathBuf,
    pub outcome: Outcome,
    /// Hooks of version 1 that went in the same edit.
    pub removed: usize,
    /// A list of the person that names tools of an earlier version.
    pub old_names: Option<&'static str>,
    /// The person switched the entry off in the client.
    pub off: bool,
}
impl Report {
    pub fn ok(&self) -> bool {
        !matches!(self.outcome, Outcome::Collision(_) | Outcome::Failed(_))
    }
    /// The program a person knows: the questions of Claude Code are a second file of the same one.
    pub fn client(&self) -> &'static str {
        match self.name {
            QUESTIONS => CLAUDE,
            name => name,
        }
    }
}
impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        match &self.outcome {
            Outcome::Installed => write!(f, "{} added ({path})", self.name),
            Outcome::Updated => write!(f, "{} updated ({path})", self.name),
            Outcome::Unchanged => write!(f, "{} already set up ({path})", self.name),
            Outcome::Collision(what) => {
                write!(
                    f,
                    "{} left unchanged. {path} already has its own {what}",
                    self.name
                )
            }
            Outcome::Failed(why) => write!(f, "{} left unchanged. {path}: {why}", self.name),
        }
    }
}

/// The command and arguments of a managed entry. An entry counts as ours only when it equals
/// one on the receipt for that file, the one we are about to write, or what version 1 wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    pub command: String,
    pub args: Vec<String>,
}
impl Launch {
    pub fn new(exe: &Path, profile: &str) -> Result<Self> {
        let command = exe
            .to_str()
            .filter(|_| exe.is_absolute())
            .ok_or_else(|| Error::invalid("The zack binary needs an absolute UTF-8 path."))?;
        Ok(Self {
            command: command.into(),
            args: ["mcp", "--profile", profile].map(String::from).into(),
        })
    }
    /// What Claude Code runs when it asks its person something, see `window`.
    fn hook(&self) -> Self {
        // Without the `--code` of earlier versions, or `is_handler` would not know it again.
        let rest = self.args.iter().skip(1).filter(|arg| *arg != "--code");
        Self {
            command: self.command.clone(),
            args: std::iter::once(&"hook".into())
                .chain(rest)
                .cloned()
                .collect(),
        }
    }
}
fn ours(current: Option<&Launch>, launch: &Launch, known: Option<&Installed>) -> bool {
    written(current, launch, known) || current.is_some_and(legacy::is_server)
}
/// The same for a client that version 1 did not know. What looks like version 1 there is the
/// person's.
fn written(current: Option<&Launch>, launch: &Launch, known: Option<&Installed>) -> bool {
    current.is_some_and(|c| c == launch || known.is_some_and(|k| k.wrote(c)))
}

/// What an entry with a command and its arguments starts.
fn plain(entry: &Value) -> Option<Launch> {
    Some(Launch {
        command: entry["command"].as_str()?.into(),
        args: serde_json::from_value(entry["args"].clone()).ok()?,
    })
}

/// The event on which Claude Code asks its person, and where the handlers for it are.
const EVENT: [&str; 2] = ["hooks", "PermissionRequest"];
/// Whether the value at this place is a handler of Zack.
fn is_handler(at: &[&str], value: &Value) -> bool {
    let place = [EVENT[0], EVENT[1], "[]", "hooks", "[]"];
    let line = plain(value).filter(|_| at == place);
    line.is_some_and(|line| {
        let name = Path::new(&line.command).file_name();
        let command = format!("zack{}", std::env::consts::EXE_SUFFIX);
        let args: Vec<&str> = line.args.iter().map(String::as_str).collect();
        matches!(args[..], ["hook", "--profile", _]) && name.is_some_and(|n| n == command.as_str())
    })
}
fn hook_edit(
    text: &str,
    data: &Value,
    launch: &Launch,
    known: Option<&Installed>,
) -> Result<Edit, String> {
    let list = &data[EVENT[0]][EVENT[1]];
    let mut groups = match list {
        Value::Null => vec![],
        Value::Array(groups) => groups.clone(),
        _ => return Err(format!("{} is no list", EVENT.join("."))),
    };
    let handlers = groups.iter_mut().filter_map(|g| g["hooks"].as_array_mut());
    let place = [EVENT[0], EVENT[1], "[]", "hooks", "[]"];
    let found = handlers.flatten().find(|h| is_handler(&place, h));
    let outcome = match found {
        Some(handler) if ours(plain(handler).as_ref(), launch, known) => {
            handler["command"] = json!(launch.command);
            handler["args"] = json!(launch.args);
            Outcome::Updated
        }
        Some(_) => return Ok(Edit::Collision(EVENT.join("."))),
        None => {
            let handler = Client::of(QUESTIONS).entry(launch);
            groups.push(json!({"hooks":[handler]}));
            Outcome::Installed
        }
    };
    let groups = Value::Array(groups);
    if groups == *list {
        return Ok(Edit::Write(text.into(), outcome));
    }
    Ok(Edit::Write(jsonc::set(text, &EVENT, &groups)?, outcome))
}

fn json_edit(
    text: &str,
    root: &Value,
    client: Client,
    launch: &Launch,
    known: Option<&Installed>,
) -> Result<Edit, String> {
    let section = client.section;
    let entry = &root[section]["zack"];
    let whole = client.entry(launch);
    if entry.is_null() {
        let text = jsonc::set(text, &[section, "zack"], &whole)?;
        return Ok(Edit::Write(text, Outcome::Installed));
    }
    if !ours(client.launch(entry).as_ref(), launch, known) {
        return Ok(Edit::Collision(format!("{section}.zack")));
    }
    // Neighbouring fields such as env or timeouts belong to the user.
    let mut text = text.to_owned();
    for name in ["command", "args"] {
        if !whole[name].is_null() && entry[name] != whole[name] {
            text = jsonc::set(&text, &[section, "zack", name], &whole[name])?;
        }
    }
    Ok(Edit::Write(text, Outcome::Updated))
}
fn toml_edit(text: &str, launch: &Launch, known: Option<&Installed>) -> Result<Edit, String> {
    let table = ["mcp_servers", "zack"];
    let outcome = match toml_section::read(text, &table)? {
        Entry::Absent => Outcome::Installed,
        Entry::Table { command, args } => {
            let current = command
                .zip(args)
                .map(|(command, args)| Launch { command, args });
            if !ours(current.as_ref(), launch, known) {
                return Ok(Edit::Collision("mcp_servers.zack".into()));
            }
            Outcome::Updated
        }
        Entry::Other => return Ok(Edit::Collision("mcp_servers.zack".into())),
    };
    let text = toml_section::write(text, &table, &launch.command, &launch.args)?;
    Ok(Edit::Write(text, outcome))
}

fn yaml_edit(text: &str, launch: &Launch, known: Option<&Installed>) -> Result<Edit, String> {
    let outcome = match yaml_entry::read(text)? {
        yaml_entry::Entry::Absent => Outcome::Installed,
        yaml_entry::Entry::Found(current) if ours(current.as_ref(), launch, known) => {
            Outcome::Updated
        }
        yaml_entry::Entry::Found(_) => return Ok(Edit::Collision("mcp_servers.zack".into())),
    };
    Ok(Edit::Write(yaml_entry::write(text, launch)?, outcome))
}

/// What T3 Code has for a server that is a command. It also reads the plain form, and turns that
/// into this one the next time it saves.
const TRANSPORT: &str = "transport";
/// The servers that T3 Code starts together with every session, as a child of the client. Without
/// that it starts them itself, and only when somebody uses them.
const EAGER: &str = "eagerMcpServers";
/// `parts`: what of the two the person wrote. It stays as it is.
fn t3_edit(
    text: &str,
    root: &Value,
    launch: &Launch,
    known: Option<&Installed>,
    parts: Theirs,
) -> Result<Edit, String> {
    let client = Client::of(t3::NAME);
    let entry = &root["mcpServers"]["zack"];
    let (text, outcome) = if entry.is_null() {
        let text = jsonc::set(text, &["mcpServers", "zack"], &client.entry(launch))?;
        (text, Outcome::Installed)
    } else if parts.entry {
        (text.to_owned(), Outcome::Updated)
    } else {
        let flat = flat(entry);
        // One that is the person's was made for the launch in it, and for no other.
        let known = known.filter(|k| !k.theirs.entry);
        if !written(client.launch(&flat).as_ref(), launch, known) {
            return Ok(Edit::Collision("mcpServers.zack".into()));
        }
        let mut text = text.to_owned();
        for (name, value) in [
            ("command", json!(launch.command)),
            ("args", json!(launch.args)),
        ] {
            if flat[name] != value {
                let mut path = vec!["mcpServers", "zack"];
                path.extend(entry.get(TRANSPORT).map(|_| TRANSPORT));
                path.push(name);
                text = jsonc::set(&text, &path, &value)?;
            }
        }
        (text, Outcome::Updated)
    };
    let mut eager = match &root[EAGER] {
        Value::Null => vec![],
        Value::Array(names) => names.clone(),
        _ => return Err(format!("{EAGER} is not a list")),
    };
    if eager.contains(&json!("zack")) {
        return Ok(Edit::Write(text, outcome));
    }
    eager.push("zack".into());
    Ok(Edit::Write(
        jsonc::set(&text, &[EAGER], &json!(eager))?,
        outcome,
    ))
}
fn starts_with_each(root: &Value) -> bool {
    let names = root[EAGER].as_array();
    names.is_some_and(|names| names.contains(&json!("zack")))
}
/// An entry of T3 Code in the form that the other clients have.
fn flat(entry: &Value) -> Value {
    let inner = entry.get(TRANSPORT).unwrap_or(entry);
    let mut flat = inner.as_object().cloned().unwrap_or_default();
    // It leaves out what is empty.
    flat.entry("args").or_insert(json!([]));
    flat.retain(|key, value| !(key == "env" && *value == json!([])));
    let own = entry.as_object().into_iter().flatten();
    let own = own.filter(|(key, _)| *key != TRANSPORT);
    flat.extend(own.map(|(key, value)| (key.clone(), value.clone())));
    Value::Object(flat)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// A `command` and its `args`.
    Plain,
    /// One `command` list.
    Argv,
    T3,
    /// Not the server but the hook that brings the questions of the client into Zack.
    Hook,
}
/// How one client writes down its servers.
#[derive(Clone, Copy)]
struct Client {
    form: Form,
    section: &'static str,
    shape: Shape,
}
impl Client {
    fn of(name: &str) -> Self {
        let (form, section, shape) = match name {
            "Codex" => (Form::Toml, "mcp_servers", Shape::Plain),
            "Hermes" => (Form::Yaml, "mcp_servers", Shape::Plain),
            // It reads comments in both of its files.
            "OpenCode" => (Form::Jsonc, "mcp", Shape::Argv),
            t3::NAME => (Form::Jsonc, "mcpServers", Shape::T3),
            QUESTIONS => (Form::Json, EVENT[0], Shape::Hook),
            _ => (Form::Json, "mcpServers", Shape::Plain),
        };
        Self {
            form,
            section,
            shape,
        }
    }
    fn put(
        self,
        text: &str,
        data: &Value,
        launch: &Launch,
        known: Option<&Installed>,
        parts: Theirs,
    ) -> Result<Edit, String> {
        match self.form {
            _ if self.shape == Shape::Hook => hook_edit(text, data, launch, known),
            Form::Toml => toml_edit(text, launch, known),
            Form::Yaml => yaml_edit(text, launch, known),
            _ if self.shape == Shape::T3 => t3_edit(text, data, launch, known, parts),
            _ => json_edit(text, data, self, launch, known),
        }
    }
    /// Takes the entry out by its structure, but nothing of the person. `made`: the section came
    /// with it.
    fn cut(self, text: &str, made: bool, theirs: Theirs) -> Result<String, String> {
        match self.form {
            _ if self.shape == Shape::Hook => jsonc::prune(text, &is_handler).map(|(text, _)| text),
            Form::Toml => {
                toml_section::remove(text, &["mcp_servers", "zack"], "# zack connect: MCP")
            }
            Form::Yaml => yaml_entry::remove(text, made),
            _ => {
                let text = match theirs.entry {
                    true => text.into(),
                    false => jsonc::remove(text, self.section, "zack", made)?,
                };
                match self.shape == Shape::T3 && !theirs.name {
                    true => jsonc::remove_item(&text, EAGER, "zack", !theirs.list),
                    false => Ok(text),
                }
            }
        }
    }
    /// What the entry holds when nobody added anything to it.
    fn entry(self, launch: &Launch) -> Value {
        let Launch { command, args } = launch;
        match self.shape {
            Shape::Argv => {
                let argv: Vec<_> = std::iter::once(command).chain(args).collect();
                json!({"type":"local","enabled":true,"command":argv})
            }
            Shape::T3 => json!({"enabled":true,
                TRANSPORT:{"type":"stdio","command":command,"args":args}}),
            Shape::Plain => json!({"command":command,"args":args}),
            Shape::Hook => json!({"type":"command","command":command,"args":args,
                "timeout":crate::window::PATIENCE}),
        }
    }
    /// What the file says about Zack.
    fn found(self, data: &Value) -> Value {
        if self.shape == Shape::Hook {
            let groups = data[EVENT[0]][EVENT[1]].as_array().into_iter().flatten();
            let mut handlers = groups.flat_map(|g| g["hooks"].as_array().into_iter().flatten());
            let place = [EVENT[0], EVENT[1], "[]", "hooks", "[]"];
            let found = handlers.find(|h| is_handler(&place, h));
            return found.cloned().unwrap_or_default();
        }
        self.said(&data[self.section]["zack"])
    }
    /// One entry in the form of `found`.
    fn said(self, entry: &Value) -> Value {
        match self.shape {
            Shape::T3 if entry.is_object() => flat(entry),
            _ => entry.clone(),
        }
    }
    /// What an entry in the form of `found` starts.
    fn launch(self, entry: &Value) -> Option<Launch> {
        let list = |v: &Value| serde_json::from_value::<Vec<String>>(v.clone()).ok();
        if self.shape == Shape::Argv {
            let mut argv = list(&entry["command"]).filter(|_| entry["type"] == "local")?;
            let args = argv.split_off(argv.len().min(1));
            let command = argv.pop()?;
            return Some(Launch { command, args });
        }
        plain(entry)
    }
    /// Whether the entry in the file starts this launch.
    fn starts(self, entry: &Value, launch: &Launch) -> bool {
        let ours = self.said(&self.entry(launch));
        ["command", "args"].iter().all(|k| entry[k] == ours[k])
    }
    /// Leaves everything but the entry. An empty section says as much as none.
    fn others(self, data: &mut Value) {
        if self.shape == Shape::Hook {
            jsonc::prune_value(data, &mut vec![], &is_handler);
            return;
        }
        let Some(root) = data.as_object_mut() else {
            return;
        };
        let section = root.get_mut(self.section).and_then(Value::as_object_mut);
        section.map(|s| s.remove("zack"));
        let blank = |v: &Value| v.is_null() || *v == json!({});
        if root.get(self.section).is_some_and(blank) {
            root.remove(self.section);
        }
        if self.shape == Shape::T3
            && let Some(Value::Array(names)) = root.get_mut(EAGER)
        {
            names.retain(|name| name != "zack");
            if names.is_empty() {
                root.remove(EAGER);
            }
        }
    }
}
struct Target {
    name: &'static str,
    path: PathBuf,
    wish: Wish,
}
const OPENCODE: &str = "OpenCode";
const CLAUDE: &str = "Claude Code";
const QUESTIONS: &str = "Questions of Claude Code";
/// The configuration files to write into, of every client that is on this machine.
fn targets(homes: &Homes, receipt: &Receipt) -> Vec<Target> {
    let mut all = places(homes);
    // OpenCode reads the first of its files that is there, and makes the last one.
    let mut both = all.iter().filter(|t| t.name == OPENCODE);
    let read = both
        .clone()
        .find(|t| is_there(&t.path))
        .or(both.next_back());
    let read = read.map(|t| t.path.clone());
    all.retain(|t| {
        if t.wish == Wish::LeaveOut {
            return false;
        }
        // An entry in the file that it read earlier is still ours.
        let earlier = || Spot::of(&t.path).is_ok_and(|s| listed(receipt, s.place()).is_some());
        t.name != OPENCODE || read.as_ref() == Some(&t.path) || is_there(&t.path) && earlier()
    });
    all
}
/// Every configuration file that a client on this machine may read.
fn places(homes: &Homes) -> Vec<Target> {
    let opencode = homes.config.join("opencode");
    let gemini = homes.home.join(".gemini");
    let antigravity = gemini.join("antigravity");
    let (cursor, hermes) = (homes.home.join(".cursor"), homes.home.join(".hermes"));
    let shared = gemini.join("config/mcp_config.json");
    let cli = gemini.join("settings.json");
    [
        ("Claude Code", homes.claude_json.clone(), &homes.claude),
        (QUESTIONS, homes.claude.join("settings.json"), &homes.claude),
        ("Codex", homes.codex.join("config.toml"), &homes.codex),
        ("Cursor", cursor.join("mcp.json"), &cursor),
        (
            "Antigravity",
            antigravity.join("mcp_config.json"),
            &antigravity,
        ),
        // Newer releases share one file between the editor and its command line.
        ("Antigravity", shared.clone(), &shared),
        ("Gemini CLI", cli.clone(), &cli),
        (OPENCODE, opencode.join("opencode.jsonc"), &opencode),
        (OPENCODE, opencode.join("opencode.json"), &opencode),
        ("Hermes", hermes.join("config.yaml"), &hermes),
        (t3::NAME, t3::settings(&homes.t3), &homes.t3.join(t3::STATE)),
    ]
    .into_iter()
    .filter(|(name, path, marker)| {
        // The questions go where the server of that account goes.
        let client = if *name == QUESTIONS {
            "Claude Code"
        } else {
            name
        };
        !homes.asks_about(client) && (is_there(path) || marker.is_dir())
    })
    .map(|(name, path, _)| Target {
        name,
        path,
        wish: match name == t3::NAME {
            true => homes.t3_wish,
            false => Wish::SetUp,
        },
    })
    .chain(homes.accounts.iter().map(|place| Target {
        name: place.account.client,
        path: place.file(),
        wish: place.wish,
    }))
    .collect()
}
/// What we wrote into one file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installed {
    client: String,
    launch: Launch,
    /// What stood there before. It still does when the last edit was cut short.
    earlier: Option<Launch>,
    /// The way back to the file without the entry, byte for byte. Without it the entry goes by
    /// its structure.
    back: Option<Undo>,
    /// The section came with the entry.
    made: bool,
    /// The file was not there before, and it still is the one that Zack made then.
    created: bool,
    #[serde(default, skip_serializing_if = "Theirs::nothing")]
    theirs: Theirs,
}
/// What the person had written already, so it stays when Zack goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Theirs {
    /// The entry itself. It starts the same as the one of Zack.
    entry: bool,
    /// Its name among the servers that T3 Code starts with every session.
    name: bool,
    /// The list of these names, with or without one in it.
    #[serde(default)]
    list: bool,
}
impl Theirs {
    fn nothing(&self) -> bool {
        *self == Self::default()
    }
}
impl Installed {
    /// What the list of 0.1.0 says about it.
    pub fn earlier(launch: Launch) -> Self {
        Self {
            client: String::new(),
            launch,
            earlier: None,
            back: None,
            made: false,
            created: false,
            theirs: Theirs::default(),
        }
    }
    fn wrote(&self, launch: &Launch) -> bool {
        self.launch == *launch || self.earlier.as_ref() == Some(launch)
    }
}
/// Takes one edit back, as long as the whole file still is the one that it made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    /// Of the file with the edit.
    digest: String,
    at: usize,
    /// How many bytes the edit put there, and what stood there before.
    wrote: usize,
    was: String,
}
impl Undo {
    fn between(before: &str, after: &str) -> Self {
        let same = |a: &mut dyn Iterator<Item = (char, char)>| -> usize {
            a.take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum()
        };
        let at = same(&mut before.chars().zip(after.chars()));
        let (was, wrote) = (&before[at..], &after[at..]);
        let tail = same(&mut was.chars().rev().zip(wrote.chars().rev()));
        Self {
            digest: digest(after.as_bytes()),
            at,
            wrote: wrote.len() - tail,
            was: was[..was.len() - tail].into(),
        }
    }
    fn apply(&self, text: &str) -> Option<String> {
        if digest(text.as_bytes()) != self.digest {
            return None;
        }
        let (head, rest) = (text.get(..self.at)?, text.get(self.at + self.wrote..)?);
        Some([head, &self.was, rest].concat())
    }
}
/// Where a file of a client is now. OpenCode reads its file under two names, so a person may have
/// given it the other one.
fn found(place: &Path) -> Option<PathBuf> {
    if is_there(place) {
        return Some(place.into());
    }
    let other = match place.file_name()?.to_str()? {
        "opencode.json" => "opencode.jsonc",
        "opencode.jsonc" => "opencode.json",
        _ => return None,
    };
    Some(place.with_file_name(other)).filter(|p| is_there(p))
}
/// What we wrote into the file at this place, and under which name it was then. The person may
/// have given it another name since, or moved it behind a link.
fn listed(receipt: &Receipt, place: &Path) -> Option<(PathBuf, Installed)> {
    let list = receipt.list();
    let now = |old: &Path| Some(Spot::of(&found(old)?).ok()?.place().to_owned());
    let same = list.clients.get_key_value(place);
    let same = same.or_else(|| {
        let mut all = list.clients.iter();
        all.find(|(old, _)| now(old).as_deref() == Some(place))
    });
    same.map(|(old, known)| (old.clone(), known.clone()))
}

impl Homes {
    /// Keeps out of the folders that the person left out, whatever a later run finds in them.
    pub fn leave_out(&mut self, files: &BTreeSet<PathBuf>) {
        // Such a folder can be the usual one of this run. It stays an account, so nothing happens
        // in it, and the page still asks about it.
        for (client, file) in self.usual_files().into_iter().rev() {
            let place = real(&file);
            let (true, false, Some(dir)) = (
                files.contains(&place),
                self.is_account(&file),
                file.parent(),
            ) else {
                continue;
            };
            let wish = Wish::LeaveOut;
            let named = t3::accounts(&self.t3, &self.home).into_iter();
            let mut named = named.map(|account| Place { account, wish });
            let found = named.find(|p| p.account.client == client && p.real() == place);
            let nameless = || Account {
                client,
                name: dir.file_name().unwrap_or_default().to_string_lossy().into(),
                dir: dir.into(),
            };
            let account = found.map_or_else(nameless, |place| place.account);
            self.accounts.insert(0, Place { account, wish });
        }
        for place in &mut self.accounts {
            if files.contains(&place.real()) {
                place.wish = Wish::LeaveOut;
            }
        }
    }
}
/// Callers hold the `lock_clients` lock.
pub fn install_clients(homes: &Homes, receipt: &Receipt, launch: &Launch) -> Vec<Report> {
    let mut reports = vec![];
    let hook = launch.hook();
    for target in targets(homes, receipt) {
        let launch = if target.name == QUESTIONS {
            &hook
        } else {
            launch
        };
        if target.wish == Wish::Repair && !target.has_ours(receipt, launch) {
            continue;
        }
        let Target { name, path, .. } = target;
        let (removed, old_names) = (Cell::new(0), Cell::new(None));
        let result = install_client(name, &path, receipt, launch, &removed, &old_names);
        let client = Client::of(name);
        let entry = look(&path, client.form).map(|data| client.found(&data));
        reports.push(Report {
            name,
            path,
            removed: match &result {
                Ok(Outcome::Installed | Outcome::Updated) => removed.get(),
                _ => 0,
            },
            old_names: old_names.get(),
            off: entry.is_some_and(|entry| entry["enabled"] == false),
            outcome: result.unwrap_or_else(|e| Outcome::Failed(e.to_string())),
        });
    }
    reports
}
impl Target {
    /// Whether this version or an earlier one connected this file.
    fn has_ours(&self, receipt: &Receipt, launch: &Launch) -> bool {
        let known = Spot::of(&self.path).ok();
        let known = known.and_then(|spot| listed(receipt, spot.place()));
        let client = Client::of(self.name);
        let Some(data) = look(&self.path, client.form) else {
            return known.is_some();
        };
        let current = client.launch(&client.found(&data));
        let known = known.as_ref().map(|(_, k)| k);
        match self.name {
            // Earlier versions never wrote there. Whatever is not on the list is the person's.
            t3::NAME => known.is_some_and(|k| current.is_some_and(|c| k.wrote(&c))),
            _ => ours(current.as_ref(), launch, known),
        }
    }
}
/// The entry of one client that starts Zack, as its own file says it now.
pub struct Started {
    pub name: &'static str,
    pub path: PathBuf,
    /// What the person added to its environment.
    pub env: BTreeMap<String, String>,
}
/// Every client that starts this launch.
pub fn started(homes: &Homes, receipt: &Receipt, launch: &Launch) -> Vec<Started> {
    let of = |target: Target| {
        let client = Client::of(target.name);
        let entry = client.found(&look(&target.path, client.form)?);
        if entry["enabled"] == false || !client.starts(&entry, launch) {
            return None;
        }
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let env = match &entry[if client.shape == Shape::Argv {
            "environment"
        } else {
            "env"
        }] {
            Value::Object(all) => {
                let all = all.iter();
                all.filter_map(|(name, value)| Some((name.clone(), text(value)?)))
                    .collect()
            }
            Value::Array(all) => {
                let all = all.iter();
                all.filter_map(|one| Some((text(&one["name"])?, text(&one["value"])?)))
                    .collect()
            }
            _ => BTreeMap::new(),
        };
        Some(Started {
            name: target.name,
            path: target.path,
            env,
        })
    };
    targets(homes, receipt).into_iter().filter_map(of).collect()
}
/// Takes Zack out of the clients that the person left out this time. Callers hold the
/// `lock_clients` lock.
pub fn leave_out(homes: &Homes, receipt: &Receipt) -> Vec<Gone> {
    let mut gone = vec![];
    let mut say = |stays: bool, text: String| gone.push(Gone { text, stays });
    for target in places(homes) {
        if target.wish != Wish::LeaveOut {
            continue;
        }
        let known = Spot::of(&target.path).ok();
        let Some((old, mine)) = known.and_then(|spot| listed(receipt, spot.place())) else {
            continue;
        };
        if let Err(e) = remove_one(receipt, target.name, &old, &mine, &mut say) {
            say(
                true,
                format!("{} still has its Zack entry. {e}", target.name),
            );
        }
    }
    let removed = homes.accounts.iter().filter(|p| p.wish == Wish::LeaveOut);
    for skill in removed.flat_map(|place| {
        skills(place.account.client)
            .iter()
            .map(|(name, _)| place.account.dir.join("skills").join(name).join("SKILL.md"))
    }) {
        let Ok(skill) = os::canonicalize(&skill) else {
            continue;
        };
        if receipt.list().files.contains_key(&skill)
            && let Err(e) = receipt.take_one(&skill, &What::Skill.to_string(), &mut say)
        {
            say(true, format!("{}: {e}", skill.display()));
        }
    }
    gone
}
/// The list in the entry by which Codex or Gemini CLI shows or hides tools, if it still has a name
/// that is gone. It says what the person allows, so nobody else changes it.
fn old_list(entry: &Value) -> Option<&'static str> {
    let old = |v: &Value| v.as_str().is_some_and(zack_proto::is_old_tool);
    [
        "enabled_tools",
        "disabled_tools",
        "includeTools",
        "excludeTools",
    ]
    .into_iter()
    .find(|list| entry[*list].as_array().is_some_and(|l| l.iter().any(old)))
}
fn install_client(
    name: &'static str,
    path: &Path,
    receipt: &Receipt,
    launch: &Launch,
    removed: &Cell<usize>,
    old_names: &Cell<Option<&'static str>>,
) -> Result<Outcome> {
    let client = Client::of(name);
    let spot = Spot::of(path)?;
    let place = spot.place().to_owned();
    let before = listed(receipt, &place);
    if let Some((old, known)) = before.as_ref().filter(|(old, _)| *old != place) {
        // This is another file, or the person has put it somewhere. Zack did not make it there.
        let known = Installed {
            created: false,
            ..known.clone()
        };
        receipt.note(|list| {
            list.clients.remove(old);
            list.clients.insert(place.clone(), known);
            if !list.copies.contains_key(&place)
                && let Some(copy) = list.copies.remove(old)
            {
                list.copies.insert(place.clone(), copy);
            }
        })?;
    }
    // Only as long as it has its place.
    let before = before.map(|(old, known)| Installed {
        created: known.created && old == place,
        ..known
    });
    let known = before.as_ref();
    // Two files have an entry of today and hooks of version 1. One edit, so that the copy is the
    // file as it was.
    let had = [("Gemini CLI", "Gemini CLI"), (QUESTIONS, "Claude Code")];
    let had = had.into_iter().find(|(now, _)| *now == name);
    let hooks = had.map(|(_, old)| legacy::old_hooks(old));
    let gone = |at: &[&str], value: &Value| hooks.as_ref().is_some_and(|old| old(at, value));
    let mine = RefCell::new(Installed {
        client: name.into(),
        launch: launch.clone(),
        earlier: known.map(|k| k.launch.clone()).filter(|l| l != launch),
        back: None,
        made: known.is_some_and(|k| k.made),
        created: known.is_some_and(|k| k.created),
        theirs: Theirs::default(),
    });
    // The person wrote the same entry, or another tool did. It works, and it is not ours.
    let theirs = Cell::new(false);
    let record = || {
        if theirs.get() {
            return Ok(());
        }
        receipt.note(|list| list.clients.insert(place.clone(), mine.borrow().clone()))
    };
    let rules = Rules {
        form: client.form,
        without: &|data| {
            jsonc::prune_value(data, &mut vec![], &gone);
            client.others(data);
        },
        ready: &|text| {
            if let Some(text) = text {
                receipt.copy(&place, text.as_bytes())?;
            }
            record()
        },
    };
    let outcome = edit_file(receipt, &spot, &rules, |text, data| {
        let (text, hooks) = match client.form {
            Form::Json => jsonc::prune(text, &gone)?,
            _ => (text.to_owned(), 0),
        };
        removed.set(hooks);
        let mut data = data.clone();
        jsonc::prune_value(&mut data, &mut vec![], &gone);
        let data = &data;
        let entry = &client.found(data);
        old_names.set(old_list(entry));
        let wrote = known.is_some_and(|k| !k.theirs.entry && k.wrote(launch));
        let name = client.shape != Shape::T3 || starts_with_each(data);
        let parts = Theirs {
            entry: !wrote && client.starts(entry, launch),
            name: known.map_or(name && client.shape == Shape::T3, |k| k.theirs.name && name),
            list: client.shape == Shape::T3
                && data.get(EAGER).is_some()
                && known.is_none_or(|k| k.theirs.list),
        };
        // Everything is there, and nothing of it is from Zack.
        let listed = client.shape == Shape::T3 && known.is_some();
        theirs.set(parts.entry && name && !listed);
        if theirs.get() {
            return Ok(Edit::Write(text, Outcome::Updated));
        }
        let edit = client.put(&text, data, launch, known, parts)?;
        if let Edit::Write(after, outcome) = &edit {
            // The file as it would be without us. An entry of version 1 is not part of that.
            // When the person changed the file since, nobody knows.
            let clean = match (outcome, known) {
                (Outcome::Installed, _) => Some(text),
                (_, Some(k)) => k.back.as_ref().and_then(|b| b.apply(&text)),
                _ if parts.entry => Some(text),
                _ if client.starts(entry, launch) => None,
                _ => Some(client.cut(&text, false, parts)?),
            };
            let mut mine = mine.borrow_mut();
            mine.theirs = parts;
            mine.back = clean.map(|clean| Undo::between(&clean, after));
            if *outcome == Outcome::Installed {
                // Without the entry it is not the file of an earlier time, if there is one.
                mine.created = !is_there(&place);
                mine.made = data.get(client.section).is_none();
            }
        }
        Ok(edit)
    })?;
    if outcome == Outcome::Unchanged {
        record()?;
    }
    Ok(outcome)
}

/// Where the agents that are installed here look for skills.
pub fn skill_folders(homes: &Homes, receipt: &Receipt) -> Vec<(&'static str, PathBuf)> {
    let gemini = homes.home.join(".gemini");
    let opencode = homes.config.join("opencode");
    let all = [
        ("Claude Code", &homes.claude, homes.claude.join("skills")),
        ("Codex", &homes.codex, homes.codex.join("skills")),
        ("Antigravity", &gemini, gemini.join("config/skills")),
        ("OpenCode", &opencode, opencode.join("skills")),
    ];
    let all = all.into_iter().filter(|(name, ..)| !homes.asks_about(name));
    let usual = all.filter(|(_, marker, _)| marker.is_dir());
    let usual = usual.map(|(name, _, root)| (name, root));
    // An account gets the skill where the entry is.
    let connected = |place: &&Place| {
        let spot = Spot::of(&place.file());
        place.wish != Wish::LeaveOut
            && spot.is_ok_and(|spot| listed(receipt, spot.place()).is_some())
    };
    let accounts = homes.accounts.iter().filter(connected);
    let accounts = accounts.filter(|place| place.account.dir.is_dir());
    let accounts = accounts.map(|p| (p.account.client, p.account.dir.join("skills")));
    usual.chain(accounts).collect()
}

fn skills(client: &str) -> &'static [(&'static str, &'static [u8])] {
    const ALL: &[(&str, &[u8])] = &[
        ("zack", zack_proto::BASE_SKILL_MD.as_bytes()),
        (
            "save",
            include_bytes!("../../../docs/agents/skills/save/SKILL.md"),
        ),
        (
            "save-asap",
            include_bytes!("../../../docs/agents/skills/save-asap/SKILL.md"),
        ),
    ];
    if matches!(client, "Claude Code" | "Codex") {
        ALL
    } else {
        &ALL[..1]
    }
}

/// Installs each supported skill once per distinct root. A file with other content stays as it is
/// unless an earlier `zack connect` wrote exactly that content.
pub fn install_skills(homes: &Homes, receipt: &Receipt) -> Vec<Report> {
    let mut seen = BTreeSet::new();
    let mut reports = vec![];
    let roots = skill_folders(homes, receipt);
    for (name, dir, skill) in roots.into_iter().flat_map(|(name, root)| {
        skills(name)
            .iter()
            .map(move |&(folder, skill)| (name, root.join(folder), skill))
    }) {
        let result = receipt.folder(&dir).and_then(|()| {
            let path = os::canonicalize(&dir).at("cannot open")?.join("SKILL.md");
            if !seen.insert(path.clone()) {
                return Ok(None);
            }
            // Somebody else put the same words there.
            let outcome = match fs::read(&path) {
                Ok(old) if old == skill => Outcome::Unchanged,
                _ => receipt.place(What::Skill, &path, skill, 0o644)?,
            };
            Ok(Some((path, outcome)))
        });
        let (path, outcome) = match result {
            Ok(None) => continue,
            Ok(Some(done)) => done,
            Err(e) => (dir.join("SKILL.md"), Outcome::Failed(e.to_string())),
        };
        reports.push(Report {
            name,
            path,
            outcome,
            removed: 0,
            old_names: None,
            off: false,
        });
    }
    reports
}

enum Found {
    Nothing,
    /// The person's own fields that go with the entry.
    Ours(Vec<String>),
    /// The entry is the person's. Only its name on another list was not.
    Name,
    Changed,
}
/// Takes back every entry, skill and copy that `zack connect` made here, and nothing else.
/// Callers hold the `lock_clients` lock.
pub fn remove_clients(receipt: &Receipt) -> Result<Vec<Gone>> {
    let mut gone: Vec<Gone> = vec![];
    let mut say = |stays: bool, text: String| {
        if gone.iter().all(|g| g.text != text) {
            gone.push(Gone { text, stays });
        }
    };
    let clients = receipt.list().clients.clone();
    for (old, mine) in clients {
        remove_one(receipt, "", &old, &mine, &mut say)?;
    }
    receipt.take(What::Skill, &mut say)?;
    receipt.note(|list| list.lestack = false)?;
    receipt.take(What::LeStack, &mut say)?;
    receipt.settle(&mut say)?;
    Ok(gone)
}
/// Takes one entry of the list back, and says how that went.
fn remove_one(
    receipt: &Receipt,
    client: &str,
    old: &Path,
    mine: &Installed,
    say: &mut dyn FnMut(bool, String),
) -> Result<()> {
    let name = match &*mine.client {
        // Version 0.1.0 did not write down the client.
        "" if !client.is_empty() => client,
        "" => match old.file_name().and_then(|n| n.to_str()) {
            Some("config.toml") => "Codex",
            Some("opencode.json" | "opencode.jsonc") => "OpenCode",
            _ => "A client",
        },
        name => name,
    };
    let forget = || receipt.note(|list| drop(list.clients.remove(old)));
    let Some(place) = found(old) else {
        let at = old.display();
        say(
            true,
            format!("{at} is gone. If you moved it, take the zack entry out of it yourself"),
        );
        return forget();
    };
    match remove_client(receipt, name, &place, mine) {
        Err(e) => {
            let at = place.display();
            say(true, format!("{name} still has its Zack entry. {at}: {e}"));
            return Ok(());
        }
        Ok(Found::Changed) => {
            let at = place.display();
            say(
                true,
                format!(
                    "{name} keeps its Zack entry, because it was changed. Remove it from {at}, then run this again"
                ),
            );
            return Ok(());
        }
        Ok(Found::Nothing) => {}
        Ok(Found::Name) => say(
            false,
            format!("{name} keeps your own zack server and no longer starts it with every session"),
        ),
        Ok(Found::Ours(own)) => {
            if mine.created && Spot::of(&place)?.place() == old {
                take(&place, Ours::File(&|bytes| bytes.is_empty())).at(place.display())?;
            }
            let own = match own.len() {
                0 => String::new(),
                1 => format!(", with your own {} setting", own[0]),
                _ => format!(", with your own settings {}", own.join(", ")),
            };
            say(false, format!("{name} disconnected{own}"));
        }
    }
    forget()
}
/// The clients on this computer, and whether Zack has put its entry there.
pub fn connected(homes: &Homes, receipt: &Receipt) -> Vec<(&'static str, bool)> {
    let mut all: Vec<(&'static str, bool)> = vec![];
    for target in targets(homes, receipt) {
        let spot = Spot::of(&target.path);
        let has = spot.is_ok_and(|spot| listed(receipt, spot.place()).is_some());
        match all.iter_mut().find(|(name, _)| *name == target.name) {
            Some((_, yes)) => *yes |= has,
            None => all.push((target.name, has)),
        }
    }
    all
}
/// Entries that start Zack although nothing on the list says so. Only looks, and into every file
/// that a client may read.
pub fn unlisted(homes: &Homes, receipt: Option<&Receipt>) -> Vec<(&'static str, PathBuf)> {
    let starts = |target: &Target| {
        let client = Client::of(target.name);
        let spot = Spot::of(&target.path).ok()?;
        if receipt.is_some_and(|r| listed(r, spot.place()).is_some()) {
            return None;
        }
        let data = look(spot.place(), client.form)?;
        let entry = client.found(&data);
        let words = [&entry["command"], &entry["args"]];
        let words = words.into_iter().flat_map(|v| match v {
            Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
            one => Vec::from_iter(one.as_str()),
        });
        let words: Vec<&str> = words.collect();
        // `Launch::new` writes and wrote nothing else.
        let (exe, args) = words.split_first()?;
        let ours = matches!(
            args,
            ["mcp" | "hook", "--profile", _] | ["mcp", "--code", "--profile", _]
        );
        let name = Path::new(exe).file_name();
        let command = format!("zack{}", std::env::consts::EXE_SUFFIX);
        (ours && name.is_some_and(|n| n == command.as_str())).then_some(())
    };
    let all = places(homes).into_iter();
    all.filter(|t| starts(t).is_some())
        .map(|t| (t.name, t.path))
        .collect()
}
/// For `install.sh`, when there is no command and no list. One line for each file of a client that
/// starts Zack, or that nobody can read although it speaks of Zack.
pub fn look_for_entries(homes: &Homes) -> Vec<String> {
    let starts = unlisted(homes, None);
    let line = |t: Target| {
        let at = t.path.display();
        if starts.iter().any(|(_, path)| *path == t.path) {
            return Some(format!("{} starts Zack: {at}", t.name));
        }
        if !t.path.exists() || look(&t.path, Client::of(t.name).form).is_some() {
            return None;
        }
        let bytes = fs::read(&t.path);
        let speaks = bytes.map_or(true, |b| b.windows(4).any(|w| w == b"zack"));
        speaks.then(|| format!("{} may start Zack, nobody can read {at}", t.name))
    };
    places(homes).into_iter().filter_map(line).collect()
}
fn remove_client(receipt: &Receipt, name: &str, place: &Path, mine: &Installed) -> Result<Found> {
    let client = Client::of(name);
    let found = RefCell::new(Found::Nothing);
    let rules = Rules {
        form: client.form,
        without: &|data| client.others(data),
        ready: &|_| Ok(()),
    };
    edit_file(receipt, &Spot::of(place)?, &rules, |text, data| {
        let entry = &client.found(data);
        let back = || mine.back.as_ref().and_then(|b| b.apply(text));
        let cut = || client.cut(text, mine.made, mine.theirs);
        if mine.theirs.entry {
            found.replace(match entry.is_null() {
                true => Found::Ours(vec![]),
                false => Found::Name,
            });
            let after = back().map_or_else(cut, Ok)?;
            return Ok(Edit::Write(after, Outcome::Updated));
        }
        let launches = [Some(&mine.launch), mine.earlier.as_ref()];
        let mut launches = launches.into_iter().flatten();
        let Some(launch) = launches.find(|l| client.starts(entry, l)) else {
            found.replace(match entry.is_null() {
                true => Found::Nothing,
                false => Found::Changed,
            });
            return Ok(Edit::Write(text.into(), Outcome::Unchanged));
        };
        let ours = client.said(&client.entry(launch));
        let fields = entry.as_object().into_iter().flatten();
        let own = fields.filter(|(k, v)| ours.get(k) != Some(v));
        found.replace(Found::Ours(own.map(|(k, _)| k.clone()).collect()));
        let after = back().map_or_else(cut, Ok)?;
        if !client.found(&client.form.read(&after)?).is_null() {
            return Err("the entry is written in a way that Zack cannot edit safely".into());
        }
        Ok(Edit::Write(after, Outcome::Updated))
    })?;
    Ok(found.into_inner())
}
