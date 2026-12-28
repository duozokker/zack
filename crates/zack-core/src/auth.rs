//! Principals, presence and the idempotency check in front of every mutation.

use crate::access::{
    Cursor, Get, Viewer, concealed, db, json, object, page_size, redact, scope_tx, total, unjson,
    visible,
};
use crate::requests::effective;
use crate::sync::{Audience, Frame};
use crate::{Call, Output, Principal, Tx, issue_visible};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::sync::OnceLock;
use zack_proto::{ErrorCode::*, *};
use zeroize::Zeroizing;

/// Presence older than this is shown as idle without a listener.
const STALE_SECONDS: i64 = 90;
/// v1 desktop sessions end after 30 days without use.
const APP_SESSION_IDLE_DAYS: i64 = 30;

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
            undecided: vec![],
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
        "SELECT id,actor_id,device_label FROM connections WHERE workspace_id=$1 AND actor_id=ANY($2)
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
                targets: targets
                    .iter()
                    .filter(|t| t.get::<Id, _>("actor_id") == id)
                    .map(|t| Destination {
                        actor: id,
                        connection: t.get("id"),
                        device_label: t.get("device_label"),
                        enabled,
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

/// How answers got back to these sessions, for the replica. A request that the viewer cannot see
/// is not named. Without a viewer everything is, and the reader's own look comes later.
pub(crate) async fn receipts(
    tx: &mut Tx<'_>,
    viewer: Option<&Viewer>,
    workspace: Id,
    sessions: &mut [AgentSession],
) -> Result<(), ErrorCode> {
    let ids: Vec<Id> = sessions.iter().map(|s| s.id).collect();
    let rows: Vec<(Id, serde_json::Value)> = sqlx::query_as(
        "SELECT id,receipts FROM agent_sessions WHERE workspace_id=$1 AND id=ANY($2) AND receipts<>'[]'",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, found) in rows {
        let Some(session) = sessions.iter_mut().find(|s| s.id == id) else {
            continue;
        };
        session.receipts = unjson(found)?;
        if let Some(viewer) = viewer {
            known_receipts(tx, viewer, session).await?;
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
    .bind(input.issue)
    .bind(input.listener)
    .bind(STALE_SECONDS as f64)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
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
            .bind(input.issue)
            .bind(input.listener)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
            id
        }
    };
    let (news, undecided) = note_receipts(tx, &viewer, id, input.receipts).await?;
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
    if same.is_none() || news {
        // Presence is state, not history: replicas learn it, the audit log stays quiet.
        let mut frame = Frame::default();
        frame.event(
            "session.beat",
            vec![object("actor", auth.actor)],
            vec![],
            false,
            Audience::actors([auth.actor]),
        );
        frame.upsert("agent_session", session.id, session.rev);
        frame.stage(tx, auth).await?;
    }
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
        MilestoneSave CycleSave LabelSave ViewSave ContactList ContactSave NoteSave IssueList IssueGet IssueCreate IssueUpdate IssueTransition
        IssueRelate IssueComment ProposalList ProposalResolve PageGet PageSave PageHistory FactList FactRecord
        GraphGet GraphLink MemoryEmbed SkillExport RequestList RequestAsk RequestHandoff RequestClaim RequestAnswer
        RequestTakeover RequestDeliver RequestStop RequestWait RequestAck KeyList KeyGet KeyCollection KeySet
        KeyGrant KeyExtend KeyRevoke KeyRedeem KeySsh KeyReceive ConnectorList ConnectorSave)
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

/// The name under which a whole batch keeps its receipt.
const BATCH: &str = "apply";

/// Bind the key of a batch to exactly these items. Each item keeps its own receipt, so a retry
/// answers from those. A reservation without a result binds its payload just the same: whoever
/// holds the key under another digest gets a conflict, never a second payload.
pub(crate) async fn prepare_batch(
    tx: &mut Tx<'_>,
    call: Call<'_>,
    outer_key: &str,
    items: &[(Input, String)],
) -> Result<(), ErrorCode> {
    let mut bytes = Vec::with_capacity(items.len());
    for (input, _) in items {
        bytes.push(canonical_bytes(input)?);
    }
    let mut parts: Vec<&[u8]> = vec![BATCH.as_bytes()];
    for ((input, key), bytes) in items.iter().zip(&bytes) {
        parts.extend([input.name().as_bytes(), key.as_bytes(), &bytes[..]]);
    }
    let digest: [u8; 32] = match receipt_of(tx, call, BATCH, &parts, outer_key).await? {
        Found::New(digest) => digest,
        Found::Same(_) => return Ok(()),
        Found::Other => return Err(IdempotencyConflict),
    };
    sqlx::query(
        "INSERT INTO operation_receipts(workspace_id,caller_connection_id,idempotency_key,op,keyed_digest,safe_result_ref,original_seq)
         SELECT $1,$2,$3,$4,$5,$6,sync_seq FROM workspaces WHERE id=$1",
    )
    .bind(call.auth.workspace)
    .bind(call.auth.connection)
    .bind(outer_key)
    .bind(BATCH)
    .bind(digest.as_slice())
    .bind(serde_json::json!({ "batch": items.len() }))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

async fn hide_parent(tx: &mut Tx<'_>, viewer: &Viewer, issue: &mut Issue) -> Result<(), ErrorCode> {
    if let Some(parent) = issue.parent
        && concealed(tx, viewer, &object("issue", parent)).await?
    {
        issue.parent = None;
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
        Input::RequestAck(v) => {
            crate::requests::own_session(tx, viewer, v.session_id).await?;
            Ok(result)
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
        Input::GraphLink(_) => {
            let edge: GraphEdge = unjson(result)?;
            let open: Option<bool> = sqlx::query_scalar(
                "SELECT scope='workspace' OR owner_id=$3 FROM memory_edges WHERE workspace_id=$1 AND id=$2",
            )
            .bind(viewer.workspace)
            .bind(edge.id)
            .bind(viewer.reader())
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
            if open == Some(true) {
                json(&edge)
            } else {
                Err(NotFound)
            }
        }
        Input::RequestAsk(_)
        | Input::RequestHandoff(_)
        | Input::RequestClaim(_)
        | Input::RequestAnswer(_)
        | Input::RequestTakeover(_)
        | Input::RequestStop(_) => {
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
            let mut contact: Contact = unjson(result)?;
            if let Some(next) = contact.next
                && concealed(tx, viewer, &object("issue", next)).await?
            {
                contact.next = None;
            }
            json(&contact)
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
        Input::FactRecord(_) => {
            let fact: Fact = unjson(result)?;
            if concealed(tx, viewer, &object("fact", fact.id)).await? {
                return Err(NotFound);
            }
            json(&fact)
        }
        Input::MemoryEmbed(_) => {
            let receipt: EmbeddingReceipt = unjson(result)?;
            if concealed(tx, viewer, &receipt.source.r#ref).await? {
                return Err(NotFound);
            }
            json(&receipt)
        }
        // These answer with the subject alone, which was checked, and with what everybody may know.
        Input::NoteSave(_)
        | Input::ProjectSave(_)
        | Input::MilestoneSave(_)
        | Input::CycleSave(_)
        | Input::LabelSave(_)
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
        | Input::ContactList(_)
        | Input::IssueList(_)
        | Input::IssueGet(_)
        | Input::ProposalList(_)
        | Input::PageGet(_)
        | Input::PageHistory(_)
        | Input::FactList(_)
        | Input::GraphGet(_)
        | Input::SkillExport(_)
        | Input::RequestList(_)
        | Input::RequestWait(_)
        | Input::KeyList(_)
        | Input::KeyGet(_)
        | Input::ConnectorList(_) => Err(Unavailable),
    }
}

fn same_digest(expected: &str, actual: &str) -> bool {
    // Comparing MACs of both sides keeps the comparison time independent of the content.
    let key = Id::new_v4();
    mac(key.as_bytes(), &[expected.as_bytes()])
        .verify_slice(
            &mac(key.as_bytes(), &[actual.as_bytes()])
                .finalize()
                .into_bytes(),
        )
        .is_ok()
}

/// Authenticate an imported v1 token (`zk_` and 43 base64url characters).
///
/// Each token owns one connection with the token's id, so receipts and audit entries stay attributable.
/// The lookup crosses workspaces, which needs a pool that is not subject to row security.
pub async fn verify_v1_api_token(pool: &PgPool, token: &str) -> Result<Principal, ErrorCode> {
    let body = token.strip_prefix("zk_").ok_or(Unauthenticated)?;
    if body.len() != 43
        || !body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(Unauthenticated);
    }
    crate::access::all_workspaces(pool).await?;
    let row = sqlx::query(
        "SELECT t.workspace_id,t.id,t.actor_id,t.name,t.token_hash,
                t.revoked_at IS NULL AND a.enabled AND a.archived_at IS NULL
                  AND (a.kind='human' OR (o.enabled AND o.archived_at IS NULL))
                  AND NOT EXISTS(SELECT FROM removed_logins r WHERE r.workspace_id=t.workspace_id
                        AND lower(r.email) IN (lower(a.verified_email),lower(o.verified_email)))
                  AND NOT (t.app_session AND COALESCE(t.last_used_at,t.created_at)<now()-make_interval(days=>$2)) AS live
         FROM api_tokens t JOIN actors a ON a.workspace_id=t.workspace_id AND a.id=t.actor_id
         LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id AND a.kind='agent'
         WHERE t.prefix=$1",
    )
    .bind(&token[..15])
    .bind(APP_SESSION_IDLE_DAYS as i32)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    let hash = hex::encode(Sha256::digest(token.as_bytes()));
    let Some(row) = row else {
        // Spend the same work on an unknown prefix.
        same_digest(&hash, &"0".repeat(64));
        return Err(Unauthenticated);
    };
    if !same_digest(&row.get::<String, _>("token_hash"), &hash) || !row.get::<bool, _>("live") {
        return Err(Unauthenticated);
    }
    let (workspace, id, actor): (Id, Id, Id) =
        (row.get("workspace_id"), row.get("id"), row.get("actor_id"));
    let mut tx = pool.begin().await.map_err(db)?;
    scope_tx(&mut tx, workspace, Some(actor)).await?;
    sqlx::query(
        "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key,scopes)
         VALUES($1,$2,$3,$4,'zack-v1-token','','{}') ON CONFLICT(workspace_id,id) DO NOTHING",
    )
    .bind(workspace)
    .bind(id)
    .bind(actor)
    .bind(row.get::<&str, _>("name"))
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    let live: bool = sqlx::query_scalar(
        "SELECT revoked_at IS NULL AND archived_at IS NULL AND actor_id=$3 FROM connections WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(id)
    .bind(actor)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    if !live {
        return Err(Unauthenticated);
    }
    // Minute precision is enough for the idle limit and keeps reads from writing every time.
    sqlx::query(
        "UPDATE api_tokens SET last_used_at=now() WHERE workspace_id=$1 AND id=$2
           AND (last_used_at IS NULL OR last_used_at<now()-interval '1 minute')",
    )
    .bind(workspace)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;
    Ok(Principal {
        workspace,
        actor,
        connection: id,
        private: false,
    })
}

/// Create a workspace with its first owner and one connection. A second call with the same slug
/// returns the same principal, so a local server can run it on every start.
pub async fn bootstrap_workspace(
    pool: &PgPool,
    slug: &str,
    owner_name: &str,
    owner_email: &str,
) -> Result<Principal, ErrorCode> {
    let workspace = Id::new_v4();
    let mut tx = pool.begin().await.map_err(db)?;
    scope_tx(&mut tx, workspace, None).await?;
    let created =
        sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2) ON CONFLICT(slug) DO NOTHING")
            .bind(workspace)
            .bind(slug)
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected()
            == 1;
    if !created {
        let row = sqlx::query(
            "SELECT w.id,c.actor_id,c.id AS connection FROM workspaces w
             JOIN connections c ON c.workspace_id=w.id AND c.client_id='zack-bootstrap' AND c.revoked_at IS NULL
             WHERE w.slug=$1 ORDER BY c.created_at,c.id LIMIT 1",
        )
        .bind(slug)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(Forbidden)?;
        return Ok(Principal {
            workspace: row.get("id"),
            actor: row.get("actor_id"),
            connection: row.get("connection"),
            private: true,
        });
    }
    let handle: String = owner_name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let actor: Id = sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email) VALUES($1,$2,$3,'human','owner',lower($4)) RETURNING id",
    )
    .bind(workspace)
    .bind(owner_name)
    .bind(if handle.is_empty() { "owner" } else { &handle })
    .bind(owner_email)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    let connection: Id = sqlx::query_scalar(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key)
         VALUES($1,$2,'Local setup','zack-bootstrap','') RETURNING id",
    )
    .bind(workspace)
    .bind(actor)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    zack_memory::index::refresh(&mut tx, workspace, EntityKind::Actor, actor).await?;
    tx.commit().await.map_err(db)?;
    Ok(Principal {
        workspace,
        actor,
        connection,
        private: true,
    })
}
