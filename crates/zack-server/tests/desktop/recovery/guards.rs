//! An editor may outlive both a delivery attempt and the replica it opened.
use super::*;
use tokio::sync::Notify;
use zack_app::state::contacts::ContactAct;

fn wake(ui: &mut Window) {
    ui.state.live.as_mut().unwrap().vault(false);
}

#[tokio::test]
async fn an_edit_during_a_refused_pull_reaches_disk_without_publishing_rows() {
    let stack = Stack::new().await;
    stack.issue("First").await;
    stack.issue("Second").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    let gate = Arc::new(Notify::new());
    rules.lock().unwrap().hold_pull = Some(gate.clone());
    edit_title(&mut ui, "Z-1", "Accepted");
    until(&mut ui, "pull after write", |_| {
        rules.lock().unwrap().waiting > 0
    })
    .await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Accepted"
    );
    let revoked = sqlx::query(
        "UPDATE connections SET revoked_at=now() WHERE workspace_id=$1 AND client_id='zack-app'",
    )
    .bind(stack.ws)
    .execute(&stack.pool)
    .await
    .unwrap();
    assert_eq!(revoked.rows_affected(), 1);
    edit_title(&mut ui, "Z-2", "Keep on disk");
    let pending = || {
        store::unsent(&file)
            .unwrap()
            .iter()
            .any(|p| p.input["patch"]["title"] == "Keep on disk")
    };
    let live = ui.state.live.as_mut().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !pending() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        rules.lock().unwrap().hold_pull = None;
        gate.notify_one();
        loop {
            for news in live.drain() {
                match news {
                    sync::News::Db(_) => panic!("published before access was confirmed"),
                    sync::News::Locked(_) => return,
                    _ => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(pending());
}

#[tokio::test]
async fn three_project_edits_before_the_window_draws_either_receipt() {
    let stack = Stack::new().await;
    stack
        .op(
            "project.save",
            json!({"id":Id::new_v4(),"expected":"0","name":"Shop","slug":"shop",
        "tier":"firma","health":"unknown","archived":false,"goal":"Sell"}),
        )
        .await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "project", |s| s.db.project("shop").is_some()).await;
    ui.state.apply(Act::OpenProject("shop".into()));
    ui.state.apply(Act::Health(Health::On));
    ui.state.apply(Act::Health(Health::Risk));
    // Let the worker receive both replies without polling the window.
    let cache = Store::open(Some(&file)).unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while !cache
            .rows()
            .unwrap()
            .iter()
            .any(|r| r.kind == "project" && r.rev == "3")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        ui.state
            .db
            .project("shop")
            .unwrap()
            .remote
            .as_ref()
            .unwrap()
            .rev,
        "1"
    );
    ui.state.apply(Act::Health(Health::Off));
    until(&mut ui, "third edit", |s| {
        assert!(!matches!(s.ov, Some(Overlay::Conflict(_))));
        let p = s.db.project("shop").unwrap();
        p.remote.as_ref().unwrap().rev == "4" && p.health == Health::Off && s.queued == 0
    })
    .await;
    assert_eq!(stack.count("SELECT count(*) FROM projects WHERE workspace_id=$1 AND health='off_track' AND goal='Sell'").await,1);
    assert!(cache.conflicts().unwrap().is_empty());
}

#[tokio::test]
async fn untouched_issue_fields_follow_while_typing() {
    let stack = Stack::new().await;
    let issue = stack.issue("First").await;
    let (login, _) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.desc_edit.text = "Typed here".into();
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":"1","patch":{"title":"Elsewhere"}}),
        )
        .await;
    wake(&mut ui);
    until(&mut ui, "updated title", |s| {
        s.db.issue("Z-1").unwrap().title == "Elsewhere"
    })
    .await;
    assert_eq!(ui.state.title_edit.text, "Elsewhere");
    assert_eq!(ui.state.desc_edit.text, "Typed here");
    ui.state.title_edit.text = "Edited after reading".into();
    write(&stack, &mut ui, &file, Act::Close).await;
    let saved = stack.op("issue.get", json!({"ref":"Z-1"})).await;
    assert_eq!(saved["title"], "Edited after reading");
    assert_eq!(saved["body"], "Typed here");
}

#[tokio::test]
async fn a_typing_over_a_hidden_title() {
    hidden_title(false, false).await;
    hidden_title(true, false).await;
}

#[tokio::test]
async fn a2_commit_while_in_flight() {
    hidden_title(false, true).await;
    hidden_title(true, true).await;
}

async fn hidden_title(stored: bool, in_flight: bool) {
    let stack = Stack::new().await;
    let issue = stack.issue("Alpha").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    {
        let mut r = rules.lock().unwrap();
        r.block_updates = !stored;
        r.lose_titles = stored;
    }
    edit_title(&mut ui, "Z-1", "First");
    until(&mut ui, "first attempt", |s| s.unconfirmed && s.queued == 1).await;
    let base = if stored { "2" } else { "1" };
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":base,"patch":{"title":"Theirs"}}),
        )
        .await;
    wake(&mut ui);
    until(&mut ui, "hidden title", |s| {
        let i = s.db.issue("Z-1").unwrap();
        i.title == "First" && i.remote.as_ref().unwrap().rev == if stored { "3" } else { "2" }
    })
    .await;
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.title_edit.text = "Typing".into();
    let gate = Arc::new(Notify::new());
    {
        let mut r = rules.lock().unwrap();
        r.block_updates = false;
        r.lose_titles = false;
        if in_flight {
            r.hold_updates = Some(gate.clone());
        }
    }
    wake(&mut ui);
    if in_flight {
        until(&mut ui, "retry started", |_| {
            rules.lock().unwrap().waiting > 0
        })
        .await;
    } else {
        until(&mut ui, "first settled", |s| {
            s.queued == 0 && s.db.issue("Z-1").unwrap().title == "Theirs"
        })
        .await;
        if !stored {
            assert!(matches!(ui.state.ov, Some(Overlay::Conflict(_))));
            ui.state.apply(Act::CloseOverlay);
        }
    }
    assert_eq!(ui.state.title_edit.text, "Typing");
    ui.state.title_edit.text = "Last".into();
    ui.state.apply(Act::Close);
    if in_flight {
        let cache = Store::open(Some(&file)).unwrap();
        until(&mut ui, "second durable", |_| {
            cache.pending().unwrap().len() == 2
        })
        .await;
        rules.lock().unwrap().hold_updates = None;
        gate.notify_waiters();
    }
    until(
        &mut ui,
        "compare last",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"]=="Last"),
    )
    .await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Theirs"
    );
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("This issue changed"))
    );
}

#[tokio::test]
async fn b_page_edited_twice_over_a_hidden_change() {
    let stack = Stack::new().await;
    let id = Id::new_v4();
    let page = |rev: &str, text: &str| json!({"id":id,"expected":rev,"slug":"notes","title":"Notes","markdown":text,"purpose":"knowledge","scope":"workspace"});
    stack.op("page.save", page("0", "One\n\nTwo")).await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "page", |s| s.db.page("notes").is_some()).await;
    ui.state.apply(Act::OpenPage("notes".into()));
    let edit = |ui: &mut Window, t: &str| {
        ui.state.apply(Act::Edit(0));
        ui.state.block_edit.text = t.into();
        ui.state.apply(Act::EndEdit);
    };
    rules.lock().unwrap().block = Some("/page.save");
    edit(&mut ui, "First");
    until(&mut ui, "blocked", |s| s.unconfirmed).await;
    stack
        .op("page.save", page("1", "One\n\nTheir paragraph"))
        .await;
    wake(&mut ui);
    until(&mut ui, "new page under overlay", |s| {
        s.db.page("notes").unwrap().remote.as_ref().unwrap().rev == "2"
    })
    .await;
    edit(&mut ui, "Last");
    until(&mut ui, "two edits", |s| s.queued == 2).await;
    rules.lock().unwrap().block = None;
    wake(&mut ui);
    until(&mut ui,"last page",|s|matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["markdown"].as_str().unwrap().contains("Last"))).await;
    assert_eq!(
        stack
            .op("page.get", json!({"ref":format!("page:{id}")}))
            .await["markdown"],
        "One\n\nTheir paragraph"
    );
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Use mine"))
    );
}

#[tokio::test]
async fn c_kill_while_a_request_hangs() {
    let stack = Stack::new().await;
    for name in ["Alpha", "Beta", "Gamma"] {
        stack.issue(name).await;
    }
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-3").is_some()).await;
    let gate = Arc::new(Notify::new());
    rules.lock().unwrap().hold_updates = Some(gate.clone());
    edit_title(&mut ui, "Z-1", "First");
    edit_title(&mut ui, "Z-2", "Second");
    until(&mut ui, "no reply", |_| rules.lock().unwrap().waiting > 0).await;
    edit_title(&mut ui, "Z-3", "While sending");
    tokio::time::timeout(
        Duration::from_secs(3),
        until(&mut ui, "on disk", |_| {
            store::unsent(&file)
                .unwrap()
                .iter()
                .any(|p| p.input["patch"]["title"] == "While sending")
        }),
    )
    .await
    .expect("a request must not delay SQLite");
    rules.lock().unwrap().hold_updates = None;
    gate.notify_waiters();
    until(&mut ui, "drained", |s| {
        s.queued == 0 && s.db.issue("Z-3").unwrap().remote.as_ref().unwrap().rev == "2"
    })
    .await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-3"})).await["title"],
        "While sending"
    );
}

/// A question to the server may hang as long as it likes. What the person does meanwhile goes to the
/// disk and to the server.
#[tokio::test]
async fn kill_while_a_question_hangs() {
    let stack = Stack::new().await;
    for name in ["Alpha", "Beta"] {
        stack.issue(name).await;
    }
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    until(&mut ui, "in sync", |s| !s.offline && s.queued == 0).await;
    let question = Arc::new(Notify::new());
    rules.lock().unwrap().pause = Some(("/op/fact.list", question.clone()));
    let page = json!({"page": zack_proto::Id::new_v4()});
    let asked = ui.state.ask("fact.list", page);
    until(&mut ui, "no answer", |_| rules.lock().unwrap().waiting == 1).await;

    let quick = Duration::from_secs(5);
    edit_title(&mut ui, "Z-1", "Sent meanwhile");
    let sent = until(&mut ui, "sent", |s| {
        let i = s.db.issue("Z-1").unwrap();
        s.queued == 0 && i.title == "Sent meanwhile" && i.remote.as_ref().unwrap().rev == "2"
    });
    tokio::time::timeout(quick, sent)
        .await
        .expect("a question must not delay an edit");
    assert!(ui.state.answer(asked).is_none());

    // Now the edit has no answer either, and the app is gone.
    let update = Arc::new(Notify::new());
    rules.lock().unwrap().hold_updates = Some(update.clone());
    edit_title(&mut ui, "Z-2", "On disk");
    let stored = until(&mut ui, "on disk", |_| {
        let left = store::unsent(&file).unwrap();
        left.iter().any(|p| p.input["patch"]["title"] == "On disk")
    });
    tokio::time::timeout(quick, stored)
        .await
        .expect("a question must not delay SQLite");
    drop(ui);
    {
        let mut r = rules.lock().unwrap();
        (r.pause, r.hold_updates) = (None, None);
    }
    let mut ui = window(&login, &file);
    until(&mut ui, "after the restart", |s| {
        let i = s.db.issue("Z-2");
        s.queued == 0
            && i.is_some_and(|i| {
                i.title == "On disk" && i.remote.as_ref().is_some_and(|r| r.rev == "2")
            })
    })
    .await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-2"})).await["title"],
        "On disk"
    );
    question.notify_waiters();
    update.notify_waiters();
}

/// The round that an Undo falls into fails. The screen shows the Undo anyway.
#[tokio::test]
async fn an_undo_shows_although_the_round_fails() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    until(&mut ui, "in sync", |s| !s.offline && s.queued == 0).await;
    let gate = Arc::new(Notify::new());
    rules.lock().unwrap().pause = Some(("/sync", gate.clone()));
    wake(&mut ui);
    until(&mut ui, "a pull", |_| rules.lock().unwrap().waiting > 0).await;
    edit_title(&mut ui, "Z-1", "Never mind");
    ui.state.apply(Act::Undo { sure: true });
    until(&mut ui, "cancelled", |s| {
        let toast = s.toast.as_ref();
        toast.is_some_and(|t| t.text == "Unsent changes cancelled")
    })
    .await;
    rules.lock().unwrap().block = Some("/sync");
    gate.notify_waiters();
    let shown = until(&mut ui, "undone", |s| {
        s.db.issue("Z-1").unwrap().title == "Alpha"
    });
    tokio::time::timeout(Duration::from_secs(5), shown)
        .await
        .expect("an Undo must not wait for the network");
    assert!(ui.state.offline);
}

#[tokio::test]
async fn d_new_issue_with_a_link() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    rules.lock().unwrap().block = Some("/issue.create");
    ui.state.apply(Act::New("Fresh".into()));
    ui.state.apply(Act::Create);
    until(&mut ui, "blocked create", |s| {
        s.queued == 1 && s.unconfirmed
    })
    .await;
    let id = ui
        .state
        .db
        .issues
        .iter()
        .find(|i| i.title == "Fresh")
        .unwrap()
        .id
        .clone();
    ui.state.apply(Act::Block(id.clone(), "Z-1".into()));
    ui.state.apply(Act::Open(id));
    ui.state.comment.text = "On the new one".into();
    ui.state.apply(Act::Comment);
    until(&mut ui, "ordered", |s| s.queued == 3 && s.unconfirmed).await;
    rules.lock().unwrap().block = None;
    wake(&mut ui);
    until(&mut ui, "sent", |s| !s.offline && s.queued == 0).await;
    assert_eq!(
        stack
            .count("SELECT count(*) FROM issue_relations WHERE workspace_id=$1")
            .await,
        1
    );
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-2"})).await["comments"]["items"][0]["body"],
        "On the new one"
    );
}

#[tokio::test]
async fn h_access_change_and_a_cut() {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    let other = stack.issue("Beta").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-2").is_some()).await;
    ui.state.apply(Act::Open("Z-1".into()));
    ui.state.desc_edit.text = "Still typing".into();
    rules.lock().unwrap().cut_snapshot = true;
    stack
        .op(
            "issue.update",
            json!({"id":other["id"],"expected":"1","patch":{"scope":"private"}}),
        )
        .await;
    wake(&mut ui);
    until(&mut ui, "cut", |s| {
        s.offline && rules.lock().unwrap().snapshot_cuts > 0
    })
    .await;
    let cuts = rules.lock().unwrap().snapshot_cuts;
    ui.state.apply(Act::Priority(vec!["Z-1".into()], 4));
    let cache = Store::open(Some(&file)).unwrap();
    until(&mut ui, "edit under old snapshot", |s| {
        s.offline
            && s.queued == 0
            && rules.lock().unwrap().snapshot_cuts > cuts
            && cache.checkpoint(store::MAIN).unwrap().unwrap().0 == "0"
            && s.db.issue("Z-1").is_some_and(|i| i.prio == 4)
    })
    .await;
    assert_eq!(ui.state.desc_edit.text, "Still typing");
    assert_eq!(
        cache
            .rows()
            .unwrap()
            .iter()
            .filter(|r| r.kind == "issue")
            .count(),
        2
    );
    rules.lock().unwrap().cut_snapshot = false;
    wake(&mut ui);
    until(&mut ui, "new snapshot", |s| {
        !s.offline && s.db.issue("Z-1").unwrap().remote.as_ref().unwrap().rev == "2"
    })
    .await;
    assert_eq!(ui.state.desc_edit.text, "Still typing");
}

#[tokio::test]
async fn q_own_revision_after_a_restore() {
    let stack = Stack::new().await;
    let issue = stack.issue("Alpha").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    edit_title(&mut ui, "Z-1", "Mine");
    until(&mut ui, "saved", |s| {
        s.db.issue("Z-1").unwrap().remote.as_ref().unwrap().rev == "2"
    })
    .await;
    for sql in [
        "UPDATE issues SET rev=1,title='Alpha' WHERE workspace_id=$1 AND number=1",
        "UPDATE workspaces SET restores=restores+1,access_epoch=access_epoch+1 WHERE id=$1",
    ] {
        sqlx::query(sql)
            .bind(stack.ws)
            .execute(&stack.pool)
            .await
            .unwrap();
    }
    wake(&mut ui);
    until(&mut ui, "restored", |s| {
        s.db.issue("Z-1").unwrap().title == "Alpha"
    })
    .await;
    rules.lock().unwrap().block_updates = true;
    edit_title(&mut ui, "Z-1", "After restore");
    until(&mut ui, "offline", |s| s.unconfirmed).await;
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":"1","patch":{"title":"Theirs"}}),
        )
        .await;
    rules.lock().unwrap().block_updates = false;
    wake(&mut ui);
    until(&mut ui,"comparison", |s|matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"]=="After restore")).await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
        "Theirs"
    );
}

#[tokio::test]
async fn same_value_is_done_without_another_write_or_dialog() {
    let stack = Stack::new().await;
    let issue = stack.issue("Alpha").await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    until(&mut ui, "snapshot", |s| s.db.issue("Z-1").is_some()).await;
    rules.lock().unwrap().block_updates = true;
    edit_title(&mut ui, "Z-1", "Same");
    until(&mut ui, "blocked", |s| s.unconfirmed).await;
    stack
        .op(
            "issue.update",
            json!({"id":issue["id"],"expected":"1","patch":{"title":"Same"}}),
        )
        .await;
    rules.lock().unwrap().block_updates = false;
    wake(&mut ui);
    until(&mut ui, "settled", |s| !s.offline && s.queued == 0).await;
    assert!(
        ui.state.ov.is_none()
            && Store::open(Some(&file))
                .unwrap()
                .conflicts()
                .unwrap()
                .is_empty()
    );
    assert_eq!(
        stack.op("issue.get", json!({"ref":"Z-1"})).await["rev"],
        "2"
    );
}

#[tokio::test]
async fn contacts_and_notes_survive_offline_conflict_and_restore() {
    for restored in [false, true] {
        let stack = Stack::new().await;
        let (project, id, note) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
        stack.op("project.save",json!({"id":project,"expected":"0","name":"Fair","slug":"fair","tier":"firma","health":"unknown","archived":false})).await;
        stack
            .op(
                "contact.save",
                json!({"id":id,"expected":"0","name":"Alex","company":"Initial","project":project}),
            )
            .await;
        stack
            .op(
                "note.save",
                json!({"id":note,"contact":id,"expected":"0","text":"First"}),
            )
            .await;
        let (mut login, _) = intercept(&stack).await;
        let upstream = login.origin.clone();
        let (port, proxy) = relay(&upstream, 0).await;
        login.origin = format!("http://127.0.0.1:{port}");
        let home = Temp::new();
        let file = home.0.join("db");
        let mut ui = window(&login, &file);
        let contact = id.to_string();
        until(&mut ui, "contact", |s| {
            s.db.contact(&contact).is_some_and(|c| !c.notes.is_empty())
        })
        .await;
        proxy.abort();
        assert!(proxy.await.unwrap_err().is_cancelled());
        ui.state
            .apply(Act::Contact(ContactAct::Open(contact.clone())));
        ui.state
            .apply(Act::Contact(ContactAct::FixNote(note.to_string())));
        ui.state.contacts.words.text = "Local note".into();
        ui.state.contacts.company.text = "Local company".into();
        ui.state.apply(Act::Contact(ContactAct::Close));
        until(&mut ui, "offline", |s| s.offline && s.queued == 2).await;
        drop(ui);
        if restored {
            sqlx::query(
                "UPDATE workspaces SET restores=restores+1,access_epoch=access_epoch+1 WHERE id=$1",
            )
            .bind(stack.ws)
            .execute(&stack.pool)
            .await
            .unwrap();
        } else {
            stack
                .op(
                    "contact.save",
                    json!({"id":id,"expected":"1","company":"Remote"}),
                )
                .await;
            stack
                .op(
                    "note.save",
                    json!({"id":note,"expected":"1","text":"Remote note"}),
                )
                .await;
        }
        let (_, proxy) = relay(&upstream, port).await;
        let cache = Store::open(Some(&file)).unwrap();
        let mut ui = window(&login, &file);
        until(&mut ui, "two refusals", |s| {
            !s.offline
                && cache.conflicts().unwrap().len() == 2
                && cache.pending().unwrap().is_empty()
        })
        .await;
        let reason = if restored {
            "cursor_expired"
        } else {
            "stale_revision"
        };
        assert!(
            cache
                .conflicts()
                .unwrap()
                .iter()
                .all(|c| c.2["code"] == reason)
        );
        drop(ui);
        let mut ui = window(&login, &file);
        for (field, local) in [("text", "Local note"), ("company", "Local company")] {
            until(
                &mut ui,
                local,
                |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input[field]==local),
            )
            .await;
            ui.frame(0.);
            assert!(
                ui.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some(local))
            );
            ui.state.apply(Act::CloseOverlay);
        }
        until(&mut ui, "both reviewed", |_| {
            cache.conflicts().unwrap().is_empty()
        })
        .await;
        let c = ui.state.db.contact(&contact).unwrap();
        assert_eq!(c.company, if restored { "Initial" } else { "Remote" });
        assert_eq!(
            c.notes[0].text,
            if restored { "First" } else { "Remote note" }
        );
        proxy.abort();
    }
}

fn paragraph(ui: &mut Window, index: usize, text: &str) {
    ui.state.apply(Act::OpenPage("notes".into()));
    ui.state.apply(Act::Edit(index));
    ui.state.block_edit.text = text.into();
    ui.state.apply(Act::EndEdit);
}

/// For each network wait, keep typing while the exchange is still suspended.
/// Then fail every read-back, restart, and save a different paragraph.
#[tokio::test]
async fn words_survive_every_wait_and_a_restart_before_read_back() {
    for point in ["/whoami", "/page.save", "answer", "/sync", "/sync?since=0&"] {
        let stack = Stack::new().await;
        stack.issue("Alpha").await;
        let page = Id::new_v4();
        stack
            .op(
                "page.save",
                json!({"id":page,"expected":"0","slug":"notes","title":"Notes",
            "markdown":"One\n\nTwo","purpose":"knowledge","scope":"workspace"}),
            )
            .await;
        let (login, rules) = intercept(&stack).await;
        let home = Temp::new();
        let file = home.0.join("db");
        let mut ui = window(&login, &file);
        until(&mut ui, "snapshot", |s| s.db.page("notes").is_some()).await;
        let cache = Store::open(Some(&file)).unwrap();
        let gate = Arc::new(Notify::new());
        rules.lock().unwrap().pause = Some((point, gate.clone()));
        match point {
            "/whoami" => {
                drop(ui);
                ui = window(&login, &file);
            }
            _ => {
                if point == "/sync?since=0&" {
                    // Invalidate the delta so the worker must make a second request.
                    sqlx::query("UPDATE workspaces SET access_epoch=access_epoch+1 WHERE id=$1")
                        .bind(stack.ws)
                        .execute(&stack.pool)
                        .await
                        .unwrap();
                }
                paragraph(&mut ui, 0, "Mine first");
            }
        }
        until(&mut ui, point, |s| {
            s.db.page("notes").is_some() && rules.lock().unwrap().waiting > 0
        })
        .await;
        if point == "/whoami" {
            paragraph(&mut ui, 0, "Mine first");
        }
        edit_title(&mut ui, "Z-1", "During wait");
        let on_disk = |body: &str| {
            cache
                .rows()
                .unwrap()
                .iter()
                .any(|r| r.kind == "page" && r.data["markdown"] == body)
        };
        tokio::time::timeout(
            Duration::from_secs(3),
            until(&mut ui, point, |s| {
                assert_eq!(
                    s.db.page("notes").unwrap().body[0].source(),
                    "Mine first",
                    "{point}"
                );
                assert_eq!(s.db.issue("Z-1").unwrap().title, "During wait", "{point}");
                let pending = cache.pending().unwrap();
                pending
                    .iter()
                    .any(|p| p.input["patch"]["title"] == "During wait")
                    && (pending
                        .iter()
                        .any(|p| p.input["markdown"] == "Mine first\n\nTwo")
                        || on_disk("Mine first\n\nTwo"))
            }),
        )
        .await
        .unwrap_or_else(|_| panic!("text missing from disk during {point}"));
        {
            let mut r = rules.lock().unwrap();
            r.pause = None;
            r.block = Some("/sync");
        }
        gate.notify_one();
        until(&mut ui, point, |s| {
            s.offline
                && s.queued == 0
                && cache.pending().unwrap().is_empty()
                && on_disk("Mine first\n\nTwo")
        })
        .await;
        // A new command used to publish the old row here.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                // A command during the automatic retry is stored without
                // publishing. Keep checking until we see a new projection.
                wake(&mut ui);
                tokio::time::sleep(Duration::from_millis(50)).await;
                ui.update(|s, tx| {
                    s.poll(0., tx);
                });
                let p = ui.state.db.page("notes").unwrap();
                assert_eq!(p.body[0].source(), "Mine first", "{point}");
                if p.remote.as_ref().unwrap().rev == "2" {
                    break;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("missing new projection after {point}"));
        drop(ui);
        let mut ui = window(&login, &file);
        until(&mut ui, point, |s| {
            s.offline && s.db.page("notes").is_some()
        })
        .await;
        assert_eq!(
            ui.state.db.page("notes").unwrap().body[0].source(),
            "Mine first",
            "{point}"
        );
        assert_eq!(
            ui.state.db.issue("Z-1").unwrap().title,
            "During wait",
            "{point}"
        );
        paragraph(&mut ui, 1, "Mine second");
        let both = "Mine first\n\nMine second";
        until(&mut ui, point, |_| on_disk(both)).await;
        rules.lock().unwrap().block = None;
        wake(&mut ui);
        until(&mut ui, point, |s| {
            !s.offline
                && s.queued == 0
                && s.db.page("notes").unwrap().remote.as_ref().unwrap().rev == "3"
        })
        .await;
        assert_eq!(
            stack
                .op("page.get", json!({"ref":format!("page:{page}")}))
                .await["markdown"],
            both,
            "{point}"
        );
        assert_eq!(
            stack.op("issue.get", json!({"ref":"Z-1"})).await["title"],
            "During wait",
            "{point}"
        );
        assert_eq!(rules.lock().unwrap().page_posts, 2, "{point}");
        assert!(cache.conflicts().unwrap().is_empty(), "{point}");
    }
}

/// The real server rejects an obsolete base. A page needs a comparison. Independent fields of a
/// contact or a project go on by themselves after reading the current revision.
#[tokio::test]
async fn a_failed_pull_between_edits_cannot_hide_somebody_elses_words() {
    let stack = Stack::new().await;
    let (page, project, contact) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    let notes = |expected: &str, first: &str| {
        json!({"id":page,"expected":expected,"slug":"notes",
        "title":"Notes","markdown":format!("{first}\n\nThree\n\nFive"),"purpose":"knowledge","scope":"workspace"})
    };
    let shop = |expected: &str, goal: &str| {
        json!({"id":project,"expected":expected,"name":"Shop","slug":"shop",
        "tier":"firma","health":"unknown","archived":false,"goal":goal})
    };
    stack.op("page.save", notes("0", "One")).await;
    stack.op("project.save", shop("0", "Original")).await;
    stack
        .op(
            "contact.save",
            json!({"id":contact,"expected":"0","name":"Alex","project":project}),
        )
        .await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    let id = contact.to_string();
    until(&mut ui, "snapshot", |s| s.db.contact(&id).is_some()).await;
    rules.lock().unwrap().block = Some("/sync");
    stack.op("page.save", notes("1", "Their paragraph")).await;
    stack.op("project.save", shop("1", "Their goal")).await;
    stack
        .op(
            "contact.save",
            json!({"id":contact,"expected":"1","name":"Their name"}),
        )
        .await;

    paragraph(&mut ui, 1, "My third");
    ui.state.live.as_mut().unwrap().send(
        "project.save",
        "1".into(),
        json!({"id":project,"expected":"1","name":"My shop"}),
    );
    ui.state.apply(Act::Contact(ContactAct::Open(id.clone())));
    ui.state.contacts.company.text = "My company".into();
    ui.state.apply(Act::Contact(ContactAct::Close));
    until(&mut ui, "first three", |s| s.offline && s.queued == 3).await;
    paragraph(&mut ui, 2, "My fifth");
    ui.state.apply(Act::OpenProject("shop".into()));
    ui.state.apply(Act::Health(Health::Risk));
    ui.state.apply(Act::Contact(ContactAct::Open(id.clone())));
    ui.state.contacts.phone.text = "555123".into();
    ui.state.apply(Act::Contact(ContactAct::Close));
    until(&mut ui, "second three", |s| s.offline && s.queued == 6).await;
    rules.lock().unwrap().block = None;
    wake(&mut ui);

    // Keep the colleague's version and reapply only the two local changes
    // from the preserved draft. Never retry an old whole page blindly.
    until(
        &mut ui,
        "the page to compare",
        |s| matches!(&s.ov, Some(Overlay::Conflict(p)) if p.op == "page.save"),
    )
    .await;
    let Some(Overlay::Conflict(p)) = &ui.state.ov else {
        unreachable!()
    };
    assert_eq!(p.base_rev, "1");
    let draft = p.input["markdown"].as_str().unwrap().to_owned();
    ui.state.apply(Act::CloseOverlay);
    assert_eq!(
        ui.state.db.page("notes").unwrap().body[0].source(),
        "Their paragraph"
    );
    assert_eq!(draft, "One\n\nMy third\n\nMy fifth");
    for (index, text) in draft.split("\n\n").enumerate().skip(1) {
        paragraph(&mut ui, index, text);
    }
    until(&mut ui, "all three", |s| {
        assert!(!matches!(&s.ov, Some(Overlay::Conflict(p)) if p.op == "project.save"));
        let c = s.db.contact(&id).unwrap();
        let p = s.db.project("shop").unwrap();
        !s.offline
            && s.queued == 0
            && c.name == "Their name"
            && c.company == "My company"
            && c.phone == "555123"
            && p.name == "My shop"
            && p.goal == "Their goal"
            && p.health == Health::Risk
            && p.remote.as_ref().unwrap().rev == "4"
            && s.db.page("notes").unwrap().remote.as_ref().unwrap().rev == "4"
    })
    .await;
    assert_eq!(
        stack
            .op("page.get", json!({"ref":format!("page:{page}")}))
            .await["markdown"],
        "Their paragraph\n\nMy third\n\nMy fifth"
    );
    assert_eq!(stack.count("SELECT count(*) FROM projects WHERE workspace_id=$1 AND goal='Their goal' AND name='My shop' AND health='at_risk'").await, 1);
    assert_eq!(stack.count("SELECT count(*) FROM contacts WHERE workspace_id=$1 AND name='Their name' AND company='My company' AND phone='555123'").await, 1);
}

#[tokio::test]
async fn editing_yesterdays_meeting_while_its_creation_is_in_flight() {
    let stack = Stack::new().await;
    let (project, contact) = (Id::new_v4(), Id::new_v4());
    stack
        .op(
            "project.save",
            json!({"id":project,"expected":"0","name":"Shop","slug":"shop",
        "tier":"firma","health":"unknown","archived":false}),
        )
        .await;
    stack
        .op(
            "contact.save",
            json!({"id":contact,"expected":"0","name":"Alex","project":project}),
        )
        .await;
    let (login, rules) = intercept(&stack).await;
    let home = Temp::new();
    let file = home.0.join("db");
    let mut ui = window(&login, &file);
    let id = contact.to_string();
    until(&mut ui, "contact", |s| s.db.contact(&id).is_some()).await;
    let gate = Arc::new(Notify::new());
    rules.lock().unwrap().pause = Some(("/note.save", gate.clone()));
    ui.state.apply(Act::Contact(ContactAct::Open(id.clone())));
    ui.state.apply(Act::Contact(ContactAct::Meeting(true)));
    ui.state.apply(Act::Contact(ContactAct::Day(1)));
    ui.state.contacts.note.text = "Call".into();
    ui.state.apply(Act::Contact(ContactAct::SaveNote));
    until(&mut ui, "sending meeting", |_| {
        rules.lock().unwrap().waiting > 0
    })
    .await;
    let note = ui.state.db.contact(&id).unwrap().notes[0].id.clone();
    ui.state.apply(Act::Contact(ContactAct::FixNote(note)));
    ui.state.contacts.words.text = "Call in May".into();
    ui.state.apply(Act::Contact(ContactAct::Close));
    let cache = Store::open(Some(&file)).unwrap();
    until(&mut ui, "both edits", |_| {
        cache.pending().unwrap().len() == 2
    })
    .await;
    let pending = cache.pending().unwrap();
    assert!(pending[0].input["at"].as_str().unwrap().ends_with("+00:00"));
    assert_eq!(pending[1].base_rev, "0");
    rules.lock().unwrap().pause = None;
    gate.notify_one();
    until(&mut ui, "corrected meeting", |s| {
        assert!(!matches!(s.ov, Some(Overlay::Conflict(_))));
        s.queued == 0
            && s.db
                .contact(&id)
                .unwrap()
                .notes
                .first()
                .is_some_and(|n| n.rev == "2" && n.text == "Call in May" && n.meeting)
    })
    .await;
    assert_eq!(rules.lock().unwrap().note_bases, ["0", "1"]);
    assert_eq!(stack.count("SELECT count(*) FROM contact_notes WHERE workspace_id=$1 AND kind='meeting' AND text='Call in May' AND rev=2").await, 1);
}
