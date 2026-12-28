//! Order, saved views and the archive between two windows, against the real server.
use super::contacts::{until, window};
use super::writes::relay;
use super::*;
use zack_app::actions::{self, On};
use zack_app::model::Filter;
use zack_app::state::lists::{Do, Over};
use zack_app::state::{Act, Screen, State};
use zack_app::sync;

type Window = rune::Runtime<State>;

fn titles(s: &State) -> Vec<&str> {
    s.ordered().into_iter().map(|i| i.title.as_str()).collect()
}
fn id(s: &State, title: &str) -> String {
    let i = s.db.issues.iter().find(|i| i.title == title);
    i.unwrap_or_else(|| panic!("no {title}")).id.clone()
}
/// What a drop above `below` does.
fn above(s: &mut State, title: &str, below: &str) {
    let over = Over::Issue(id(s, below), false);
    let aim = s.aim(&[id(s, title)], &over).expect("a place");
    s.apply(aim.act);
}
fn act(s: &State, on: &On, id: &str) -> Act {
    let rows = actions::rows(s, on);
    let row = rows.into_iter().find(|r| r.id == id);
    row.unwrap_or_else(|| panic!("no {id}")).act
}
async fn five(stack: &Stack) {
    for title in ["A", "B", "C", "D", "E"] {
        stack.issue(title).await;
    }
}
async fn open(ui: &mut Window) {
    until(ui, "five issues", async |s| {
        s.db.issues.len() == 5 && s.db.issues.iter().all(|i| i.remote.is_some())
    })
    .await;
    ui.state.apply(Act::Go(Screen::Issues));
}
/// Both windows show the same order, and nothing waits any more.
async fn agree(stack: &Stack, one: &mut Window, two: &mut Window, rows: usize) -> Vec<String> {
    const STORED: &str = "SELECT title FROM issues WHERE workspace_id=$1 AND archived_at IS NULL \
         ORDER BY array_position(ARRAY['urgent','high','medium','low','none'],priority),position,number";
    for _ in 0..3 {
        for ui in [&mut *one, &mut *two] {
            until(ui, "everything sent", async |s| s.queued == 0).await;
        }
    }
    let stored: Vec<String> = sqlx::query_scalar(STORED)
        .bind(stack.ws)
        .fetch_all(&stack.pool)
        .await
        .unwrap();
    assert_eq!(stored.len(), rows);
    for ui in [one, two] {
        until(ui, "the stored order", async |s| titles(s) == stored).await;
    }
    stored
}

#[tokio::test]
#[ignore = "needs position and archive on the server, #62"]
async fn two_windows_reorder_at_once_and_agree() {
    let stack = Stack::new().await;
    five(&stack).await;
    let (here, there) = (Temp::new(), Temp::new());
    let mut one = window(&stack, &here).await;
    let mut two = window(&stack, &there).await;
    open(&mut one).await;
    open(&mut two).await;
    assert_eq!(titles(&one.state), ["A", "B", "C", "D", "E"]);
    // The same gap, before either hears of the other.
    above(&mut one.state, "D", "B");
    above(&mut two.state, "E", "B");
    let order = agree(&stack, &mut one, &mut two, 5).await;
    let at = |t: &str| order.iter().position(|x| x == t).unwrap();
    assert!(at("A") < at("D") && at("D") < at("B"), "{order:?}");
    assert!(at("A") < at("E") && at("E") < at("B"), "{order:?}");
    // The same issue to two places: the later one counts, on both.
    above(&mut one.state, "C", "A");
    above(&mut two.state, "C", "D");
    agree(&stack, &mut one, &mut two, 5).await;
}

/// The middle of the same gap over and over. The server spreads the numbers when no room is left.
#[tokio::test]
#[ignore = "needs position and archive on the server, #62"]
async fn the_order_holds_when_a_gap_is_used_up() {
    let stack = Stack::new().await;
    five(&stack).await;
    let home = Temp::new();
    let mut ui = window(&stack, &home).await;
    open(&mut ui).await;
    for n in 0..60 {
        let mover = if n % 2 == 0 { "D" } else { "E" };
        above(&mut ui.state, mover, "B");
        until(&mut ui, "the step", async |s| s.queued == 0).await;
        let now = titles(&ui.state);
        let at = now.iter().position(|x| *x == "B").unwrap();
        assert_eq!(now[at - 1], mover, "step {n}: {now:?}");
    }
}

#[tokio::test]
#[ignore = "needs position and archive on the server, #62"]
async fn an_order_made_offline_arrives() {
    let stack = Stack::new().await;
    five(&stack).await;
    let (key, tokens) = stack.desktop().await;
    let (port, wire) = relay(&stack.origin, 0).await;
    let login = sync::Login {
        origin: format!("http://127.0.0.1:{port}"),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let home = Temp::new();
    let handle = sync::start(login, Some(home.0.join("db")), || {}).unwrap();
    let mut ui = Window::new(
        State::live(handle),
        zack_app::views::view,
        (1440., 900.),
        rune::Env::new(true, 1.),
    );
    open(&mut ui).await;
    wire.abort();
    let _ = wire.await;
    above(&mut ui.state, "E", "A");
    above(&mut ui.state, "C", "A");
    until(&mut ui, "two waiting", async |s| s.queued == 2).await;
    assert_eq!(titles(&ui.state), ["E", "C", "A", "B", "D"]);
    let (_, _wire) = relay(&stack.origin, port).await;
    let there = Temp::new();
    let mut other = window(&stack, &there).await;
    open(&mut other).await;
    let order = agree(&stack, &mut ui, &mut other, 5).await;
    assert_eq!(order, ["E", "C", "A", "B", "D"]);
}

/// Signs a second person in and returns the cookie of their browser.
async fn second(stack: &Stack) -> String {
    const EMAIL: &str = "nils@example.test";
    sqlx::query(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
         VALUES($1,'nils','nils','human','member',$2)",
    )
    .bind(stack.ws)
    .bind(EMAIL)
    .execute(&stack.pool)
    .await
    .unwrap();
    let ask = json!({ "email": EMAIL }).to_string();
    let sent = stack.post("/api/auth/email", JSON, ask).await.is(200);
    let code = seen(&stack.log, "the sign-in code", |log| {
        after(log, &format!("Sign-in code for {EMAIL}: "))
    })
    .await;
    let answer = json!({ "challenge_id": sent.json()["challenge_id"], "code": code });
    let done = stack.post("/api/auth/verify", JSON, answer.to_string());
    done.await.is(200).cookie
}

#[tokio::test]
#[ignore = "needs position and archive on the server, #62"]
async fn a_view_changes_for_everyone_or_only_for_its_owner() {
    let mut stack = Stack::new().await;
    five(&stack).await;
    let (here, there) = (Temp::new(), Temp::new());
    let mut mine = window(&stack, &here).await;
    let cookie = second(&stack).await;
    let first = std::mem::replace(&mut stack.cookie, cookie);
    let mut other = window(&stack, &there).await;
    stack.cookie = first;
    open(&mut mine).await;
    open(&mut other).await;

    let high = Filter {
        high: true,
        ..Filter::default()
    };
    mine.state.apply(Act::SetFilter(high.clone()));
    mine.state.apply(Act::Lists(Do::Name(None)));
    mine.state.lists.name.text = "Hot".into();
    mine.state.apply(Act::Lists(Do::Named));
    let id = mine.state.view.clone();
    let named = async |ui: &mut Window, name: &str| {
        until(ui, name, async |s| {
            s.queued == 0
                && s.saved(&id)
                    .is_some_and(|v| v.name == name && v.remote.is_some())
        })
        .await;
    };
    let gone = async |ui: &mut Window, what: &str| {
        until(ui, what, async |s| s.saved(&id).is_none()).await;
    };
    named(&mut mine, "Hot").await;
    named(&mut other, "Hot").await;
    let on = On::View(id.clone());

    let rename = act(&mine.state, &on, "view.rename");
    mine.state.apply(rename);
    mine.state.lists.name.text = "Hotter".into();
    mine.state.apply(Act::Lists(Do::Named));
    named(&mut mine, "Hotter").await;
    named(&mut other, "Hotter").await;
    mine.state.apply(Act::Undo { sure: false });
    named(&mut mine, "Hot").await;
    named(&mut other, "Hot").await;

    let only_me = act(&mine.state, &on, "view.private");
    mine.state.apply(only_me);
    gone(&mut other, "a view of my own").await;
    assert!(mine.state.saved(&id).unwrap().private);
    mine.state.apply(Act::Undo { sure: false });
    named(&mut other, "Hot").await;

    mine.state.apply(Act::View(id.clone()));
    mine.state.apply(Act::SetFilter(Filter {
        agent: Some(false),
        ..high.clone()
    }));
    let update = act(&mine.state, &on, "view.update");
    mine.state.apply(update);
    until(&mut other, "the new filter", async |s| {
        s.saved(&id).is_some_and(|v| v.filter.agent == Some(false))
    })
    .await;
    until(&mut mine, "the receipt", async |s| s.queued == 0).await;
    mine.state.apply(Act::Undo { sure: false });
    until(&mut other, "the old filter", async |s| {
        s.saved(&id).is_some_and(|v| v.filter == high)
    })
    .await;

    until(&mut mine, "the old filter here", async |s| {
        s.queued == 0 && s.saved(&id).is_some_and(|v| v.filter == high)
    })
    .await;
    let archive = act(&mine.state, &on, "view.archive");
    mine.state.apply(archive);
    gone(&mut other, "an archived view").await;
    mine.state.apply(Act::Undo { sure: false });
    named(&mut other, "Hot").await;
}

#[tokio::test]
#[ignore = "needs position and archive on the server, #62"]
async fn an_archived_issue_comes_back_from_its_list() {
    let stack = Stack::new().await;
    five(&stack).await;
    let home = Temp::new();
    let mut ui = window(&stack, &home).await;
    open(&mut ui).await;
    let away = ui.state.db.issue(&id(&ui.state, "B")).unwrap();
    let remote = away.remote.clone().unwrap();
    let input = json!({"id": remote.id, "expected": remote.rev, "patch": {"archived": true}});
    stack.op("issue.update", input).await;
    until(&mut ui, "four left", async |s| s.db.issues.len() == 4).await;

    let list = act(&ui.state, &On::Nothing, "issues.archived");
    ui.state.apply(list);
    until(
        &mut ui,
        "the archive",
        async |s| matches!(s.archived(), Some(Ok(l)) if l.len() == 1),
    )
    .await;
    let gone = ui.state.archived().unwrap().unwrap().remove(0);
    assert_eq!((gone.title.as_str(), gone.number.as_str()), ("B", "Z-2"));
    ui.state
        .apply(Act::Lists(Do::Restore(gone.remote, gone.number)));
    assert!(ui.state.archived().unwrap().unwrap().is_empty());
    until(&mut ui, "five again", async |s| {
        s.db.issues.len() == 5 && s.queued == 0
    })
    .await;
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "away again", async |s| s.db.issues.len() == 4).await;
}
