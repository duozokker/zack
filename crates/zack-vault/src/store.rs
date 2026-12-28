use crate::{
    Tx, VaultRoot,
    crypto::{self, Binding},
    db, leases, principal,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::hmac;
use sqlx::{Row, postgres::PgRow, types::Json};
use std::collections::BTreeMap;
use zack_proto::{ErrorCode::*, *};

fn meta(row: &PgRow) -> Result<KeyMeta, ErrorCode> {
    Ok(KeyMeta {
        key_ref: KeyRef {
            r#ref: row.get::<&str, _>("path").parse()?,
            version: Rev::new(row.get("current_version"))?,
        },
        updated_at: row.get("updated_at"),
    })
}

pub async fn list(
    tx: &mut Tx<'_>,
    root: &VaultRoot,
    auth: AuthContext,
    input: KeyListInput,
) -> Result<KeyListOutput, ErrorCode> {
    crate::read_principal(tx, auth).await?;
    let limit = input.limit.unwrap_or(25);
    if !(1..=100).contains(&limit) {
        return Err(InvalidInput);
    }
    let cursor_key = crypto::mac_key(root.key_bytes(), b"key.list")?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, cursor_key.as_ref());
    let payload = |id: Id| {
        serde_json::to_vec(&(
            "key.list",
            auth.workspace,
            auth.actor,
            auth.connection,
            &input.collection,
            &input.query,
            id,
        ))
        .map_err(|_| Unavailable)
    };
    let after = if let Some(cursor) = &input.cursor {
        let bytes = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| CursorExpired)?;
        if bytes.len() != 48 {
            return Err(CursorExpired);
        }
        let id = Id::from_slice(&bytes[..16]).map_err(|_| CursorExpired)?;
        hmac::verify(&key, &payload(id)?, &bytes[16..]).map_err(|_| CursorExpired)?;
        Some(id)
    } else {
        None
    };
    let rows = sqlx::query(
        "WITH visible AS (
        SELECT c.*, count(*) OVER () AS total FROM key_collections c
        WHERE workspace_id=$1 AND archived_at IS NULL
          AND ($2=owner_id OR $2=ANY(visible_to||writers||approvers))
          AND ($3::text IS NULL OR slug=$3)
          AND ($4::text IS NULL OR strpos(lower(slug||' '||purpose),lower($4))>0
            OR EXISTS (SELECT FROM secrets s WHERE s.workspace_id=$1 AND s.collection_id=c.id
              AND s.archived_at IS NULL AND strpos(lower(c.slug||'/'||s.name),lower($4))>0)))
        SELECT * FROM visible WHERE ($5::uuid IS NULL OR id>$5) ORDER BY id LIMIT $6",
    )
    .bind(auth.workspace)
    .bind(auth.actor)
    .bind(&input.collection)
    .bind(&input.query)
    .bind(after)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let total_count = rows
        .first()
        .map_or(0, |r| r.get::<i64, _>("total"))
        .try_into()
        .map_err(|_| Unavailable)?;
    let more = rows.len() > limit as usize;
    let mut items = BTreeMap::new();
    for row in rows.iter().take(limit as usize) {
        let id = row.get("id");
        items.insert(
            id,
            Collection {
                id,
                rev: Rev::new(row.get("rev"))?,
                slug: row.get("slug"),
                purpose: row.get("purpose"),
                owner: row.get("owner_id"),
                visible_to: row.get("visible_to"),
                writers: row.get("writers"),
                approvers: row.get("approvers"),
                keys: vec![],
                leases: vec![],
            },
        );
    }
    let cursor = if more {
        let id = *items.last_key_value().ok_or(Unavailable)?.0;
        Some(
            URL_SAFE_NO_PAD.encode(
                [
                    id.as_bytes().as_slice(),
                    hmac::sign(&key, &payload(id)?).as_ref(),
                ]
                .concat(),
            ),
        )
    } else {
        None
    };
    if !items.is_empty() {
        let ids: Vec<_> = items.keys().copied().collect();
        let rows = sqlx::query(
            "SELECT s.collection_id,c.slug||'/'||s.name AS path,s.current_version,s.updated_at
            FROM secrets s JOIN key_collections c ON c.workspace_id=s.workspace_id AND
                c.id=s.collection_id
            WHERE s.workspace_id=$1 AND s.collection_id=ANY($2) AND s.archived_at IS NULL
                ORDER BY s.name",
        )
        .bind(auth.workspace)
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        for row in rows {
            items
                .get_mut(&row.get::<Id, _>("collection_id"))
                .ok_or(Unavailable)?
                .keys
                .push(meta(&row)?);
        }
        let rows = sqlx::query(
            "SELECT l.* FROM key_leases l JOIN key_leases r ON r.workspace_id=l.workspace_id
                AND r.id=l.root_id
            WHERE l.workspace_id=$1 AND l.state='active' AND l.revoked_at IS NULL AND
                l.archived_at IS NULL
              AND r.state='active' AND r.revoked_at IS NULL AND r.archived_at IS NULL
              AND least(l.expires_at,r.expires_at)>clock_timestamp()
              AND NOT EXISTS (SELECT FROM jsonb_array_elements(l.refs) k
                WHERE NOT EXISTS (SELECT FROM key_collections c WHERE c.workspace_id=$1
                  AND c.slug=split_part(k->>'ref','/',1) AND c.archived_at IS NULL
                  AND ($2=c.owner_id OR $2=ANY(c.visible_to||c.writers||c.approvers))))
              AND EXISTS (SELECT FROM jsonb_array_elements(l.refs) k JOIN key_collections c
                ON c.workspace_id=$1 AND c.slug=split_part(k->>'ref','/',1) WHERE
                    c.id=ANY($3))
            ORDER BY l.id",
        )
        .bind(auth.workspace)
        .bind(auth.actor)
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        for row in rows {
            let lease = leases::decode(&row)?;
            for item in items
                .values_mut()
                .filter(|c| lease.refs.iter().any(|k| k.r#ref.parts().0 == c.slug))
            {
                item.leases.push(lease.clone());
            }
        }
    }
    Ok(List {
        items: items.into_values().collect(),
        cursor,
        total_count,
    })
}

pub async fn get(
    tx: &mut Tx<'_>,
    _root: &VaultRoot,
    auth: AuthContext,
    input: KeyGetInput,
) -> Result<KeyGetOutput, ErrorCode> {
    crate::read_principal(tx, auth).await?;
    let (slug, name) = input.r#ref.parts();
    let row = sqlx::query(
        "SELECT c.slug||'/'||s.name AS path,s.current_version,s.updated_at
        FROM key_collections c JOIN secrets s ON s.workspace_id=c.workspace_id AND
            s.collection_id=c.id
        WHERE c.workspace_id=$1 AND c.slug=$2 AND s.name=$3 AND c.archived_at IS NULL AND
            s.archived_at IS NULL
        AND ($4=c.owner_id OR $4=ANY(c.visible_to||c.writers||c.approvers))",
    )
    .bind(auth.workspace)
    .bind(slug)
    .bind(name)
    .bind(auth.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    meta(&row)
}

/// Whether the person `$2` decides about the collection `c` of the workspace `$1`, for every query
/// that has to know. The one it belongs to does: its owner, or whose agent owns it.
///
/// Once that person is gone, somebody who approves its keys may take it over, and somebody who
/// only writes may do so when nobody is left who approves. So nobody gets more than they had. To
/// own the workspace is no reason, and one without such a person stays closed.
pub const MAY_CHANGE: &str = "coalesce((SELECT CASE WHEN p.id IS NOT NULL THEN p.id=$2
      ELSE EXISTS(SELECT FROM actors me WHERE me.workspace_id=$1 AND me.id=$2 AND me.kind='human'
          AND me.enabled AND me.archived_at IS NULL)
        AND ($2=ANY(c.approvers) OR $2=ANY(c.writers) AND NOT EXISTS(SELECT FROM actors a
          WHERE a.workspace_id=$1 AND a.id=ANY(c.approvers) AND a.kind='human' AND a.enabled
            AND a.archived_at IS NULL)) END
    FROM actors o LEFT JOIN actors p ON p.workspace_id=o.workspace_id
      AND p.id=CASE WHEN o.kind='human' THEN o.id ELSE o.owner_id END
      AND p.kind='human' AND p.enabled AND p.archived_at IS NULL
    WHERE o.workspace_id=$1 AND o.id=c.owner_id),false)";

/// Makes a collection or changes who may do what with its keys.
///
/// A collection belongs to a person, and only a person decides about it. An agent may make one
/// for its own person, who then approves, names nobody else in it and changes none.
pub async fn collection(
    tx: &mut Tx<'_>,
    root: &VaultRoot,
    auth: AuthContext,
    mut input: KeyCollectionInput,
) -> Result<KeyCollectionOutput, ErrorCode> {
    let caller = principal(tx, auth).await?;
    if !caller.human {
        // Whoever may write replaces what the person stores there later, so the person adds them.
        let mut named = input.visible_to.iter().chain(&input.writers);
        if input.expected != Rev::ZERO
            || named.any(|id| *id != caller.person && *id != auth.actor)
            || input.approvers.iter().any(|id| *id != caller.person)
        {
            return Err(Forbidden);
        }
        input.approvers = vec![caller.person];
        // It goes on adding keys to what it made.
        if !input.writers.contains(&auth.actor) {
            input.writers.push(auth.actor);
        }
    }
    format!("{}/X", input.slug).parse::<KeyName>()?;
    let members: Vec<Id> = input
        .visible_to
        .iter()
        .chain(&input.writers)
        .chain(&input.approvers)
        .copied()
        .collect();
    let valid: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM unnest($2::uuid[]) m
        WHERE NOT EXISTS(SELECT FROM actors a WHERE a.workspace_id=$1 AND a.id=m AND
            a.archived_at IS NULL))",
    )
    .bind(auth.workspace)
    .bind(&members)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if !valid {
        return Err(InvalidInput);
    }
    let removed = if input.expected == Rev::ZERO {
        Vec::new()
    } else {
        let row = sqlx::query(&format!(
            "SELECT slug,rev,owner_id||visible_to||writers||approvers AS members,{MAY_CHANGE} AS decides
            FROM key_collections c WHERE workspace_id=$1 AND id=$3 AND archived_at IS NULL FOR UPDATE"
        ))
        .bind(auth.workspace)
        .bind(auth.actor)
        .bind(input.id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
        if !row.get::<bool, _>("decides") {
            return Err(Forbidden);
        }
        if row.get::<i64, _>("rev") != input.expected.get() {
            return Err(StaleRevision);
        }
        if row.get::<&str, _>("slug") != input.slug {
            return Err(InvalidInput);
        }
        row.get::<Vec<Id>, _>("members")
            .into_iter()
            .filter(|id| *id != auth.actor && !members.contains(id))
            .collect()
    };
    let query = if input.expected == Rev::ZERO {
        "INSERT INTO key_collections(workspace_id,id,slug,owner_id,purpose,visible_to,writers,approvers)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING"
    } else {
        "UPDATE key_collections SET owner_id=$4,purpose=$5,visible_to=$6,writers=$7,approvers=$8,rev=rev+1,updated_at=clock_timestamp()
        WHERE workspace_id=$1 AND id=$2 AND slug=$3 AND archived_at IS NULL AND rev=$9"
    };
    let mut q = sqlx::query(query)
        .bind(auth.workspace)
        .bind(input.id)
        .bind(&input.slug)
        .bind(caller.person)
        .bind(input.purpose)
        .bind(input.visible_to)
        .bind(input.writers)
        .bind(input.approvers);
    if input.expected != Rev::ZERO {
        q = q.bind(input.expected.get());
    }
    if q.execute(&mut **tx).await.map_err(db)?.rows_affected() != 1 {
        return Err(StaleRevision);
    }
    if !removed.is_empty() {
        // Loss of access terminates the affected target, including descendants of a root.
        sqlx::query(
            "WITH lost AS (
            SELECT id FROM key_leases l WHERE workspace_id=$1 AND target_actor_id=ANY($2)
              AND state='active' AND EXISTS (SELECT FROM jsonb_array_elements(l.refs) k
                WHERE split_part(k->>'ref','/',1)=$3))
            UPDATE key_leases SET
                state='revoked',revoked_at=clock_timestamp(),updated_at=clock_timestamp(),rev=rev+1
            WHERE workspace_id=$1 AND state='active' AND (id IN (SELECT id FROM lost) OR
                root_id IN (SELECT id FROM lost))",
        )
        .bind(auth.workspace)
        .bind(removed)
        .bind(&input.slug)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    list(
        tx,
        root,
        auth,
        KeyListInput {
            collection: Some(input.slug),
            query: None,
            limit: None,
            cursor: None,
        },
    )
    .await?
    .items
    .pop()
    .ok_or(NotFound)
}

/// Stores a key. An agent only adds new ones: what is there was saved to be used as it is, and
/// whoever replaces it decides what everybody else gets.
pub async fn set(
    tx: &mut Tx<'_>,
    root: &VaultRoot,
    auth: AuthContext,
    input: KeySetInput,
) -> Result<KeySetOutput, ErrorCode> {
    if !auth.private {
        return Err(Forbidden);
    }
    let caller = principal(tx, auth).await?;
    let (slug, name) = input.r#ref.parts();
    let collection = sqlx::query_scalar(
        "SELECT id FROM key_collections WHERE workspace_id=$1 AND slug=$2 AND archived_at IS
            NULL
        AND (owner_id=$3 OR $3=ANY(writers)) FOR UPDATE",
    )
    .bind(auth.workspace)
    .bind(slug)
    .bind(auth.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(Forbidden)?;
    let current: Option<(Id, i64)> = sqlx::query_as(
        "SELECT id,current_version FROM secrets WHERE workspace_id=$1 AND collection_id=$2 AND
            name=$3 AND archived_at IS NULL FOR UPDATE",
    )
    .bind(auth.workspace)
    .bind(collection)
    .bind(name)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    if !caller.human && (current.is_some() || input.expected != Rev::ZERO) {
        return Err(Forbidden);
    }
    let (object, version) = current.unwrap_or_else(|| (Id::new_v4(), 0));
    if input.expected.get() != version {
        return Err(StaleRevision);
    }
    let next = version.checked_add(1).ok_or(InvalidInput)?;
    let env = crypto::seal(
        root,
        &Binding {
            workspace: auth.workspace,
            collection,
            object,
            name,
            version: next,
        },
        &input.value,
    )?;
    if version == 0 {
        sqlx::query(
            "INSERT INTO secrets(workspace_id,id,collection_id,name,current_version)
                VALUES($1,$2,$3,$4,1)",
        )
        .bind(auth.workspace)
        .bind(object)
        .bind(collection)
        .bind(name)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    } else {
        sqlx::query(
            "UPDATE secrets SET current_version=$3,rev=rev+1,updated_at=clock_timestamp() WHERE
                workspace_id=$1 AND id=$2",
        )
        .bind(auth.workspace)
        .bind(object)
        .bind(next)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
        let old = KeyRef {
            r#ref: input.r#ref.clone(),
            version: input.expected,
        };
        sqlx::query(
            "UPDATE key_leases SET
                state='revoked',revoked_at=clock_timestamp(),updated_at=clock_timestamp(),rev=rev+1
            WHERE workspace_id=$1 AND state='active' AND revoked_at IS NULL AND refs @>
                $2::jsonb",
        )
        .bind(auth.workspace)
        .bind(Json([old]))
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    }
    sqlx::query(
        "INSERT INTO
            secret_versions(workspace_id,secret_id,version,key_epoch,salt,wrapping_nonce,wrapped_dek,data_nonce,ciphertext)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
        .bind(auth.workspace).bind(object).bind(next).bind(env.epoch).bind(env.salt).bind(env.wrapping_nonce)
        .bind(env.wrapped_dek).bind(env.data_nonce).bind(env.ciphertext).execute(&mut **tx).await.map_err(db)?;
    Ok(KeyRef {
        r#ref: input.r#ref,
        version: Rev::new(next)?,
    })
}

/// Rotate one workspace in the caller's scoped transaction. Switch writers
/// to the new epoch first. Reruns authenticate rows already on that epoch.
/// A failed verification rolls back the entire rotation to a savepoint.
pub async fn rewrap_root(
    tx: &mut Tx<'_>,
    old_root: &VaultRoot,
    new_root: &VaultRoot,
    workspace: Id,
) -> Result<u64, ErrorCode> {
    use sqlx::Acquire;

    let epoch = i64::try_from(new_root.epoch()).map_err(|_| InvalidInput)?;
    if new_root.epoch() <= old_root.epoch() || new_root.key_bytes() == old_root.key_bytes() {
        return Err(InvalidInput);
    }
    let mut rotation = tx.begin().await.map_err(db)?;
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(workspace)
        .fetch_optional(&mut *rotation)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
    crate::one_use::purge_expired(&mut rotation, workspace, None).await?;

    let mut count = 0;
    // Keep at most one page of wrapping metadata in memory. Payloads never
    // leave Postgres. Use the same bindings as set and store_one_use.
    const VERSIONS: (&str, &str) = (
        "SELECT v.id,v.secret_id AS object,s.collection_id,s.name,v.version,
                v.key_epoch,v.salt,v.wrapping_nonce,v.wrapped_dek
         FROM secret_versions v JOIN secrets s ON s.workspace_id=v.workspace_id AND s.id=v.secret_id
         WHERE v.workspace_id=$1 AND ($2::uuid IS NULL OR v.id>$2)
         ORDER BY v.id LIMIT 256 FOR UPDATE OF v",
        "UPDATE secret_versions SET key_epoch=$3,salt=$4,wrapping_nonce=$5,wrapped_dek=$6
         WHERE workspace_id=$1 AND id=$2 RETURNING key_epoch,salt,wrapping_nonce,wrapped_dek",
    );
    const ONE_USE: (&str, &str) = (
        "SELECT id,id AS object,request_id AS collection_id,recipient_connection_id::text AS name,
                1::bigint AS version,key_epoch,salt,wrapping_nonce,wrapped_dek
         FROM one_use_secrets
         WHERE workspace_id=$1 AND ($2::uuid IS NULL OR id>$2) AND wrapped_dek IS NOT NULL
         ORDER BY id LIMIT 256 FOR UPDATE",
        "UPDATE one_use_secrets SET key_epoch=$3,salt=$4,wrapping_nonce=$5,wrapped_dek=$6
         WHERE workspace_id=$1 AND id=$2 RETURNING key_epoch,salt,wrapping_nonce,wrapped_dek",
    );
    for (select, update) in [VERSIONS, ONE_USE] {
        let mut after: Option<Id> = None;
        loop {
            let rows = sqlx::query(select)
                .bind(workspace)
                .bind(after)
                .fetch_all(&mut *rotation)
                .await
                .map_err(db)?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let id: Id = row.get("id");
                after = Some(id);
                let binding = Binding {
                    workspace,
                    collection: row.get("collection_id"),
                    object: row.get("object"),
                    name: row.get("name"),
                    version: row.get("version"),
                };
                if row.get::<i64, _>("key_epoch") == epoch {
                    binding.read_dek(new_root, &row)?;
                    continue;
                }
                let dek = binding.read_dek(old_root, &row)?;
                let wrapped = binding.wrap(new_root, &dek)?;
                let stored = sqlx::query(update)
                    .bind(workspace)
                    .bind(id)
                    .bind(wrapped.epoch)
                    .bind(wrapped.salt.as_slice())
                    .bind(wrapped.nonce.as_slice())
                    .bind(wrapped.bytes)
                    .fetch_one(&mut *rotation)
                    .await
                    .map_err(db)?;
                if stored.get::<i64, _>("key_epoch") != epoch
                    || binding.read_dek(new_root, &stored)? != dek
                {
                    return Err(Forbidden);
                }
                count += 1;
            }
        }
    }
    rotation.commit().await.map_err(db)?;
    Ok(count)
}
