use super::*;
use zack_app::{
    state::{Act, Overlay, Screen, State, ToastAct, plan, wiki::Do},
    sync, views,
};

type Window = rune::Runtime<State>;

fn window(login: &sync::Login, file: &Path) -> Window {
    let handle = sync::start(login.clone(), Some(file.into()), || {}).unwrap();
    Window::new(
        State::live(handle),
        views::view,
        (1440., 900.),
        rune::Env::new(true, 1.),
    )
}

async fn until(ui: &mut Window, what: &str, ready: impl Fn(&State) -> bool) {
    let end = Instant::now() + Duration::from_secs(25);
    loop {
        ui.update(|s, tx| {
            s.poll(0., tx);
        });
        if ready(&ui.state) {
            return;
        }
        let toast = ui.state.toast.as_ref();
        assert!(
            Instant::now() < end && !toast.is_some_and(|t| matches!(t.act, ToastAct::Retry(_))),
            "{what}: {toast:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn desktop_writes() {
    let stack = Stack::new().await;
    let (key, tokens) = stack.desktop().await;
    let (port, proxy) = relay(&stack.origin, 0).await;
    let login = sync::Login {
        origin: format!("http://127.0.0.1:{port}"),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let home = Temp::new();
    let file = home.0.join("replica.sqlite3");
    let mut ui = window(&login, &file);
    until(&mut ui, "sign-in", |s| !s.db.me.is_empty()).await;
    ui.state.apply(Act::Go(Screen::Issues));
    ui.state.apply(Act::New(String::new()));
    ui.state.draft.title.text = "Check the invoice".into();
    macro_rules! act {
        ($a:expr) => {{
            let action = $a;
            write(&stack, &mut ui, &file, action).await
        }};
    }
    let title = ui.state.draft.title.text.clone();
    ui.state.draft.title.text = "x".repeat(181);
    ui.state.draft.desc.text = "Keep my notes".into();
    ui.state.apply(Act::Create);
    until(&mut ui, "edit refused issue", |s| {
        matches!(s.ov, Some(zack_app::state::Overlay::NewIssue))
    })
    .await;
    assert_eq!(ui.state.draft.desc.text, "Keep my notes");
    assert_eq!(ui.state.draft.title.text.len(), 181);
    assert!(ui.state.toast.as_ref().unwrap().text.contains("180"));
    assert_eq!(
        stack
            .count("SELECT count(*) FROM issues WHERE workspace_id=$1")
            .await,
        0
    );
    ui.state.draft.title.text = title;
    act!(Act::Create);
    ui.frame(0.);
    assert!(
        ui.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Check the invoice"))
    );
    let issue = stack.op("issue.get", json!({"ref":"Z-1"})).await;
    assert_eq!(issue["title"], ui.state.db.issue("Z-1").unwrap().title);
    let id = String::from("Z-1");
    ui.state.apply(Act::Open(id.clone()));
    ui.state.title_edit.text = "Review invoice".into();
    ui.state.desc_edit.text = "Check tax".into();
    act!(Act::Close);
    assert_eq!(ui.state.db.issue(&id).unwrap().desc, "Check tax");
    ui.state.apply(Act::Open(id.clone()));
    ui.state.title_edit.text = "First writer".into();
    let base = ui.state.db.issue(&id).unwrap().remote.clone().unwrap();
    stack
        .op(
            "issue.update",
            json!({"id":base.id,"expected":base.rev,"patch":{"title":"Second writer"}}),
        )
        .await;
    until(&mut ui, "concurrent change", |s| {
        s.db.issue(&id).unwrap().title == "Second writer"
    })
    .await;
    ui.state.apply(Act::Close);
    until(&mut ui, "compare both titles", |s| {
        matches!(s.ov, Some(Overlay::Conflict(_)))
    })
    .await;
    assert_eq!(
        stack.op("issue.get", json!({"ref":id})).await["title"],
        "Second writer"
    );
    ui.frame(0.);
    for label in ["First writer", "Second writer", "Use mine", "Keep current"] {
        assert!(
            ui.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(label)),
            "missing {label}"
        );
    }
    let Some(Overlay::Conflict(p)) = &ui.state.ov else {
        unreachable!()
    };
    act!(Act::Retry(p.key.clone()));
    assert_eq!(ui.state.db.issue(&id).unwrap().title, "First writer");
    act!(Act::Undo { sure: false });
    assert_eq!(ui.state.db.issue(&id).unwrap().title, "Second writer");
    let original = ui.state.db.issue(&id).unwrap().prio;
    act!(Act::Priority(vec![id.clone()], 4));
    assert_eq!(ui.state.db.issue(&id).unwrap().prio, 4);
    act!(Act::Undo { sure: false });
    assert_eq!(ui.state.db.issue(&id).unwrap().prio, original);
    // Sync carries comments, not the audit trail. Supply the selected activity
    // with an actual event from the server and exercise the separate row action.
    act!(Act::Priority(vec![id.clone()], 3));
    let events = stack
        .op("event.list", json!({"subject":id,"limit":1}))
        .await;
    let event = &events["items"][0];
    assert_eq!(event["op"], "issue.update");
    ui.state.db.issue_mut(&id).unwrap().act.insert(
        0,
        zack_app::model::Activity {
            event: Some(text(&event["id"]).into()),
            ..Default::default()
        },
    );
    act!(Act::UndoActivity(id.clone(), 0));
    // That was no step of this window. The last one is the priority, which is taken back already.
    until(&mut ui, "taken back", |s| {
        s.queued == 0 && s.db.issue(&id).unwrap().prio == original
    })
    .await;
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "taken back only once", |s| {
        s.toast
            .as_ref()
            .is_some_and(|t| t.text.contains("Could not undo"))
    })
    .await;
    assert_eq!(ui.state.db.issue(&id).unwrap().prio, original);
    act!(Act::Assign(vec![id.clone()], String::new()));
    assert!(ui.state.db.issue(&id).unwrap().who.is_empty());
    act!(Act::Status(vec![id.clone()], St::Working));
    assert_eq!(ui.state.db.issue(&id).unwrap().st, St::Working);
    ui.state.apply(Act::Open(id.clone()));
    ui.state.comment.text = "Looks good".into();
    act!(Act::Comment);
    assert_eq!(ui.state.db.issue(&id).unwrap().act[0].text, "Looks good");
    // The preceding comment is still in the window's undo history.
    // Cancelling the second comment must never send it to the server.
    disconnect(&mut ui, proxy, &login, &file).await;
    assert!(ui.state.can_undo());
    ui.state.comment.text = "Cancelled".into();
    ui.state.apply(Act::Comment);
    until(&mut ui, "offline comment", |s| s.offline && s.queued == 1).await;
    let cancelled = store::unsent(&file).unwrap().pop().unwrap();
    ui.state.apply(Act::Undo { sure: false });
    until(&mut ui, "offline undo", |s| s.offline && s.queued == 0).await;
    assert!(store::unsent(&file).unwrap().is_empty());
    ui.state.comment.text = "Replay me".into();
    ui.state.apply(Act::Comment);
    until(&mut ui, "offline replay", |s| s.offline && s.queued == 1).await;
    let pending = store::unsent(&file).unwrap().pop().unwrap();
    ui.state.title_edit.text = "First offline title".into();
    ui.state.commit_inspector();
    ui.state.title_edit.text = "Offline title".into();
    ui.state.commit_inspector();
    ui.state.desc_edit.text = "Offline description".into();
    ui.state.apply(Act::Close);
    until(&mut ui, "separate offline edits", |s| {
        s.offline && s.queued == 4
    })
    .await;
    let base = ui.state.db.issue(&id).unwrap().remote.clone().unwrap();
    drop(ui);
    // All three queued edits must survive a change to an unrelated field.
    stack
        .op(
            "issue.update",
            json!({"id":base.id,"expected":base.rev,"patch":{"priority":"high"}}),
        )
        .await;
    let (_, proxy) = relay(&stack.origin, port).await;
    ui = window(&login, &file);
    until(&mut ui, "restart", |s| {
        s.db.issue(&id).is_some_and(|i| i.act.len() == 2)
            && store::unsent(&file).unwrap().is_empty()
    })
    .await;
    check(&stack, &mut ui, "replay").await;
    assert!(ui.state.ov.is_none());
    assert_eq!(ui.state.db.issue(&id).unwrap().title, "Offline title");
    assert_eq!(ui.state.db.issue(&id).unwrap().desc, "Offline description");
    let comments = stack.op("issue.get", json!({"ref":id})).await;
    assert_eq!(comments["priority"], "high");
    let bodies: Vec<_> = comments["comments"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| text(&c["body"]))
        .collect();
    assert_eq!(bodies, ["Looks good", "Replay me"]);
    for (comment, expected) in [(cancelled, 0), (pending, 1)] {
        let receipts: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM operation_receipts WHERE workspace_id=$1 AND idempotency_key=$2",
        )
        .bind(stack.ws)
        .bind(comment.key)
        .fetch_one(&stack.pool)
        .await
        .unwrap();
        assert_eq!(receipts, expected);
    }
    ui.state.apply(Act::Close);

    ui.state.apply(Act::NewProject);
    ui.state.draft.title.text = "Billing".into();
    ui.state
        .apply(Act::DraftMenu(zack_app::state::Prop::Target));
    ui.state.apply(Act::MenuRun(2));
    let target = ui.state.draft.target.clone();
    let date = chrono::NaiveDate::parse_from_str(&target, "%b %d %Y").unwrap();
    act!(Act::CreateProject);
    assert_eq!(ui.state.db.project("billing").unwrap().target, target);
    let stored: String = sqlx::query_scalar(
        "SELECT target_date::text FROM projects WHERE workspace_id=$1 AND slug='billing'",
    )
    .bind(stack.ws)
    .fetch_one(&stack.pool)
    .await
    .unwrap();
    assert_eq!(stored, date.to_string());
    ui.state.apply(Act::OpenProject("billing".into()));
    act!(Act::Health(Health::Risk));
    assert_eq!(ui.state.db.project("billing").unwrap().health, Health::Risk);
    // As the end of its bar on the roadmap does it.
    let ends = ui.state.db.project("billing").unwrap().to.unwrap();
    for (act, day) in [
        (
            Act::Plan(plan::Do::Put(plan::Drag {
                of: plan::Bar::Project("billing".into()),
                from: None,
                to: Some(ends + 9),
            })),
            date + chrono::Duration::days(9),
        ),
        (Act::Undo { sure: false }, date),
    ] {
        act!(act);
        let stored: String = sqlx::query_scalar(
            "SELECT target_date::text FROM projects WHERE workspace_id=$1 AND slug='billing'",
        )
        .bind(stack.ws)
        .fetch_one(&stack.pool)
        .await
        .unwrap();
        assert_eq!(stored, day.to_string());
    }
    act!(Act::Move(vec![id.clone()], "billing".into()));
    assert_eq!(ui.state.db.issue(&id).unwrap().project, "billing");
    for status in [St::Needs, St::Blocked] {
        ui.state.filter.st = vec![status];
        assert!(!ui.state.can_save_view());
        ui.state.apply(Act::SaveView);
        assert!(ui.state.db.views.is_empty());
    }
    stack
        .op(
            "label.save",
            json!({"id":Id::new_v4(),"expected":"0","name":"Tax","color":"#6B84A8"}),
        )
        .await;
    until(&mut ui, "label", |s| s.db.label_ids.contains_key("Tax")).await;
    let filter = zack_app::model::Filter {
        st: vec![St::Todo],
        project: vec!["billing".into()],
        label: vec!["Tax".into()],
        agent: Some(true),
        draft: true,
        prio: vec![4, 3],
        ..Default::default()
    };
    ui.state.apply(Act::SetFilter(filter.clone().into()));
    ui.state.apply(Act::Board(true));
    act!(Act::SaveView);
    assert_eq!(ui.state.db.views.len(), 1);
    let name = ui.state.db.views[0].id.clone();
    ui.state.apply(Act::ClearFilter);
    ui.state.apply(Act::Board(false));
    ui.state.apply(Act::View(name));
    assert!(ui.state.is_board());
    assert_eq!(ui.state.filter, filter);

    act!(Act::Wiki(Do::New(None, false)));
    title_page(&mut ui, "Notes");
    act!(Act::Go(Screen::Wiki));
    ui.state.apply(Act::OpenPage("notes".into()));
    type_page(&mut ui, "Check tax");
    act!(Act::Go(Screen::Wiki));
    assert_eq!(ui.state.db.page("notes").unwrap().md, "Check tax");

    ui.state.question.text = "Which invoice?".into();
    act!(Act::Ask(id.clone()));
    let q = ui.state.db.inbox[0].id.clone();
    // Navigating away from a dirty inspector commits exactly that edit.
    for action in [
        Act::Go(Screen::Issues),
        Act::Open(id.clone()),
        Act::OpenPage("notes".into()),
        Act::OpenProject("billing".into()),
        Act::Item(q.clone()),
        Act::View("All".into()),
    ] {
        ui.state.apply(Act::Open(id.clone()));
        let title = format!("Leaving via {action:?}");
        ui.state.title_edit.text = title.clone();
        act!(action);
        assert_eq!(ui.state.db.issue(&id).unwrap().title, title);
    }
    ui.state.apply(Act::Go(Screen::Issues));
    ui.hooks.on_key_capture = Some(zack_app::keys::capture);
    for key in [rune::Key::Escape, rune::Key::Enter] {
        ui.state.apply(Act::Open(id.clone()));
        ui.frame(0.);
        ui.frame(0.3);
        ui.update(|_, tx| tx.focus("issue-title", false));
        ui.frame(0.5);
        ui.update(|_, tx| assert!(tx.text_focused(), "{key:?}"));
        let rev = ui
            .state
            .db
            .issue(&id)
            .unwrap()
            .remote
            .as_ref()
            .unwrap()
            .rev
            .clone();
        let title = format!("Leaving via {key:?}");
        ui.state.title_edit = rune::TextEdit::new(&title);
        ui.key(rune::KeyEvent {
            key,
            mods: Default::default(),
        });
        ui.frame(1. / 60.);
        assert_eq!(ui.state.db.issue(&id).unwrap().title, title);
        until(&mut ui, "keyboard commit", |s| {
            s.db.issue(&id).unwrap().remote.as_ref().unwrap().rev != rev
        })
        .await;
        assert_eq!(
            stack.op("issue.get", json!({"ref":id})).await["title"],
            title
        );
    }
    ui.state.apply(Act::Close);
    act!(Act::Snooze(q.clone(), Snooze::Hour));
    assert_eq!(ui.state.db.snoozed[0].id, q);
    ui.state.question.text = "Which month?".into();
    act!(Act::Ask(id.clone()));
    let q = ui.state.db.inbox[0].id.clone();
    ui.state
        .reply
        .insert(q.clone(), rune::TextEdit::new("July"));
    act!(Act::Reply(q.clone()));
    assert!(ui.state.ask(&q).is_none());
    let card = format!("d-{q}");
    let card = ui.state.db.quiet.iter().find(|c| c.id == card).unwrap();
    assert!(card.text.contains("July"));
    assert!(card.receipt == zack_app::model::Receipt::None);
    // The server would refuse it, so the app does not even ask.
    let undone = "SELECT count(*) FROM audit_events WHERE workspace_id=$1 AND op='event.undo'";
    let before = stack.count(undone).await;
    ui.state.apply(Act::Undo { sure: false });
    let said = ui.state.toast.as_ref().unwrap();
    assert_eq!(said.text, "This is final and has no undo.");
    until(&mut ui, "nothing to send", |s| s.queued == 0).await;
    assert_eq!(stack.count(undone).await, before);
    let input = json!({"id":q,"expected":"2","reason":"Changed my mind"});
    let request = stack
        .browser(Method::POST, "/api/v1/op/request.stop")
        .header(CONTENT_TYPE, JSON)
        .header("idempotency-key", format!("owner-{}", Id::new_v4()));
    let refused = stack.send(request.body(input.to_string())).await.is(409);
    let refused = refused.json()["error"].take();
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("An answer is final")
    );
    assert!(refused["next_step"].as_str().unwrap().contains("comment"));
    ui.state.question.text = "Still needed?".into();
    act!(Act::Ask(id.clone()));
    let q = ui.state.db.inbox[0].id.clone();
    act!(Act::Dismiss(q.clone()));
    assert!(ui.state.ask(&q).is_none());
    // Review two drafts. Only the accepted one gets a number.
    let (a, b) = tokio::join!(stack.cli("Writer"), stack.cli("Runner"));
    let owner = &tokens["actor_id"];
    let mut agent = window(
        &sync::Login::from_profile(&a.profile_path()).unwrap(),
        &home.0.join("agent"),
    );
    until(&mut agent, "agent identity", |s| !s.db.me.is_empty()).await;
    let me = agent
        .state
        .db
        .who
        .iter()
        .find(|w| w.id == agent.state.db.me)
        .unwrap();
    assert_eq!(me.remote.as_ref().unwrap().id, a.field("actor_id"));
    agent.state.apply(Act::New(String::new()));
    assert_eq!(agent.state.draft.who, agent.state.db.me);
    for approve in [false, true] {
        agent.state.apply(Act::New(String::new()));
        agent.state.draft.title.text = "Follow up".into();
        agent.state.apply(Act::Create);
        if !approve {
            agent.state.source_ref.text = "Z-999999".into();
            agent.state.evidence.text = "Check invoice details".into();
            agent.state.apply(Act::SubmitEvidence);
            until(&mut agent, "invalid source", |s| {
                matches!(s.ov, Some(Overlay::Evidence))
            })
            .await;
            drop(agent);
            agent = window(
                &sync::Login::from_profile(&a.profile_path()).unwrap(),
                &home.0.join("agent"),
            );
            until(&mut agent, "restore rejected proof", |s| {
                matches!(s.ov, Some(Overlay::Evidence))
            })
            .await;
            assert_eq!(agent.state.evidence.text, "Check invoice details");
            assert_eq!(agent.state.draft.title.text, "Follow up");
        }
        send_proof(&mut agent, "Sent for review").await;
        assert!(
            Store::open(Some(&home.0.join("agent")))
                .unwrap()
                .conflicts()
                .unwrap()
                .is_empty()
        );
        until(&mut ui, "draft", |s| s.db.issues.iter().any(|i| i.draft)).await;
        let draft_id = ui
            .state
            .db
            .issues
            .iter()
            .find(|i| i.draft)
            .unwrap()
            .id
            .clone();
        if approve {
            // The row shows a title only, so its button leads to the card.
            ui.state.apply(Act::Approve(draft_id.clone()));
            let card = draft_id.strip_prefix("draft-").unwrap();
            assert_eq!(ui.state.item.as_deref(), Some(card));
            assert!(ui.state.screen == Screen::Inbox);
            act!(Act::Choose(card.into(), 0));
        } else {
            act!(Act::Discard(draft_id));
        }
        assert_eq!(ui.state.db.issue("Z-2").is_some(), approve);
    }
    agent.state.apply(Act::Priority(vec![id.clone()], 1));
    send_proof(&mut agent, "Saved").await;
    until(&mut agent, "priority", |s| {
        s.db.issue(&id).unwrap().prio == 1
    })
    .await;
    until(&mut ui, "agent priority", |s| {
        s.db.issue(&id).unwrap().prio == 1
    })
    .await;
    // Only the title changes below. The proposal has the text as somebody wrote it.
    let written = "# Invoices\n\nFirst line  \nsecond line\\\nthird line\nfourth line\n\n\
        ```sql\nselect 1;\n\n  -- two\n```\n";
    let page = stack.op("page.get", json!({"ref": "wiki:notes"})).await;
    stack
        .op(
            "page.save",
            json!({"id": page["id"], "expected": page["rev"], "slug": "notes", "title": "Notes",
                "markdown": written, "purpose": page["purpose"], "scope": page["scope"]}),
        )
        .await;
    until(&mut agent, "page", |s| {
        s.db.page("notes").is_some_and(|p| p.md == written)
    })
    .await;
    agent.state.apply(Act::OpenPage("notes".into()));
    title_page(&mut agent, "Invoice notes");
    // Nobody is asked while they write. The edit waits here, and closing the question keeps it.
    agent.state.apply(Act::Go(Screen::Wiki));
    assert!(agent.state.ov.is_none());
    let why = |s: &State| s.kept().and_then(|k| k.why.clone());
    let reason = why(&agent.state);
    assert!(reason.is_some());
    agent.state.wiki_save();
    agent.state.live.as_mut().unwrap().settle().unwrap();
    agent = window(
        &sync::Login::from_profile(&a.profile_path()).unwrap(),
        &home.0.join("agent"),
    );
    until(&mut agent, "page", |s| s.db.page("notes").is_some()).await;
    agent.state.apply(Act::OpenPage("notes".into()));
    until(&mut agent, "words", |s| s.kept().is_some()).await;
    assert_eq!(why(&agent.state), reason);
    agent.state.apply(Act::Wiki(Do::Again));
    assert!(matches!(agent.state.ov, Some(Overlay::Evidence)));
    agent.state.apply(Act::CloseOverlay);
    let mine = |s: &State| s.kept().map(|k| k.mine.title.clone());
    assert_eq!(mine(&agent.state).as_deref(), Some("Invoice notes"));
    // Putting the page away is another matter. The server says no, and the words are still here.
    agent.state.apply(Act::Wiki(Do::Archive("notes".into())));
    assert!(matches!(agent.state.ov, Some(Overlay::Evidence)));
    agent.state.source_ref.text = "Z-1".into();
    agent.state.evidence.text = "Check invoice details".into();
    agent.state.apply(Act::SubmitEvidence);
    until(&mut agent, "refused", |s| {
        matches!(s.ov, Some(Overlay::Evidence))
    })
    .await;
    agent.state.apply(Act::CloseOverlay);
    until(&mut agent, "page", |s| s.db.page("notes").is_some()).await;
    agent.state.apply(Act::OpenPage("notes".into()));
    assert_eq!(mine(&agent.state).as_deref(), Some("Invoice notes"));
    assert_eq!(agent.state.wiki.title.text, "Invoice notes");
    // It leaves with a proof, and comes back when the server refuses that one.
    agent.state.apply(Act::Wiki(Do::Again));
    agent.state.source_ref.text = "Z-999".into();
    agent.state.evidence.text = "Check invoice details".into();
    agent.state.apply(Act::SubmitEvidence);
    assert_eq!(mine(&agent.state), None);
    until(&mut agent, "words", |s| s.kept().is_some()).await;
    assert_eq!(mine(&agent.state).as_deref(), Some("Invoice notes"));
    // The page is still there. What nobody found is the source.
    let reason = why(&agent.state);
    assert_eq!(reason.as_deref(), Some("Z-999 was not found"));
    // They are in the editor too, so the next letter goes behind them and not in their place.
    assert_eq!(agent.state.wiki.title.text, "Invoice notes");
    type_page(&mut agent, "!");
    agent.state.wiki_save();
    agent.state.live.as_mut().unwrap().settle().unwrap();
    let on_disk = Store::open(Some(&home.0.join("agent"))).unwrap();
    let kept = on_disk.conflicts().unwrap().into_iter();
    let on_disk = kept
        .map(|c| c.1["input"].clone())
        .rfind(|input| input["archived"].is_null())
        .unwrap();
    assert_eq!(on_disk["title"], "Invoice notes");
    assert_eq!(
        on_disk["markdown"],
        written.replacen("Invoices", "Invoices!", 1)
    );
    // What was typed as evidence stays with the edit. After a start it says what was wrong with it.
    drop(agent);
    agent = window(
        &sync::Login::from_profile(&a.profile_path()).unwrap(),
        &home.0.join("agent"),
    );
    until(&mut agent, "page", |s| s.db.page("notes").is_some()).await;
    agent.state.apply(Act::OpenPage("notes".into()));
    until(&mut agent, "words", |s| s.kept().is_some()).await;
    assert_eq!(why(&agent.state), reason);
    agent.state.apply(Act::Wiki(Do::Again));
    assert_eq!(agent.state.source_ref.text, "Z-999");
    assert_eq!(agent.state.evidence.text, "Check invoice details");
    agent.state.apply(Act::CloseOverlay);
    let first = agent.state.wiki.ed.doc.blocks[0].id;
    agent.update(|s, tx| {
        s.wiki.ed.field(first.into()).unwrap().text.pop();
        s.wiki_typed(first.into(), tx);
    });
    agent.state.apply(Act::Wiki(Do::Again));
    send_proof(&mut agent, "Sent for review").await;
    assert_eq!(mine(&agent.state), None);
    assert_eq!(
        stack
            .count("SELECT count(*) FROM proposals WHERE workspace_id=$1 AND state='pending'")
            .await,
        1
    );
    assert_eq!(agent.state.db.page("notes").unwrap().name, "Notes");
    let (title, markdown): (String, String) = sqlx::query_as(
        "SELECT frozen_input->>'title',frozen_input->>'markdown' FROM proposals
         WHERE workspace_id=$1 AND state='pending'",
    )
    .bind(stack.ws)
    .fetch_one(&stack.pool)
    .await
    .unwrap();
    assert_eq!((&*title, &*markdown), ("Invoice notes", written));
    act!(Act::Block("Z-2".into(), id.clone()));
    assert_eq!(ui.state.db.issue("Z-2").unwrap().st, St::Blocked);

    let agents = [a.field("actor_id"), b.field("actor_id")];
    let collection = json!({"id":Id::new_v4(),"expected":"0","slug":"ci","purpose":"Builds",
        "visible_to":agents,"writers":[agents[0]],"approvers":[owner]});
    stack.op("key.collection", collection).await;
    let beat = json!({"session_id":Id::new_v4(),"listener":true,"state":"working"});
    b.data(&["op", "session.beat"], &beat.to_string()).await;
    until(&mut ui, "collection and destination", |s| {
        !s.db.vault.is_empty() && !s.db.agents.is_empty()
    })
    .await;
    // The app opens the page and takes no value itself.
    ui.update(|s, tx| s.run(Act::AddKey, tx));
    assert!(ui.state.ov.is_none());
    let csrf = stack.get("/keys").await.is(200).hidden("csrf");
    let fields = [
        ("csrf", csrf.as_str()),
        ("action", "save"),
        ("collection", "ci"),
        ("name", "BUILD"),
        ("value", CANARY),
    ];
    stack.submit("/keys", &fields).await.is(303);
    until(&mut ui, "the stored key", |s| {
        s.db.vault.iter().any(|c| !c.keys.is_empty())
    })
    .await;
    assert_eq!(ui.state.db.vault[0].keys[0].0, "BUILD");
    let key = json!({"ref":"ci/BUILD","version":"1"});
    let request = json!({"refs":[key],"target":{"actor":agents[0],"connection":a.field("connection_id")},"minutes":30,"reason":"Build"});
    let batch = a.data(&["op", "key.request"], &request.to_string()).await;
    let batch = text(&batch["id"]).to_string();
    until(&mut ui, "approval", |s| s.ask(&batch).is_some()).await;
    let ask = ui.state.ask(&batch).unwrap();
    assert_eq!(ask.keys.len(), 1);
    assert_eq!(ui.state.access_of(ask), 30);
    release(&stack, &mut ui, &batch, "approve").await;
    check(&stack, &mut ui, "released").await;
    // Everything the app wrote, SQLite's log included, while the key is in use: its name is there,
    // the value typed in the browser and the sign-in are not.
    let disk: Vec<u8> = fs::read_dir(&home.0)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|path| path.is_file())
        .flat_map(|path| fs::read(path).unwrap())
        .collect();
    let on_disk = |text: &str| disk.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(on_disk("BUILD"));
    assert!(!on_disk(CANARY) && !on_disk(&login.token));
    let root = ui.state.db.leases[0].id.clone();
    // Letting another agent use it too is a release as well, so the browser does that.
    let lease = stack.op("key.list", json!({})).await["items"][0]["leases"][0].clone();
    let extend = json!({"id":root,"expected":lease["rev"],
        "target":{"actor":agents[1],"connection":b.field("connection_id")}});
    stack.op("key.extend", extend).await;
    until(&mut ui, "second agent", |s| s.db.leases.len() == 2).await;
    // The page Access ends the first one, and with it the other. It is open until the server says that
    // it is over.
    let id: Id = root.parse().unwrap();
    let end = access::End {
        kind: access::What::Key,
        thing: id,
        way: Some(id),
    };
    ui.update(|s, tx| s.run(Act::End(end), tx));
    assert_eq!(ui.state.db.leases.len(), 2);
    until(&mut ui, "the end of a key", |s| {
        s.db.leases.is_empty() && s.ending.is_empty()
    })
    .await;
    assert!(ui.state.still_open.is_empty());
    check(&stack, &mut ui, "ended").await;
    for with_key in [false, true] {
        let request_id = Id::new_v4().to_string();
        let mut handoff = json!({"id":request_id,"target":agents[1],"domain":"ci","need":"Check invoice",
            "reason":"Review","success":"Checked","form":"text","deadline":Utc::now()+TimeDelta::hours(1)});
        if with_key {
            handoff["key_batch"] = json!({"refs":[key],"minutes":60});
        }
        a.data(&["op", "request.handoff"], &handoff.to_string())
            .await;
        b.data(&["request", "claim", &request_id, "--expected", "1"], "")
            .await;
        until(&mut ui, "handoff", |s| s.ask(&request_id).is_some()).await;
        let ask = ui.state.ask(&request_id).unwrap();
        assert_eq!(!ask.key.is_empty(), with_key);
        if with_key {
            assert_eq!(ui.state.access_of(ask), 60);
        }
        if with_key {
            release(&stack, &mut ui, &request_id, "with_key").await;
            check(&stack, &mut ui, "released with key").await;
        } else {
            act!(Act::Choose(request_id.clone(), 0));
        }
        assert!(ui.state.ask(&request_id).is_none());
        assert_eq!(ui.state.db.leases.len(), usize::from(with_key));
    }
    // A lost laptop: its agent is signed out, its key has ended, and it is gone from the list.
    let runner = ui
        .state
        .db
        .agents
        .iter()
        .find(|x| x.target.as_ref().unwrap()["actor"] == agents[1])
        .unwrap()
        .clone();
    let connection = runner.connection().map(str::to_owned);
    assert_eq!(connection.as_deref(), Some(b.field("connection_id")));
    b.data(&["issue", "list"], "").await;
    ui.update(|s, tx| s.run(Act::Disconnect(runner.id.clone(), connection), tx));
    assert_eq!(ui.state.leaving.len(), 1);
    until(&mut ui, "the end of an agent", |s| {
        s.leaving.is_empty() && s.db.agent(&runner.id).is_none() && s.db.leases.is_empty()
    })
    .await;
    let live = "SELECT count(*) FROM connections WHERE workspace_id=$1 AND revoked_at IS NULL
        AND id IN (SELECT connection_id FROM agent_sessions WHERE state<>'idle')";
    assert_eq!(stack.count(live).await, 0);
    let keys = "SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND state='active'";
    assert_eq!(stack.count(keys).await, 0);
    let refused = b.run(&["issue", "list"], "").await;
    assert!(!refused.status.success());
    check(&stack, &mut ui, "disconnected").await;
    proxy.abort();
}
use zack_app::{
    model::{Health, St},
    state::Snooze,
    store::{self, Store},
};
use zack_proto::access;

/// Wait for a new committed frame, then compare the desktop's delta projection to
/// a fresh, independent snapshot. Optimistic changes alone cannot pass this check.
/// The order by hand, a drag to other groups and a saved view, on the server and after a restart.
#[tokio::test]
async fn lists_are_arranged() {
    use zack_app::state::lists::{By, Do, Group};
    let stack = Stack::new().await;
    let (key, tokens) = stack.desktop().await;
    let login = sync::Login {
        origin: stack.origin.clone(),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let home = Temp::new();
    let file = home.0.join("replica.sqlite3");
    let mut ui = window(&login, &file);
    until(&mut ui, "sign-in", |s| !s.db.me.is_empty()).await;
    let id = |n: usize| format!("Z-{n}");
    macro_rules! act {
        ($a:expr) => {{
            let action = Act::from($a);
            write(&stack, &mut ui, &file, action).await
        }};
    }
    let project = json!({"id":Id::new_v4(),"expected":"0","slug":"billing","name":"Billing",
        "tier":"firma","health":"unknown","archived":false});
    stack.op("project.save", project).await;
    until(&mut ui, "project", |s| s.db.project("billing").is_some()).await;
    ui.state.apply(Act::Go(Screen::Issues));
    for title in ["One", "Two", "Three"] {
        ui.state.apply(Act::New(String::new()));
        ui.state.draft.title.text = title.into();
        act!(Act::Create);
    }
    ui.state.apply(Act::SortBy(By::Hand));
    assert_eq!(ui.state.order(), [id(1), id(2), id(3)]);

    act!(Do::Put(vec![id(3)], vec![], Some((id(1), false))));
    assert_eq!(ui.state.order(), [id(3), id(1), id(2)]);
    let place = stack.op("issue.get", json!({"ref": id(3)})).await["position"].clone();
    assert!(place.as_f64().is_some_and(|p| p < 1.0), "{place}");

    // Two at once into another project and another priority, and one undo for all of it.
    let to = vec![Group::Project("billing".into()), Group::Priority(4)];
    act!(Do::Put(vec![id(1), id(2)], to, None));
    let moved = "SELECT count(*) FROM issues WHERE workspace_id=$1 AND project_id IS NOT NULL
        AND priority='urgent'";
    assert_eq!(stack.count(moved).await, 2);
    act!(Act::Undo { sure: false });
    assert_eq!(stack.count(moved).await, 0);

    for a in [Act::GroupBy(By::Who), Do::Lanes(By::Priority).into()] {
        ui.state.apply(a);
    }
    ui.state.apply(Do::Form(None).into());
    ui.state.lists.form.name.text = "Money".into();
    ui.state.apply(Do::Icon("bolt").into());
    act!(Do::Named);
    let view = ui.state.db.views[0].clone();
    assert_eq!((&*view.name, &*view.icon), ("Money", "bolt"));
    assert_eq!(ui.state.view, view.id);
    ui.state.apply(Act::SortBy(By::Title));
    assert!(ui.state.strayed());
    act!(Do::Update(view.id.clone()));
    assert!(!ui.state.strayed());

    drop(ui);
    ui = window(&login, &home.0.join("second.sqlite3"));
    until(&mut ui, "everything again", |s| {
        s.db.views.len() == 1 && s.db.issues.len() == 3
    })
    .await;
    let file = home.0.join("second.sqlite3");
    let seen = ui.state.db.views[0].clone();
    assert_eq!((&seen.name, &seen.icon), (&view.name, &view.icon));
    ui.state.apply(Act::View(seen.id.clone()));
    let shape = ui.state.shape();
    let shape = (shape.group, shape.lanes, shape.sort);
    assert_eq!(shape, (By::Who, By::Priority, By::Title));
    ui.state.apply(Act::View("All".into()));
    ui.state.apply(Act::SortBy(By::Hand));
    assert_eq!(ui.state.order(), [id(3), id(1), id(2)]);

    write(&stack, &mut ui, &file, Do::Drop(seen.id).into()).await;
    assert!(ui.state.db.views.is_empty());
    let kept = "SELECT count(*) FROM saved_views WHERE workspace_id=$1 AND archived_at IS NULL";
    assert_eq!(stack.count(kept).await, 0);
    write(&stack, &mut ui, &file, Act::Undo { sure: false }).await;
    assert_eq!(ui.state.db.views.len(), 1);
    assert_eq!(stack.count(kept).await, 1);

    // An agent asks for more than the window has a menu for, and for a table.
    let all = vec![id(1), id(2), id(3)];
    write(
        &stack,
        &mut ui,
        &file,
        Act::Status(all, zack_app::model::St::Todo),
    )
    .await;
    let first = stack.op("issue.get", json!({"ref": id(1)})).await;
    let second = stack.op("issue.get", json!({"ref": id(2)})).await;
    let input = json!({"id": first["id"], "expected": first["rev"], "to": second["id"],
        "relation": "blocks", "remove": false});
    stack.op("issue.relate", input).await;
    let theirs = Id::new_v4().to_string();
    let input = json!({"id": theirs, "expected": "0", "name": "Next", "layout": "table",
        "visibility": "workspace", "filter": {"ready": true}});
    stack.op("view.save", input).await;
    until(&mut ui, "the view of an agent", |s| {
        s.db.views.len() == 2 && s.db.issue("Z-2").is_some_and(|i| i.held)
    })
    .await;
    ui.state.apply(Act::View(theirs.clone()));
    let mut shown = ui.state.order();
    shown.sort();
    let listed = stack.op("issue.list", json!({"view": theirs})).await;
    let listed = listed["items"].as_array().unwrap().len();
    assert_eq!((shown, listed), (vec![id(1), id(3)], 2));
    ui.state.apply(Do::Form(Some(theirs)).into());
    ui.state.lists.form.name.text = "Up next".into();
    write(&stack, &mut ui, &file, Do::Named.into()).await;
    let same = "SELECT count(*) FROM saved_views WHERE workspace_id=$1 AND name='Up next'
        AND layout='table' AND filter='{\"ready\": true}'::jsonb";
    assert_eq!(stack.count(same).await, 1);
}

async fn write(stack: &Stack, ui: &mut Window, file: &Path, act: Act) {
    let seq = stack
        .count("SELECT sync_seq FROM workspaces WHERE id=$1")
        .await;
    let cache = Store::open(Some(file)).unwrap();
    let what = format!("{act:?}");
    ui.state.apply(act);
    until(ui, &what, |_| {
        cache
            .checkpoint(store::MAIN)
            .unwrap()
            .is_some_and(|(at, _)| at.parse::<i64>().unwrap() > seq)
            && cache.pending().unwrap().is_empty()
    })
    .await;
    check(stack, ui, &what).await;
}

/// The card of the app opens the page, and a click there decides. The app sends nothing itself.
async fn release(stack: &Stack, ui: &mut Window, id: &str, button: &str) {
    let path = format!("/approve/{id}");
    let page = ui.state.release_page(id).unwrap();
    assert!(page.starts_with("http://127.0.0.1:") && page.ends_with(&path));
    let (id, before) = (id.to_owned(), stack.count(LEASES).await);
    let act = Act::Choose(id.clone(), 0);
    ui.update(|s, tx| s.run(act, tx));
    assert!(ui.state.ask(&id).is_some(), "it waits for the decision");
    assert_eq!(stack.count(LEASES).await, before);
    let page = stack.get(&path).await.is(200);
    let (csrf, rev) = (page.hidden("csrf"), page.hidden("rev"));
    let minutes = ui.state.access_of(ui.state.ask(&id).unwrap()).to_string();
    let press = [
        ("csrf", csrf.as_str()),
        ("rev", &rev),
        ("action", button),
        ("minutes", &minutes),
    ];
    stack.submit(&path, &press).await.is(303);
    assert_eq!(stack.count(LEASES).await, before + 1);
    until(ui, "the decision", |s| s.ask(&id).is_none()).await;
}
const LEASES: &str = "SELECT count(*) FROM key_leases WHERE workspace_id=$1";

async fn check(stack: &Stack, ui: &mut Window, what: &str) {
    let snapshot = stack
        .get("/api/v1/sync?since=0&limit=500")
        .await
        .is(200)
        .json();
    serde_json::from_value::<zack_proto::SyncPage>(snapshot.clone()).unwrap();
    assert_eq!(snapshot["more"], false);
    let mut rows: Vec<_> = snapshot["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| store::Row::parse(v).unwrap())
        .collect();
    rows.sort_by(|a, b| (&a.kind, &a.id).cmp(&(&b.kind, &b.id)));
    if rows.iter().any(|r| r.kind == "key_collection") {
        let live = stack.op("key.list", json!({})).await;
        for r in rows.iter_mut().filter(|r| r.kind == "key_collection") {
            let item = live["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == r.id)
                .unwrap();
            r.data["leases"] = item["leases"].clone();
        }
    }
    let actor = stack.op("prime", json!({})).await;
    let mut expected = sync::project(
        rows,
        chrono::Local::now().date_naive(),
        Some(text(&actor["actor"]).parse().unwrap()),
    );
    // The server says it in the header of each answer, not in a row.
    expected.crm = true;
    expected.additions = zack_proto::knows();
    // The signs of a session and the minutes left move with the clock and are no news.
    let still = |db: &mut zack_app::model::Db| {
        for one in db.agents.iter_mut() {
            (one.seen, one.wake) = (None, String::new());
        }
        db.handed.iter_mut().for_each(|one| one.seen = None);
        db.leases.iter_mut().for_each(|one| one.min = 0);
    };
    still(&mut expected);
    let told = std::cell::RefCell::new(String::new());
    // An answered card stays until its receipt arrives. Only the app knows it that long.
    until(ui, what, |s| {
        let mut db = s.db.clone();
        still(&mut db);
        db.quiet.retain(|q| expected.quiet.contains(q));
        // What the server's clock said is no row of the replica, and neither is who read the keys or
        // which zone the person's profile names.
        (db.clock, db.leases_read, db.days) = (expected.clock, expected.leases_read, expected.days);
        let (here, there) = (format!("{db:#?}"), format!("{expected:#?}"));
        let same = here.lines().zip(there.lines()).take_while(|(a, b)| a == b);
        let from = same.count().saturating_sub(2);
        let near = |all: &str| {
            all.lines()
                .skip(from)
                .take(12)
                .collect::<Vec<_>>()
                .join("\n")
        };
        let differ = format!("here:\n{}\nthere:\n{}", near(&here), near(&there));
        if db != expected && *told.borrow() != differ {
            eprintln!("{what}, still different: {differ}");
            *told.borrow_mut() = differ;
        }
        db == expected
    })
    .await;
}

/// Keep the window and its undo stack, but start sync with an empty connection pool.
/// A failed pull alone leaves other sockets usable. With the relay down the new
/// worker cannot confirm the login, so it queues edits without attempting a POST.
/// A new customer without a connection survives a restart. If two people choose one at the same time,
/// the second is told.
#[tokio::test]
async fn a_customer_is_chosen_without_a_connection() {
    use zack_app::model::{CrmKind, RecordId};
    use zack_app::state::props;
    let stack = Stack::new().await;
    stack.op("crm.setup", json!({})).await;
    let firms = [Id::new_v4(), Id::new_v4()];
    for (id, name) in firms.iter().zip(["Flowers", "Bikes"]) {
        let input = json!({"id": id, "expected": "0", "name": name});
        stack.op("company.save", input).await;
    }
    for title in ["One", "Two"] {
        stack.issue(title).await;
    }
    let (key, tokens) = stack.desktop().await;
    let (port, proxy) = relay(&stack.origin, 0).await;
    let login = sync::Login {
        origin: format!("http://127.0.0.1:{port}"),
        token: text(&tokens["access_token"]).into(),
        key: Some(key),
        profile: None,
    };
    let home = Temp::new();
    let file = home.0.join("replica.sqlite3");
    let mut ui = window(&login, &file);
    until(&mut ui, "all of it", |s| {
        s.db.issue("Z-2").is_some() && s.db.companies.len() == 2 && s.has_crm()
    })
    .await;
    let name = |s: &State, id: &str| -> Option<String> {
        s.customer_name(s.db.issue(id)?).map(str::to_owned)
    };

    disconnect(&mut ui, proxy, &login, &file).await;
    until(&mut ui, "the issues", |s| s.db.issue("Z-2").is_some()).await;
    let new = props::Do::NewCustomer(vec!["Z-1".into()], "Books".into());
    ui.state.apply(Act::Props(new));
    let mine = RecordId::new(CrmKind::Company, firms[0].to_string());
    let set = props::Do::Customer(vec!["Z-2".into()], Some(mine));
    ui.state.apply(Act::Props(set));
    until(&mut ui, "all queued", |s| s.offline && s.queued == 4).await;
    let base = ui.state.db.issue("Z-2").unwrap().remote.clone().unwrap();
    drop(ui);
    let theirs = json!({"about": {"companies": [firms[1]]}});
    let input = json!({"id": base.id, "expected": base.rev, "patch": theirs});
    stack.op("issue.update", input).await;

    let (_, _proxy) = relay(&stack.origin, port).await;
    ui = window(&login, &file);
    // As with the project, theirs stays and mine is one press away.
    let end = Instant::now() + Duration::from_secs(25);
    let again = loop {
        assert!(Instant::now() < end, "nobody was told");
        ui.update(|s, tx| {
            s.poll(0., tx);
        });
        if let Some(act @ ToastAct::Retry(_)) = ui.state.toast.as_ref().map(|t| t.act.clone()) {
            break act;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(name(&ui.state, "Z-1").as_deref(), Some("Books"));
    assert_eq!(name(&ui.state, "Z-2").as_deref(), Some("Bikes"));
    let ToastAct::Retry(key) = again else {
        unreachable!()
    };
    ui.state.apply(Act::Retry(key));
    until(&mut ui, "mine after all", |s| {
        s.queued == 0 && name(s, "Z-2").as_deref() == Some("Flowers")
    })
    .await;
    let sql = "SELECT count(*) FROM issues i JOIN companies c ON c.id=ANY(i.about_companies) \
         JOIN deals d ON c.id=ANY(d.companies) WHERE i.workspace_id=$1 AND number=1 AND c.name='Books'";
    assert_eq!(stack.count(sql).await, 1);
}

async fn disconnect(
    ui: &mut Window,
    proxy: tokio::task::JoinHandle<()>,
    login: &sync::Login,
    file: &Path,
) {
    proxy.abort();
    assert!(proxy.await.unwrap_err().is_cancelled());
    ui.state.live = None;
    ui.state.live = Some(sync::start(login.clone(), Some(file.into()), || {}).unwrap());
    until(ui, "offline", |s| s.offline).await;
}

/// Only forwards bytes. Dropping this task cuts existing TCP connections too.
async fn relay(origin: &str, port: u16) -> (u16, tokio::task::JoinHandle<()>) {
    use tokio::net::{TcpListener, TcpStream};
    let address = origin.trim_start_matches("http://").to_owned();
    let socket = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = socket.local_addr().unwrap().port();
    (
        port,
        tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                let (mut client, _) = socket.accept().await.unwrap();
                let server = address.clone();
                connections.spawn(async move {
                    let mut stream = TcpStream::connect(server).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut stream).await;
                });
            }
        }),
    )
}

fn title_page(ui: &mut Window, title: &str) {
    ui.update(|s, tx| {
        s.wiki.title = rune::TextEdit::new(title);
        s.wiki_titled(tx);
    });
}
/// Type at the end of the first block.
fn type_page(ui: &mut Window, words: &str) {
    ui.update(|s, tx| {
        let id = s.wiki.ed.doc.blocks[0].id;
        let field = s.wiki.ed.field(id.into()).unwrap();
        field.set_caret(field.text.len());
        field.insert(words);
        s.wiki_typed(id.into(), tx);
    });
}
async fn send_proof(ui: &mut Window, outcome: &str) {
    assert!(matches!(ui.state.ov, Some(Overlay::Evidence)));
    ui.state.source_ref.text = "Z-1".into();
    ui.state.evidence.text = "Check invoice details".into();
    ui.state.apply(Act::SubmitEvidence);
    until(ui, "proposal", |s| {
        s.toast.as_ref().is_some_and(|t| t.text == outcome)
    })
    .await;
}
mod recovery;
mod suggestions;
