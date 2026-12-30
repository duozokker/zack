//! Search while the model still has to read all the pages.
mod search;
use search::{World, copies, model, say};
use std::{sync::Arc, time::Instant};

/// The same workspace with and without its passages. A full scan of the bodies
/// gives the comparison time on this machine, independent of the model.
#[tokio::test(flavor = "multi_thread")]
async fn search_during_backfill_skips_unrelated_bodies() {
    let Some(model) = model() else { return };
    let w = World::new().await;
    let mut pages = Vec::new();
    for n in 0..26 {
        let mut body = match n {
            0 => "The observatory opens at noon. ",
            1 => "Библиотека открывается вечером. ",
            _ => "",
        }
        .to_string();
        for j in 0.. {
            body.push_str(&format!(
                "Route {n} stop {j} by the river. Запись о поездке в город. "
            ));
            if body.len() >= 5923 {
                body.truncate(body.floor_char_boundary(5923));
                break;
            }
        }
        pages.push((format!("Notes {n}"), body));
    }
    let mut tx = w.admin.begin().await.unwrap();
    copies(&mut tx, &w, &model, "page", &pages, 1300).await;
    // The bulk insert can fire the document trigger before its source exists.
    sqlx::query("UPDATE search_sources SET document_rev=rev WHERE workspace_id=$1 AND kind='page'")
        .bind(w.ada.workspace)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    sqlx::query("ANALYZE search_postings,search_documents,search_passages,search_sources,memory_entities,pages")
        .execute(&w.admin).await.unwrap();
    w.sql("DELETE FROM search_unread WHERE workspace_id=$1")
        .await;
    assert!(w.core.model.set(Arc::new(model)).is_ok());
    let mut medians = vec![];
    for stage in ["indexed", "waiting"] {
        if stage == "waiting" {
            w.sql("DELETE FROM search_passages WHERE workspace_id=$1")
                .await;
            w.sql("INSERT INTO search_unread SELECT d.workspace_id,d.id,now() FROM search_documents d JOIN memory_entities e ON e.workspace_id=d.workspace_id AND e.id=d.entity_id WHERE d.workspace_id=$1 AND e.kind='page'").await;
        }
        for query in ["observatory", "библиотека"] {
            let mut samples = vec![];
            for round in 0..6 {
                let start = Instant::now();
                let hits = w.ask(query).await;
                if round > 0 {
                    samples.push(start.elapsed());
                }
                assert!(!hits.is_empty());
            }
            samples.sort();
            say(format!(
                "{stage} {query}: median {:?}, samples {samples:?}",
                samples[2]
            ));
            if stage == "waiting" {
                medians.push(samples[2]);
            }
        }
    }
    // The only matches for these spellings are fuzzy. Every seventh page is private.
    for (query, expected) in [("observatroy", "observatory"), ("библотека", "библиотека")]
    {
        let hits = w.ask(query).await;
        assert!(!hits.is_empty());
        for hit in hits {
            let page = &hit["source"]["ref"].as_str().unwrap()[5..];
            let shared: bool = sqlx::query_scalar("SELECT scope='workspace' AND lower(markdown) LIKE $3 FROM pages WHERE workspace_id=$1 AND id=$2::uuid")
                .bind(w.ada.workspace).bind(page).bind(format!("%{expected}%")).fetch_one(&w.admin).await.unwrap();
            assert!(shared);
        }
    }
    let start = Instant::now();
    w.sql("SELECT sum(word_similarity('observatory',normalized_text)) FROM search_documents WHERE workspace_id=$1").await;
    let scan = start.elapsed();
    say(format!("full body scan {scan:?}"));
    w.teardown().await;
    assert!(
        medians.iter().all(|&t| t < scan / 2),
        "{medians:?} vs {scan:?}"
    );
}
