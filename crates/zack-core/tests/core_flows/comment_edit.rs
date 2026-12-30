use super::*;

#[tokio::test]
async fn a_correction_reaches_only_open_mentions() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Review").await;
    let comment = id();
    let said = json!({"id":comment,"issue":issue["id"],"body":"@bob Monday"});
    w.ok(w.ada, "issue.comment", said).await;
    let card = w.inbox(w.bob).await.remove(0);
    let before = snapshot(&w, w.bob, 100).await;
    let edit = |rev, body| json!({"id":comment,"expected":rev,"body":body});
    w.ok(w.ada, "comment.edit", edit("1", "Tuesday")).await;
    let cards = w.inbox(w.bob).await;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["id"], card["id"]);
    assert_eq!(cards[0]["summary"], "Tuesday");
    assert_eq!(cards[0]["rev"], "2");
    let after = delta(&w, w.bob, &before).await.unwrap();
    assert_eq!(after.rows, snapshot(&w, w.bob, 100).await.rows);
    let stop = json!({"id":card["id"],"expected":"2","reason":"Seen"});
    w.ok(w.bob, "request.stop", stop).await;
    w.ok(w.ada, "comment.edit", edit("2", "@bob Wednesday"))
        .await;
    assert!(w.inbox(w.bob).await.is_empty());
    assert_eq!(w.request(w.bob, &card).await["body"]["question"], "Tuesday");
}

#[tokio::test]
async fn one_writer_wins_and_readers_keep_the_history() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Proofread").await;
    let comment = id();
    let said = json!({"id":comment,"issue":issue["id"],"body":"Original"});
    let first = w.ok(w.ada, "issue.comment", said).await;
    assert!(first.get("edited_at").is_none());
    let posted = w.last_event(w.ada, "issue.comment").await;
    let tablet = w.connect(w.ada.actor).await;
    let before = snapshot(&w, w.bob, 100).await;
    let edit = |body: &str| json!({"id":comment,"expected":"1","body":body});
    for other in [w.bob, w.bob_agent, w.ada_agent] {
        assert_eq!(w.err(other, "comment.edit", edit("Mine")).await, Forbidden);
    }
    for body in ["   ", &"x".repeat(4001)] {
        assert_eq!(w.err(w.ada, "comment.edit", edit(body)).await, InvalidInput);
    }
    let (a, b) = tokio::join!(
        w.call(w.ada, "comment.edit", edit("From the desk")),
        w.call(tablet, "comment.edit", edit("From the tablet"))
    );
    let winner = match (a, b) {
        (Ok(v), Err(StaleRevision)) | (Err(StaleRevision), Ok(v)) => v,
        other => panic!("expected one stale revision: {other:?}"),
    };
    assert_eq!(winner["rev"], "2");
    assert_eq!(winner["at"], first["at"]);
    assert!(winner["edited_at"].is_string());
    assert_eq!(w.get(w.bob, "Z-1").await["comments"]["items"][0], winner);
    let event = w.last_event(w.bob, "comment.edit").await;
    let changes = event["changes"].as_array().unwrap();
    let body = changes.iter().find(|c| c["field"] == "body").unwrap();
    assert_eq!(body["before"], "Original");
    assert_eq!(body["after"], winner["body"]);
    let after = delta(&w, w.bob, &before).await.unwrap();
    assert_eq!(after.rows, snapshot(&w, w.bob, 100).await.rows);
    assert_eq!(w.undo(w.ada_agent, &posted).await, Err(Forbidden));
    assert_eq!(w.undo(w.ada, &event).await, Err(InvalidTransition));
    let withdrawn = w.undo(w.ada, &posted).await.unwrap();
    let changes = withdrawn["changes"].as_array().unwrap();
    let body = changes.iter().find(|c| c["field"] == "body").unwrap();
    assert_eq!(body["before"], winner["body"]);
    assert_eq!(w.get(w.bob, "Z-1").await["comments"]["total_count"], 0);
    assert_eq!(w.last_event(w.bob, "comment.edit").await, event);
    assert_eq!(w.undo(w.ada, &posted).await, Err(InvalidTransition));
}

#[tokio::test]
async fn editing_and_replaying_a_comment_respect_the_source_of_a_quote() {
    let w = World::new().await;
    let page = id();
    w.page(w.ada, &page, "0", "Notes", "workspace").await;
    let issue = w.issue(w.ada, "Review").await;
    let comment = id();
    let quote = json!({"note":"See","source_ref":format!("page:{page}"),"quote":"Notes says"});
    let said = json!({"id":comment,"issue":issue["id"],"body":"Draft","evidence":quote});
    w.ok(w.bob, "issue.comment", said).await;
    let key = id();
    let edit = json!({"id":comment,"expected":"1","body":"First"});
    let save = async || w.again(w.bob, "comment.edit", &key, &edit).await.unwrap();
    assert_eq!(save().await["evidence"], quote);
    w.page(w.ada, &page, "1", "Notes", "private").await;
    assert!(save().await.get("evidence").is_none());
    let edit = json!({"id":comment,"expected":"2","body":"Second"});
    let saved = w.ok(w.bob, "comment.edit", edit).await;
    assert!(saved.get("evidence").is_none());
    assert_eq!(
        w.get(w.ada, "Z-1").await["comments"]["items"][0]["evidence"],
        quote
    );
    let history = json!({"subject":format!("comment:{comment}")});
    let events = w.ok(w.bob, "event.list", history).await;
    assert!(!events.to_string().contains("Notes says"));
}

#[tokio::test]
async fn an_agent_needs_its_own_comment_and_current_access_even_on_replay() {
    let w = World::new().await;
    let agent = w.ada_agent;
    w.policy(agent, json!({"commit":false})).await;
    w.trust(agent, true).await;
    let fields = json!({"title":"Review","scope":"private"});
    let issue = w.issue_with(w.ada, fields).await;
    let comment = id();
    let said = json!({"id":comment,"issue":issue["id"],"body":"Before"});
    w.ok(agent, "issue.comment", said).await;
    let edit = json!({"id":comment,"expected":"1","body":"After"});
    assert_eq!(w.err(w.ada, "comment.edit", edit.clone()).await, Forbidden);
    assert_eq!(w.err(w.bob, "comment.edit", edit.clone()).await, NotFound);
    let key = id();
    let save = async || w.again(agent, "comment.edit", &key, &edit).await;
    let saved = save().await.unwrap();
    assert_eq!(save().await.unwrap(), saved);
    assert_eq!(saved["author"], agent.actor.to_string());
    w.trust(agent, false).await;
    assert_eq!(save().await, Err(NotFound));
    assert_eq!(w.err(agent, "comment.edit", edit).await, NotFound);
    let history = json!({"subject":format!("comment:{comment}")});
    for other in [agent, w.bob, w.bob_agent] {
        let events = w.ok(other, "event.list", history.clone()).await;
        assert_eq!(events["items"], json!([]));
    }
}

#[tokio::test]
async fn a_connector_cannot_make_somebody_elses_words_editable() {
    let w = World::new().await;
    let issue = w.issue(w.ada, "Review").await;
    let comment = id();
    let said = json!({"id":comment,"issue":issue["id"],"body":"From GitHub"});
    w.ok(w.ada, "issue.comment", said).await;
    w.sql("UPDATE comments SET github_origin='in:1:2' WHERE workspace_id=$1")
        .await;
    let edit = json!({"id":comment,"expected":"1","body":"Mine"});
    assert_eq!(w.err(w.ada, "comment.edit", edit).await, Forbidden);
    assert_eq!(
        w.get(w.ada, "Z-1").await["comments"]["items"][0]["external"],
        true
    );
}
