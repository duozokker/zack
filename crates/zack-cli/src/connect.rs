//! One command from nothing to a signed-in profile with every local agent client set up. It also
//! repairs that state, and takes it back.
use crate::{
    adapters::{self, Homes, Launch, Outcome, Report, Started, Wish},
    agent,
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
    road::{self, Fresh, join::Joined, trust::Own},
    runner,
    setup::take_line,
    t3,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::IsTerminal,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::Instant,
};
use zack_proto::{
    ErrorCode, Id, Seq, card, fork,
    loopback::browser,
    offer::{self, Chosen, Offers},
};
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
    pub daemon: bool,
    pub label: Option<String>,
    /// Whether the threads of T3 Code get Zack. Default: as the person said it last, else yes.
    pub t3: Option<bool>,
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
async fn set_up(store: &Store, mut options: Options) -> Result<()> {
    let found = options.homes.clone();
    recall(store, &mut options)?.ok();
    let origin = normalize_origin(&match &options.url {
        Some(url) => url.clone(),
        None => match store.select(None) {
            Ok(id) => store.load_for_setup(&id)?.origin.clone(),
            Err(_) => home_server(store).ok_or_else(|| {
                Error::invalid(
                    "Which Zack server? Name its address: zack connect --url https://zack.example.com",
                )
            })?,
        },
    })?;
    let json = options.json;
    let say = |event: Value, text: String| {
        commands::print_line(&if json { event.to_string() } else { text })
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
    let line = road::Line::from_env()?.filter(|_| options.mode == Mode::Connect);
    // The same choices as in the app, which words them itself.
    let unreachable = |e| match e {
        Error::Network(why) if !options.json => Error::Network(format!(
            "{why} Try again:\nzack connect --url {origin}\nOr use another server:\nzack connect --url https://zack.example.com"
        )),
        e => e,
    };
    let mut offline = None;
    let known = match reusable(store, &origin, options.mode).await {
        // The files on this machine can be repaired without the server.
        Err(Error::Network(why)) if options.mode == Mode::Repair => {
            offline = Some(why);
            signed_in(store, &origin)?.into_iter().next()
        }
        known => known.map_err(unreachable)?,
    };
    if known.is_none() && options.mode != Mode::Repair {
        // A computer line works only once. Check the store before spending it.
        zack_credentials::check(store.file_store).map_err(Error::invalid)?;
    }
    let mut switched = None;
    let mut chosen = None;
    let known = match known {
        Some(old) if options.json && options.mode == Mode::Connect => {
            let (id, before) = same_person(store, &origin, &options, old, &mut chosen).await?;
            switched = before;
            Some(id)
        }
        known => known,
    };
    if let Some(id) = &known
        && options.mode == Mode::Connect
    {
        let lock = store.lock(id).await?;
        let profile = lock.load()?;
        match profile.credential_store {
            None => lock.save_existing(&profile)?,
            Some(zack_credentials::Storage::Keyring(_)) if store.file_store => {
                let text = zack_i18n::t!("credentials.stays");
                say(json!({"event":"cleaned","text":text}), text.into())?;
            }
            _ => {}
        }
    }
    let here = known.as_deref().is_some_and(|id| road::is_in(store, id));
    if here && line.is_some() {
        let text = "This computer is one of yours already, so the line was not used.";
        say(json!({"event":"cleaned","text":text}), text.into())?;
    }
    let line = line.filter(|_| !here);
    let mut joined = None;
    let id = match known {
        // The person pasted a line that another computer of theirs made.
        known if let Some(line) = &line => {
            let (id, done) = join(store, &origin, line, known, &options).await?;
            joined = Some(done);
            id
        }
        Some(id) => id,
        None if options.mode == Mode::Repair => return Err(Error::Reconnect(origin)),
        None => sign_in(store, &origin, &options, &mut chosen)
            .await
            .map_err(unreachable)?,
    };
    let ticks = chosen.map(|answer| answer.ticks(&options.homes));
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

    let launch = Launch::new(&options.exe, &id)?;
    let (lines, runner, started, left_out, theirs, said) = {
        let _lock = store.lock_clients().await?;
        let receipt = Receipt::of(store)?;
        let theirs = receipt.clear()?;
        // Another one can have come and gone while this one asked. What the person said there holds,
        // except for what they said here.
        options.homes = found;
        let mut said = recall(store, &mut options)?;
        if let Some(ticks) = &ticks {
            ticks.apply(&mut options.homes);
        }
        if let Ok(said) = &mut said {
            said.keep(&options.homes);
            said.save(store)?;
        }
        let left_out = adapters::leave_out(&options.homes, &receipt);
        let reports = adapters::install_clients(&options.homes, &receipt, &launch);
        let cleaned = legacy::clean(&options.homes, &receipt);
        let skills = adapters::install_skills(&options.homes, &receipt);
        let runner = legacy::retire(&options.homes, store.home());
        let started = adapters::started(&options.homes, &receipt, &launch);
        let lines = summary(&reports, &cleaned, &skills);
        (lines, runner, started, left_out, theirs, said)
    };
    let width = lines.iter().map(|l| l.name.len()).max().unwrap_or(0);
    for line in &lines {
        let Line { name, ok, text, .. } = line;
        // The app shows this in a line of a few words. What was cleaned up stands in the terminal.
        let brief = text.replacen(&line.removed, "", 1);
        say(
            json!({"event":"client","name":name,"ok":ok,"text":brief}),
            format!("  {name:width$}  {text}"),
        )?;
    }
    if lines.is_empty() {
        say(
            json!({"event":"no_clients"}),
            "No agent found on this computer. Install one, then run zack connect again.".into(),
        )?;
    }
    let mut problems = theirs;
    problems.extend(said.err());
    // An agent that is new here gets the skills too, and after an update all get the newer ones.
    let lestack = crate::lestack::follow(store, &options.homes).await;
    problems.extend(lestack.err().map(|e| e.to_string()));
    match runner {
        None => {}
        Some(Ok(text)) => say(json!({"event":"cleaned","text":text}), text)?,
        Some(Err(why)) => problems.push(why),
    }
    for gone in left_out {
        match gone.stays {
            true => problems.push(gone.text),
            false => say(json!({"event":"cleaned","text":gone.text}), gone.text)?,
        }
    }
    let (works, fails) = check(&launch, store, started).await;
    if let Some(text) = works {
        say(json!({"event":"works","text":text}), format!("\n{text}"))?;
    }
    problems.extend(fails);
    if options.daemon {
        problems.extend(start_listener(store, &id, &options).await.err());
    }
    let ssh = road::ssh::set_up(store, &options.homes, &options.exe).await;
    problems.extend(ssh.err().map(|e| e.to_string()));
    problems
        .extend(offline.map(|why| format!("{why} Everything here is ready for when it is back.")));
    for text in problems {
        say(json!({"event":"problem","text":text}), text.clone())?;
    }
    if options.json {
        return commands::print_line(&json!({"event":"done"}).to_string());
    }
    let homes = &options.homes;
    if homes.t3_wish == Wish::Repair
        && homes.t3.join(t3::STATE).is_dir()
        && lines.iter().all(|line| line.name != t3::NAME)
    {
        commands::print_line(&format!(
            "\n{} is here too. For Zack in every thread there: zack connect --t3",
            t3::NAME
        ))?;
    }
    if let Some((name, first, after)) = joined {
        return commands::print_line(&format!(
            "\nThis computer is {name} now. {after}\nGo here from {first} with:\n\n  ssh {name}.zack"
        ));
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

/// What the person said about T3 Code and the accounts in it. It holds until the person says
/// something else.
const T3_FILE: &str = "t3.json";
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    /// Whether every thread gets Zack. `None`: nobody has said it.
    t3: Option<bool>,
    /// The files of the accounts that Zack stays out of, behind all links.
    left_out: BTreeSet<PathBuf>,
}
impl Said {
    fn bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|_| Error::invalid("The path is not valid UTF-8."))
    }
    /// Only what this program writes, byte for byte. Everything else is somebody's own file.
    fn read(bytes: &[u8]) -> Option<Self> {
        let said: Self = serde_json::from_slice(bytes).ok()?;
        (said.bytes().ok()? == bytes).then_some(said)
    }
    fn of(store: &Store) -> Result<Self> {
        let home = store.home();
        let at = home.path().join(T3_FILE);
        let bytes = match home.read_private(T3_FILE) {
            Err(e) if e.is_not_found() => return Ok(Self::default()),
            bytes => bytes?,
        };
        Self::read(&bytes).ok_or_else(|| {
            Error::invalid(format!(
                "{} is not from Zack, so it stays as it is. Zack keeps under this name what you say about {}. Give your file another name, then run this again.",
                at.display(),
                t3::NAME
            ))
        })
    }
    fn lay_over(&self, options: &mut Options) {
        options.homes.t3_wish = match options.t3.or(self.t3) {
            None => Wish::Repair,
            Some(true) => Wish::SetUp,
            Some(false) => Wish::LeaveOut,
        };
        options.homes.leave_out(&self.left_out);
    }
    fn keep(&mut self, homes: &Homes) {
        self.t3 = match homes.t3_wish {
            Wish::Repair => None,
            wish => Some(wish == Wish::SetUp),
        };
        for place in &homes.accounts {
            match place.wish {
                Wish::Repair => {}
                Wish::SetUp => drop(self.left_out.remove(&place.real())),
                Wish::LeaveOut => drop(self.left_out.insert(place.real())),
            }
        }
    }
    fn save(&self, store: &Store) -> Result<()> {
        match *self == Self::of(store)? {
            true => Ok(()),
            false => own::write(store.home(), T3_FILE, &self.bytes()?),
        }
    }
}
/// Reads what the person said and lays it over the homes of this run. The inner error is for them.
fn recall(store: &Store, options: &mut Options) -> Result<std::result::Result<Said, String>> {
    match Said::of(store) {
        Ok(said) => {
            said.lay_over(options);
            Ok(Ok(said))
        }
        // It has to be kept, and there is no place for it.
        Err(e) if options.t3.is_some() => Err(e),
        Err(e) => {
            // Nobody knows which of them the person left out.
            options.homes.accounts.clear();
            Ok(Err(e.to_string()))
        }
    }
}
/// What the page asks beside the sign-in. Only names leave this computer.
fn offers(options: &Options) -> Offers {
    let homes = &options.homes;
    let there = homes.t3.join(t3::STATE).is_dir();
    let named = |place: &adapters::Place| {
        let name = format!("{}: {}", place.account.client, place.account.name);
        let name: String = name.chars().take(100).collect();
        match card::deceives(&name) {
            true => card::spelled(&name).chars().take(100).collect(),
            false => name,
        }
    };
    let accounts = homes.accounts.iter().take(offer::MOST);
    let left_out = accounts.clone().enumerate();
    let left_out = left_out.filter(|(_, place)| place.wish == Wish::LeaveOut);
    Offers {
        // Whoever said it with the command is not asked again.
        t3: (there && options.t3.is_none()).then_some(homes.t3_wish != Wish::LeaveOut),
        left_out: left_out.map(|(n, _)| n).collect(),
        accounts: accounts.map(named).collect(),
    }
}
/// What the page asked, and what the person ticked there.
struct Answer {
    offers: Offers,
    chosen: Chosen,
}
impl Answer {
    /// `homes`: the ones that the offers were made of.
    fn ticks(&self, homes: &Homes) -> Ticks {
        let asked = homes.accounts.iter().take(self.offers.accounts.len());
        let asked = asked.enumerate();
        let (yes, no) = asked.partition::<Vec<_>, _>(|(n, _)| self.chosen.accounts.contains(n));
        let files = |all: Vec<(usize, &adapters::Place)>| {
            let all = all.into_iter();
            all.map(|(_, place)| place.real()).collect()
        };
        Ticks {
            t3: self.offers.t3.map(|_| self.chosen.t3),
            yes: files(yes),
            no: files(no),
        }
    }
}
/// The same by the files of the accounts, behind all links.
struct Ticks {
    t3: Option<bool>,
    yes: BTreeSet<PathBuf>,
    no: BTreeSet<PathBuf>,
}
impl Ticks {
    fn apply(&self, homes: &mut Homes) {
        match self.t3 {
            None => {}
            Some(true) => homes.t3_wish = Wish::SetUp,
            Some(false) => homes.t3_wish = Wish::LeaveOut,
        }
        homes.leave_out(&self.no);
        for place in &mut homes.accounts {
            if self.yes.contains(&place.real()) {
                place.wish = Wish::SetUp;
            }
        }
    }
}
/// Starts every entry once the way its client does, all beside each other. Returns one line about
/// those that answer, and one about each other.
async fn check(
    launch: &Launch,
    store: &Store,
    started: Vec<Started>,
) -> (Option<String>, Vec<String>) {
    let (mut works, mut fails) = (vec![], vec![]);
    if started.is_empty() {
        // A client can come later.
        if let Err(e) = verify(launch, &BTreeMap::new(), store).await {
            fails.push(format!("The Zack server for agents does not start. {e}"));
        }
    }
    let tries = started.iter().map(|one| {
        let (launch, env, store) = (launch.clone(), one.env.clone(), store.clone());
        tokio::spawn(async move { verify(&launch, &env, &store).await })
    });
    let tries: Vec<_> = tries.collect();
    for (one, tried) in started.iter().zip(tries) {
        let tried = tried
            .await
            .unwrap_or_else(|e| Err(Error::invalid(e.to_string())));
        let (name, path) = (one.name, one.path.display());
        match tried {
            Ok(()) => works.push(name),
            Err(e) => fails.push(format!("Zack does not start in {name} ({path}). {e}")),
        }
    }
    let mut counted: Vec<(&str, usize)> = vec![];
    for name in works {
        match counted.iter_mut().find(|(known, _)| *known == name) {
            Some((_, n)) => *n += 1,
            None => counted.push((name, 1)),
        }
    }
    let named = counted.into_iter().map(|(name, n)| match n {
        1 => name.to_owned(),
        n => format!("{name} ({n} folders)"),
    });
    let named: Vec<String> = named.collect();
    let works =
        (!named.is_empty()).then(|| format!("Tried, and Zack answers in: {}.", named.join(", ")));
    (works, fails)
}
/// Name, the name of the computer that let it in, and whether it is reachable after a restart.
type Named = (String, String, String);

fn after_restart(lasts: Result<bool, String>, keyring: bool) -> (bool, String) {
    match lasts {
        Ok(_) if keyring => (false, zack_i18n::t!("credentials.restart").into()),
        Ok(_) => (true, "It stays reachable after a restart.".into()),
        Err(why) => (
            false,
            format!("After a restart it is reachable once somebody has signed in here. {why}"),
        ),
    }
}

// A fresh sign-in must be readable before the first desktop session after boot.
fn joined_store(store: &Store, lasts: &Result<bool, String>) -> Store {
    let mut joined = store.clone();
    joined.file_store |= lasts.is_ok();
    joined
}

/// Makes this computer one of a person's, and signs it in if it is not.
async fn join(
    store: &Store,
    origin: &str,
    line: &road::Line,
    known: Option<String>,
    options: &Options,
) -> Result<(String, Named)> {
    let label = options.label.clone().unwrap_or_else(device_label);
    let client = known.as_ref().map(|id| Client::open(store.clone(), id));
    let client = client.transpose()?;
    let entered = road::enter(origin, line, label, client.as_ref()).await;
    let (fresh, joined) = entered.map_err(|e| road::not_joined(&e))?;
    let lasts = match options.homes.isolated || !options.daemon {
        true => Err("The listener was not set up here.".into()),
        false => service::linger(true),
    };
    let id = match (known, fresh) {
        (Some(id), _) => id,
        (None, Some(Fresh { label, key, token })) => {
            let joined = joined_store(store, &lasts);
            let saved = keep(&joined, origin, (&label, &key), token).await;
            if saved.is_err() && lasts == Ok(true) {
                let _ = service::linger(false);
            }
            saved?
        }
        (None, None) => return Err(Error::Reconnect(origin.into())),
    };
    let mut own: Own = joined.own.clone();
    own.lingers = lasts == Ok(true);
    own.save(&store.profile_dir(&id)?)?;
    let keyring = client.is_some_and(|c| {
        matches!(
            c.profile().credential_store,
            Some(zack_credentials::Storage::Keyring(_))
        )
    });
    let (reachable, after) = after_restart(lasts, keyring);
    let named = (joined.name.clone(), joined.first.clone(), after);
    let _ = daemon::ask(
        &store.socket(&id),
        &json!({"type":"computers","do":"again"}),
    )
    .await;
    Joined::done(joined, reachable).await;
    Ok((id, named))
}
/// Ends a sign-in that was not kept.
pub async fn end_fresh(origin: &str, fresh: &Fresh) -> Result<()> {
    let token = &fresh.token.refresh_token;
    let pairs = [("client_id", CLIENT_ID), ("token", token)];
    let http = http_client(origin)?;
    let ended = post_oauth::<Value>(&http, origin, "/oauth/revoke", &pairs, &fresh.key, token);
    ended.await.map(drop)
}
/// Has the service manager start the listener in the way that a computer with visitors needs.
pub async fn refresh_listener(store: &Store, id: &str, exe: &Path, homes: &Homes) -> Result<()> {
    if homes.isolated {
        return Ok(());
    }
    let changed = {
        let _lock = store.lock_clients().await?;
        place_listener(store, id, exe, homes)?.1
    };
    match changed {
        true => daemon::ensure_running(store, id, exe, homes, true)
            .await
            .map_err(Error::Invalid),
        false => Ok(()),
    }
}

/// For whom the agents of this computer acted until now.
struct Before {
    person: Option<String>,
    /// What is still there of the earlier sign-in.
    problems: Vec<String>,
}
/// What the app says once somebody approved: who that is, and what they ticked.
#[derive(Deserialize)]
struct Told {
    person: Id,
    #[serde(default)]
    chosen: Option<Chosen>,
}
/// The app signs a person in while the agents here already have a sign-in. It says who that is on
/// stdin. For the same person nothing changes. For another one the approval that the app just got
/// covers the agents too: they get a new sign-in, and the old one ends.
async fn same_person(
    store: &Store,
    origin: &str,
    options: &Options,
    old: String,
    chosen: &mut Option<Answer>,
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
    let offers = offers(options);
    let request = match ask(
        origin,
        CLIENT_ID,
        label,
        None,
        None,
        Some(&offers),
        options.second,
    )
    .await
    {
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
        serde_json::from_str::<Told>(&line).ok()
    });
    let answer = |chosen| Answer { offers, chosen };
    match told.await.ok().flatten() {
        None => return Ok((old, None)),
        Some(told) if Some(told.person) == person => {
            *chosen = told.chosen.map(answer);
            return Ok((old, None));
        }
        Some(_) => {}
    }
    let mut token = decided(origin, &request, Duration::ZERO, options.second).await?;
    *chosen = token.chosen.take().map(answer);
    let id = keep(store, origin, (&request.label, &request.key), token).await?;
    if id == old {
        return Ok((id, None));
    }
    let mut problems = {
        let _lock = store.lock_clients().await?;
        end_listener(store, &Receipt::of(store)?, &old, &options.homes).await?
    };
    problems.extend(unfinished(store, Some(&old)).await);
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
    /// The part of `text` that says what was cleaned up.
    removed: String,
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
        .map(Report::client)
        .chain(cleaned.iter().map(|c| c.name))
    {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
        .into_iter()
        .map(|name| {
            let mine = || reports.iter().filter(|r| r.client() == name);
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
            let old: Vec<String> = mine()
                .filter(|r| r.ok())
                .filter_map(|r| {
                    Some(format!(
                        "{} in {} holds tool names that no longer exist. Zack has two tools now: zack_read, which only reads, and zack_write. Name there what you allow, then restart {name}",
                        r.old_names?,
                        r.path.display()
                    ))
                })
                .collect();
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
            let removed = match removed {
                0 => String::new(),
                1 => "1 old entry removed".into(),
                n => format!("{n} old entries removed"),
            };
            let removed = match parts.is_empty() || removed.is_empty() {
                true => removed,
                false => format!(", {removed}"),
            };
            let mut text = parts.join(", ") + &removed;
            let off: Vec<_> = mine().filter(|r| r.ok() && r.off).collect();
            let all_off = connected && off.len() == mine().count();
            for r in off {
                text += &format!(
                    ". It is switched off in {}, so nothing starts it there",
                    r.path.display()
                );
            }
            if name == t3::NAME && connected && !all_off {
                text += ", in every thread, whoever starts it. zack connect --no-t3 takes it out";
            }
            let own = skills.iter().filter(|r| r.client() == name && !r.ok());
            let useful = connected && old.is_empty();
            for note in old
                .into_iter()
                .chain(cleaned().flat_map(|c| c.kept.iter().cloned()))
                .chain(own.map(|r| match &r.outcome {
                    Outcome::Failed(why) => format!("The skill was not written: {why}"),
                    _ => format!("{} is your own version, so it stayed", r.path.display()),
                }))
            {
                text += &format!(". {note}");
            }
            Line {
                name,
                ok: ok && (useful || !connected),
                text,
                removed,
                // T3 Code reads its file at once, and the next thread has it.
                new: useful && changed && !all_off && name != t3::NAME,
                connected: useful && !all_off,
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
    let swept = !left.listener && sweep_except(store.home(), &left.profiles)?;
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
    /// A listener or what it started is part of that.
    pub listener: bool,
    /// Keep the references and locks of sign-ins that could not be removed.
    profiles: BTreeSet<String>,
}
/// Everything but Zack's own folder. Callers hold the `lock_clients` lock.
pub async fn leave(store: &Store, homes: &Homes, receipt: &Receipt<'_>) -> Result<Left> {
    for text in receipt.clear()? {
        commands::print_line(&text)?;
    }
    let mut left = Left::default();
    // Before the sign-in ends, or the listener would go on with one that is gone. Also those whose
    // profile is gone already.
    let mut ids = BTreeSet::from_iter(store.list()?);
    let list = receipt.list().files.clone();
    let listed = list.iter().filter(|(_, file)| file.what == What::Listener);
    ids.extend(listed.filter_map(|(path, _)| service::service_id(path)));
    for id in ids {
        if road::forget(store, &id)
            && let Err(why) = service::linger(false)
        {
            commands::print_line(&format!(
                "This system still starts your services without a sign-in. {why}"
            ))?;
        }
        for text in end_listener(store, receipt, &id, homes).await? {
            left.stays = true;
            left.listener = true;
            commands::print_line(&text)?;
        }
    }
    if let Some(text) = unfinished(store, None).await {
        left.stays = true;
        left.listener = true;
        commands::print_line(&text)?;
    }
    let mut profiles = store.list()?;
    if let Ok(app) = store.home().child(APP_DIR)
        && app.entry("profile.json").is_ok()
    {
        profiles.push(APP_DIR.into());
    }
    for id in profiles {
        if let Err(e) = leave_profile(store, &id, left.listener).await {
            eprintln!("{id}: {e}");
            left.stays = true;
            left.profiles.insert(id);
        }
    }
    let lines = receipt.list().lines.clone();
    for (file, line) in lines
        .iter()
        .filter(|(_, line)| line.text.contains(road::ssh::FILE))
    {
        let mut told = vec![];
        take_line(receipt, file, line, &mut |stays, text| {
            told.push((stays, text))
        })?;
        for (stays, text) in told {
            left.stays |= stays;
            commands::print_line(&text)?;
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
    if store.home().entry(agent::DIR).is_ok() {
        let place = store.root().join(agent::DIR);
        commands::print_line(&format!(
            "The agent of `zack agent`, its sign-in and its talks stay in {}. Delete that folder when you want.",
            place.display()
        ))?;
    }
    if left.profiles.is_empty() {
        commands::print_line("This computer is signed out of Zack.")?;
    }
    Ok(left)
}

async fn leave_profile(store: &Store, id: &str, listener: bool) -> Result<()> {
    let (lock, profile) = if id == APP_DIR {
        let lock = store.app_lock().await?;
        let profile = lock.load_app();
        (lock, profile)
    } else {
        let lock = store.lock(id).await?;
        let profile = lock.load_for_setup();
        (lock, profile)
    };
    // Like sweep, leave files that are not Zack profiles alone.
    if profile.is_err() && !crate::profile::is_profile(&lock.dir().read_private("profile.json")?) {
        return Ok(());
    }
    let profile = profile?;
    if let Err(e) = revoke(&profile).await {
        let message = format!(
            "{} still lists this computer. Sign it out there, on the start page in the browser. {e}",
            profile.origin
        );
        if listener {
            return Err(Error::invalid(message));
        }
        commands::print_line(&message)?;
    }
    lock.forget(profile, listener)
}
/// An agent that was started by itself goes with the sign-in. What to say if it does not.
async fn unfinished(store: &Store, profile: Option<&str>) -> Option<String> {
    let e = runner::leave(store, profile).await.err()?;
    Some(format!("An agent may still be at work here: {e}"))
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
    Said,
    /// An object with this text in it.
    Text(&'static str),
    /// Lines of objects with this text in it.
    Lines(&'static str),
    /// Text that begins like this.
    Begins(&'static str),
    Anything,
    Socket,
    /// Goes last, by `Receipt::close`, or not at all.
    Stays,
}
/// Every file of Zack in its private folder. A folder is ours when one of these is below it.
const OWN: [(&str, Holds); 35] = [
    (RECEIPT, Holds::Stays),
    (SERVER_FILE, Holds::Stays),
    ("clients.lock", Holds::Nothing),
    ("runner/runner.lock", Holds::Nothing),
    ("runner/run.json", Holds::Object),
    ("runner/said.jsonl", Holds::Lines("type")),
    (road::ssh::FILE, Holds::Begins(road::ssh::HEAD)),
    ("default-profile", Holds::ProfileId),
    (T3_FILE, Holds::Said),
    ("daemon-<profile>.sock", Holds::Socket),
    ("app/profile.json", Holds::Profile),
    ("app/profile.lock", Holds::Nothing),
    ("app/agents.json", Holds::Text("text")),
    ("profiles/<profile>/profile.json", Holds::Profile),
    ("profiles/<profile>/profile.lock", Holds::Nothing),
    ("profiles/<profile>/daemon.lock", Holds::Nothing),
    ("profiles/<profile>/road.json", Holds::Text("secret")),
    ("profiles/<profile>/road.jsonl", Holds::Lines("with")),
    ("profiles/<profile>/road-here.json", Holds::Object),
    ("profiles/<profile>/sessions.json", Holds::Object),
    ("profiles/<profile>/answers.json", Holds::Object),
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
    ("profiles/<profile>/shares/folders.json", Holds::Object),
    ("profiles/<profile>/shares/folders.lock", Holds::Nothing),
    ("profiles/<profile>/shares/reads.json", Holds::Object),
    ("profiles/<profile>/runner/consent.json", Holds::Object),
    ("profiles/<profile>/runner/stop", Holds::Nothing),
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
            Self::Profile => crate::profile::is_profile(bytes),
            Self::ProfileId => std::str::from_utf8(bytes).is_ok_and(|id| {
                let profiles = home.child("profiles").and_then(|all| all.child(id));
                valid_profile_id(id) && profiles.is_ok()
            }),
            Self::Object => serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v.is_object()),
            Self::Said => Said::read(bytes).is_some(),
            Self::Text(field) => text(bytes, field),
            Self::Begins(start) => bytes.starts_with(start.as_bytes()),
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
    sweep_except(home, &BTreeSet::new())
}
fn sweep_except(home: &Dir, keep: &BTreeSet<String>) -> Result<bool> {
    fn below(home: &Dir, dir: &Dir, above: &str, keep: &BTreeSet<String>) -> Result<bool> {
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
            if ((above == "profiles/" || path == APP_DIR) && keep.contains(name))
                || (path == "default-profile"
                    && !keep.is_empty()
                    && dir.read_private(name).is_ok_and(|bytes| {
                        std::str::from_utf8(&bytes).is_ok_and(|id| keep.contains(id))
                    }))
            {
                continue;
            }
            let gone = if meta.is_dir() {
                let ours = |form: &str| {
                    let mut ends = form.match_indices('/');
                    ends.any(|(end, _)| fits(&form[..end], &path))
                };
                if !OWN.iter().any(|(form, _)| ours(form)) {
                    continue;
                }
                all &= below(home, &dir.child(name)?, &format!("{path}/"), keep)?;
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
            if let (T3_FILE, Ok(false)) = (&*path, &gone) {
                let at = at.display();
                commands::print_line(&format!("{at} is not from Zack, so it stays."))?;
            }
            if let Err(e) = gone {
                all = false;
                commands::print_line(&format!("{} is still there: {e}", at.display()))?;
            }
        }
        Ok(all)
    }
    below(home, home, "", keep)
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
/// What 0.1 set up is ours too, only without a line in the receipt.
fn know_the_listener_of_0_1(
    store: &Store,
    receipt: &Receipt<'_>,
    id: &str,
    homes: &Homes,
) -> Result<()> {
    for file in service::service_files(store, id, homes) {
        let plain = std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file());
        let old = plain.then(|| std::fs::read(&file).ok()).flatten();
        if let Some(old) = old.filter(|old| service::from_0_1(store, id, old)) {
            receipt.expect(What::Listener, &file, &crate::receipt::digest(&old))?;
        }
    }
    Ok(())
}
/// Returns the file and whether it is new.
fn place_listener(store: &Store, id: &str, exe: &Path, homes: &Homes) -> Result<(PathBuf, bool)> {
    let (file, text) = service::service_file(store, id, exe, homes)?;
    // Somebody else may have put the same there. It is theirs, and it works.
    if std::fs::read(&file).is_ok_and(|old| old == text.as_bytes()) {
        return Ok((file, false));
    }
    let receipt = Receipt::of(store)?;
    know_the_listener_of_0_1(store, &receipt, id, homes)?;
    match receipt.place(What::Listener, &file, text.as_bytes(), 0o644)? {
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
    know_the_listener_of_0_1(store, receipt, id, homes)?;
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
    // Removing a local API-token profile must never send the token to OAuth.
    if profile.api_token() {
        return Ok(());
    }
    let Some(token) = profile.last_token() else {
        return Ok(());
    };
    let http = http_client(&profile.origin)?;
    let key = ProofKey::from_b64(&profile.proof_private_key_b64)?;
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
        if !store.at_origin(&id, origin)? {
            continue;
        }
        let profile = store.load_for_setup(&id)?;
        if profile.origin == origin && profile.signed_in() {
            found.push(id);
        }
    }
    Ok(found)
}
/// A profile that still authenticates. Only a definitive sign-out leads to a new sign-in.
async fn reusable(store: &Store, origin: &str, mode: Mode) -> Result<Option<String>> {
    let mut found = signed_in(store, origin)?;
    // Check access before asking for approval, even when replacing the sign-in.
    if mode == Mode::Switch {
        return Ok(None);
    }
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
    zack_proto::place::computer().unwrap_or("zack".into())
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
    offers: Option<&Offers>,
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
    let offers = offers.filter(|offers| !offers.is_empty());
    let offers = offers.map(|offers| json!(offers).to_string());
    pairs.extend(offers.iter().map(|offers| ("offers", &**offers)));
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
/// Until the app that started this command is gone, however it ended. Forever for anybody else.
async fn abandoned() {
    let (tell, told) = tokio::sync::oneshot::channel();
    if std::env::var_os(zack_proto::fork::HELD).is_some() {
        // A thread of its own: the runtime would wait for this read before the command can end.
        std::thread::spawn(move || {
            let read = std::io::stdin().read_line(&mut String::new());
            if matches!(read, Ok(0) | Err(_)) {
                let _ = tell.send(());
            }
        });
    } else {
        drop(tell);
    }
    if told.await.is_err() {
        std::future::pending::<()>().await;
    }
}
async fn sign_in(
    store: &Store,
    origin: &str,
    options: &Options,
    chosen: &mut Option<Answer>,
) -> Result<String> {
    let label = options.label.clone().unwrap_or_else(device_label);
    // The browser comes back only when this command opens it, here. Whoever gets the link from a log
    // or from an agent may sit anywhere, and their browser would look for Zack on their computer.
    // The app asks for its own sign-in and waits for the browser itself.
    let here = !options.json && !options.homes.isolated && std::io::stdout().is_terminal();
    let back = here.then(Back::open).flatten();
    let way = back.as_ref();
    let offers = offers(options);
    let asked = Some(&offers);
    let agents = ask(origin, CLIENT_ID, label, None, way, asked, options.second).await?;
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
        let app = ask(origin, APP_CLIENT, label, with, way, None, options.second).await;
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
    } else if here && open_browser(&link) {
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
        // The request already names the way back to this computer, and nobody here can open a page.
        // This address takes the code on any device.
        let link = match &back {
            Some(_) => format!("{origin}/connect"),
            None => link.to_string(),
        };
        format!("Open {link}\nCode {code}\nWaiting for approval. This continues on its own.")
    })?;
    let first = options.second * agents.device.interval.max(1);
    let approved = loopback::wait(
        back,
        decided(origin, &agents, first, options.second),
        async |code| redeem(origin, shown, &code).await,
        link.as_str(),
        app.is_none(),
        hint,
        options.second,
    );
    let (agents_token, app_token) = tokio::select! {
        approved = approved => approved?,
        () = abandoned() => {
            return Err(Error::invalid("The app that asked for this sign-in has ended."));
        }
    };
    // Without the app the browser brought the sign-in of the agents.
    let (mut token, app_token) = match (agents_token, app_token) {
        (Some(token), app) => (token, app),
        (None, Some(token)) => (token, None),
        (None, None) => return Err(reconnect(origin, "Sign-in failed.")),
    };
    *chosen = token.chosen.take().map(|chosen| Answer { offers, chosen });
    let id = keep(store, origin, (&agents.label, &agents.key), token).await?;
    if let Some(app) = app {
        // Decided in the same moment, so this answers at once. Without it the app asks itself.
        let kept = async {
            let token = match app_token {
                Some(token) => token,
                None => decided(origin, &app, Duration::ZERO, options.second).await?,
            };
            let own = (&*app.label, &app.key);
            let profile = profile(origin, own, token, APP_DIR.into())?;
            let lock = store.app_lock().await?;
            if lock.dir().entry("profile.json").is_ok() {
                // Even an explicit switch must not overwrite an inaccessible sign-in.
                lock.load_app()?;
            }
            lock.save(&profile)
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
        let mut value: Value = serde_json::from_slice(&bytes).ok()?;
        Some(
            zack_credentials::open_for_setup(&mut value).is_err()
                || value["refresh_token"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty()),
        )
    };
    beside
        && !options.json
        && !options.homes.isolated
        && browser().is_some()
        && (options.mode == Mode::Switch || signed_in() != Some(true))
}
pub(crate) fn open_browser(link: &reqwest::Url) -> bool {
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
    (label, key): (&str, &ProofKey),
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
        label: label.into(),
        workspace_id,
        actor_id,
        connection_id,
        access_token: std::mem::take(&mut token.access_token),
        refresh_token: std::mem::take(&mut token.refresh_token),
        token_expires_at: crate::now() + chrono::Duration::seconds(token.expires_in),
        proof_private_key_b64: key.private_b64(),
        proof_public_key_b64: key.public_b64(),
        replica_seq: Seq::ZERO,
        briefing_seq: Seq::ZERO,
        signal_seq: Seq::ZERO,
        credential_store: None,
        refresh_unknown_since: None,
    })
}
/// Saves the agents' sign-in under the profile id this actor had before, if any.
async fn keep(
    store: &Store,
    origin: &str,
    own: (&str, &ProofKey),
    token: TokenReply,
) -> Result<String> {
    let mut new = profile(origin, own, token, String::new())?;
    let known = previous(store, origin, new.workspace_id, new.actor_id)?;
    new.profile_id = known
        .as_ref()
        .map_or_else(|| new_profile_id(origin), |p| p.profile_id.clone());
    let lock: ProfileLock = store.lock(&new.profile_id).await?;
    // Read again under the lock, because a running listener may just have moved a cursor.
    let known = known.map(|_| lock.load_for_setup()).transpose()?;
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
        if !store.at_origin(&id, origin)? {
            continue;
        }
        let p = store.load_for_setup(&id)?;
        // A headless API token has no installation key. Its profile stays separate
        // even when the keyring entry is missing and no token can be read.
        if !p.proof_public_key_b64.is_empty()
            && p.origin == origin
            && p.workspace_id == workspace
            && p.actor_id == actor
        {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// Starts the installed command the way a client does and checks both handshake replies.
async fn verify(launch: &Launch, env: &BTreeMap<String, String>, store: &Store) -> Result<()> {
    let mut command = tokio::process::Command::new(&launch.command);
    command
        .args(&launch.args)
        .env("ZACK_HOME", store.root())
        .envs(env)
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
        if named && second.contains(zack_proto::MCP_TOOLS_LIST_JSON) {
            Ok(())
        } else {
            Err(failed())
        }
    };
    tokio::time::timeout(Duration::from_secs(10), exchange)
        .await
        .map_err(|_| failed())?
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_keyring_sign_in_needs_a_session_after_restart() {
        for changed in [false, true] {
            let (reachable, text) = after_restart(Ok(changed), true);
            assert_eq!(
                text,
                "After a restart it is reachable once somebody has signed in here."
            );
            assert!(!reachable);
            assert_eq!(
                after_restart(Ok(changed), false),
                (true, "It stays reachable after a restart.".into())
            );
        }
    }

    #[test]
    fn fresh_computer_line_uses_a_file_when_the_listener_lasts() {
        let root = std::env::temp_dir().join(format!("zack-join-{}", Id::new_v4()));
        let mut store = Store::open(&root).unwrap();
        store.file_store = false;
        assert!(joined_store(&store, &Ok(false)).file_store);
        assert!(joined_store(&store, &Ok(true)).file_store);
        assert!(!joined_store(&store, &Err("No listener".into())).file_store);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The unit as 0.1.0 wrote it, without a receipt and for a program in another folder.
    fn of_0_1(root: &Path, id: &str, more: &str) -> String {
        let root = root.display();
        format!(
            "[Unit]\nDescription=Zack listener {id}\n\n[Service]\nEnvironment=\"ZACK_HOME={root}\"\nExecStart=\"/old place/50%%/zack\" --profile {id} daemon --foreground\nRestart=on-failure\nRestartSec=5\nRestartPreventExitStatus=77\nNoNewPrivileges=true\nUMask=0077\n{more}\n[Install]\nWantedBy=default.target\n"
        )
    }

    #[test]
    fn the_listener_of_0_1_is_ours_and_a_changed_one_is_not() {
        let dir = std::env::temp_dir().join(format!("zack-unit-{}", Id::new_v4()));
        let root = dir.join(".zack");
        std::fs::create_dir_all(dir.join(".config/systemd/user")).unwrap();
        let private = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(&dir, private).unwrap();
        let store = Store::open(&root).unwrap();
        let homes = Homes::at(&dir);
        let id = "example-0123456789abcdef";
        let exe = Path::new("/new/zack");
        let (file, new) = service::service_file(&store, id, exe, &homes).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();

        // Somebody added a line of their own. It stays, and the sentence says what to do.
        let theirs = of_0_1(store.root(), id, "Nice=5\n");
        std::fs::write(&file, &theirs).unwrap();
        let why = place_listener(&store, id, exe, &homes).unwrap_err();
        assert!(why.to_string().contains("is not as Zack left it"), "{why}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);

        std::fs::write(&file, of_0_1(store.root(), id, "")).unwrap();
        let placed = place_listener(&store, id, exe, &homes).unwrap();
        assert_eq!(placed, (file.clone(), true));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), new);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
