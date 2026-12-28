//! The `zack migrate-v1` binary between two temporary databases. Needs `DATABASE_URL`.
#![cfg(feature = "migration")]
#![allow(clippy::disallowed_methods)]
use serde_json::Value;
use sqlx::PgPool;
use std::{path::Path, process::Output};
use uuid::Uuid;

/// The key of the v1 fixture, thirty-two times the byte 1.
const KEK: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
const WRONG: &str = "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk=";

#[tokio::test]
async fn the_binary_imports_a_v1_database_once() {
    let url = std::env::var("DATABASE_URL").expect("live DATABASE_URL");
    let base = url.rsplit_once('/').unwrap().0.to_owned();
    let server = PgPool::connect(&url).await.unwrap();
    let names = ["v1", "v2"].map(|n| format!("zack_test_cli_{n}_{}", Uuid::new_v4().simple()));
    for name in &names {
        let sql = format!("CREATE DATABASE {name}");
        sqlx::query(&sql).execute(&server).await.unwrap();
    }
    let [source, target] = names.clone().map(|n| format!("{base}/{n}"));
    // The databases go away even when an assertion fails.
    let result = tokio::spawn(imports(source, target)).await;
    for name in &names {
        let sql = format!("DROP DATABASE {name} WITH (FORCE)");
        sqlx::query(&sql).execute(&server).await.unwrap();
    }
    result.unwrap();
}

async fn zack(source: &str, mode: &str, env: &[(&str, &str)]) -> Output {
    let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_zack"))
        .args(["migrate-v1", "--from", source, mode])
        .env_clear()
        .envs(env.iter().copied())
        .output()
        .await
        .unwrap();
    // Neither settings nor addresses nor stored values.
    let shown = [&output.stdout[..], &output.stderr[..]].concat();
    let shown = String::from_utf8(shown).unwrap();
    for secret in [KEK, WRONG, "hello-zack", "example.test", "postgres://"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    output
}
fn report(output: &Output) -> Value {
    assert_eq!(output.stdout.iter().filter(|b| **b == b'\n').count(), 1);
    serde_json::from_slice(&output.stdout).unwrap()
}

async fn imports(source: String, target: String) {
    let v1 = PgPool::connect(&source).await.unwrap();
    for sql in [
        include_str!("../../zack-core/tests/fixtures/v1_schema.sql"),
        include_str!("../../zack-core/tests/fixtures/v1_seed.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&v1).await.unwrap();
    }
    let v2 = PgPool::connect(&target).await.unwrap();
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    zack_core::run_migrations(&v2, &migrations).await.unwrap();
    let issues = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM issues")
            .fetch_one(&v2)
            .await
            .unwrap()
    };
    let (kek, db) = (
        ("ZACK_REQUEST_SECRET_KEY", KEK),
        ("DATABASE_URL", target.as_str()),
    );

    // A dry run needs no target. Missing keys are reported and do not fail it.
    let dry = zack(&source, "--dry-run", &[kek]).await;
    assert!(dry.status.success());
    let seen = report(&dry);
    assert_eq!(seen["dry_run"], true);
    assert_eq!(seen["blockers"], serde_json::json!([]));
    assert_eq!(seen["verified_key_versions"], 1);
    let blind = zack(&source, "--dry-run", &[db]).await;
    assert!(blind.status.success());
    assert_eq!(report(&blind)["unreadable_key_versions"], 1);

    // An apply that cannot finish says so and writes nothing.
    let wrong = ("ZACK_REQUEST_SECRET_KEY", WRONG);
    for env in [vec![db], vec![db, wrong]] {
        let stopped = zack(&source, "--apply", &env).await;
        assert_eq!(stopped.status.code(), Some(1));
        let stopped = report(&stopped);
        assert_eq!(stopped["applied"], false);
        assert!(!stopped["blockers"].as_array().unwrap().is_empty());
    }
    for env in [vec![kek], vec![db, ("ZACK_REQUEST_SECRET_KEY", "short")]] {
        let refused = zack(&source, "--apply", &env).await;
        assert_eq!(refused.status.code(), Some(2));
        assert!(refused.stdout.is_empty());
    }
    assert_eq!(issues().await, 0);

    // The previous key opens what v1 had not sealed again yet.
    let rotated = [db, wrong, ("ZACK_PREVIOUS_REQUEST_SECRET_KEY", KEK)];
    let rotated = report(&zack(&source, "--dry-run", &rotated).await);
    assert_eq!(rotated["verified_key_versions"], 1);

    let done = zack(&source, "--apply", &[kek, db]).await;
    assert!(done.status.success());
    let done = report(&done);
    assert_eq!(done["applied"], true);
    assert_eq!(done["tables"]["task"]["imported"], 5);
    assert_eq!(issues().await, 4);
    let again = zack(&source, "--apply", &[kek, db]).await;
    assert!(again.status.success());
    assert_eq!(report(&again)["tables"]["task"]["imported"], 0);
    assert_eq!(issues().await, 4);

    // Contacts follow later on their own, even when something else moved on in v1.
    sqlx::raw_sql(
        "UPDATE task SET title='Changed' WHERE num=1;
         INSERT INTO crm_contact(project_id,name) VALUES('20000000-0000-4000-8000-000000000001','Anna Berg')",
    )
    .execute(&v1)
    .await
    .unwrap();
    assert_eq!(
        zack(&source, "--apply", &[kek, db]).await.status.code(),
        Some(1)
    );
    for imported in [1, 0] {
        let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_zack"))
            .args(["migrate-v1", "--from", &source, "--apply", "--contacts"])
            .env_clear()
            .envs([db])
            .output()
            .await
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            report(&output)["tables"]["crm_contact"]["imported"],
            imported
        );
    }
}
