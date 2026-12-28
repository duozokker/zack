//! Cmd K against the real server: what this device does not have joins below, and what a person may
//! not read never shows.
use super::writes::relay;
use super::*;
use rune::{Key, KeyEvent, Mods};
use zack_app::{
    keys as shortcuts,
    state::{
        Act, State,
        palette::{Line, PalItem},
    },
    sync, views,
};

struct Window(rune::Runtime<State>);
impl Window {
    /// The signed-in person's app, through `origin`.
    async fn new(stack: &Stack, origin: &str, home: &Temp) -> Self {
        let (key, tokens) = stack.desktop().await;
        let login = sync::Login {
            origin: origin.into(),
            token: text(&tokens["access_token"]).into(),
            key: Some(key),
            profile: None,
        };
        let handle = sync::start(login, Some(home.0.join("replica.sqlite3")), || {}).unwrap();
        let env = rune::Env::new(true, 1.);
        let mut ui = rune::Runtime::new(State::live(handle), views::view, (1440., 900.), env);
        ui.hooks.on_key_capture = Some(shortcuts::capture);
        Self(ui)
    }
    async fn until(&mut self, what: &str, ready: impl Fn(&State) -> bool) {
        let end = Instant::now() + Duration::from_secs(25);
        loop {
            self.0.frame(0.01);
            self.0.update(|s, tx| {
                s.poll(tx.clock(), tx);
            });
            if ready(&self.0.state) {
                return;
            }
            assert!(Instant::now() < end, "{what}: {:?}", self.0.state.results());
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    fn key(&mut self, key: Key) {
        let mods = Mods {
            cmd: matches!(key, Key::Command(_)),
            ..Mods::default()
        };
        self.0.key(KeyEvent { key, mods });
        self.0.frame(0.01);
    }
    /// Cmd K, then the letters one by one.
    fn search(&mut self, text: &str) {
        self.0.state.apply(Act::CloseOverlay);
        self.key(Key::Command('k'));
        self.0.frame(0.01);
        for c in text.chars() {
            self.key(Key::Text(c.into()));
        }
        assert_eq!(self.0.state.query.text, text);
    }
}
/// The rows below `title`.
fn under(s: &State, title: &str) -> Vec<PalItem> {
    let rows = s.results().into_iter();
    let mut rows = rows.skip_while(|r| !matches!(r, Err(Line::Title(t)) if t == title));
    rows.next();
    rows.map_while(Result::ok).collect()
}
fn found(s: &State) -> Vec<PalItem> {
    under(s, "In the text")
}
fn alone(s: &State) -> bool {
    s.results().iter().any(|r| matches!(r, Err(Line::Note(_))))
}

/// Shared work with words that stand in no title.
async fn fill(stack: &Stack) {
    let (printer, floor, page) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    for (id, title, body) in [
        (printer, "Fix the printer", "The courier label jams."),
        (floor, "Floor two", "Nothing yet."),
    ] {
        let fields = json!({"title": title, "body": body});
        let input = json!({"id": id, "mode": "commit", "fields": fields});
        stack.op("issue.create", input).await;
    }
    let input = json!({"id": Id::new_v4(), "issue": floor, "body": "Swap the drum on Monday."});
    stack.op("issue.comment", input).await;
    let input = json!({"id": page, "expected": "0", "slug": "runbook", "title": "Runbook",
        "markdown": "Restart the turbine first.", "purpose": "knowledge", "scope": "workspace"});
    stack.op("page.save", input).await;
}

#[tokio::test]
async fn hits_in_the_text_join_below_and_open_with_enter() {
    let stack = Stack::new().await;
    fill(&stack).await;
    let home = Temp::new();
    let mut ui = Window::new(&stack, &stack.origin, &home).await;
    ui.until("the replica", |s| {
        s.db.issues.len() == 2 && s.db.pages.len() == 1
    })
    .await;
    for (text, title, matched) in [
        ("courier", "Fix the printer", "**courier**"),
        ("drum", "Floor two", "**drum**"),
        ("turbine", "Runbook", "**turbine**"),
    ] {
        ui.search(text);
        assert!(found(&ui.0.state).is_empty(), "nothing of it is here");
        ui.until(text, |s| !found(s).is_empty()).await;
        let hits = found(&ui.0.state);
        assert_eq!(hits[0].text, title);
        assert!(hits[0].excerpt.contains(matched), "{}", hits[0].excerpt);
    }
    // What stands above already is not said again.
    ui.search("printer");
    ui.until("the answer", |s| !s.palette_waits()).await;
    let twice = |s: &State| {
        s.results()
            .into_iter()
            .flatten()
            .filter(|i| i.text == "Fix the printer")
            .count()
    };
    assert_eq!(twice(&ui.0.state), 1);

    ui.search("courier");
    ui.until("the hit", |s| !found(s).is_empty()).await;
    ui.key(Key::Down);
    ui.key(Key::Enter);
    let open = ui.0.state.open.clone().expect("an open issue");
    assert_eq!(ui.0.state.db.issue(&open).unwrap().title, "Fix the printer");
}

#[tokio::test]
async fn what_others_keep_private_never_shows_and_is_not_counted() {
    let mut stack = Stack::new().await;
    fill(&stack).await;
    let mail = "noor@example.test";
    sqlx::query(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
         VALUES($1,'Noor','noor','human','member',$2)",
    )
    .bind(stack.ws)
    .bind(mail)
    .execute(&stack.pool)
    .await
    .unwrap();
    let ask = json!({"email": mail}).to_string();
    let sent = stack.post("/api/auth/email", JSON, ask).await.is(200);
    let code = seen(&stack.log, "the sign-in code", |log| {
        after(log, &format!("Sign-in code for {mail}: "))
    })
    .await;
    let answer = json!({"challenge_id": sent.json()["challenge_id"], "code": code});
    let done = stack
        .post("/api/auth/verify", JSON, answer.to_string())
        .await
        .is(200);
    let owner = std::mem::replace(&mut stack.cookie, done.cookie);

    let input = json!({"id": Id::new_v4(), "expected": "0", "slug": "lighthouse",
        "title": "Lighthouse", "markdown": "The lighthouse opens in May.", "purpose": "knowledge",
        "scope": "private"});
    stack.op("page.save", input).await;
    let fields =
        json!({"title": "Paint it", "body": "The lighthouse is gray.", "scope": "private"});
    let input = json!({"id": Id::new_v4(), "mode": "commit", "fields": fields});
    stack.op("issue.create", input).await;
    let homes = [Temp::new(), Temp::new()];
    let mut theirs = Window::new(&stack, &stack.origin, &homes[0]).await;
    stack.cookie = owner;
    let mut mine = Window::new(&stack, &stack.origin, &homes[1]).await;

    // Who wrote it finds both, so the words can be found.
    theirs
        .until("their replica", |s| s.db.issues.len() == 3)
        .await;
    theirs.search("lighthouse");
    theirs.until("the issue", |s| !found(s).is_empty()).await;
    assert_eq!(under(&theirs.0.state, "Pages").len(), 1);

    mine.until("my replica", |s| s.db.issues.len() == 2).await;
    mine.search("lighthouse");
    assert!(mine.0.state.palette_waits());
    mine.until("the answer", |s| !s.palette_waits()).await;
    let rows = mine.0.state.results();
    let none = Line::Title("Nothing found for “lighthouse”".into());
    assert_eq!(rows[0].as_ref().err(), Some(&none));
    assert_eq!(rows.len(), 2, "only the new issue is offered: {rows:?}");
}

#[tokio::test]
async fn without_the_server_there_is_what_is_here_and_the_rest_joins_later() {
    let stack = Stack::new().await;
    fill(&stack).await;
    let (port, proxy) = relay(&stack.origin, 0).await;
    let home = Temp::new();
    let origin = format!("http://127.0.0.1:{port}");
    let mut ui = Window::new(&stack, &origin, &home).await;
    ui.until("the replica", |s| s.db.issues.len() == 2 && !s.offline)
        .await;

    // An answer that is an error: more letters than the server reads.
    ui.0.state.apply(Act::OpenPalette);
    ui.0.update(|s, tx| {
        s.query = rune::TextEdit::new(&*"printer ".repeat(600));
        s.palette_typed(tx.clock());
    });
    ui.until("the error", alone).await;

    proxy.abort();
    assert!(proxy.await.unwrap_err().is_cancelled());
    ui.until("offline", |s| s.offline).await;
    ui.search("floor");
    assert_eq!(under(&ui.0.state, "Issues")[0].text, "Floor two");
    assert!(alone(&ui.0.state));
    ui.search("courier");
    assert!(alone(&ui.0.state) && found(&ui.0.state).is_empty());

    // Back online with the same words on screen, nobody types them again.
    let (_, proxy) = relay(&stack.origin, port).await;
    ui.until("the hit", |s| !found(s).is_empty()).await;
    assert_eq!(found(&ui.0.state)[0].text, "Fix the printer");
    assert!(!alone(&ui.0.state));
    proxy.abort();
}
