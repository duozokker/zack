//! Exercise reply loss and version skew without imitating any Zack operation.
use super::*;
use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
};

#[derive(Default)]
struct Faults {
    // Drop replies *after* the real server stores the writes.
    lose_comment: bool,
    lose_answer: bool,
    answer_posts: usize,
    cut_comment: bool,
    lose_priority: bool,
    block_updates: bool,
    legacy_pages: bool,
    block: Option<&'static str>,
    /// Pulls fail, and a single page can be read all the same.
    single_pages: bool,
    lose_titles: bool,
    pause: Option<(&'static str, Arc<tokio::sync::Notify>)>,
    page_posts: usize,
    note_bases: Vec<String>,
    hold_updates: Option<Arc<tokio::sync::Notify>>,
    hold_pull: Option<Arc<tokio::sync::Notify>>,
    waiting: usize,
    cut_snapshot: bool,
    snapshot_cuts: usize,
    attempts: Vec<(String, Bytes, String)>,
    vault_reads: usize,
    lose_page: bool,
}

async fn intercept(stack: &Stack) -> (sync::Login, Arc<Mutex<Faults>>) {
    let (key, tokens) = stack.desktop().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let login = sync::Login {
        origin: format!("http://{}", listener.local_addr().unwrap()),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let faults = Arc::new(Mutex::new(Faults::default()));
    let rules = faults.clone();
    let origin = stack.origin.clone();
    let client = reqwest::Client::new();
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let (origin, client, rules) = (origin.clone(), client.clone(), rules.clone());
            async move {
                let path = uri.path();
                // The test must not need a hint to send a deferred inverse.
                if path.ends_with("/stream") {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                if path.ends_with("/key.list") {
                    rules.lock().unwrap().vault_reads += 1;
                    return StatusCode::FORBIDDEN.into_response();
                }
                if path.ends_with("/issue.update") && rules.lock().unwrap().block_updates {
                    return StatusCode::FORBIDDEN.into_response();
                }
                let hold = {
                    let mut r = rules.lock().unwrap();
                    if path.ends_with("/request.answer") {
                        r.answer_posts += 1;
                    }
                    if path.ends_with("/page.save") {
                        r.page_posts += 1;
                    }
                    if path.ends_with("/note.save") {
                        let input: zack_proto::NoteSaveInput =
                            serde_json::from_slice(&body).unwrap();
                        r.note_bases.push(input.expected.to_string());
                    }
                    // Without a pull nobody reads a single page either.
                    if r.block.is_some_and(|op| {
                        path.ends_with(op)
                            || op == "/sync" && !r.single_pages && path.ends_with("/page.get")
                    }) {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                    if r.cut_snapshot
                        && path.ends_with("/sync")
                        && uri.query().is_some_and(|q| q.starts_with("since=0&"))
                    {
                        r.snapshot_cuts += 1;
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                    if let Some((point, gate)) = r.pause.clone()
                        && uri
                            .path_and_query()
                            .is_some_and(|s| s.as_str().contains(point))
                    {
                        r.waiting += 1;
                        Some(gate)
                    } else if path.ends_with("/sync") && r.hold_pull.is_some() {
                        r.waiting += 1;
                        r.hold_pull.clone()
                    } else if path.ends_with("/issue.update") && r.hold_updates.is_some() {
                        r.waiting += 1;
                        r.hold_updates.clone()
                    } else {
                        None
                    }
                };
                if let Some(hold) = hold {
                    hold.notified().await;
                    if path.ends_with("/key.set")
                        || rules
                            .lock()
                            .unwrap()
                            .block
                            .is_some_and(|op| path.ends_with(op))
                    {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                }
                let response = client
                    .request(method, format!("{origin}{uri}"))
                    .headers(headers.clone())
                    .body(body.clone())
                    .send()
                    .await
                    .unwrap();
                let status = response.status();
                let mut value = response.json::<Value>().await.unwrap();
                if path.ends_with("/sync") && status.is_success() {
                    // Verify our server before exercising a newer server's additions.
                    serde_json::from_value::<zack_proto::SyncPage>(value.clone()).unwrap();
                    if rules.lock().unwrap().legacy_pages {
                        value.as_object_mut().unwrap().remove("restores");
                    }
                    let row =
                        json!({"kind":"future_object","id":"other-format","rev":"1","data":{}});
                    if let Some(rows) = value["objects"].as_array_mut() {
                        rows[0]["data"]["extra"] = json!(true);
                        rows.push(row);
                    } else if let Some(frame) =
                        value["frames"].as_array_mut().and_then(|f| f.first_mut())
                    {
                        frame["changes"].as_array_mut().unwrap().extend([
                            json!({"type":"upsert","row":row}),
                            json!({"type":"touch"}),
                            json!({"type":"remove","kind":"future_object","id":"other-format"}),
                        ]);
                    }
                }
                if let Some(name) = path.strip_prefix("/api/v1/op/")
                    && status == StatusCode::OK
                {
                    assert!(
                        (zack_proto::operation(name).unwrap().accepts_reply)(&value),
                        "{name}"
                    );
                }
                if path.ends_with("/page.save") {
                    let pause = {
                        let mut r = rules.lock().unwrap();
                        if let Some(("answer", gate)) = r.pause.clone() {
                            r.waiting += 1;
                            Some(gate)
                        } else {
                            None
                        }
                    };
                    if let Some(gate) = pause {
                        gate.notified().await;
                    }
                }
                if path.ends_with("/issue.comment")
                    && std::mem::take(&mut rules.lock().unwrap().cut_comment)
                {
                    // Hold back even the headers until the relay cuts the connection.
                    return std::future::pending().await;
                }
                let mut r = rules.lock().unwrap();
                if path.ends_with("/page.save") && std::mem::take(&mut r.lose_page) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if path.ends_with("/request.answer") && r.lose_answer && status == StatusCode::OK {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                if path.ends_with("/issue.comment") && std::mem::take(&mut r.lose_comment) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if path.ends_with("/issue.update") {
                    if r.lose_titles && status == StatusCode::OK {
                        return StatusCode::BAD_GATEWAY.into_response();
                    }
                    if serde_json::from_slice::<Value>(&body).unwrap()["patch"]["priority"]
                        == "high"
                    {
                        r.attempts.push((
                            headers["idempotency-key"].to_str().unwrap().into(),
                            body,
                            headers["if-zack-restore"].to_str().unwrap().into(),
                        ));
                        if std::mem::take(&mut r.lose_priority) {
                            return StatusCode::BAD_GATEWAY.into_response();
                        }
                    }
                    if value.get("data").is_some() {
                        value["data"]["value"]["estimate"] = json!(3);
                    } else {
                        value["error"]["docs"] = json!("new");
                    }
                }
                Response::builder()
                    .status(status)
                    .body(Body::from(value.to_string()))
                    .unwrap()
            }
        },
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (login, faults)
}

#[tokio::test]
async fn lost_replies_keep_the_payload_and_undo_the_stored_comment() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let home = Temp::new();
    let file = home.0.join("db");
    let (mut login, faults) = intercept(&stack).await;
    let upstream = login.origin.clone();
    let (port, proxy) = relay(&upstream, 0).await;
    login.origin = format!("http://127.0.0.1:{port}");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    faults.lock().unwrap().lose_priority = true;
    for priority in [4, 3] {
        ui.state.apply(Act::Priority(vec!["Z-1".into()], priority));
    }
    until(&mut ui, "retry", |s| {
        faults.lock().unwrap().attempts.len() >= 2 && s.queued == 0 && !s.offline
    })
    .await;
    {
        let r = faults.lock().unwrap();
        assert_eq!(r.attempts.len(), 2);
        assert_eq!(r.attempts[0], r.attempts[1]);
        assert_eq!(r.attempts[0].2, "0");
        assert_eq!(
            serde_json::from_slice::<Value>(&r.attempts[0].1).unwrap()["expected"],
            "2"
        );
    }
    faults.lock().unwrap().lose_comment = true;
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.comment.text = "Cancelled".into();
    ui.state.apply(Act::Comment);
    until(&mut ui, "lost reply", |s| s.offline && s.queued == 1).await;
    assert_eq!(ui.state.db.issue("Z-1").unwrap().act.len(), 1);
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "inverse without a stream hint", |s| {
        !s.offline && s.queued == 0 && s.toast.as_ref().is_some_and(|t| t.text == "Undone")
    })
    .await;
    let issue = stack.op("issue.get", json!({"ref":"Z-1"})).await;
    assert_eq!(issue["comments"]["items"], json!([]));
    assert_eq!(issue["priority"], "high");

    faults.lock().unwrap().cut_comment = true;
    ui.state.comment.text = "Cut before headers".into();
    ui.state.apply(Act::Comment);
    until(&mut ui, "stored before cut", |_| {
        !faults.lock().unwrap().cut_comment
    })
    .await;
    proxy.abort();
    assert!(proxy.await.unwrap_err().is_cancelled());
    until(&mut ui, "cut connection", |s| s.offline && s.queued == 1).await;
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "undo while disconnected", |s| {
        s.toast
            .as_ref()
            .is_some_and(|t| t.text == "Undo queued" || t.text.contains("cancelled"))
    })
    .await;
    assert_eq!(ui.state.toast.as_ref().unwrap().text, "Undo queued");
    let (_, proxy) = relay(&upstream, port).await;
    until(&mut ui, "undo after reconnect", |s| {
        !s.offline && s.queued == 0 && s.toast.as_ref().is_some_and(|t| t.text == "Undone")
    })
    .await;
    let issue = stack.op("issue.get", json!({"ref":"Z-1"})).await;
    assert_eq!(issue["comments"]["items"], json!([]));
    proxy.abort();
}

#[tokio::test]
async fn conflicts_wait_for_the_draft_and_survive_restart() {
    let stack = Stack::new().await;
    for t in ["One", "Two"] {
        stack.issue(t).await;
    }
    let home = Temp::new();
    let file = home.0.join("db");
    let (login, _) = intercept(&stack).await;
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    for id in ["Z-1", "Z-2"] {
        ui.state.apply(Act::Open(id.into()));
        ui.state.title_edit.text = format!("Mine {id}");
        let b = ui.state.db.issue(id).unwrap().remote.clone().unwrap();
        stack
            .op(
                "issue.update",
                json!({"id":b.id,"expected":b.rev,"patch":{"title":format!("Theirs {id}")}}),
            )
            .await;
        ui.state.apply(Act::Close);
    }
    ui.state.apply(Act::New("Unfinished".into()));
    let cache = Store::open(Some(&file)).unwrap();
    until(&mut ui, "both conflicts", |s| {
        cache.conflicts().unwrap().len() == 2 && s.db.issue("Z-2").unwrap().title == "Theirs Z-2"
    })
    .await;
    assert!(matches!(ui.state.ov, Some(Overlay::NewIssue)));
    assert_eq!(ui.state.draft.title.text, "Unfinished");
    ui.state.apply(Act::CloseOverlay);
    // The disk knows of a conflict a moment before the window does.
    until(&mut ui, "comparison", |s| {
        matches!(s.ov, Some(Overlay::Conflict(_)))
    })
    .await;
    let first = match &ui.state.ov {
        Some(Overlay::Conflict(p)) => p.key.clone(),
        _ => panic!("missing conflict"),
    };
    ui.state.apply(Act::CloseOverlay);
    assert_eq!(ui.state.toast.as_ref().unwrap().act, ToastAct::Undo);
    ui.state.apply(Act::Undo { sure: true });
    assert!(matches!(&ui.state.ov,Some(Overlay::Conflict(p)) if p.key==first));
    ui.state.apply(Act::CloseOverlay);
    until(&mut ui, "one remaining", |_| {
        cache.conflicts().unwrap().len() == 1
    })
    .await;
    drop(ui);
    let mut ui = window(&login, &file);
    until(
        &mut ui,
        "restored comparison",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.key!=first),
    )
    .await;
}

#[tokio::test]
async fn vault_refusal_does_not_lock_issues_or_poll_on_every_edit() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let me = stack.op("prime", json!({})).await["actor"].clone();
    stack.op("key.collection",json!({"id":Id::new_v4(),"expected":"0","slug":"ci","purpose":"Builds","visible_to":[me],"writers":[me],"approvers":[me]})).await;
    let home = Temp::new();
    let (login, rules) = intercept(&stack).await;
    let mut ui = window(&login, &home.0.join("db"));
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    let reads = rules.lock().unwrap().vault_reads;
    ui.state.apply(Act::Priority(vec!["Z-1".into()], 4));
    until(&mut ui, "acknowledged edit", |s| {
        s.db.issue("Z-1").unwrap().remote.as_ref().unwrap().rev == "2"
    })
    .await;
    assert_eq!(rules.lock().unwrap().vault_reads, reads);
    ui.state.apply(Act::OpenVault);
    until(&mut ui, "vault warning", |s| {
        s.vault_unavailable && rules.lock().unwrap().vault_reads > reads
    })
    .await;
    assert!(ui.state.locked.is_none());
}

#[tokio::test]
async fn refused_comments_return_to_their_issue_and_local_undo_preserves_sync() {
    let stack = Stack::new().await;
    let issue = stack.issue("Alpha").await;
    let home = Temp::new();
    let (key, tokens) = stack.desktop().await;
    let login = sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let mut ui = window(&login, &home.0.join("db"));
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    ui.state.apply(Act::Wiki(Do::New(None)));
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":issue["rev"],"patch":{"title":"Newer"}}),
        )
        .await;
    until(&mut ui, "foreign title", |s| {
        s.db.issue("Z-1").unwrap().title == "Newer"
    })
    .await;
    ui.state.apply(Act::Undo { sure: false });
    assert_eq!(ui.state.db.issue("Z-1").unwrap().title, "Newer");
    ui.state.apply(Act::Open("Z-1".into()));
    for text in ["a", "b"] {
        ui.state.comment.text = text.repeat(20000);
        ui.state.apply(Act::Comment);
    }
    until(&mut ui, "both returned", |s| {
        s.toast
            .as_ref()
            .is_some_and(|t| t.text.contains("2 comments"))
    })
    .await;
    assert_eq!(ui.state.comment.text, "a".repeat(20000));
    let ToastAct::Comment(id) = ui.state.toast.as_ref().unwrap().act.clone() else {
        panic!("missing comment link")
    };
    ui.state.apply(Act::Close);
    ui.update(|s, tx| s.run(Act::EditComment(id), tx));
    ui.frame(0.);
    ui.frame(0.1);
    ui.update(|_, tx| assert!(tx.text_focused()));
    assert_eq!(ui.state.comment.text, "a".repeat(20000));
    ui.state.comment.text = "Edited".into();
    ui.state.apply(Act::Comment);
    until(&mut ui, "next comment", |s| {
        s.comment.text == "b".repeat(20000)
    })
    .await;
}

#[tokio::test]
async fn undo_of_a_creation_with_a_later_comment_reports_refusal() {
    let stack = Stack::new().await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| !s.db.me.is_empty()).await;
    ui.state.apply(Act::New("With comments".into()));
    write(&stack, &mut ui, &file, Act::Create).await;
    let issue = ui.state.db.issue("Z-1").unwrap().remote.clone().unwrap();
    stack
        .op(
            "issue.comment",
            json!({"id":Id::new_v4(),"issue":issue.id,"body":"Later"}),
        )
        .await;
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "dependent undo", |s| {
        s.toast
            .as_ref()
            .is_some_and(|t| t.text.starts_with("Could not undo"))
    })
    .await;
    ui.state.toast = None;
    check(&stack, &mut ui, "issue remains").await;
    assert_eq!(ui.state.db.issue("Z-1").unwrap().act[0].text, "Later");
}

/// The server has the first words and the app does not know it. What is typed until it does is
/// another save, and nobody is asked to choose between two versions of their own text.
#[tokio::test]
async fn a_page_whose_reply_is_lost_keeps_what_is_typed_meanwhile() {
    let stack = Stack::new().await;
    let id = Id::new_v4();
    let page = json!({"id": id, "expected": "0", "slug": "notes", "title": "Notes",
        "markdown": "eins\n\nzwei\n", "purpose": "knowledge", "scope": "workspace"});
    stack.op("page.save", page).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let (login, rules) = intercept(&stack).await;
    let mut ui = window(&login, &file);
    until(&mut ui, "page", |s| s.db.page("notes").is_some()).await;
    ui.state.apply(Act::OpenPage("notes".into()));
    rules.lock().unwrap().lose_page = true;
    type_page(&mut ui, " A");
    ui.state.apply(Act::Go(Screen::Wiki));
    let end = Instant::now() + Duration::from_secs(25);
    let get = || stack.op("page.get", json!({"ref": "wiki:notes"}));
    while get().await["markdown"] != "eins A\n\nzwei\n" {
        assert!(Instant::now() < end, "never arrived");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    type_page(&mut ui, " B");
    ui.state.apply(Act::Go(Screen::Wiki));
    let all = "eins A B\n\nzwei\n";
    ui.state.live.as_mut().unwrap().settle().unwrap();
    let cache = Store::open(Some(&file)).unwrap();
    until(&mut ui, "both", |s| {
        cache.pending().unwrap().is_empty()
            && s.queued == 0
            && s.db.page("notes").is_some_and(|p| p.md == all)
    })
    .await;
    assert!(!rules.lock().unwrap().lose_page);
    assert!(ui.state.kept().is_none() && !ui.state.disputed());
    assert_eq!(ui.state.wiki.ed.doc.markdown(), all);
    let page = get().await;
    assert_eq!(
        (&page["markdown"], &page["rev"]),
        (&json!(all), &json!("3"))
    );
}

#[tokio::test]
async fn disjoint_edits_follow_the_acknowledged_revision() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let home = Temp::new();
    let file = home.0.join("db");
    let (login, _) = intercept(&stack).await;
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.title_edit.text = "Typed".into();
    write(&stack, &mut ui, &file, Act::Priority(vec!["Z-1".into()], 4)).await;
    write(&stack, &mut ui, &file, Act::Close).await;
    let issue = ui.state.db.issue("Z-1").unwrap();
    assert_eq!(issue.title, "Typed");
    let base = issue.remote.clone().unwrap();
    // A concurrent edit can also land before the app has pulled it.
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.desc_edit.text = "Body".into();
    stack
        .op(
            "issue.update",
            json!({"id":base.id,"expected":base.rev,"patch":{"title":"Elsewhere"}}),
        )
        .await;
    ui.state.apply(Act::Close);
    until(&mut ui, "merged description", |s| {
        assert!(!matches!(s.ov, Some(Overlay::Conflict(_))));
        let i = s.db.issue("Z-1").unwrap();
        i.title == "Elsewhere" && i.desc == "Body" && s.queued == 0
    })
    .await;
    check(&stack, &mut ui, "merged description").await;
    write(&stack, &mut ui, &file, Act::Undo { sure: false }).await;
    assert_eq!(ui.state.db.issue("Z-1").unwrap().title, "Elsewhere");
}

fn edit_title(ui: &mut Window, id: &str, title: &str) {
    ui.state.apply(Act::Open(id.into()));
    ui.state.title_edit.text = title.into();
    ui.state.apply(Act::Close);
}

/// Somebody opens the history while the app is reading what is new. It has a connection, so the
/// versions come.
#[tokio::test]
async fn the_history_is_answered_also_when_it_is_asked_for_during_a_pull() {
    let stack = Stack::new().await;
    let id = Id::new_v4();
    let page = |rev: &str, md: &str| {
        json!({"id": id, "expected": rev, "slug": "notes",
        "title": "Notes", "markdown": md, "purpose": "knowledge", "scope": "workspace"})
    };
    stack.op("page.save", page("0", "One")).await;
    stack.op("page.save", page("1", "Two")).await;
    let home = Temp::new();
    let (login, rules) = intercept(&stack).await;
    let mut ui = window(&login, &home.0.join("db"));
    until(&mut ui, "page", |s| s.db.page("notes").is_some()).await;
    ui.state.apply(Act::OpenPage("notes".into()));
    ui.frame(0.);
    let gate = Arc::new(tokio::sync::Notify::new());
    rules.lock().unwrap().hold_pull = Some(gate.clone());
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "a pull", |_| rules.lock().unwrap().waiting > 0).await;
    ui.state.apply(Act::Wiki(Do::History));
    ui.state.live.as_mut().unwrap().settle().unwrap();
    rules.lock().unwrap().hold_pull = None;
    gate.notify_one();
    until(&mut ui, "versions", |s| {
        let h = s.wiki.history.as_ref().unwrap();
        assert_eq!(h.problem, None);
        h.list.len() == 2
    })
    .await;
}

/// Replace one paragraph of the page and leave it. `usize::MAX` is the title.
fn paragraph(ui: &mut Window, index: usize, text: &str) {
    ui.state.apply(Act::OpenPage("notes".into()));
    ui.update(|s, tx| {
        if index == usize::MAX {
            s.wiki.title = rune::TextEdit::new(text);
            return s.wiki_titled(tx);
        }
        let id = s.wiki.ed.doc.blocks[index].id;
        let field = s.wiki.ed.field(id.into()).unwrap();
        field.text.clear();
        field.set_caret(0);
        field.insert(text);
        s.wiki_typed(id.into(), tx);
    });
    ui.state.apply(Act::Go(Screen::Wiki));
}

#[tokio::test]
async fn a_second_edit_cannot_accept_a_revision_hidden_by_the_first() {
    let stack = Stack::new().await;
    let issue = stack.issue("Alpha").await;
    let home = Temp::new();
    let file = home.0.join("db");
    let (login, rules) = intercept(&stack).await;
    rules.lock().unwrap().block_updates = true;
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    edit_title(&mut ui, "Z-1", "First");
    until(&mut ui, "blocked", |s| s.queued == 1).await;
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":"1","patch":{"title":"Theirs"}}),
        )
        .await;
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "hidden foreign edit", |s| {
        s.db.issue("Z-1").unwrap().remote.as_ref().unwrap().rev == "2"
    })
    .await;
    assert_eq!(ui.state.db.issue("Z-1").unwrap().title, "First");
    edit_title(&mut ui, "Z-1", "Last");
    until(&mut ui, "both edits", |s| s.queued == 2).await;
    rules.lock().unwrap().block_updates = false;
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "settled", |s| s.queued == 0).await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Theirs"
    );
    assert_eq!(ui.state.db.issue("Z-1").unwrap().title, "Theirs");
    assert!(
        matches!(&ui.state.ov, Some(Overlay::Conflict(p)) if p.input["patch"]["title"] == "Last")
    );
    assert_eq!(
        Store::open(Some(&file)).unwrap().conflicts().unwrap().len(),
        1
    );
}

#[tokio::test]
async fn unconfirmed_writes_do_not_block_other_issues() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    stack.issue("Beta").await;
    let home = Temp::new();
    let (login, rules) = intercept(&stack).await;
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    rules.lock().unwrap().block_updates = true;
    edit_title(&mut ui, "Z-1", "First");
    until(&mut ui, "blocked", |s| s.queued == 1).await;
    ui.state.apply(Act::Open("Z-2".into()));
    ui.state.comment.text = "Behind it".into();
    ui.state.apply(Act::Comment);
    let cache = Store::open(Some(&file)).unwrap();
    until(&mut ui, "independent receipt", |s| {
        s.queued == 1
            && s.db.issue("Z-2").unwrap().act.len() == 1
            && cache
                .rows()
                .unwrap()
                .iter()
                .any(|r| r.data["body"] == "Behind it")
    })
    .await;
    assert!(ui.state.unconfirmed);
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains("unconfirmed")))
    );
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-2"})).await["comments"]["items"][0]["body"],
        "Behind it"
    );
    rules.lock().unwrap().block_updates = false;
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "recovered", |s| s.queued == 0).await;
    check(&stack, &mut ui, "all writes").await;
}

#[tokio::test]
async fn a_restored_server_can_reuse_the_desktops_last_sequence() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let other = stack.issue("Beta").await;
    let (mut login, _) = intercept(&stack).await;
    let upstream = login.origin.clone();
    let (port, proxy) = relay(&upstream, 0).await;
    login.origin = format!("http://127.0.0.1:{port}");
    let head = stack
        .count("SELECT sync_seq FROM workspaces WHERE id=$1")
        .await;
    stack
        .op(
            "issue.update",
            json!({"id":other["id"],"expected":"1","patch":{"title":"After backup"}}),
        )
        .await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "later snapshot", |s| {
        s.db.issue("Z-2").is_some_and(|i| i.title == "After backup")
    })
    .await;
    disconnect(&mut ui, proxy, &login, &file).await;
    edit_title(&mut ui, "Z-1", "Offline");
    until(&mut ui, "offline", |s| s.queued == 1 && s.offline).await;
    drop(ui);

    // Rewind the throwaway workspace by exactly one commit. The next POST
    // will bring it back to the cached sequence with a different history.
    let mut tx = stack.pool.begin().await.unwrap();
    for sql in [
        "DELETE FROM sync_log WHERE workspace_id=$1 AND sync_seq>$2",
        "DELETE FROM operation_receipts WHERE workspace_id=$1 AND original_seq>$2",
        "UPDATE workspaces SET sync_seq=$2 WHERE id=$1",
    ] {
        sqlx::query(sql)
            .bind(stack.ws)
            .bind(head)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    sqlx::query("UPDATE issues SET rev=1,title='Beta' WHERE workspace_id=$1 AND number=2")
        .bind(stack.ws)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_, proxy) = relay(&upstream, port).await;
    let mut ui = window(&login, &file);
    let cache = Store::open(Some(&file)).unwrap();
    until(&mut ui, "receipt", |s| {
        s.db.issue("Z-1").is_some() && cache.pending().unwrap().is_empty()
    })
    .await;
    let current = stack.op("issue.get", json!({"ref":"Z-1"})).await;
    assert_eq!(current["title"], "Offline");
    check(&stack, &mut ui, "reused sequence").await;
    assert_eq!(ui.state.db.issue("Z-2").unwrap().title, "Beta");
    proxy.abort();
}

#[tokio::test]
async fn privacy_change_replaces_snapshot_without_losing_offline_edits() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let other = stack.issue("Beta").await;
    let (mut login, rules) = intercept(&stack).await;
    let upstream = login.origin.clone();
    let (port, proxy) = relay(&upstream, 0).await;
    login.origin = format!("http://127.0.0.1:{port}");
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    let cache = Store::open(Some(&file)).unwrap();
    let epoch = cache.checkpoint(store::MAIN).unwrap().unwrap().1;
    disconnect(&mut ui, proxy, &login, &file).await;
    edit_title(&mut ui, "Z-1", "Kept title");
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.desc_edit.text = "Kept body".into();
    ui.state.apply(Act::Close);
    until(&mut ui, "offline edits", |s| s.offline && s.queued == 2).await;
    stack
        .op(
            "issue.update",
            json!({"id":other["id"],"expected":"1","patch":{"scope":"private"}}),
        )
        .await;
    // Keep writes blocked until a snapshot with the new permissions is on disk.
    rules.lock().unwrap().block_updates = true;
    let (_, proxy) = relay(&upstream, port).await;
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "snapshot after privacy change", |_| {
        cache
            .checkpoint(store::MAIN)
            .unwrap()
            .is_some_and(|(seq, e)| seq != "0" && e != epoch)
    })
    .await;
    assert_eq!(cache.pending().unwrap().len(), 2);
    rules.lock().unwrap().block_updates = false;
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "sent", |s| !s.offline && s.queued == 0).await;
    assert!(ui.state.ov.is_none() && cache.conflicts().unwrap().is_empty());
    let saved = stack.op("issue.get", json!({"ref":"Z-1"})).await;
    assert_eq!(saved["title"], "Kept title");
    assert_eq!(saved["body"], "Kept body");
    proxy.abort();
}

#[tokio::test]
async fn e_refused_draft_after_escape_and_restart() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let page = Id::new_v4();
    let save = |rev: &str, text: &str| json!({"id":page,"expected":rev,"slug":"notes","title":"Notes","markdown":text,"purpose":"knowledge","scope":"workspace"});
    stack.op("page.save", save("0", "Before")).await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.page("notes").is_some()).await;
    let cache = Store::open(Some(&file)).unwrap();
    let title = "a".repeat(200);
    ui.state.apply(Act::New(title.clone()));
    ui.state.draft.desc.text = "Details".into();
    ui.state.apply(Act::Create);
    until(&mut ui, "reopened", |s| {
        matches!(s.ov, Some(Overlay::NewIssue))
    })
    .await;
    drop(ui);
    let mut ui = window(&login, &file);
    until(&mut ui, "draft restored", |s| {
        matches!(s.ov, Some(Overlay::NewIssue))
    })
    .await;
    assert_eq!(ui.state.draft.title.text, title);
    assert_eq!(ui.state.draft.desc.text, "Details");
    ui.state.apply(Act::CloseOverlay);
    ui.state.apply(Act::New(String::new()));
    assert_eq!(ui.state.draft.desc.text, "Details");
    ui.state.apply(Act::CloseOverlay);
    drop(ui);
    let mut ui = window(&login, &file);
    until(&mut ui, "draft after Escape", |s| {
        matches!(s.ov, Some(Overlay::NewIssue))
    })
    .await;
    assert_eq!(ui.state.draft.title.text, title);
    assert_eq!(ui.state.draft.desc.text, "Details");
    ui.state.draft.title.text = "Shorter".into();
    write(&stack, &mut ui, &file, Act::Create).await;
    assert!(cache.conflicts().unwrap().is_empty());
    edit_title(&mut ui, "Z-1", &title);
    until(&mut ui, "invalid title", |s| {
        matches!(s.ov, Some(Overlay::Conflict(_)))
    })
    .await;
    drop(ui);
    let mut ui = window(&login, &file);
    until(
        &mut ui,
        "title restored",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"] == title),
    )
    .await;
    ui.state.apply(Act::CloseOverlay);
    until(&mut ui, "discard", |_| {
        cache.conflicts().unwrap().is_empty()
    })
    .await;
    ui.state.apply(Act::OpenPage("notes".into()));
    stack.op("page.save", save("1", "Their notes")).await;
    paragraph(&mut ui, 0, "My notes");
    until(&mut ui, "page conflict", |s| s.kept().is_some()).await;
    drop(ui);
    let mut ui = window(&login, &file);
    until(&mut ui, "page", |s| s.db.page("notes").is_some()).await;
    // The page is there, so nobody is told that it is gone.
    let told = ui.state.toast.as_ref().unwrap();
    assert_eq!(told.act, ToastAct::Page("notes".into()), "{}", told.text);
    ui.state.apply(Act::OpenPage("notes".into()));
    until(&mut ui, "page restored", |s| {
        s.kept().is_some_and(|k| k.mine.md.contains("My notes"))
    })
    .await;
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref().is_some_and(|t| t.contains("My notes")))
    );
}

#[tokio::test]
async fn clearing_a_refused_comment_retires_it() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    stack.issue("Beta").await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    let cache = Store::open(Some(&file)).unwrap();
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.comment.text = "a".repeat(20000);
    ui.state.apply(Act::Comment);
    until(&mut ui, "refused", |s| !s.comment.text.is_empty()).await;
    ui.state.comment.text.clear();
    ui.state.apply(Act::Open("Z-2".into()));
    until(&mut ui, "discarded", |_| {
        cache.conflicts().unwrap().is_empty()
    })
    .await;
    drop(ui);
    let mut ui = window(&login, &file);
    until(&mut ui, "restart", |s| s.db.issue("Z-1").is_some()).await;
    ui.state.apply(Act::Open("Z-1".into()));
    assert!(ui.state.comment.text.is_empty() && ui.state.toast.is_none());
}

#[tokio::test]
async fn an_undone_unconfirmed_edit_never_opens_a_comparison() {
    let stack = Stack::new().await;
    let issue = stack.issue("Alpha").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    rules.lock().unwrap().block_updates = true;
    edit_title(&mut ui, "Z-1", "Cancelled");
    until(&mut ui, "unconfirmed", |s| s.unconfirmed).await;
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "undo queued", |s| {
        s.toast.as_ref().is_some_and(|t| t.text == "Undo queued")
    })
    .await;
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":"1","patch":{"title":"Theirs"}}),
        )
        .await;
    rules.lock().unwrap().block_updates = false;
    ui.state.live.as_mut().unwrap().vault(false);
    until(&mut ui, "settled", |s| {
        s.queued == 0 && s.db.issue("Z-1").unwrap().title == "Theirs"
    })
    .await;
    assert!(
        ui.state.ov.is_none()
            && Store::open(Some(&file))
                .unwrap()
                .conflicts()
                .unwrap()
                .is_empty()
    );
}

#[tokio::test]
async fn old_creates_are_migrated_without_resending_refused_drafts() {
    let stack = Stack::new().await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| !s.db.me.is_empty()).await;
    drop(ui);
    let mut cache = Store::open(Some(&file)).unwrap();
    let legacy = |title: &str| store::Pending {
        key: Id::new_v4().to_string(),
        op: "issue.create".into(),
        base_rev: "0".into(),
        input: json!({"id":Id::new_v4(),"mode":"create","fields":{"title":title,"project":null,"assignee":null,"body":"Details"}}),
    };
    let refused = legacy("Previously refused");
    cache.push(&refused).unwrap();
    cache
        .conflict(&refused, &json!({"code":"invalid_input"}))
        .unwrap();
    cache.push(&legacy("Offline")).unwrap();
    let mut ui = window(&login, &file);
    until(&mut ui, "recovery", |s| {
        matches!(s.ov, Some(Overlay::NewIssue))
            && cache.pending().unwrap().is_empty()
            && s.db.issue("Z-1").is_some()
    })
    .await;
    assert_eq!(ui.state.draft.title.text, "Previously refused");
    assert_eq!(ui.state.draft.desc.text, "Details");
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Offline"
    );
    assert_eq!(
        stack
            .count("SELECT count(*) FROM issues WHERE workspace_id=$1")
            .await,
        1
    );
}

mod guards;
mod replay;

#[tokio::test]
async fn two_windows_can_receive_the_same_receipt() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    stack.issue("Beta").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut a = window(&login, &file);
    until(&mut a, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    let mut b = window(&login, &file);
    until(&mut b, "second window", |s| s.db.issue("Z-2").is_some()).await;
    rules.lock().unwrap().block_updates = true;
    edit_title(&mut a, "Z-1", "Window A");
    until(&mut a, "first write", |s| s.queued == 1).await;
    edit_title(&mut b, "Z-2", "Window B");
    until(&mut b, "second write", |s| s.queued == 2).await;
    rules.lock().unwrap().block_updates = false;
    for ui in [&mut a, &mut b] {
        ui.state.live.as_mut().unwrap().vault(false);
    }
    for ui in [&mut a, &mut b] {
        until(ui, "shared queue", |s| {
            assert!(
                !s.toast
                    .as_ref()
                    .is_some_and(|t| t.text.contains("disk space"))
            );
            !s.offline && s.queued == 0
        })
        .await;
    }
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Window A"
    );
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-2"})).await["title"],
        "Window B"
    );
}

#[tokio::test]
async fn restored_workspace_does_not_accept_a_pre_restore_edit_at_the_same_revision() {
    offline_through_restore(false).await;
}

#[tokio::test]
async fn s_legacy_queue_offline_through_a_restore() {
    offline_through_restore(true).await;
}

async fn offline_through_restore(legacy: bool) {
    let stack = Stack::new().await;
    stack.issue("Original").await;
    let (mut login, rules) = intercept(&stack).await;
    rules.lock().unwrap().legacy_pages = legacy;
    let upstream = login.origin.clone();
    let (port, proxy) = relay(&upstream, 0).await;
    login.origin = format!("http://127.0.0.1:{port}");
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    disconnect(&mut ui, proxy, &login, &file).await;
    edit_title(&mut ui, "Z-1", "Local text");
    ui.state.apply(Act::Priority(vec!["Z-1".into()], 3));
    ui.state.apply(Act::Status(vec!["Z-1".into()], St::Working));
    until(&mut ui, "queued", |s| s.offline && s.queued == 3).await;
    drop(ui);

    // Reproduce a restore that reuses both the issue revision and the cursor.
    rules.lock().unwrap().legacy_pages = false;
    let mut tx = stack.pool.begin().await.unwrap();
    sqlx::query("UPDATE issues SET title='Restored' WHERE workspace_id=$1 AND number=1")
        .bind(stack.ws)
        .execute(&mut *tx)
        .await
        .unwrap();
    let bump = "UPDATE workspaces SET restores=restores+1,access_epoch=access_epoch+1 WHERE id=$1";
    sqlx::query(bump)
        .bind(stack.ws)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let (_, proxy) = relay(&upstream, port).await;
    let mut ui = window(&login, &file);
    until(&mut ui, "restore conflict", |s| {
        s.queued == 0
            && s.db.issue("Z-1").is_some_and(|i| i.title == "Restored")
            && matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"]=="Local text")
    })
    .await;
    let cache = Store::open(Some(&file)).unwrap();
    let conflicts = cache.conflicts().unwrap();
    assert_eq!(conflicts.len(), 3);
    assert!(conflicts.iter().all(|c| c.2["code"] == "cursor_expired"));
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Restored"
    );
    drop(ui);
    let mut ui = window(&login, &file);
    until(
        &mut ui,
        "edit still offered",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"]=="Local text"),
    )
    .await;
    write(&stack, &mut ui, &file, Act::Retry(conflicts[0].0.clone())).await;
    assert_eq!(ui.state.db.issue("Z-1").unwrap().title, "Local text");
    assert!(matches!(&ui.state.ov, Some(Overlay::Conflict(p)) if p.key == conflicts[1].0));
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Change priority to high"))
    );
    ui.state.apply(Act::CloseOverlay);
    until(
        &mut ui,
        "status",
        |s| matches!(&s.ov, Some(Overlay::Conflict(p)) if p.key == conflicts[2].0),
    )
    .await;
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Change status to Working"))
    );
    ui.state.apply(Act::CloseOverlay);
    until(&mut ui, "all reviewed", |_| {
        cache.conflicts().unwrap().is_empty()
    })
    .await;
    assert_ne!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["priority"],
        "high"
    );
    proxy.abort();
}

#[tokio::test]
async fn undo_of_announced_work_says_to_reopen_it() {
    let stack = Stack::new().await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| !s.db.me.is_empty()).await;
    ui.state.apply(Act::New("Announced".into()));
    write(&stack, &mut ui, &file, Act::Create).await;
    let id = "Z-1".to_owned();
    let status = |to| Act::Status(vec![id.clone()], to);
    write(&stack, &mut ui, &file, status(St::Done)).await;
    // As if Slack had told somebody.
    let row = "WITH c AS (INSERT INTO connectors(workspace_id,provider,external_account_id,config,credential_handle)
           VALUES($1,'slack','T1',$2,'') RETURNING id)
         INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,status)
         SELECT $1,e.id,c.id,'x','{\"event\":\"issue.done\"}','sent' FROM audit_events e,c
         WHERE e.workspace_id=$1 AND e.op='issue.transition'";
    let config = json!({ "type": "slack", "team_id": "T1", "channel_id": "direct",
        "project": uuid::Uuid::nil(), "events": [] });
    let told = sqlx::query(row)
        .bind(stack.ws)
        .bind(config)
        .execute(&stack.pool)
        .await;
    assert_eq!(told.unwrap().rows_affected(), 1);
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "the refusal", |s| {
        s.toast
            .as_ref()
            .is_some_and(|t| t.text == "The message is out. Reopen the issue instead.")
    })
    .await;
    until(&mut ui, "the finished issue again", |s| {
        s.db.issue("Z-1").is_some_and(|i| i.st == St::Done)
    })
    .await;
    write(&stack, &mut ui, &file, status(St::Todo)).await;
    let now: String = sqlx::query_scalar("SELECT status FROM issues WHERE workspace_id=$1")
        .bind(stack.ws)
        .fetch_one(&stack.pool)
        .await
        .unwrap();
    assert_eq!(now, "todo");
    ui.state.toast = None;
}

mod same_person;
