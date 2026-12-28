//! A replay token selects the same clients, partitions and edits. The server,
//! Postgres workspace, device keys and both SQLite files are fresh per trial.
use super::*;

#[tear_pbt::test]
fn two_desktops_converge_without_silent_loss() {
    use tear_pbt::prelude::*;
    property(gens::vec(gens::u8_range(0..=63), 1..=4), |_, trace| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(play(trace));
    })
    .seed(31804)
    .runs(6)
    .max_shrink_trials(32)
    .slow_case_ms(Some(90_000))
    .total_generation_timeout_ms(Some(300_000))
    .check();
}

async fn play(trace: Vec<u8>) {
    let stack = Stack::new().await;
    stack.issue("Alpha").await;
    stack.issue("Beta").await;
    let (mut a, _) = intercept(&stack).await;
    let (b, _) = intercept(&stack).await;
    let upstream = a.origin.clone();
    let (port, mut relay_task) = relay(&upstream, 0).await;
    a.origin = format!("http://127.0.0.1:{port}");
    let home = Temp::new();
    let (left, right) = (home.0.join("left"), home.0.join("right"));
    let mut offline = window(&a, &left);
    let mut online = window(&b, &right);
    for ui in [&mut offline, &mut online] {
        until(ui, "both issues", |s| s.db.issue("Z-2").is_some()).await;
    }
    let disk = Store::open(Some(&left)).unwrap();
    // A real invalid write must return its full text before it can be dismissed.
    let rejected = "too long".repeat(26);
    edit_title(&mut online, "Z-1", &rejected);
    until(
        &mut online,
        "refusal shown",
        |s| matches!(&s.ov,Some(Overlay::Conflict(p)) if p.input["patch"]["title"] == rejected),
    )
    .await;
    online.state.apply(Act::CloseOverlay);

    for (n, flags) in trace.into_iter().enumerate() {
        let id = if flags & 1 == 0 { "Z-1" } else { "Z-2" };
        let other = if flags & 2 == 0 {
            id
        } else if id == "Z-1" {
            "Z-2"
        } else {
            "Z-1"
        };
        let local = format!("Local {n}-{flags}");
        let remote = format!("Remote {n}-{flags}");
        relay_task.abort();
        assert!(relay_task.await.unwrap_err().is_cancelled());

        // Cancel a local action before sending anything. This also proves the link is down.
        offline.state.apply(Act::Open(id.into()));
        offline.state.comment.text = format!("Cancelled {n}");
        offline.state.apply(Act::Comment);
        until(&mut offline, "cut", |s| s.offline && s.queued == 1).await;
        offline.state.apply(Act::Undo { sure: false });
        until(&mut offline, "cancelled", |s| s.offline && s.queued == 0).await;

        let body = flags & 4 != 0;
        offline.state.apply(Act::Open(id.into()));
        if body {
            offline.state.desc_edit.text = local.clone()
        } else {
            offline.state.title_edit.text = local.clone()
        }
        offline.state.apply(Act::Close);
        until(&mut offline, "queued", |s| s.offline && s.queued == 1).await;
        if flags & 8 != 0 {
            drop(offline);
            offline = window(&a, &left);
            until(&mut offline, "restarted offline", |s| {
                s.offline && s.queued == 1
            })
            .await;
        }
        online.state.apply(Act::Open(other.into()));
        let other_body = flags & 16 != 0;
        if other_body {
            online.state.desc_edit.text = remote.clone()
        } else {
            online.state.title_edit.text = remote.clone()
        }
        write(&stack, &mut online, &right, Act::Close).await;
        let stored = stack.op("issue.get", json!({"ref":other})).await;
        assert_eq!(stored[if other_body { "body" } else { "title" }], remote);

        (_, relay_task) = relay(&upstream, port).await;
        offline.state.live.as_mut().unwrap().vault(false);
        until(&mut offline, "replayed", |s| {
            !s.offline && s.queued == 0 && disk.pending().unwrap().is_empty()
        })
        .await;
        let stored = stack.op("issue.get", json!({"ref":id})).await;
        let field = if body { "body" } else { "title" };
        assert_eq!(stored["comments"]["items"], json!([]));
        if id == other && body == other_body {
            // A lost edit is accounted for only if the actual comparison
            // shown to its author contains the exact submitted text.
            assert_eq!(stored[field], remote);
            assert!(
                matches!(&offline.state.ov,Some(Overlay::Conflict(p)) if p.input["patch"][field] == local)
            );
            offline.state.apply(Act::CloseOverlay);
            until(&mut offline, "kept", |_| {
                disk.conflicts().unwrap().is_empty()
            })
            .await;
        } else {
            assert_eq!(stored[field], local);
            assert!(offline.state.ov.is_none());
        }
        if flags & 32 != 0 {
            drop(online);
            online = window(&b, &right);
        }
        online.state.live.as_mut().unwrap().vault(false);
        for ui in [&mut offline, &mut online] {
            check(&stack, ui, "converged with fresh snapshot").await;
        }
        assert_eq!(offline.state.db, online.state.db);
    }
    relay_task.abort();
}
