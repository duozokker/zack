use super::*;

impl Lab {
    async fn private(&self, issue: Id) {
        self.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
            .await;
        self.op(
            self.a,
            "issue.update",
            json!({"id":issue,"expected":"1","patch":{"scope":"private","assignee":self.a.actor}}),
        )
        .await;
    }
}

#[tokio::test]
async fn privacy_survives_disable_exclusion_and_reinstall() {
    for case in ["off", "excluded", "reconnect", "different_bot"] {
        let mut l = setup().await;
        let id = l.issue(l.b.actor).await;
        let post = l.last().await;
        match case {
            "off" => {
                Arc::get_mut(&mut l.app).unwrap().config.slack_delivery = None;
                start(&l.app).await.unwrap();
            }
            "excluded" => {
                Arc::get_mut(&mut l.app).unwrap().config.slack_delivery =
                    Some(l.a.actor.to_string());
                start(&l.app).await.unwrap();
            }
            _ => {
                let (cid, rev) = sqlx::query_as(
                    "SELECT id,rev FROM connectors WHERE workspace_id=$1 AND enabled",
                )
                .bind(l.ws)
                .fetch_one(&l.db)
                .await
                .unwrap();
                disconnect(&l.app, l.ws, cid, rev, "disconnected")
                    .await
                    .unwrap();
                if case == "different_bot" {
                    l.sql("UPDATE connectors SET slack_bot='B2' WHERE workspace_id=$1")
                        .await;
                }
            }
        }
        l.private(id).await;
        match case {
            "off" => l.enable().await,
            "excluded" => (),
            _ => l.install().await,
        }
        for _ in 0..2 {
            start(&l.app).await.unwrap();
            l.drain().await;
        }
        let f = l.fake.lock().unwrap();
        assert_eq!(f.posts.len(), 1);
        assert_eq!(
            f.edits.len(),
            usize::from(case != "different_bot"),
            "{case}"
        );
        for edit in &f.edits {
            assert_eq!(edit["ts"], post["ts"]);
            assert_eq!(edit["channel"], post["channel"]);
            assert_eq!(edit["text"], "This item is now private.");
        }
    }
}

#[tokio::test]
async fn complete_negative_history_retries_an_open_question_only() {
    let l = setup().await;
    l.ask().await;
    l.issue(l.b.actor).await;
    for _ in 0..2 {
        let job = claim(&l.app, l.ws).await.unwrap().unwrap();
        let mut tx = l.app.scoped(l.ws, job.person).await.unwrap();
        reserve(
            &mut tx,
            &job,
            1,
            if job.person == l.a.actor { "DA" } else { "DB" },
            true,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    l.pending().await;
    l.drain().await;
    assert_eq!(
        l.count("status='parked' AND reason='unknown_delivery'")
            .await,
        1
    );
    let f = l.fake.lock().unwrap();
    assert_eq!(f.posts.len(), 1);
    assert_eq!(f.posts[0].1["channel"], "DA");
}

#[tokio::test]
async fn recover_before_recipient_checks_and_keep_private_link() {
    for case in ["muted", "removed", "quiet", "excluded"] {
        let mut l = setup().await;
        let issue = l.issue(l.a.actor).await;
        let id = Id::new_v4();
        l.op(l.agent,"request.ask",json!({"id":id,"issue":issue,"to":l.a.actor,"question":"Deploy now?","options":["Yes"],"deadline":soon()})).await;
        let job = claim(&l.app, l.ws).await.unwrap().unwrap();
        let ts = deliver(&l.app, &job).await.unwrap();
        match case {
            "muted" => {
                l.sql("UPDATE actors SET slack_muted=true WHERE workspace_id=$1")
                    .await
            }
            "quiet" => l.quiet().await,
            "excluded" => {
                Arc::get_mut(&mut l.app).unwrap().config.slack_delivery =
                    Some(l.b.actor.to_string());
                start(&l.app).await.unwrap();
            }
            _ => l.fake.lock().unwrap().deleted = true,
        }
        l.pending().await;
        l.drain().await;
        l.private(issue).await;
        l.drain().await;
        let f = l.fake.lock().unwrap();
        assert_eq!(f.posts.len(), 1);
        assert_eq!(f.edits.len(), 1, "{case}");
        let m = &f.edits[0];
        assert_eq!(m["ts"], ts);
        assert_eq!(
            m["blocks"][0]["text"]["text"],
            "A private question needs your answer."
        );
        assert!(m.to_string().contains(&format!("approve/{id}")));
        assert!(!m.to_string().contains("Deploy"));
    }
}

impl Lab {
    async fn answer(&self, id: Id) {
        self.op(
            self.a,
            "request.answer",
            json!({"id":id,"expected":"1","reply":{"type":"answer","text":"Yes"}}),
        )
        .await;
    }
}

#[tokio::test]
async fn app_answer_before_first_delivery_suppresses_the_dm() {
    let l = setup().await;
    let id = l.ask().await;
    l.answer(id).await;
    l.drain().await;
    assert!(l.fake.lock().unwrap().posts.is_empty());
    assert!(l.fake.lock().unwrap().edits.is_empty());
}

#[tokio::test]
async fn only_explicit_people_can_receive_messages() {
    let mut l = setup().await;
    for value in [None, Some("all"), Some(""), Some("not-a-person")] {
        Arc::get_mut(&mut l.app).unwrap().config.slack_delivery = value.map(String::from);
        assert!(start(&l.app).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn stored_press_survives_an_outage_or_explains_why_it_closed() {
    for expired in [false, true] {
        let l = setup().await;
        l.ask().await;
        let msg = l.last().await;
        l.fake.lock().unwrap().fail_member = true;
        assert_eq!(l.press(&msg, "UA", "1").await.1["status"], "accepted");
        for _ in 0..12 {
            l.sql("UPDATE connector_deliveries SET slack_next_attempt=now() WHERE workspace_id=$1")
                .await;
            l.fake.lock().unwrap().fail_member = true;
            webhooks::recover_answer(&l.app, l.ws).await.unwrap();
        }
        let pending:bool=sqlx::query_scalar("SELECT state='pending' AND slack_next_attempt>now()+interval '10 minutes' FROM connector_deliveries WHERE workspace_id=$1")
        .bind(l.ws).fetch_one(&l.db).await.unwrap();
        assert!(pending);
        if expired {
            l.sql("UPDATE requests SET deadline=now()-interval '1 minute' WHERE workspace_id=$1")
                .await;
            l.fake.lock().unwrap().fail_member = true;
        }
        l.sql("UPDATE connector_deliveries SET slack_next_attempt=now() WHERE workspace_id=$1")
            .await;
        webhooks::recover_answer(&l.app, l.ws).await.unwrap();
        l.drain().await;
        let f = l.fake.lock().unwrap();
        assert_eq!(f.posts.len(), 1);
        assert_eq!(f.edits.len(), 1);
        assert!(f.edits[0].to_string().contains(if expired {
            "Your answer did not arrive"
        } else {
            "Answered by A"
        }));
    }
}

#[tokio::test]
async fn silent_receipts_ignore_mute_and_quiet_and_include_the_choice() {
    for mode in ["muted", "quiet", "normal"] {
        let l = setup().await;
        l.op(l.b,"request.ask",json!({"id":Id::new_v4(),"to":l.a.actor,"question":"When?","options":["Monday","Tuesday"],"deadline":soon()})).await;
        let msg = l.last().await;
        match mode {
            "muted" => {
                l.sql("UPDATE actors SET slack_muted=true WHERE workspace_id=$1")
                    .await
            }
            "quiet" => l.quiet().await,
            _ => (),
        }
        assert_eq!(l.press(&msg, "UA", "1").await.1["status"], "answered");
        l.drain().await;
        let f = l.fake.lock().unwrap();
        assert_eq!(f.edits.len(), 1);
        assert!(f.edits[0].to_string().contains("Monday"));
        assert!(!f.edits[0].to_string().contains("zack.answer"));
        if mode == "normal" {
            assert!(f.posts[1].1.to_string().contains("Monday"));
        } else {
            assert_eq!(f.posts.len(), 1);
        }
    }
}

#[tokio::test]
async fn losing_access_removes_the_link_and_suppresses_unsent_questions() {
    let l = setup().await;
    let issue = l.issue(l.a.actor).await;
    for sent in [true, false] {
        l.op(l.a,"request.ask",json!({"id":Id::new_v4(),"issue":issue,"to":l.b.actor,"question":"Limited?","options":["Yes"],"deadline":soon()})).await;
        if sent {
            l.drain().await;
        }
    }
    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    l.op(
        l.a,
        "issue.update",
        json!({"id":issue,"expected":"1","patch":{"scope":"private"}}),
    )
    .await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(f.posts.len(), 1);
    assert_eq!(f.edits.len(), 1);
    assert_eq!(f.edits[0]["text"], "This item is now private.");
    assert!(!f.edits[0].to_string().contains("approve"));
}

#[tokio::test]
async fn visibility_read_and_unredaction_share_the_workspace_lock() {
    let l = setup().await;
    let id = l.issue(l.b.actor).await;
    l.drain().await;
    l.sql("UPDATE notification_outbox SET slack_redacted=true WHERE workspace_id=$1")
        .await;
    l.transition(l.b, id, 1, "in_progress").await;
    let job = claim(&l.app, l.ws).await.unwrap().unwrap();
    let mut blocker = l.db.begin().await.unwrap();
    let pid:i32=sqlx::query_scalar("SELECT pg_backend_pid() FROM notification_outbox WHERE workspace_id=$1 AND status='sent' FOR UPDATE")
        .bind(l.ws).fetch_one(&mut *blocker).await.unwrap();
    let check = async {
        tokio::time::timeout(Duration::from_secs(8), async {
            while !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(&l.db)
            .await
            .unwrap()
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let unlocked = sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE SKIP LOCKED")
            .bind(l.ws)
            .fetch_optional(&mut *blocker)
            .await
            .unwrap();
        blocker.rollback().await.unwrap();
        assert!(unlocked.is_none());
    };
    let (result, ()) = tokio::join!(deliver(&l.app, &job), check);
    result.unwrap();
}

#[tokio::test]
async fn narrower_replica_leaves_new_pilot_work_and_presses_for_its_peer() {
    let mut l = setup().await;
    l.ask().await;
    let msg = l.last().await;
    l.fake.lock().unwrap().fail_member = true;
    assert_eq!(l.press(&msg, "UA", "1").await.1["status"], "accepted");
    l.sql("UPDATE connector_deliveries SET slack_next_attempt=now() WHERE workspace_id=$1")
        .await;
    l.ask().await;
    Arc::get_mut(&mut l.app).unwrap().config.slack_delivery = Some(l.b.actor.to_string());
    assert!(claim(&l.app, l.ws).await.unwrap().is_none());
    webhooks::recover_answer(&l.app, l.ws).await.unwrap();
    l.enable().await;
    webhooks::recover_answer(&l.app, l.ws).await.unwrap();
    l.drain().await;
    assert_eq!(l.fake.lock().unwrap().posts.len(), 2);
    assert_eq!(l.fake.lock().unwrap().edits.len(), 1);
}

#[tokio::test]
async fn incomplete_history_delays_but_never_discards_decisions() {
    for case in ["handoff", "takeover", "key"] {
        let l = setup().await;
        l.ask().await;
        match case{
            "handoff"=>l.sql("UPDATE requests r SET kind='handoff',state='pending_release',claimed_by=r.target_id WHERE workspace_id=$1").await,
            "takeover"=>l.sql("WITH parent AS (INSERT INTO requests(workspace_id,kind,requester_id,state,body)
                SELECT workspace_id,'handoff',requester_id,'released','{}' FROM requests WHERE workspace_id=$1 RETURNING id)
                UPDATE requests SET kind='takeover',parent_id=(SELECT id FROM parent),deadline=NULL WHERE workspace_id=$1").await,
            _=>l.sql("UPDATE requests SET kind='key' WHERE workspace_id=$1").await,
        }
        let job = claim(&l.app, l.ws).await.unwrap().unwrap();
        let mut tx = l.app.scoped(l.ws, l.a.actor).await.unwrap();
        reserve(&mut tx, &job, 1, "DA", true).await.unwrap();
        tx.commit().await.unwrap();
        l.fake.lock().unwrap().truncated = true;
        l.pending().await;
        l.drain().await;
        assert_eq!(
            l.count("reason='unknown_delivery' AND status IN ('pending','claimed')")
                .await,
            1,
            "{case}"
        );
        assert!(l.fake.lock().unwrap().posts.is_empty());
        l.fake.lock().unwrap().truncated = false;
        l.pending().await;
        l.drain().await;
        assert_eq!(l.fake.lock().unwrap().posts.len(), 1, "{case}");
    }
}

#[tokio::test]
async fn legacy_duplicate_redactions_keep_the_active_lease() {
    let l = setup().await;
    let mut tx = l.db.begin().await.unwrap();
    sqlx::raw_sql("CREATE TEMP TABLE notification_outbox (
        workspace_id uuid,connector_id uuid,id uuid DEFAULT gen_random_uuid(),template_args jsonb,
        status text,reason text,lease uuid,claim_until timestamptz,commit_seq bigint) ON COMMIT DROP;
        WITH ids AS (SELECT gen_random_uuid() w,gen_random_uuid() c,gen_random_uuid() receipt)
        INSERT INTO notification_outbox(workspace_id,connector_id,template_args,status,lease,claim_until,commit_seq)
        SELECT w,c,jsonb_build_object('redact',receipt),CASE WHEN n=1 THEN 'claimed' ELSE 'pending' END,
         gen_random_uuid(),now()+interval '1 minute',n FROM ids,generate_series(1,3) n;")
        .execute(&mut *tx).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../migrations/0013_slack_redaction.sql"
    ))
    .execute(&mut *tx)
    .await
    .unwrap();
    let result: (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER(WHERE status='claimed' AND lease IS NOT NULL),
      count(*) FILTER(WHERE status='canceled' AND lease IS NULL) FROM notification_outbox",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(result, (1, 2));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn queue_and_privacy_lookups_have_matching_indexes() {
    let l = setup().await;
    let mut tx = l.app.scoped(l.ws, l.a.actor).await.unwrap();
    sqlx::query("SET LOCAL enable_seqscan=off")
        .execute(&mut *tx)
        .await
        .unwrap();
    let plan:Vec<String>=sqlx::query_scalar("EXPLAIN (COSTS OFF) SELECT id FROM notification_outbox
        WHERE workspace_id=$1 AND connector_id=$2 AND recipient=$3 AND item=$4 AND status IN ('pending','claimed')
        ORDER BY commit_seq,id LIMIT 1").bind(l.ws).bind(Id::new_v4()).bind(l.a.actor).bind("request:example").fetch_all(&mut *tx).await.unwrap();
    assert!(plan.join(" ").contains("slack_pending_item"), "{plan:?}");
    let plan: Vec<String> = sqlx::query_scalar(
        "EXPLAIN (COSTS OFF) SELECT id FROM requests WHERE workspace_id=$1 AND issue_id=$2",
    )
    .bind(l.ws)
    .bind(Id::new_v4())
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert!(plan.join(" ").contains("requests_by_issue"), "{plan:?}");
}

#[tokio::test]
async fn stale_queue_statistics_cannot_trigger_a_pairwise_scan() {
    let l = setup().await;
    l.ask().await;
    let mut tx = l.app.scoped(l.ws, l.a.actor).await.unwrap();
    sqlx::query("INSERT INTO notification_outbox(workspace_id,event_id,connector_id,destination,template_args,
        recipient,item,commit_seq)
        SELECT workspace_id,event_id,connector_id,'synthetic:'||n,template_args,recipient,
         'request:'||gen_random_uuid()::text,n
        FROM notification_outbox CROSS JOIN generate_series(1,1000) n WHERE workspace_id=$1")
        .bind(l.ws).execute(&mut *tx).await.unwrap();
    let plan: Vec<String> = sqlx::query_scalar(concat!(
        "EXPLAIN (ANALYZE,COSTS OFF,TIMING OFF) ",
        include_str!("../claim.sql")
    ))
    .bind(l.ws)
    .bind(vec![l.a.actor])
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    let plan = plan.join("\n");
    assert!(
        plan.contains("WindowAgg") && !plan.contains("rows=1001 loops=1001"),
        "{plan}"
    );
}

#[tokio::test]
async fn cleanup_reads_the_old_question_cards_in_bounded_pages() {
    let l = setup().await;
    let mut tx = l.app.scoped(l.ws, l.a.actor).await.unwrap();
    // Isolate the statistics from other tests and count temp buffer accesses,
    // including cache hits. These receipts must all survive for privacy edits.
    sqlx::raw_sql(r#"
CREATE TEMP TABLE requests ON COMMIT DROP AS
 SELECT zack_current_workspace() workspace_id, md5(g::text)::uuid id,
   gen_random_uuid() issue_id, 'answered'::text state FROM generate_series(1,4000) g;
CREATE TEMP TABLE audit_events ON COMMIT DROP AS SELECT workspace_id,id,false undoable FROM requests;
CREATE TEMP TABLE notification_outbox ON COMMIT DROP AS
 SELECT workspace_id,id,id event_id,now()-interval '40 days' available_at,
   'sent'::text status,false uncertain,false slack_redacted,
   '{"event":"request.opened"}'::jsonb template_args,'request:'||id::text item FROM requests;
ANALYZE requests;
ANALYZE audit_events;
ANALYZE notification_outbox;
    "#).execute(&mut *tx).await.unwrap();
    let plan: Value = sqlx::query_scalar(concat!(
        "EXPLAIN (ANALYZE, BUFFERS, TIMING OFF, FORMAT JSON) ",
        include_str!("../prune.sql")
    ))
    .bind(l.ws)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let root = &plan[0]["Plan"];
    let pages =
        root["Local Hit Blocks"].as_u64().unwrap() + root["Local Read Blocks"].as_u64().unwrap();
    assert!(
        (1..4000).contains(&pages),
        "{pages} pages for 4000 linked cards"
    );
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM notification_outbox")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(remaining, 4000);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn locked_cleanup_does_not_prevent_delivery_on_start() {
    let mut l = setup().await;
    l.ask().await;
    l.sql("UPDATE notification_outbox SET available_at=now()-interval '40 days',status='skipped' WHERE workspace_id=$1").await;
    l.ask().await;
    let mut blocked = l.db.begin().await.unwrap();
    sqlx::query(
        "SELECT id FROM notification_outbox WHERE workspace_id=$1 AND status='skipped' FOR UPDATE",
    )
    .bind(l.ws)
    .fetch_one(&mut *blocked)
    .await
    .unwrap();
    let options = (*l.app.core.pool.connect_options())
        .clone()
        .options([("lock_timeout", "150ms")]);
    let pool = PgPool::connect_with(options).await.unwrap();
    Arc::get_mut(&mut Arc::get_mut(&mut l.app).unwrap().core)
        .unwrap()
        .pool = pool;
    assert!(prune(&l.app, l.ws).await.is_err());
    assert_eq!(start(&l.app).await.unwrap(), Some(l.ws));
    l.drain().await;
    assert_eq!(l.fake.lock().unwrap().posts.len(), 1);
    blocked.rollback().await.unwrap();
    prune(&l.app, l.ws).await.unwrap();
    assert_eq!(l.count("status='skipped'").await, 0);
}

#[tokio::test]
async fn linked_questions_keep_individual_receipts_for_privacy_changes() {
    let l = setup().await;
    let issue = l.issue(l.a.actor).await;
    for _ in 0..3 {
        l.op(l.agent,"request.ask",json!({"id":Id::new_v4(),"issue":issue,"to":l.a.actor,"question":"Sensitive?","options":["Yes"],"deadline":soon()})).await;
    }
    l.sql("UPDATE notification_outbox SET attempts=2 WHERE workspace_id=$1")
        .await;
    l.drain().await;
    assert_eq!(l.count("status='sent'").await, 3);
    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    l.op(
        l.a,
        "issue.update",
        json!({"id":issue,"expected":"1","patch":{"scope":"private"}}),
    )
    .await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(f.edits.len(), 3);
    assert!(
        f.edits
            .iter()
            .all(|edit| !edit.to_string().contains("Sensitive"))
    );
}

#[tokio::test]
async fn unconfirmed_press_returns_503_and_retry_counts_once() {
    let l = setup().await;
    let id = l.ask().await;
    let msg = l.last().await;
    let mut tx = l.db.begin().await.unwrap();
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(l.ws)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(l.press(&msg, "UA", "1").await.0, 503);
    tx.rollback().await.unwrap();
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM connector_deliveries WHERE workspace_id=$1")
            .bind(l.ws)
            .fetch_one(&l.db)
            .await
            .unwrap();
    assert_eq!(stored, 0);
    l.fake.lock().unwrap().fail_member = true;
    let (status, saved) = l.press(&msg, "UA", "1").await;
    assert_eq!(status, 200);
    assert_eq!(saved, json!({"status":"accepted"}));
    let (status, repeated) = l.press(&msg, "UA", "1").await;
    assert_eq!(status, 200);
    assert_eq!(repeated, json!({"status":"duplicate"}));
    l.sql("UPDATE connector_deliveries SET slack_next_attempt=now() WHERE workspace_id=$1")
        .await;
    webhooks::recover_answer(&l.app, l.ws).await.unwrap();
    webhooks::recover_answer(&l.app, l.ws).await.unwrap();
    l.drain().await;
    let answers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM request_messages WHERE workspace_id=$1 AND request_id=$2 AND reply->>'type'='answer'",
    )
    .bind(l.ws)
    .bind(id)
    .fetch_one(&l.db)
    .await
    .unwrap();
    assert_eq!(answers, 1);
    assert_eq!(l.fake.lock().unwrap().edits.len(), 1);
}

#[tokio::test]
async fn archiving_an_issue_leaves_its_questions_answerable_in_slack_and_in_zack() {
    let l = setup().await;
    let issue = l.issue(l.a.actor).await;
    let ask = |id, question| {
        l.op(l.agent,"request.ask",json!({"id":id,"issue":issue,"to":l.a.actor,"question":question,"options":["Yes","No"],"deadline":soon()}))
    };
    ask(Id::new_v4(), "Before?").await;
    let before = l.last().await;
    let in_app = Id::new_v4();
    ask(in_app, "After?").await;
    l.sql("UPDATE issues SET archived_at=now(),rev=rev+1 WHERE workspace_id=$1")
        .await;
    let after = l.last().await;
    assert!(after.to_string().contains("After?"));
    assert!(after.to_string().contains("zack.answer"));
    assert!(!after.to_string().contains("Deploy"));
    assert_eq!(l.press(&before, "UA", "1").await.1["status"], "answered");
    l.answer(in_app).await;
    l.drain().await;
    let f = l.fake.lock().unwrap();
    assert_eq!(f.edits.len(), 2);
    assert!(
        f.edits
            .iter()
            .all(|edit| edit.to_string().contains("Answered by A"))
    );
}

#[tokio::test]
async fn archiving_a_private_issue_does_not_restore_access_to_the_question() {
    let l = setup().await;
    let issue = l.issue(l.a.actor).await;
    l.op(l.a,"request.ask",json!({"id":Id::new_v4(),"issue":issue,"to":l.b.actor,"question":"Sensitive?","options":["Yes"],"deadline":soon()})).await;
    let before = l.last().await;
    l.sql("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1")
        .await;
    l.op(
        l.a,
        "issue.update",
        json!({"id":issue,"expected":"1","patch":{"scope":"private"}}),
    )
    .await;
    l.sql("UPDATE issues SET archived_at=now(),rev=rev+1 WHERE workspace_id=$1")
        .await;
    assert_eq!(l.press(&before, "UB", "1").await.0, 403);
    l.drain().await;
    let f = l.fake.lock().unwrap();
    let edit = f.edits.last().unwrap();
    assert_eq!(edit["ts"], before["ts"]);
    assert!(!edit.to_string().contains("Sensitive"));
    assert!(!edit.to_string().contains("zack.answer"));
}
