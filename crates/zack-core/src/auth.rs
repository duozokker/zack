//! Principals, presence and the idempotency check in front of every mutation.

use crate::access::{
    Cursor, Get, Viewer, concealed, db, json, object, page_size, redact, total, unjson, visible,
};
use crate::requests::effective;
use crate::sync::{Audience, Frame};
use crate::{Call, Output, Tx, issue_visible};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use sqlx::Row;
use std::sync::OnceLock;
use zack_proto::{ErrorCode::*, *};
use zeroize::Zeroizing;

/// Presence older than this is shown as idle without a listener.
pub(crate) const STALE_SECONDS: i64 = 90;
/// App sessions end after 30 days without use.
const APP_SESSION_IDLE_DAYS: i64 = 30;

/// Whether the person or agent `actor` may still come in, as part of a statement. `actor` is the
/// alias of a row of `actors`. Sign-in, Slack and notifications all ask here.
pub fn welcome_sql(actor: &str) -> String {
    format!(
        "({actor}.enabled AND {actor}.archived_at IS NULL AND NOT EXISTS(SELECT FROM actors boss
             WHERE boss.workspace_id={actor}.workspace_id AND boss.id={actor}.owner_id
               AND NOT (boss.enabled AND boss.archived_at IS NULL))
           AND NOT EXISTS(SELECT FROM removed_logins gone
             WHERE gone.workspace_id={actor}.workspace_id AND (lower(gone.email)=lower({actor}.verified_email)
               OR lower(gone.email)=(SELECT lower(boss.verified_email) FROM actors boss
                 WHERE boss.workspace_id={actor}.workspace_id AND boss.id={actor}.owner_id))))"
    )
}
/// Whether somebody is still signed in with `connection`, the alias of a row of `connections`:
/// they may come in, nobody ended the connection, and its session or token is not over.
pub fn signed_in_sql(connection: &str) -> String {
    let welcome = welcome_sql("holder");
    let live = live_token_sql("token");
    format!(
        "({connection}.revoked_at IS NULL AND {connection}.archived_at IS NULL
           AND EXISTS(SELECT FROM actors holder WHERE holder.workspace_id={connection}.workspace_id
             AND holder.id={connection}.actor_id AND {welcome})
           AND (EXISTS(SELECT FROM token_families running WHERE running.workspace_id={connection}.workspace_id
               AND running.connection_id={connection}.id AND running.revoked_at IS NULL
               AND running.expires_at>clock_timestamp())
             OR EXISTS(SELECT FROM api_tokens token WHERE token.workspace_id={connection}.workspace_id
               AND token.id={connection}.id AND {live})))"
    )
}
/// Whether the row `token` of `api_tokens` still counts. App sessions end when nobody uses them.
pub fn live_token_sql(token: &str) -> String {
    format!(
        "({token}.revoked_at IS NULL AND NOT ({token}.app_session
           AND coalesce({token}.last_used_at,{token}.created_at)<now()-interval '{APP_SESSION_IDLE_DAYS} days'))"
    )
}

/// Everybody sees who is present. What they work on is named only to those who may read it.
pub(crate) async fn sessions(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: Option<&[Id]>,
    actors: Option<&[Id]>,
) -> Result<Vec<AgentSession>, ErrorCode> {
    sqlx::query(concat!(
        "SELECT s.*,c.actor_id,i.id AS shown_issue,s.last_seen>clock_timestamp()-make_interval(secs=>$7) AS live
         FROM agent_sessions s JOIN connections c ON c.workspace_id=s.workspace_id AND c.id=s.connection_id
         LEFT JOIN issues i ON i.workspace_id=s.workspace_id AND i.id=s.issue_id AND i.archived_at IS NULL AND ",
        issue_visible!(),
        " WHERE s.workspace_id=$1 AND s.archived_at IS NULL AND c.revoked_at IS NULL
           AND ($5::uuid[] IS NULL OR s.id=ANY($5)) AND ($6::uuid[] IS NULL OR c.actor_id=ANY($6))
         ORDER BY s.last_seen DESC,s.id"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .bind(actors)
    .bind(STALE_SECONDS as f64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(|row| {
        let live: bool = row.get("live");
        Ok(AgentSession {
            id: row.get("id"),
            rev: row.rev_of("rev")?,
            connection: row.get("connection_id"),
            actor: row.get("actor_id"),
            state: if live {
                row.code("state")?
            } else {
                Presence::Idle
            },
            issue: row.get("shown_issue"),
            listener: live && row.get::<bool, _>("listener"),
            last_seen: row.get("last_seen"),
            acked: Seq::new(row.get("acked_seq"))?,
            receipts: vec![],
            since: None,
            undecided: vec![],
            t3: None,
        })
    })
    .collect()
}

pub(crate) async fn actors(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<ActorDetail>, ErrorCode> {
    let workspace = viewer.workspace;
    let rows = sqlx::query(
        "SELECT * FROM actors WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL ORDER BY id",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let targets = sqlx::query(
        "SELECT id,actor_id,device_label,signed_out,CASE WHEN limited_until>now() THEN limited_until END AS limited FROM connections WHERE workspace_id=$1 AND actor_id=ANY($2)
           AND revoked_at IS NULL AND archived_at IS NULL ORDER BY created_at,id",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let keys = sqlx::query(
        "SELECT * FROM actor_public_keys WHERE workspace_id=$1 AND actor_id=ANY($2) AND archived_at IS NULL ORDER BY id",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let live = sessions(tx, viewer, None, Some(ids)).await?;
    rows.iter()
        .map(|row| {
            let id: Id = row.get("id");
            let enabled: bool = row.get("enabled");
            Ok(ActorDetail {
                id,
                rev: row.rev_of("rev")?,
                name: row.get("name"),
                handle: row.get("handle"),
                kind: row.code("kind")?,
                owner: row.get("owner_id"),
                capabilities: row.get("capabilities"),
                enabled,
                admin: matches!(row.get("role"), "owner" | "admin")
                    .then_some(true)
                    .filter(|_| row.get::<&str, _>("kind") == "human"),
                client: serde_json::from_value(
                    row.get::<serde_json::Value, _>("policy")["client"].clone(),
                )
                .ok(),
                targets: targets
                    .iter()
                    .filter(|t| t.get::<Id, _>("actor_id") == id)
                    .map(|t| Destination {
                        actor: id,
                        connection: t.get("id"),
                        device_label: t.get("device_label"),
                        enabled,
                        halted: crate::account::halted(t.get("limited"), t.get("signed_out")),
                    })
                    .collect(),
                sessions: live.iter().filter(|s| s.actor == id).cloned().collect(),
                keys: keys
                    .iter()
                    .filter(|k| k.get::<Id, _>("actor_id") == id)
                    .map(|k| {
                        Ok(PublicKey {
                            id: k.get("id"),
                            rev: k.rev_of("rev")?,
                            actor: id,
                            public_key: k.get("public_key"),
                            fingerprint: k.get("fingerprint"),
                            verified: k.get::<Option<Time>, _>("verified_at").is_some(),
                        })
                    })
                    .collect::<Result<_, ErrorCode>>()?,
            })
        })
        .collect()
}

pub async fn directory(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: DirectoryInput,
) -> Result<DirectoryOutput, ErrorCode> {
    let viewer = Viewer::load(tx, call.auth).await?;
    let limit = page_size(input.limit)?;
    let cursors = Cursor::new(call.auth, &("directory", input.actor))?;
    let after: Option<Id> = cursors.read(input.cursor.as_deref())?;
    let rows = sqlx::query(
        "WITH found AS (SELECT id,count(*) OVER () AS total FROM actors
           WHERE workspace_id=$1 AND archived_at IS NULL AND ($2::uuid IS NULL OR id=$2))
         SELECT * FROM found WHERE ($3::uuid IS NULL OR id>$3) ORDER BY id LIMIT $4",
    )
    .bind(call.auth.workspace)
    .bind(input.actor)
    .bind(after)
    .bind(limit + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total_count = total(&rows)?;
    let mut ids: Vec<Id> = rows.iter().map(|r| r.get("id")).collect();
    let more = ids.len() as i64 > limit;
    ids.truncate(limit as usize);
    Ok(List {
        cursor: match ids.last() {
            Some(last) if more => Some(cursors.write(last)?),
            _ => None,
        },
        items: actors(tx, &viewer, &ids).await?,
        total_count,
    })
}

/// How answers got back to these sessions and since when they are quiet, for the replica. A request that the viewer cannot see
/// is not named. Without a viewer everything is, and the reader's own look comes later.
pub(crate) async fn receipts(
    tx: &mut Tx<'_>,
    viewer: Option<&Viewer>,
    workspace: Id,
    sessions: &mut [AgentSession],
) -> Result<(), ErrorCode> {
    let ids: Vec<Id> = sessions.iter().map(|s| s.id).collect();
    let rows: Vec<(Id, serde_json::Value, Time, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT id,receipts,updated_at,t3 FROM agent_sessions WHERE workspace_id=$1 AND id=ANY($2)",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, found, since, t3) in rows {
        let Some(session) = sessions.iter_mut().find(|s| s.id == id) else {
            continue;
        };
        session.receipts = unjson(found)?;
        session.since = Some(since);
        session.t3 = t3.map(unjson).transpose()?;
        if let Some(viewer) = viewer {
            known_receipts(tx, viewer, session).await?;
            own_thread(tx, viewer, session).await?;
        }
    }
    Ok(())
}
pub(crate) async fn known_receipts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    session: &mut AgentSession,
) -> Result<(), ErrorCode> {
    let mut known = vec![];
    for receipt in std::mem::take(&mut session.receipts) {
        if visible(tx, viewer, "request", receipt.request).await? {
            known.push(receipt);
        }
    }
    session.receipts = known;
    Ok(())
}
/// A thread is a place on the computer of one person, and only that person is led there.
pub(crate) async fn own_thread(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    session: &mut AgentSession,
) -> Result<(), ErrorCode> {
    if session.t3.is_none() {
        return Ok(());
    }
    let own: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=$2 AND owner_id=$3)",
    )
    .bind(viewer.workspace)
    .bind(session.actor)
    .bind(viewer.actor)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if !own {
        session.t3 = None;
    }
    Ok(())
}
/// Notes the thread of T3 Code that a session works in. Returns whether that was news.
async fn note_thread(
    tx: &mut Tx<'_>,
    workspace: Id,
    session: Id,
    t3: Option<T3>,
) -> Result<bool, ErrorCode> {
    let Some(t3) = t3 else {
        return Ok(false);
    };
    // Both become part of a link and of a line that a person reads.
    let id = (1..=500).contains(&t3.thread.len())
        && t3.thread.bytes().all(|b| b.is_ascii_graphic())
        && t3.label.chars().count() <= 100
        && !card::deceives(&t3.label);
    if !id {
        return Err(InvalidInput);
    }
    let noted = sqlx::query(
        "UPDATE agent_sessions SET t3=$3 WHERE workspace_id=$1 AND id=$2 AND t3 IS DISTINCT FROM $3",
    )
    .bind(workspace)
    .bind(session)
    .bind(sqlx::types::Json(t3))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(noted.rows_affected() > 0)
}
/// Notes what became of answers. Returns whether that was news, and which requests are not decided.
async fn note_receipts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    session: Id,
    news: Vec<AnswerReceipt>,
) -> Result<(bool, Vec<Id>), ErrorCode> {
    const KEPT: usize = 50;
    if news.is_empty() {
        return Ok((false, vec![]));
    }
    let old: serde_json::Value = sqlx::query_scalar(
        "SELECT receipts FROM agent_sessions WHERE workspace_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(viewer.workspace)
    .bind(session)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let now: Time = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    let old: Vec<AnswerReceipt> = unjson(old)?;
    let mut all = old.clone();
    let ids: Vec<Id> = news.iter().map(|r| r.request).collect();
    // Others can see the request too, but only whoever waited for it knows what became of it. The
    // state is the one that `request.list` shows, or a receipt could come before the sweep.
    let waited: Vec<(Id, bool, bool, String, bool)> = sqlx::query_as(concat!(
        "SELECT r.id,r.requester_connection_id IS NOT DISTINCT FROM $3,r.claimant_connection_id IS NOT DISTINCT FROM $3,",
        effective!(),
        ",r.outcome->'late_at' IS NOT NULL FROM requests r WHERE r.workspace_id=$1 AND r.id=ANY($2)
           AND $3 IN (r.requester_connection_id,r.claimant_connection_id)",
    ))
    .bind(viewer.workspace)
    .bind(ids)
    .bind(viewer.connection)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let (mut read, mut undecided) = (vec![], vec![]);
    for mut new in news {
        // The listener does not know every request that was removed in the meantime.
        let Some((_, asked, claimed, state, late)) =
            waited.iter().find(|(id, ..)| *id == new.request)
        else {
            continue;
        };
        if !visible(tx, viewer, "request", new.request).await? {
            continue;
        }
        match state.as_str() {
            "withdrawn" | "expired" => continue,
            // For the one who took it over this is the answer.
            "released" if *claimed => {}
            "pending" | "open" | "pending_release" | "released" => {
                undecided.push(new.request);
                continue;
            }
            _ if !asked => continue,
            _ => {}
        }
        // An id of the client and nothing else.
        let plain =
            |s: &String| (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric());
        new.session = new.session.filter(plain);
        if new.state == ReceiptState::Working {
            read.push(new.request);
        }
        new.at = new.at.min(now);
        new.working_at = (new.state == ReceiptState::Working).then_some(new.at);
        // It counted when the deadline passed without an answer, and at no other time.
        new.fallback &= new.working_at.is_some() && (state == "fallback" || *late);
        match all.iter_mut().find(|r| r.request == new.request) {
            // It says the rest of a delivery that is already known, in either order.
            Some(known) if new.state == ReceiptState::Working => {
                if known.working_at.is_none() {
                    (known.working_at, known.fallback) = (new.working_at, new.fallback);
                }
            }
            // Said twice, for example after a restart.
            Some(known) if known.state == new.state => {}
            Some(known) => {
                (new.working_at, new.fallback) = (known.working_at, known.fallback);
                *known = new;
            }
            None => all.push(new),
        }
    }
    if !read.is_empty() {
        sqlx::query("UPDATE requests SET read_at=$3 WHERE workspace_id=$1 AND id=ANY($2) AND read_at IS NULL")
            .bind(viewer.workspace)
            .bind(read)
            .bind(now)
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    all.drain(..all.len().saturating_sub(KEPT));
    if all == old {
        return Ok((false, undecided));
    }
    sqlx::query("UPDATE agent_sessions SET receipts=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(viewer.workspace)
        .bind(session)
        .bind(json(&all)?)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok((true, undecided))
}

pub async fn session_beat(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: SessionBeatInput,
) -> Result<SessionBeatOutput, ErrorCode> {
    let auth = call.auth;
    let viewer = Viewer::load(tx, auth).await?;
    if input.receipts.len() > 20 {
        return Err(InvalidInput);
    }
    if let Some(issue) = input.issue
        && !visible(tx, &viewer, "issue", issue).await?
    {
        return Err(NotFound);
    }
    // Its last word, if it was silent for a while.
    let silent: Option<Time> = sqlx::query_scalar(
        "SELECT last_seen FROM agent_sessions WHERE workspace_id=$1 AND connection_id=$2 AND session_id=$3
           AND last_seen<=clock_timestamp()-make_interval(secs=>$4)",
    )
    .bind(auth.workspace)
    .bind(auth.connection)
    .bind(input.session_id)
    .bind(STALE_SECONDS as f64)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    // Whoever waits is not at work, and hears when what it waits for can go on.
    let issue = match input.state {
        Presence::WaitingForHuman => input.issue,
        _ => Box::pin(crate::now::at_work(tx, &viewer, input.issue)).await?,
    };
    // An unchanged beat that is still fresh only moves last_seen. Coming back from stale is news.
    let same: Option<Id> = sqlx::query_scalar(
        "UPDATE agent_sessions SET last_seen=clock_timestamp() WHERE workspace_id=$1 AND connection_id=$2 AND session_id=$3
           AND state=$4 AND issue_id IS NOT DISTINCT FROM $5 AND listener=$6 AND archived_at IS NULL
           AND last_seen>clock_timestamp()-make_interval(secs=>$7) RETURNING id",
    )
    .bind(auth.workspace)
    .bind(auth.connection)
    .bind(input.session_id)
    .bind(crate::access::wire(&input.state))
    .bind(issue)
    .bind(input.listener)
    .bind(STALE_SECONDS as f64)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    // The agent's record says which program it was last at work in, for its logo.
    let mut renamed = None;
    let id = match same {
        Some(id) => id,
        None => {
            // The same session resumes where it was. Another one has acknowledged nothing yet,
            // whatever its neighbours on this installation have done.
            let id: Id = sqlx::query_scalar(
                "INSERT INTO agent_sessions(workspace_id,connection_id,session_id,state,issue_id,listener,last_seen,acked_seq)
                 VALUES($1,$2,$3,$4,$5,$6,clock_timestamp(),0)
                 ON CONFLICT(workspace_id,connection_id,session_id) DO UPDATE SET state=excluded.state,issue_id=excluded.issue_id,
                   listener=excluded.listener,last_seen=excluded.last_seen,archived_at=NULL,rev=agent_sessions.rev+1,updated_at=now()
                 RETURNING id",
            )
            .bind(auth.workspace)
            .bind(auth.connection)
            .bind(input.session_id)
            .bind(crate::access::wire(&input.state))
            .bind(issue)
            .bind(input.listener)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
            if let Some(client) = input.client
                && input.state == Presence::Working
            {
                renamed = sqlx::query(
                    "UPDATE actors SET policy=jsonb_set(policy,'{client}',$3),rev=rev+1,updated_at=now()
                     WHERE workspace_id=$1 AND id=$2 AND kind='agent' AND policy->'client' IS DISTINCT FROM $3
                     RETURNING rev",
                )
                .bind(auth.workspace)
                .bind(auth.actor)
                .bind(sqlx::types::Json(client))
                .fetch_optional(&mut **tx)
                .await
                .map_err(db)?
                .map(|row| row.rev_of("rev"))
                .transpose()?;
            }
            id
        }
    };
    let (news, undecided) = note_receipts(tx, &viewer, id, input.receipts).await?;
    let news = note_thread(tx, auth.workspace, id, input.t3).await? || news;
    if news && same.is_some() {
        sqlx::query(
            "UPDATE agent_sessions SET rev=rev+1,updated_at=now() WHERE workspace_id=$1 AND id=$2",
        )
        .bind(auth.workspace)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    let mut session = sessions(tx, &viewer, Some(&[id]), None)
        .await?
        .pop()
        .ok_or(NotFound)?;
    session.undecided = undecided;
    let mut frame = Frame::default();
    let working = input.state == Presence::Working;
    crate::time::beat(tx, &viewer, id, working, input.issue, silent, &mut frame).await?;
    if same.is_none() || news {
        // Presence is state, not history: replicas learn it, the audit log stays quiet.
        frame.event(
            "session.beat",
            vec![object("actor", auth.actor)],
            vec![],
            false,
            Audience::actors([auth.actor]),
        );
        // Nor is it anything that somebody wrote, so no briefing names it.
        frame.follow(
            "agent_session",
            session.id,
            session.rev,
            Audience::workspace(),
        );
        if let Some(rev) = renamed {
            frame.upsert("actor", auth.actor, rev);
        }
    }
    frame.stage_any(tx, auth).await?;
    Ok(session)
}

pub enum Write {
    Fresh([u8; 32]),
    Replay(crate::Output),
}

macro_rules! canonical {
    ($input:expr,$($variant:ident)*) => {
        match $input {
            // Reference order carries no meaning in a key batch.
            Input::KeyRequest(v) => {
                let mut v = v.clone();
                v.refs.sort();
                serde_json::to_vec(&v)
            }
            $(Input::$variant(v) => serde_json::to_vec(v),)*
        }
    };
}
fn canonical_bytes(input: &Input) -> Result<Zeroizing<Vec<u8>>, ErrorCode> {
    canonical!(input, Prime Ops Search Directory SessionBeat InboxList EventList EventUndo ProjectList ProjectSave
        MilestoneSave CycleSave LabelSave ViewSave ContactList ContactSave NoteSave NoteList CompanyList CompanySave DealList DealSave
        CrmSetup CrmSave CrmMerge CrmImport TimeList TimeSave IssueList IssueGet IssueCreate IssueUpdate IssueTransition
        IssueRelate IssueComment TalkRead ProposalList ProposalResolve PageGet PageSave PageHistory FactList FactRecord
        RequestList RequestAsk RequestHandoff RequestClaim RequestAnswer
        RequestDeliver RequestStop RequestWait FeedbackSend KeyList KeyGet KeyCollection KeySet
        KeyGrant KeyExtend KeyRevoke KeyRedeem KeySsh KeyReceive ConnectorList ConnectorSave ToolFind ToolCall FileFind FileRead
        SavedAdd SavedGet SavedList SavedMark SavedRedact SavedDelete)
    .map(Zeroizing::new)
    .map_err(|_| InvalidInput)
}

/// A random key for what only this process has to recognize again.
pub(crate) fn process_key() -> &'static [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut key = [0; 32];
        key[..16].copy_from_slice(Id::new_v4().as_bytes());
        key[16..].copy_from_slice(Id::new_v4().as_bytes());
        key
    })
}

pub(crate) fn mac(key: &[u8], parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    for part in parts {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac
}

/// Look up the receipt under the workspace lock before allowing a mutation or a visible replay.
/// One-use replays return Consumed. Private bytes never enter a receipt.
pub async fn prepare_write(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    input: &Input,
    idempotency_key: &str,
) -> Result<Write, ErrorCode> {
    let auth = call.auth;
    let viewer = Viewer::load(tx, auth).await?;
    // Private values require a vault root, so an unkeyed digest never covers a secret.
    if call.core.root.is_none()
        && matches!(input, Input::KeySet(_) | Input::RequestDeliver(_))
        && !matches!(input,Input::RequestDeliver(v) if matches!(v.result,Delivery::Text{..}))
    {
        return Err(Unavailable);
    }
    let bytes = canonical_bytes(input)?;
    let parts = [input.name().as_bytes(), &bytes[..]];
    let row = match receipt_of(tx, call, input.name(), &parts, idempotency_key).await? {
        Found::New(digest) => return Ok(Write::Fresh(digest)),
        Found::Same(saved) => saved,
        Found::Other => return Err(IdempotencyConflict),
    };
    let mut receipt = row;
    if receipt["consumed"] == true {
        return Err(Consumed);
    }
    for subject in unjson::<Option<Vec<Ref>>>(receipt["subjects"].take())?
        .into_iter()
        .flatten()
    {
        if let Ref::Object { kind, id } = &subject
            && !matches!(kind.as_str(), "memory_edge" | "key_lease")
            && !visible(tx, &viewer, kind, *id).await?
        {
            return Err(NotFound);
        }
    }
    let result = replayed(tx, &viewer, input, receipt["result"].take()).await?;
    Ok(Write::Replay(Output::Public(result)))
}

enum Found {
    New([u8; 32]),
    /// The stored safe result of the same input.
    Same(serde_json::Value),
    Other,
}
async fn receipt_of(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    op: &str,
    parts: &[&[u8]],
    idempotency_key: &str,
) -> Result<Found, ErrorCode> {
    let root = call.core.root.as_ref();
    let key = root.map_or(&b"zack-local-digest"[..], |r| r.key_bytes());
    let row = sqlx::query(
        "SELECT op,keyed_digest,safe_result_ref FROM operation_receipts
         WHERE workspace_id=$1 AND caller_connection_id=$2 AND idempotency_key=$3",
    )
    .bind(call.auth.workspace)
    .bind(call.auth.connection)
    .bind(idempotency_key)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(row) = row else {
        return Ok(Found::New(mac(key, parts).finalize().into_bytes().into()));
    };
    let saved: Vec<u8> = row.get("keyed_digest");
    // A receipt written before a root rotation still matches its original key.
    let older = root.into_iter().flat_map(|r| &r.previous_keys);
    let same = std::iter::once(key)
        .chain(older.map(|(_, k)| &k[..]))
        .any(|k| mac(k, parts).verify_slice(&saved).is_ok());
    Ok(if row.get::<&str, _>("op") == op && same {
        Found::Same(row.get("safe_result_ref"))
    } else {
        Found::Other
    })
}

async fn hide_parent(tx: &mut Tx<'_>, viewer: &Viewer, issue: &mut Issue) -> Result<(), ErrorCode> {
    if issue.about.is_some() {
        check_customer(tx, viewer, "issue", &json(issue)?).await?;
    }
    if let Some(parent) = issue.parent
        && concealed(tx, viewer, &object("issue", parent)).await?
    {
        issue.parent = None;
    }
    Ok(())
}
/// Check even links that have since been detached from this record.
async fn check_customer(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    value: &serde_json::Value,
) -> Result<(), ErrorCode> {
    let mut ids = crate::sync::customer_links(kind, value);
    ids.push((kind.to_owned(), unjson(value["id"].clone())?));
    if crate::access::standings(tx, viewer, &ids)
        .await?
        .contains(&crate::access::Standing::Hidden)
    {
        return Err(NotFound);
    }
    Ok(())
}

/// A stored answer as its caller may read it today. The subjects were checked already. This looks
/// at what the answer mentions besides them. Every operation is named, so a new one does not compile
/// until somebody decided what a replay of it shows.
async fn replayed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    input: &Input,
    result: serde_json::Value,
) -> Result<serde_json::Value, ErrorCode> {
    match input {
        Input::SessionBeat(_) => {
            let mut session: AgentSession = unjson(result)?;
            if let Some(issue) = session.issue
                && !visible(tx, viewer, "issue", issue).await?
            {
                session.issue = None;
            }
            json(&session)
        }
        Input::IssueCreate(_) | Input::IssueUpdate(_) => match unjson(result)? {
            IssueOrProposal::Proposal { mut value } => {
                crate::issues::redact_proposal(tx, viewer, &mut value).await?;
                json(&IssueOrProposal::Proposal { value })
            }
            IssueOrProposal::Issue { value: mut issue } => {
                hide_parent(tx, viewer, &mut issue).await?;
                json(&IssueOrProposal::Issue { value: issue })
            }
        },
        Input::IssueComment(_) => {
            let mut comment: Comment = unjson(result)?;
            redact(tx, viewer, &mut comment.evidence).await?;
            json(&comment)
        }
        Input::ProposalResolve(_) => {
            let mut done: Resolution = unjson(result)?;
            crate::issues::redact_proposal(tx, viewer, &mut done.proposal).await?;
            if let Some(applied) = &done.applied
                && concealed(tx, viewer, &applied.r#ref).await?
            {
                done.applied = None;
            }
            json(&done)
        }
        Input::EventUndo(_) => {
            let event: Event = unjson(result)?;
            json(&crate::audit::entry(tx, viewer, event.id).await?)
        }
        Input::PageSave(_) => match unjson(result)? {
            PageOrProposal::Page { value: mut page } => {
                for refs in [&mut page.links, &mut page.backlinks] {
                    let mut open = vec![];
                    for r in refs.drain(..) {
                        if !concealed(tx, viewer, &r).await? {
                            open.push(r);
                        }
                    }
                    *refs = open;
                }
                json(&PageOrProposal::Page { value: page })
            }
            PageOrProposal::Proposal { mut value } => {
                crate::issues::redact_proposal(tx, viewer, &mut value).await?;
                json(&PageOrProposal::Proposal { value })
            }
        },
        Input::IssueTransition(_) | Input::ProjectSave(_) | Input::LabelSave(_)
            if result["type"] == "proposal" =>
        {
            let IssueOrProposal::Proposal { mut value } = unjson(result)? else {
                return Err(Unavailable);
            };
            crate::issues::redact_proposal(tx, viewer, &mut value).await?;
            json(&IssueOrProposal::Proposal { value })
        }
        Input::RequestAsk(_)
        | Input::RequestHandoff(_)
        | Input::RequestClaim(_)
        | Input::RequestAnswer(_)
        | Input::RequestStop(_)
        | Input::FeedbackSend(_) => {
            json(&crate::requests::replayed(tx, viewer, unjson(result)?).await?)
        }
        Input::RequestDeliver(_) => {
            json(&crate::requests::replayed_outcome(tx, viewer, unjson(result)?).await?)
        }
        // A key request answers with its current decision, even after the card closed.
        Input::KeyRequest(_) => {
            let saved: Batch = unjson(result)?;
            let batch = crate::requests::batch(tx, viewer.workspace, saved.id).await?;
            json(&crate::requests::masked(tx, viewer, batch).await?)
        }
        Input::KeyGrant(_) => json(&crate::requests::masked(tx, viewer, unjson(result)?).await?),
        // The next step of a contact has its own rights, and they may have narrowed since.
        Input::ContactSave(_) => {
            check_customer(tx,viewer,"contact",&result).await?;
            let mut contact: Contact = unjson(result)?;
            if let Some(next) = contact.next
                && concealed(tx, viewer, &object("issue", next)).await?
            {
                contact.next = None;
            }
            json(&contact)
        }
        Input::TimeSave(_) => {
            let mut saved: TimeSaveOutput = unjson(result)?;
            if let Some(entry) = &mut saved.entry {
                crate::time::redact(tx, viewer, entry).await?;
            }
            if let Some(worth) = &mut saved.project {
                crate::time::redact_worth(viewer, worth);
            }
            json(&saved)
        }
        Input::IssueTransition(_) => {
            let mut issue: Issue = unjson(result)?;
            hide_parent(tx, viewer, &mut issue).await?;
            json(&issue)
        }
        // Both ends have to be there for whoever is told how they relate.
        Input::IssueRelate(_) => {
            let edge: Edge = unjson(result)?;
            for end in [edge.from, edge.to] {
                if concealed(tx, viewer, &object("issue", end)).await? {
                    return Err(NotFound);
                }
            }
            json(&edge)
        }
        Input::SavedRedact(v) => {
            crate::saved::check_receipt(tx, viewer, v.id).await?;
            Ok(result)
        }
        Input::SavedAdd(_) | Input::SavedMark(_) => {
            crate::saved::check_receipt(tx, viewer, unjson::<SavedReceipt>(result.clone())?.id)
                .await?;
            Ok(result)
        }
        Input::FactRecord(_) => {
            let fact: Fact = unjson(result)?;
            if concealed(tx, viewer, &object("fact", fact.id)).await? {
                return Err(NotFound);
            }
            json(&fact)
        }
        Input::NoteSave(_) | Input::CompanySave(_) | Input::DealSave(_) => {
            let kind=match input {
                Input::NoteSave(_)=>"contact_note",
                Input::CompanySave(_)=>"company",
                _=>"deal",
            };
            check_customer(tx,viewer,kind,&result).await?;
            Ok(result)
        }
        Input::CrmSave(_) | Input::CrmMerge(_) => {
            let mut result=result;
            for (field,kind) in [("contact","contact"),("company","company"),("deal","deal")] {
                if result[field].is_object(){check_customer(tx,viewer,kind,&result[field]).await?;}
            }
            if let Some(next)=result.pointer("/contact/next").and_then(|v|v.as_str())
                && concealed(tx,viewer,&object("issue",next.parse().map_err(|_|Unavailable)?)).await? {
                result["contact"].as_object_mut().ok_or(Unavailable)?.remove("next");
            }
            Ok(result)
        }
        // These answer with the subject alone, which was checked, and with what everybody may know.
        Input::CrmImport(_)
        | Input::ProjectSave(_)
        | Input::MilestoneSave(_)
        | Input::CycleSave(_)
        | Input::LabelSave(_)
        | Input::SavedDelete(_)
        | Input::ViewSave(_)
        | Input::ConnectorSave(_)
        | Input::KeyCollection(_)
        | Input::KeySet(_)
        | Input::KeyExtend(_)
        | Input::KeyRevoke(_)
        | Input::KeySsh(_) => Ok(result),
        // Secrets are handed out once, and a read leaves no receipt.
        Input::KeyRedeem(_)
        | Input::KeyReceive(_)
        | Input::Prime(_)
        | Input::Ops(_)
        | Input::Search(_)
        | Input::Directory(_)
        | Input::InboxList(_)
        | Input::EventList(_)
        | Input::ProjectList(_)
        | Input::SavedList(_)
        | Input::SavedGet(_)
        | Input::ContactList(_)
        | Input::NoteList(_)
        | Input::CompanyList(_)
        | Input::DealList(_)
        | Input::CrmSetup(_)
        | Input::TimeList(_)
        | Input::IssueList(_)
        | Input::IssueGet(_)
        | Input::TalkRead(_)
        | Input::ProposalList(_)
        | Input::PageGet(_)
        | Input::PageHistory(_)
        | Input::FactList(_)
        | Input::RequestList(_)
        | Input::RequestWait(_)
        | Input::KeyList(_)
        | Input::KeyGet(_)
        | Input::ConnectorList(_)
        | Input::ToolFind(_)
        // The server makes these calls itself.
        | Input::ToolCall(_)
        | Input::FileFind(_)
        | Input::FileRead(_) => Err(Unavailable),
    }
}
