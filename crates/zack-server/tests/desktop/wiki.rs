//! The wiki of the desktop app against a real server: two devices, no connection, the same line
//! written twice, a restart in between.
use super::*;
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
};
use zack_app::document::edit::Pick;
use zack_app::state::wiki::Do;
use zack_app::state::{Act, State};
use zack_app::{sync, views};
#[path = "wiki_model.rs"]
mod model;

/// What a line does with the requests that go over it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Through,
    /// The server gets the request, and its answer is lost.
    Mute,
    /// Somebody answers that this login is over.
    SignedOut,
}

/// Forwards bytes to the server until it is dropped, which cuts open connections too.
async fn relay(origin: &str, port: u16, how: Line) -> (u16, tokio::task::JoinHandle<()>) {
    let server = origin.trim_start_matches("http://").to_owned();
    let socket = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let mut open = JoinSet::new();
        loop {
            let (mut client, _) = socket.accept().await.unwrap();
            let server = server.clone();
            open.spawn(async move {
                if how == Line::Through {
                    let mut stream = TcpStream::connect(server).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut stream).await;
                    return;
                }
                let Some(asked) = request(&mut client).await else {
                    return;
                };
                if how == Line::Mute {
                    let mut stream = TcpStream::connect(server).await.unwrap();
                    stream.write_all(&asked).await.unwrap();
                    let _ = stream.read(&mut [0; 64]).await;
                    return;
                }
                let no = json!({"error": {"code": "unauthenticated", "message": "Signed out",
                    "next_step": "Sign in"}})
                .to_string();
                let head = "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json";
                let len = no.len();
                let answer =
                    format!("{head}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{no}");
                let _ = client.write_all(answer.as_bytes()).await;
            });
        }
    });
    (port, task)
}
/// One whole request.
async fn request(client: &mut TcpStream) -> Option<Vec<u8>> {
    let mut all = vec![];
    loop {
        let mut some = [0; 4096];
        let n = client.read(&mut some).await.ok().filter(|n| *n > 0)?;
        all.extend_from_slice(&some[..n]);
        let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&all[..end]).to_lowercase();
        let body = head.lines().find_map(|l| l.strip_prefix("content-length:"));
        let body = body.map_or(0, |n| n.trim().parse::<usize>().unwrap());
        if all.len() >= end + 4 + body {
            return Some(all);
        }
    }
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
        let (port, line) = relay(&stack.origin, 0, Line::Through).await;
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
        stored.expect("the queue does not answer");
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
        self.plug_in(stack, Line::Through).await;
    }
    /// Take another line, whatever the one before did.
    async fn plug_in(&mut self, stack: &Stack, how: Line) {
        if self.line.is_some() {
            self.cut().await;
        }
        self.line = Some(relay(&stack.origin, self.port, how).await.1);
    }
    async fn restart(&mut self) {
        let home = std::mem::replace(&mut self.home, Temp::new());
        self.queue();
        self.ui = Self::window(&self.login, &home);
        self.home = home;
        // Who is signed in is only known once the server answers. The pages are there without it.
        self.until("restart", |s| !s.db.pages.is_empty()).await;
    }
}

/// Another program writes a page, whatever stands there.
async fn overwrite(stack: &Stack, page: &Value, md: &str) {
    stack
        .op(
            "page.save",
            json!({"id": page["id"], "expected": page["rev"], "slug": page["slug"],
                "title": page["title"], "markdown": md, "purpose": "knowledge",
                "scope": "workspace"}),
        )
        .await;
}
async fn stored_rev(stack: &Stack, page: &Value) -> i64 {
    sqlx::query_scalar("SELECT rev FROM pages WHERE workspace_id=$1 AND id=$2::uuid")
        .bind(stack.ws)
        .bind(text(&page["id"]))
        .fetch_one(&stack.pool)
        .await
        .unwrap()
}

/// The reply to an archive is lost, and the window crashes before it could ask again. Taking the
/// archive back works all the same.
#[tokio::test]
async fn a_page_comes_back_although_the_reply_to_its_archive_was_lost() {
    let stack = Stack::new().await;
    for crash in [false, true] {
        let mut a = Box::pin(Device::new(&stack)).await;
        a.act(Do::New(None));
        let title = format!("Lost {crash}");
        a.title(&title);
        a.write(0, "eins");
        a.saved().await;
        let slug = a.ui.state.page.clone();
        let read = || stack.op("page.get", json!({"ref": format!("wiki:{slug}")}));
        let page = read().await;
        a.plug_in(&stack, Line::Mute).await;
        a.act(Do::Archive(slug.clone()));
        a.queue();
        let end = Instant::now() + Duration::from_secs(20);
        while stored_rev(&stack, &page).await == text(&page["rev"]).parse::<i64>().unwrap() {
            assert!(Instant::now() < end, "never archived");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        a.ui.state.undo(true);
        a.queue();
        if crash {
            let home = std::mem::replace(&mut a.home, Temp::new());
            a.ui = Device::window(&a.login, &home);
            a.home = home;
        }
        a.plug(&stack).await;
        a.saved().await;
        assert_eq!(read().await["markdown"], "eins", "crash: {crash}");
    }
}

/// To archive is no edit: it is about the page as the person saw it. When it is another one by now they
/// are asked, and see what is new. The same goes for taking back a page that somebody has filled.
#[tokio::test]
async fn nobody_archives_words_they_have_not_seen() {
    let stack = Stack::new().await;
    let mut a = Box::pin(Device::new(&stack)).await;
    let gone = async |page: &Value| -> bool {
        sqlx::query_scalar(
            "SELECT archived_at IS NOT NULL FROM pages WHERE workspace_id=$1 AND id=$2::uuid",
        )
        .bind(stack.ws)
        .bind(text(&page["id"]))
        .fetch_one(&stack.pool)
        .await
        .unwrap()
    };
    let read = async |slug: &str| {
        let page = json!({"ref": format!("wiki:{slug}")});
        stack.op("page.get", page).await
    };
    for (n, made) in [false, false, true].into_iter().enumerate() {
        a.act(Do::New(None));
        if !made {
            a.title(&format!("Seen {n}"));
            a.write(0, "eins");
        }
        a.saved().await;
        let slug = a.ui.state.page.clone();
        let page = read(&slug).await;
        a.cut().await;
        let new = "eins\n\nImportant brand new text";
        overwrite(&stack, &page, new).await;
        if made {
            a.ui.state.undo(true);
        } else {
            a.act(Do::Archive(slug.clone()));
        }
        a.until("away here", |s| s.db.page(&slug).is_none()).await;
        a.plug(&stack).await;
        a.saved().await;
        a.until("it is back", |s| {
            s.db.page(&slug).is_some_and(|p| p.md == new)
        })
        .await;
        a.open(&slug).await;
        assert!(a.ui.state.changed_page().is_some());
        a.ui.frame(0.0);
        let shown = |a: &Device, words: &str| {
            let all = a.ui.elements();
            all.iter().any(|e| e.text.as_deref() == Some(words))
        };
        assert!(shown(&a, "Important brand new text"));
        assert!(!gone(&page).await);
        a.ui.click_by_role("button", ["Archive anyway", "Keep the page"][n % 2]);
        a.saved().await;
        assert!(a.ui.state.changed_page().is_none());
        assert_eq!(gone(&page).await, n % 2 == 0);
    }
    // What the window wrote itself a moment ago is nothing new, whatever it has heard of that.
    a.act(Do::New(None));
    a.title("Own");
    a.write(0, "eins");
    a.saved().await;
    let page = read("own").await;
    a.write(0, " zwei");
    a.act(Do::Archive("own".into()));
    a.saved().await;
    assert!(gone(&page).await);
}
/// Put away and taken back before anybody heard of it: nothing happened to the page.
#[tokio::test]
async fn an_archive_that_never_left_changes_nothing() {
    let stack = Stack::new().await;
    let mut a = Box::pin(Device::new(&stack)).await;
    a.act(Do::New(None));
    a.title("Still here");
    a.write(0, "eins");
    a.saved().await;
    let read = || stack.op("page.get", json!({"ref": "wiki:still-here"}));
    a.cut().await;
    a.act(Do::Archive("still-here".into()));
    a.queue();
    overwrite(&stack, &read().await, "eins\n\nzwei\n\ndrei").await;
    a.ui.state.undo(true);
    a.open("still-here").await;
    a.write(0, " mine");
    a.queue();
    a.plug(&stack).await;
    // One wrote right beside the other, so both versions are there.
    a.until("a question", |s| s.disputed()).await;
    assert!(a.ui.state.changed_page().is_none());
    a.act(Do::Settle(0, Pick::Both));
    a.saved().await;
    let all = read().await;
    for words in ["eins mine", "zwei", "drei"] {
        assert_eq!(text(&all["markdown"]).matches(words).count(), 1, "{all}");
    }
}

/// My first save hangs without an answer, somebody else adds a paragraph, and I write on without
/// having seen it.
#[tokio::test]
async fn a_page_edited_twice_over_a_hidden_change_keeps_it() {
    let stack = Stack::new().await;
    let mut a = Box::pin(Device::new(&stack)).await;
    a.act(Do::New(None));
    a.title("Hidden");
    a.write(0, "First line");
    a.saved().await;
    let read = || stack.op("page.get", json!({"ref": "wiki:hidden"}));
    let start = "First line\n\nMiddle\n\nEnd";
    overwrite(&stack, &read().await, start).await;
    a.until("all of it", |s| s.wiki.ed.doc.markdown() == start)
        .await;
    a.cut().await;
    a.write(0, " mine");
    a.queue();
    a.until("offline", |s| s.offline && s.queued == 1).await;
    let theirs = "First line\n\nMiddle\n\nEnd\n\nTheir long paragraph";
    overwrite(&stack, &read().await, theirs).await;
    a.write(0, " and more");
    a.plug(&stack).await;
    a.saved().await;
    let all = "First line mine and more\n\nMiddle\n\nEnd\n\nTheir long paragraph";
    assert_eq!(text(&read().await["markdown"]).trim_end(), all);
}

/// Somebody brings a page back and does not know what the others wrote before it was put away.
/// Everything they wrote is there, and so is what was typed since.
#[tokio::test]
async fn a_page_that_comes_back_has_the_newest_text() {
    let stack = Stack::new().await;
    let mut a = Box::pin(Device::new(&stack)).await;
    let save = async |id: Id, rev: &str, slug: &str, title: &str, md: &str, archived: bool| {
        let page = json!({"id": id, "expected": rev, "slug": slug, "title": title, "markdown": md,
            "purpose": "knowledge", "scope": "workspace", "archived": archived});
        stack.op("page.save", page).await
    };
    let new = "eins\n\nzwei NEW\n";
    for (n, typed) in [false, true].into_iter().enumerate() {
        let (id, slug) = (Id::new_v4(), format!("back-{n}"));
        save(id, "0", &slug, "Old", "eins\n\nzwei\n", false).await;
        a.open(&slug).await;
        // Put away, and somebody else had it back, wrote in it and put it away again.
        a.act(Do::Archive(slug.clone()));
        a.saved().await;
        save(id, "2", &slug, "Old", "", false).await;
        save(id, "3", &slug, "Updated", new, false).await;
        save(id, "4", &slug, "Updated", new, true).await;
        a.until("gone", |s| s.db.page(&slug).is_none()).await;
        a.cut().await;
        a.ui.state.undo(true);
        if typed {
            a.open(&slug).await;
            a.write(0, " mine");
        }
        a.plug(&stack).await;
        a.saved().await;
        let md = if typed {
            "eins mine\n\nzwei NEW\n"
        } else {
            new
        };
        let page = stack
            .op("page.get", json!({"ref": format!("page:{id}")}))
            .await;
        assert_eq!(
            (&page["title"], &page["markdown"]),
            (&json!("Updated"), &json!(md)),
            "{n}"
        );
        a.until("the newest text", |s| {
            s.db.page(&slug)
                .is_some_and(|p| p.md == md && p.name == "Updated")
        })
        .await;
    }
}

/// An old version comes back while somebody else writes in another paragraph. Their words stay.
#[tokio::test]
async fn an_old_version_goes_over_nothing_somebody_just_wrote() {
    let stack = Stack::new().await;
    let mut a = Box::pin(Device::new(&stack)).await;
    a.act(Do::New(None));
    a.title("Versions");
    a.write(0, "eins");
    a.saved().await;
    let read = || stack.op("page.get", json!({"ref": "wiki:versions"}));
    overwrite(&stack, &read().await, "eins\n\nzwei\n").await;
    overwrite(&stack, &read().await, "eins A\n\nzwei\n").await;
    a.until("their text", |s| {
        s.db.page("versions")
            .is_some_and(|p| p.md.starts_with("eins A"))
    })
    .await;
    a.ui.frame(0.0);
    a.act(Do::History);
    a.until("versions", |s| {
        s.wiki.history.as_ref().is_some_and(|h| h.list.len() >= 3)
    })
    .await;
    a.cut().await;
    overwrite(&stack, &read().await, "eins A\n\nzwei NEW\n").await;
    let list = &a.ui.state.wiki.history.as_ref().unwrap().list;
    let at = list.iter().position(|v| v.md == "eins\n\nzwei\n").unwrap();
    a.act(Do::Restore(at));
    a.plug(&stack).await;
    a.saved().await;
    assert_eq!(read().await["markdown"], "eins\n\nzwei NEW\n");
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
