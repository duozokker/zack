//! The v1 import between two temporary databases: dry run, apply, and applying again.
use serde_json::json;
use sha2::Digest;
use sqlx::PgPool;
use std::path::Path;
use tokio::time::Instant;
use zack_core::{
    Core, Envelope, Output, Principal,
    migrate_v1::{migrate_v1, migrate_v1_contacts},
};
use zack_proto::{Id, operation};
use zack_vault::VaultRoot;

const KEK: [u8; 32] = [1; 32];

fn base() -> String {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://zack:zack@127.0.0.1:54517/zack_v2".into());
    url.rsplit_once('/').unwrap().0.to_owned()
}

async fn between_databases<F: Future<Output = ()> + Send + 'static>(
    test: impl FnOnce(String, String) -> F,
) {
    let server = PgPool::connect(&format!("{}/postgres", base()))
        .await
        .unwrap();
    let names = ["v1", "v2"].map(|n| format!("zack_test_{n}_{}", Id::new_v4().simple()));
    for name in &names {
        sqlx::query(&format!("CREATE DATABASE {name}"))
            .execute(&server)
            .await
            .unwrap();
    }
    let [source, target] = names.clone().map(|n| format!("{}/{n}", base()));
    // The databases go away even when an assertion fails.
    let result = tokio::spawn(test(source, target)).await;
    for name in &names {
        sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
            .execute(&server)
            .await
            .unwrap();
    }
    result.unwrap();
}

#[tokio::test]
async fn a_v1_workspace_moves_once() {
    between_databases(moves).await;
}
#[tokio::test]
async fn an_unowned_v1_agent_is_archived_unless_it_can_sign_in() {
    between_databases(unowned).await;
}

#[tokio::test]
async fn v1_contacts_arrive_once_and_stay_as_v2_has_them() {
    between_databases(contacts).await;
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}
async fn seeded(source: &str, target: &str) -> (PgPool, PgPool) {
    let v1 = PgPool::connect(source).await.unwrap();
    for sql in [
        include_str!("fixtures/v1_schema.sql"),
        include_str!("fixtures/v1_seed.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&v1).await.unwrap();
    }
    let v2 = PgPool::connect(target).await.unwrap();
    zack_core::run_migrations(
        &v2,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations"),
    )
    .await
    .unwrap();
    (v1, v2)
}
async fn unowned(source: String, target: String) {
    const NO_OWNER: &str =
        "actor 10000000-0000-4000-8000-000000000009: this agent has no human owner";
    let (v1, v2) = seeded(&source, &target).await;
    let run = async |dry: bool| {
        migrate_v1(&source, Some(&v2), dry, Some(KEK), None)
            .await
            .unwrap()
    };
    // The built-in bot of every v1 workspace, with what it wrote and a token that still works.
    sqlx::raw_sql(
        "INSERT INTO actor(id,kind,handle,name,created_at) VALUES
           ('10000000-0000-4000-8000-000000000009','agent','zack-ki','Zack KI','2025-01-01Z');
         INSERT INTO api_token(id,actor_id,name,prefix,token_hash) VALUES
           ('12000000-0000-4000-8000-000000000009','10000000-0000-4000-8000-000000000009','bot','zk_bot',repeat('0',64));
         INSERT INTO comment(id,task_id,author_id,body) VALUES
           ('32000000-0000-4000-8000-000000000009','30000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000009','From the bot');
         INSERT INTO doc_entry(id,doc_id,at,kind,text,source,actor_id) VALUES
           ('42000000-0000-4000-8000-000000000009','40000000-0000-4000-8000-000000000001','2025-01-07Z','decision','Bot fact','chat','10000000-0000-4000-8000-000000000009');",
    )
    .execute(&v1)
    .await
    .unwrap();
    let stopped = run(false).await;
    assert!(!stopped.applied);
    assert!(
        stopped.blockers.iter().any(|b| b == NO_OWNER),
        "{:?}",
        stopped.blockers
    );
    assert_eq!(count(&v2, "SELECT count(*) FROM actors").await, 0);

    // Without an enabled owner there is nobody to archive it under, token or not.
    sqlx::raw_sql("UPDATE api_token SET revoked_at=now() WHERE name='bot'; UPDATE actor SET disabled_at=now() WHERE handle='ada'")
        .execute(&v1)
        .await
        .unwrap();
    let headless = run(true).await.blockers;
    assert!(headless.iter().any(|b| b == NO_OWNER), "{headless:?}");
    assert!(
        headless
            .iter()
            .any(|b| b.contains("the workspace has no enabled owner")),
        "{headless:?}"
    );

    // No token at all, as in production.
    sqlx::raw_sql("DELETE FROM api_token WHERE name='bot'; UPDATE actor SET disabled_at=NULL WHERE handle='ada'")
        .execute(&v1)
        .await
        .unwrap();
    let done = run(false).await;
    assert_eq!(done.blockers, Vec::<String>::new());
    assert!(done.applied);
    assert_eq!(
        done.notes["unowned v1 agents were archived under the workspace owner"],
        1
    );
    for sql in [
        "SELECT count(*) FROM actors a JOIN actors o ON o.id=a.owner_id WHERE a.id='10000000-0000-4000-8000-000000000009'
           AND a.handle='zack-ki' AND a.name='Zack KI' AND a.kind='agent' AND a.role='member' AND NOT a.enabled
           AND a.archived_at='2025-01-01Z' AND o.handle='ada'",
        "SELECT count(*) FROM comments WHERE id='32000000-0000-4000-8000-000000000009'
           AND author_id='10000000-0000-4000-8000-000000000009' AND body='From the bot'",
        "SELECT count(*) FROM memory_facts WHERE id='42000000-0000-4000-8000-000000000009'
           AND author_id='10000000-0000-4000-8000-000000000009' AND text=E'Bot fact\n\nSource: chat'",
    ] {
        assert_eq!(count(&v2, sql).await, 1, "{sql}");
    }
}
async fn moves(source: String, target: String) {
    let (v1, v2) = seeded(&source, &target).await;
    let run = async |dry: bool, kek: Option<[u8; 32]>, previous: Option<[u8; 32]>| {
        migrate_v1(&source, Some(&v2), dry, kek, previous)
            .await
            .unwrap()
    };
    let issues = "SELECT count(*) FROM issues";

    // Looking changes nothing, and neither does a run with a missing key.
    let dry = migrate_v1(&source, None, true, Some(KEK), None)
        .await
        .unwrap();
    assert_eq!(dry.blockers, Vec::<String>::new());
    assert!(dry.dry_run && !dry.applied);
    assert_eq!((dry.next_issue_number, dry.verified_key_versions), (8, 1));
    assert_eq!(
        (dry.tables["task"].read, dry.tables["task"].imported),
        (5, 5)
    );
    assert_eq!(dry.tables["doc_entry"].skipped, 1);
    assert_eq!(dry.tables["task_link"].skipped, 2, "a circle and a draft");
    for (kek, previous) in [(None, None), (Some([9; 32]), None)] {
        let stopped = run(false, kek, previous).await;
        assert!(!stopped.applied && !stopped.blockers.is_empty());
        assert_eq!(stopped.unreadable_key_versions, 1);
    }
    assert_eq!(
        run(true, Some([9; 32]), Some(KEK))
            .await
            .verified_key_versions,
        1
    );
    assert_eq!(count(&v2, issues).await, 0);
    assert!(
        migrate_v1(&source, None, false, Some(KEK), None)
            .await
            .is_err()
    );

    let done = run(false, Some(KEK), None).await;
    assert_eq!(done.blockers, Vec::<String>::new());
    assert!(done.applied);
    // Neither content nor addresses nor values.
    let shown = json!(done).to_string();
    for secret in [
        "hello-zack",
        "example.test",
        "Ship it",
        "Port is",
        "Looks good",
    ] {
        assert!(!shown.contains(secret), "{secret}");
    }
    assert_eq!(
        sqlx::query_as::<_, (i64, String, String, bool)>(
            "SELECT number,status,priority,archived_at IS NOT NULL FROM issues ORDER BY number"
        )
        .fetch_all(&v2)
        .await
        .unwrap(),
        [
            (1, "in_progress", "medium", false),
            (2, "in_review", "high", false),
            (3, "canceled", "low", true),
            (4, "backlog", "medium", false),
        ]
        .map(|(n, s, p, a)| (n, s.to_owned(), p.to_owned(), a))
    );
    for (sql, expected) in [
        (
            "SELECT count(*) FROM proposals WHERE state='pending' AND kind='draft' AND expires_at>now()",
            1,
        ),
        ("SELECT count(*) FROM issue_relations", 2),
        ("SELECT count(*) FROM labels", 2),
        ("SELECT count(*) FROM comments", 2),
        ("SELECT count(*) FROM pages WHERE scope='private'", 2),
        (
            "SELECT count(*) FROM page_versions v JOIN pages p ON p.id=v.page_id WHERE p.slug='handbuch'",
            2,
        ),
        ("SELECT count(*) FROM page_aliases WHERE slug='manual'", 1),
        ("SELECT count(*) FROM memory_facts", 2),
        (
            "SELECT count(*) FROM memory_facts WHERE valid_until IS NULL",
            1,
        ),
        ("SELECT count(*) FROM files WHERE data='hello'", 1),
        (
            "SELECT count(*) FROM actors WHERE archived_at IS NOT NULL AND verified_email IS NULL",
            1,
        ),
        (
            "SELECT count(*) FROM removed_logins WHERE email='gone@example.test'",
            1,
        ),
        (
            "SELECT count(*) FROM issues WHERE number=1 AND created_at='2025-02-01 10:00Z' AND stand->>'next'='n'",
            1,
        ),
        ("SELECT next_issue_number FROM workspaces", 8),
    ] {
        assert_eq!(count(&v2, sql).await, expected, "{sql}");
    }

    // The imported records work: a v1 token signs in, and the sealed key opens under the same root.
    let token = "zk_abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ";
    let digest = hex::encode(sha2::Sha256::digest(token));
    let (workspace, id, actor): (Id, Id, Id) = sqlx::query_as(
        "SELECT workspace_id,id,actor_id FROM api_tokens
         WHERE prefix=$1 AND token_hash=$2 AND revoked_at IS NULL",
    )
    .bind(&token[..15])
    .bind(digest)
    .fetch_one(&v2)
    .await
    .unwrap();
    assert_eq!(workspace, done.workspace);
    // The server gives a token a connection with the token's own id at its first use.
    sqlx::query(
        "INSERT INTO connections(workspace_id,id,actor_id,device_label,client_id,proof_public_key)
         VALUES($1,$2,$3,'t','zack-v1-token','')",
    )
    .bind(workspace)
    .bind(id)
    .bind(actor)
    .execute(&v2)
    .await
    .unwrap();
    let owner: Id = sqlx::query_scalar("SELECT id FROM actors WHERE handle='ada'")
        .fetch_one(&v2)
        .await
        .unwrap();
    let connection: Id = sqlx::query_scalar(
        "INSERT INTO connections(workspace_id,actor_id,device_label,client_id,proof_public_key) VALUES($1,$2,'t','t','') RETURNING id",
    )
    .bind(done.workspace)
    .bind(owner)
    .fetch_one(&v2)
    .await
    .unwrap();
    let ada = Principal {
        workspace: done.workspace,
        actor: owner,
        connection,
        private: true,
    };
    let agent = Principal {
        workspace,
        actor,
        connection: id,
        private: true,
    };
    let core = Core::new(v2.clone(), Some(VaultRoot::new(1, KEK)));
    let call = async |who: Principal, op: &str, input: serde_json::Value| {
        let envelope = Envelope {
            input: operation(op)
                .unwrap()
                .parse(input.to_string().as_bytes(), true)
                .unwrap(),
            idempotency_key: Some(Id::new_v4().to_string()),
        };
        match core
            .dispatch(
                who,
                envelope,
                Instant::now() + std::time::Duration::from_secs(20),
            )
            .await
        {
            Ok(Output::Public(v)) => v,
            Ok(Output::SecretMap(m)) => m.values().map(|v| json!(v.expose())).collect(),
            Ok(Output::Secret(_)) => panic!("{op}: unexpected secret"),
            Err(e) => panic!("{op}: {e:?}"),
        }
    };
    let issue = call(ada, "issue.get", json!({"ref":"ZCK-1"})).await;
    assert_eq!(issue["comments"]["total_count"], 2);
    let seat = json!({"actor":agent.actor,"connection":agent.connection});
    let refs = json!([{"ref":"prod-db/DATABASE_URL","version":"1"}]);
    let batch = call(
        agent,
        "key.request",
        json!({"refs":refs,"target":seat,"minutes":15,"reason":"Check"}),
    )
    .await;
    let grant = json!({"id":batch["id"],"expected":batch["rev"],"decision":"approve","target":seat,"minutes":15});
    let granted = call(ada, "key.grant", grant).await;
    let values = call(
        agent,
        "key.redeem",
        json!({"refs":refs,"leases":[granted["leases"][0]["id"]]}),
    )
    .await;
    assert_eq!(values, json!(["hello-zack"]));
    let draft = call(ada, "proposal.list", json!({})).await["items"][0].clone();
    let approve = json!({"id":draft["id"],"expected":draft["rev"],"decision":"approve"});
    call(ada, "proposal.resolve", approve).await;
    assert_eq!(
        call(ada, "issue.get", json!({"ref":"Z-8"})).await["title"],
        "Draft"
    );
    let found = call(ada, "search", json!({"query":"Handbuch"})).await;
    assert!(
        found
            .to_string()
            .contains("40000000-0000-4000-8000-000000000001")
    );

    // Again: nothing new, and work done since stays.
    let (rows, head) = (
        "SELECT count(*) FROM migration_map",
        "SELECT sync_seq FROM workspaces",
    );
    let before = (
        count(&v2, rows).await,
        count(&v2, head).await,
        count(&v2, issues).await,
    );
    let again = run(false, Some(KEK), None).await;
    assert_eq!(again.blockers, Vec::<String>::new());
    assert!(
        again.tables.values().all(|t| t.imported == 0),
        "{:?}",
        again.tables
    );
    assert_eq!(
        before,
        (
            count(&v2, rows).await,
            count(&v2, head).await,
            count(&v2, issues).await
        )
    );
    // New rows follow, changed ones are reported instead of overwriting v2.
    sqlx::raw_sql("INSERT INTO task(num,title,status,creator_id) VALUES(9,'Late','todo','10000000-0000-4000-8000-000000000001')")
        .execute(&v1).await.unwrap();
    let late = run(false, Some(KEK), None).await;
    assert_eq!((late.applied, late.tables["task"].imported), (true, 1));
    sqlx::raw_sql("UPDATE task SET title='Changed' WHERE num=1")
        .execute(&v1)
        .await
        .unwrap();
    let changed = run(false, Some(KEK), None).await;
    assert!(!changed.applied && changed.blockers.iter().any(|b| b.contains("changed in v1")));

    let title: String = sqlx::query_scalar("SELECT title FROM issues WHERE number=1")
        .fetch_one(&v2)
        .await
        .unwrap();
    sqlx::query("UPDATE task SET title=$1 WHERE num=1")
        .bind(title)
        .execute(&v1)
        .await
        .unwrap();

    // A key rotated in v1 moves its head here too, and ends what was leased of the old one.
    let rotate = async |n: i32, wrapped: &str, value: &str| {
        sqlx::query("INSERT INTO key_version(bundle_id,name,version,wrapped,ciphertext) VALUES('00000000-0000-4000-8000-00000000000b','DATABASE_URL',$1,$2,$3)")
            .bind(n)
            .bind(wrapped)
            .bind(value)
            .execute(&v1)
            .await
            .unwrap();
    };
    let current = "SELECT current_version FROM secrets";
    let leased = "SELECT count(*) FROM key_leases WHERE state='active'";
    assert_eq!(
        (count(&v2, current).await, count(&v2, leased).await),
        (1, 1)
    );
    rotate(
        2,
        "AwMDAwMDAwMDAwMDY790IvkMuBmksCPFGM3Edf1kEZ/6gTJsqPnjYskcIa29NqRIgsrHt6kVuEOvT4N2",
        "BAQEBAQEBAQEBAQE34eym22UpDO2XkHzuPfbJP1jPdWyqcvc3EKLmA==",
    )
    .await;
    // Two imports at once: one moves everything, the other waits and finds nothing left to do.
    let (left, right) = tokio::join!(run(false, Some(KEK), None), run(false, Some(KEK), None));
    let moved = |r: &zack_core::migrate_v1::MigrationReport| {
        assert_eq!(r.blockers, Vec::<String>::new());
        assert!(r.applied);
        r.tables["key_version#names"].imported
    };
    assert_eq!(moved(&left) + moved(&right), 1);
    assert_eq!(
        (count(&v2, current).await, count(&v2, leased).await),
        (2, 0)
    );
    assert_eq!(moved(&run(false, Some(KEK), None).await), 0);

    // Rotated on both sides, nobody can say which one counts.
    call(
        ada,
        "key.set",
        json!({"ref":"prod-db/DATABASE_URL","expected":"2","value":"ours"}),
    )
    .await;
    rotate(
        3,
        "AwMDAwMDAwMDAwMDol4Pbhuz20/VHPW4zj1mQf5nEpz5gjFvq/rgYcofIq6+NadLgcnEtKoWu0CsTIB1",
        "BAQEBAQEBAQEBAQEm1fIrGAfpN0aKVSNiYEyFMOdZ7PHlhCuCa4=",
    )
    .await;
    let stuck = run(false, Some(KEK), None).await;
    assert!(!stuck.applied && stuck.blockers.iter().any(|b| b.contains("in v1 and in v2")));
    assert_eq!(
        count(&v2, "SELECT max(version) FROM secret_versions").await,
        3
    );

    // Data this importer does not know is never dropped silently.
    sqlx::raw_sql("CREATE TABLE surprise(id int); INSERT INTO surprise VALUES(1)")
        .execute(&v1)
        .await
        .unwrap();
    assert!(
        run(true, Some(KEK), None)
            .await
            .blockers
            .iter()
            .any(|b| b.contains("surprise"))
    );
    let wrong = migrate_v1(&target, None, true, None, None)
        .await
        .unwrap_err();
    assert!(wrong.contains("not a Zack v1 database"));
}

async fn contacts(source: String, target: String) {
    let (v1, v2) = seeded(&source, &target).await;
    let run = async |dry: bool| migrate_v1_contacts(&source, Some(&v2), dry).await.unwrap();
    let all = async |pool: &PgPool, sql: &str| {
        assert_eq!(count(pool, sql).await, 1, "{sql}");
    };
    // The workspace moved long ago, before contacts were part of the import.
    let moved = migrate_v1(&source, Some(&v2), false, Some(KEK), None)
        .await
        .unwrap();
    assert!(moved.applied, "{:?}", moved.blockers);
    sqlx::raw_sql(
        "INSERT INTO crm_contact(id,project_id,name,company,role,email,stage,value_cents,next_step,next_step_on,owner_id,notes,created_by,next_task_id,archived_at) VALUES
           ('60000000-0000-4000-8000-000000000001','20000000-0000-4000-8000-000000000001','Anna Berg','Example GmbH','CTO','anna@example.com','proposal',125050,
            'Call back','2026-02-01','10000000-0000-4000-8000-000000000002','Prefers mornings','10000000-0000-4000-8000-000000000001',NULL,NULL),
           ('60000000-0000-4000-8000-000000000002','20000000-0000-4000-8000-000000000001','Bert',NULL,NULL,NULL,'contacted',NULL,
            'Doing',NULL,NULL,NULL,NULL,'30000000-0000-4000-8000-000000000001','2025-03-01Z'),
           ('60000000-0000-4000-8000-000000000003','20000000-0000-4000-8000-000000000001','Carla',NULL,NULL,NULL,'lead',NULL,
            NULL,NULL,NULL,NULL,NULL,'30000000-0000-4000-8000-000000000003',NULL);
         INSERT INTO crm_interaction(id,contact_id,project_id,kind,title,summary,occurred_at,task_id,actor_id) VALUES
           ('61000000-0000-4000-8000-000000000001','60000000-0000-4000-8000-000000000001','20000000-0000-4000-8000-000000000001','call','First call','They want invoices',
            '2026-01-05 10:00Z','30000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000002');
         -- Something else moved on in v1, which a full import would stop at.
         UPDATE task SET title='Changed' WHERE num=1;",
    )
    .execute(&v1)
    .await
    .unwrap();
    let full = migrate_v1(&source, Some(&v2), false, Some(KEK), None)
        .await
        .unwrap();
    assert!(!full.applied);

    let dry = run(true).await;
    assert_eq!(dry.blockers, Vec::<String>::new());
    assert_eq!(dry.tables["crm_contact"].imported, 3);
    assert_eq!(count(&v2, "SELECT count(*) FROM contacts").await, 0);
    let done = run(false).await;
    assert!(done.applied && done.blockers.is_empty());
    assert!(!json!(done).to_string().contains("Anna"), "no content");
    for sql in [
        "SELECT count(*) FROM contacts c JOIN actors a ON a.id=c.owner_id WHERE c.name='Anna Berg' AND c.company='Example GmbH' AND c.email='anna@example.com'
           AND c.stage='offer' AND a.handle='bob' AND c.next_id IS NULL AND c.scope='workspace' AND c.archived_at IS NULL",
        "SELECT count(*) FROM contacts WHERE name='Bert' AND stage='talking' AND next_id='30000000-0000-4000-8000-000000000001' AND archived_at='2025-03-01Z'",
        "SELECT count(*) FROM contacts WHERE name='Carla' AND stage='lead' AND next_id IS NULL",
        "SELECT count(*) FROM contact_notes WHERE kind='note' AND contact_id='60000000-0000-4000-8000-000000000001'
           AND text=E'Role: CTO\n\nValue: 1250.50\n\nNext step: Call back, 2026-02-01\n\nPrefers mornings'",
        "SELECT count(*) FROM contact_notes n JOIN actors a ON a.id=n.author_id WHERE n.kind='meeting' AND n.at='2026-01-05 10:00Z' AND a.handle='bob'
           AND n.text=E'First call\n\nThey want invoices\n\n[[Z-1]]'",
    ] {
        all(&v2, sql).await;
    }
    assert_eq!(count(&v2, "SELECT count(*) FROM contact_notes").await, 2);
    // They are found by what was said.
    assert!(
        count(
            &v2,
            "SELECT count(*) FROM search_documents WHERE normalized_text LIKE '%invoices%'"
        )
        .await
            > 0
    );

    // Work done in v2 since is the newer row, whatever v1 does. New v1 rows still follow.
    sqlx::raw_sql("UPDATE contacts SET stage='won',rev=rev+1 WHERE name='Anna Berg'")
        .execute(&v2)
        .await
        .unwrap();
    let head = "SELECT sync_seq FROM workspaces";
    let before = count(&v2, head).await;
    let same = run(false).await;
    assert!(same.tables.values().all(|t| t.imported == 0));
    assert_eq!(count(&v2, head).await, before, "nothing new is no commit");
    sqlx::raw_sql(
        "UPDATE crm_contact SET stage='lost',notes='Old news' WHERE name='Anna Berg';
         INSERT INTO crm_contact(project_id,name) VALUES('20000000-0000-4000-8000-000000000001','Dora')",
    )
    .execute(&v1)
    .await
    .unwrap();
    let late = run(false).await;
    assert!(late.applied && late.blockers.is_empty());
    assert_eq!(late.tables["crm_contact"].imported, 1);
    all(
        &v2,
        "SELECT count(*) FROM contacts WHERE name='Anna Berg' AND stage='won'",
    )
    .await;
    assert_eq!(
        count(
            &v2,
            "SELECT count(*) FROM contact_notes WHERE text LIKE '%Old news%'"
        )
        .await,
        0
    );

    // A later note belongs to a contact that is here already. It is found, and its links count.
    sqlx::raw_sql(
        "INSERT INTO crm_interaction(contact_id,project_id,kind,title,summary) VALUES
           ('60000000-0000-4000-8000-000000000001','20000000-0000-4000-8000-000000000001','meeting','Kickoff','Zanzibar, see [[Z-2]]')",
    )
    .execute(&v1)
    .await
    .unwrap();
    assert!(run(false).await.applied);
    all(
        &v2,
        "SELECT count(*) FROM search_documents WHERE normalized_text LIKE '%zanzibar%'",
    )
    .await;
    all(
        &v2,
        "SELECT count(*) FROM memory_edges e JOIN memory_entities f ON f.id=e.from_id JOIN memory_entities t ON t.id=e.to_id
         JOIN issues i ON i.id=t.object_id WHERE f.kind='contact' AND f.object_id='60000000-0000-4000-8000-000000000001' AND i.number=2",
    )
    .await;

    // What does not fit arrives in pieces instead of stopping the import. The dry run says so.
    let long = "word ".repeat(9_000);
    let name = "N".repeat(200);
    let place = "'20000000-0000-4000-8000-000000000001'";
    sqlx::raw_sql(&format!(
        "INSERT INTO crm_contact(id,project_id,name,company,phone,notes) VALUES
           ('60000000-0000-4000-8000-00000000000a',{place},'   ','Blank GmbH',NULL,NULL),
           ('60000000-0000-4000-8000-00000000000b',{place},'  ',NULL,NULL,NULL),
           ('60000000-0000-4000-8000-00000000000c',{place},'{name}',NULL,repeat('1',70),'{long}end');
         INSERT INTO crm_interaction(id,contact_id,project_id,kind,title,summary,occurred_at) VALUES
           ('61000000-0000-4000-8000-00000000000a','60000000-0000-4000-8000-00000000000a',{place},'call','  ',NULL,'2026-01-05Z'),
           ('61000000-0000-4000-8000-00000000000c','60000000-0000-4000-8000-00000000000c',{place},'note','T',repeat('x',45000),'2026-01-05Z');"
    ))
    .execute(&v1)
    .await
    .unwrap();
    let dry = run(true).await;
    let done = run(false).await;
    assert!(done.applied, "{:?}", done.blockers);
    assert_eq!(dry.blockers, Vec::<String>::new());
    assert_eq!(
        (&dry.notes, &dry.tables),
        (&done.notes, &done.tables),
        "the dry run finds what the real one does"
    );
    for (reason, times) in [
        (
            "contact fields that are too long were cut, the full text opens the timeline",
            2,
        ),
        (
            "contacts without a name are called by their company, address or number",
            2,
        ),
        ("interactions without a text are called by their kind", 1),
        ("notes longer than 20,000 characters were split", 2),
    ] {
        assert_eq!(done.notes.get(reason), Some(&times), "{reason}");
    }
    for sql in [
        "SELECT count(*) FROM contacts WHERE name='Blank GmbH' AND company='Blank GmbH'",
        "SELECT count(*) FROM contacts WHERE name='Without a name'",
        "SELECT count(*) FROM contacts WHERE name=repeat('N',180) AND phone=repeat('1',60)",
        "SELECT count(*) FROM contact_notes WHERE text='Call' AND kind='meeting'",
        "SELECT count(*) FROM contact_notes WHERE text LIKE 'Name: '||repeat('N',200)||E'\n\nPhone: '||repeat('1',70)||E'\n\nword%'",
    ] {
        all(&v2, sql).await;
    }
    // Read from the top, the pieces are the whole text again.
    let read = async |kind: &str| {
        let texts: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT n.text FROM contact_notes n JOIN migration_map m ON m.target_ref='contact_note:'||n.id
             WHERE n.contact_id='60000000-0000-4000-8000-00000000000c' AND m.source_table='{kind}' ORDER BY n.at DESC,n.id DESC"
        ))
        .fetch_all(&v2)
        .await
        .unwrap();
        texts
    };
    let notes = read("crm_contact#notes").await;
    assert_eq!(notes.len(), 3);
    assert_eq!(
        notes.join(" "),
        format!("Name: {name}\n\nPhone: {}\n\n{long}end", "1".repeat(70))
    );
    assert_eq!(
        read("crm_interaction").await.concat().replace("\n\n", ""),
        format!("T{}", "x".repeat(45_000))
    );
    // Once here, a longer text in v1 does not send its end after it.
    sqlx::raw_sql("UPDATE crm_interaction SET summary=repeat('y',90000) WHERE title='T'")
        .execute(&v1)
        .await
        .unwrap();
    let again = run(false).await;
    assert!(again.tables.values().all(|t| t.imported == 0), "{again:?}");
}
