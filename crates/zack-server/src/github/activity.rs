//! Signed events other than pull requests. A check or review only describes a
//! commit already linked to a shared issue. Neither can create a link.
use super::*;
use zack_core::Principal;
use zack_proto::{IssueTransitionInput, Proof, Ref};

pub(super) struct Bound {
    pub repo: i64,
    pub name: String,
    pub installation: i64,
    pub connector: Id,
    pub revision: i64,
    pub project: Id,
    pub principal: Principal,
    pub comments: bool,
    on_open: Option<Status>,
}

pub(super) async fn bound(
    tx: &mut Tx<'_>,
    workspace: Id,
    repo: i64,
    app_id: Id,
) -> Result<Option<Bound>, ErrorCode> {
    let row=sqlx::query(
        "SELECT r.full_name,r.installation_id,c.id,c.rev,c.config,r.actor_id,r.connection_id,
                a.can_comment AND coalesce(r.comments_rev=c.rev,false) AS comments
         FROM github_repositories r
         JOIN github_apps a ON a.workspace_id=$1 AND a.id=$3 AND a.ended_at IS NULL AND a.trouble IS NULL
         JOIN github_installations n ON n.workspace_id=$1 AND n.installation_id=r.installation_id AND n.state='active'
         JOIN connectors c ON c.workspace_id=$1 AND c.id=r.connector_id AND c.enabled AND c.archived_at IS NULL
             AND c.config->>'installation_id'=r.installation_id::text AND c.config->>'repo_id'=r.repo_id::text
         JOIN projects p ON p.workspace_id=$1 AND p.id::text=c.config->>'project' AND p.archived_at IS NULL
         WHERE r.workspace_id=$1 AND r.repo_id=$2 AND NOT r.gone")
        .bind(workspace).bind(repo).bind(app_id).fetch_optional(&mut **tx).await.map_err(db)?;
    let Some(row) = row else { return Ok(None) };
    let Ok(Config::Github {
        project, on_open, ..
    }) = serde_json::from_value(row.get("config"))
    else {
        return Ok(None);
    };
    let principal = Principal {
        workspace,
        actor: row.get("actor_id"),
        connection: row.get("connection_id"),
        private: false,
    };
    if webhooks::source_ended(tx, workspace, principal.actor, principal.connection)
        .await?
        .is_some()
    {
        return Ok(None);
    }
    Ok(Some(Bound {
        repo,
        name: row.get("full_name"),
        installation: row.get("installation_id"),
        connector: row.get("id"),
        revision: row.get("rev"),
        project,
        principal,
        comments: row.get("comments"),
        on_open,
    }))
}

pub(super) async fn receive(
    app: &App,
    workspace: Id,
    connected: &Connected,
    kind: &str,
    delivery: &str,
    body: &[u8],
) -> Result<(), Problem> {
    let v: Value = serde_json::from_slice(body).map_err(|_| InvalidInput)?;
    let (Some(repo), Some(installation)) = (
        v["repository"]["id"].as_i64(),
        v["installation"]["id"].as_i64(),
    ) else {
        return Ok(());
    };
    // A signed branch creation in the installation itself already proves write access.
    if kind == "create" && v["ref_type"] != "branch" {
        return Ok(());
    }
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    lock(&mut tx, workspace).await?;
    let Some(b) = bound(&mut tx, workspace, repo, connected.id)
        .await?
        .filter(|b| b.installation == installation)
    else {
        return Ok(());
    };
    let mut named = BTreeMap::new();
    if kind == "create" {
        named = issue_keys::read(
            &mut tx,
            workspace,
            b.connector,
            v["ref"].as_str().unwrap_or_default(),
            "",
        )
        .await?;
        if !named.values().any(|start| *start) {
            return Ok(());
        }
    }
    let safe = json!({"event":kind,"repo_id":repo.to_string()});
    let webhooks::Intake::New(id) =
        webhooks::intake(&mut tx, workspace, b.connector, delivery, body, &safe).await?
    else {
        return Ok(());
    };
    crate::set_scope(&mut tx, workspace, b.principal.actor).await?;
    let hints = match kind {
        "create" => branch(app, &mut tx, &b, id, named).await?,
        "issue_comment" => exchange_data::incoming(app, &mut tx, &b, &v).await?,
        _ => feedback(&mut tx, &b, kind, &v).await?.into_iter().collect(),
    };
    webhooks::settle(&mut tx, workspace, id, "processed").await?;
    tx.commit().await.map_err(db)?;
    for h in hints {
        app.core.publish_hint(h);
    }
    Ok(())
}

async fn branch(
    app: &App,
    tx: &mut Tx<'_>,
    b: &Bound,
    id: Id,
    named: BTreeMap<u32, bool>,
) -> Result<Vec<Hint>, ErrorCode> {
    let mut hints = vec![];
    if b.on_open != Some(Status::InProgress) {
        return Ok(hints);
    }
    for (number, start) in named {
        if !start {
            continue;
        }
        let row:Option<(Id,i64)>=sqlx::query_as(
            "SELECT id,rev FROM issues WHERE workspace_id=$1 AND project_id=$2 AND number=$3
               AND scope='workspace' AND archived_at IS NULL AND status IN ('triage','backlog','todo')")
            .bind(b.principal.workspace).bind(b.project).bind(i64::from(number)).fetch_optional(&mut **tx).await.map_err(db)?;
        let Some((issue, rev)) = row else { continue };
        let input = Input::IssueTransition(Box::new(IssueTransitionInput {
            id: issue,
            expected: Rev::new(rev)?,
            status: Status::InProgress,
            evidence: Some(Proof {
                note: "GitHub moved it to In progress when the branch was created".into(),
                source_ref: Ref::Object {
                    kind: "connector".into(),
                    id: b.connector,
                },
                quote: None,
            }),
        }));
        let envelope = zack_core::Envelope {
            input,
            idempotency_key: Some(format!("github:branch:{id}:{issue}")),
        };
        let mut savepoint = sqlx::Acquire::begin(&mut *tx).await.map_err(db)?;
        match app.core.within(&mut savepoint, b.principal, envelope).await {
            Ok((_, hint)) => {
                savepoint.commit().await.map_err(db)?;
                hints.extend(hint);
            }
            Err(Unavailable) => return Err(Unavailable),
            Err(_) => savepoint.rollback().await.map_err(db)?,
        }
    }
    Ok(hints)
}

struct Signal<'a> {
    sha: &'a str,
    number: Option<i64>,
    key: String,
    state: &'static str,
    order: i64,
}
fn signal<'a>(kind: &str, v: &'a Value) -> Option<Signal<'a>> {
    if kind == "check_run" {
        let c = &v["check_run"];
        let (state, order) = match c["status"].as_str()? {
            "completed" => (
                match c["conclusion"].as_str()? {
                    "success" => "passed",
                    "neutral" | "skipped" => "skipped",
                    _ => "failed",
                },
                2,
            ),
            "queued" | "in_progress" | "waiting" | "pending" | "requested" => ("pending", 1),
            _ => return None,
        };
        // A rerun gets a new ID. Group by suite, app and check name so a successful
        // rerun can replace a failure, even when the first run arrives late.
        let id = c["id"].as_i64()?;
        let key = match (c["app"]["id"].as_i64(), c["name"].as_str()) {
            (Some(app), Some(name)) => format!(
                "{app}:{}:{}",
                c["check_suite"]["id"].as_i64().unwrap_or(0),
                hex::encode(crate::keys::sha256(name.as_bytes()))
            ),
            _ => id.to_string(),
        };
        let order = id.checked_mul(3)?.checked_add(order)?;
        Some(Signal {
            sha: c["head_sha"].as_str()?,
            number: None,
            key,
            state,
            order,
        })
    } else {
        let r = &v["review"];
        if !matches!(
            r["author_association"].as_str()?,
            "OWNER" | "MEMBER" | "COLLABORATOR"
        ) {
            return None;
        }
        let state = match r["state"].as_str()? {
            "approved" => "approved",
            "changes_requested" => "changes_requested",
            "dismissed" => "dismissed",
            "commented" => "commented",
            _ => return None,
        };
        let order = r["id"]
            .as_i64()?
            .checked_mul(2)?
            .checked_add(i64::from(state == "dismissed"))?;
        Some(Signal {
            sha: r["commit_id"].as_str()?,
            number: Some(v["pull_request"]["number"].as_i64()?),
            key: r["user"]["id"].as_i64()?.to_string(),
            state,
            order,
        })
    }
}
async fn feedback(
    tx: &mut Tx<'_>,
    b: &Bound,
    kind: &str,
    v: &Value,
) -> Result<Option<Hint>, ErrorCode> {
    let Some(s) = signal(kind, v).filter(|s| !s.sha.is_empty()) else {
        return Ok(None);
    };
    let changed = apply(tx, b, s).await?;
    announce(tx, b.principal.workspace, &changed, &[]).await
}

async fn apply(tx: &mut Tx<'_>, b: &Bound, s: Signal<'_>) -> Result<Vec<(Id, i64)>, ErrorCode> {
    let column = if s.number.is_some() {
        "reviews"
    } else {
        "checks"
    };
    let changed:Vec<(Id,i64)>=sqlx::query_as(&format!(
        "UPDATE pr_links l SET {column}=jsonb_set({column},ARRAY[$6::text],$7),rev=l.rev+1,updated_at=clock_timestamp()
         FROM issues i WHERE l.workspace_id=$1 AND l.connector_id=$2 AND l.head_sha=$3
         AND ($4::bigint IS NULL OR l.pr_number=$4) AND l.archived_at IS NULL AND l.repo_id=$9
         AND i.workspace_id=$1 AND i.id=l.issue_id AND i.scope='workspace' AND i.project_id=$5 AND i.archived_at IS NULL
         AND coalesce(({column}->$6::text->>'order')::bigint,0)<$8
         AND ($7::jsonb->>'state'<>'commented' OR coalesce({column}->$6::text->>'state','') NOT IN ('approved','changes_requested'))
         RETURNING l.id,l.rev"))
        .bind(b.principal.workspace).bind(b.connector).bind(s.sha).bind(s.number).bind(b.project).bind(s.key)
        .bind(json!({"state":s.state,"order":s.order})).bind(s.order).bind(b.repo.to_string()).fetch_all(&mut **tx).await.map_err(db)?;
    Ok(changed)
}

/// Merge completed and running checks that predate the link, using the same ordering
/// as webhooks. Never hold a workspace or database connection while asking GitHub.
pub(super) async fn load_checks(
    app: &App,
    workspace: Id,
    connected: &Connected,
    repo: i64,
    installation: i64,
    sha: &str,
) -> Result<(), ErrorCode> {
    if sha.is_empty() || !sha.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(());
    }
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let Some(binding) = bound(&mut tx, workspace, repo, connected.id)
        .await?
        .filter(|b| b.installation == installation)
    else {
        return Ok(());
    };
    drop(tx);
    let jwt = app_token(connected)?;
    let token = grant(
        app,
        &jwt,
        installation,
        json!({"repository_ids":[repo],"permissions":{"checks":"read"}}),
    )
    .await?;
    let mut reports = Vec::new();
    for page in 1.. {
        let path = format!(
            "/repos/{}/commits/{sha}/check-runs?per_page=100&page={page}",
            binding.name
        );
        let (status, bytes) = call(
            app,
            "checks",
            Method::GET,
            &path,
            Some(token.expose()),
            None,
        )
        .await?;
        if status != 200 {
            return Err(Unavailable);
        }
        #[derive(Deserialize)]
        struct Runs {
            check_runs: Vec<Value>,
            total_count: usize,
        }
        let runs: Runs = serde_json::from_slice(&bytes).map_err(|_| Unavailable)?;
        let finished = runs.check_runs.len() < 100 || page * 100 >= runs.total_count;
        for check in runs.check_runs {
            if check["head_sha"] == sha {
                reports.push(json!({"check_run":check}));
            }
        }
        if finished {
            break;
        }
    }
    if reports.is_empty() {
        return Ok(());
    }
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    lock(&mut tx, workspace).await?;
    let Some(b) = bound(&mut tx, workspace, repo, connected.id)
        .await?
        .filter(|b| {
            b.installation == installation
                && b.connector == binding.connector
                && b.revision == binding.revision
        })
    else {
        return Ok(());
    };
    let mut changed = BTreeMap::new();
    for report in &reports {
        if let Some(s) = signal("check_run", report) {
            changed.extend(apply(&mut tx, &b, s).await?);
        }
    }
    let changes = changed.into_iter().collect::<Vec<_>>();
    let hint = announce(&mut tx, workspace, &changes, &[]).await?;
    tx.commit().await.map_err(db)?;
    if let Some(hint) = hint {
        app.core.publish_hint(hint);
    }
    Ok(())
}
