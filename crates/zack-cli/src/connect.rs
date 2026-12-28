//! One command from nothing to a signed-in profile with every local agent client set up. It also
//! repairs that state, and takes it back.
use crate::{
    adapters::{self, Homes, Launch, Outcome, Report},
    client::{
        CLIENT_ID, Client, Posted, TokenReply, backoff, http_client, normalize_origin, post_oauth,
    },
    commands, daemon,
    dir::Dir,
    door::{Ours, own, take},
    error::{Context, Error, Result},
    legacy::{self, Cleaned},
    loopback::{self, Back},
    os::{self, service},
    profile::{Profile, ProfileLock, Store, new_profile_id, valid_profile_id},
    proof::{ProofKey, pkce},
    receipt::{EARLIER, RECEIPT, Receipt, State, What},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::IsTerminal,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::Instant,
};
use zack_proto::{ErrorCode, Id, Seq, fork, loopback::browser};
use zeroize::Zeroizing;

/// `install.sh` writes the address of the server it came from here.
pub const SERVER_FILE: &str = "server";
const APP_CLIENT: &str = "zack-app";
/// Holds the person's own sign-in for the app, apart from the profiles that agents use.
pub const APP_DIR: &str = "app";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Sign in if necessary, then set everything up.
    Connect,
    /// Sign in anew, for another account.
    Switch,
    /// Set everything up again and never ask for a sign-in.
    Repair,
}
pub struct Options {
    /// Default: the server of the current profile, else `home_server`.
    pub url: Option<String>,
    pub mode: Mode,
    pub code: bool,
    pub daemon: bool,
    pub label: Option<String>,
    pub exe: PathBuf,
    pub homes: Homes,
    /// One JSON object per line instead of text, for the app.
    pub json: bool,
    /// Length of one protocol second. Tests shorten it.
    pub second: Duration,
}
#[derive(Deserialize)]
struct Device {
    device_code: String,
    user_code: String,
    verification_uri_complete: String,
    #[serde(default = "default_interval")]
    interval: u32,
    expires_in: u32,
    /// The server decides this request together with the one it was sent `with`.
    #[serde(default)]
    linked: bool,
}
const fn default_interval() -> u32 {
    5
}

pub async fn run(store: &Store, options: Options) -> Result<()> {
    let json = options.json;
    let result = set_up(store, options).await;
    // The app does not see the error output. Without `done` it knows that this is not the end.
    if let (true, Err(e)) = (json, &result) {
        let event = json!({"event":"problem","text":e.to_string()});
        commands::print_line(&event.to_string())?;
    }
    result
}
async fn set_up(store: &Store, options: Options) -> Result<()> {
    let origin = normalize_origin(&match &options.url {
        Some(url) => url.clone(),
        None => match store.select(None) {
            Ok(id) => store.load(&id)?.origin.clone(),
            Err(_) => home_server(store).ok_or_else(|| {
                Error::invalid(
                    "Which Zack server? Name its address: zack connect --url https://zack.example.com",
                )
            })?,
        },
    })?;
    let say = |event: Value, text: String| {
        commands::print_line(&if options.json {
            event.to_string()
        } else {
            text
        })
    };
    let closed = store.closed().iter().map(|dir| {
        format!(
            "{} was open to your group. Now only you can write there.",
            dir.display()
        )
    });
    let closed: Vec<String> = closed.collect();
    // The app reads the request for its approval first.
    if !options.json {
        closed.iter().try_for_each(|t| commands::print_line(t))?;
    }
    // The same choices as in the app, which words them itself.
    let unreachable = |e| match e {
        Error::Network(why) if !options.json => Error::Network(format!(
            "{why} Try again:\nzack connect --url {origin}\nOr use another server:\nzack connect --url https://zack.example.com"
        )),
        e => e,
    };
    let mut offline = None;
    let known = match reusable(store, &origin).await {
        _ if options.mode == Mode::Switch => None,
        // The files on this machine can be repaired without the server.
        Err(Error::Network(why)) if options.mode == Mode::Repair => {
            offline = Some(why);
            signed_in(store, &origin)?.into_iter().next()
        }
        known => known.map_err(unreachable)?,
    };
    let mut switched = None;
    let known = match known {
        Some(old) if options.json && options.mode == Mode::Connect => {
            let (id, before) = same_person(store, &origin, &options, old).await?;
            switched = before;
            Some(id)
        }
        known => known,
    };
    let id = match known {
        Some(id) => id,
        None if options.mode == Mode::Repair => return Err(Error::Reconnect(origin)),
        None => sign_in(store, &origin, &options)
            .await
            .map_err(unreachable)?,
    };
    store.set_default(&id)?;
    let client = Client::open(store.clone(), &id)?;
    let name = match offline {
        None => actor_name(&client).await,
        Some(_) => client.profile().label.clone(),
    };
    say(
        json!({"event":"signed_in","origin":origin,"name":name}),
        format!("\nConnected to {origin} as {name}"),
    )?;
    if let Some(Before { person, problems }) = switched {
        commands::print_line(&json!({"event":"switched","before":person}).to_string())?;
        for text in problems {
            commands::print_line(&json!({"event":"problem","text":text}).to_string())?;
        }
    }

    if options.json {
        for text in &closed {
            commands::print_line(&json!({"event":"cleaned","text":text}).to_string())?;
        }
    }

    let launch = Launch::new(&options.exe, &id, options.code)?;
    let (lines, runner) = {
        let _lock = store.lock_clients().await?;
        let receipt = Receipt::of(store)?;
        receipt.clear()?;
        let reports = adapters::install_clients(&options.homes, &receipt, &launch);
        let cleaned = legacy::clean(&options.homes, &receipt);
        let skills = adapters::install_skills(&options.homes, &receipt);
        let runner = legacy::retire(&options.homes, store.home());
        (summary(&reports, &cleaned, &skills), runner)
    };
    let width = lines.iter().map(|l| l.name.len()).max().unwrap_or(0);
    for Line { name, ok, text, .. } in &lines {
        say(
            json!({"event":"client","name":name,"ok":ok,"text":text}),
            format!("  {name:width$}  {text}"),
        )?;
    }
    if lines.is_empty() {
        say(
            json!({"event":"no_clients"}),
            "No agent found on this computer. Install one, then run zack connect again.".into(),
        )?;
    }
    let mut problems = vec![];
    match runner {
        None => {}
        Some(Ok(text)) => say(json!({"event":"cleaned","text":text}), text)?,
        Some(Err(why)) => problems.push(why),
    }
    if let Err(e) = verify(&launch, store, options.code).await {
        problems.push(format!("The Zack server for agents does not start. {e}"));
    }
    if options.daemon {
        problems.extend(start_listener(store, &id, &options).await.err());
    }
    problems
        .extend(offline.map(|why| format!("{why} Everything here is ready for when it is back.")));
    for text in problems {
        say(json!({"event":"problem","text":text}), text.clone())?;
    }
    if options.json {
        return commands::print_line(&json!({"event":"done"}).to_string());
    }
    let next = next(&lines);
    if let Some(next) = &next {
        commands::print_line(&format!("\n{next}"))?;
    }
    // An agent that runs this wants to know what waits. A person in a terminal sees the app.
    if options.mode == Mode::Repair || std::io::stdout().is_terminal() {
        return Ok(());
    }
    commands::prime(&client, commands::Since::Last, None, next.as_deref()).await
}

/// For whom the agents of this computer acted until now.
struct Before {
    person: Option<String>,
    /// What is still there of the earlier sign-in.
    problems: Vec<String>,
}
/// The app signs a person in while the agents here already have a sign-in. It says who that is on
/// stdin. For the same person nothing changes. For another one the approval that the app just got
/// covers the agents too: they get a new sign-in, and the old one ends.
async fn same_person(
    store: &Store,
    origin: &str,
    options: &Options,
    old: String,
) -> Result<(String, Option<Before>)> {
    let client = Client::open(store.clone(), &old)?;
    let agent = directory(&client, client.profile().actor_id).await;
    // Without an answer nobody knows, and that counts as another person.
    let person = agent.as_ref().and_then(|a| a["owner"].as_str());
    let person = person.and_then(|id| id.parse::<Id>().ok());
    let name = match person {
        Some(id) => directory(&client, id).await,
        None => None,
    };
    let name = name.and_then(|p| p["name"].as_str().map(str::to_owned));
    let label = options.label.clone().unwrap_or_else(device_label);
    let request = match ask(origin, CLIENT_ID, label, None, None, options.second).await {
        Ok(request) => request,
        Err(e) => {
            // The app still learns whose agents these are, and says so.
            let event = json!({"event":"problem","text":e.to_string(),"person":person,"name":name});
            commands::print_line(&event.to_string())?;
            return Ok((old, None));
        }
    };
    let event = json!({"event":"waiting","origin":origin,"device_code":request.device.device_code,
        "person":person,"name":name});
    commands::print_line(&event.to_string())?;
    let told = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        let input = std::io::stdin();
        if !input.is_terminal() {
            let _ = input.read_line(&mut line);
        }
        serde_json::from_str::<Value>(&line).ok()?["person"]
            .as_str()?
            .parse::<Id>()
            .ok()
    });
    match told.await.ok().flatten() {
        None => return Ok((old, None)),
        now if now == person => return Ok((old, None)),
        Some(_) => {}
    }
    let token = decided(origin, &request, Duration::ZERO, options.second).await?;
    let id = keep(store, origin, &request, token).await?;
    if id == old {
        return Ok((id, None));
    }
    let mut problems = {
        let _lock = store.lock_clients().await?;
        end_listener(store, &Receipt::of(store)?, &old, &options.homes).await?
    };
    let ended = revoke(&store.load(&old)?).await;
    store.update(&old, Profile::clear_credentials).await?;
    problems.extend(ended.err().map(|e| {
        format!("{origin} still lists the earlier sign-in of the agents. Sign it out there, on the start page in the browser. {e}")
    }));
    let before = Before {
        person: name,
        problems,
    };
    Ok((id, Some(before)))
}

/// Where a new installation signs in: the server it was installed from, else the one that a
/// release was built for. The public release and a build from source have none.
pub fn home_server(store: &Store) -> Option<String> {
    let named = store.home().read_private(SERVER_FILE).ok();
    let named = named.and_then(|bytes| normalize_origin(std::str::from_utf8(&bytes).ok()?).ok());
    named.or_else(|| normalize_origin(option_env!("ZACK_DEFAULT_ORIGIN")?).ok())
}

/// What a person reads about one client.
struct Line {
    name: &'static str,
    ok: bool,
    text: String,
    /// It starts Zack from its next start on.
    new: bool,
    connected: bool,
}
/// What to do now, in one sentence or two. Nothing when no agent can start Zack.
fn next(lines: &[Line]) -> Option<String> {
    let say = "Then say to your agent: What is waiting for me in Zack?";
    let new: Vec<&str> = lines.iter().filter(|l| l.new).map(|l| l.name).collect();
    match &new[..] {
        [] if lines.iter().any(|l| l.connected) => Some(say.trim_start_matches("Then ").into()),
        [] => None,
        [one] => Some(format!("Restart {one}. {say}")),
        [most @ .., last] => Some(format!("Restart {} and {last}. {say}", most.join(", "))),
    }
    .map(|text| text[..1].to_uppercase() + &text[1..])
}
fn summary(reports: &[Report], cleaned: &[Cleaned], skills: &[Report]) -> Vec<Line> {
    let mut names: Vec<&'static str> = vec![];
    for name in reports
        .iter()
        .map(|r| r.name)
        .chain(cleaned.iter().map(|c| c.name))
    {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
        .into_iter()
        .map(|name| {
            let mine = || reports.iter().filter(|r| r.name == name);
            let cleaned = || cleaned.iter().filter(|c| c.name == name);
            let changed =
                mine().any(|r| matches!(r.outcome, Outcome::Installed | Outcome::Updated));
            let mut parts: Vec<String> = mine()
                .filter(|r| !r.ok())
                .map(|r| match &r.outcome {
                    Outcome::Collision(what) => format!(
                        "not connected: {} has its own {what}. Remove it, then run zack connect",
                        r.path.display()
                    ),
                    Outcome::Failed(why) => {
                        format!("not connected: {}: {why}", r.path.display())
                    }
                    _ => String::new(),
                })
                .collect();
            let ok = parts.is_empty();
            let connected = mine().next().is_some() && ok;
            if connected {
                parts.push(
                    if changed {
                        "connected"
                    } else {
                        "already connected"
                    }
                    .into(),
                );
            }
            let removed = mine().map(|r| r.removed).sum::<usize>()
                + cleaned().map(|c| c.removed).sum::<usize>();
            match removed {
                0 => {}
                1 => parts.push("1 old entry removed".into()),
                n => parts.push(format!("{n} old entries removed")),
            }
            let mut text = parts.join(", ");
            let skill = format!("{name} skill");
            let own = skills.iter().filter(|r| r.name == skill && !r.ok());
            for note in cleaned()
                .flat_map(|c| c.kept.iter().cloned())
                .chain(own.map(|r| match &r.outcome {
                    Outcome::Failed(why) => format!("The skill was not written: {why}"),
                    _ => format!("{} is your own version, so it stayed", r.path.display()),
                }))
            {
                text += &format!(". {note}");
            }
            Line {
                name,
                ok,
                text,
                new: connected && changed,
                connected,
            }
        })
        .collect()
}

/// Ends the sign-ins of this computer and removes everything `zack connect` put on it. An error
/// means that something is still there, and that the same command can finish later.
pub async fn disconnect(store: &Store, homes: &Homes) -> Result<()> {
    let _lock = store.lock_clients().await?;
    let receipt = Receipt::of(store)?;
    let left = leave(store, homes, &receipt).await?;
    // A listener that is still set up is found by its profile the next time.
    let swept = !left.listener && sweep(store.home())?;
    receipt.close()?;
    if left.stays || !swept {
        return Err(Error::invalid(
            "Not everything of Zack is gone, see above. Then run zack disconnect again.",
        ));
    }
    Ok(())
}
/// What `leave` could not take away.
#[derive(Default)]
pub struct Left {
    /// Something is still there that has to go.
    pub stays: bool,
    /// A listener is part of that.
    pub listener: bool,
}
/// Everything but Zack's own folder. Callers hold the `lock_clients` lock.
pub async fn leave(store: &Store, homes: &Homes, receipt: &Receipt<'_>) -> Result<Left> {
    receipt.clear()?;
    let mut left = Left::default();
    // Before the sign-in ends, or the listener would go on with one that is gone. Also those whose
    // profile is gone already.
    let mut ids = BTreeSet::from_iter(store.list()?);
    let list = receipt.list().files.clone();
    let listed = list.iter().filter(|(_, file)| file.what == What::Listener);
    ids.extend(listed.filter_map(|(path, _)| service::service_id(path)));
    for id in ids {
        for text in end_listener(store, receipt, &id, homes).await? {
            left = Left {
                stays: true,
                listener: true,
            };
            commands::print_line(&text)?;
        }
    }
    let mut profiles: Vec<Profile> = store
        .list()?
        .iter()
        .filter_map(|id| store.load(id).ok())
        .collect();
    let app = store.home().child(APP_DIR).ok();
    let own = app.and_then(|dir| dir.read_private("profile.json").ok());
    profiles.extend(own.and_then(|bytes| serde_json::from_slice(&bytes).ok()));
    for profile in &profiles {
        match revoke(profile).await {
            Err(e) => commands::print_line(&format!(
                "{} still lists this computer. Sign it out there, on the start page in the browser. {e}",
                profile.origin
            ))?,
            // The profile stays until its listener is gone, but not what it signs in with.
            Ok(()) if left.listener && store.load(&profile.profile_id).is_ok() => {
                let id = &profile.profile_id;
                store.update(id, Profile::clear_credentials).await?;
            }
            Ok(()) => {}
        }
    }
    for gone in adapters::remove_clients(receipt)? {
        left.stays |= gone.stays;
        commands::print_line(&gone.text)?;
    }
    for (name, path) in adapters::unlisted(homes, Some(receipt)) {
        left.stays = true;
        commands::print_line(&format!(
            "{name} still starts Zack. That entry is not on Zack's list, so you added it yourself or the list is gone. Take it out of {}",
            path.display()
        ))?;
    }
    for path in EARLIER.map(|name| store.root().join(name)) {
        if path.symlink_metadata().is_ok() {
            let text = format!(
                "{} is not from Zack or was changed, so it stays",
                path.display()
            );
            commands::print_line(&text)?;
        }
    }
    if store.home().entry(legacy::KEPT).is_ok() {
        let place = store.root().join(legacy::KEPT);
        commands::print_line(&format!(
            "Files of version 1 stay in {}. Delete them when you want.",
            place.display()
        ))?;
    }
    commands::print_line("This computer is signed out of Zack.")?;
    Ok(left)
}
/// What a file that Zack writes for itself holds. These files change all the time, so the receipt
/// has no digest of them.
#[derive(Clone, Copy)]
enum Holds {
    Nothing,
    Profile,
    /// The name of a profile that is there.
    ProfileId,
    Object,
    /// An object with this text in it.
    Text(&'static str),
    /// Lines of objects with this text in it.
    Lines(&'static str),
    Anything,
    Socket,
    /// Goes last, by `Receipt::close`, or not at all.
    Stays,
}
/// Every file of Zack in its private folder. A folder is ours when one of these is below it.
const OWN: [(&str, Holds); 21] = [
    (RECEIPT, Holds::Stays),
    (SERVER_FILE, Holds::Stays),
    ("clients.lock", Holds::Nothing),
    ("default-profile", Holds::ProfileId),
    ("daemon-<profile>.sock", Holds::Socket),
    ("app/profile.json", Holds::Profile),
    ("app/profile.lock", Holds::Nothing),
    ("app/agents.json", Holds::Text("text")),
    ("profiles/<profile>/profile.json", Holds::Profile),
    ("profiles/<profile>/profile.lock", Holds::Nothing),
    ("profiles/<profile>/daemon.lock", Holds::Nothing),
    ("profiles/<profile>/sessions.json", Holds::Object),
    (
        "profiles/<profile>/journal.jsonl",
        Holds::Lines("session_id"),
    ),
    (
        "profiles/<profile>/offloads/zack-result-<id>-<id>.json",
        Holds::Anything,
    ),
    ("profiles/<profile>/asks/<id>.json", Holds::Object),
    ("profiles/<profile>/asks/<id>.read", Holds::Object),
    ("profiles/<profile>/asks/<id>.done", Holds::Nothing),
    ("profiles/<profile>/wakes/<id>.json", Holds::Object),
    (
        "profiles/<profile>/connections/<id>/daemon.lock",
        Holds::Nothing,
    ),
    (
        "profiles/<profile>/connections/<id>/sessions.json",
        Holds::Object,
    ),
    (
        "profiles/<profile>/connections/<id>/journal.jsonl",
        Holds::Lines("session_id"),
    ),
];
/// Whether a path has the form of one in `OWN`.
fn fits(form: &str, path: &str) -> bool {
    let Some((head, rest)) = form.split_once('<') else {
        return form == path;
    };
    let (Some(path), Some((kind, rest))) = (path.strip_prefix(head), rest.split_once('>')) else {
        return false;
    };
    let is = |part: &str| match kind {
        "profile" => valid_profile_id(part),
        _ => part.parse::<Id>().is_ok(),
    };
    let ends = path.char_indices().map(|(at, _)| at).chain([path.len()]);
    ends.into_iter()
        .any(|end| is(&path[..end]) && fits(rest, &path[end..]))
}
impl Holds {
    fn is(self, home: &Dir, bytes: &[u8]) -> bool {
        let text = |bytes: &[u8], field: &str| {
            serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v[field].is_string())
        };
        match self {
            Self::Nothing => bytes.is_empty(),
            Self::Profile => serde_json::from_slice::<Profile>(bytes).is_ok(),
            Self::ProfileId => std::str::from_utf8(bytes).is_ok_and(|id| {
                let profiles = home.child("profiles").and_then(|all| all.child(id));
                valid_profile_id(id) && profiles.is_ok()
            }),
            Self::Object => serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v.is_object()),
            Self::Text(field) => text(bytes, field),
            // Whoever is stopped cuts the last line.
            Self::Lines(field) => {
                let mut lines = bytes.split_inclusive(|b| *b == b'\n');
                lines.all(|line| match line.ends_with(b"\n") {
                    true => text(line, field),
                    false => line.starts_with(b"{\""),
                })
            }
            Self::Anything => true,
            Self::Socket | Self::Stays => false,
        }
    }
}
/// Empties Zack's private folder of what Zack wrote there. `false`: something of it is left.
pub fn sweep(home: &Dir) -> Result<bool> {
    fn below(home: &Dir, dir: &Dir, above: &str) -> Result<bool> {
        let mut all = true;
        let mut names = dir.names()?;
        // Files first. `default-profile` counts as long as its profile is there.
        names.sort_by_key(|name| dir.entry(name).is_ok_and(|meta| meta.is_dir()));
        for name in names {
            let (Some(name), Ok(meta)) = (name.to_str(), dir.entry(&name)) else {
                continue;
            };
            let at = dir.path().join(name);
            let path = format!("{above}{name}");
            let gone = if meta.is_dir() {
                let ours = |form: &str| {
                    let mut ends = form.match_indices('/');
                    ends.any(|(end, _)| fits(&form[..end], &path))
                };
                if !OWN.iter().any(|(form, _)| ours(form)) {
                    continue;
                }
                all &= below(home, &dir.child(name)?, &format!("{path}/"))?;
                take(&at, Ours::Empty)
            } else if let Some((_, holds)) = OWN.iter().find(|(form, _)| fits(form, &path)) {
                match holds {
                    Holds::Socket => take(&at, Ours::Socket),
                    _ => take(&at, Ours::File(&|bytes| holds.is(home, bytes))),
                }
            } else {
                // Half of a file that `Dir::replace` did not finish. Nobody else picks such a name.
                let cut = name.strip_prefix('.').and_then(|n| n.strip_suffix(".tmp"));
                let cut = cut.and_then(|n| n.rsplit_once('.'));
                let cut = cut.is_some_and(|(name, id)| {
                    let path = format!("{above}{name}");
                    id.parse::<Id>().is_ok() && OWN.iter().any(|(form, _)| fits(form, &path))
                });
                take(&at, Ours::File(&|_| cut))
            };
            if let Err(e) = gone {
                all = false;
                commands::print_line(&format!("{} is still there: {e}", at.display()))?;
            }
        }
        Ok(all)
    }
    below(home, home, "")
}
/// Sets the listener up, unless somebody else has a file in its place.
async fn start_listener(store: &Store, id: &str, options: &Options) -> Result<(), String> {
    let (exe, homes) = (&options.exe, &options.homes);
    let _lock = store.lock_clients().await.map_err(|e| e.to_string())?;
    let placed = place_listener(store, id, exe, homes).map_err(|e| e.to_string())?;
    daemon::ensure_running(store, id, exe, homes, placed.1).await
}
/// `zack daemon --install-service`
pub async fn install_listener(
    store: &Store,
    id: &str,
    exe: &Path,
    homes: &Homes,
) -> Result<PathBuf> {
    let _lock = store.lock_clients().await?;
    let (file, changed) = place_listener(store, id, exe, homes)?;
    service::start(store, id, homes, changed, false).await?;
    Ok(file)
}
/// Returns the file and whether it is new.
fn place_listener(store: &Store, id: &str, exe: &Path, homes: &Homes) -> Result<(PathBuf, bool)> {
    let (file, text) = service::service_file(store, id, exe, homes)?;
    // Somebody else may have put the same there. It is theirs, and it works.
    if std::fs::read(&file).is_ok_and(|old| old == text.as_bytes()) {
        return Ok((file, false));
    }
    match Receipt::of(store)?.place(What::Listener, &file, text.as_bytes(), 0o644)? {
        Outcome::Collision(_) => Err(Error::invalid(format!(
            "The listener is not set up, because {} is not as Zack left it. Remove that file, then run zack connect",
            file.display()
        ))),
        outcome => Ok((file, outcome != Outcome::Unchanged)),
    }
}
/// Stops the listener of a profile. Returns one sentence for each of its files that is still there.
async fn end_listener(
    store: &Store,
    receipt: &Receipt<'_>,
    id: &str,
    homes: &Homes,
) -> Result<Vec<String>> {
    let files = service::service_files(store, id, homes);
    let theirs = files.iter().filter(|f| receipt.state(f) == State::Theirs);
    let theirs = theirs.map(|file| {
        format!(
            "The listener is still set up in {}, because that file is not as Zack left it. Remove it",
            file.display()
        )
    });
    let mut stays: Vec<String> = theirs.collect();
    if stays.is_empty() {
        let there = files.iter().any(|file| file.exists());
        match service::end_service(store, id, homes) {
            Err(why) => stays.push(format!("The listener is still set up. {why}")),
            Ok(()) => {
                let say = &mut |_, text| stays.push(text);
                files
                    .iter()
                    .try_for_each(|file| receipt.take_one(file, "listener", say))?;
                if there {
                    service::forget_services(homes);
                }
            }
        }
    }
    stays.extend(daemon::stop(store, id).await.err());
    Ok(stays)
}
async fn revoke(profile: &Profile) -> Result<()> {
    let http = http_client(&profile.origin)?;
    let key = ProofKey::from_b64(&profile.proof_private_key_b64)?;
    let Some(token) = profile.last_token() else {
        return Ok(());
    };
    let pairs = [("client_id", CLIENT_ID), ("token", token)];
    match post_oauth::<Value>(&http, &profile.origin, "/oauth/revoke", &pairs, &key, token).await? {
        Posted::Ok(_) => Ok(()),
        Posted::Refused(e) => Err(Error::invalid(e.reason())),
    }
}

/// Profiles of this server that hold a sign-in.
fn signed_in(store: &Store, origin: &str) -> Result<Vec<String>> {
    let mut found = vec![];
    for id in store.list()? {
        let profile = store.load(&id)?;
        if profile.origin == origin && profile.signed_in() {
            found.push(id);
        }
    }
    Ok(found)
}
/// A profile that still authenticates. Only a definitive sign-out leads to a new sign-in.
async fn reusable(store: &Store, origin: &str) -> Result<Option<String>> {
    let mut found = signed_in(store, origin)?;
    // The one that the agents use now comes first.
    let current = store.select(None).ok();
    found.sort_by_key(|id| Some(id) != current.as_ref());
    for id in found {
        let client = Client::open(store.clone(), &id)?;
        match client.call_op("prime", &json!({}), None).await {
            Ok(_) => return Ok(Some(id)),
            Err(Error::Reconnect(_)) => {}
            Err(e) if e.api_code() == Some(ErrorCode::Unauthenticated) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}
async fn directory(client: &Client, actor: Id) -> Option<Value> {
    let input = json!({"actor":actor});
    let reply = client.call_op("directory", &input, None).await.ok()?;
    reply.data()["items"].get(0).cloned()
}
async fn actor_name(client: &Client) -> String {
    let actor = client.profile().actor_id;
    let found = directory(client, actor).await;
    found
        .and_then(|a| Some(a["name"].as_str()?.to_owned()))
        .unwrap_or_else(|| actor.to_string())
}
fn device_label() -> String {
    let name = os::computer().unwrap_or_default();
    match name.trim() {
        "" => "zack".into(),
        name => name.chars().take(80).collect(),
    }
}

/// The link, if it is `/connect/<code>` on the pinned origin and nothing more. Parsing also
/// escapes control characters that could repaint the terminal.
fn sign_in_link(text: &str, origin: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(text).ok()?;
    let mut path = url.path_segments()?;
    let route = path.next() == Some("connect")
        && path.next().is_some_and(|code| !code.is_empty())
        && path.next().is_none();
    let plain = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none();
    (route && plain && url.origin().ascii_serialization() == origin).then_some(url)
}
/// One sign-in request on its way to approval.
struct Request {
    client: &'static str,
    label: String,
    key: ProofKey,
    verifier: Zeroizing<String>,
    device: Device,
    deadline: Instant,
}
fn reconnect(origin: &str, why: &str) -> Error {
    Error::invalid(format!("{why} Run:\nzack connect --url {origin}"))
}
async fn ask(
    origin: &str,
    client: &'static str,
    label: String,
    with: Option<&str>,
    back: Option<&Back>,
    second: Duration,
) -> Result<Request> {
    let key = ProofKey::generate();
    let public = key.public_b64();
    let (verifier, challenge) = pkce();
    let host = device_label();
    let mut pairs = vec![
        ("client_id", client),
        ("label", &*label),
        ("host", &*host),
        ("proof_public_key", &*public),
        ("code_challenge", &*challenge),
        ("code_challenge_method", "S256"),
    ];
    pairs.extend(with.map(|code| ("with", code)));
    pairs.extend(back.iter().flat_map(|back| back.fields()));
    let http = http_client(origin)?;
    let device: Device =
        match post_oauth(&http, origin, "/oauth/device/code", &pairs, &key, "").await? {
            Posted::Ok(device) => device,
            Posted::Refused(e) => {
                let why = format!("Sign-in was refused: {}.", e.reason());
                return Err(reconnect(origin, &why));
            }
        };
    Ok(Request {
        client,
        key,
        verifier,
        deadline: Instant::now() + second * device.expires_in,
        device,
        label,
    })
}
/// The sign-in for the code that the browser brought from the page of this request.
async fn redeem(origin: &str, request: &Request, code: &str) -> Result<TokenReply> {
    let pairs = [
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", request.client),
        ("device_code", &request.device.device_code),
        ("code_verifier", &request.verifier),
        ("code", code),
    ];
    let http = http_client(origin)?;
    match post_oauth(&http, origin, "/oauth/token", &pairs, &request.key, "").await? {
        Posted::Ok(token) => Ok(token),
        Posted::Refused(e) => {
            let why = format!("Sign-in failed: {}.", e.reason());
            Err(reconnect(origin, &why))
        }
    }
}
/// Waits until a person decided on this request.
/// `wait` is the time until the first question. A person needs some to decide.
async fn decided(
    origin: &str,
    request: &Request,
    mut wait: Duration,
    second: Duration,
) -> Result<TokenReply> {
    let device = &request.device;
    let mut interval = second * device.interval.max(1);
    let mut failures = 0;
    let pairs = [
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", request.client),
        ("device_code", &device.device_code),
        ("code_verifier", &request.verifier),
    ];
    let http = http_client(origin)?;
    loop {
        if Instant::now() + wait >= request.deadline {
            return Err(reconnect(origin, "The code expired."));
        }
        tokio::time::sleep(wait).await;
        match post_oauth(&http, origin, "/oauth/token", &pairs, &request.key, "").await {
            Ok(Posted::Ok(token)) => return Ok(token),
            Ok(Posted::Refused(e)) => {
                failures = 0;
                let why = match &*e.code {
                    "authorization_pending" => "",
                    "slow_down" | "rate_limited" => {
                        interval += second * 5;
                        ""
                    }
                    "access_denied" => "Sign-in was declined.",
                    "expired_token" | "expired" => "The code expired.",
                    _ => &format!("Sign-in failed: {}.", e.reason()),
                };
                if !why.is_empty() {
                    return Err(reconnect(origin, why));
                }
                wait = interval.max(e.retry_after.unwrap_or_default());
            }
            Err(Error::Network(_)) => {
                failures += 1;
                wait = interval + backoff(failures);
            }
            Err(e) => return Err(e),
        }
    }
}
async fn sign_in(store: &Store, origin: &str, options: &Options) -> Result<String> {
    let label = options.label.clone().unwrap_or_else(device_label);
    // The app asks for its own sign-in and waits for the browser itself.
    let back = (!options.json).then(Back::open).flatten();
    let way = back.as_ref();
    let agents = ask(origin, CLIENT_ID, label, None, way, options.second).await?;
    // One approval can serve the app too, so a person with the app signs in once.
    let app = if wants_app(store, options) {
        let label = format!(
            "Zack for {}",
            if cfg!(target_os = "macos") {
                "Mac"
            } else {
                "Linux"
            }
        );
        let with = Some(&*agents.device.device_code);
        let app = ask(origin, APP_CLIENT, label, with, way, options.second).await;
        app.ok().filter(|app| app.device.linked)
    } else {
        None
    };
    let shown = app.as_ref().unwrap_or(&agents);
    let device = &shown.device;
    let link = sign_in_link(&device.verification_uri_complete, origin).ok_or_else(|| {
        reconnect(
            origin,
            "The server sent a sign-in link that is not its own.",
        )
    })?;
    let code = device.user_code.chars().filter(|c| !c.is_control());
    let code: String = code.collect();
    let mut hint = None;
    commands::print_line(&if options.json {
        // The parent process asks for its own sign-in with this code, and shows that one.
        json!({"event":"waiting","origin":origin,"link":link.as_str(),"code":code,
            "device_code":agents.device.device_code})
        .to_string()
    } else if std::io::stdout().is_terminal() && !options.homes.isolated && open_browser(&link) {
        let typed = format!(
            "If your browser shows nothing, open this page on any device:\n  {origin}/connect\nIt asks for this code: {code}"
        );
        let start =
            "Your browser shows the sign-in page. Approve there. This continues on its own.";
        if back.is_some() {
            hint = Some(typed);
            start.into()
        } else {
            format!("{start}\n{typed}")
        }
    } else {
        format!("Open {link}\nCode {code}\nWaiting for approval. This continues on its own.")
    })?;
    let first = options.second * agents.device.interval.max(1);
    let (agents_token, app_token) = loopback::wait(
        back,
        decided(origin, &agents, first, options.second),
        async |code| redeem(origin, shown, &code).await,
        link.as_str(),
        app.is_none(),
        hint,
        options.second,
    )
    .await?;
    // Without the app the browser brought the sign-in of the agents.
    let (token, app_token) = match (agents_token, app_token) {
        (Some(token), app) => (token, app),
        (None, Some(token)) => (token, None),
        (None, None) => return Err(reconnect(origin, "Sign-in failed.")),
    };
    let id = keep(store, origin, &agents, token).await?;
    if let Some(app) = app {
        // Decided in the same moment, so this answers at once. Without it the app asks itself.
        let kept = async {
            let token = match app_token {
                Some(token) => token,
                None => decided(origin, &app, Duration::ZERO, options.second).await?,
            };
            let profile = profile(origin, &app, token, new_profile_id(origin))?;
            let bytes = Zeroizing::new(json!(profile).to_string().into_bytes());
            let dir = store.home().private_child(APP_DIR)?;
            own::write(&dir, "profile.json", &bytes)
        };
        if let Err(e) = kept.await {
            commands::print_line(&format!("The app will ask you to sign in. {e}"))?;
        }
    }
    Ok(id)
}
/// The app is next to this binary, a person is at this screen, and it has no sign-in yet.
fn wants_app(store: &Store, options: &Options) -> bool {
    // On a Mac the command is a link into the app.
    let real = os::canonicalize(&options.exe).ok();
    let beside = [Some(&options.exe), real.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|exe| exe.parent())
        .any(|bin| {
            let app = format!("zack-app{}", std::env::consts::EXE_SUFFIX);
            [app.as_str(), "../../MacOS/zack-app"]
                .iter()
                .any(|app| bin.join(app).is_file())
        });
    let signed_in = || {
        let dir = store.home().child(APP_DIR).ok()?;
        let bytes = dir.read_private("profile.json").ok()?;
        Some(serde_json::from_slice::<Profile>(&bytes).ok()?.signed_in())
    };
    beside
        && !options.json
        && !options.homes.isolated
        && browser().is_some()
        && (options.mode == Mode::Switch || signed_in() != Some(true))
}
fn open_browser(link: &reqwest::Url) -> bool {
    browser().is_some_and(|opener| {
        std::process::Command::new(opener)
            .arg(link.as_str())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    })
}
fn profile(
    origin: &str,
    request: &Request,
    mut token: TokenReply,
    profile_id: String,
) -> Result<Profile> {
    let (Some(workspace_id), Some(actor_id), Some(connection_id)) =
        (token.workspace_id, token.actor_id, token.connection_id)
    else {
        let why = "The server did not name the signed-in connection.";
        return Err(reconnect(origin, why));
    };
    Ok(Profile {
        profile_id,
        origin: origin.into(),
        label: request.label.clone(),
        workspace_id,
        actor_id,
        connection_id,
        access_token: std::mem::take(&mut token.access_token),
        refresh_token: std::mem::take(&mut token.refresh_token),
        token_expires_at: crate::now() + chrono::Duration::seconds(token.expires_in),
        proof_private_key_b64: request.key.private_b64(),
        proof_public_key_b64: request.key.public_b64(),
        replica_seq: Seq::ZERO,
        briefing_seq: Seq::ZERO,
        signal_seq: Seq::ZERO,
        refresh_unknown_since: None,
    })
}
/// Saves the agents' sign-in under the profile id this actor had before, if any.
async fn keep(store: &Store, origin: &str, request: &Request, token: TokenReply) -> Result<String> {
    let mut new = profile(origin, request, token, String::new())?;
    let known = previous(store, origin, new.workspace_id, new.actor_id)?;
    new.profile_id = known
        .as_ref()
        .map_or_else(|| new_profile_id(origin), |p| p.profile_id.clone());
    let lock: ProfileLock = store.lock(&new.profile_id).await?;
    // Read again under the lock, because a running listener may just have moved a cursor.
    let known = known.and_then(|_| lock.load().ok());
    let same = known
        .as_ref()
        .is_some_and(|p| p.connection_id == new.connection_id);
    if !same {
        // Results fetched through the previous connection end with it.
        crate::mcp_stdio::purge_offloads(lock.dir(), Duration::ZERO);
    }
    if let Some(known) = known {
        new.replica_seq = known.replica_seq;
        new.briefing_seq = known.briefing_seq;
        // Signals are acknowledged per connection, so a new one starts from the beginning.
        if same {
            new.signal_seq = known.signal_seq;
        }
    }
    lock.save(&new)?;
    Ok(new.profile_id.clone())
}
/// Signing in again keeps the profile id, so client entries and the briefing cursor stay valid.
fn previous(store: &Store, origin: &str, workspace: Id, actor: Id) -> Result<Option<Profile>> {
    for id in store.list()? {
        let p = store.load(&id)?;
        if p.origin == origin && p.workspace_id == workspace && p.actor_id == actor {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// Starts the installed command the way a client does and checks both handshake replies.
async fn verify(launch: &Launch, store: &Store, code: bool) -> Result<()> {
    let expected = if code {
        zack_proto::MCP_CODE_TOOLS_LIST_JSON
    } else {
        zack_proto::MCP_GROUPED_TOOLS_LIST_JSON
    };
    let mut command = tokio::process::Command::new(&launch.command);
    command
        .args(&launch.args)
        .env("ZACK_HOME", store.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = fork::patiently(|| command.spawn()).at(&launch.command)?;
    let failed = || Error::invalid(format!("Unexpected reply from {}.", launch.command));
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(failed());
    };
    let exchange = async {
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":crate::mcp_stdio::VERSIONS[0],"capabilities":{},
            "clientInfo":{"name":crate::mcp_stdio::CHECK,"version":env!("CARGO_PKG_VERSION")}}});
        let ready = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
        let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
        stdin
            .write_all(format!("{init}\n{ready}\n{list}\n").as_bytes())
            .await
            .at("stdin")?;
        let mut lines = BufReader::new(stdout).lines();
        let first = lines.next_line().await.at("stdout")?.unwrap_or_default();
        let hello: Value = serde_json::from_str(&first).unwrap_or_default();
        let second = lines.next_line().await.at("stdout")?.unwrap_or_default();
        let named = hello["result"]["serverInfo"]["name"] == "zack";
        if named && second.contains(expected) {
            Ok(())
        } else {
            Err(failed())
        }
    };
    tokio::time::timeout(Duration::from_secs(10), exchange)
        .await
        .map_err(|_| failed())?
}
