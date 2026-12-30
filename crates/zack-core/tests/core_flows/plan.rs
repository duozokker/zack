use super::*;

#[tokio::test]
async fn the_day_counts_each_open_assignment_once_but_next_needs_ready_work() {
    let w = World::new().await;
    let agent = w.ada_agent;
    let make = async |title, plan, due: Option<&str>| {
        let mut fields = json!({"title":title,"assignee":agent.actor,"planned_on":plan});
        if let Some(date) = due {
            fields["due_on"] = json!(date);
        }
        let i = w.issue_with(w.ada, fields).await;
        w.to(w.ada, &i, "todo").await;
        i
    };
    let urgent = make("Delivery", "2000-01-01", Some("2000-01-02")).await;
    let carried = make("Labels", "2000-01-01", None).await;
    let later = make("Later", "2099-01-01", None).await;
    let hold = w.issue(w.bob, "Prerequisite").await;
    w.blocks(w.bob, &hold, &urgent, false).await;
    let head = w.head().await;
    let page = w.ok(agent, "issue.today", json!({"limit":1})).await;
    assert_eq!(page["total_count"], 2);
    assert_eq!(page["items"][0]["id"], urgent["id"]);
    let cursor = json!({"cursor":page["cursor"]});
    assert_eq!(
        w.err(w.bob, "issue.today", cursor.clone()).await,
        CursorExpired
    );
    let rest = w.ok(agent, "issue.today", cursor).await;
    assert_eq!(rest["items"][0]["id"], carried["id"]);
    assert!(rest.get("cursor").is_none());
    let next = async || w.ok(agent, "issue.next", json!({})).await;
    assert_eq!(next().await["issue"]["id"], carried["id"]);
    assert_eq!(w.head().await, head);
    w.to(w.bob, &hold, "done").await;
    assert_eq!(next().await["issue"]["id"], urgent["id"]);
    assert_eq!(next().await["reason"], "overdue");
    w.to(w.ada, &urgent, "in_review").await;
    assert_eq!(next().await["issue"]["id"], carried["id"]);
    w.issue_with(w.ada, json!({"title":"Open child","parent":carried["id"]}))
        .await;
    assert_eq!(next().await["issue"]["id"], later["id"]);
    w.to(w.ada, &urgent, "done").await;
    assert_eq!(
        w.ok(agent, "issue.today", json!({})).await["total_count"],
        1
    );
}

#[tokio::test]
async fn today_and_next_only_use_the_callers_own_grant() {
    let w = World::new().await;
    let agent = w.ada_agent;
    w.trust(agent, true).await;
    let secret = w
        .issue_with(
            w.ada,
            json!({"title":"Private sample","scope":"private",
        "assignee":agent.actor,"due_on":"2000-01-01"}),
        )
        .await;
    w.to(w.ada, &secret, "todo").await;
    w.trust(agent, false).await;
    let patch = json!({"id":secret["id"],"expected":"2","patch":{"planned_on":"2000-01-02"}});
    for caller in [w.bob, w.bob_agent, agent] {
        let today = w.ok(caller, "issue.today", json!({})).await;
        assert_eq!(today["total_count"], 0);
        let next = w.ok(caller, "issue.next", json!({})).await;
        assert!(next.get("issue").is_none() && next["reason"].is_string());
        assert_eq!(w.err(caller, "issue.update", patch.clone()).await, NotFound);
    }
    w.trust(agent, true).await;
    assert_eq!(
        w.ok(agent, "issue.today", json!({})).await["total_count"],
        1
    );
    assert_eq!(
        w.ok(agent, "issue.next", json!({})).await["issue"]["id"],
        secret["id"]
    );
    assert_eq!(
        w.ok(w.ada, "issue.today", json!({})).await["total_count"],
        0
    );
    w.trust(agent, false).await;
    assert!(
        w.ok(agent, "issue.next", json!({}))
            .await
            .get("issue")
            .is_none()
    );
}

#[tokio::test]
async fn today_and_next_follow_the_person_across_the_date_line() {
    let w = World::new().await;
    w.sql(
        "UPDATE actors SET slack_zone='Pacific/Kiritimati' WHERE workspace_id=$1 AND kind='human'",
    )
    .await;
    let who = w.ada_agent;
    let west = json!({"zone":"Pacific/Honolulu"});
    let page = w.ok(who, "issue.today", json!({})).await;
    let day: Date = serde_json::from_value(page["day"].clone()).unwrap();
    assert_eq!(
        w.ok(w.ada, "issue.today", json!({})).await["day"],
        page["day"]
    );
    let before = w.ok(who, "issue.today", west.clone()).await;
    assert_eq!(before["day"], json!(day.pred_opt().unwrap()));
    // The morning mail takes precedence over quiet hours, as on the customer page.
    w.sql(
        "UPDATE actors SET digest_zone='Pacific/Kiritimati',slack_zone='Pacific/Honolulu'
         WHERE workspace_id=$1 AND kind='human'",
    )
    .await;
    assert_eq!(
        w.ok(who, "issue.today", json!({})).await["day"],
        page["day"]
    );
    for title in ["Ink", "Paper"] {
        let issue = w
            .issue_with(
                w.ada,
                json!({"title":title,"assignee":who.actor,"planned_on":day}),
            )
            .await;
        w.to(w.ada, &issue, "todo").await;
    }
    let first = w.ok(who, "issue.today", json!({"limit":1})).await;
    assert_eq!(first["total_count"], 2);
    assert_eq!(
        w.ok(who, "issue.today", west.clone()).await["total_count"],
        0
    );
    assert_eq!(
        w.ok(who, "issue.next", json!({})).await["reason"],
        "planned_today"
    );
    assert!(
        w.ok(who, "issue.next", west).await["reason"]
            .as_str()
            .unwrap()
            .contains("later")
    );
    let stale = json!({"zone":"Pacific/Honolulu","cursor":first["cursor"]});
    assert_eq!(w.err(who, "issue.today", stale).await, CursorExpired);
    for op in ["issue.today", "issue.next"] {
        assert_eq!(
            w.err(who, op, json!({"zone":"Not/AZone"})).await,
            InvalidInput
        );
    }
}
