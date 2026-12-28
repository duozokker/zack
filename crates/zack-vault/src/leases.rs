use crate::{
    Tx, VaultRoot, connection,
    crypto::{self, Binding, Envelope},
    db, now, principal,
};
use sqlx::{Row, postgres::PgRow, types::Json};
use std::collections::{BTreeMap, BTreeSet};
use zack_proto::{
    ErrorCode::*,
    fsm::{
        Context,
        vault::{self, Ctx, Effect, Event, State},
    },
    *,
};

fn target(row: &PgRow) -> Target {
    Target {
        actor: row.get("target_actor_id"),
        connection: row.get("target_connection_id"),
    }
}

pub(crate) fn decode(row: &PgRow) -> Result<Lease, ErrorCode> {
    let state = if row.get::<Option<Time>, _>("revoked_at").is_some() {
        LeaseState::Revoked
    } else {
        match row.get::<&str, _>("state") {
            "active" => LeaseState::Active,
            "expired" => LeaseState::Expired,
            "revoked" => LeaseState::Revoked,
            _ => return Err(Unavailable),
        }
    };
    Ok(Lease {
        id: row.get("id"),
        rev: Rev::new(row.get("rev"))?,
        batch_id: row.get("batch_id"),
        root_id: row.get("root_id"),
        target: target(row),
        refs: row.try_get::<Json<_>, _>("refs").map_err(db)?.0,
        state,
        expires_at: row.get("expires_at"),
        used_at: row.get("used_at"),
    })
}

fn lease_state(l: &Lease) -> Result<State, ErrorCode> {
    match l.state {
        LeaseState::Expired => Err(Expired),
        LeaseState::Revoked => Err(Forbidden),
        LeaseState::Active => Ok(State::Lease {
            state: l.state,
            target: l.target,
            root: l.id == l.root_id,
            expires_at: l.expires_at,
        }),
    }
}

// Call only after locking and validating principals, refs and (for leases) the root.
fn context(auth: AuthContext, human: bool, time: Time, expected: Rev, current: Rev) -> Ctx {
    Ctx {
        auth: Context {
            actor: auth.actor,
            human,
            authorized: true,
            now: time,
            expected,
            current,
        },
        connection: auth.connection,
        approver: human,
        eligible: true,
        versions_current: true,
        root_valid: true,
        connected: true,
        target_already_active: false,
    }
}

struct Policy {
    owner: Id,
    visible: Vec<Id>,
    approvers: Vec<Id>,
    version: Rev,
    object: Id,
    collection: Id,
}
impl Policy {
    fn visible(&self, actor: Id) -> bool {
        self.owner == actor || self.visible.contains(&actor)
    }
    fn approves(&self, actor: Id) -> bool {
        self.approvers.contains(&actor)
    }
}

type Policies = BTreeMap<KeyName, Policy>;

// Consistent lock order across multi-key requests. Rotation locks the collection before leases.
async fn policies(tx: &mut Tx<'_>, workspace: Id, refs: &[KeyRef]) -> Result<Policies, ErrorCode> {
    let paths: Vec<_> = refs.iter().map(|k| k.r#ref.as_str()).collect();
    let rows = sqlx::query(
        "SELECT c.slug||'/'||s.name AS path,c.owner_id,c.visible_to||c.writers||c.approvers AS
            visible,
            c.approvers,s.current_version,s.id,s.collection_id
        FROM unnest($2::text[]) path(name)
        JOIN key_collections c ON c.workspace_id=$1 AND c.slug=split_part(path.name,'/',1)
        JOIN secrets s ON s.workspace_id=$1 AND s.collection_id=c.id AND
            s.name=split_part(path.name,'/',2)
        WHERE c.archived_at IS NULL AND s.archived_at IS NULL ORDER BY c.id,s.id FOR SHARE OF
            c,s",
    )
    .bind(workspace)
    .bind(paths)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut keys = Policies::new();
    for row in rows {
        let owner = row.get("owner_id");
        let approvers: Vec<Id> = row.get("approvers");
        keys.insert(
            row.get::<&str, _>("path").parse()?,
            Policy {
                owner,
                approvers,
                visible: row.get("visible"),
                version: Rev::new(row.get("current_version"))?,
                object: row.get("id"),
                collection: row.get("collection_id"),
            },
        );
    }
    if keys.len() != refs.len() {
        return Err(KeyChanged);
    }
    Ok(keys)
}

fn current(keys: &Policies, refs: &[KeyRef]) -> Result<(), ErrorCode> {
    if refs
        .iter()
        .any(|k| keys.get(&k.r#ref).is_none_or(|p| p.version != k.version))
    {
        return Err(KeyChanged);
    }
    Ok(())
}

async fn approver(tx: &mut Tx<'_>, workspace: Id, keys: &Policies) -> Result<Id, ErrorCode> {
    let candidates: Vec<_> = keys
        .values()
        .next()
        .ok_or(InvalidInput)?
        .approvers
        .iter()
        .copied()
        .filter(|id| keys.values().all(|p| p.approves(*id)))
        .collect();
    sqlx::query_scalar(
        "SELECT id FROM actors WHERE workspace_id=$1 AND id=ANY($2) AND enabled AND
            kind='human'
        AND archived_at IS NULL ORDER BY id LIMIT 1 FOR SHARE",
    )
    .bind(workspace)
    .bind(candidates)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(Forbidden)
}

fn card(b: &Batch, requester: Id, recipient: Id) -> Card {
    let subject = Ref::Object {
        kind: "request".into(),
        id: b.id,
    };
    Card {
        id: b.id,
        rev: b.rev,
        kind: CardKind::Key,
        subject: subject.clone(),
        requester,
        recipient,
        summary: b.reason.clone(),
        changes: vec![Change {
            subject,
            field: "access".into(),
            before: None,
            after: Some(
                serde_json::json!({"refs":b.refs,"minutes":b.minutes,"target":b.target,"issue":b.issue}),
            ),
        }],
        target: Some(b.target),
        expires_at: Some(b.expires_at),
        waiting: None,
        url: format!("/requests/{}", b.id),
    }
}

struct ReviewRow {
    batch: Batch,
    caller: Target,
    digest: Vec<u8>,
}
async fn load_batch(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<ReviewRow, ErrorCode> {
    let row = sqlx::query(
        "SELECT b.*,r.requester_id,r.target_id FROM key_batches b JOIN requests r
        ON r.workspace_id=b.workspace_id AND r.id=b.id
        WHERE b.workspace_id=$1 AND b.id=$2 AND b.archived_at IS NULL AND r.archived_at IS
            NULL
        FOR UPDATE OF r,b",
    )
    .bind(workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    let caller = Target {
        actor: row.get("requester_id"),
        connection: row.get("caller_connection_id"),
    };
    let rows = sqlx::query(
        "SELECT * FROM key_leases WHERE workspace_id=$1 AND batch_id=$2 AND archived_at IS NULL
            ORDER BY id=root_id DESC,id",
    )
    .bind(workspace)
    .bind(id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let time = now(tx).await?;
    let mut leases = vec![];
    for l in rows {
        let mut lease = decode(&l)?;
        if lease.state == LeaseState::Active && lease.expires_at <= time {
            lease.state = LeaseState::Expired;
        }
        leases.push(lease);
    }
    let expires_at = row.get("deadline");
    let state = match row.get::<&str, _>("state") {
        "pending" if expires_at <= time => "expired",
        "approved"
            if leases
                .first()
                .is_some_and(|l| l.state == LeaseState::Expired) =>
        {
            "expired"
        }
        "approved"
            if leases
                .first()
                .is_some_and(|l| l.state == LeaseState::Revoked) =>
        {
            "revoked"
        }
        s => s,
    };
    let mut batch = Batch {
        id,
        rev: Rev::new(row.get("rev"))?,
        state: match state {
            "approved" => BatchState::Approved,
            "rejected" => BatchState::Rejected,
            "pending" => BatchState::Pending,
            "revoked" => BatchState::Revoked,
            "expired" => BatchState::Expired,
            _ => return Err(Unavailable),
        },
        refs: row.try_get::<Json<_>, _>("refs").map_err(db)?.0,
        target: target(&row),
        minutes: Minutes::try_from(
            u16::try_from(row.get::<i32, _>("minutes")).map_err(|_| Unavailable)?,
        )?,
        reason: row.get("reason"),
        issue: row.get("issue_id"),
        expires_at,
        card: None,
        leases,
    };
    if batch.state == BatchState::Pending {
        batch.card = Some(card(
            &batch,
            caller.actor,
            row.try_get("target_id").map_err(db)?,
        ))
    }
    Ok(ReviewRow {
        batch,
        caller,
        digest: row.get("digest"),
    })
}

fn request_digest(key: &[u8; 32], input: &KeyRequestInput) -> Result<[u8; 32], ErrorCode> {
    let derived = crypto::mac_key(key, b"key.request")?;
    vault::digest(&derived, input)
}

fn matches_digest(
    root: &VaultRoot,
    input: &KeyRequestInput,
    digest: &[u8],
) -> Result<bool, ErrorCode> {
    for key in std::iter::once(root.key_bytes()).chain(root.previous_keys.iter().map(|(_, k)| k)) {
        // Old receipts used the raw key. Only verification accepts that format.
        if request_digest(key, input)? == digest || vault::digest(key, input)? == digest {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn request(
    tx: &mut Tx<'_>,
    root: &VaultRoot,
    auth: AuthContext,
    idempotency_key: &str,
    mut input: KeyRequestInput,
) -> Result<KeyRequestOutput, ErrorCode> {
    if !(16..=128).contains(&idempotency_key.len())
        || !idempotency_key.bytes().all(|b| (32..=126).contains(&b))
        || input.reason.trim().is_empty()
    {
        return Err(InvalidInput);
    }
    let actor = principal(tx, auth).await?;
    input.refs.sort();
    let digest = request_digest(root.key_bytes(), &input)?;
    if let Some(issue) = input.issue {
        // Mirror core's issue_visible! for direct vault calls, including replays.
        sqlx::query(
            "SELECT i.id FROM issues i
             JOIN actors creator ON creator.workspace_id=i.workspace_id AND creator.id=i.creator_id
             JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=$3
             JOIN connections c ON c.workspace_id=i.workspace_id AND c.actor_id=a.id AND c.id=$4
             WHERE i.workspace_id=$1 AND i.id=$2 AND i.archived_at IS NULL
               AND (i.scope='workspace' OR i.creator_id=a.id OR
                    ((a.kind='human' OR 'private'=ANY(c.scopes)) AND
                     CASE WHEN a.kind='human' THEN a.id ELSE a.owner_id END =
                     CASE WHEN creator.kind='human' THEN creator.id ELSE creator.owner_id END))
             FOR SHARE OF i,creator",
        )
        .bind(auth.workspace)
        .bind(issue)
        .bind(auth.actor)
        .bind(auth.connection)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
    }
    // Serialize the absent-row case too, before allocating a request or card.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!(
            "key.request/{}/{}/{}",
            auth.workspace, auth.connection, idempotency_key
        ))
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let existing: Option<Id> = sqlx::query_scalar(
        "SELECT id FROM key_batches WHERE workspace_id=$1 AND caller_connection_id=$2 AND
            idempotency_key=$3",
    )
    .bind(auth.workspace)
    .bind(auth.connection)
    .bind(idempotency_key)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if let Some(id) = existing {
        let saved = load_batch(tx, auth.workspace, id).await?;
        if !matches_digest(root, &input, &saved.digest)? {
            return Err(IdempotencyConflict);
        }
        let keys = policies(tx, auth.workspace, &saved.batch.refs).await?;
        if !keys.values().all(|p| p.visible(auth.actor)) {
            return Err(NotFound);
        }
        return Ok(saved.batch);
    }
    let keys = policies(tx, auth.workspace, &input.refs).await?;
    if !keys.values().all(|p| p.visible(auth.actor)) {
        return Err(NotFound);
    }
    current(&keys, &input.refs)?;
    connection(tx, auth.workspace, input.target).await?;
    let recipient = approver(tx, auth.workspace, &keys).await?;
    let ctx = context(auth, actor.human, now(tx).await?, Rev::ZERO, Rev::ZERO);
    let (State::Batch { deadline, .. }, _) = vault::step(
        None,
        Event::Request {
            target: input.target,
            minutes: input.minutes,
        },
        ctx,
    )?
    else {
        return Err(Unavailable);
    };
    let id = Id::new_v4();
    sqlx::query(
        "INSERT INTO
            requests(workspace_id,id,kind,requester_id,requester_connection_id,target_id,issue_id,
            state,body,deadline,key_batch_id,sealed_review_digest)
        VALUES($1,$2,'key',$3,$4,$5,$6,'pending',$7,$8,$2,$9)",
    )
    .bind(auth.workspace)
    .bind(id)
    .bind(auth.actor)
    .bind(auth.connection)
    .bind(recipient)
    .bind(input.issue)
    .bind(Json(RequestBody::Key { batch_id: id }))
    .bind(deadline)
    .bind(digest.as_slice())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "INSERT INTO
            key_batches(workspace_id,id,request_id,caller_connection_id,idempotency_key,digest,refs,
            target_connection_id,target_actor_id,issue_id,reason,minutes,deadline,state)
        VALUES($1,$2,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,'pending')",
    )
    .bind(auth.workspace)
    .bind(id)
    .bind(auth.connection)
    .bind(idempotency_key)
    .bind(digest.as_slice())
    .bind(Json(input.refs))
    .bind(input.target.connection)
    .bind(input.target.actor)
    .bind(input.issue)
    .bind(input.reason)
    .bind(i32::from(u16::from(input.minutes)))
    .bind(deadline)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(load_batch(tx, auth.workspace, id).await?.batch)
}

async fn insert_lease(
    tx: &mut Tx<'_>,
    workspace: Id,
    batch: Id,
    parent: Option<Id>,
    refs: &[KeyRef],
    effect: &Effect,
) -> Result<Lease, ErrorCode> {
    let (Effect::Root(State::Lease {
        target, expires_at, ..
    })
    | Effect::Child(State::Lease {
        target, expires_at, ..
    })) = effect
    else {
        return Err(Unavailable);
    };
    let id = Id::new_v4();
    let row = sqlx::query(
        "INSERT INTO
            key_leases(workspace_id,id,batch_id,root_id,target_actor_id,target_connection_id,refs,expires_at)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8) RETURNING *",
    )
        .bind(workspace).bind(id).bind(batch).bind(parent.unwrap_or(id)).bind(target.actor).bind(target.connection)
        .bind(Json(refs)).bind(expires_at).fetch_one(&mut **tx).await.map_err(db)?;
    decode(&row)
}

pub async fn grant(
    tx: &mut Tx<'_>,
    root: &VaultRoot,
    auth: AuthContext,
    input: KeyGrantInput,
) -> Result<KeyGrantOutput, ErrorCode> {
    if !principal(tx, auth).await?.human {
        return Err(Forbidden);
    }
    let ReviewRow {
        batch: b,
        caller,
        digest,
    } = load_batch(tx, auth.workspace, input.id).await?;
    let keys = policies(tx, auth.workspace, &b.refs).await?;
    if !keys.values().all(|p| p.approves(auth.actor)) {
        return Err(Forbidden);
    }
    if b.rev != input.expected {
        return Err(StaleRevision);
    }
    if b.state == BatchState::Expired {
        return Err(Expired);
    }
    if b.state != BatchState::Pending {
        return Err(InvalidTransition);
    }
    if input.decision == Review::Approve {
        if !keys.values().all(|p| p.visible(caller.actor)) {
            return Err(Forbidden);
        }
        if input.target != b.target {
            return Err(TargetMismatch);
        }
        if input.minutes != b.minutes {
            return Err(InvalidInput);
        }
        connection(tx, auth.workspace, caller).await?;
        connection(tx, auth.workspace, b.target).await?;
        current(&keys, &b.refs)?;
        let original = KeyRequestInput {
            refs: b.refs.clone(),
            target: b.target,
            minutes: b.minutes,
            reason: b.reason.clone(),
            issue: b.issue,
        };
        if !matches_digest(root, &original, &digest)? {
            return Err(Forbidden);
        }
    }
    let state = State::Batch {
        state: b.state,
        target: b.target,
        minutes: b.minutes,
        deadline: b.expires_at,
    };
    let event = match input.decision {
        Review::Approve => Event::Approve {
            target: input.target,
            minutes: input.minutes,
        },
        Review::Reject => Event::Reject,
    };
    let (next, effects) = vault::step(
        Some(state),
        event,
        context(auth, true, now(tx).await?, input.expected, b.rev),
    )?;
    let decision = match next {
        State::Batch {
            state: BatchState::Approved,
            ..
        } => "approved",
        State::Batch {
            state: BatchState::Rejected,
            ..
        } => "rejected",
        _ => return Err(InvalidTransition),
    };
    let rows = sqlx::query(
        "UPDATE requests SET state=$3,rev=rev+1,updated_at=clock_timestamp()
        WHERE workspace_id=$1 AND id=$2 AND kind='key' AND state='pending' AND rev=$4 AND
            deadline=$5
        AND deadline>clock_timestamp() AND sealed_review_digest=$6",
    )
    .bind(auth.workspace)
    .bind(b.id)
    .bind(decision)
    .bind(b.rev.get())
    .bind(b.expires_at)
    .bind(digest)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if rows.rows_affected() != 1 {
        return Err(InvalidTransition);
    }
    sqlx::query(
        "UPDATE key_batches SET state=$3,rev=rev+1,updated_at=clock_timestamp() WHERE
            workspace_id=$1 AND id=$2",
    )
    .bind(auth.workspace)
    .bind(b.id)
    .bind(decision)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    for effect in &effects {
        if matches!(effect, Effect::Root(_)) {
            insert_lease(tx, auth.workspace, b.id, None, &b.refs, effect).await?;
        }
    }
    Ok(load_batch(tx, auth.workspace, b.id).await?.batch)
}

// Read immutable refs first so every path can lock collections before leases.
// Reload mutable fields under lock, parents before children.
async fn lock_leases(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
) -> Result<(BTreeMap<Id, Lease>, Policies), ErrorCode> {
    let rows = sqlx::query(
        "SELECT * FROM key_leases WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL",
    )
    .bind(workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if rows.len() != ids.len() {
        return Err(NotFound);
    }
    let mut refs = BTreeMap::new();
    let mut all = ids.to_vec();
    for row in rows {
        let lease = decode(&row)?;
        all.push(lease.root_id);
        for k in lease.refs {
            refs.insert(k.r#ref.clone(), k);
        }
    }
    let keys = policies(tx, workspace, &refs.into_values().collect::<Vec<_>>()).await?;
    let rows = sqlx::query(
        "SELECT * FROM key_leases WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL
        ORDER BY (root_id=id) DESC,id FOR UPDATE",
    )
    .bind(workspace)
    .bind(all)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut leases = BTreeMap::new();
    for row in rows {
        let l = decode(&row)?;
        leases.insert(l.id, l);
    }
    Ok((leases, keys))
}

pub async fn extend(
    tx: &mut Tx<'_>,
    _root: &VaultRoot,
    auth: AuthContext,
    input: KeyExtendInput,
) -> Result<KeyExtendOutput, ErrorCode> {
    if !principal(tx, auth).await?.human {
        return Err(Forbidden);
    }
    let (leases, keys) = lock_leases(tx, auth.workspace, &[input.id]).await?;
    let lease = leases.get(&input.id).ok_or(NotFound)?;
    if !keys.values().all(|p| p.approves(auth.actor)) {
        return Err(Forbidden);
    }
    if lease.id != lease.root_id {
        return Err(InvalidTransition);
    }
    current(&keys, &lease.refs)?;
    connection(tx, auth.workspace, lease.target).await?;
    connection(tx, auth.workspace, input.target).await?;
    let mut ctx = context(auth, true, now(tx).await?, input.expected, lease.rev);
    let event = match (input.target == lease.target, input.minutes) {
        (true, Some(minutes)) => Event::Extend(input.target, minutes),
        (false, None) => {
            ctx.target_already_active = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM key_leases WHERE workspace_id=$1 AND root_id=$2
                AND target_connection_id=$3 AND revoked_at IS NULL AND state='active' AND
                    expires_at>$4)",
            )
            .bind(auth.workspace)
            .bind(lease.id)
            .bind(input.target.connection)
            .bind(ctx.auth.now)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
            Event::Grant(input.target)
        }
        _ => return Err(InvalidInput),
    };
    let (State::Lease { expires_at, .. }, effects) =
        vault::step(Some(lease_state(lease)?), event, ctx)?
    else {
        return Err(Unavailable);
    };
    if let Some(effect) = effects.first() {
        sqlx::query(
            "UPDATE key_leases SET state='expired',rev=rev+1,updated_at=clock_timestamp()
            WHERE workspace_id=$1 AND root_id=$2 AND state='active' AND expires_at<=$3 AND
                id<>root_id",
        )
        .bind(auth.workspace)
        .bind(lease.id)
        .bind(ctx.auth.now)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
        return insert_lease(
            tx,
            auth.workspace,
            lease.batch_id,
            Some(lease.id),
            &lease.refs,
            effect,
        )
        .await;
    }
    let row = sqlx::query(
        "UPDATE key_leases SET expires_at=$3,rev=rev+1,updated_at=clock_timestamp()
        WHERE workspace_id=$1 AND id=$2 RETURNING *",
    )
    .bind(auth.workspace)
    .bind(lease.id)
    .bind(expires_at)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    decode(&row)
}

pub async fn revoke(
    tx: &mut Tx<'_>,
    _root: &VaultRoot,
    auth: AuthContext,
    input: KeyRevokeInput,
) -> Result<KeyRevokeOutput, ErrorCode> {
    if !principal(tx, auth).await?.human {
        return Err(Forbidden);
    }
    let (leases, keys) = lock_leases(tx, auth.workspace, &[input.id]).await?;
    let lease = leases.get(&input.id).ok_or(NotFound)?;
    if !keys
        .values()
        .any(|p| p.owner == auth.actor || p.approves(auth.actor))
    {
        return Err(Forbidden);
    }
    let ctx = context(auth, true, now(tx).await?, input.expected, lease.rev);
    let (_, effects) = vault::step(Some(lease_state(lease)?), Event::Revoke, ctx)?;
    let rows = sqlx::query(
        "UPDATE key_leases SET revoked_at=$3,state='revoked',rev=rev+1,updated_at=$3
        WHERE workspace_id=$1 AND (id=$2 OR ($4 AND root_id=$2)) AND revoked_at IS NULL
            RETURNING *",
    )
    .bind(auth.workspace)
    .bind(lease.id)
    .bind(ctx.auth.now)
    .bind(effects.contains(&Effect::EndChildren))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    decode(
        rows.iter()
            .find(|r| r.get::<Id, _>("id") == lease.id)
            .ok_or(NotFound)?,
    )
}

pub async fn redeem(
    tx: &mut Tx<'_>,
    root: &VaultRoot,
    auth: AuthContext,
    input: KeyRedeemInput,
) -> Result<KeyRedeemOutput, ErrorCode> {
    if !auth.private {
        return Err(Forbidden);
    }
    if !vault::valid_refs(&input.refs)
        || !(1..=100).contains(&input.leases.len())
        || input.leases.iter().collect::<BTreeSet<_>>().len() != input.leases.len()
    {
        return Err(InvalidInput);
    }
    let actor = principal(tx, auth).await?;
    let (leases, keys) = lock_leases(tx, auth.workspace, &input.leases).await?;
    let mut covered = BTreeSet::new();
    let mut until = None;
    for id in &input.leases {
        let lease = leases.get(id).ok_or(NotFound)?;
        if lease.target.actor != auth.actor || lease.target.connection != auth.connection {
            return Err(TargetMismatch);
        }
        current(&keys, &lease.refs)?;
        let parent = leases.get(&lease.root_id).ok_or(Forbidden)?;
        if parent.id != parent.root_id
            || parent.refs != lease.refs
            || parent.batch_id != lease.batch_id
        {
            return Err(Forbidden);
        }
        connection(tx, auth.workspace, parent.target).await?;
        let time = now(tx).await?;
        lease_state(parent)?;
        if parent.expires_at <= time {
            return Err(Expired);
        }
        vault::step(
            Some(lease_state(lease)?),
            Event::Redeem,
            context(auth, actor.human, time, lease.rev, lease.rev),
        )?;
        let expiry = lease.expires_at.min(parent.expires_at);
        until = Some(until.map_or(expiry, |t: Time| t.min(expiry)));
        covered.extend(&lease.refs);
    }
    current(&keys, &input.refs)?;
    if !input.refs.iter().all(|r| covered.contains(r)) {
        return Err(Forbidden);
    }
    let mut values = SecretMap::new();
    for k in input.refs {
        let p = keys.get(&k.r#ref).ok_or(KeyChanged)?;
        let name = k.r#ref.parts().1;
        if values.contains_key(name) {
            return Err(InvalidInput);
        }
        let row = sqlx::query(
            "SELECT key_epoch,salt,wrapping_nonce,wrapped_dek,data_nonce,ciphertext
            FROM secret_versions WHERE workspace_id=$1 AND secret_id=$2 AND version=$3",
        )
        .bind(auth.workspace)
        .bind(p.object)
        .bind(k.version.get())
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(KeyChanged)?;
        let binding = Binding {
            workspace: auth.workspace,
            object: p.object,
            collection: p.collection,
            name,
            version: k.version.get(),
        };
        values.insert(
            name.to_owned(),
            crypto::unseal(root, &binding, &Envelope::read(&row)?)?,
        );
    }
    let stamp = now(tx).await?;
    if Some(stamp) >= until {
        return Err(Expired);
    }
    sqlx::query(
        "UPDATE key_leases SET used_at=$3,updated_at=$3 WHERE workspace_id=$1 AND id=ANY($2)",
    )
    .bind(auth.workspace)
    .bind(input.leases)
    .bind(stamp)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(values)
}
