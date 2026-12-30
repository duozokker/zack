use super::{Failure::*, *};
use std::sync::{Arc, atomic::Ordering};
use tokio::sync::watch;

pub(crate) fn audience(app: &App) -> Option<Vec<Id>> {
    let mut ids = app
        .config
        .slack_delivery
        .as_deref()?
        .split(',')
        .map(|s| s.trim().parse::<Id>().ok().filter(|id| !id.is_nil()))
        .collect::<Option<Vec<_>>>()?;
    ids.sort_unstable();
    ids.dedup();
    Some(ids)
}

fn invalid_audience(app: &App) -> bool {
    app.config
        .slack_delivery
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        && audience(app).is_none()
}

pub(crate) fn enabled_for(app: &App, person: Id) -> bool {
    audience(app).is_some_and(|ids| ids.contains(&person))
}

// Serialize activation with domain commits and other server starts. During
// downtime an already enabled workspace must retain its live backlog.
async fn activate(app: &App, ws: Id, on: bool) -> Result<(), ErrorCode> {
    let mut tx = app.scoped(ws, Id::nil()).await?;
    let (previous, old): (bool, Vec<Id>) =
        sqlx::query_as("SELECT slack_active,slack_people FROM workspaces WHERE id=$1 FOR UPDATE")
            .bind(ws)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
    let people = audience(app).unwrap_or_default();
    if previous != on || old != people {
        sqlx::query(
            "UPDATE notification_outbox SET status='skipped',reason=$2,lease=NULL,claim_until=NULL
            WHERE workspace_id=$1 AND status IN ('pending','claimed','failed')
             AND ($3 OR NOT recipient=ANY($4) OR NOT recipient=ANY($5))",
        )
        .bind(ws)
        .bind(if previous != on {
            "disabled"
        } else {
            "not_enabled"
        })
        .bind(previous != on)
        .bind(old)
        .bind(&people)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("UPDATE workspaces SET slack_active=$2,slack_people=$3 WHERE id=$1")
            .bind(ws)
            .bind(on)
            .bind(people)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
    }
    if on {
        zack_core::catch_up_redactions(&mut tx, ws).await?;
    }
    tx.commit().await.map_err(db)
}

#[derive(Debug)]
enum WorkerError {
    Storage,
    Installation,
}

impl From<ErrorCode> for WorkerError {
    fn from(code: ErrorCode) -> Self {
        match code {
            Unavailable => Self::Storage,
            _ => Self::Installation,
        }
    }
}

async fn start(app: &App) -> Result<Option<Id>, WorkerError> {
    let on = audience(app).is_some();
    app.slack.open(on);
    if invalid_audience(app) {
        tracing::warn!(
            "Invalid ZACK_SLACK_DELIVERY. Expected comma-separated actor UUIDs. Slack delivery is disabled."
        );
    }
    let Some(ws) = app.home().await? else {
        return if on {
            Err(WorkerError::Installation)
        } else {
            Ok(None)
        };
    };
    activate(app, ws, on).await?;
    cleanup(app, ws).await;
    if !on {
        return Ok(None);
    }
    if let Some(value) = &app.config.slack_bot_token {
        let mut tx = app.scoped(ws, Id::nil()).await?;
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND slack_bot IS NOT NULL
            AND (slack_env_digest=$2 OR (enabled AND slack_env_digest IS NULL)))",
        )
        .bind(ws)
        .bind(sha256(value.as_bytes()).as_slice())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        drop(tx);
        if !known {
            // Provisioning can contact Slack. Preserve its longer cooldown.
            connect(app, ws, None, Secret::new(value.clone())?)
                .await
                .map_err(|_| WorkerError::Installation)?;
        }
    }
    Ok(Some(ws))
}

// Maintenance failures must not put delivery into the restart loop.
async fn cleanup(app: &App, ws: Id) {
    if prune(app, ws).await.is_err() {
        tracing::warn!("Slack outbox cleanup failed, retrying in one hour");
    }
}

// Receipts for undoable causes are evidence for event.undo. Keep those, and
// keep the current card for edits and clicks until the item is resolved.
async fn prune(app: &App, ws: Id) -> Result<(), ErrorCode> {
    let mut tx = app.scoped(ws, Id::nil()).await?;
    sqlx::query(include_str!("prune.sql"))
        .bind(ws)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    // That a message of a channel came, by its ID. Slack sends one again for an hour.
    sqlx::query(
        "DELETE FROM connector_deliveries WHERE workspace_id=$1 AND state='processed'
         AND safe_payload->>'type'='message' AND received_at<now()-interval '7 days'",
    )
    .bind(ws)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)
}

pub(crate) async fn health(app: &App, tx: &mut Tx<'_>, ws: Id) -> Result<Value, ErrorCode> {
    let people = audience(app).unwrap_or_default();
    let (active,age,mismatch):(bool,Option<i64>,bool)=sqlx::query_as(
        "SELECT slack_active AND EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND enabled AND slack_bot IS NOT NULL AND archived_at IS NULL),
         (SELECT floor(extract(epoch FROM now()-min(CASE WHEN status='pending' THEN available_at ELSE claim_until END)))::bigint
          FROM notification_outbox WHERE workspace_id=$1 AND item IS NOT NULL AND
          ((status='pending' AND available_at<=now()) OR (status='claimed' AND claim_until<=now()))),
          slack_active<>(cardinality($2::uuid[])>0) OR slack_people<>$2
          FROM workspaces WHERE id=$1").bind(ws).bind(people).fetch_one(&mut **tx).await.map_err(db)?;
    let live = app.slack.heartbeat.load(Ordering::Acquire) > chrono::Utc::now().timestamp() - 60;
    Ok(json!({"running":active&&live,"oldest_due_seconds":age,
        "invalid_audience":invalid_audience(app),"audience_mismatch":mismatch}))
}

pub(crate) async fn run(app: Arc<App>, mut stop: watch::Receiver<bool>) {
    while !*stop.borrow() {
        let result = tokio::spawn(worker(app.clone(), stop.clone())).await;
        app.slack.heartbeat.store(0, Ordering::Release);
        let delay = match result {
            Ok(Ok(())) => return,
            Ok(Err(WorkerError::Installation)) => 30,
            Ok(Err(WorkerError::Storage)) | Err(_) => 2,
        };
        tracing::warn!(delay, "Slack worker unavailable, restarting");
        tokio::select! {_=stop.changed()=>return,_=tokio::time::sleep(Duration::from_secs(delay))=>{}}
    }
}
async fn worker(app: Arc<App>, mut stop: watch::Receiver<bool>) -> Result<(), WorkerError> {
    let mut hints = app.core.subscribe_hints();
    let Some(ws) = start(&app).await? else {
        // Disabled installations still accumulate skipped rows.
        while !*stop.borrow() {
            tokio::select! {
                _=stop.changed()=>break,
                _=tokio::time::sleep(Duration::from_secs(3600))=>{
                    if let Some(ws)=app.home().await? { cleanup(&app,ws).await; }
                }
            }
        }
        return Ok(());
    };
    let mut last_cleanup = tokio::time::Instant::now();
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        if last_cleanup.elapsed() >= Duration::from_secs(3600) {
            cleanup(&app, ws).await;
            last_cleanup = tokio::time::Instant::now();
        }
        crate::webhooks::recover_answer(&app, ws).await?;
        let sent = tick(&app, ws).await?;
        app.slack
            .heartbeat
            .store(chrono::Utc::now().timestamp(), Ordering::Release);
        if !sent {
            tokio::select! {_=stop.changed()=>return Ok(()),_=hints.recv()=>{},_=tokio::time::sleep(Duration::from_millis(500))=>{}}
        }
    }
}

pub(super) struct Job {
    pub ws: Id,
    pub id: Id,
    pub lease: Id,
    pub connector: Id,
    pub person: Id,
    pub item: String,
    event: String,
    pub attempt: i32,
    expired: bool,
    redaction: bool,
    tap_failed: bool,
    uncertain: bool,
    post_outcome: Option<String>,
    oldest: String,
    dm: Option<String>,
}
async fn claim(app: &App, ws: Id) -> Result<Option<Job>, ErrorCode> {
    let mut tx = app.scoped(ws, Id::nil()).await?;
    // Rank the live queue once. An anti-join can scan every pending row
    // for each candidate while the planner still expects an empty queue.
    let row = sqlx::query(include_str!("claim.sql"))
        .bind(ws)
        .bind(audience(app).unwrap_or_default())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
    let Some(r) = row else { return Ok(None) };
    let job = Job {
        ws,
        id: r.get("id"),
        lease: r.get("lease"),
        connector: r.get("connector_id"),
        person: r.get::<Option<Id>, _>("recipient").unwrap_or_default(),
        item: r.get("item"),
        event: r.get::<Value, _>("template_args")["event"]
            .as_str()
            .unwrap_or_default()
            .into(),
        attempt: r.get("attempts"),
        expired: r.get("expired"),
        tap_failed: r.get::<Value, _>("template_args")["tap_failed"] == true,
        redaction: r.get::<Value, _>("template_args").get("redact").is_some(),
        uncertain: r.get("uncertain"),
        post_outcome: r.get("post_outcome"),
        oldest: r.get("oldest"),
        dm: r.get("dm"),
    };
    tx.commit().await.map_err(db)?;
    Ok(Some(job))
}

fn disposition(failure: Failure, attempt: i32, jitter: u8) -> (&'static str, &'static str, i64) {
    match failure {
        Skip(reason) => ("skipped", reason, 0),
        Quiet(delay) => ("pending", "quiet_hours", delay),
        Retry(reason, after) => {
            let backoff = (1_i64 << attempt.min(10)) + i64::from(jitter % 4);
            ("pending", reason, after.max(backoff.min(900)))
        }
        Permanent(reason) => ("parked", reason, 0),
        Storage => disposition(Retry("unavailable", 0), attempt, jitter),
        Revoked => ("parked", "reconnect", 0),
    }
}
async fn tick(app: &App, ws: Id) -> Result<bool, ErrorCode> {
    let Some(j) = claim(app, ws).await? else {
        return Ok(false);
    };
    #[cfg(test)]
    if app.slack.panic_after_claim.swap(false, Ordering::Relaxed) {
        panic!("simulated worker panic after claiming a row");
    }
    let result = deliver(app, &j).await;
    let failure = result.as_ref().err().copied();
    let (state, why, seconds, ts) = match result {
        Ok(ts) => ("sent", None, 0, Some(ts)),
        Err(f) => {
            let (state, why, seconds) = disposition(f, j.attempt, crate::keys::random::<1>()[0]);
            (state, Some(why), seconds, None)
        }
    };
    let mut tx = app.scoped(ws, Id::nil()).await?;
    if let Some(Retry("rate_limited" | "post_rate_limited", delay)) = failure {
        pause(&mut tx, ws, j.connector, delay).await?;
    }
    // Only an explicit rejection releases a post intent. After a timeout,
    // a dropped response or a lost commit, reconcile before any further POST.
    let finished = sqlx::query("UPDATE notification_outbox SET status=$4,reason=$5,provider_receipt=$6,
        claim_until=NULL,lease=NULL,available_at=now()+make_interval(secs=>$7),
        post_outcome=CASE WHEN $5='post_5xx' THEN $5 ELSE post_outcome END,
        uncertain=uncertain AND NOT $8,attempts=attempts-CASE WHEN $5='quiet_hours' THEN 1 ELSE 0 END
        WHERE workspace_id=$1 AND id=$2 AND lease=$3 AND status='claimed'")
      .bind(ws).bind(j.id).bind(j.lease).bind(state).bind(why).bind(&ts)
      .bind(seconds as f64).bind(state=="sent" || why==Some("post_rate_limited"))
      .execute(&mut *tx).await.map_err(db)?;
    if finished.rows_affected() == 1 && j.event != "edit" && ts.is_some() {
        pictures::follow(&mut tx, &j).await?;
    }
    if finished.rows_affected() == 1 && j.redaction && ts.is_some() {
        sqlx::query(
            "UPDATE notification_outbox src SET slack_redacted=true FROM notification_outbox edit
          WHERE edit.workspace_id=$1 AND edit.id=$2 AND src.workspace_id=edit.workspace_id
            AND src.id=(edit.template_args->>'redact')::uuid",
        )
        .bind(ws)
        .bind(j.id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    Ok(true)
}

pub(super) async fn pause(
    tx: &mut Tx<'_>,
    ws: Id,
    connector: Id,
    seconds: i64,
) -> Result<(), ErrorCode> {
    sqlx::query("UPDATE connectors SET slack_retry_at=greatest(slack_retry_at,now()+make_interval(secs=>$3))
        WHERE workspace_id=$1 AND id=$2").bind(ws).bind(connector).bind(seconds as f64)
        .execute(&mut **tx).await.map_err(db)?;
    Ok(())
}

async fn deliver(app: &App, j: &Job) -> Result<String, Failure> {
    if j.person.is_nil() {
        return Err(Permanent("invalid_recipient"));
    }
    if audience(app).is_none() || (!j.redaction && !j.uncertain && !enabled_for(app, j.person)) {
        return Err(Skip("not_enabled"));
    }
    if j.expired && !j.uncertain {
        return Err(Skip("expired"));
    }
    let mut tx = app.scoped(j.ws, j.person).await?;
    let row = sqlx::query(
        "SELECT * FROM connectors WHERE workspace_id=$1 AND id=$2 AND enabled
        AND slack_bot IS NOT NULL AND archived_at IS NULL",
    )
    .bind(j.ws)
    .bind(j.connector)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Skip("disconnected"))?;
    drop(tx);
    let bot = token(app.core.root.as_ref().ok_or(Storage)?, &row)?;
    let result = if j.redaction {
        redact(app, j, row.get("rev"), &bot).await
    } else {
        send(app, j, &row, &bot).await
    };
    if matches!(result, Err(Revoked)) {
        disconnect(app, j.ws, j.connector, row.get("rev"), "reconnect", None).await?;
    }
    result
}

async fn reserve(
    tx: &mut Tx<'_>,
    j: &Job,
    rev: i64,
    channel: &str,
    post: bool,
) -> Result<(), Failure> {
    let count=sqlx::query("UPDATE notification_outbox o SET dm=$4,uncertain=$5,reason=NULL,
        post_outcome=NULL,post_started_at=clock_timestamp()
        FROM connectors c,workspaces w WHERE o.workspace_id=$1 AND o.id=$2 AND o.lease=$3 AND o.status='claimed'
        AND o.claim_until>now()+interval '10 seconds' AND w.id=$1 AND w.slack_active
        AND (o.template_args ? 'redact' OR o.recipient=ANY(w.slack_people))
        AND c.workspace_id=w.id AND c.id=o.connector_id AND c.enabled AND c.rev=$6 AND c.archived_at IS NULL AND (c.slack_retry_at IS NULL OR c.slack_retry_at<=now())")
      .bind(j.ws).bind(j.id).bind(j.lease).bind(channel).bind(post).bind(rev)
      .execute(&mut **tx).await?.rows_affected();
    if count != 1 {
        return Err(Retry("lease_changed", 0));
    }

    Ok(())
}

// A dropped SQLx transaction only queues its rollback. Even a skipped delivery
// must release the workspace before the next claim uses SKIP LOCKED.
async fn prepare<T>(
    mut tx: Tx<'_>,
    ws: Id,
    build: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    super::lock(&mut tx, ws).await?;
    let result = build(&mut tx).await;
    if result.is_ok() {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    result
}

// The source row identifies the original DM even after a remap. A static
// replacement discloses nothing and cannot post a new message.
async fn redact(app: &App, j: &Job, rev: i64, bot: &Secret) -> Result<String, Failure> {
    let mut tx = app.scoped(j.ws, j.person).await?;
    let source = sqlx::query(
        "SELECT src.dm,src.provider_receipt,src.id,old.slack_bot,
          (extract(epoch from coalesce(src.post_started_at,src.created_at))-300)::text AS oldest FROM notification_outbox o JOIN notification_outbox src
          ON src.workspace_id=o.workspace_id AND src.id=(o.template_args->>'redact')::uuid
          AND src.recipient=o.recipient AND src.item=o.item
          JOIN connectors old ON old.workspace_id=o.workspace_id AND old.id=src.connector_id
          JOIN connectors current_bot ON current_bot.workspace_id=o.workspace_id AND current_bot.id=o.connector_id
           AND current_bot.slack_bot=old.slack_bot AND current_bot.external_account_id=old.external_account_id
          WHERE o.workspace_id=$1 AND o.id=$2 AND (src.status='sent' OR src.uncertain) AND src.dm IS NOT NULL",
    )
    .bind(j.ws)
    .bind(j.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Skip("no_message"))?;
    let dm = source.get::<&str, _>("dm");
    drop(tx);
    let ts = match source.get::<Option<String>, _>("provider_receipt") {
        Some(ts) => ts,
        None => history_receipt(
            app,
            bot,
            source.get("slack_bot"),
            dm,
            source.get("oldest"),
            source.get("id"),
        )
        .await?
        .ok_or(Skip("no_message"))?,
    };
    let tx = app.scoped(j.ws, j.person).await?;
    let mut message = prepare(tx, j.ws, async |tx| {
        let message = if open_decision(tx, j).await? {
            let id = j.item.trim_start_matches("request:");
            card(
                app,
                j,
                "A private question needs your answer.",
                &format!("approve/{id}"),
                "Zack question",
                vec![],
            )
        } else {
            json!({"text":"This item is now private.","blocks":[]})
        };
        reserve(tx, j, rev, dm, false).await?;
        Ok(message)
    })
    .await?;
    message["channel"] = json!(dm);
    message["ts"] = json!(ts);
    app.slack.call(bot, "chat.update", message).await?;
    // Words can be replaced, a file has to go.
    if j.item.starts_with("issue:") {
        pictures::clear(app, j, bot, true).await?;
    }
    Ok(ts)
}

async fn open_decision(tx: &mut Tx<'_>, j: &Job) -> Result<bool, Failure> {
    let Some(id) = j
        .item
        .strip_prefix("request:")
        .and_then(|s| s.parse::<Id>().ok())
    else {
        return Ok(false);
    };
    let visible: Option<bool> = sqlx::query_scalar(&format!(
        "SELECT {} FROM requests r LEFT JOIN actors c ON c.workspace_id=r.workspace_id AND c.id=r.claimed_by
      WHERE r.workspace_id=$1 AND r.id=$2 AND r.archived_at IS NULL
        AND ((r.kind='ask' AND r.state='fallback' AND r.target_id=$3)
        OR ((r.deadline IS NULL OR r.deadline>now()) AND (
          (r.kind IN ('ask','key') AND r.state='pending' AND r.target_id=$3)
          OR (r.kind='handoff' AND r.state='pending_release' AND coalesce(c.owner_id,c.id)=$3))))",
        zack_core::slack_request_visible_sql(Some("$3")),
    ))
    .bind(j.ws)
    .bind(id)
    .bind(j.person)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(visible.unwrap_or(false))
}

fn person_sql() -> String {
    format!(
        "SELECT a.*,local_time::time AS t,
          ceil(extract(epoch FROM (((local_time::date+slack_end+
           CASE WHEN local_time::time>=slack_end THEN interval '1 day' ELSE interval '0' END)
           AT TIME ZONE slack_zone)-$3::timestamptz)))::bigint AS delay
         FROM actors a CROSS JOIN LATERAL (SELECT $3::timestamptz AT TIME ZONE a.slack_zone AS local_time) l
         WHERE a.workspace_id=$1 AND a.id=$2 AND a.kind='human' AND {}
          AND NOT EXISTS(SELECT FROM actors b WHERE b.workspace_id=a.workspace_id AND b.kind='human' AND b.enabled AND b.archived_at IS NULL
            AND b.id<>a.id AND lower(b.verified_email)=lower(a.verified_email))",
        zack_core::auth::welcome_sql("a")
    )
}

fn quiet_delay(row: &PgRow) -> Option<i64> {
    let (start, end, now): (chrono::NaiveTime, chrono::NaiveTime, chrono::NaiveTime) =
        (row.get("slack_start"), row.get("slack_end"), row.get("t"));
    if if start <= end {
        now >= start && now < end
    } else {
        now >= start || now < end
    } {
        Some(row.get::<i64, _>("delay").max(60))
    } else {
        None
    }
}

async fn recipient(
    app: &App,
    j: &Job,
    bot: &Secret,
    team: &str,
) -> Result<(String, String), Failure> {
    let mut tx = app.scoped(j.ws, j.person).await?;
    let row = sqlx::query(&person_sql())
        .bind(j.ws)
        .bind(j.person)
        .bind(chrono::Utc::now())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Permanent("user_unavailable"))?;
    drop(tx);
    if j.event != "edit" && row.get::<bool, _>("slack_muted") {
        return Err(Skip("muted"));
    }
    if j.event != "edit"
        && let Some(delay) = quiet_delay(&row)
    {
        return Err(Quiet(delay));
    }
    let email = row
        .get::<Option<String>, _>("verified_email")
        .ok_or(Permanent("unverified"))?;
    let uid = if let Some(uid) = row.get::<Option<String>, _>("slack_user_id") {
        uid
    } else {
        let (users, emails) = directory(app, bot, team).await?;
        let mut matches = users
            .into_iter()
            .zip(emails)
            .filter(|(_, e)| e.eq_ignore_ascii_case(&email));
        let (uid, _) = matches.next().ok_or(Permanent("unmatched"))?;
        if matches.next().is_some() {
            return Err(Permanent("unmatched"));
        }
        let mut tx = app.scoped(j.ws, j.person).await?;
        let matched=sqlx::query("UPDATE actors SET slack_user_id=$3 WHERE workspace_id=$1 AND id=$2 AND verified_email=$4
           AND (slack_user_id IS NULL OR slack_user_id=$3)
           AND EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND id=$5 AND enabled AND external_account_id=$6)")
           .bind(j.ws).bind(j.person).bind(&uid).bind(&email).bind(j.connector).bind(team).execute(&mut *tx).await?;
        if matched.rows_affected() != 1 {
            return Err(Retry("membership_changed", 0));
        }
        tx.commit().await?;
        uid
    };
    Ok((uid, email))
}

async fn verified_recipient(
    app: &App,
    j: &Job,
    bot: &Secret,
    team: &str,
) -> Result<(String, String, Option<String>), Failure> {
    for _ in 0..2 {
        let (uid, email) = recipient(app, j, bot, team).await?;
        let user = app
            .slack
            .call(bot, "users.info", json!({"user":uid,"include_locale":true}))
            .await?;
        let (_, mail) = member(&user["user"], team)
            .filter(|(id, _)| *id == uid)
            .ok_or(Permanent("user_unavailable"))?;
        if mail.eq_ignore_ascii_case(&email) {
            let locale = user["user"]["locale"].as_str().map(str::to_owned);
            return Ok((uid, email, locale));
        }
        // A directory refresh or reconnect can race the lookup. Only discard
        // the binding we actually checked, then match the verified email once.
        let mut tx = app.scoped(j.ws, j.person).await?;
        sqlx::query("UPDATE actors SET slack_user_id=NULL WHERE workspace_id=$1 AND id=$2 AND slack_user_id=$3 AND verified_email=$4
            AND EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND id=$5 AND enabled AND external_account_id=$6)")
            .bind(j.ws).bind(j.person).bind(uid).bind(email).bind(j.connector).bind(team).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    Err(Permanent("unmatched"))
}

// A receipt is evidence for later privacy edits, even when the recipient
// can no longer be contacted. Read only the original DM under the same bot.
async fn history_receipt(
    app: &App,
    bot: &Secret,
    bot_id: &str,
    channel: &str,
    oldest: &str,
    id: Id,
) -> Result<Option<String>, Failure> {
    let mut cursor = String::new();
    let limit = tokio::time::Instant::now() + Duration::from_secs(40);
    loop {
        if tokio::time::Instant::now() > limit {
            return Err(Retry("history_timeout", 0));
        }
        let history = app
            .slack
            .call(
                bot,
                "conversations.history",
                json!({"channel":channel,"limit":100,"oldest":oldest,"cursor":cursor}),
            )
            .await?;
        let messages = history["messages"]
            .as_array()
            .ok_or(Permanent("unknown_delivery"))?;
        let marker = id.to_string();
        if let Some(ts) = messages
            .iter()
            .find(|m| m["bot_id"] == bot_id && m["blocks"][0]["block_id"] == marker)
            .and_then(|m| m["ts"].as_str())
        {
            return Ok(Some(ts.into()));
        }
        let next = history["response_metadata"]["next_cursor"]
            .as_str()
            .filter(|s| !s.is_empty());
        if history["has_more"] == false && next.is_none() {
            return Ok(None);
        }
        cursor = next
            .filter(|s| *s != cursor)
            .ok_or(Permanent("unknown_delivery"))?
            .into();
    }
}

async fn send(app: &App, j: &Job, installation: &PgRow, bot: &Secret) -> Result<String, Failure> {
    if j.uncertain {
        let dm = j.dm.as_deref().ok_or(Permanent("unknown_delivery"))?;
        let history =
            history_receipt(app, bot, installation.get("slack_bot"), dm, &j.oldest, j.id).await;
        let complete = match history {
            Ok(Some(ts)) => return Ok(ts),
            Ok(None) => true,
            Err(Permanent("unknown_delivery")) => false,
            Err(failure) => return Err(failure),
        };
        // Incomplete history never authorizes a new post. Keep checking
        // until the decision closes or the original outcome is known.
        if !complete || j.post_outcome.as_deref() != Some("post_5xx") {
            let mut tx = app.scoped(j.ws, j.person).await?;
            let open = j.event == "request.opened" && open_decision(&mut tx, j).await?;
            if !open {
                return Err(Permanent("unknown_delivery"));
            }
            if !complete {
                return Err(Retry("unknown_delivery", 0));
            }
        }
        if !enabled_for(app, j.person) {
            return Err(Retry("pilot_changed", 0));
        }
    }
    if !enabled_for(app, j.person) {
        return Err(Skip("not_enabled"));
    }
    let team = installation.get::<&str, _>("external_account_id");
    let (uid, email, locale) = verified_recipient(app, j, bot, team).await?;
    let opened = app
        .slack
        .call(bot, "conversations.open", json!({"users":uid}))
        .await?;
    let channel = opened["channel"]["id"]
        .as_str()
        .filter(|s| s.starts_with('D'))
        .ok_or(Permanent("invalid_dm"))?;
    if j.uncertain && j.dm.as_deref() != Some(channel) {
        return Err(Permanent("dm_changed"));
    }
    // Resolve a possible prior post before suppressing an obsolete retry.
    if j.expired {
        return Err(Skip("expired"));
    }
    if recipient(app, j, bot, team).await? != (uid, email) {
        return Err(Skip("membership_changed"));
    }
    if j.event == "edit" {
        pictures::ready(app, j, bot).await?;
    }
    // Serialize the visibility read and the receipt update with a competing
    // privacy transition. Release the workspace before contacting Slack.
    let tx = app.scoped(j.ws, j.person).await?;
    let (mut message, previous, shown) = prepare(tx, j.ws, async |tx| {
        let previous: Option<String> = if j.event == "edit" {
            Some(sqlx::query_scalar("SELECT provider_receipt FROM notification_outbox
                WHERE workspace_id=$1 AND connector_id=$2 AND item=$3 AND recipient=$4 AND dm=$5 AND status='sent'
                AND template_args->>'event'<>'edit' AND provider_receipt IS NOT NULL
                ORDER BY commit_seq DESC LIMIT 1")
                .bind(j.ws).bind(j.connector).bind(&j.item).bind(j.person).bind(channel)
                .fetch_optional(&mut **tx).await?.ok_or(Skip("no_message"))?)
        } else {
            let newer:bool=sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM notification_outbox o JOIN notification_outbox n
                 ON n.workspace_id=o.workspace_id AND n.connector_id=o.connector_id AND n.recipient=o.recipient
                   AND n.item=o.item AND n.template_args->>'event'=o.template_args->>'event'
                   AND n.commit_seq>o.commit_seq AND n.status IN ('pending','claimed')
                 WHERE o.workspace_id=$1 AND o.id=$2)")
                .bind(j.ws).bind(j.id).fetch_one(&mut **tx).await?;
            if newer {
                return Err(Skip("superseded"));
            }
            None
        };
        let message = crate::lang::follow(
            locale.as_deref(),
            render(app, tx, j, previous.is_some()),
        )
        .await?;
        let shown = match previous.is_some() {
            true => pictures::shown(tx, j).await?,
            false => vec![],
        };
        if let Some(ts) = &previous {
            // An ordinary update can expose a previously redacted title. Record
            // this before the network call so a crash cannot hide the receipt.
            sqlx::query(
                "UPDATE notification_outbox SET slack_redacted=false
                WHERE workspace_id=$1 AND connector_id=$2 AND item=$3 AND recipient=$4
                  AND dm=$5 AND provider_receipt=$6 AND slack_redacted",
            )
            .bind(j.ws)
            .bind(j.connector)
            .bind(&j.item)
            .bind(j.person)
            .bind(channel)
            .bind(ts)
            .execute(&mut **tx)
            .await?;
        }
        reserve(
            tx,
            j,
            installation.get("rev"),
            channel,
            previous.is_none(),
        )
        .await?;
        Ok((message, previous, shown))
    })
    .await?;
    message["channel"] = json!(channel);
    if let Some(ts) = previous {
        message["ts"] = json!(ts);
        pictures::update(app, j, bot, message, &shown).await?;
        if let Err(failure) = pictures::clear(app, j, bot, false).await {
            // The message is right. What it no longer shows goes with the next change.
            tracing::warn!(?failure, "a copy in Slack could not be deleted yet");
        }
        return Ok(ts);
    }
    message["client_msg_id"] = json!(j.id);
    let reply = match app.slack.call(bot, "chat.postMessage", message).await {
        // A 5xx on history lookup says nothing about the original post.
        Err(Retry("rate_limited", delay)) => {
            return Err(Retry("post_rate_limited", delay));
        }
        Err(Retry("provider_error", delay)) => {
            return Err(Retry("post_5xx", delay));
        }
        other => other?,
    };
    reply["ts"]
        .as_str()
        .map(str::to_owned)
        .ok_or(Retry("malformed_response", 0))
}

fn answer_value(app: &App, outbox: Id, rev: i64, body: &Value, index: usize) -> String {
    let digest = sha256(body.to_string().as_bytes());
    app.keys.sign_token(
        "answer.",
        &[
            outbox.as_bytes().as_slice(),
            &rev.to_be_bytes(),
            &digest,
            &(index as u32).to_be_bytes(),
        ]
        .concat(),
    )
}
pub(crate) fn verify_answer(
    app: &App,
    value: &str,
) -> Result<(Id, i64, [u8; 32], usize), ErrorCode> {
    let bytes = app
        .keys
        .open_token::<60>("answer.", value)
        .ok_or(Forbidden)?;
    Ok((
        Id::from_slice(&bytes[..16]).map_err(|_| Forbidden)?,
        i64::from_be_bytes(bytes[16..24].try_into().unwrap()),
        bytes[24..56].try_into().unwrap(),
        u32::from_be_bytes(bytes[56..].try_into().unwrap()) as usize,
    ))
}

async fn render(app: &App, tx: &mut Tx<'_>, j: &Job, existing: bool) -> Result<Value, Failure> {
    let (kind, id) = j.item.split_once(':').ok_or(Skip("invalid_item"))?;
    let id: Id = id.parse().map_err(|_| Skip("invalid_item"))?;
    let mut buttons = vec![];
    let (text, path, fallback) = if kind == "issue" {
        let r=sqlx::query("SELECT zack_issue_key(issues) AS key,title,assignee_id,status,scope FROM issues WHERE workspace_id=$1 AND id=$2 AND archived_at IS NULL")
          .bind(j.ws).bind(id).fetch_optional(&mut **tx).await?.ok_or(Skip("removed"))?;
        let assigned = r.get::<Option<Id>, _>("assignee_id") == Some(j.person);
        let status = r.get::<&str, _>("status");
        if r.get::<&str, _>("scope") != "workspace" {
            if !existing {
                return Err(Skip("private"));
            }
            return Ok(
                json!({"text":"Private issue","blocks":[{"type":"section","text":{"type":"plain_text","text":"This issue is now private."}}]}),
            );
        }
        if !existing
            && ((j.event == "issue.assigned"
                && (!assigned || matches!(status, "done" | "canceled")))
                || (j.event == "issue.done" && status != "done"))
        {
            return Err(Skip("superseded"));
        }
        // Whoever made it in Slack reads on in the same message how it goes.
        let made = !assigned
            && (j.event == "issue.made"
                || sqlx::query_scalar(
                    "SELECT EXISTS(SELECT FROM notification_outbox WHERE workspace_id=$1 AND item=$2 AND recipient=$3
                       AND template_args->>'event'='issue.made')",
                )
                .bind(j.ws)
                .bind(&j.item)
                .bind(j.person)
                .fetch_one(&mut **tx)
                .await?);
        let label = match status {
            "done" => "Completed",
            "canceled" => "Canceled",
            "in_progress" if made => "At work",
            "in_review" if made => "Handed in",
            _ if made => "Made",
            "in_progress" if assigned => "In progress",
            "in_review" if assigned => "In review",
            "backlog" if assigned => "Backlog",
            _ if assigned => "Assigned to you",
            _ => "Assignment changed",
        };
        (
            format!(
                "{label} · {} · {}",
                r.get::<&str, _>("key"),
                r.get::<&str, _>("title")
            ),
            format!("issues/{id}"),
            if status == "done" {
                "Zack work completed"
            } else if made {
                "Zack issue"
            } else {
                "Zack assignment"
            },
        )
    } else {
        let r = sqlx::query(&format!(
            "SELECT r.*,coalesce(r.deadline>clock_timestamp(),true) AS timely,
            coalesce(claimant.owner_id,claimant.id) AS releaser,
            recipient.name, asker.name AS asker, zack_issue_key(i) AS issue_number, i.id AS open_issue, {public} AS public, {visible} AS visible
            FROM requests r LEFT JOIN actors claimant ON claimant.workspace_id=r.workspace_id AND claimant.id=r.claimed_by
            JOIN actors recipient ON recipient.workspace_id=r.workspace_id AND recipient.id=$3
            JOIN actors asker ON asker.workspace_id=r.workspace_id AND asker.id=r.requester_id
            LEFT JOIN issues i ON i.workspace_id=r.workspace_id AND i.id=r.issue_id AND i.archived_at IS NULL
            WHERE r.workspace_id=$1 AND r.id=$2 AND r.archived_at IS NULL",
            public = zack_core::slack_request_visible_sql(None),
            visible = zack_core::slack_request_visible_sql(Some("$3")),
        ))
        .bind(j.ws)
        .bind(id)
        .bind(j.person)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Skip("removed"))?;
        if !r.get::<bool, _>("visible") {
            if !existing {
                return Err(Skip("private"));
            }
            return Ok(json!({"text":"This item is now private.","blocks":[]}));
        }
        let category = r.get::<&str, _>("kind");
        let target = if category == "handoff" {
            r.get::<Option<Id>, _>("releaser") == Some(j.person)
        } else {
            r.get::<Option<Id>, _>("target_id") == Some(j.person)
        };
        let state = r.get::<&str, _>("state");
        let body = r.get::<Value, _>("body");
        let mention = body["mention"].is_string();
        let fallback = match category {
            "ask" if mention => "Zack mention",
            "ask" => "Zack question",
            "handoff" => "Zack handoff",
            "key" => "Zack key request",
            _ => return Err(Skip("unsupported")),
        };
        let choice = r.get::<Option<Value>, _>("outcome").and_then(|v| {
            body["options"]
                .as_array()?
                .iter()
                .find(|o| **o == v["text"])?
                .as_str()
                .map(str::to_owned)
        });
        let mut text = if target
            && category == "ask"
            && (state == "fallback" || (state == "pending" && r.get::<bool, _>("timely")))
        {
            if r.get::<bool, _>("public") {
                let options = body["options"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                // Drawn as on every card, and nobody agrees here to what cannot be seen either.
                let labels: Option<Vec<_>> = options
                    .iter()
                    .map(|o| o.as_str().map(crate::spelled))
                    .collect();
                if body["notice"] != true
                    && !crate::hides(&body)
                    // Words open nothing, and the yes needs the page.
                    && !zack_core::requests::gives(&body)
                    && app.config.slack_signing_secret.is_some()
                {
                    if let Some(labels) = labels
                        // The window takes several answers, a button only one.
                        && body["several"] != true
                        && labels.len() <= 23
                        && labels.iter().all(|s| s.chars().count() <= 75)
                    {
                        for (i, label) in labels.iter().enumerate() {
                            buttons.push(json!({"type":"button","text":{"type":"plain_text","text":label},
                                "action_id":format!("zack.answer.{i}"),"value":answer_value(app,j.id,r.get("rev"),&body,i)}));
                        }
                    }
                    let write = match super::picks(&body) {
                        Some(_) => "Pick answers",
                        None => "Write an answer",
                    };
                    buttons.push(json!({"type":"button","text":{"type":"plain_text","text":write},
                        "action_id":"zack.write","value":answer_value(app,j.id,r.get("rev"),&body,WRITE)}));
                }
                let question = body["question"].as_str().ok_or(Skip("invalid_question"))?;
                match r
                    .get::<Option<String>, _>("issue_number")
                    .filter(|_| mention)
                {
                    Some(number) => format!(
                        "{} mentioned you on {number}:\n{question}",
                        r.get::<&str, _>("asker")
                    ),
                    None => {
                        let asks = t!("asks.asks", name = r.get::<&str, _>("asker"));
                        match body["detail"].as_str() {
                            Some(detail) => format!("{asks}\n{question}\n\n{detail}"),
                            None => format!("{asks}\n{question}"),
                        }
                    }
                }
            } else if mention {
                "A comment on a private issue mentions you.".into()
            } else {
                "A private question needs your answer.".into()
            }
        } else if existing
            && target
            && category == "ask"
            && state == "answered"
            && r.get::<bool, _>("public")
        {
            let name = r.get::<&str, _>("name");
            match choice {
                Some(answer) => format!("Answered by {name} · {answer}"),
                None => format!("Answered by {name}"),
            }
        } else if target
            && r.get::<bool, _>("timely")
            && matches!(
                (category, state),
                ("handoff", "pending_release") | ("key", "pending")
            )
        {
            format!("{fallback} needs your decision.")
        } else if r.get::<Id, _>("requester_id") == j.person
            && matches!(state, "answered" | "delivered")
        {
            let (summary, field) = if state == "delivered" {
                ("Work you handed off is complete.", "need")
            } else {
                ("Your question was answered.", "question")
            };
            match body[field].as_str().filter(|_| r.get::<bool, _>("public")) {
                Some(context) => match choice {
                    Some(answer) => format!("{summary} {context} · {answer}"),
                    None => format!("{summary} {context}"),
                },
                None => summary.to_owned(),
            }
        } else if existing {
            format!("{fallback} updated.")
        } else {
            return Err(Skip("superseded"));
        };
        if target && category == "ask" && state == "fallback" {
            // Without the words of the fallback, as for every other detail here.
            text.push_str(" The deadline has passed. If the agent already went on, an answer now does not reach it by itself.");
        }
        if j.tap_failed && target && state != "answered" && r.get::<bool, _>("public") {
            text = if state == "fallback" || (state == "pending" && r.get::<bool, _>("timely")) {
                format!("Your answer did not arrive. Please try again.\n{text}")
            } else {
                "Your answer did not arrive. This question has closed.".into()
            };
        }
        // The approval page belongs to the target, not the requester.
        let path = if target {
            format!("approve/{id}")
        } else {
            r.get::<Option<Id>, _>("open_issue")
                .filter(|_| r.get::<bool, _>("public"))
                .map(|issue| format!("issues/{issue}"))
                .unwrap_or_default()
        };
        (text, path, fallback)
    };
    Ok(card(app, j, &text, &path, fallback, buttons))
}

fn card(
    app: &App,
    j: &Job,
    text: &str,
    path: &str,
    fallback: &str,
    mut buttons: Vec<Value>,
) -> Value {
    buttons.push(
        json!({"type":"button","text":{"type":"plain_text","text":"Open in Zack"},
        "action_id":"zack.open","url":format!("{}/{path}",app.core.public_origin)}),
    );
    let mut blocks = vec![];
    let text = crate::spelled(text);
    let mut chars = text.chars();
    loop {
        let part: String = chars.by_ref().take(2900).collect();
        if part.is_empty() {
            break;
        }
        blocks.push(json!({"type":"section","text":{"type":"plain_text","text":part}}));
    }
    blocks[0]["block_id"] = json!(j.id);
    blocks.push(json!({"type":"actions","elements":buttons}));
    json!({"text":fallback,"blocks":blocks,"unfurl_links":false,"unfurl_media":false})
}

#[cfg(test)]
#[tear_pbt::test]
fn retry_budget_and_terminal_states() {
    use tear_pbt::prelude::*;
    property(
        gens::vec(
            gens::tuple((gens::u8_range(0..=4), gens::u8_range(0..=90))),
            1..=24,
        ),
        |_, trace| {
            let mut attempt = 0;
            for (event, delay) in trace {
                attempt += 1;
                let failure = match event {
                    0 | 1 => Retry("busy", delay.into()),
                    2 => Quiet(60),
                    3 => Skip("muted"),
                    _ => Permanent("removed"),
                };
                let (state, _, wait) = disposition(failure, attempt, delay);
                match failure {
                    Retry(_, minimum) => {
                        assert_eq!(state, "pending");
                        assert!(
                            wait >= minimum && wait >= (1_i64 << attempt).min(900) && wait <= 900,
                            "retry after and backoff"
                        );
                    }
                    Quiet(seconds) => {
                        assert_eq!((state, wait), ("pending", seconds));
                        attempt -= 1;
                    }
                    Skip(_) => {
                        assert_eq!(state, "skipped");
                        break;
                    }
                    _ => {
                        assert_eq!(state, "parked");
                        break;
                    }
                }
            }
        },
    )
    .runs(500)
    .check();
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
