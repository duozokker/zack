//! The part of the listener that knows the other computers of this person. It is at the relay, lets
//! visitors in, ends visits, and goes to the others for `ssh`. docs/ROAD.md has the rules.
use super::{
    flow::{self, Way, Ways},
    here::Here,
    host::Host,
    join::Guest,
    log, net,
    trust::{Known, Own, new_secret, public, sign},
    visit,
};
use crate::{
    client::{Client, backoff},
    dir::Dir,
    error::{Error, Result},
    os,
    proof::random_hex,
    screen::desk::{self, Desk, Word},
    share,
};
use iroh::{
    Endpoint,
    endpoint::{Connection, ConnectionError, RecvStream, SendStream},
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{Notify, Semaphore, mpsc, watch},
    task::JoinSet,
    time::timeout,
};
use zack_proto::{
    Id, Time,
    road::{
        Belongs, CODE, Computer, Computers, Key, LINE_KEY, LINE_MINUTES, Level, Said, Stop,
        free_name, is_name, letters,
    },
};

const ROUTE: &str = "/api/v1/computers";
const SCREEN: &str = "/api/v1/computers/screen";
/// Without news of the server for so long nobody new comes in.
const FRESH: Duration = Duration::from_secs(30);
/// And after this whoever is here has to go.
const STALE: Duration = Duration::from_secs(120);
/// How often it asks while somebody is here.
const OFTEN: Duration = Duration::from_secs(10);
const SELDOM: Duration = Duration::from_secs(300);
const ANSWER: Duration = Duration::from_secs(8);
/// How long a broken connection may take to come back.
const PATIENCE: Duration = STALE;
/// The first words on a stream.
const WORDS: u64 = 1024;
/// How many connections may be open at once.
const MANY: usize = 256;

/// Closes a connection whose visitor may not be here any more, so that it does not try to come back.
const OUT: u32 = 1;

/// The first line of whoever comes.
#[derive(Serialize, Deserialize)]
struct Hello {
    /// Names this visit after a break.
    visit: String,
    /// How much of it the visitor has already. A new visit has nothing.
    got: u64,
    again: bool,
    /// No person is in front of it. Whoever does not say counts as an agent.
    #[serde(default = "yes")]
    agent: bool,
}
fn yes() -> bool {
    true
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Got(u64),
    No(No),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum No {
    /// It lets nobody in.
    Closed,
    /// Its person let this one be visited, and nothing more.
    OneWay,
    /// Nobody there allowed agents.
    Agents,
    Unknown,
    /// It has no news of the server and does not know who may still come in.
    Later,
    /// The visit ended.
    Gone,
}

/// What somebody comes for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    Work,
    /// The screen. The switch and the card there decide on top.
    Screen,
}
struct Visit {
    what: For,
    who: Key,
    agent: bool,
    name: String,
    since: Time,
    end: Arc<Notify>,
}
type Arrival = (u64, SendStream, BufReader<RecvStream>, Connection);
/// A line on somebody's screen.
struct Waiting {
    key: String,
    guest: mpsc::Sender<Guest>,
}
/// What the person at the first computer says to a new one.
pub struct Yes {
    pub yes: bool,
    /// The new one may go to all the others too.
    pub both: bool,
}

pub struct Road {
    client: Arc<Client>,
    dir: Dir,
    host: Arc<dyn Host>,
    own: Mutex<Option<Own>>,
    /// What the server said last, and when.
    list: Mutex<Option<(Instant, Computers)>>,
    asking: tokio::sync::Mutex<()>,
    endpoint: watch::Sender<Option<Endpoint>>,
    look: Notify,
    visits: Mutex<HashMap<u64, Visit>>,
    here: Arc<Here>,
    count: AtomicU64,
    /// Visits that can go on over a new connection, and whose they are.
    again: Mutex<HashMap<String, (Key, mpsc::Sender<Arrival>)>>,
    lines: Mutex<HashMap<String, Waiting>>,
    pub desk: Arc<Desk>,
}
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
fn not_yet() -> Error {
    Error::invalid(
        "This computer is not one of yours yet. Run zack computer add on one that is. If there is none, run it here.",
    )
}

impl Road {
    pub fn new(client: Arc<Client>, host: Arc<dyn Host>) -> Result<Arc<Self>> {
        let dir = client.store().profile_dir(client.id())?;
        // Agents still get what is new, and nobody comes in.
        let own = Own::load(&dir).unwrap_or_else(|e| {
            eprintln!("Computers: {e}");
            None
        });
        let screens = dir.clone();
        let here = Here::new(dir.clone());
        Ok(Arc::new(Self {
            desk: Desk::new(client.store().clone(), screens),
            own: Mutex::new(own),
            client,
            dir,
            host,
            list: Mutex::default(),
            asking: Default::default(),
            endpoint: watch::channel(None).0,
            look: Notify::new(),
            visits: Mutex::default(),
            here,
            count: AtomicU64::new(0),
            again: Mutex::default(),
            lines: Mutex::default(),
        }))
    }
    /// Something about the computers changed.
    pub fn look(&self) {
        self.look.notify_one();
    }
    fn own(&self) -> Option<Own> {
        held(&self.own).clone()
    }
    /// The disk comes first, so that nothing counts that a restart would forget.
    fn change<T>(&self, change: impl FnOnce(&mut Own) -> T) -> Result<T> {
        let mut own = held(&self.own);
        let mut new = own.clone().ok_or_else(not_yet)?;
        let done = change(&mut new);
        new.save(&self.dir)?;
        *own = Some(keep(new, &self.dir));
        Ok(done)
    }
    /// Whether the shared folders ended with the last word to stop.
    fn ended(&self) -> Result<()> {
        match self.own().is_some_and(|own| own.shares_end) {
            false => Ok(()),
            true => Err(Error::invalid(
                "Zack could not end the shared folders of this computer. No other computer gets anything from them, and Zack tries again.",
            )),
        }
    }
    /// The same word on a computer that has no others. It can share folders too.
    fn end_alone(&self) -> Result<()> {
        share::end_all(&self.dir)?;
        Own::load(&self.dir).map(drop)
    }
    fn list(&self) -> Option<Computers> {
        held(&self.list).as_ref().map(|(_, list)| list.clone())
    }
    /// For how long there was no news of the server.
    fn age(&self) -> Duration {
        let list = held(&self.list);
        list.as_ref().map_or(Duration::MAX, |(at, _)| at.elapsed())
    }

    /// Whether others find this computer, if it is one of them.
    pub async fn is_reachable(&self) -> bool {
        let there = self.endpoint.borrow().clone();
        match there {
            Some(there) => timeout(Duration::from_millis(100), there.online())
                .await
                .is_ok(),
            None => self.own().is_none(),
        }
    }

    // ---- What the server says ----

    /// Asks the server, unless somebody else did so within `enough`.
    async fn refresh(&self, enough: Duration) -> Result<()> {
        let _one = self.asking.lock().await;
        if self.age() < enough {
            return Ok(());
        }
        let list = timeout(ANSWER, self.client.route(Method::GET, ROUTE, b"")).await;
        let list = list.map_err(|_| Error::Network("no answer about your computers".into()))??;
        let list: Computers = serde_json::from_value(list)
            .map_err(|_| Error::Network("The server sent an unreadable list.".into()))?;
        let news = {
            let mut own = self.own().ok_or_else(not_yet)?;
            own.hear(&list)
        };
        if news {
            self.change(|own| own.hear(&list))?;
        }
        *held(&self.list) = Some((Instant::now(), list));
        self.enforce();
        Ok(())
    }
    /// Tells the server what is true here, if it does not know yet.
    async fn report(&self) -> Result<()> {
        let (Some(own), Some(list)) = (self.own(), self.list()) else {
            return Ok(());
        };
        let Some(me) = own.place(&list) else {
            return Ok(());
        };
        let same = me.closed == own.closed && me.agents_allowed == own.agents_allowed;
        if same && me.stop != Stop::Asked && me.agents_asked == 0 {
            return Ok(());
        }
        let said = Said {
            closed: own.closed,
            asked: me.asked,
            agents_allowed: own.agents_allowed,
            agents_asked: me.agents_asked,
        };
        self.client.tell("/api/v1/computers/said", &said).await?;
        // It tells every computer to look again, this one as well.
        Ok(())
    }
    /// The same for the screen. A word to stop from the server counts here.
    async fn report_screen(&self) -> Result<()> {
        let Some(list) = self.list() else {
            return Ok(());
        };
        let Some(me) = list.computers.iter().find(|c| Some(c.id) == list.me) else {
            return Ok(());
        };
        let mut known = me.screen.clone();
        if let Some(turn) = known.turn.as_mut().filter(|turn| turn.stopping) {
            self.desk.stop(turn.id);
            turn.stopping = false;
        }
        let ours = self.desk.screen();
        if known != ours {
            self.client.tell(SCREEN, &ours).await?;
        }
        self.desk.heard(&ours);
        Ok(())
    }
    /// Whether somebody may be here now. `patient`: they are here already.
    fn admits(&self, who: &Key, agent: bool, patient: bool) -> Result<Level, No> {
        // Without a place in the list this computer was removed itself.
        let list = self.list();
        let own = self.own();
        let own = own.filter(|own| list.is_some_and(|list| own.place(&list).is_some()));
        verdict(own.as_ref(), self.age(), who, agent, patient)
    }
    /// Ends whatever is no longer allowed.
    fn enforce(&self) {
        // An agent on this computer itself uses its screen without a visit.
        let own = self.own();
        let placed = own.is_some_and(|own| self.list().is_some_and(|l| own.place(&l).is_some()));
        if !placed || self.age() > STALE {
            self.desk.lost();
        }
        for visit in held(&self.visits).values() {
            if self.admits(&visit.who, visit.agent, true).is_err() {
                visit.end.notify_one();
            }
        }
    }

    /// Never ends while the sign-in holds.
    pub async fn run(self: Arc<Self>) -> Error {
        let mut tasks = JoinSet::new();
        let mut failures = 0;
        let mut screen = self.desk.changes();
        loop {
            screen.mark_unchanged();
            if self.ended().is_err() {
                // What did not work before.
                let _ = self.change(|_| ());
            }
            let wait = if self.own().is_none() {
                self.enforce();
                SELDOM
            } else {
                let asked = match self.refresh(Duration::ZERO).await {
                    Ok(()) => self.report().await.and(self.report_screen().await),
                    failed => failed,
                };
                self.enforce();
                match asked {
                    Err(e) if e.is_final() => {
                        self.desk.lost();
                        return e;
                    }
                    Err(e) => {
                        eprintln!("Computers: {e}");
                        failures += 1;
                        OFTEN.min(Duration::from_secs(1) + backoff(failures))
                    }
                    Ok(()) => {
                        failures = 0;
                        let screen = self.desk.screen().turn.is_some();
                        match held(&self.visits).is_empty() && !screen {
                            true => SELDOM,
                            false => OFTEN,
                        }
                    }
                }
            };
            let wait = if self.ended().is_err() {
                wait.min(OFTEN)
            } else {
                wait
            };
            if let Err(e) = self.stand(&mut tasks).await {
                eprintln!("Computers: {e}");
            }
            tokio::select! {
                () = self.look.notified() => {}
                _ = screen.changed() => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
    }
    /// Is at the relay as long as this computer is one of them.
    async fn stand(self: &Arc<Self>, tasks: &mut JoinSet<()>) -> Result<()> {
        let own = self.own();
        let list = self.list();
        let own = own.filter(|own| list.is_none_or(|list| own.place(&list).is_some()));
        let there = self.endpoint.borrow().clone();
        match (own, there) {
            (Some(own), there) => {
                let me = own.me();
                if there
                    .as_ref()
                    .is_some_and(|there| there.id().as_bytes() == &me.0)
                {
                    return Ok(());
                }
                self.leave(tasks).await;
                let secret = own.secret().to_bytes();
                let accept = [net::ROAD, net::SCREEN, net::JOIN];
                let new = net::endpoint(secret, &own.relay, &accept, net::system()).await?;
                tasks.spawn(self.clone().accept(new.clone()));
                self.endpoint.send_replace(Some(new));
            }
            (None, Some(_)) => self.leave(tasks).await,
            (None, None) => {}
        }
        Ok(())
    }
    async fn leave(&self, tasks: &mut JoinSet<()>) {
        if let Some(old) = self.endpoint.send_replace(None) {
            tasks.shutdown().await;
            let _ = timeout(ANSWER, old.close()).await;
        }
    }

    // ---- Who comes ----

    async fn accept(self: Arc<Self>, endpoint: Endpoint) {
        let room = Arc::new(Semaphore::new(MANY));
        let mut open = JoinSet::new();
        while let Some(incoming) = endpoint.accept().await {
            while open.try_join_next().is_some() {}
            let Ok(place) = room.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let road = self.clone();
            open.spawn(async move {
                let _place = place;
                let Ok(Ok(connection)) = timeout(ANSWER, incoming).await else {
                    return;
                };
                match connection.alpn() {
                    net::JOIN => road.guest(connection).await,
                    net::SCREEN => road.visitor(For::Screen, connection).await,
                    _ => road.visitor(For::Work, connection).await,
                }
            });
        }
    }
    async fn visitor(self: Arc<Self>, what: For, connection: Connection) {
        let who = Key(*connection.remote_id().as_bytes());
        let mut visits = JoinSet::new();
        // Every one of them asks again who may come in.
        while let Ok((to, from)) = connection.accept_bi().await {
            while visits.try_join_next().is_some() {}
            let (road, connection) = (self.clone(), connection.clone());
            visits.spawn(async move { road.arrive(what, who, to, from, connection).await });
        }
        // They go on over the next connection.
        while visits.join_next().await.is_some() {}
    }
    async fn arrive(
        self: Arc<Self>,
        what: For,
        who: Key,
        mut to: SendStream,
        from: RecvStream,
        connection: Connection,
    ) {
        let mut from = BufReader::new(from);
        let Some(hello) = line::<Hello>(&mut from).await else {
            return;
        };
        if self.age() > FRESH {
            let _ = self.refresh(FRESH).await;
        }
        if self.admits(&who, hello.agent, false).is_err() {
            // It may have been added, or let in, a moment ago.
            let _ = self.refresh(Duration::from_secs(1)).await;
        }
        let known = held(&self.again).get(&hello.visit).cloned();
        let no = match (self.admits(&who, hello.agent, false), known) {
            (Err(no), _) => no,
            (Ok(_), Some((whose, again))) if whose == who && hello.again => {
                let _ = again.send((hello.got, to, from, connection)).await;
                return;
            }
            (Ok(Level::Work), None) if !hello.again && hello.visit.len() == 64 => {
                let first = (hello.got, to, from, connection);
                self.visit(what, (who, hello.agent), hello.visit, first)
                    .await;
                return;
            }
            _ => No::Gone,
        };
        let _ = say(&mut to, &Answer::No(no)).await;
        let _ = to.finish();
        let _ = timeout(ANSWER, to.stopped()).await;
    }
    async fn visit(&self, what: For, (who, agent): (Key, bool), visit: String, first: Arrival) {
        let id = self.count.fetch_add(1, Ordering::Relaxed);
        let name = self.name(&who);
        let end = Arc::new(Notify::new());
        let (again, mut ways) = Arrivals::new(first);
        // A shell waits for whoever lost the connection. What moves on a screen ends with it, and a new one asks anew.
        if what == For::Work {
            held(&self.again).insert(visit.clone(), (who, again));
        } else {
            // While it lives, the end waits for somebody who comes back.
            drop(again);
        }
        // Before anything can run for it, and until nothing does. A screen has a card of its own.
        let came = || self.here.came(id, name.clone(), agent, crate::now());
        let guest = (what == For::Work).then(came);
        let entry = Visit {
            what,
            who,
            agent,
            name: name.clone(),
            since: crate::now(),
            end: end.clone(),
        };
        held(&self.visits).insert(id, entry);
        let _entry = Entry {
            road: self,
            id,
            visit,
        };
        // Somebody may have taken the right away since it was asked for.
        self.enforce();
        // From here on it asks often.
        self.look();
        let note = |note| match what {
            For::Work => log::note(&self.dir, &name, note),
            // Its own notes say more.
            For::Screen => {}
        };
        note(if agent { "agent came" } else { "came" });
        let (local, there) = tokio::io::duplex(256 * 1024);
        let (read, write) = tokio::io::split(there);
        let served = async {
            if what == For::Screen {
                let from = desk::From {
                    name: name.clone(),
                    decides: !agent,
                    asks: agent,
                };
                let (read, write) = tokio::io::split(local);
                return Some(self.desk.serve(from, read, write, end.notified()).await);
            }
            let settings = visit::settings().ok()?;
            let (host, tell) = (self.host.clone(), guest.as_ref()?.tell());
            Some(visit::serve(settings, host, local, end.notified(), tell).await)
        };
        let last = ways.last.clone();
        let carried = flow::carry(read, write, &mut ways);
        tokio::pin!(served, carried);
        let out = tokio::select! {
            left = &mut served => match left {
                Some(true) => {
                    carried.await;
                    false
                }
                // The right to be here is gone, and the connection goes with it at once.
                _ => true,
            },
            _ = &mut carried => {
                served.await;
                false
            }
        };
        if out && let Some(last) = held(&last).take() {
            last.close(OUT.into(), b"");
        }
        note("left");
    }
    fn name(&self, who: &Key) -> String {
        let own = held(&self.own);
        let known = own.as_ref().and_then(|own| own.known.get(who));
        known.map_or_else(String::new, |known| known.name.clone())
    }

    // ---- Going to another one ----

    /// Goes to the computer of this name and carries what is said here. `local` hears first that it
    /// worked, or why not.
    pub async fn go(
        &self,
        name: &str,
        agent: bool,
        read: impl AsyncRead + Send + Unpin,
        write: impl AsyncWrite + Send + Unpin,
    ) {
        self.reach(For::Work, name, agent, read, write).await
    }
    /// The same to a screen, `None`: to the one of this computer, which needs no road.
    pub async fn go_to_screen(
        &self,
        name: Option<&str>,
        agent: bool,
        word: Word,
        read: impl AsyncRead + Send + Unpin,
        mut write: impl AsyncWrite + Send + Unpin,
    ) {
        let yes = matches!(word, Word::Answer { yes: Some(_), .. });
        let no = match yes {
            true if agent => Some(crate::daemon::ONLY_A_PERSON),
            true if self.desk.is_driven() => Some(desk::NOT_HERE),
            _ => None,
        };
        if let Some(no) = no {
            let _ = write
                .write_all(format!("{}\n", json!({"error":no})).as_bytes())
                .await;
            return;
        }
        // Whoever does not answer a question is one that asks for the screen.
        let asks = match &word {
            Word::Use { agent, .. } => Some(crate::screen::name(agent)),
            Word::Answer { .. } => None,
        };
        let Ok(mut first) = serde_json::to_vec(&word) else {
            return;
        };
        first.push(b'\n');
        let read = std::io::Cursor::new(first).chain(read);
        let me = self.own().map(|own| self.name(&own.me()));
        let is_me = |name: &str| me.as_deref() == Some(name);
        match name {
            Some(name) if !is_me(name) => {
                if let Some(agent) = &asks {
                    log::agent(&self.dir, name, agent, "asks for screen");
                }
                self.reach(For::Screen, name, asks.is_some(), read, write)
                    .await;
                if let Some(agent) = &asks {
                    log::agent(&self.dir, name, agent, "left screen");
                }
            }
            _ => {
                if write.write_all(b"{\"ok\":true}\n").await.is_err() {
                    return;
                }
                let name = me.filter(|me| !me.is_empty());
                let from = desk::From {
                    name: name.unwrap_or_else(|| "this computer".into()),
                    decides: true,
                    asks: true,
                };
                self.desk
                    .serve(from, read, write, std::future::pending())
                    .await;
            }
        }
    }
    async fn reach(
        &self,
        what: For,
        name: &str,
        agent: bool,
        read: impl AsyncRead + Send + Unpin,
        mut write: impl AsyncWrite + Send + Unpin,
    ) {
        let there = async {
            let own = self.own().ok_or_else(not_yet)?;
            // Without an answer the last list has to do. The other computer decides anyway.
            let _ = self.refresh(FRESH).await;
            let own = self.own().unwrap_or(own);
            let key = own.named(name).ok_or_else(|| {
                Error::invalid(format!(
                    "None of your computers is called {name}. Run zack computer list."
                ))
            })?;
            if key == own.me() {
                return Err(Error::invalid(format!("{name} is this computer.")));
            }
            let mut dial = Dial {
                road: self,
                what,
                key,
                agent,
                name: name.into(),
                relay: own.relay.clone(),
                visit: random_hex::<32>(),
                first: None,
                last: None,
                began: false,
                failed: None,
            };
            let first = dial.once(0).await?;
            (dial.first, dial.began) = (Some(first), true);
            Ok::<_, Error>(dial)
        };
        let mut dial = match there.await {
            Ok(dial) => dial,
            Err(e) => {
                let _ = write
                    .write_all(format!("{}\n", json!({"error":e.to_string()})).as_bytes())
                    .await;
                return;
            }
        };
        if write.write_all(b"{\"ok\":true}\n").await.is_err() {
            return;
        }
        if what == For::Work {
            log::note(&self.dir, name, "went");
        }
        flow::carry(read, write, &mut dial).await;
        if what == For::Work {
            log::note(&self.dir, name, "returned");
        }
    }
    async fn there(&self) -> Result<Endpoint> {
        let mut endpoint = self.endpoint.subscribe();
        let found = timeout(ANSWER, endpoint.wait_for(Option::is_some)).await;
        let found = found.ok().and_then(|f| f.ok()).and_then(|f| f.clone());
        found.ok_or_else(|| {
            Error::Network("This computer has no connection to the Zack server right now.".into())
        })
    }

    // ---- Adding one ----

    /// Makes a line, waits for the computer on which it is pasted, and signs for it once a person says
    /// yes. `say` gets every step.
    pub async fn add(
        &self,
        name: Option<String>,
        say: &mpsc::UnboundedSender<Value>,
        mut answers: mpsc::Receiver<Yes>,
    ) -> Result<()> {
        if let Some(name) = &name {
            self.is_free(name)?;
        }
        if self.own().is_none() {
            self.first().await?;
        }
        self.there().await?;
        let (code, key) = (secret(CODE), secret(LINE_KEY));
        self.client
            .tell("/api/v1/computers/line", &json!({"code":code}))
            .await?;
        let (guest, mut guests) = mpsc::channel(1);
        let waiting = Waiting {
            key: key.clone(),
            guest,
        };
        held(&self.lines).insert(code.clone(), waiting);
        let _line = Line(self, &code);
        let place = format!("{}/{code}", self.client.profile().origin);
        let _ = say.send(json!({
            "line": format!("curl -fsSL {place} | ZACK_KEY={key} sh"),
            "windows": format!("& ([scriptblock]::Create((irm {place}))) {key}"),
            "minutes": LINE_MINUTES,
        }));
        let minutes = Duration::from_secs(LINE_MINUTES as u64 * 60);
        let guest = tokio::select! {
            guest = timeout(minutes, guests.recv()) => guest.ok().flatten(),
            // Whoever asked for the line is gone, and nobody could say yes any more.
            _ = answers.recv() => return Err(Error::invalid("The line does not work any more.")),
        };
        let mut guest = guest.ok_or_else(|| {
            Error::invalid("Nobody used the line in time. Run this again for a new one.")
        })?;
        let list = self.list().map(|list| list.computers).unwrap_or_default();
        let taken: Vec<&str> = list
            .iter()
            .filter(|c| !c.removed)
            .map(|c| &*c.name)
            .collect();
        let name = name.unwrap_or_else(|| free_name(&guest.hello.host, &taken));
        let own = self.own().ok_or_else(not_yet)?;
        let first = own.known.get(&own.me()).map(|me| me.name.clone());
        let first = first.ok_or_else(not_yet)?;
        let _ = say.send(
            json!({"asks":{"host":guest.hello.host,"system":guest.hello.system,
            "root":guest.hello.root,"number":guest.number,"name":name}}),
        );
        guest.offer(&name, &first).await?;
        let there = guest.connection();
        let stopped =
            || Error::invalid("The new computer stopped before both said yes. Nothing was opened.");
        let both = timeout(minutes, async {
            let mut agreed = std::pin::pin!(guest.agreed());
            let (mut here, mut agrees) = (None, false);
            loop {
                tokio::select! {
                    biased;
                    said = &mut agreed, if !agrees => match said {
                        Ok(true) => agrees = true,
                        Ok(false) => return Err(Error::invalid(
                            "The person at the new computer said no. Nothing was opened.",
                        )),
                        Err(_) => return Err(stopped()),
                    },
                    // Without the terminal nobody can take it back any more.
                    answer = answers.recv() => match answer {
                        Some(Yes { yes: true, both }) => {
                            here = Some(both);
                            if !agrees {
                                let _ = say.send(json!({"waits":{"name":name}}));
                            }
                        }
                        _ => return Ok(None),
                    },
                    _ = there.closed() => return Err(stopped()),
                }
                if let (Some(both), true) = (here, agrees) {
                    return Ok(Some(both));
                }
            }
        });
        let Some(both) = both.await.unwrap_or(Ok(None))? else {
            guest
                .refuse("The person at the other computer said no. Nothing was opened.")
                .await;
            return Err(Error::invalid("Nothing was opened."));
        };
        let own = self.own().ok_or_else(not_yet)?;
        let mine = own.known.get(&own.me()).is_some_and(|me| me.reaches);
        let signed = guest.sign(&own, &name, both && mine);
        let word = json!({"name":name,"at":signed.at,"reaches":signed.reaches,"signature":signed.signature});
        let input = json!({"id":guest.hello.id,"word":word});
        if let Err(e) = self.client.tell("/api/v1/computers/sign", &input).await {
            guest.refuse(&format!("It did not work: {e}")).await;
            return Err(e);
        }
        let new = Known {
            name: name.clone(),
            reaches: signed.reaches,
        };
        let id = guest.hello.id;
        self.change(|own| {
            own.known.insert(guest.key, new);
            if both {
                own.allowed.insert(guest.key);
            }
        })?;
        let own = self.own().ok_or_else(not_yet)?;
        let done = guest.welcome(&own, &name, signed).await;
        let lasts = done.as_ref().is_ok_and(|done| done.lasts);
        let agents = done.as_ref().is_ok_and(|done| done.agents);
        let _ = say.send(json!({"added":{"name":name,"both":both}}));
        // It still puts its listener in place.
        let until = Instant::now() + Duration::from_secs(90);
        let mut here = false;
        while !here && Instant::now() < until {
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
                _ = answers.recv() => return Ok(()),
            }
            let _ = self.refresh(Duration::from_millis(500)).await;
            let list = self.list().map(|list| list.computers).unwrap_or_default();
            here = list.iter().any(|c| c.id == id && c.online);
        }
        let _ = say.send(json!({"done":{"name":name,"online":here,"lasts":lasts,"agents":agents}}));
        Ok(())
    }
    fn is_free(&self, name: &str) -> Result<()> {
        if !is_name(name) {
            return Err(Error::invalid(
                "A name has up to 32 lowercase letters, digits and dashes, for example web-2.",
            ));
        }
        let list = self.list().map(|list| list.computers).unwrap_or_default();
        match list.iter().any(|c| !c.removed && c.name == name) {
            true => Err(Error::invalid(format!(
                "Another computer is called {name} already."
            ))),
            false => Ok(()),
        }
    }
    /// The first computer of a person knows only itself, and signs for itself.
    async fn first(&self) -> Result<()> {
        let secret = new_secret();
        let key = public(&secret);
        let list = self.client.route(Method::GET, ROUTE, b"").await?;
        let list: Computers = serde_json::from_value(list)
            .map_err(|_| Error::Network("The server sent an unreadable list.".into()))?;
        let host = zack_proto::place::computer().unwrap_or_default();
        let name = free_name(&host, &[]);
        let word = Belongs {
            person: list.person,
            key: &key,
            name: &name,
            system: super::system(),
            reaches: true,
            at: crate::now().timestamp_millis(),
            by: &key,
        };
        let signed = sign(&secret, word);
        let input = json!({
            "computer":{"key":key,"system":super::system(),"root":os::is_root()},
            "word":{"name":name,"at":signed.at,"reaches":true,"signature":signed.signature},
        });
        self.client.tell("/api/v1/computers/first", &input).await?;
        let mut own = Own::new(&secret, list.person, list.relay);
        own.known.insert(
            key,
            Known {
                name,
                reaches: true,
            },
        );
        own.save(&self.dir)?;
        *held(&self.own) = Some(own);
        self.refresh(Duration::ZERO).await?;
        self.look();
        Ok(())
    }
    async fn guest(&self, connection: Connection) {
        let Some(me) = self.own().map(|own| own.me()) else {
            return;
        };
        let line = |code: &str| held(&self.lines).get(code).map(|line| line.key.clone());
        match Guest::receive(connection, &me, line).await {
            Err(e) => eprintln!("Computers: {e}"),
            Ok(guest) => {
                // It proved itself, so the line is used up.
                let line = held(&self.lines).remove(&guest.hello.code);
                if let Some(line) = line {
                    let _ = line.guest.send(guest).await;
                }
            }
        }
    }

    // ---- For the person at this computer ----

    /// The computers, and who is here now.
    pub async fn status(&self) -> Result<Value> {
        let own = self.own().ok_or_else(not_yet)?;
        let asked = self.refresh(Duration::from_secs(2)).await;
        let list = self.list().map(|list| list.computers).unwrap_or_default();
        let me = own.me();
        let own = self.own().unwrap_or(own);
        let computers = list.iter().filter(|c| !c.removed || c.stop == Stop::Asked);
        let computers = computers.map(|c| {
            json!({"name":c.name,"id":c.id,"system":c.system,"root":c.root,"me":c.key == me,
                "online":c.online,"closed":if c.key == me { own.closed } else { c.closed },
                "removed":c.removed,"stop":c.stop,
                "screen":if c.key == me { self.desk.screen() } else { c.screen.clone() },
                "agents":if c.key == me { own.agents_allowed } else { c.agents_allowed },
                // Whether it may come to this computer.
                "comes":own.may_go(&c.key, false).is_some(),"known":own.known.contains_key(&c.key)})
        });
        let computers: Vec<Value> = computers.collect();
        let visits: Vec<Value> = held(&self.visits)
            .values()
            .filter(|v| v.what == For::Work)
            .map(|v| json!({"name":v.name,"since":v.since,"agent":v.agent}))
            .collect();
        Ok(
            json!({"computers":computers,"visits":visits,"closed":own.closed,
            "problem":asked.err().map(|e| e.to_string())}),
        )
    }
    /// The same for whoever asks for screens. This computer has one before it is one of several.
    pub async fn screens(&self) -> Result<Value> {
        if self.own().is_some() {
            return self.status().await;
        }
        let name = zack_proto::place::computer().unwrap_or_default();
        Ok(
            json!({"computers":[{"name":free_name(&name, &[]),"system":super::system(),"me":true,
            "online":true,"removed":false,"screen":self.desk.screen()}]}),
        )
    }
    /// Takes over what the join wrote.
    pub fn again(&self) -> Result<()> {
        *held(&self.own) = Own::load(&self.dir)?;
        *held(&self.list) = None;
        self.look();
        Ok(())
    }
    /// Closes this computer, or opens it again. Only a person at a terminal of it gets to the second.
    pub async fn close(&self, closed: bool) -> Result<()> {
        if closed && self.own().is_none() {
            return self.end_alone();
        }
        let set = |own: &mut Own| {
            (own.closed, own.opened) = (closed, !closed);
            own.shares_end |= closed;
        };
        self.change(set)?;
        self.enforce();
        // Without the server it counts here all the same. It hears of it later.
        let _ = self.refresh(Duration::ZERO).await;
        let own = self.own().ok_or_else(not_yet)?;
        if own.closed != closed {
            // A word to stop that came just now.
            self.change(set)?;
        }
        let _ = self.report().await;
        self.look();
        self.ended()
    }
    /// Whether agents may work here. Those that are here have to go with a no.
    pub async fn agents(&self, allowed: bool) -> Result<()> {
        if !allowed && self.own().is_none() {
            return self.end_alone();
        }
        let set = |own: &mut Own| {
            (own.agents_allowed, own.agents_opened) = (allowed, allowed);
            own.shares_end |= !allowed;
        };
        self.change(set)?;
        self.enforce();
        let _ = self.refresh(Duration::ZERO).await;
        let own = self.own().ok_or_else(not_yet)?;
        if own.agents_allowed != allowed {
            // A word against them that came just now.
            self.change(set)?;
        }
        self.enforce();
        let _ = self.report().await;
        self.look();
        self.ended()
    }
    /// The switch on the computer that is to be reached: this one may come in.
    pub async fn allow(&self, name: &str) -> Result<()> {
        let _ = self.refresh(FRESH).await;
        let key = self.key(name)?;
        self.change(|own| own.allowed.insert(key)).map(drop)
    }
    fn key(&self, name: &str) -> Result<Key> {
        let own = self.own().ok_or_else(not_yet)?;
        own.named(name).ok_or_else(|| {
            Error::invalid(format!(
                "None of your other computers is called {name}. Run zack computer list."
            ))
        })
    }
    /// Lets agents ask for the screen of this computer, or ends that at once.
    pub async fn screen(&self, on: bool) -> Result<()> {
        if on && self.own().is_none() {
            // The server and the others know a computer only after this.
            self.first().await?;
        }
        self.desk.switch(on)
    }
    /// Ends what an agent does at a screen, `None`: at this one. For another one the server passes it on.
    /// `turn`: the one that the person saw, and no later one.
    pub async fn stop_screen(&self, name: Option<&str>, turn: Id) -> Result<()> {
        let over = || Error::invalid("This is over already. Look who has the screen now.");
        let Some(name) = name else {
            return self.desk.stop(turn).then_some(()).ok_or_else(over);
        };
        self.refresh(Duration::ZERO).await?;
        let list = self.list().map(|list| list.computers).unwrap_or_default();
        let found = list.iter().find(|c| !c.removed && c.name == name);
        let is_it = |c: &&Computer| c.screen.turn.as_ref().is_some_and(|now| now.id == turn);
        let id = found.filter(is_it).ok_or_else(over)?.id;
        let input = json!({"id":id,"turn":turn});
        self.client.tell(&format!("{SCREEN}/stop"), &input).await?;
        self.refresh(Duration::ZERO).await
    }
    /// Has the server ask another computer to stop, or remove it. Both only take away.
    pub async fn stop(&self, name: &str, remove: bool) -> Result<()> {
        self.refresh(Duration::ZERO).await?;
        let list = self.list().map(|list| list.computers).unwrap_or_default();
        let found = list.iter().find(|c| !c.removed && c.name == name);
        let id = found.map(|c| c.id).ok_or_else(|| {
            Error::invalid(format!(
                "None of your computers is called {name}. Run zack computer list."
            ))
        })?;
        let route = if remove { "remove" } else { "close" };
        let target = format!("{ROUTE}/{route}");
        self.client.tell(&target, &json!({"id":id})).await?;
        self.refresh(Duration::ZERO).await
    }
}
/// Ends the shared folders if a word to stop said so. The disk has that word already, so none of them is
/// handed out before this is done, or when it fails.
pub fn keep(own: Own, dir: &Dir) -> Own {
    if !own.shares_end {
        return own;
    }
    let mut done = own.clone();
    done.shares_end = false;
    match share::end_all(dir).and_then(|()| done.save(dir)) {
        Ok(()) => done,
        Err(e) => {
            eprintln!("Folders: {e}");
            own
        }
    }
}
/// `age`: for how long there was no news of the server.
fn verdict(
    own: Option<&Own>,
    age: Duration,
    who: &Key,
    agent: bool,
    patient: bool,
) -> Result<Level, No> {
    if age > if patient { STALE } else { FRESH } {
        return Err(No::Later);
    }
    let own = own.ok_or(No::Unknown)?;
    let known = own.known.contains_key(who) && !own.removed.contains(who);
    own.may_go(who, agent).ok_or(match known {
        true if own.closed => No::Closed,
        true if agent && own.may_go(who, false).is_some() => No::Agents,
        true => No::OneWay,
        false => No::Unknown,
    })
}
fn secret(letters: usize) -> String {
    let mut random = vec![0; letters];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut random);
    self::letters(&random)
}
/// Forgets a line when nobody waits for it any more.
struct Line<'a>(&'a Road, &'a str);
impl Drop for Line<'_> {
    fn drop(&mut self) {
        held(&self.0.lines).remove(self.1);
    }
}
struct Entry<'a> {
    road: &'a Road,
    id: u64,
    visit: String,
}
impl Drop for Entry<'_> {
    fn drop(&mut self) {
        held(&self.road.visits).remove(&self.id);
        held(&self.road.again).remove(&self.visit);
    }
}

async fn say(to: &mut SendStream, what: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line).await.map_err(Into::into)
}
async fn line<T: serde::de::DeserializeOwned>(from: &mut BufReader<RecvStream>) -> Option<T> {
    let mut line = String::new();
    let mut from = from.take(WORDS);
    timeout(ANSWER, from.read_line(&mut line))
        .await
        .ok()?
        .ok()?;
    serde_json::from_str(&line).ok()
}
fn way(got: u64, to: SendStream, from: BufReader<RecvStream>, connection: Connection) -> Way {
    Way {
        read: Box::new(from),
        write: Box::new(to),
        got,
        holds: Box::new(connection),
    }
}

/// The connections of one visitor, one after the other.
struct Arrivals {
    more: mpsc::Receiver<Arrival>,
    next: Option<Arrival>,
    last: Arc<Mutex<Option<Connection>>>,
}
impl Arrivals {
    fn new(first: Arrival) -> (mpsc::Sender<Arrival>, Self) {
        let (again, more) = mpsc::channel(1);
        let next = Some(first);
        let last = Arc::default();
        (again, Self { more, next, last })
    }
}
impl Ways for Arrivals {
    async fn next(&mut self, got: u64) -> Option<Way> {
        loop {
            let arrival = match self.next.take() {
                Some(next) => next,
                None => timeout(PATIENCE, self.more.recv()).await.ok()??,
            };
            let (theirs, mut to, from, connection) = arrival;
            if say(&mut to, &Answer::Got(got)).await.is_ok() {
                *held(&self.last) = Some(connection.clone());
                return Some(way(theirs, to, from, connection));
            }
        }
    }
    async fn newer(&mut self) {
        match self.more.recv().await {
            Some(next) => self.next = Some(next),
            None => std::future::pending().await,
        }
    }
}
/// The way of this computer to another one.
struct Dial<'a> {
    road: &'a Road,
    what: For,
    key: Key,
    agent: bool,
    name: String,
    relay: String,
    visit: String,
    first: Option<Way>,
    last: Option<Connection>,
    began: bool,
    failed: Option<No>,
}
impl Dial<'_> {
    async fn once(&mut self, got: u64) -> Result<Way> {
        let name = &self.name;
        let (what, older) = match self.what {
            For::Work => (net::ROAD, ""),
            For::Screen => (
                net::SCREEN,
                " Or its Zack is too old for this: zack computer update",
            ),
        };
        let away = || {
            Error::Network(format!(
                "{name} does not answer. It is off, or it has no network.{older}"
            ))
        };
        let endpoint = self.road.there().await?;
        let at = net::at(&self.key, &self.relay)?;
        let connection = timeout(ANSWER, net::connect(&endpoint, at, what)).await;
        let connection = connection.ok().flatten().ok_or_else(away)?;
        let (mut to, from) = connection.open_bi().await.map_err(|_| away())?;
        let hello = Hello {
            visit: self.visit.clone(),
            got,
            again: self.began,
            agent: self.agent,
        };
        say(&mut to, &hello).await.map_err(|_| away())?;
        let mut from = BufReader::new(from);
        match line(&mut from).await.ok_or_else(away)? {
            Answer::Got(got) => {
                self.last = Some(connection.clone());
                Ok(way(got, to, from, connection))
            }
            Answer::No(no) => {
                self.failed = Some(no);
                let own = self.road.own();
                let me = own.and_then(|own| Some(own.known.get(&own.me())?.name.clone()));
                Err(Error::Invalid(no.text(name, &me.unwrap_or_default())))
            }
        }
    }
}
impl No {
    fn text(self, there: &str, me: &str) -> String {
        match self {
            Self::Closed => format!(
                "{there} is closed. Somebody at {there} can open it with: zack computer open"
            ),
            Self::OneWay => format!(
                "{there} does not let {me} in. Somebody at {there} can change that with: zack computer allow {me}"
            ),
            Self::Agents => format!(
                "{there} lets no agents in. A person has to allow it, in a terminal on {there}: zack computer agents on"
            ),
            Self::Unknown => format!(
                "{there} does not know this computer. If it was removed, add it again with zack computer add."
            ),
            Self::Later => format!(
                "{there} has no connection to the Zack server right now. Try again in a moment."
            ),
            Self::Gone => format!("The visit at {there} is over."),
        }
    }
}
impl Ways for Dial<'_> {
    async fn next(&mut self, got: u64) -> Option<Way> {
        if let Some(first) = self.first.take() {
            return Some(first);
        }
        if self.what == For::Screen {
            return None;
        }
        let out = |reason| matches!(reason, ConnectionError::ApplicationClosed(why) if why.error_code == OUT.into());
        if self
            .last
            .take()
            .and_then(|last| last.close_reason())
            .is_some_and(out)
        {
            return None;
        }
        let until = Instant::now() + PATIENCE;
        let mut tries = 0;
        // One that was removed itself has nothing to come back to.
        while Instant::now() < until && self.road.list().is_none_or(|list| list.me.is_some()) {
            self.failed = None;
            if let Ok(way) = self.once(got).await {
                return Some(way);
            }
            // It only waits for its own news of the server.
            if self.failed.is_some_and(|no| no != No::Later) {
                return None;
            }
            tokio::time::sleep(backoff(tries).min(Duration::from_secs(3))).await;
            tries += 1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zack_proto::Id;

    #[test]
    fn without_news_nobody_new_comes_and_then_nobody_stays() {
        let [me, two_way, one_way, gone, nobody] = std::array::from_fn(|_| public(&new_secret()));
        let mut own = Own::new(&new_secret(), Id::nil(), String::new());
        for (key, reaches) in [(me, true), (two_way, true), (one_way, false), (gone, true)] {
            let name = String::new();
            own.known.insert(key, Known { name, reaches });
        }
        own.removed.insert(gone);
        let seconds = Duration::from_secs;
        let mut closed = own.clone();
        closed.closed = true;
        for (own, age, who, patient, may) in [
            (Some(&own), 30, two_way, false, Ok(Level::Work)),
            (Some(&own), 31, two_way, false, Err(No::Later)),
            (Some(&own), 120, two_way, true, Ok(Level::Work)),
            (Some(&own), 121, two_way, true, Err(No::Later)),
            (Some(&own), 0, one_way, false, Err(No::OneWay)),
            (Some(&own), 0, gone, true, Err(No::Unknown)),
            (Some(&own), 0, nobody, false, Err(No::Unknown)),
            (Some(&closed), 0, two_way, true, Err(No::Closed)),
            // It was removed itself.
            (None, 0, two_way, true, Err(No::Unknown)),
        ] {
            assert_eq!(
                verdict(own, seconds(age), &who, false, patient),
                may,
                "{age} {who}"
            );
        }
        let agent = |own: &Own, who| verdict(Some(own), seconds(0), who, true, false);
        assert_eq!(agent(&own, &two_way), Err(No::Agents));
        assert_eq!(agent(&own, &one_way), Err(No::OneWay));
        own.agents_allowed = true;
        assert_eq!(agent(&own, &two_way), Ok(Level::Work));
    }

    /// The one on this computer itself has no visit that could end.
    #[tokio::test]
    async fn an_agent_at_this_screen_ends_when_the_server_is_gone() {
        use crate::profile::{Profile, Store};
        use zack_proto::{Seq, road::Signed};
        let home = std::env::temp_dir().join(format!("zack-gate-{}", Id::new_v4()));
        let store = Store::open(&home).unwrap();
        let profile = Profile {
            profile_id: "one-00000001".into(),
            origin: "http://127.0.0.1:9".into(),
            label: "test".into(),
            workspace_id: Id::from_u128(1),
            actor_id: Id::from_u128(2),
            connection_id: Id::from_u128(3),
            access_token: "at".into(),
            refresh_token: "rt".into(),
            token_expires_at: crate::now() + chrono::Duration::hours(1),
            proof_private_key_b64: "k".into(),
            proof_public_key_b64: "k".into(),
            replica_seq: Seq::ZERO,
            briefing_seq: Seq::ZERO,
            signal_seq: Seq::ZERO,
            credential_store: Some(zack_credentials::Storage::File),
            refresh_unknown_since: None,
        };
        store.save(&profile).unwrap();
        let client = Client::open(store, "one-00000001").unwrap();
        let road = Road::new(Arc::new(client), Arc::new(super::super::host::Shell)).unwrap();
        let own = Own::new(&new_secret(), Id::nil(), String::new());
        let me = Computer {
            id: Id::from_u128(5),
            key: own.me(),
            name: "desk".into(),
            system: "Linux".into(),
            root: false,
            closed: false,
            online: true,
            removed: false,
            stop: Stop::No,
            asked: 0,
            agents_allowed: false,
            agents_asked: 0,
            signed: Signed {
                by: own.me(),
                at: 0,
                reaches: true,
                signature: String::new(),
            },
            screen: Default::default(),
        };
        // Whether the agent still has the screen after so many seconds without news.
        let stays = |seconds: u64, removed: bool, own: Option<Own>| {
            let mut me = me.clone();
            me.removed = removed;
            let list = Computers {
                person: Id::nil(),
                relay: String::new(),
                me: Some(me.id),
                computers: vec![me],
            };
            let heard = Instant::now().checked_sub(Duration::from_secs(seconds));
            *held(&road.list) = Some((heard.unwrap(), list));
            *held(&road.own) = own;
            road.desk.acts();
            road.enforce();
            road.desk.is_driven()
        };
        assert!(stays(0, false, Some(own.clone())));
        assert!(stays(110, false, Some(own.clone())));
        assert!(!stays(121, false, Some(own.clone())));
        assert!(!stays(0, true, Some(own)), "it was removed");
        assert!(!stays(0, false, None), "it is nobody's");
        let _ = std::fs::remove_dir_all(home);
    }
}
