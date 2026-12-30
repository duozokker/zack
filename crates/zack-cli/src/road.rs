//! Every computer of a person reaches every other one of theirs: `ssh web-2.zack`. docs/ROAD.md says who
//! can say yes and what can go wrong.
pub mod flow;
pub mod gate;
pub mod here;
pub mod host;
pub mod join;
pub mod log;
pub mod net;
pub mod renew;
pub mod ssh;
pub mod trust;
pub mod visit;

use crate::{
    adapters::Homes,
    client::{Client, Posted, TokenReply, http_client, post_oauth},
    commands::print_line,
    connect, daemon,
    error::{Error, Result},
    os,
    profile::{Store, var},
    proof::ProofKey,
};
use join::{Entered, Joined};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{convert::Infallible, io::IsTerminal, path::Path, process::Stdio};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use trust::{Own, new_secret, public};
use zack_proto::road::{Key, LINE_KEY, is_code};

/// Agents set one of these for whatever they start.
const AGENTS: [&str; 5] = [
    "CLAUDECODE",
    "CODEX_THREAD_ID",
    "OPENCODE",
    "GEMINI_CLI",
    "CURSOR_AGENT",
];
/// Whether nobody sits in front of this process. A program of the same user can pretend that somebody
/// does, and docs/ROAD.md says what helps against that.
pub fn is_agent() -> bool {
    let terminal = std::io::stdin().is_terminal()
        || std::io::stdout().is_terminal()
        || std::io::stderr().is_terminal()
        || os::has_terminal(std::process::id()) == Some(true);
    !terminal || in_agent()
}
/// Whether an agent started this process. The app has no terminal either, and a person sits in front of it.
pub fn in_agent() -> bool {
    AGENTS.iter().any(|name| var(name).is_some())
}
/// The same for a process at the other end of the local line. One that is gone counts as an agent.
pub fn in_agent_at(caller: Option<u32>) -> bool {
    let process = caller.and_then(os::process);
    process.is_none_or(|(_, env)| started_by_agent(&env))
}
fn started_by_agent(env: &[(String, String)]) -> bool {
    let set = |(name, value): &(String, String)| AGENTS.contains(&&**name) && !value.is_empty();
    env.iter().any(set)
}
/// The same for a process at the other end of the local line. One that is gone already counts as an
/// agent, and so does one that cannot be looked at. Windows does not tell who has a terminal, so there
/// this process has to believe what the other one says about itself.
pub fn is_agent_at(caller: Option<u32>) -> bool {
    let Some(pid) = caller else { return true };
    let Some((_, env)) = os::process(pid) else {
        return true;
    };
    let person = os::has_terminal(pid).unwrap_or(cfg!(windows) && !env.is_empty());
    !person || started_by_agent(&env)
}
/// What this system is called for its person.
pub fn system() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    }
}

// ---- The new computer ----

/// Both halves of a line, from the script that it loaded. The key is never among the arguments of a
/// program, where every user of the computer could read it.
const LINE: &str = "ZACK_COMPUTER_LINE";
/// Set by `zack computer add <where>`: the person went there with their own `ssh`, and sits at the
/// first computer.
const BY_SSH: &str = "ZACK_COMPUTER_SSH";
pub struct Line {
    code: String,
    key: String,
}
impl Line {
    pub fn from_env() -> Result<Option<Self>> {
        let Ok(line) = std::env::var(LINE) else {
            return Ok(None);
        };
        let parts = line.split_once(' ').filter(|(code, key)| {
            is_code(code) && key.len() == LINE_KEY && key.bytes().all(|b| b.is_ascii_alphanumeric())
        });
        let (code, key) = parts.ok_or_else(|| {
            Error::invalid("This line is not complete. Copy all of it, up to its last letter.")
        })?;
        Ok(Some(Self {
            code: code.into(),
            key: key.into(),
        }))
    }
}
/// The sign-in that comes with the line.
#[derive(Deserialize)]
struct Grant {
    #[serde(flatten)]
    token: TokenReply,
    computer: Entered,
}
/// A new sign-in that nobody has kept yet.
pub struct Fresh {
    pub label: String,
    pub key: ProofKey,
    pub token: TokenReply,
}
/// Uses the line and waits for the yes at the other computer. `known`: the sign-in that this computer
/// has already.
pub async fn enter(
    origin: &str,
    line: &Line,
    label: String,
    known: Option<&Client>,
) -> Result<(Option<Fresh>, Joined)> {
    let by_ssh = std::env::var_os(BY_SSH).is_some();
    // The line works once, so this comes before it is used.
    if !by_ssh && os::person().is_none() {
        return Err(Error::invalid(
            "Somebody has to say yes at this computer too. Paste the line into a terminal here.",
        ));
    }
    let secret = new_secret();
    let key: Key = public(&secret);
    let root = os::is_root();
    let itself = json!({"key":key,"system":system(),"root":root});
    let (fresh, entered) = match known {
        Some(client) => {
            let input = json!({"code":line.code,"computer":itself});
            let entered = client.tell("/api/v1/computers/join", &input).await?;
            let entered = serde_json::from_value(entered)
                .map_err(|_| Error::Network("The server sent an unreadable reply.".into()))?;
            (None, entered)
        }
        None => {
            let key = ProofKey::generate();
            let public = key.public_b64();
            let itself = itself.to_string();
            let pairs = [
                ("grant_type", "urn:zack:oauth:grant-type:computer"),
                ("code", &*line.code),
                ("proof_public_key", &*public),
                ("computer", &*itself),
                ("host", &*label),
            ];
            let http = http_client(origin)?;
            match post_oauth::<Grant>(&http, origin, "/oauth/token", &pairs, &key, "").await? {
                Posted::Refused(e) if e.code == "expired_token" => {
                    return Err(Error::invalid("This line was used already or is too old."));
                }
                Posted::Refused(e) => return Err(Error::invalid(e.reason())),
                Posted::Ok(Grant { token, computer }) => {
                    let label = label.clone();
                    (Some(Fresh { label, key, token }), computer)
                }
            }
        }
    };
    let asks = async |offer: &join::Offer, number: &str| {
        let (name, first) = (&offer.name, &offer.first);
        print_line(&format!(
            "\nThis computer becomes one of yours, as {name}. {first} has to show this number:\n\n    {number}\n"
        ))?;
        if by_ssh {
            // Nobody is here to ask about agents, so none may come.
            return Ok(Some(false));
        }
        let Some(mut typed) = question("Enter: yes.\nn and Enter: no.")? else {
            return Ok(None);
        };
        if answer(&mut typed, &["", "n"]).await != Some("") {
            return Ok(None);
        }
        print_line(
            "\nMay your agents work here too? They could do everything here that you can.\nEnter: no.\ny and Enter: yes.",
        )?;
        let agents = answer(&mut typed, &["", "y"]).await == Some("y");
        print_line(&format!("Waiting for the yes at {first}."))?;
        Ok(Some(agents))
    };
    let line = (&*line.code, &*line.key);
    let joined = join::ask(&secret, &entered, line, (&label, system(), root), asks).await;
    match joined {
        Ok(joined) => Ok((fresh, joined)),
        Err(e) => {
            if let Some(fresh) = &fresh {
                // It has no rights, and ends by itself soon in any case.
                let _ = connect::end_fresh(origin, fresh).await;
            }
            Err(e)
        }
    }
}
/// What the new computer says when it did not get to the end.
pub fn not_joined(e: &Error) -> Error {
    Error::invalid(format!(
        "{e}\n\nZack is installed. This computer is not one of yours yet.\nNext: run zack computer add on the other computer, and paste the new line here."
    ))
}
/// The profile holds the key of a computer that is one of them.
pub fn is_in(store: &Store, id: &str) -> bool {
    let own = store.profile_dir(id).and_then(|dir| Own::load(&dir));
    own.is_ok_and(|own| own.is_some())
}
/// Forgets the key of this computer. Returns whether Zack made its listener outlast a sign-out.
pub fn forget(store: &Store, id: &str) -> bool {
    let own = store.profile_dir(id).and_then(|dir| Own::load(&dir));
    own.ok().flatten().is_some_and(|own| own.lingers)
}

// ---- What a person does ----

pub enum Do {
    Add {
        to: Option<String>,
        name: Option<String>,
    },
    List,
    Log,
    Close(Option<String>),
    Open,
    Allow(String),
    /// Whether agents may work here.
    Agents(bool),
    Remove(String),
    /// The newest version, here or on the named one.
    Update(Option<String>),
}
/// Commands that let somebody in need a person.
pub(crate) fn person(what: &str) -> Result<()> {
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && !is_agent() {
        return Ok(());
    }
    Err(Error::invalid(format!(
        "Only a person can {what}. Open a terminal on this computer and run it there yourself."
    )))
}
/// Starts the listener if it does not run, because it alone knows the other computers.
pub(crate) async fn listener(store: &Store, id: &str, exe: &Path) -> Result<std::path::PathBuf> {
    daemon::start_detached(store, id, exe, None).await?;
    Ok(store.socket(id))
}
async fn say(store: &Store, id: &str, exe: &Path, what: Value) -> Result<Value> {
    let socket = listener(store, id, exe).await?;
    let request = json!({"type":"computers","do":what});
    let reply = daemon::ask_for(&socket, &request, 60).await?;
    match reply["error"].as_str() {
        Some(why) => Err(Error::invalid(why)),
        None => Ok(reply),
    }
}
/// How long the listener may take to stop what runs here.
const STOPS: u64 = 3;
/// Closes this computer, or only keeps agents out. That also works when the listener hangs or does not run.
async fn shut(store: &Store, id: &str, exe: &Path, agents: bool) -> Result<()> {
    let what = match agents {
        true => json!({"agents":false}),
        false => json!({"close":true}),
    };
    let request = json!({"type":"computers","do":what});
    match daemon::ask_for(&store.socket(id), &request, STOPS).await {
        Ok(reply) if reply["error"].is_null() => return Ok(()),
        // One of another version, or there is nothing to close.
        Ok(_) => return say(store, id, exe, what).await.map(drop),
        Err(_) => {}
    }
    let dir = store.profile_dir(id)?;
    // Without the server it takes longer to answer, but it has done it.
    if !here::is_shut(&dir, agents) {
        here::shut(&dir, agents).await?;
        // The server hears it from a new one. If that does not start, it counts here all the same.
        let _ = listener(store, id, exe).await;
    }
    Ok(())
}
pub async fn run(store: &Store, id: &str, exe: &Path, what: Do) -> Result<()> {
    match what {
        Do::Add { to, name } => add(store, id, exe, to, name).await,
        Do::List => {
            let all = say(store, id, exe, json!("list")).await?;
            print_line(list(&all).trim_end())
        }
        Do::Log => {
            for line in log::read(&store.profile_dir(id)?)? {
                let text = |name: &str| line[name].as_str().unwrap_or_default().to_owned();
                let what = match &*text("what") {
                    "came" => "came here",
                    "agent came" => "an agent came here",
                    "left" => "left again",
                    "went" => "this computer went there",
                    "returned" => "this computer came back",
                    "screen asked" => "asked for the screen of this computer",
                    "screen looks" => "looks at the screen of this computer",
                    "screen acts" => "uses the screen of this computer",
                    "screen left" => "left the screen again",
                    "screen stopped" => "a person ended what it did at the screen",
                    "screen refused" => "a person said no",
                    "screen unanswered" => "nobody answered",
                    "asks for screen" => "went from here and asked for the screen there",
                    "left screen" => "is done with the screen there, or was sent away",
                    "updated" => "the new version runs",
                    "newest" => "this was the newest version already",
                    "not updated" => "the new version was not installed. The old one runs",
                    "went back" => {
                        "the new version did not get to the server. The old one runs again"
                    }
                    _ => "the listener does not run. Run zack doctor",
                };
                let at = text("at").replace('T', " ");
                let at = at.split('.').next().unwrap_or_default().to_owned();
                let agent = match &*text("agent") {
                    "" => String::new(),
                    agent => format!("{agent}: "),
                };
                print_line(&format!("{at}  {}  {agent}{what}", text("with")))?;
            }
            Ok(())
        }
        Do::Close(None) => {
            shut(store, id, exe, false).await?;
            print_line(
                "Closed. Nobody gets to this computer until you run zack computer open here. Shared folders of this computer end too.",
            )
        }
        Do::Open => {
            person("open a computer")?;
            say(store, id, exe, json!({"close":false})).await?;
            print_line("Open again.")
        }
        Do::Close(Some(name)) => {
            say(store, id, exe, json!({"stop":name})).await?;
            print_line(&format!(
                "{name} was asked to close. zack computer list says when it has. Only somebody at {name} can open it again."
            ))
        }
        Do::Update(None) => renew::begin(id, exe),
        Do::Update(Some(name)) => {
            let line = ["zack", "computer", "update"].map(str::to_owned);
            match on(store, id, exe, &name, &line).await? {
                0 => Ok(()),
                _ => Err(Error::invalid(format!("{name} is not updated."))),
            }
        }
        Do::Allow(name) => {
            person("let another computer in")?;
            say(store, id, exe, json!({"allow":name})).await?;
            print_line(&format!("{name} may come to this computer now."))
        }
        Do::Agents(allowed) => {
            if allowed {
                person("let agents work on a computer")?;
            }
            match allowed {
                true => drop(say(store, id, exe, json!({"agents":true})).await?),
                false => shut(store, id, exe, true).await?,
            }
            print_line(match allowed {
                true => {
                    "Your agents may work here now, from your other computers. To end that: zack computer agents off"
                }
                false => {
                    "No agent comes to this computer any more. Shared folders of this computer end too."
                }
            })
        }
        Do::Remove(name) => {
            say(store, id, exe, json!({"remove":name})).await?;
            print_line(&format!(
                "{name} is removed and signed out, and its name is free again. What it still has open ends when it or the others hear of this. Until then zack computer list shows it."
            ))
        }
    }
}
fn list(all: &Value) -> String {
    let mut text = String::new();
    let none = vec![];
    let computers = all["computers"].as_array().unwrap_or(&none);
    let width = computers
        .iter()
        .filter_map(|c| c["name"].as_str())
        .map(str::len)
        .max();
    let width = width.unwrap_or(0);
    for c in computers {
        let is = |field: &str| c[field] == true;
        let state = match c["stop"].as_str() {
            _ if is("removed") => "removed, but it has not looked since",
            Some("asked") => "asked to close, but it has not looked since",
            _ if is("closed") => "closed",
            _ if is("online") => "on",
            _ => "off",
        };
        let mut notes = vec![
            state.to_owned(),
            c["system"].as_str().unwrap_or_default().into(),
        ];
        if is("agents") && !is("removed") {
            notes.push("agents may work there".into());
        }
        if is("root") {
            let windows = c["system"] == "Windows";
            notes.push(
                if windows {
                    "runs as administrator"
                } else {
                    "runs as root"
                }
                .into(),
            );
        }
        if is("me") {
            notes.push("this computer".into());
        } else if !is("comes") && !is("removed") {
            notes.push("cannot come here".into());
        }
        let name = c["name"].as_str().unwrap_or_default();
        text += &format!("{name:width$}  {}\n", notes.join(", "));
    }
    for visit in all["visits"].as_array().unwrap_or(&none) {
        let name = visit["name"].as_str().unwrap_or_default();
        text += &match visit["agent"] == true {
            true => format!(
                "\nAn agent from {name} works on this computer now. To stop it: zack computer agents off"
            ),
            false => format!("\n{name} is on this computer now."),
        };
    }
    if let Some(why) = all["problem"].as_str() {
        text += &format!("\nThis list may be old: {why}");
    }
    text
}

async fn add(
    store: &Store,
    id: &str,
    exe: &Path,
    to: Option<String>,
    name: Option<String>,
) -> Result<()> {
    person("add a computer")?;
    if to
        .as_deref()
        .is_some_and(|to| to.starts_with('-') || to.contains(char::is_whitespace))
    {
        return Err(Error::invalid(
            "Name the other computer as for ssh, for example root@web-2.example.com.",
        ));
    }
    let homes = Homes::from_env()?;
    let socket = listener(store, id, exe).await?;
    let line = os::connect(&socket).await;
    let line =
        line.map_err(|_| Error::invalid("The listener does not answer. Run zack doctor."))?;
    let (read, mut write) = line.into_split();
    let mut lines = BufReader::new(read).lines();
    let request = json!({"type":"computer_add","name":name});
    let gone = |_| Error::invalid("The listener stopped. Run this again.");
    write
        .write_all(format!("{request}\n").as_bytes())
        .await
        .map_err(gone)?;
    let mut there: Option<tokio::process::Child> = None;
    let mut added = false;
    loop {
        let ended = async {
            match &mut there {
                Some(ssh) if !added => ssh.wait().await,
                _ => std::future::pending().await,
            }
        };
        let line = tokio::select! {
            biased;
            line = lines.next_line() => line.map_err(gone)?,
            _ = ended => {
                let to = to.as_deref().unwrap_or_default();
                return Err(Error::invalid(format!(
                    "ssh to {to} ended before the computer was added. Check that this works: ssh {to}\nThen run this again for a new line."
                )));
            }
        };
        let Some(line) = line else { break };
        let event: Value = serde_json::from_str(&line).unwrap_or_default();
        if let Some(why) = event["error"].as_str() {
            return Err(Error::invalid(why));
        }
        if let Some(line) = event["line"].as_str() {
            if let Some(to) = &to {
                there = Some(paste(to, line).await?);
                continue;
            }
            print_line(&format!(
                "Paste this into a terminal on the new computer. Then press Enter on both when they show the same number.\nIt works once, for {} minutes, while this stays open.\n\n{line}\n\nOn Windows, in PowerShell:\n\n{}\n",
                event["minutes"],
                event["windows"].as_str().unwrap_or_default()
            ))?;
        }
        if event["asks"].is_object() {
            let (yes, both) = tokio::select! {
                biased;
                // The person at the new one was faster and said no, or it is gone.
                line = lines.next_line() => {
                    let line = line.ok().flatten().unwrap_or_default();
                    let event: Value = serde_json::from_str(&line).unwrap_or_default();
                    let why = event["error"].as_str();
                    return Err(Error::invalid(why.unwrap_or("The listener stopped. Run this again.")));
                }
                decided = decide(&event["asks"]) => decided?,
            };
            let answer = json!({"type":"computer_answer","yes":yes,"both":both});
            write
                .write_all(format!("{answer}\n").as_bytes())
                .await
                .map_err(gone)?;
        }
        if let Some(name) = event["waits"]["name"].as_str() {
            print_line(&format!("Now press Enter on {name} too."))?;
        }
        if let Some(name) = event["added"]["name"].as_str() {
            added = true;
            print_line(&format!(
                "{name} is one of your computers now. Waiting for it to be ready."
            ))?;
        }
        if event["done"].is_object() {
            print_line(&ready(&event["done"]))?;
            break;
        }
    }
    if let Some(mut there) = there {
        let _ = there.wait().await;
    }
    // The first line may have made this computer one of them only now.
    ssh::set_up(store, &homes, exe).await?;
    connect::refresh_listener(store, id, exe, &homes).await
}
/// Runs the line on the other computer over the `ssh` that a person has to it already.
async fn paste(to: &str, line: &str) -> Result<tokio::process::Child> {
    let fails = |e: std::io::Error| Error::invalid(format!("ssh does not start: {e}"));
    let mut ssh = tokio::process::Command::new(os::program("ssh"));
    ssh.args(["--", to, "sh"]).stdin(Stdio::piped());
    let mut ssh = ssh.spawn().map_err(fails)?;
    // Its arguments are for everybody on both computers to see.
    if let Some(mut input) = ssh.stdin.take() {
        // Whoever does not read this ends, and that is what counts.
        let store = if zack_credentials::file_requested() {
            " ZACK_CREDENTIAL_STORE=file"
        } else {
            ""
        };
        let line = format!("export {BY_SSH}=1{store}; {line}\n");
        let _ = input.write_all(line.as_bytes()).await;
    }
    Ok(ssh)
}
type Typed = tokio::sync::mpsc::UnboundedReceiver<String>;
/// Shows a question and returns the lines that the person at the terminal types from then on. None: there
/// is no terminal.
pub(crate) fn question(text: &str) -> Result<Option<Typed>> {
    // It throws away what was typed before. After the question that could be the answer already, and this
    // would wait for it forever.
    let typed = typed();
    print_line(text)?;
    Ok(typed)
}
fn typed() -> Option<Typed> {
    let terminal = os::person()?;
    let (said, typed) = tokio::sync::mpsc::unbounded_channel();
    // Nothing can stop this from waiting for a key, so it is no task.
    std::thread::spawn(move || {
        let lines = std::io::BufRead::lines(std::io::BufReader::new(terminal));
        lines
            .map_while(std::result::Result::ok)
            .find(|line| said.send(line.trim().to_lowercase()).is_err())
    });
    Some(typed)
}
/// Waits for one of these. None if the terminal is gone.
pub(crate) async fn answer(typed: &mut Typed, all: &[&'static str]) -> Option<&'static str> {
    loop {
        let line = typed.recv().await?;
        if let Some(found) = all.iter().find(|one| **one == line) {
            return Some(found);
        }
        let all: Vec<_> = all.iter().skip(1).copied().collect();
        print_line(&format!("Enter, {}?", all.join(" or "))).ok()?;
    }
}
/// Whether it is one of them, and whether it may go to the others.
async fn decide(asks: &Value) -> Result<(bool, bool)> {
    let text = |field: &str| asks[field].as_str().unwrap_or_default();
    let root = if asks["root"] == true {
        if text("system") == "Windows" {
            ", as administrator"
        } else {
            ", as root"
        }
    } else {
        ""
    };
    let typed = question(&format!(
        "\n{} ({}{root}) becomes one of your computers, as {}. It has to show this number:\n\n    {}\n\nEnter: yes. You reach it, and it does not reach your others.\nb and Enter: yes, and it reaches your others too.\nn and Enter: no.",
        text("host"),
        text("system"),
        text("name"),
        text("number"),
    ))?;
    let Some(mut typed) = typed else {
        return Ok((false, false));
    };
    Ok(match answer(&mut typed, &["", "b", "n"]).await {
        Some("") => (true, false),
        Some("b") => (true, true),
        _ => (false, false),
    })
}
fn ready(done: &Value) -> String {
    let name = done["name"].as_str().unwrap_or_default();
    if done["online"] != true {
        return format!(
            "{name} is added but does not answer yet. Look at its screen, or run zack doctor there."
        );
    }
    let after = match done["lasts"] == true {
        true => "It stays reachable after a restart.",
        false => "After a restart it is reachable once somebody has signed in there.",
    };
    let agents = match done["agents"] == true {
        true => "Your agents may work there too.",
        false => {
            "Your agents may not work there. To change that, run there: zack computer agents on"
        }
    };
    format!("{name} is ready. {after} Go there with:\n\n  ssh {name}.zack\n\n{agents}")
}

// ---- Going there ----

/// What `ssh` runs to get to a computer. It speaks with `ssh` on its input and output. `agent`: one works there, also
/// when a person started it.
pub async fn to(
    store: &Store,
    id: &str,
    exe: &Path,
    name: &str,
    agent: bool,
) -> Result<Infallible> {
    let name = name.strip_suffix(".zack").unwrap_or(name);
    let socket = listener(store, id, exe).await?;
    let line = os::connect(&socket).await;
    let line =
        line.map_err(|_| Error::invalid("The listener does not answer. Run zack doctor."))?;
    if !os::same_user(&line) {
        return Err(Error::invalid("The listener belongs to another account."));
    }
    let (read, mut write) = line.into_split();
    let mut read = BufReader::new(read);
    let gone = |_| Error::invalid("The listener stopped.");
    let request = json!({"type":"road","to":name,"agent":agent || is_agent()});
    write
        .write_all(format!("{request}\n").as_bytes())
        .await
        .map_err(gone)?;
    let mut first = String::new();
    read.read_line(&mut first).await.map_err(gone)?;
    let first: Value =
        serde_json::from_str(&first).map_err(|_| Error::invalid("The listener stopped."))?;
    if let Some(why) = first["error"].as_str() {
        return Err(Error::invalid(why));
    }
    let mut out = tokio::io::stdout();
    tokio::spawn(async move {
        let _ = tokio::io::copy(&mut tokio::io::stdin(), &mut write).await;
        let _ = write.shutdown().await;
    });
    let mut part = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = read.read(&mut part).await {
        if out.write_all(&part[..n]).await.is_err() || out.flush().await.is_err() {
            break;
        }
    }
    // `ssh` waits for the end of this process, which would wait for one more word from `ssh`.
    std::process::exit(0)
}
/// `zack on web-2 -- command`: the same as `ssh`, for agents and scripts, also without the entry in the
/// settings of `ssh`.
pub async fn on(store: &Store, id: &str, exe: &Path, name: &str, command: &[String]) -> Result<u8> {
    let ssh = ssh_to(store, id, exe, name_of(name)?, false, command)?;
    let status = tokio::process::Command::from(ssh).status().await;
    Ok(os::exit_code(status.map_err(no_ssh)?))
}
/// The name of a computer, from what somebody typed.
pub fn name_of(typed: &str) -> Result<&str> {
    let name = typed.strip_suffix(".zack").unwrap_or(typed);
    if zack_proto::road::is_name(name) {
        return Ok(name);
    }
    Err(Error::invalid(format!(
        "{name:?} is no name of a computer. Run zack computer list."
    )))
}
/// The `ssh` that goes to a computer. `zack agent --on` speaks over its input and output, as an `agent`, so that the
/// other computer lets it in only if agents may work there.
pub fn ssh_to(
    store: &Store,
    id: &str,
    exe: &Path,
    name: &str,
    agent: bool,
    command: &[String],
) -> Result<std::process::Command> {
    let config = ssh::write(store, exe)?;
    let line = match command {
        [one] => one.clone(),
        many => host::Run::words(many),
    };
    let mut ssh = std::process::Command::new(os::program("ssh"));
    // What stands here comes before what the file says. Only this call goes with this sign-in.
    let proxy = format!("ProxyCommand={}", ssh::proxy(exe, Some(id), agent)?);
    ssh.arg("-F").arg(config).args(["-o", &proxy]);
    ssh.arg(format!("{name}.zack"));
    if !command.is_empty() {
        ssh.arg("--").arg(line);
    }
    Ok(ssh)
}
pub fn no_ssh(e: std::io::Error) -> Error {
    Error::invalid(format!("ssh does not start: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caller_that_is_gone_counts_as_an_agent() {
        assert!(is_agent_at(None));
        let mut gone = std::process::Command::new(std::env::current_exe().unwrap());
        let mut gone = gone.arg("--list").stdout(Stdio::null()).spawn().unwrap();
        gone.wait().unwrap();
        assert!(is_agent_at(Some(gone.id())));
    }
}
