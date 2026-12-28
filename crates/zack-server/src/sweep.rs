//! What has to happen without a request: overdue records end, and stored webhook
//! transitions get another try.
use crate::webhooks;
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, time::MissedTickBehavior};
use zack_core::{Core, sweep};
use zack_proto::{ErrorCode, Id};

pub const HOURLY: Duration = Duration::from_secs(60 * 60);

/// Runs at once and then every `period`, until `stopping` turns true or its sender
/// is gone. An interrupted sweep rolls back and the next start repeats it.
pub async fn run(
    core: Arc<Core>,
    workspace: Option<Id>,
    period: Duration,
    mut stopping: watch::Receiver<bool>,
) {
    let work = async {
        let mut clock = tokio::time::interval(period);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            clock.tick().await;
            once(&core, workspace).await;
        }
    };
    tokio::select! {
        () = work => {}
        _ = stopping.wait_for(|stop| *stop) => {}
    }
}
async fn once(core: &Core, workspace: Option<Id>) {
    let mut result = due(core, workspace).await;
    for delay in [1, 4] {
        let retry = match &result {
            Ok(report) => report.failed > 0,
            Err(error) => *error == ErrorCode::Unavailable,
        };
        if !retry {
            break;
        }
        tracing::warn!(delay, "sweep unavailable, retrying");
        tokio::time::sleep(Duration::from_secs(delay)).await;
        result = due(core, workspace).await;
    }
    match result {
        Ok(report) => tracing::info!(?report, "sweep"),
        Err(error) if workspace.is_none() => tracing::error!(
            ?error,
            "sweep failed. A login under row security also needs ZACK_WORKSPACE_ID"
        ),
        Err(error) => tracing::error!(?error, "sweep failed, the next run repeats it"),
    }
}
/// Row security hides the list of workspaces from the runtime login, which is why a
/// server for one workspace names it.
async fn due(core: &Core, workspace: Option<Id>) -> Result<sweep::SweepReport, ErrorCode> {
    let Some(id) = workspace else {
        let mut report = sweep::run_sweep_once(core).await?;
        let every: Vec<Id> = sqlx::query_scalar(
            "SELECT DISTINCT workspace_id FROM connector_deliveries WHERE state='pending'",
        )
        .fetch_all(&core.pool)
        .await
        .map_err(crate::db)?;
        for id in every {
            if let Err(error) = webhooks::resume(core, id).await {
                report.failed += 1;
                tracing::warn!(?error, workspace = %id, "webhook transitions postponed");
            }
        }
        return Ok(report);
    };
    let swept = sweep::sweep_workspace(core, id).await;
    webhooks::resume(core, id).await?;
    swept
}
