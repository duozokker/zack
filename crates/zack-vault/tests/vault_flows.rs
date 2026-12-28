use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Duration;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::task::JoinSet;
use uuid::Uuid;
use zack_proto::{ErrorCode::*, *};
use zack_vault::{
    Tx, VaultRoot,
    crypto::{self, Binding},
    leases, one_use, ssh, store,
};

const CANARY: &str = "CANARY_ZACK_SECRET_9948271";
const IDEM: &str = "vault-test-00000001";

fn clean(text: String) {
    assert!(!text.contains(CANARY), "secret leaked")
}
fn secret() -> Secret {
    Secret::new(CANARY.into()).unwrap()
}
fn root() -> VaultRoot {
    VaultRoot::new(1, [42; 32])
}
fn target(a: AuthContext) -> Target {
    Target {
        actor: a.actor,
        connection: a.connection,
    }
}

#[test]
fn envelope_binding_epochs_and_tampering() {
    let mut b = Binding {
        workspace: Id::new_v4(),
        collection: Id::new_v4(),
        object: Id::new_v4(),
        name: "TOKEN",
        version: 1,
    };
    let mut env = crypto::seal(&root(), &b, &secret()).unwrap();
    let other = crypto::seal(&root(), &b, &secret()).unwrap();
    assert_ne!(env.salt, other.salt);
    assert_ne!(env.wrapped_dek, other.wrapped_dek);
    assert_ne!(env.ciphertext, other.ciphertext);
    let mut next = VaultRoot::new(2, [8; 32]);
    assert_eq!(crypto::unseal(&next, &b, &env).unwrap_err(), Unavailable);
    next.previous_keys.push((1, [42; 32]));
    for r in [&root(), &next] {
        let s = crypto::unseal(r, &b, &env).unwrap();
        assert!(s.expose() == CANARY);
        clean(format!("{s:?}"));
    }
    b.name = "OTHER";
    assert_eq!(crypto::unseal(&next, &b, &env).unwrap_err(), Forbidden);
    b.name = "TOKEN";
    env.ciphertext[0] ^= 1;
    assert_eq!(crypto::unseal(&next, &b, &env).unwrap_err(), Forbidden);
    env.ciphertext[0] ^= 1;
    env.wrapped_dek[0] ^= 1;
    assert_eq!(crypto::unseal(&next, &b, &env).unwrap_err(), Forbidden);
}

struct Env {
    pool: PgPool,
    owner: AuthContext,
    agent: AuthContext,
    other: AuthContext,
    admin: AuthContext,
    key: KeyRef,
}

async fn begin(pool: &PgPool, a: AuthContext) -> Tx<'static> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true)",
    )
    .bind(a.workspace.to_string())
    .bind(a.actor.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx
}
fn create(slug: &str, visible: Id, approver: Id) -> KeyCollectionInput {
    KeyCollectionInput {
        id: Id::new_v4(),
        slug: slug.into(),
        expected: Rev::ZERO,
        purpose: "Deployment".into(),
        visible_to: vec![visible],
        writers: vec![],
        approvers: vec![approver],
    }
}
fn set_input(path: &str, version: u32) -> KeySetInput {
    KeySetInput {
        r#ref: path.parse().unwrap(),
        expected: version.into(),
        value: secret(),
    }
}
fn list_input() -> KeyListInput {
    KeyListInput {
        collection: None,
        query: None,
        limit: None,
        cursor: None,
    }
}
impl Env {
    async fn new() -> Self {
        let pool = PgPoolOptions::new()
            .max_connections(16)
            .connect(&std::env::var("DATABASE_URL").expect("live DATABASE_URL"))
            .await
            .unwrap();
        let workspace = Uuid::new_v4();
        let auth = || AuthContext {
            workspace,
            actor: Id::new_v4(),
            connection: Id::new_v4(),
            private: true,
        };
        let owner = auth();
        let agent = auth();
        let admin = auth();
        let other = AuthContext {
            connection: Id::new_v4(),
            ..agent
        };
        let mut tx = begin(&pool, owner).await;
        sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,$2)")
            .bind(workspace)
            .bind(workspace.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        for (a, kind, role, who) in [
            (owner, "human", "owner", None),
            (agent, "agent", "member", Some(owner.actor)),
            (admin, "human", "admin", None),
        ] {
            sqlx::query(
                "INSERT INTO actors(workspace_id,id,name,handle,kind,role,owner_id)
                    VALUES($1,$2,$3,$3,$4,$5,$6)",
            )
            .bind(workspace)
            .bind(a.actor)
            .bind(role)
            .bind(kind)
            .bind(role)
            .bind(who)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        for a in [owner, agent, other, admin] {
            sqlx::query(
                "INSERT INTO
                    connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key)
                VALUES($1,$2,$3,'test','cli',$4)",
            )
            .bind(workspace)
            .bind(a.connection)
            .bind(a.actor)
            .bind(&[1u8; 32][..])
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        store::collection(
            &mut tx,
            &root(),
            owner,
            create("service", agent.actor, owner.actor),
        )
        .await
        .unwrap();
        let key = store::set(&mut tx, &root(), owner, set_input("service/TOKEN", 0))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        Self {
            pool,
            owner,
            agent,
            other,
            admin,
            key,
        }
    }
    fn request(&self) -> KeyRequestInput {
        KeyRequestInput {
            refs: vec![self.key.clone()],
            target: target(self.agent),
            minutes: Minutes::Fifteen,
            reason: "deploy".into(),
            issue: None,
        }
    }
    async fn approved(&self, tx: &mut Tx<'_>) -> Lease {
        let b = leases::request(tx, &root(), self.agent, IDEM, self.request())
            .await
            .unwrap();
        clean(serde_json::to_string(&b).unwrap());
        let approved = leases::grant(tx, &root(), self.owner, grant(&b))
            .await
            .unwrap();
        clean(serde_json::to_string(&approved).unwrap());
        assert_eq!(approved.state, BatchState::Approved);
        assert!(approved.card.is_none());
        assert_eq!(approved.leases.len(), 1);
        approved.leases[0].clone()
    }
    async fn handoff(&self, tx: &mut Tx<'_>, l: &Lease) -> Lease {
        let input = KeyExtendInput {
            id: l.id,
            expected: l.rev,
            target: target(self.other),
            minutes: None,
        };
        let child = leases::extend(tx, &root(), self.owner, input.clone())
            .await
            .unwrap();
        assert_eq!(child.expires_at, l.expires_at);
        assert_eq!(child.root_id, l.id);
        assert_eq!(
            leases::extend(tx, &root(), self.owner, input)
                .await
                .unwrap_err(),
            InvalidTransition
        );
        child
    }
}
fn grant(b: &Batch) -> KeyGrantInput {
    KeyGrantInput {
        id: b.id,
        expected: b.rev,
        decision: Review::Approve,
        target: b.target,
        minutes: b.minutes,
    }
}
fn redeem(l: &Lease) -> KeyRedeemInput {
    KeyRedeemInput {
        refs: l.refs.clone(),
        leases: vec![l.id],
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hundred_identical_requests_one_card() {
    let e = Env::new().await;
    let mut tasks = JoinSet::new();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(100));
    for _ in 0..100 {
        let pool = e.pool.clone();
        let input = e.request();
        let actor = e.agent;
        let ready = barrier.clone();
        tasks.spawn(async move {
            ready.wait().await;
            let mut tx = begin(&pool, actor).await;
            let batch = leases::request(&mut tx, &root(), actor, IDEM, input)
                .await
                .unwrap();
            tx.commit().await.unwrap();
            batch
        });
    }
    let b = tasks.join_next().await.unwrap().unwrap();
    assert!(b.card.is_some());
    while let Some(task) = tasks.join_next().await {
        assert_eq!(task.unwrap(), b)
    }
    let mut tx = begin(&e.pool, e.agent).await;
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM requests WHERE workspace_id=$1),
        (SELECT count(*) FROM key_batches WHERE workspace_id=$1)",
    )
    .bind(e.agent.workspace)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(counts, (1, 1));
    let mut changed = e.request();
    changed.reason = "different".into();
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, changed.clone())
            .await
            .unwrap_err(),
        IdempotencyConflict
    );
    let approved = leases::grant(&mut tx, &root(), e.owner, grant(&b))
        .await
        .unwrap();
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
            .await
            .unwrap(),
        approved
    );
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, changed)
            .await
            .unwrap_err(),
        IdempotencyConflict
    );
    assert_ne!(
        leases::request(&mut tx, &root(), e.other, IDEM, e.request())
            .await
            .unwrap()
            .id,
        b.id
    );
}

#[tokio::test]
async fn lifecycle_rotation_and_canary() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let l = e.approved(&mut tx).await;
    assert_eq!(l.id, l.root_id);
    let private = AuthContext {
        private: false,
        ..e.agent
    };
    assert_eq!(
        leases::redeem(&mut tx, &root(), private, redeem(&l))
            .await
            .unwrap_err(),
        Forbidden
    );
    let err = leases::redeem(&mut tx, &root(), e.other, redeem(&l))
        .await
        .unwrap_err();
    clean(format!("{err:?} {err}"));
    assert_eq!(err, TargetMismatch);
    let child = e.handoff(&mut tx, &l).await;
    for (actor, lease) in [(e.agent, &l), (e.other, &child)] {
        let values = leases::redeem(&mut tx, &root(), actor, redeem(lease))
            .await
            .unwrap();
        assert!(values["TOKEN"].expose() == CANARY);
        clean(format!("{values:?} {lease:?}"));
        clean(serde_json::to_string(lease).unwrap());
    }
    let list = store::list(&mut tx, &root(), e.agent, list_input())
        .await
        .unwrap();
    let meta = store::get(
        &mut tx,
        &root(),
        e.agent,
        KeyGetInput {
            r#ref: e.key.r#ref.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(list.items[0].keys, std::slice::from_ref(&meta));
    assert_eq!(list.items[0].leases.len(), 2);
    assert!(list.items[0].leases.iter().all(|l| l.used_at.is_some()));
    clean(format!("{meta:?} {list:?}"));
    clean(serde_json::to_string(&meta).unwrap());
    clean(serde_json::to_string(&list).unwrap());
    let rotated = store::set(&mut tx, &root(), e.owner, set_input("service/TOKEN", 1))
        .await
        .unwrap();
    assert_eq!(rotated.version, Rev::from(2));
    for (actor, lease) in [(e.agent, &l), (e.other, &child)] {
        assert_eq!(
            leases::redeem(&mut tx, &root(), actor, redeem(lease))
                .await
                .unwrap_err(),
            KeyChanged
        );
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND revoked_at IS NOT NULL AND
            state='revoked'",
    )
    .bind(e.agent.workspace)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(count, 2);
    assert!(
        store::list(&mut tx, &root(), e.agent, list_input())
            .await
            .unwrap()
            .items[0]
            .leases
            .is_empty()
    );
}

#[tokio::test]
async fn extension_and_revocation_cascade() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let l = e.approved(&mut tx).await;
    let child = e.handoff(&mut tx, &l).await;
    let input = KeyExtendInput {
        id: l.id,
        expected: l.rev,
        target: l.target,
        minutes: Some(Minutes::EightHours),
    };
    assert_eq!(
        leases::extend(&mut tx, &root(), e.agent, input.clone())
            .await
            .unwrap_err(),
        Forbidden
    );
    let extended = leases::extend(&mut tx, &root(), e.owner, input)
        .await
        .unwrap();
    assert_eq!(extended.expires_at, l.expires_at + Duration::hours(8));
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
        .await
        .unwrap();
    assert_eq!(b.leases[1], child);
    let revoked = leases::revoke(
        &mut tx,
        &root(),
        e.owner,
        KeyRevokeInput {
            id: l.id,
            expected: extended.rev,
        },
    )
    .await
    .unwrap();
    assert_eq!(revoked.state, LeaseState::Revoked);
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.other, redeem(&child))
            .await
            .unwrap_err(),
        Forbidden
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM key_leases WHERE workspace_id=$1 AND root_id=$2 AND revoked_at IS
            NOT NULL",
    )
    .bind(e.owner.workspace)
    .bind(l.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(count, 2);
}

async fn receipt(tx: &mut Tx<'_>, e: &Env) -> KeyReceiveInput {
    let id = Id::new_v4();
    let deadline: Time = sqlx::query_scalar(
        "INSERT INTO requests(workspace_id,id,kind,requester_id,requester_connection_id,
        claimed_by,claimant_connection_id,state,body,deadline)
        VALUES($1,$2,'handoff',$3,$4,$5,$6,'released','{}',clock_timestamp()+interval '2
            hours') RETURNING deadline",
    )
    .bind(e.owner.workspace)
    .bind(id)
    .bind(e.agent.actor)
    .bind(e.agent.connection)
    .bind(e.owner.actor)
    .bind(e.owner.connection)
    .fetch_one(&mut **tx)
    .await
    .unwrap();
    let saved = one_use::store_one_use(
        tx,
        &root(),
        e.owner,
        id,
        e.agent.connection,
        secret(),
        deadline,
    )
    .await
    .unwrap();
    let Ref::Object { id, .. } = saved.r#ref else {
        panic!()
    };
    KeyReceiveInput {
        id,
        expected: saved.rev,
    }
}

#[tokio::test]
async fn concurrent_one_use_erases_both_columns() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let input = receipt(&mut tx, &e).await;
    let capped: bool = sqlx::query_scalar(
        "SELECT expires_at<=clock_timestamp()+interval '1 hour' FROM one_use_secrets WHERE
            workspace_id=$1 AND id=$2",
    )
    .bind(e.owner.workspace)
    .bind(input.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(capped);
    assert_eq!(
        one_use::receive(&mut tx, &root(), e.other, input.clone())
            .await
            .unwrap_err(),
        TargetMismatch
    );
    assert_eq!(
        one_use::receive(
            &mut tx,
            &root(),
            AuthContext {
                private: false,
                ..e.agent
            },
            input.clone()
        )
        .await
        .unwrap_err(),
        Forbidden
    );
    assert_eq!(
        one_use::receive(
            &mut tx,
            &root(),
            e.agent,
            KeyReceiveInput {
                id: input.id,
                expected: Rev::ZERO
            }
        )
        .await
        .unwrap_err(),
        StaleRevision
    );
    tx.commit().await.unwrap();
    let receive = || async {
        let mut tx = begin(&e.pool, e.agent).await;
        let result = one_use::receive(&mut tx, &root(), e.agent, input.clone()).await;
        tx.commit().await.unwrap();
        result
    };
    let pair = tokio::join!(receive(), receive());
    match pair {
        (Ok(v), Err(Consumed)) | (Err(Consumed), Ok(v)) => {
            assert!(v.expose() == CANARY);
            clean(format!("{v:?}"))
        }
        _ => panic!("expected exactly one delivery"),
    }
    assert_eq!(receive().await.unwrap_err(), Consumed);
    let mut tx = begin(&e.pool, e.agent).await;
    let erased: bool = sqlx::query_scalar(
        "SELECT consumed_at IS NOT NULL AND wrapped_dek IS NULL AND ciphertext IS NULL
        FROM one_use_secrets WHERE workspace_id=$1 AND id=$2",
    )
    .bind(e.agent.workspace)
    .bind(input.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(erased);
    let expired = receipt(&mut tx, &e).await;
    sqlx::query(
        "UPDATE one_use_secrets SET expires_at=clock_timestamp() WHERE workspace_id=$1 AND
            id=$2",
    )
    .bind(e.agent.workspace)
    .bind(expired.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        one_use::receive(&mut tx, &root(), e.agent, expired)
            .await
            .unwrap_err(),
        Expired
    );
}

#[tokio::test]
async fn reviews_are_human_versioned_and_exact() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.agent).await;
    let mut req = e.request();
    req.refs.push(e.key.clone());
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, req)
            .await
            .unwrap_err(),
        InvalidInput
    );
    let mut req = e.request();
    req.target.connection = e.owner.connection;
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, req)
            .await
            .unwrap_err(),
        TargetMismatch
    );
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
        .await
        .unwrap();
    let g = grant(&b);
    for a in [e.agent, e.admin] {
        assert_eq!(
            leases::grant(&mut tx, &root(), a, g.clone())
                .await
                .unwrap_err(),
            Forbidden
        );
    }
    for (input, err) in [
        (
            KeyGrantInput {
                target: target(e.other),
                ..g
            },
            TargetMismatch,
        ),
        (
            KeyGrantInput {
                minutes: Minutes::Thirty,
                ..g
            },
            InvalidInput,
        ),
        (
            KeyGrantInput {
                expected: Rev::ZERO,
                ..g
            },
            StaleRevision,
        ),
    ] {
        assert_eq!(
            leases::grant(&mut tx, &root(), e.owner, input)
                .await
                .unwrap_err(),
            err
        )
    }
    let rejected = leases::grant(
        &mut tx,
        &root(),
        e.owner,
        KeyGrantInput {
            decision: Review::Reject,
            ..g
        },
    )
    .await
    .unwrap();
    assert_eq!(rejected.state, BatchState::Rejected);
    assert!(rejected.card.is_none() && rejected.leases.is_empty());
    let pending = leases::request(&mut tx, &root(), e.other, IDEM, e.request())
        .await
        .unwrap();
    store::set(&mut tx, &root(), e.owner, set_input("service/TOKEN", 1))
        .await
        .unwrap();
    assert_eq!(
        leases::grant(&mut tx, &root(), e.owner, grant(&pending))
            .await
            .unwrap_err(),
        KeyChanged
    );
}

#[tokio::test]
async fn metadata_acl_pagination_and_incompatible_batch() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    assert!(
        store::list(&mut tx, &root(), e.admin, list_input())
            .await
            .unwrap()
            .items
            .is_empty()
    );
    assert_eq!(
        store::get(
            &mut tx,
            &root(),
            e.admin,
            KeyGetInput {
                r#ref: e.key.r#ref.clone()
            }
        )
        .await
        .unwrap_err(),
        NotFound
    );
    for actor in [
        e.agent,
        AuthContext {
            private: false,
            ..e.owner
        },
    ] {
        assert_eq!(
            store::set(&mut tx, &root(), actor, set_input("service/TOKEN", 1))
                .await
                .unwrap_err(),
            Forbidden
        );
    }
    assert_eq!(
        store::set(&mut tx, &root(), e.owner, set_input("service/TOKEN", 0))
            .await
            .unwrap_err(),
        StaleRevision
    );
    let mut c = create("extra", e.agent.actor, e.admin.actor);
    let original = store::collection(&mut tx, &root(), e.owner, c.clone())
        .await
        .unwrap();
    let second = store::set(&mut tx, &root(), e.owner, set_input("extra/OTHER", 0))
        .await
        .unwrap();
    let mut req = e.request();
    req.refs.push(second);
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, req.clone())
            .await
            .unwrap_err(),
        Forbidden
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM requests WHERE workspace_id=$1")
        .bind(e.owner.workspace)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(count, 0);
    c.expected = original.rev;
    c.approvers = vec![e.owner.actor];
    store::collection(&mut tx, &root(), e.owner, c.clone())
        .await
        .unwrap();
    assert_eq!(
        store::collection(&mut tx, &root(), e.owner, c)
            .await
            .unwrap_err(),
        StaleRevision
    );
    let mut page = KeyListInput {
        limit: Some(1),
        ..list_input()
    };
    let first = store::list(&mut tx, &root(), e.owner, page.clone())
        .await
        .unwrap();
    assert_eq!(first.total_count, 2);
    page.cursor = first.cursor;
    assert_eq!(
        store::list(&mut tx, &root(), e.agent, page.clone())
            .await
            .unwrap_err(),
        CursorExpired
    );
    let last = store::list(&mut tx, &root(), e.owner, page).await.unwrap();
    assert_ne!(last.items[0].id, first.items[0].id);
    assert!(last.cursor.is_none());
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, req.clone())
        .await
        .unwrap();
    req.refs.reverse();
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, req)
            .await
            .unwrap(),
        b
    );
    let approved = leases::grant(&mut tx, &root(), e.owner, grant(&b))
        .await
        .unwrap();
    let l = &approved.leases[0];
    let values = leases::redeem(&mut tx, &root(), e.agent, redeem(l))
        .await
        .unwrap();
    assert_eq!(values.len(), 2);
    store::set(&mut tx, &root(), e.owner, set_input("extra/OTHER", 1))
        .await
        .unwrap();
    assert_eq!(
        leases::redeem(
            &mut tx,
            &root(),
            e.agent,
            KeyRedeemInput {
                refs: vec![e.key],
                leases: vec![l.id]
            }
        )
        .await
        .unwrap_err(),
        KeyChanged
    );
}

#[tokio::test]
async fn root_expiry_and_disabled_installation() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.agent).await;
    let l = e.approved(&mut tx).await;
    let child = e.handoff(&mut tx, &l).await;
    sqlx::query(
        "UPDATE key_leases SET expires_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(e.agent.workspace)
    .bind(l.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.other, redeem(&child))
            .await
            .unwrap_err(),
        Expired
    );
    sqlx::query(
        "UPDATE connections SET revoked_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(e.agent.workspace)
    .bind(e.other.connection)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.other, redeem(&child))
            .await
            .unwrap_err(),
        TargetMismatch
    );
}

fn public(seed: u8) -> String {
    let mut wire = b"\0\0\0\x0bssh-ed25519\0\0\0\x20".to_vec();
    wire.extend_from_slice(
        ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .as_bytes(),
    );
    format!("ssh-ed25519 {} workstation", STANDARD.encode(wire))
}

#[tokio::test]
async fn ssh_requires_separate_verification_after_replacement() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let mut input = KeySshInput {
        id: Id::new_v4(),
        expected: Rev::ZERO,
        actor: e.owner.actor,
        public_key: "ssh-ed25519 AAAA".into(),
        verified: false,
    };
    assert_eq!(
        ssh::ssh(&mut tx, &root(), e.owner, input.clone())
            .await
            .unwrap_err(),
        InvalidInput
    );
    input.public_key = public(1);
    let original = ssh::ssh(&mut tx, &root(), e.owner, input.clone())
        .await
        .unwrap();
    assert!(original.fingerprint.starts_with("SHA256:"));
    input.expected = original.rev;
    input.verified = true;
    assert_eq!(
        ssh::ssh(&mut tx, &root(), e.owner, input.clone())
            .await
            .unwrap_err(),
        Forbidden
    );
    let verified = ssh::ssh(&mut tx, &root(), e.admin, input.clone())
        .await
        .unwrap();
    assert!(verified.verified);
    input.expected = verified.rev;
    input.public_key = public(2);
    assert_eq!(
        ssh::ssh(&mut tx, &root(), e.admin, input.clone())
            .await
            .unwrap_err(),
        InvalidTransition
    );
    input.verified = false;
    let replaced = ssh::ssh(&mut tx, &root(), e.owner, input).await.unwrap();
    assert!(!replaced.verified);
    assert_ne!(replaced.fingerprint, verified.fingerprint);
}

#[tokio::test]
async fn read_only_core_transactions_and_acl_removal() {
    let e = Env::new().await;
    let mut tx = e.pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "SELECT set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true)",
    )
    .bind(e.agent.workspace.to_string())
    .bind(e.agent.actor.to_string())
    .execute(&mut *tx)
    .await
    .unwrap();
    let mut c = store::list(&mut tx, &root(), e.agent, list_input())
        .await
        .unwrap()
        .items
        .remove(0);
    let meta = store::get(
        &mut tx,
        &root(),
        e.agent,
        KeyGetInput {
            r#ref: e.key.r#ref.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(meta, c.keys.remove(0));
    tx.commit().await.unwrap();
    let mut tx = begin(&e.pool, e.owner).await;
    let l = e.approved(&mut tx).await;
    let child = e.handoff(&mut tx, &l).await;
    let replacement = KeyCollectionInput {
        id: c.id,
        expected: c.rev,
        slug: c.slug,
        purpose: c.purpose,
        visible_to: vec![],
        writers: vec![],
        approvers: c.approvers,
    };
    store::collection(&mut tx, &root(), e.owner, replacement)
        .await
        .unwrap();
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.other, redeem(&child))
            .await
            .unwrap_err(),
        Forbidden
    );
}

#[tokio::test]
async fn expired_card_cannot_create_a_lease() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE key_batches SET deadline=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(e.owner.workspace)
    .bind(b.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        leases::grant(&mut tx, &root(), e.owner, grant(&b))
            .await
            .unwrap_err(),
        Expired
    );
    let replay = leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
        .await
        .unwrap();
    assert_eq!(replay.state, BatchState::Expired);
    assert!(replay.leases.is_empty() && replay.card.is_none());
}

#[tokio::test]
async fn racing_reviews_issue_only_one_root() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.agent).await;
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let review = || async {
        let mut tx = begin(&e.pool, e.owner).await;
        let result = leases::grant(&mut tx, &root(), e.owner, grant(&b)).await;
        tx.commit().await.unwrap();
        result
    };
    let results = tokio::join!(review(), review());
    assert!(matches!(
        results,
        (Ok(_), Err(StaleRevision)) | (Err(StaleRevision), Ok(_))
    ));
    let mut tx = begin(&e.pool, e.agent).await;
    let replay = leases::request(&mut tx, &root(), e.agent, IDEM, e.request())
        .await
        .unwrap();
    assert_eq!(replay.leases.len(), 1);
    let rev: i64 = sqlx::query_scalar(
        "SELECT rev FROM requests WHERE workspace_id=$1 AND id=$2 AND state='approved'",
    )
    .bind(e.agent.workspace)
    .bind(b.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(rev, replay.rev.get());
}

#[tokio::test]
async fn corrupted_second_value_never_stamps_partial_redeem() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let second = store::set(&mut tx, &root(), e.owner, set_input("service/Z_SECOND", 0))
        .await
        .unwrap();
    let mut req = e.request();
    req.refs.push(second);
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, req)
        .await
        .unwrap();
    let approved = leases::grant(&mut tx, &root(), e.owner, grant(&b))
        .await
        .unwrap();
    let l = &approved.leases[0];
    sqlx::query(
        "UPDATE secret_versions v SET
            ciphertext=set_byte(v.ciphertext,0,get_byte(v.ciphertext,0)#1)
        FROM secrets s WHERE v.workspace_id=$1 AND s.workspace_id=$1 AND s.id=v.secret_id AND
            s.name='Z_SECOND'",
    )
    .bind(e.agent.workspace)
    .execute(&mut *tx)
    .await
    .unwrap();
    let error = leases::redeem(&mut tx, &root(), e.agent, redeem(l))
        .await
        .unwrap_err();
    clean(format!("{error:?} {error}"));
    assert_eq!(error, Forbidden);
    let unused: bool = sqlx::query_scalar(
        "SELECT used_at IS NULL FROM key_leases WHERE workspace_id=$1 AND id=$2",
    )
    .bind(e.agent.workspace)
    .bind(l.id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(unused);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn reject_after_rotation_or_disconnect_never_grants_access() {
    for rotate in [true, false] {
        let e = Env::new().await;
        let mut tx = begin(&e.pool, e.owner).await;
        let batch = leases::request(&mut tx, &root(), e.other, IDEM, e.request())
            .await
            .unwrap();
        let err = if rotate {
            store::set(&mut tx, &root(), e.owner, set_input("service/TOKEN", 1))
                .await
                .unwrap();
            KeyChanged
        } else {
            sqlx::query("UPDATE connections SET revoked_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2")
                .bind(e.owner.workspace).bind(e.agent.connection).execute(&mut *tx).await.unwrap();
            TargetMismatch
        };
        assert_eq!(
            leases::grant(&mut tx, &root(), e.owner, grant(&batch))
                .await
                .unwrap_err(),
            err
        );
        let reject = KeyGrantInput {
            decision: Review::Reject,
            target: target(e.other),
            minutes: Minutes::Thirty,
            ..grant(&batch)
        };
        assert_eq!(
            leases::grant(&mut tx, &root(), e.admin, reject.clone())
                .await
                .unwrap_err(),
            Forbidden
        );
        let rejected = leases::grant(&mut tx, &root(), e.owner, reject)
            .await
            .unwrap();
        assert_eq!(rejected.state, BatchState::Rejected);
        assert!(rejected.leases.is_empty() && rejected.card.is_none());
        let closed: bool = sqlx::query_scalar(
            "SELECT state='rejected' AND NOT EXISTS(SELECT FROM key_leases WHERE workspace_id=$1 AND batch_id=$2)
             FROM requests WHERE workspace_id=$1 AND id=$2")
            .bind(e.owner.workspace).bind(batch.id).fetch_one(&mut *tx).await.unwrap();
        assert!(closed);
    }
}

async fn erased(tx: &mut Tx<'_>, workspace: Id, id: Id) -> bool {
    sqlx::query_scalar(
        "SELECT consumed_at IS NOT NULL AND wrapped_dek IS NULL AND ciphertext IS NULL
        FROM one_use_secrets WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .unwrap()
}

#[tokio::test]
async fn expiry_erases_on_receive_and_purge_survives_rollback() {
    let e = Env::new().await;
    let workspace = e.agent.workspace;
    let mut tx = begin(&e.pool, e.owner).await;
    let expired = receipt(&mut tx, &e).await;
    let live = receipt(&mut tx, &e).await;
    sqlx::query(
        "UPDATE one_use_secrets SET expires_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(expired.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(&e.pool, e.agent).await;
    assert_eq!(
        one_use::receive(&mut tx, &root(), e.agent, expired.clone())
            .await
            .unwrap_err(),
        Expired
    );
    assert!(erased(&mut tx, workspace, expired.id).await);
    tx.rollback().await.unwrap();

    assert_eq!(
        one_use::purge_expired_one_use(&e.pool, workspace)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        one_use::purge_expired_one_use(&e.pool, workspace)
            .await
            .unwrap(),
        0
    );
    let mut tx = begin(&e.pool, e.agent).await;
    assert!(erased(&mut tx, workspace, expired.id).await);
    assert!(
        one_use::receive(&mut tx, &root(), e.agent, live)
            .await
            .unwrap()
            .expose()
            == CANARY
    );
}

#[test]
fn env_roots_accept_both_server_encodings_and_reject_invalid_keys() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let old = STANDARD.encode([42; 32]);
    let current = URL_SAFE_NO_PAD.encode([255; 32]);
    let initial = VaultRoot::from_env_keys(&old, None).unwrap();
    assert_eq!(initial.epoch(), 1);
    assert!(initial.previous_keys.is_empty());
    let next = VaultRoot::from_env_keys(&current, Some(&old)).unwrap();
    assert_eq!(next.epoch(), 2);
    assert!(next.key_bytes() == &[255; 32]);
    assert!(next.previous_keys == [(1, [42; 32])]);
    for invalid in [
        "!".into(),
        STANDARD.encode([1; 31]),
        STANDARD.encode([1; 33]),
    ] {
        assert!(matches!(
            VaultRoot::from_env_keys(&invalid, None),
            Err(InvalidInput)
        ));
        assert!(matches!(
            VaultRoot::from_env_keys(&current, Some(&invalid)),
            Err(InvalidInput)
        ));
    }
}

#[tokio::test]
async fn rewrap_preserves_payloads_and_opens_both_kinds_without_previous_key() {
    let mut e = Env::new().await;
    let workspace = e.agent.workspace;
    let mut tx = begin(&e.pool, e.owner).await;
    e.key = store::set(&mut tx, &root(), e.owner, set_input("service/TOKEN", 1))
        .await
        .unwrap();
    let lease = e.approved(&mut tx).await;
    let once = receipt(&mut tx, &e).await;
    let used = receipt(&mut tx, &e).await;
    one_use::receive(&mut tx, &root(), e.agent, used.clone())
        .await
        .unwrap();
    let payloads = "SELECT data_nonce,ciphertext FROM secret_versions WHERE workspace_id=$1
        UNION ALL SELECT data_nonce,ciphertext FROM one_use_secrets WHERE workspace_id=$1 AND wrapped_dek IS NOT NULL
        ORDER BY data_nonce";
    let before: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(payloads)
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    let next = VaultRoot::new(2, [8; 32]);
    assert_eq!(
        store::rewrap_root(&mut tx, &root(), &next, workspace)
            .await
            .unwrap(),
        3
    );
    tx.commit().await.unwrap();

    let mut tx = begin(&e.pool, e.agent).await;
    assert_eq!(
        store::rewrap_root(&mut tx, &root(), &next, workspace)
            .await
            .unwrap(),
        0
    );
    let after: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(payloads)
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(before, after);
    assert!(erased(&mut tx, workspace, used.id).await);
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.agent, redeem(&lease))
            .await
            .unwrap_err(),
        Unavailable
    );
    let values = leases::redeem(&mut tx, &next, e.agent, redeem(&lease))
        .await
        .unwrap();
    assert!(values["TOKEN"].expose() == CANARY);
    assert!(
        one_use::receive(&mut tx, &next, e.agent, once)
            .await
            .unwrap()
            .expose()
            == CANARY
    );
}

#[tokio::test]
async fn failed_rewrap_rolls_back_even_if_caller_commits() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let lease = e.approved(&mut tx).await;
    let once = receipt(&mut tx, &e).await;
    sqlx::query(
        "UPDATE one_use_secrets SET wrapped_dek=set_byte(wrapped_dek,0,get_byte(wrapped_dek,0)#1)
        WHERE workspace_id=$1 AND id=$2",
    )
    .bind(e.owner.workspace)
    .bind(once.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    let next = VaultRoot::new(2, [8; 32]);
    assert_eq!(
        store::rewrap_root(&mut tx, &root(), &next, e.owner.workspace)
            .await
            .unwrap_err(),
        Forbidden
    );
    tx.commit().await.unwrap();
    let mut tx = begin(&e.pool, e.agent).await;
    let values = leases::redeem(&mut tx, &root(), e.agent, redeem(&lease))
        .await
        .unwrap();
    assert!(values["TOKEN"].expose() == CANARY);
}

#[tokio::test]
async fn one_collection_owner_can_revoke_a_shared_lease() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    store::collection(
        &mut tx,
        &root(),
        e.admin,
        create("extra", e.agent.actor, e.owner.actor),
    )
    .await
    .unwrap();
    let mut req = e.request();
    req.refs.push(
        store::set(&mut tx, &root(), e.admin, set_input("extra/SECOND", 0))
            .await
            .unwrap(),
    );
    let b = leases::request(&mut tx, &root(), e.agent, IDEM, req)
        .await
        .unwrap();
    assert_eq!(
        leases::grant(&mut tx, &root(), e.admin, grant(&b))
            .await
            .unwrap_err(),
        Forbidden
    );
    let approved = leases::grant(&mut tx, &root(), e.owner, grant(&b))
        .await
        .unwrap();
    let lease = &approved.leases[0];
    let child = e.handoff(&mut tx, lease).await;
    let result = leases::revoke(
        &mut tx,
        &root(),
        e.admin,
        KeyRevokeInput {
            id: lease.id,
            expected: lease.rev,
        },
    )
    .await
    .unwrap();
    assert_eq!(result.state, LeaseState::Revoked);
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.other, redeem(&child))
            .await
            .unwrap_err(),
        Forbidden
    );
}

#[tokio::test]
async fn admin_cannot_verify_own_ssh_upload_or_replacement() {
    let e = Env::new().await;
    let mut input = KeySshInput {
        id: Id::new_v4(),
        expected: Rev::ZERO,
        actor: e.agent.actor,
        public_key: public(1),
        verified: false,
    };
    for seed in [1, 2] {
        let mut tx = begin(&e.pool, e.admin).await;
        input.public_key = public(seed);
        input.verified = true;
        assert_eq!(
            ssh::ssh(&mut tx, &root(), e.admin, input.clone())
                .await
                .unwrap_err(),
            InvalidTransition
        );
        input.verified = false;
        input.expected = ssh::ssh(&mut tx, &root(), e.admin, input.clone())
            .await
            .unwrap()
            .rev;
        tx.commit().await.unwrap();
        let mut tx = begin(&e.pool, e.owner).await;
        input.verified = true;
        assert_eq!(
            ssh::ssh(&mut tx, &root(), e.admin, input.clone())
                .await
                .unwrap_err(),
            Forbidden
        );
        let verified = ssh::ssh(&mut tx, &root(), e.owner, input.clone())
            .await
            .unwrap();
        assert!(verified.verified);
        input.expected = verified.rev;
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn disabled_owner_blocks_agent_reads_and_grant_targets() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.owner).await;
    let lease = e.approved(&mut tx).await;
    // Keep the approver enabled, disable only the target's owner.
    sqlx::query("UPDATE actors SET owner_id=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(e.agent.workspace)
        .bind(e.agent.actor)
        .bind(e.admin.actor)
        .execute(&mut *tx)
        .await
        .unwrap();
    let pending = leases::request(&mut tx, &root(), e.owner, IDEM, e.request())
        .await
        .unwrap();
    sqlx::query("UPDATE actors SET enabled=false WHERE workspace_id=$1 AND id=$2")
        .bind(e.agent.workspace)
        .bind(e.admin.actor)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        store::list(&mut tx, &root(), e.agent, list_input())
            .await
            .unwrap_err(),
        TargetMismatch
    );
    assert_eq!(
        leases::redeem(&mut tx, &root(), e.agent, redeem(&lease))
            .await
            .unwrap_err(),
        TargetMismatch
    );
    assert_eq!(
        leases::grant(&mut tx, &root(), e.owner, grant(&pending))
            .await
            .unwrap_err(),
        TargetMismatch
    );
    let rejected = leases::grant(
        &mut tx,
        &root(),
        e.owner,
        KeyGrantInput {
            decision: Review::Reject,
            ..grant(&pending)
        },
    )
    .await
    .unwrap();
    assert_eq!(rejected.state, BatchState::Rejected);
}

#[tokio::test]
async fn private_and_missing_issues_are_indistinguishable() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.agent).await;
    let issue: Id = sqlx::query_scalar(
        "INSERT INTO issues(workspace_id,number,title,creator_id,scope)
         VALUES($1,1,'private issue',$2,'private') RETURNING id",
    )
    .bind(e.agent.workspace)
    .bind(e.owner.actor)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let mut req = e.request();
    for hidden in [issue, Id::new_v4()] {
        req.issue = Some(hidden);
        assert_eq!(
            leases::request(&mut tx, &root(), e.agent, IDEM, req.clone())
                .await
                .unwrap_err(),
            NotFound
        );
    }
    sqlx::query("UPDATE connections SET scopes=ARRAY['private'] WHERE workspace_id=$1 AND id=$2")
        .bind(e.agent.workspace)
        .bind(e.agent.connection)
        .execute(&mut *tx)
        .await
        .unwrap();
    req.issue = Some(issue);
    let saved = leases::request(&mut tx, &root(), e.agent, IDEM, req.clone())
        .await
        .unwrap();
    assert_eq!(saved.issue, Some(issue));
    sqlx::query("UPDATE issues SET creator_id=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(e.agent.workspace)
        .bind(issue)
        .bind(e.admin.actor)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        leases::request(&mut tx, &root(), e.agent, IDEM, req)
            .await
            .unwrap_err(),
        NotFound
    );
}

#[tokio::test]
async fn new_and_legacy_request_digests_survive_root_transition() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.agent).await;
    let legacy = fsm::vault::digest(root().key_bytes(), &e.request()).unwrap();
    let next =
        VaultRoot::from_env_keys(&STANDARD.encode([8; 32]), Some(&STANDARD.encode([42; 32])))
            .unwrap();
    for actor in [e.agent, e.other] {
        let batch = leases::request(&mut tx, &root(), actor, IDEM, e.request())
            .await
            .unwrap();
        let digest: Vec<u8> =
            sqlx::query_scalar("SELECT digest FROM key_batches WHERE workspace_id=$1 AND id=$2")
                .bind(actor.workspace)
                .bind(batch.id)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_ne!(digest, legacy);
        if actor.connection == e.other.connection {
            sqlx::query("UPDATE key_batches SET digest=$3 WHERE workspace_id=$1 AND id=$2")
                .bind(actor.workspace)
                .bind(batch.id)
                .bind(&legacy[..])
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query(
                "UPDATE requests SET sealed_review_digest=$3 WHERE workspace_id=$1 AND id=$2",
            )
            .bind(actor.workspace)
            .bind(batch.id)
            .bind(&legacy[..])
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        let replay = leases::request(&mut tx, &next, actor, IDEM, e.request())
            .await
            .unwrap();
        assert_eq!(replay, batch);
        let approved = leases::grant(&mut tx, &next, e.owner, grant(&batch))
            .await
            .unwrap();
        assert_eq!(approved.state, BatchState::Approved);
    }
}

/// What is true for every way in, since all of them end here.
#[tokio::test]
async fn an_agent_adds_keys_and_decides_nothing_about_them() {
    let e = Env::new().await;
    let mut tx = begin(&e.pool, e.agent).await;
    // What it makes belongs to its person, who approves.
    let mut made = create("made", e.agent.actor, e.owner.actor);
    made.approvers.clear();
    let made = store::collection(&mut tx, &root(), e.agent, made)
        .await
        .unwrap();
    assert_eq!((made.owner, made.rev), (e.owner.actor, Rev::from(1)));
    assert_eq!(made.approvers, [e.owner.actor]);
    assert_eq!(made.writers, [e.agent.actor]);
    for approver in [e.agent.actor, e.admin.actor] {
        let other = create("other", e.agent.actor, approver);
        let refused = store::collection(&mut tx, &root(), e.agent, other).await;
        assert_eq!(refused.unwrap_err(), Forbidden);
    }
    for list in 0..2 {
        let mut other = create("other", e.agent.actor, e.owner.actor);
        [&mut other.visible_to, &mut other.writers][list].push(e.admin.actor);
        let refused = store::collection(&mut tx, &root(), e.agent, other).await;
        assert_eq!(refused.unwrap_err(), Forbidden);
    }
    // It changes nothing about who may, not even in what it made.
    let change = |approver: Id| KeyCollectionInput {
        id: made.id,
        expected: made.rev,
        ..create("made", e.agent.actor, approver)
    };
    for approver in [e.agent.actor, e.owner.actor] {
        let refused = store::collection(&mut tx, &root(), e.agent, change(approver)).await;
        assert_eq!(refused.unwrap_err(), Forbidden);
    }
    // It adds keys where it may write and replaces none.
    store::set(&mut tx, &root(), e.agent, set_input("made/OWN", 0))
        .await
        .unwrap();
    store::set(&mut tx, &root(), e.owner, set_input("made/TOKEN", 0))
        .await
        .unwrap();
    for (path, version) in [
        ("made/OWN", 1),
        ("made/TOKEN", 1),
        ("made/TOKEN", 0),
        ("service/NEW", 0),
    ] {
        let refused = store::set(&mut tx, &root(), e.agent, set_input(path, version)).await;
        assert_eq!(refused.unwrap_err(), Forbidden, "{path} {version}");
    }
    store::set(&mut tx, &root(), e.owner, set_input("made/TOKEN", 1))
        .await
        .unwrap();
    // Another person does not take it over while its owner is here.
    let refused = store::collection(&mut tx, &root(), e.admin, change(e.admin.actor)).await;
    assert_eq!(refused.unwrap_err(), Forbidden);
    let kept = store::collection(&mut tx, &root(), e.owner, change(e.owner.actor))
        .await
        .unwrap();
    assert_eq!(kept.owner, e.owner.actor);
}
