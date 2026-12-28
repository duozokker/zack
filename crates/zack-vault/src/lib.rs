pub mod crypto;
pub mod leases;
pub mod one_use;
pub mod ssh;
pub mod store;
pub mod v1_compat;
pub use one_use::purge_expired_one_use;
pub use store::rewrap_root;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;
use zeroize::{Zeroize, ZeroizeOnDrop};
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct VaultRoot {
    epoch: u64,
    key: [u8; 32],
    pub previous_keys: Vec<(u64, [u8; 32])>,
}
impl VaultRoot {
    pub fn new(epoch: u64, key: [u8; 32]) -> Self {
        Self {
            epoch,
            key,
            previous_keys: Vec::new(),
        }
    }
    /// Bootstrap epochs 1 and 2. Once epoch 1 is retired, keep using epoch 2
    /// via `new` rather than resetting the current epoch to 1.
    pub fn from_env_keys(current_b64: &str, previous_b64: Option<&str>) -> Result<Self, ErrorCode> {
        fn decode(text: &str) -> Result<zeroize::Zeroizing<[u8; 32]>, ErrorCode> {
            use base64::{
                Engine,
                engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD},
            };
            let text = text.trim();
            let text = text.strip_suffix('=').unwrap_or(text);
            let mut key = zeroize::Zeroizing::new([0; 32]);
            let len = STANDARD_NO_PAD
                .decode_slice(text, key.as_mut())
                .or_else(|_| URL_SAFE_NO_PAD.decode_slice(text, key.as_mut()))
                .map_err(|_| ErrorCode::InvalidInput)?;
            if len != key.len() {
                return Err(ErrorCode::InvalidInput);
            }
            Ok(key)
        }
        let current = decode(current_b64)?;
        let mut root = Self::new(1, *current);
        if let Some(previous) = previous_b64 {
            let previous = decode(previous)?;
            if previous == current {
                return Err(ErrorCode::InvalidInput);
            }
            root.epoch = 2;
            root.previous_keys.push((1, *previous));
        }
        Ok(root)
    }
    pub fn key_bytes(&self) -> &[u8; 32] {
        &self.key
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
}

use zack_proto::{AuthContext, ErrorCode, Target};
fn db(_: sqlx::Error) -> ErrorCode {
    ErrorCode::Unavailable
}

struct Principal {
    human: bool,
    admin: bool,
    /// Owns the workspace.
    owner: bool,
    /// The person behind it: itself, or whoever owns the agent.
    person: zack_proto::Id,
}

async fn principal(tx: &mut Tx<'_>, auth: AuthContext) -> Result<Principal, ErrorCode> {
    connection(
        tx,
        auth.workspace,
        Target {
            actor: auth.actor,
            connection: auth.connection,
        },
    )
    .await
}

async fn connection(
    tx: &mut Tx<'_>,
    workspace: zack_proto::Id,
    target: Target,
) -> Result<Principal, ErrorCode> {
    check_connection(tx, workspace, target, true).await
}

async fn read_principal(tx: &mut Tx<'_>, auth: AuthContext) -> Result<(), ErrorCode> {
    check_connection(
        tx,
        auth.workspace,
        Target {
            actor: auth.actor,
            connection: auth.connection,
        },
        false,
    )
    .await?;
    Ok(())
}

async fn check_connection(
    tx: &mut Tx<'_>,
    workspace: zack_proto::Id,
    target: Target,
    lock: bool,
) -> Result<Principal, ErrorCode> {
    let sql =
        "SELECT a.kind='human',a.role IN ('owner','admin'),a.kind='human' AND a.role='owner',o.id
        FROM connections c JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
        JOIN actors o ON o.workspace_id=a.workspace_id
          AND o.id=CASE WHEN a.kind='human' THEN a.id ELSE a.owner_id END
        WHERE c.workspace_id=$1 AND c.id=$2 AND a.id=$3
          AND o.enabled AND o.archived_at IS NULL AND a.enabled AND a.archived_at IS NULL
          AND c.archived_at IS NULL AND c.revoked_at IS NULL";
    let locked;
    let query = if lock {
        locked = format!("{sql} FOR SHARE OF a,c,o");
        &locked
    } else {
        sql
    };
    let (human, admin, owner, person) = sqlx::query_as(query)
        .bind(workspace)
        .bind(target.connection)
        .bind(target.actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(ErrorCode::TargetMismatch)?;
    Ok(Principal {
        human,
        admin,
        owner,
        person,
    })
}

async fn now(tx: &mut Tx<'_>) -> Result<zack_proto::Time, ErrorCode> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}
