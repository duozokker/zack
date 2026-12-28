//! Exercise the real path chooser with an isolated home, including on restart.
use super::*;

async fn approve(stack: &Stack, origin: &str, path: &Path) -> sync::Login {
    let (key, tokens) = stack.desktop().await;
    let profile = json!({
        "origin":origin, "workspace_id":stack.ws, "actor_id":tokens["actor_id"],
        "connection_id":tokens["connection_id"], "access_token":tokens["access_token"],
        "proof_private_key_b64":URL_SAFE_NO_PAD.encode(key.to_bytes()),
    });
    fs::write(path, profile.to_string()).unwrap();
    sync::Login::from_profile(path).unwrap()
}

fn launch(login: sync::Login) -> Window {
    Window::new(
        State::live(zack_app::app::open(login).unwrap()),
        views::view,
        (1440., 900.),
        rune::Env::new(true, 1.),
    )
}

async fn revoke(stack: &Stack, login: &sync::Login, ui: &mut Window) {
    sqlx::query("UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND id=$2")
        .bind(stack.ws)
        .bind(login.profile.as_ref().unwrap().connection_id)
        .execute(&stack.pool)
        .await
        .unwrap();
    ui.state.live.as_mut().unwrap().vault(false);
    until(ui, "login ended", |s| s.locked.is_some()).await;
}

#[tokio::test]
async fn signing_in_again_finds_the_same_persons_work() {
    // Changing the environment of the whole test runner would redirect other windows too.
    if std::env::var_os("ZACK_TEST_NEW_CONNECTION").is_none() {
        for layout in ["current", "upgrade"] {
            let home = Temp::new();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "writes::recovery::same_person::signing_in_again_finds_the_same_persons_work",
                    "--nocapture",
                ])
                .env("ZACK_TEST_NEW_CONNECTION", layout)
                .env("XDG_DATA_HOME", &home.0)
                .env("HOME", &home.0)
                .env("XDG_CONFIG_HOME", &home.0)
                .status()
                .await
                .unwrap();
            assert!(status.success(), "{layout}");
        }
        return;
    }
    let stack = Stack::new().await;
    let issue = stack.issue("Original").await;
    let id = &issue["id"];
    let (relay, rules) = intercept(&stack).await;
    let home = Temp::new();
    let path = home.0.join("profile.json");
    let first = approve(&stack, &relay.origin, &path).await;
    let upgrade = std::env::var("ZACK_TEST_NEW_CONNECTION").unwrap() == "upgrade";
    let mut old_file = PathBuf::new();
    let damaged = format!("{}.sqlite3", "a".repeat(64));
    let mut ui = if upgrade {
        // The previous release wrote into a file named after all four identity parts.
        let mut dir = PathBuf::from(std::env::var_os("HOME").unwrap());
        if cfg!(target_os = "macos") {
            dir.push("Library/Application Support");
        }
        old_file = dir.join("zack-app").join(first.identity().file_name());
        window(&first, &old_file)
    } else {
        launch(first.clone())
    };
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.comment.text = "Still typing".into();
    stack
        .op(
            "issue.update",
            json!({"id":id,"expected":"1","patch":{"title":"Theirs"}}),
        )
        .await;
    ui.state.live.as_mut().unwrap().send(
        "issue.update",
        "1".into(),
        json!({"id":id,"expected":"1","patch":{"title":"Mine"}}),
    );
    until(&mut ui, "open question", |s| {
        matches!(s.ov, Some(Overlay::Conflict(_)))
    })
    .await;
    rules.lock().unwrap().lose_comment = true;
    let comment = Id::new_v4();
    let lost = ui.state.live.as_mut().unwrap().send(
        "issue.comment",
        "0".into(),
        json!({"issue":id,"id":comment,"body":"One receipt"}),
    );
    until(&mut ui, "lost reply", |s| s.offline && s.queued == 1).await;
    rules.lock().unwrap().block = Some("/issue.comment");
    ui.state.live.as_mut().unwrap().send(
        "issue.comment",
        "0".into(),
        json!({"issue":id,"id":Id::new_v4(),"body":"Queued"}),
    );
    until(&mut ui, "both waiting", |s| s.queued == 2).await;
    rules.lock().unwrap().block = None;
    revoke(&stack, &first, &mut ui).await;
    drop(ui);

    let second = approve(&stack, &relay.origin, &path).await;
    assert_ne!(
        first.identity().connection_id,
        second.identity().connection_id
    );
    assert_eq!(first.identity().actor_id, second.identity().actor_id);
    if upgrade {
        fs::write(old_file.with_file_name(&damaged), b"broken").unwrap();
    }
    for cold in [false, true] {
        if cold && upgrade {
            // Somebody went back to the old version between starts.
            let store = zack_app::store::Store::open(Some(&old_file)).unwrap();
            let mut drafts = store.drafts().unwrap().unwrap();
            let comment = drafts["comments"]
                .as_object_mut()
                .unwrap()
                .values_mut()
                .next()
                .unwrap();
            assert_eq!(comment.as_str(), Some("Still typing"));
            *comment = json!("Continued in the old app");
            store.set_drafts(Some(&drafts)).unwrap();
        }
        let mut ui = launch(sync::Login::from_profile(&path).unwrap());
        until(&mut ui, "reopened", |s| {
            s.db.issue("Z-1").is_some()
                && !s.offline
                && s.queued == 0
                && matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"]=="Mine")
        })
        .await;
        assert_eq!(stack.count("SELECT count(*) FROM comments WHERE workspace_id=$1 AND body IN ('One receipt','Queued')").await,2);
        let receipts: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM operation_receipts WHERE workspace_id=$1 AND idempotency_key=$2",
        )
        .bind(stack.ws)
        .bind(&lost)
        .fetch_one(&stack.pool)
        .await
        .unwrap();
        assert_eq!(receipts, 1);
        if upgrade {
            assert!(
                ui.state
                    .legacy
                    .iter()
                    .any(|file| file.notice().contains(&damaged))
            );
        }
        if cold {
            ui.state.apply(Act::CloseOverlay);
            ui.state.apply(Act::Open("Z-1".into()));
            until(&mut ui, "draft restored", |s| {
                s.comment.text
                    == if upgrade {
                        "Continued in the old app"
                    } else {
                        "Still typing"
                    }
            })
            .await;
            // An inverse carries only the event id. Its original receipt cannot
            // be queried with the next approval. Never try the inverse silently.
            let key = ui.state.live.as_mut().unwrap().send(
                "issue.comment",
                "0".into(),
                json!({"issue":id,"id":Id::new_v4(),"body":"Cancel this comment"}),
            );
            until(&mut ui, "comment receipt", |s| {
                s.queued == 0 && s.db.issue("Z-1").is_some_and(|i| i.act.len() == 3)
            })
            .await;
            rules.lock().unwrap().block = Some("/event.undo");
            ui.state.live.as_mut().unwrap().undo(vec![key]);
            until(&mut ui, "unknown undo", |s| s.unconfirmed && s.queued == 1).await;
            revoke(&stack, &second, &mut ui).await;
        }
    }

    rules.lock().unwrap().block = None;
    let third = approve(&stack, &relay.origin, &path).await;
    let mut ui = launch(third.clone());
    until(
        &mut ui,
        "check undo",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.op=="event.undo"),
    )
    .await;
    ui.frame(0.);
    for label in [
        "Was this undone?",
        "The connection ended before Zack got an answer. If you still see it, undo it again.",
        "Undo this change\nCancel this comment",
        "It is already undone",
        "Undo again",
    ] {
        assert!(
            ui.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(label)),
            "{label}"
        );
    }
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["comments"]["items"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    ui.state.apply(Act::CloseOverlay);
    ui.state.apply(Act::Undo { sure: true });
    let Some(Overlay::Conflict(p)) = &ui.state.ov else {
        unreachable!()
    };
    ui.state.apply(Act::Retry(p.key.clone()));
    until(&mut ui, "explicit undo", |s| {
        s.queued == 0 && s.db.issue("Z-1").is_some_and(|i| i.act.len() == 2)
    })
    .await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["comments"]["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // The receipt belongs to the old connection. The full answer itself
    // survives in the server snapshot and must not be sent or offered again.
    let ask = Id::new_v4();
    stack
        .op(
            "request.ask",
            json!({
                "id":ask,"to":third.identity().actor_id,
                "question":"Ship today?", "deadline":Utc::now()+TimeDelta::hours(1)
            }),
        )
        .await;
    rules.lock().unwrap().lose_answer = true;
    ui.state.live.as_mut().unwrap().send(
        "request.answer",
        "1".into(),
        json!({"id":ask,"expected":"1","reply":{"type":"answer","text":"Tomorrow"}}),
    );
    until(&mut ui, "lost answer", |s| s.offline && s.queued == 1).await;
    revoke(&stack, &third, &mut ui).await;
    drop(ui);
    let answered = "SELECT count(*) FROM requests WHERE workspace_id=$1
                    AND state='answered' AND outcome->>'text'='Tomorrow'";
    assert_eq!(stack.count(answered).await, 1);
    rules.lock().unwrap().lose_answer = false;
    let sent = rules.lock().unwrap().answer_posts;
    let fourth = approve(&stack, &relay.origin, &path).await;
    let mut ui = launch(fourth.clone());
    until(&mut ui, "answer confirmed", |s| {
        s.db.issue("Z-1").is_some() && !s.offline && s.queued == 0
    })
    .await;
    assert!(!matches!(ui.state.ov, Some(Overlay::Conflict(_))));
    assert_eq!(rules.lock().unwrap().answer_posts, sent);

    // A different answer on the server is final, even when our queued
    // response arrives with a revision from before the decision.
    let other = Id::new_v4();
    stack
        .op(
            "request.ask",
            json!({
                "id":other,"to":fourth.identity().actor_id,"question":"Which port?",
                "deadline":Utc::now()+TimeDelta::hours(1)
            }),
        )
        .await;
    stack
        .op(
            "request.answer",
            json!({
                "id":other,"expected":"1","reply":{"type":"answer","text":"North"}
            }),
        )
        .await;
    ui.state.live.as_mut().unwrap().send(
        "request.answer",
        "1".into(),
        json!({"id":other,"expected":"1","reply":{"type":"answer","text":"South"}}),
    );
    until(&mut ui, "show both answers", |s| {
        s.queued == 0 && matches!(&s.ov,Some(Overlay::Conflict(p)) if p.op=="request.answer")
    })
    .await;
    ui.frame(0.);
    let elements = ui.elements();
    let seen = |label: &str| {
        elements
            .iter()
            .any(|e| !e.exiting && e.text.as_deref() == Some(label))
    };
    for label in [
        "Which port? · Current status",
        "North",
        "Your answer",
        "South",
        "Close",
    ] {
        assert!(seen(label), "{label}");
    }
    assert!(elements.iter().any(|e| {
        !e.exiting
            && e.text
                .as_deref()
                .is_some_and(|t| t.starts_with("Answered by "))
    }));
    assert!(!seen("Retry"));
    ui.state.apply(Act::CloseOverlay);

    // A rename also invalidates a decision. A newer revision alone cannot
    // tell us whether this edge exists.
    let source = stack.issue("Blocker").await;
    let relation =
        json!({"id":source["id"], "expected":"1", "to":id, "relation":"blocks", "remove":false});
    stack
        .op(
            "issue.update",
            json!({"id":source["id"],"expected":"1","patch":{"title":"Renamed"}}),
        )
        .await;
    let edges = "SELECT count(*) FROM issue_relations WHERE workspace_id=$1";
    ui.state
        .live
        .as_mut()
        .unwrap()
        .send("issue.relate", "1".into(), relation.clone());
    for restart in [false, true] {
        if restart {
            drop(ui);
            ui = launch(fourth.clone());
        }
        until(&mut ui, "check relation", |s| {
            s.queued == 0 && matches!(&s.ov,Some(Overlay::Conflict(p)) if p.op=="issue.relate")
        })
        .await;
        ui.frame(0.);
        for label in [
            "This changed before your decision arrived. Check it and decide again if needed.",
            "Retry",
        ] {
            assert!(
                ui.elements()
                    .iter()
                    .any(|e| !e.exiting && e.text.as_deref() == Some(label)),
                "{label}"
            );
        }
        assert_eq!(stack.count(edges).await, 0);
    }
    let Some(Overlay::Conflict(p)) = &ui.state.ov else {
        unreachable!()
    };
    ui.state.apply(Act::Retry(p.key.clone()));
    until(&mut ui, "relation saved", |s| {
        s.queued == 0
            && s.db
                .issue("Z-2")
                .is_some_and(|i| i.blocks.iter().any(|to| to == "Z-1"))
    })
    .await;
    assert_eq!(stack.count(edges).await, 1);

    // Repeating the same decision still cannot create a duplicate.
    ui.state
        .live
        .as_mut()
        .unwrap()
        .send("issue.relate", "1".into(), relation);
    until(
        &mut ui,
        "check existing relation",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.op=="issue.relate"),
    )
    .await;
    let Some(Overlay::Conflict(p)) = &ui.state.ov else {
        unreachable!()
    };
    ui.state.apply(Act::Retry(p.key.clone()));
    until(&mut ui, "duplicate refused", |s| {
        s.toast
            .as_ref()
            .is_some_and(|t| matches!(t.act, ToastAct::Retry(_)))
    })
    .await;
    assert_eq!(stack.count(edges).await, 1);
}
