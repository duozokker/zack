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
    cut_comment: bool,
    lose_priority: bool,
    attempts: Vec<(String, Bytes)>,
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
                if path.ends_with("/issue.comment") && std::mem::take(&mut r.lose_comment) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if path.ends_with("/issue.update") {
                    if serde_json::from_slice::<Value>(&body).unwrap()["patch"]["priority"]
                        == "high"
                    {
                        r.attempts
                            .push((headers["idempotency-key"].to_str().unwrap().into(), body));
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
    until(&mut ui, "both", |s| {
        s.queued == 0 && s.db.page("notes").is_some_and(|p| p.md == all)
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
           VALUES($1,'slack','T1','{\"type\":\"slack\"}','') RETURNING id)
         INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,status)
         SELECT $1,e.id,c.id,'x','{\"event\":\"issue.done\"}','sent' FROM audit_events e,c
         WHERE e.workspace_id=$1 AND e.op='issue.transition'";
    let told = sqlx::query(row).bind(stack.ws).execute(&stack.pool).await;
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
