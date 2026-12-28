use sqlx::PgPool;
use zack_core::Principal;
use zack_proto::{EntityKind, Id};

/// A fresh workspace with Ada as its owner and one connection of hers.
pub async fn workspace(admin: &PgPool) -> Principal {
    let mut tx = admin.begin().await.unwrap();
    let workspace: Id = sqlx::query_scalar(
        "INSERT INTO workspaces(slug) VALUES('test-'||gen_random_uuid()) RETURNING id",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let actor: Id = sqlx::query_scalar(
        "INSERT INTO actors(workspace_id,name,handle,kind,role,verified_email)
         VALUES($1,'Ada','ada','human','owner','ada@example.test') RETURNING id",
    )
    .bind(workspace)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let connection: Id = sqlx::query_scalar(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key)
         VALUES($1,$2,'test','test','') RETURNING id",
    )
    .bind(workspace)
    .bind(actor)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    zack_memory::index::refresh(&mut tx, workspace, EntityKind::Actor, actor)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Principal {
        workspace,
        actor,
        connection,
        private: true,
    }
}
