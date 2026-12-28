//! The wiki of the desktop app against a real server: two devices, no connection, the same line
//! written twice, a restart in between.
use super::*;
use tokio::net::{TcpListener, TcpStream};
use zack_app::document::edit::Pick;
use zack_app::state::wiki::Do;
use zack_app::state::{Act, State};
use zack_app::{sync, views};

/// Forwards bytes to the server until it is dropped, which cuts open connections too.
async fn relay(origin: &str, port: u16) -> (u16, tokio::task::JoinHandle<()>) {
    let server = origin.trim_start_matches("http://").to_owned();
    let socket = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let mut open = JoinSet::new();
        loop {
            let (mut client, _) = socket.accept().await.unwrap();
            let server = server.clone();
            open.spawn(async move {
                let mut stream = TcpStream::connect(server).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut stream).await;
            });
        }
    });
    (port, task)
}

/// One installation of the app with its own login, cache and connection.
struct Device {
    ui: Box<rune::Runtime<State>>,
    login: sync::Login,
    home: Temp,
    line: Option<tokio::task::JoinHandle<()>>,
    port: u16,
}
impl Device {
    async fn new(stack: &Stack) -> Self {
        let (key, tokens) = stack.desktop().await;
        let (port, line) = relay(&stack.origin, 0).await;
        let login = sync::Login {
            origin: format!("http://127.0.0.1:{port}"),
            token: text(&tokens["access_token"]).into(),
            key: Some(key),
            profile: None,
        };
        let home = Temp::new();
        let ui = Self::window(&login, &home);
        let mut d = Self {
            ui,
            login,
            home,
            line: Some(line),
            port,
        };
        d.until("sign-in", |s| !s.db.me.is_empty()).await;
        d
    }
    fn window(login: &sync::Login, home: &Temp) -> Box<rune::Runtime<State>> {
        let file = home.0.join("replica.sqlite3");
        let handle = sync::start(login.clone(), Some(file), || {}).unwrap();
        let env = rune::Env::new(true, 1.0);
        let size = (1440.0, 900.0);
        Box::new(rune::Runtime::new(
            State::live(handle),
            views::view,
            size,
            env,
        ))
    }
    async fn until(&mut self, what: &str, ready: impl Fn(&State) -> bool) {
        let end = Instant::now() + Duration::from_secs(25);
        loop {
            self.ui.update(|s, tx| {
                s.poll(0.0, tx);
            });
            if ready(&self.ui.state) {
                return;
            }
            let s = &self.ui.state;
            let md = s.db.page(&s.page).map(|p| &p.md);
            let now = (&s.toast, &s.page, md, s.offline, s.queued, s.kept());
            assert!(Instant::now() < end, "{what}: {now:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    /// Everything typed so far is in the queue on disk.
    fn queue(&mut self) {
        self.ui.state.wiki_save();
        // The server runs on this thread, so a request on its way gets no answer meanwhile.
        let stored = self.ui.state.live.as_mut().unwrap().settle();
        assert!(stored, "the queue does not answer");
    }
    async fn saved(&mut self) {
        self.queue();
        let cache = self.home.0.join("replica.sqlite3");
        let cache = zack_app::store::Store::open(Some(&cache)).unwrap();
        self.until("saved", |_| cache.pending().unwrap().is_empty())
            .await;
        let kept = cache.conflicts().unwrap();
        assert!(kept.is_empty(), "{kept:?}");
    }
    fn act(&mut self, a: Do) {
        self.ui.state.apply(Act::Wiki(a));
    }
    async fn open(&mut self, page: &str) {
        self.until(page, |s| s.db.page(page).is_some()).await;
        self.ui.state.apply(Act::OpenPage(page.into()));
        self.ui.frame(0.0);
    }
    /// Type at the end of a block.
    fn write(&mut self, block: usize, words: &str) {
        self.ui.update(|s, tx| {
            let id = s.wiki.ed.doc.blocks[block].id;
            let field = s.wiki.ed.field(id.into()).unwrap();
            field.set_caret(field.text.len());
            field.insert(words);
            s.wiki_typed(id.into(), tx);
        });
    }
    fn title(&mut self, words: &str) {
        self.ui.state.wiki.title = rune::TextEdit::new(words.to_string());
        self.ui.update(|s, tx| s.wiki_titled(tx));
    }
    fn md(&self) -> &str {
        let s = &self.ui.state;
        &s.db.page(&s.page).unwrap().md
    }
    async fn cut(&mut self) {
        let line = self.line.take().unwrap();
        line.abort();
        assert!(line.await.unwrap_err().is_cancelled());
    }
    async fn plug(&mut self, stack: &Stack) {
        self.line = Some(relay(&stack.origin, self.port).await.1);
    }
    async fn restart(&mut self) {
        let home = std::mem::replace(&mut self.home, Temp::new());
        self.ui.update(|s, tx| s.quit(tx));
        self.ui = Self::window(&self.login, &home);
        self.home = home;
        self.until("restart", |s| !s.db.me.is_empty()).await;
    }
}

const NASTY: &str = "---\nowner: ops\n---\n# Größe #\n\nEins  \nzwei\\\ndrei 🦀\n\n* a\n\t* b\n\n1) x\n1) y\n\n~~~js\n\n  a\t\n~~~\n\n|a|b|\n|-|:-:|\n|1|`x|\n\n> q\nlazy\n\n<!-- keep -->\n\n[1]: https://a.example \"t\"\n\n\n";

#[tokio::test]
async fn the_wiki_never_loses_a_word() {
    let stack = Stack::new().await;
    let (mut a, mut b) = tokio::join!(Box::pin(Device::new(&stack)), Box::pin(Device::new(&stack)));
    let page = async |slug: &str| {
        stack
            .op("page.get", json!({"ref": format!("wiki:{slug}")}))
            .await
    };

    // A new page takes its address from its first title.
    a.act(Do::New(None));
    a.title("Über Größe 🦀");
    a.write(0, "eins");
    a.saved().await;
    let slug = "ueber-groesse";
    assert_eq!(page(slug).await["title"], "Über Größe 🦀");
    b.open(slug).await;
    b.until("the text", |s| s.db.page(slug).unwrap().md == "eins")
        .await;

    // Another title leaves every byte of a page the app did not write.
    let old = page(slug).await;
    stack
        .op(
            "page.save",
            json!({"id": old["id"], "expected": old["rev"], "slug": slug, "title": "Doc",
                "markdown": NASTY, "purpose": "knowledge", "scope": "workspace"}),
        )
        .await;
    a.until("their text", |s| s.db.page(slug).unwrap().md == NASTY)
        .await;
    a.title("Dokument");
    a.saved().await;
    let now = page(slug).await;
    assert_eq!(
        (&now["title"], text(&now["markdown"])),
        (&json!("Dokument"), NASTY)
    );

    // Two people write in different places without a connection. Both stay.
    let text_of = "eins\n\nzwei\n\ndrei\n";
    let base = stack
        .op(
            "page.save",
            json!({"id": now["id"], "expected": now["rev"], "slug": slug, "title": "Dokument",
                "markdown": text_of, "purpose": "knowledge", "scope": "workspace"}),
        )
        .await;
    for d in [&mut a, &mut b] {
        d.until("the same page", |s| {
            let md = s.wiki.ed.doc.markdown();
            md == text_of && s.db.page(slug).unwrap().md == text_of
        })
        .await;
        d.cut().await;
    }
    a.write(0, " A");
    b.write(2, " B");
    for d in [&mut a, &mut b] {
        d.queue();
        d.until("offline", |s| s.offline && s.queued == 1).await;
    }
    // Nothing leaves without a connection, so it stays one save, however long that takes.
    for words in ["!", "?"] {
        a.write(0, words);
        a.queue();
        a.until("one save", |s| s.queued == 1 && s.offline).await;
    }
    a.plug(&stack).await;
    a.until("A is saved", |s| !s.offline && s.queued == 0).await;
    b.plug(&stack).await;
    let both = "eins A!?\n\nzwei\n\ndrei B\n";
    for d in [&mut a, &mut b] {
        d.until("both", |s| {
            s.queued == 0 && s.db.page(slug).unwrap().md == both && s.wiki.ed.doc.markdown() == both
        })
        .await;
        assert!(!d.ui.state.disputed());
    }
    assert_eq!(page(slug).await["markdown"], both);
    let rev = |v: &Value| text(&v["rev"]).parse::<u64>().unwrap();
    assert_eq!(rev(&page(slug).await), rev(&base["value"]) + 2);

    // The same line, twice. The first one is there, the second one waits, across a restart too.
    b.cut().await;
    a.write(1, " von A");
    a.saved().await;
    b.write(1, " von B");
    b.queue();
    b.until("offline", |s| s.offline && s.queued == 1).await;
    b.restart().await;
    b.plug(&stack).await;
    b.open(slug).await;
    b.until("two versions", |s| s.disputed()).await;
    let first = "eins A!?\n\nzwei von A\n\ndrei B\n";
    assert_eq!(page(slug).await["markdown"], first);
    b.restart().await;
    b.open(slug).await;
    b.until("still two versions", |s| s.disputed()).await;
    assert_eq!(b.md(), first);
    b.act(Do::Settle(0, Pick::Both));
    b.saved().await;
    let settled = page(slug).await;
    let settled = text(&settled["markdown"]);
    for words in ["eins A!?", "zwei von A", "zwei von B", "drei B"] {
        assert_eq!(settled.matches(words).count(), 1, "{settled}");
    }
    b.until("nothing waits", |s| s.kept().is_none() && !s.wiki_unsaved())
        .await;

    // Every version is still there, with who wrote it, and one click brings it back.
    b.act(Do::History);
    b.until("versions", |s| {
        s.wiki.history.as_ref().is_some_and(|h| h.list.len() >= 6)
    })
    .await;
    let list = b.ui.state.wiki.history.as_ref().unwrap().list.clone();
    let at = list.iter().position(|v| v.md == NASTY).unwrap();
    assert!(!list[at].who.is_empty() && list[at].who != "Someone");
    b.act(Do::Restore(at));
    b.saved().await;
    assert_eq!(page(slug).await["markdown"], NASTY);
    b.ui.state.undo(true);
    b.saved().await;
    assert_eq!(page(slug).await["markdown"], settled);

    // Below another page and into the archive, both with undo.
    b.act(Do::New(None));
    b.title("Team");
    b.saved().await;
    b.act(Do::Move(slug.into(), Some("team".into())));
    b.saved().await;
    let moved = "team/ueber-groesse";
    assert_eq!(page(moved).await["markdown"], settled);
    a.open(moved).await;
    assert_eq!(
        a.ui.state.db.page(moved).unwrap().parent.as_deref(),
        Some("team")
    );
    b.act(Do::Archive(moved.into()));
    b.saved().await;
    a.until("gone there too", |s| s.db.page(moved).is_none())
        .await;
    b.ui.state.undo(true);
    b.saved().await;
    assert_eq!(page(moved).await["markdown"], settled);
    a.open(moved).await;
    assert_eq!(a.md(), settled);

    // The address of an archived page is taken, and nobody has to know that.
    b.act(Do::Archive("team".into()));
    b.saved().await;
    b.act(Do::New(None));
    b.title("Team");
    b.write(0, "neu");
    b.saved().await;
    b.until("another address", |s| {
        s.page.starts_with("team-") && s.kept().is_none()
    })
    .await;
    let again = b.ui.state.page.clone();
    assert_eq!(page(&again).await["markdown"], "neu");
}
