//! The deployment root against what is stored under it: the check before the server
//! starts, and the command that seals everything again so an old root can go.
use crate::set_scope;
use sqlx::{PgPool, Row};
use zack_core::Tx;
use zack_proto::{ErrorCode, Id};
use zack_vault::{
    VaultRoot,
    crypto::{Binding, Envelope, unseal},
};

/// Every envelope that can still be opened. Expired one-use values cannot, and the
/// sweep erases them. The bindings are those the vault seals with.
const LIVE: &str = "
    SELECT v.created_at,s.collection_id,v.secret_id AS object,s.name,v.version,
           v.key_epoch,v.salt,v.wrapping_nonce,v.wrapped_dek,v.data_nonce,v.ciphertext
    FROM secret_versions v JOIN secrets s ON s.workspace_id=v.workspace_id AND s.id=v.secret_id
    WHERE v.workspace_id=$1
    UNION ALL
    SELECT created_at,request_id,id,recipient_connection_id::text,1::bigint,
           key_epoch,salt,wrapping_nonce,wrapped_dek,data_nonce,ciphertext
    FROM one_use_secrets
    WHERE workspace_id=$1 AND wrapped_dek IS NOT NULL AND expires_at>clock_timestamp()
    UNION ALL
    SELECT created_at,id,id,external_account_id,1::bigint,slack_epoch,slack_envelope[1],slack_envelope[2],
           slack_envelope[3],slack_envelope[4],slack_envelope[5]
    FROM connectors WHERE workspace_id=$1 AND slack_epoch IS NOT NULL
    UNION ALL
    SELECT created_at,id,id,app_id::text,1::bigint,key_epoch,envelope[1],envelope[2],envelope[3],envelope[4],envelope[5]
    FROM github_apps WHERE workspace_id=$1 AND envelope IS NOT NULL";

fn lost(error: sqlx::Error) -> String {
    tracing::error!(%error, "database");
    "the stored vault values could not be checked".into()
}
fn failed(_: ErrorCode) -> String {
    "the stored vault values could not be checked".into()
}

/// The named workspace, or all of them. Row security hides the list from most logins,
/// so nothing found is only fine while nothing is stored either.
async fn workspaces(pool: &PgPool, named: Option<Id>) -> Result<Vec<Id>, String> {
    let mut tx = pool.begin().await.map_err(lost)?;
    set_scope(&mut tx, named.unwrap_or_default(), Id::nil())
        .await
        .map_err(failed)?;
    let found: Vec<Id> =
        sqlx::query_scalar("SELECT id FROM workspaces WHERE $1::uuid IS NULL OR id=$1 ORDER BY id")
            .bind(named)
            .fetch_all(&mut *tx)
            .await
            .map_err(lost)?;
    if found.is_empty() {
        let stored: bool = sqlx::query_scalar(
            "SELECT pg_relation_size('secret_versions')+pg_relation_size('one_use_secrets')>0",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(lost)?;
        if stored {
            return Err(
                "ZACK_WORKSPACE_ID must name the workspace whose vault values this server opens"
                    .into(),
            );
        }
    }
    Ok(found)
}

/// Whether `root` covers every epoch in use and really is the key it is configured as.
/// Errors name epochs and nothing else.
async fn covered(tx: &mut Tx<'_>, root: &VaultRoot, workspace: Id) -> Result<(), String> {
    let epochs: Vec<i64> = sqlx::query_scalar(&format!(
        "SELECT DISTINCT key_epoch FROM ({LIVE}) live ORDER BY key_epoch"
    ))
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(lost)?;
    let known = |epoch: i64| {
        u64::try_from(epoch)
            .is_ok_and(|e| e == root.epoch() || root.previous_keys.iter().any(|(p, _)| *p == e))
    };
    for epoch in &epochs {
        if !known(*epoch) {
            return Err(format!(
                "stored vault values still need the root key of epoch {epoch}, which is not configured"
            ));
        }
    }
    // The number alone would also accept another key under the same epoch. A few values
    // tell them apart, and one damaged row does not keep the server down.
    for epoch in epochs {
        let rows = sqlx::query(&format!(
            "SELECT * FROM ({LIVE}) live WHERE key_epoch=$2 ORDER BY created_at DESC,object LIMIT 3"
        ))
        .bind(workspace)
        .bind(epoch)
        .fetch_all(&mut **tx)
        .await
        .map_err(lost)?;
        let opens = rows.iter().any(|row| {
            let binding = Binding {
                workspace,
                collection: row.get("collection_id"),
                object: row.get("object"),
                name: row.get("name"),
                version: row.get("version"),
            };
            let envelope = Envelope {
                epoch,
                salt: row.get("salt"),
                wrapping_nonce: row.get("wrapping_nonce"),
                wrapped_dek: row.get("wrapped_dek"),
                data_nonce: row.get("data_nonce"),
                ciphertext: row.get("ciphertext"),
            };
            unseal(root, &binding, &envelope).is_ok()
        });
        if !opens && !rows.is_empty() {
            return Err(format!(
                "the root key configured for epoch {epoch} does not open the vault values stored under it"
            ));
        }
    }
    Ok(())
}

/// Refuses a root that would leave stored values unreadable. Runs before the server
/// listens, so nobody retires a key by accident that something still depends on.
pub async fn check_root(
    pool: &PgPool,
    root: &VaultRoot,
    workspace: Option<Id>,
) -> Result<(), String> {
    for id in workspaces(pool, workspace).await? {
        let mut tx = pool.begin().await.map_err(lost)?;
        set_scope(&mut tx, id, Id::nil()).await.map_err(failed)?;
        covered(&mut tx, root, id).await?;
    }
    Ok(())
}

/// Seals everything stored under the previous root again under the current one, in one
/// transaction, and returns the number of rows. Commits only once the current root alone
/// covers all of them.
pub async fn rewrap(pool: &PgPool, root: &VaultRoot, workspace: Option<Id>) -> Result<u64, String> {
    let Some((epoch, key)) = root.previous_keys.first() else {
        return Err("missing ZACK_PREVIOUS_REQUEST_SECRET_KEY, the key to replace".into());
    };
    let old = VaultRoot::new(*epoch, *key);
    let new = VaultRoot::new(root.epoch(), *root.key_bytes());
    let found = workspaces(pool, workspace).await?;
    let [id] = found[..] else {
        return Err("ZACK_WORKSPACE_ID must name the workspace to rewrap".into());
    };
    let mut tx = pool.begin().await.map_err(lost)?;
    set_scope(&mut tx, id, Id::nil()).await.map_err(failed)?;
    // Every write takes this lock, so none can add a value under the old root meanwhile.
    sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(lost)?;
    covered(&mut tx, root, id).await?;
    let count = zack_vault::rewrap_root(&mut tx, &old, &new, id)
        .await
        .map_err(|_| "a stored value could not be sealed again, so nothing was changed")?;
    let count = count
        + crate::slack::rewrap(&mut tx, id, &old, &new)
            .await
            .map_err(failed)?
        + crate::github::rewrap(&mut tx, id, &old, &new)
            .await
            .map_err(failed)?;
    covered(&mut tx, &new, id).await?;
    tx.commit().await.map_err(lost)?;
    Ok(count)
}
