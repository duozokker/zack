//! What the one line and the New issue dialog write, against the real server.
use super::contacts::until;
use super::*;
use chrono::{Days, Local};
use tokio::net::{TcpListener, TcpStream};
use zack_app::{
    state::{Act, Overlay, State, capture::Do},
    sync, views,
};

/// A wire to the server that can be cut.
async fn wire(origin: &str, port: u16) -> (u16, tokio::task::JoinHandle<()>) {
    let address = origin.trim_start_matches("http://").to_owned();
    let socket = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let mut open = JoinSet::new();
        loop {
            let (mut client, _) = socket.accept().await.unwrap();
            let server = address.clone();
            open.spawn(async move {
                let mut stream = TcpStream::connect(server).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut client, &mut stream).await;
            });
        }
    });
    (port, task)
}

#[tokio::test]
async fn a_line_typed_offline_becomes_exactly_one_issue_after_a_restart() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let (key, tokens) = stack.desktop().await;
    let (port, cable) = wire(&stack.origin, 0).await;
    let window = || {
        let login = sync::Login {
            origin: format!("http://127.0.0.1:{port}"),
            token: text(&tokens["access_token"]).into(),
            key: Some(key.clone()),
            profile: None,
        };
        let handle = sync::start(login, Some(home.0.join("replica.sqlite3")), || {}).unwrap();
        rune::Runtime::new(
            State::live(handle),
            views::view,
            (1440., 900.),
            rune::Env::new(true, 1.),
        )
    };
    let mut ui = window();
    until(&mut ui, "the workspace", async |s| !s.db.me.is_empty()).await;
    cable.abort();
    assert!(cable.await.unwrap_err().is_cancelled());

    ui.state.apply(Act::Capture(Do::Open));
    ui.state.capture.text.text = "Call the printer tomorrow".into();
    ui.state.apply(Act::Capture(Do::Save));
    until(&mut ui, "the line in the queue", async |s| {
        s.offline && s.queued == 1
    })
    .await;
    drop(ui);

    let (_, cable) = wire(&stack.origin, port).await;
    let mut ui = window();
    const MADE: &str = "SELECT count(*) FROM issues WHERE workspace_id=$1";
    until(&mut ui, "the issue on the server", async |s| {
        !s.offline && s.queued == 0 && stack.count(MADE).await == 1
    })
    .await;
    let tomorrow = Local::now().date_naive().checked_add_days(Days::new(1));
    let got = stack.op("issue.get", json!({"ref": "Z-1"})).await;
    assert_eq!(got["title"], "Call the printer", "{got}");
    assert_eq!(got["scope"], "private", "{got}");
    assert_eq!(got["due_on"], json!(tomorrow), "{got}");
    assert_eq!(stack.count(MADE).await, 1);
    cable.abort();
}

#[tokio::test]
async fn the_server_takes_every_new_field_of_the_dialog_and_a_new_collection() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let label = Id::new_v4();
    stack
        .op(
            "label.save",
            json!({"id": label, "expected": "0", "name": "Bug", "color": "#6B84A8"}),
        )
        .await;
    let mut ui = super::contacts::window(&stack, &home).await;
    until(&mut ui, "the label", async |s| {
        s.db.label_ids.contains_key("Bug") && !s.db.me.is_empty()
    })
    .await;
    let day = chrono::NaiveDate::from_ymd_opt(2030, 5, 6);
    ui.state.apply(Act::New("Private thing".into()));
    for act in [Do::Private, Do::Day(day), Do::Label("Bug".into())] {
        ui.state.apply(Act::Capture(act));
    }
    ui.state.apply(Act::Create);
    const MADE: &str = "SELECT count(*) FROM issues WHERE workspace_id=$1";
    until(&mut ui, "the issue", async |_| stack.count(MADE).await == 1).await;
    let got = stack.op("issue.get", json!({"ref": "Z-1"})).await;
    assert_eq!(got["scope"], "private", "{got}");
    assert_eq!(got["due_on"], "2030-05-06", "{got}");
    assert_eq!(got["labels"], json!([label]), "{got}");

    ui.state.apply(Act::AddKey);
    ui.state.apply(Act::Capture(Do::NewCollection));
    ui.state.capture.collection.as_mut().unwrap().text = "Deploy keys".into();
    ui.state.apply(Act::Capture(Do::CreateCollection));
    const KEPT: &str =
        "SELECT count(*) FROM key_collections WHERE workspace_id=$1 AND slug='deploy-keys'";
    until(&mut ui, "the collection", async |_| {
        stack.count(KEPT).await == 1
    })
    .await;
}

#[tokio::test]
async fn a_refused_draft_is_sent_again_with_the_same_audience() {
    let stack = Stack::new().await;
    let home = Temp::new();
    let mut ui = super::contacts::window(&stack, &home).await;
    until(&mut ui, "the workspace", async |s| !s.db.me.is_empty()).await;
    const MADE: &str = "SELECT count(*) FROM issues WHERE workspace_id=$1";
    let day = chrono::NaiveDate::from_ymd_opt(2030, 5, 6);
    // The server takes titles of up to 180 letters.
    let long = format!("{} friday", "x".repeat(200));
    for (n, private) in [(1, true), (2, false)] {
        ui.state.apply(Act::New(long.clone()));
        if private {
            ui.state.apply(Act::Capture(Do::Private));
            ui.state.apply(Act::Capture(Do::NoDay));
        } else {
            ui.state.apply(Act::Capture(Do::Day(day)));
        }
        ui.state.apply(Act::Create);
        until(&mut ui, "the draft back", async |s| {
            matches!(s.ov, Some(Overlay::NewIssue))
        })
        .await;
        assert_eq!(
            (ui.state.draft.private, ui.state.draft.ask),
            (private, false)
        );
        ui.state.draft.title.text = "Lock the door friday".into();
        ui.state.apply(Act::Create);
        until(&mut ui, "the issue", async |_| stack.count(MADE).await == n).await;
        let got = stack
            .op("issue.get", json!({"ref": format!("Z-{n}")}))
            .await;
        let scope = if private { "private" } else { "workspace" };
        assert_eq!(got["scope"], scope, "{got}");
        let due = day.filter(|_| !private);
        assert_eq!(got["due_on"], json!(due), "{got}");
    }
}
