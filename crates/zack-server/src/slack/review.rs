use super::*;

async fn setup() -> Lab {
    let mut l =
        Lab::new(&std::env::var("DATABASE_URL").expect("Slack tests require PostgreSQL")).await;
    Arc::get_mut(&mut l.app).unwrap().config.slack_bot_token = Some(CANARY.into());
    l.enable().await;
    l
}
fn soon() -> chrono::DateTime<Utc> {
    Utc::now() + chrono::Duration::minutes(30)
}
impl Lab {
    async fn last(&self) -> Value {
        self.drain().await;
        self.fake.lock().unwrap().posts.last().unwrap().1.clone()
    }
    async fn pending(&self) {
        self.sql("UPDATE notification_outbox SET available_at=now(),claim_until=now() WHERE workspace_id=$1 AND status IN ('claimed','pending')").await;
    }
    async fn page(&self, path: &str) -> String {
        let res = self.get(path, &self.cookie).await;
        String::from_utf8(to_bytes(res.into_body(), 50000).await.unwrap().to_vec()).unwrap()
    }
}
#[tokio::test]
async fn second_cause_posts() {
    let l = setup().await;
    let id = Id::new_v4();
    l.op(
        l.b,
        "issue.create",
        json!({"id":id,"mode":"commit","fields":{"title":"Deploy","assignee":l.a.actor}}),
    )
    .await;
    l.drain().await;
    l.op(
        l.a,
        "issue.update",
        json!({"id":id,"expected":"1","patch":{"assignee":l.b.actor}}),
    )
    .await;
    l.drain().await;
    l.op(
        l.b,
        "issue.transition",
        json!({"id":id,"status":"done","expected":"2"}),
    )
    .await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(
        f.posts.iter().filter(|(_, m)| m["channel"] == "DA").count(),
        2
    );
}
#[tokio::test]
async fn undo_after_edit() {
    for status in ["sent", "claimed", "parked"] {
        let l = setup().await;
        let id = l.issue(l.b.actor).await;
        l.drain().await;
        l.op(
            l.b,
            "issue.transition",
            json!({"id":id,"status":"in_progress","expected":"1"}),
        )
        .await;
        l.drain().await;
        let event:Id=sqlx::query_scalar("SELECT event_id FROM notification_outbox WHERE workspace_id=$1 AND template_args->>'event'='edit' AND status='sent'").bind(l.ws).fetch_one(&l.db).await.unwrap();
        if status != "sent" {
            sqlx::query(
                "UPDATE notification_outbox SET status=$2,provider_receipt=NULL,
           claim_until=CASE WHEN $2='claimed' THEN now()+interval '60 seconds' END
           WHERE workspace_id=$1 AND event_id=$3",
            )
            .bind(l.ws)
            .bind(status)
            .bind(event)
            .execute(&l.db)
            .await
            .unwrap();
        }
        l.op(l.b, "event.undo", json!({"event_id":event})).await;
        if status == "claimed" {
            assert!(!tick(&l.app, l.ws).await.unwrap());
            l.pending().await;
        }
        l.drain().await;
        let fake = l.fake.lock().unwrap();
        assert!(fake.edits.len() >= 2);
        assert_eq!(fake.edits.last().unwrap()["ts"], fake.posts[0].1["ts"]);
    }
}
fn open_only(msg: &Value, id: Id) {
    let buttons = msg["blocks"][1]["elements"].as_array().unwrap();
    assert_eq!(buttons.len(), 1);
    assert!(
        buttons[0]["url"]
            .as_str()
            .unwrap()
            .ends_with(&format!("/approve/{id}"))
    );
    assert_eq!(msg["channel"], "DA");
}
#[tokio::test]
async fn release() {
    let l = setup().await;
    let id = Id::new_v4();
    l.op(l.b,"request.handoff",json!({"id":id,"domain":"code","need":"Review","reason":"Imports","success":"A verdict","form":"text","target":l.agent.actor,"deadline":soon()})).await;
    l.op(l.agent, "request.claim", json!({"id":id,"expected":"1"}))
        .await;
    l.drain().await;
    l.op(
        l.a,
        "request.answer",
        json!({"id":id,"expected":"2","reply":{"type":"approve"}}),
    )
    .await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(f.posts.len(), 1);
    open_only(&f.posts[0].1, id);
    assert_eq!(f.edits.len(), 1);
}
#[tokio::test]
async fn key_decision() {
    let l = setup().await;
    l.op(l.a,"key.collection",json!({"id":Id::new_v4(),"expected":"0","slug":"deploy","purpose":"Deploys","visible_to":[l.agent.actor],"writers":[],"approvers":[l.a.actor]})).await;
    l.op(
        l.a,
        "key.set",
        json!({"ref":"deploy/TOKEN","expected":"0","value":"synthetic"}),
    )
    .await;
    let batch=l.op(l.agent,"key.request",json!({"refs":[{"ref":"deploy/TOKEN","version":"1"}],"target":{"actor":l.agent.actor,"connection":l.agent.connection},"minutes":15,"reason":"To deploy"})).await;
    open_only(
        &l.last().await,
        serde_json::from_value(batch["id"].clone()).unwrap(),
    );
}
#[tokio::test]
async fn crash_paged_history_and_fenced_lease() {
    let l = setup().await;
    l.ask().await;
    let old = claim(&l.app, l.ws).await.unwrap().unwrap();
    deliver(&l.app, &old).await.unwrap();
    l.pending().await;
    l.fake.lock().unwrap().paged = true;
    l.drain().await;
    assert_eq!(l.count("status='sent'").await, 1);
    assert!(deliver(&l.app, &old).await.is_err());
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}
#[tokio::test]
async fn lookup_error_preserves_post_failure() {
    let l = setup().await;
    l.ask().await;
    l.fake.lock().unwrap().error = 503;
    l.drain().await;
    l.pending().await;
    l.fake.lock().unwrap().fail_lookup = true;
    l.drain().await;
    l.pending().await;
    l.drain().await;
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}
#[tokio::test]
async fn rotated_connector_retries() {
    let l = setup().await;
    l.ask().await;
    let job = claim(&l.app, l.ws).await.unwrap().unwrap();
    let row = sqlx::query("SELECT * FROM connectors WHERE workspace_id=$1")
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap();
    let bot = token(l.app.core.root.as_ref().unwrap(), &row).unwrap();
    l.sql("UPDATE connectors SET rev=rev+1 WHERE workspace_id=$1")
        .await;
    assert!(matches!(
        send(&l.app, &job, &row, &bot).await,
        Err(Retry(..))
    ));
}
#[tokio::test]
async fn expanded_list_cuts_off_backlog() {
    let mut l = setup().await;
    Arc::get_mut(&mut l.app).unwrap().config.slack_delivery = Some(l.a.actor.to_string());
    start(&l.app).await.unwrap();
    l.issue(l.b.actor).await;
    l.ask().await;
    l.enable().await;
    l.issue(l.b.actor).await;
    l.drain().await;
    assert_eq!(l.fake.lock().unwrap().posts.len(), 2);
    assert_eq!(l.count("status='skipped'").await, 1);
}
#[tokio::test]
async fn snooze_refreshes_buttons() {
    let l = setup().await;
    let id = l.ask().await;
    let msg = l.last().await;
    l.op(l.a,"request.answer",json!({"id":id,"expected":"1","reply":{"type":"snooze","until":Utc::now()+chrono::Duration::minutes(10)}})).await;
    l.drain().await;
    let edit = l.fake.lock().unwrap().edits[0].clone();
    assert_eq!(msg["ts"], edit["ts"]);
    assert_eq!(l.press(&edit, "UA", "2").await.1["status"], "answered");
}
#[tokio::test]
async fn private_redacts_existing_and_queued() {
    let l = setup().await;
    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    let id = l.issue(l.a.actor).await;
    for n in 0..3 {
        l.op(l.agent,"request.ask",json!({"id":Id::new_v4(),"issue":id,"to":l.a.actor,"question":format!("Hidden {n}?"),"options":["Hidden option"],"deadline":soon()})).await;
        if n < 2 {
            l.drain().await;
        }
    }
    l.op(
        l.a,
        "issue.update",
        json!({"id":id,"expected":"1","patch":{"scope":"private"}}),
    )
    .await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert!(!f.posts[2].1.to_string().contains("Hidden"));
    assert!(!f.posts[2].1.to_string().contains("worker"));
    for original in &f.posts[..2] {
        assert!(f.edits.iter().any(|e| e["ts"] == original.1["ts"]
            && !e.to_string().contains("Hidden")
            && !e.to_string().contains("worker")
            && !e.to_string().contains("zack.answer")));
    }
}
#[tokio::test]
async fn news_of_a_private_deal_are_taken_back() {
    let l = setup().await;
    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    let line = l.op(l.a, "crm.setup", json!({})).await["pipelines"][0].clone();
    let mut stages = line["stages"].clone();
    for n in [1, 2] {
        stages[n]["on_enter"] = json!([{"do":"tell","who":l.a.actor}]);
    }
    let edit = json!({"pipeline":{"id":line["id"],"expected":line["rev"],"stages":stages}});
    l.op(l.a, "crm.save", edit).await;
    let id = Id::new_v4();
    let new = json!({"id":id,"expected":"0","name":"Takeover","stage":stages[1]["id"]});
    let deal = l.op(l.b, "deal.save", new).await;
    // One message is there, and the next one still waits.
    assert!(l.last().await.to_string().contains("Takeover"));
    let on = json!({"id":id,"expected":deal["rev"],"stage":stages[2]["id"]});
    let deal = l.op(l.b, "deal.save", on).await;
    let hide = json!({"id":id,"expected":deal["rev"],"scope":"private"});
    l.op(l.b, "deal.save", hide).await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(f.posts.len(), 1);
    let last = f.edits.iter().rfind(|e| e["ts"] == f.posts[0].1["ts"]);
    assert!(!last.unwrap().to_string().contains("Takeover"));
}
#[tokio::test]
async fn match_late_member() {
    let l = setup().await;
    l.sql("UPDATE actors SET slack_user_id=NULL WHERE workspace_id=$1")
        .await;
    l.ask().await;
    assert_eq!(l.last().await["channel"], "DA");
}
#[tokio::test]
async fn duplicate_and_removed() {
    let l = setup().await;
    l.fake.lock().unwrap().duplicate = true;
    l.sql("UPDATE actors SET slack_user_id=NULL WHERE workspace_id=$1")
        .await;
    l.issue(l.b.actor).await;
    l.drain().await;
    l.sql("INSERT INTO removed_logins(workspace_id,email) VALUES($1,'a@example.test')")
        .await;
    l.ask().await;
    l.drain().await;
    assert_eq!(l.count("status='parked'").await, 2);
    assert!(l.fake.lock().unwrap().posts.is_empty());
}
#[tokio::test]
async fn paused_worker_is_visible() {
    let l = setup().await;
    l.ask().await;
    l.sql("UPDATE notification_outbox SET available_at=now()-interval '2 minutes' WHERE workspace_id=$1").await;
    let page = l.page("/slack").await;
    assert!(!page.contains("Direct messages are enabled") && page.contains("Oldest due"));
    let health: Value = serde_json::from_str(&l.page("/api/health").await).unwrap();
    let status = &health["meta"]["slack"];
    assert_eq!(status["running"], false);
    assert!(status["oldest_due_seconds"].as_i64().unwrap() >= 120);
}
#[tokio::test]
async fn rate_limit_pauses_team() {
    let l = setup().await;
    l.ask().await;
    l.fake.lock().unwrap().error = 429;
    l.drain().await;
    l.issue(l.b.actor).await;
    l.drain().await;
    assert!(l.fake.lock().unwrap().posts.is_empty());
}
#[tokio::test]
async fn fallback_text() {
    let l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    assert!(msg["text"].as_str().unwrap().contains("question"));
    assert!(!msg["text"].as_str().unwrap().contains("Proceed"));
}
#[tokio::test]
async fn reuse_identity() {
    let l = setup().await;
    for nonce in ["1", "2"] {
        l.ask().await;
        assert_eq!(
            l.press(&l.last().await, "UA", nonce).await.1["status"],
            "answered"
        );
    }
    let n:i64=sqlx::query_scalar("SELECT count(*) FROM connections WHERE workspace_id=$1 AND client_id='slack-action' AND revoked_at IS NOT NULL").bind(l.ws).fetch_one(&l.db).await.unwrap();
    assert_eq!(n, 1);
}
#[tokio::test]
async fn fast_ack() {
    let l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    l.fake.lock().unwrap().slow = true;
    let t = Instant::now();
    assert_eq!(l.press(&msg, "UA", "1").await.0, 200);
    assert!(t.elapsed() < Duration::from_secs(3));
    tokio::time::timeout(Duration::from_secs(6), async {
        while l.count("template_args->>'event'='edit'").await == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
}
#[tokio::test]
async fn expired_answer() {
    let l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    l.sql("UPDATE requests SET deadline=now()-interval '1 minute' WHERE workspace_id=$1")
        .await;
    let (code, body) = l.press(&msg, "UA", "1").await;
    assert!(code.is_client_error() || body["status"] == "stale");
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert!(
        f.edits[0]
            .to_string()
            .contains("Your answer did not arrive")
    );
    assert!(!f.edits[0].to_string().contains("zack.answer"));
}
#[tokio::test]
async fn saving_quiet_hours_releases_queue() {
    let l = setup().await;
    l.sql("UPDATE actors SET slack_start=(now() AT TIME ZONE 'UTC'-interval '1 hour')::time,slack_end=(now() AT TIME ZONE 'UTC'+interval '1 hour')::time WHERE workspace_id=$1").await;
    l.ask().await;
    l.drain().await;
    assert_eq!(l.count("reason='quiet_hours'").await, 1);
    let csrf = crate::html::csrf(&l.app, &l.a.connection.to_string(), "/slack");
    let body = format!("action=save&csrf={csrf}&zone=UTC&start=00%3A00&end=00%3A00");
    let res = l
        .router()
        .oneshot(
            Request::post("/slack")
                .header("cookie", &l.cookie)
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    l.drain().await;
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}
#[tokio::test]
async fn retention_keeps_live_cards() {
    let l = setup().await;
    let id = l.ask().await;
    l.drain().await;
    l.op(
        l.agent,
        "request.stop",
        json!({"id":id,"expected":"1","reason":"resolved"}),
    )
    .await;
    l.drain().await;
    l.ask().await;
    l.drain().await;
    l.sql("UPDATE actors SET slack_muted=true WHERE workspace_id=$1")
        .await;
    l.ask().await;
    l.drain().await;
    l.sql("UPDATE notification_outbox SET available_at=now()-interval '40 days',created_at=now()-interval '40 days' WHERE workspace_id=$1").await;
    start(&l.app).await.unwrap();
    assert_eq!(l.count("true").await, 1);
    assert_eq!(l.count("status='sent'").await, 1);
}
#[tokio::test]
async fn concurrent_activation() {
    let l = setup().await;
    activate(&l.app, l.ws, false).await.unwrap();
    l.ask().await;
    // Keep an older domain commit open across activation, as a legacy writer
    // would when it commits a pending row while delivery is being enabled.
    let mut tx = l.db.begin().await.unwrap();
    lock(&mut tx, l.ws).await.unwrap();
    sqlx::query("UPDATE notification_outbox SET status='pending' WHERE workspace_id=$1")
        .bind(l.ws)
        .execute(&mut *tx)
        .await
        .unwrap();
    let activating = start(&l.app);
    tokio::pin!(activating);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut activating)
            .await
            .is_err()
    );
    tx.commit().await.unwrap();
    activating.await.unwrap();
    l.ask().await;
    l.drain().await;
    assert_eq!(l.count("status='skipped'").await, 1);
    assert_eq!(l.count("status='sent'").await, 1);
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}
#[tokio::test]
async fn worker_survives_panic() {
    let l = setup().await;
    l.ask().await;
    l.app.slack.panic_after_claim.store(true, Ordering::Relaxed);
    l.issue(l.b.actor).await;
    let (stop, rx) = watch::channel(false);
    let worker = tokio::spawn(run(l.app.clone(), rx));
    tokio::time::timeout(Duration::from_secs(8), async {
        while l.count("status='sent'").await == 0 {
            assert!(!worker.is_finished());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(l.count("status='claimed'").await, 1);
    l.pending().await;
    tokio::time::timeout(Duration::from_secs(4), async {
        while l.count("status='sent'").await < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    stop.send(true).unwrap();
    worker.await.unwrap();
    assert_eq!(l.fake.lock().unwrap().posts.len(), 2);
}

#[tokio::test]
async fn duplicate_local_email_blocks_delivery() {
    let l = setup().await;
    l.sql("UPDATE actors SET verified_email='A@example.test' WHERE workspace_id=$1 AND verified_email='b@example.test'").await;
    l.ask().await;
    l.drain().await;
    assert_eq!(l.count("status='parked'").await, 1);
    assert!(l.fake.lock().unwrap().posts.is_empty());
}
#[tokio::test]
async fn stale_worker_cannot_commit() {
    let l = setup().await;
    l.ask().await;
    l.fake.lock().unwrap().slow = true;
    let first = tick(&l.app, l.ws);
    let takeover = async {
        while l.count("status='claimed'").await == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        l.pending().await;
        l.fake.lock().unwrap().slow = false;
        l.drain().await;
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(first, takeover)
    })
    .await
    .unwrap();
    result.unwrap();
    assert_eq!(l.count("status='sent' AND attempts=2").await, 1);
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}
#[tokio::test]
async fn crash_lookup_failure_never_authorizes_a_second_post() {
    let l = setup().await;
    l.ask().await;
    let job = claim(&l.app, l.ws).await.unwrap().unwrap();
    deliver(&l.app, &job).await.unwrap();
    l.pending().await;
    l.fake.lock().unwrap().fail_lookup = true;
    l.drain().await;
    l.pending().await;
    l.drain().await;
    assert_eq!(l.count("status='sent'").await, 1);
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}

#[tokio::test]
async fn measure_completion_at_200k() {
    use sqlx::Acquire;
    let l = setup().await;
    activate(&l.app, l.ws, false).await.unwrap();
    let id = l.issue(l.b.actor).await;
    let mut tx = l.db.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO issues(workspace_id,number,title,creator_id,scope,rev,status)
        SELECT $1,n+10000,'Synthetic',$2,'workspace',1,'todo' FROM generate_series(1,5000) n",
    )
    .bind(l.ws)
    .bind(l.a.actor)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO audit_events(workspace_id,actor_id,sync_seq,op,subjects,safe_changes)
        SELECT $1,$2,n+1000,'issue.update',array['issue:'||i.id::text],
          CASE WHEN n%10=0 THEN jsonb_build_array(jsonb_build_object('field','assignee','after',$3::uuid))
          ELSE '[{\"field\":\"title\",\"after\":\"synthetic\"}]' END
        FROM generate_series(1,200000) n JOIN issues i ON i.workspace_id=$1 AND i.number=10001+(n/10)%5000")
        .bind(l.ws).bind(l.a.actor).bind(l.b.actor).execute(&mut *tx).await.unwrap();
    for q in ["ANALYZE issues", "ANALYZE audit_events"] {
        sqlx::query(q).execute(&mut *tx).await.unwrap();
    }
    sqlx::query("SET LOCAL ROLE zack_runtime")
        .execute(&mut *tx)
        .await
        .unwrap();
    crate::set_scope(&mut tx, l.ws, l.b.actor).await.unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT row_security_active('audit_events')")
            .fetch_one(&mut *tx)
            .await
            .unwrap()
    );
    let mut times = vec![];
    for _ in 0..25 {
        let mut sub = tx.begin().await.unwrap();
        let t = Instant::now();
        lock(&mut sub, l.ws).await.unwrap();
        let input = zack_proto::IssueTransitionInput {
            id,
            expected: zack_proto::Rev::from(1),
            status: zack_proto::Status::Done,
            evidence: None,
        };
        zack_core::issues::issue_transition(
            &mut sub,
            zack_core::Call {
                core: &l.app.core,
                auth: l.b,
                idempotency_key: None,
                waits: false,
            },
            input,
        )
        .await
        .unwrap();
        times.push(t.elapsed());
        sub.rollback().await.unwrap();
    }
    // Inspect the exact query prepared by the reducer, including its RLS
    // policy. A scan on just the tenant key reads all 20,000 assignments.
    let statement:String=sqlx::query_scalar("SELECT statement FROM pg_prepared_statements WHERE statement LIKE 'WITH dependents AS (%' AND statement LIKE '%audit_events%' LIMIT 1")
        .fetch_one(&mut *tx).await.unwrap();
    let plan: Vec<String> = sqlx::query_scalar(&format!(
        "EXPLAIN (ANALYZE,COSTS OFF,TIMING OFF) {statement}"
    ))
    .bind(l.ws)
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    let bounded = plan
        .iter()
        .any(|line| line.contains("Index Cond:") && line.contains("subjects[1]"));
    tx.rollback().await.unwrap();
    times.sort();
    println!(
        "runtime RLS, Slack disabled, 200k synthetic events, workspace lock through issue_transition: {times:?} p95 {:?}",
        times[23]
    );
    assert!(bounded, "{}", plan.join("\n"));
}

#[tokio::test]
async fn failed_start_retries_and_reports_recovery() {
    let mut l = Lab::new(&std::env::var("DATABASE_URL").unwrap()).await;
    let config = &mut Arc::get_mut(&mut l.app).unwrap().config;
    config.slack_bot_token = Some(CANARY.into());
    config.slack_delivery = Some(l.a.actor.to_string());
    l.fake.lock().unwrap().fail_start = true;
    let (stop, rx) = watch::channel(false);
    let worker = tokio::spawn(run(l.app.clone(), rx));
    let start = Instant::now();
    tokio::time::timeout(Duration::from_secs(45), async {
        loop {
            let installed: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND enabled)",
            )
            .bind(l.ws)
            .fetch_one(&l.db)
            .await
            .unwrap();
            if installed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    println!(
        "recovered after first auth failure in {:?}",
        start.elapsed()
    );
    l.ask().await;
    tokio::time::timeout(Duration::from_secs(4), async {
        while l.count("status='sent'").await == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let health: Value = serde_json::from_str(&l.page("/api/health").await).unwrap();
    assert_eq!(health["meta"]["slack"]["running"], true);
    stop.send(true).unwrap();
    worker.await.unwrap();
    let health: Value = serde_json::from_str(&l.page("/api/health").await).unwrap();
    assert_eq!(health["meta"]["slack"]["running"], false);
}

#[tokio::test]
async fn berlin_quiet_nights_follow_both_clock_changes() {
    let l = setup().await;
    l.sql("UPDATE actors SET slack_zone='Europe/Berlin',slack_start='22:00',slack_end='07:00' WHERE workspace_id=$1").await;
    for (at, hours) in [("2026-03-28T21:00:00Z", 8), ("2026-10-24T20:00:00Z", 10)] {
        let at = at.parse::<chrono::DateTime<Utc>>().unwrap();
        let row = sqlx::query(&person_sql())
            .bind(l.ws)
            .bind(l.a.actor)
            .bind(at)
            .fetch_one(&l.db)
            .await
            .unwrap();
        assert_eq!(quiet_delay(&row), Some(hours * 3600));
        let end = sqlx::query(&person_sql())
            .bind(l.ws)
            .bind(l.a.actor)
            .bind(at + chrono::Duration::hours(hours))
            .fetch_one(&l.db)
            .await
            .unwrap();
        assert_eq!(quiet_delay(&end), None);
    }
}
#[tokio::test]
async fn durable_tap_recovery() {
    let l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    l.fake.lock().unwrap().fail_member = true;
    assert_eq!(l.press(&msg, "UA", "1").await.1["status"], "accepted");
    l.sql("UPDATE connector_deliveries SET received_at=now()-interval '1 minute' WHERE workspace_id=$1").await;
    let (a, b) = tokio::join!(
        crate::webhooks::recover_answer(&l.app, l.ws),
        crate::webhooks::recover_answer(&l.app, l.ws)
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(l.count("template_args->>'event'='edit'").await, 1);
    assert_eq!(l.press(&msg, "UA", "1").await.1["status"], "duplicate");
}

impl Lab {
    async fn transition(&self, actor: Principal, id: Id, rev: u32, status: &str) {
        self.op(
            actor,
            "issue.transition",
            json!({"id":id,"expected":rev.to_string(),"status":status}),
        )
        .await;
    }
    async fn quiet(&self) {
        self.sql("UPDATE actors SET slack_start=(now() AT TIME ZONE 'UTC'-interval '1 hour')::time,slack_end=(now() AT TIME ZONE 'UTC'+interval '1 hour')::time WHERE workspace_id=$1").await;
    }
}
#[tokio::test]
async fn privacy_clears_every_receipt_even_during_quiet_hours_or_mute() {
    for mode in ["normal", "muted", "quiet"] {
        let l = setup().await;
        l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
            .await;
        let id = Id::new_v4();
        l.op(
            l.b,
            "issue.create",
            json!({"id":id,"mode":"commit","fields":{"title":"Deploy","assignee":l.a.actor}}),
        )
        .await;
        l.drain().await;
        l.op(
            l.a,
            "issue.update",
            json!({"id":id,"expected":"1","patch":{"assignee":l.b.actor}}),
        )
        .await;
        l.drain().await;
        l.transition(l.b, id, 2, "done").await;
        l.drain().await;
        if mode == "muted" {
            l.sql("UPDATE actors SET slack_muted=true WHERE workspace_id=$1")
                .await;
        }
        if mode == "quiet" {
            l.quiet().await;
            l.transition(l.b, id, 3, "todo").await;
            l.drain().await;
        }
        let rev = if mode == "quiet" { "4" } else { "3" };
        l.op(
            l.b,
            "issue.update",
            json!({"id":id,"expected":rev,"patch":{"scope":"private"}}),
        )
        .await;
        l.drain().await;
        let f = l.fake.lock().unwrap();
        assert_eq!(f.posts.len(), 3);
        for (_, m) in &f.posts {
            let last = f
                .edits
                .iter()
                .rev()
                .find(|e| e["channel"] == m["channel"] && e["ts"] == m["ts"])
                .unwrap_or(m);
            assert!(
                !last.to_string().contains("Deploy"),
                "{mode} left a visible title"
            );
        }
    }
}

#[tokio::test]
async fn transient_failures_retry_for_a_day_and_while_questions_are_open() {
    let l = setup().await;
    l.ask().await;
    l.issue(l.b.actor).await;
    for attempts in [7, 15, 1000] {
        sqlx::query("UPDATE notification_outbox SET attempts=$2,available_at=now(),created_at=now()-interval '23 hours' WHERE workspace_id=$1")
        .bind(l.ws).bind(attempts).execute(&l.db).await.unwrap();
        for _ in 0..2 {
            l.fake.lock().unwrap().fail_member = true;
            assert!(tick(&l.app, l.ws).await.unwrap());
        }
        assert_eq!(
            l.count(
                "status='pending' AND available_at BETWEEN now() AND now()+interval '15 minutes'"
            )
            .await,
            2
        );
    }
    l.sql("UPDATE notification_outbox SET created_at=now()-interval '25 hours',available_at=now() WHERE workspace_id=$1").await;
    l.drain().await;
    assert_eq!(l.count("status='skipped' AND item LIKE 'issue:%'").await, 1);
    assert_eq!(l.count("status='sent' AND item LIKE 'request:%'").await, 1);
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}

#[tokio::test]
async fn draining_waits_for_a_busy_workspace_rollback() {
    use sqlx::Connection;

    let l = setup().await;
    l.issue(l.b.actor).await;
    // Keep this connection out of the pool. A rollback left for the pool to
    // flush would still hold the lock when another connection claims the job.
    let mut connection = l.db.acquire().await.unwrap();
    let tx = connection.begin().await.unwrap();
    let result: Result<(), Failure> = prepare(tx, l.ws, async |tx| {
        sqlx::query("UPDATE notification_outbox SET status='skipped' WHERE workspace_id=$1")
            .bind(l.ws)
            .execute(&mut **tx)
            .await?;
        Err(Skip("no_message"))
    })
    .await;
    assert!(matches!(result, Err(Skip("no_message"))));
    assert!(tick(&l.app, l.ws).await.unwrap());
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}

#[tokio::test]
async fn quiet_hours_collapse_repeated_completions() {
    let l = setup().await;
    let id = l.issue(l.b.actor).await;
    l.drain().await;
    l.quiet().await;
    for rev in 1..=5 {
        l.transition(l.b, id, rev, if rev % 2 == 1 { "done" } else { "todo" })
            .await;
        l.drain().await;
    }
    l.sql("UPDATE actors SET slack_start=slack_end WHERE workspace_id=$1")
        .await;
    l.pending().await;
    l.drain().await;
    assert_eq!(
        l.fake
            .lock()
            .unwrap()
            .posts
            .iter()
            .filter(|(_, m)| m["channel"] == "DA")
            .count(),
        1
    );
    assert_eq!(
        l.count("status='skipped' AND template_args->>'event'='issue.done'")
            .await,
        2
    );
}

#[tokio::test]
async fn changed_slack_email_refreshes_or_clears_the_mapping() {
    for replacement in [true, false] {
        let l = setup().await;
        {
            let mut f = l.fake.lock().unwrap();
            f.changed_email = true;
            f.replacement = replacement;
        }
        l.ask().await;
        l.drain().await;
        let mapped: Option<String> =
            sqlx::query_scalar("SELECT slack_user_id FROM actors WHERE workspace_id=$1 AND id=$2")
                .bind(l.ws)
                .bind(l.a.actor)
                .fetch_one(&l.db)
                .await
                .unwrap();
        assert_eq!(mapped.as_deref(), replacement.then_some("UC"));
        if replacement {
            assert_eq!(l.fake.lock().unwrap().posts[0].1["channel"], "DC");
        } else {
            assert!(l.fake.lock().unwrap().posts.is_empty());
            l.app
                .slack
                .heartbeat
                .store(Utc::now().timestamp(), Ordering::Release);
            assert!(l.page("/slack").await.contains("No Slack account matches"));
        }
    }
}

#[tokio::test]
async fn clock_skew_recovers_crash_and_lost_response() {
    for lost in [false, true] {
        let l = setup().await;
        l.ask().await;
        l.fake.lock().unwrap().clock_skew = -30;
        if lost {
            l.fake.lock().unwrap().lost_response = true;
            l.drain().await;
        } else {
            let job = claim(&l.app, l.ws).await.unwrap().unwrap();
            deliver(&l.app, &job).await.unwrap();
        }
        l.pending().await;
        l.drain().await;
        assert_eq!(l.count("status='sent'").await, 1);
        assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
    }
}

#[tokio::test]
async fn old_button_is_silent_after_delivery_stops() {
    let mut l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    Arc::get_mut(&mut l.app).unwrap().config.slack_delivery = None;
    start(&l.app).await.unwrap();
    let calls = l.fake.lock().unwrap().calls;
    let told = l.press(&msg, "UA", "1").await;
    assert_eq!(l.fake.lock().unwrap().calls, calls);
    assert_eq!(told, (StatusCode::SERVICE_UNAVAILABLE, Value::Null));
    assert_eq!(l.count("template_args->>'event'='edit'").await, 0);
}

#[tokio::test]
async fn own_completion_only_wakes_waiting_agent() {
    let l = setup().await;
    let work = l.issue(l.a.actor).await;
    let blocked = l.issue(l.a.actor).await;
    l.op(
        l.a,
        "issue.relate",
        json!({"id":work,"to":blocked,"relation":"blocks","expected":"1","remove":false}),
    )
    .await;
    l.op(l.agent,"session.beat",json!({"session_id":Id::new_v4(),"state":"waiting_for_human","listener":true,"issue":blocked})).await;
    let since: i64 = sqlx::query_scalar("SELECT sync_seq FROM workspaces WHERE id=$1")
        .bind(l.ws)
        .fetch_one(&l.db)
        .await
        .unwrap();
    l.transition(l.a, work, 2, "done").await;
    let input = json!({"since":since.to_string(),"seconds":0});
    let agent = l.op(l.agent, "request.wait", input.clone()).await;
    assert_eq!(agent["items"][0]["subject"], format!("issue:{work}"));
    let owner = l.op(l.a, "request.wait", input).await;
    assert_eq!(owner["items"], json!([]));
}

#[path = "tests/recovery.rs"]
mod recovery;
#[path = "tests/write.rs"]
mod write;

/// An agent finished the work, and Slack told the person who had assigned it.
#[tokio::test]
async fn told_work_is_reopened_instead_of_undone() {
    let l = setup().await;
    let id = l.issue(l.agent.actor).await;
    let comment = Id::new_v4();
    let said = json!({"id":comment,"issue":id,"body":"Deployed"});
    l.op(l.agent, "issue.comment", said).await;
    let proof = json!({"note":"Deployed","source_ref":format!("comment:{comment}")});
    let done = json!({"id":id,"status":"done","expected":"1","evidence":proof});
    let done = l.op(l.agent, "issue.transition", done).await;
    l.drain().await;
    let posted = l.fake.lock().unwrap().posts.last().unwrap().1.clone();
    assert_eq!(posted["channel"], "DA");
    let post = async |name: &str, input: Value| {
        let request = Request::post(format!("/api/v1/op/{name}"))
            .header("cookie", &l.cookie)
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/json")
            .header("idempotency-key", Id::new_v4().to_string())
            .body(Body::from(input.to_string()));
        let router = crate::api::routes().with_state(l.app.clone());
        let reply = router.oneshot(request.unwrap()).await.unwrap();
        let status = reply.status().as_u16();
        let body = to_bytes(reply.into_body(), 50000).await.unwrap();
        (status, serde_json::from_slice::<Value>(&body).unwrap())
    };
    let refusal = async |op: &str| {
        let event: Id = sqlx::query_scalar(
            "SELECT id FROM audit_events WHERE workspace_id=$1 AND op=$2 ORDER BY sync_seq DESC LIMIT 1",
        )
        .bind(l.ws)
        .bind(op)
        .fetch_one(&l.db)
        .await
        .unwrap();
        let (status, reply) = post("event.undo", json!({ "event_id": event })).await;
        assert_eq!(status, 409, "{reply}");
        reply["error"]["message"].clone()
    };
    assert_eq!(
        refusal("issue.transition").await,
        "The message is out. Reopen the issue instead."
    );
    let reopen = json!({"id":id,"status":"todo","expected":done["rev"]});
    let (status, reply) = post("issue.transition", reopen).await;
    assert_eq!(
        (status, &reply["data"]["status"]),
        (200, &json!("todo")),
        "{reply}"
    );
    // The message that is out follows, nobody gets a second one.
    l.drain().await;
    {
        let f = l.fake.lock().unwrap();
        assert_eq!(f.posts.len(), 1);
        assert_eq!(f.edits.last().unwrap()["ts"], posted["ts"]);
        assert!(!f.edits.last().unwrap().to_string().contains("Completed"));
    }

    // Work handed to a colleague was announced too. There is nothing to reopen then.
    let handed = l.issue(l.b.actor).await;
    l.drain().await;
    assert_eq!(
        refusal("issue.create").await,
        "The message is out. Cancel the issue instead."
    );
    let away = json!({"id":handed,"expected":"1","patch":{"assignee":null}});
    let away = l.op(l.a, "issue.update", away).await;
    let back = json!({"id":handed,"expected":away["value"]["rev"],"patch":{"assignee":l.b.actor}});
    l.op(l.a, "issue.update", back).await;
    l.drain().await;
    assert_eq!(
        refusal("issue.update").await,
        "The message is out. Change the assignee instead."
    );
}

#[tokio::test]
async fn worker_retries_after_a_transient_pool_timeout() {
    let mut l = setup().await;
    l.ask().await;
    // Keep this workspace's only runtime connection until the first
    // activation fails. The admin pool can still inspect the outbox.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_millis(500))
        .connect_with((*l.app.core.pool.connect_options()).clone())
        .await
        .unwrap();
    let held = pool.acquire().await.unwrap();
    let app = Arc::get_mut(&mut l.app).unwrap();
    Arc::get_mut(&mut app.core).unwrap().pool = pool;
    app.slack.heartbeat.store(1, Ordering::Release);
    let (stop, rx) = watch::channel(false);
    let worker = tokio::spawn(run(l.app.clone(), rx));
    tokio::time::timeout(Duration::from_secs(8), async {
        while l.app.slack.heartbeat.load(Ordering::Acquire) != 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(held);
        while l.count("status='sent'").await == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("an available pool must resume delivery before the old 30 s restart");
    stop.send(true).unwrap();
    worker.await.unwrap();
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
}
/// A message says what a question holds, and nobody answers there what cannot be seen.
#[tokio::test]
async fn hidden_characters() {
    let l = setup().await;
    for (n, (question, option, answers)) in [
        ("Deploy ➡\u{fe0e}?", "Go ➡\u{fe0e}", true),
        ("Deploy?", "Ye\u{200b}s", false),
        ("Deploy\u{202e}no?", "Yes", false),
    ]
    .into_iter()
    .enumerate()
    {
        let id = Id::new_v4();
        l.op(l.agent, "request.ask", json!({"id":id,"to":l.a.actor,"question":question,"options":[option,"No"],"deadline":Utc::now()+chrono::Duration::hours(1)})).await;
        let mut msg = l.last().await;
        let text = msg.to_string();
        assert_eq!(text.contains("zack.answer"), answers, "{question}");
        assert_eq!(text.contains("zack.write"), answers, "{question}");
        let seen = zack_proto::card::spelled(question);
        assert_eq!(
            msg["blocks"][0]["text"]["text"],
            format!("worker asks\n{seen}")
        );
        if answers {
            let label = &msg["blocks"][1]["elements"][0]["text"]["text"];
            assert_eq!(label, "Go ➡\\u{fe0e}");
            assert_eq!(l.press(&msg, "UA", "0").await.1["status"], "answered");
            let said: String =
                sqlx::query_scalar("SELECT outcome->>'text' FROM requests WHERE id=$1")
                    .bind(id)
                    .fetch_one(&l.db)
                    .await
                    .unwrap();
            assert_eq!(said, option);
            continue;
        }
        // A message from before the rule still has its buttons.
        let outbox: Id = serde_json::from_value(msg["blocks"][0]["block_id"].clone()).unwrap();
        let body: Value = sqlx::query_scalar("SELECT body FROM requests WHERE id=$1")
            .bind(id)
            .fetch_one(&l.db)
            .await
            .unwrap();
        let value = answer_value(&l.app, outbox, 1, &body, 0);
        msg["blocks"][1]["elements"][0] = json!({"action_id":"zack.answer.0","value":value});
        let pressed = l.press(&msg, "UA", &n.to_string()).await;
        assert_eq!(pressed.1["status"], "stale", "{question}");
    }
}
/// Access is given on the page of the request, which the message links to. Words in Slack give nothing.
#[tokio::test]
async fn access_is_not_given_with_words() {
    let l = setup().await;
    let id = Id::new_v4();
    l.op(l.agent, "request.ask", json!({"id":id,"to":l.a.actor,"question":"May I read the logs?","options":["Yes","No"],"deadline":Utc::now()+chrono::Duration::hours(1)})).await;
    let body: Value = sqlx::query_scalar(
        "UPDATE requests SET body=body||'{\"open\":[{\"kind\":\"service\",\"name\":\"Railway\",\"level\":\"look\"}]}'
         WHERE id=$1 RETURNING body",
    )
    .bind(id)
    .fetch_one(&l.db)
    .await
    .unwrap();
    let mut msg = l.last().await;
    let text = msg.to_string();
    assert!(!text.contains("zack.answer") && !text.contains("zack.write"));
    assert!(text.contains(&format!("approve/{id}")), "{text}");
    // Somebody sends the press all the same.
    let outbox: Id = serde_json::from_value(msg["blocks"][0]["block_id"].clone()).unwrap();
    let value = answer_value(&l.app, outbox, 1, &body, 0);
    msg["blocks"][1]["elements"][0] = json!({"action_id":"zack.answer.0","value":value});
    assert_eq!(l.press(&msg, "UA", "0").await.1["status"], "stale");
    let state: String = sqlx::query_scalar("SELECT state FROM requests WHERE id=$1")
        .bind(id)
        .fetch_one(&l.db)
        .await
        .unwrap();
    assert_eq!(state, "pending");
}
