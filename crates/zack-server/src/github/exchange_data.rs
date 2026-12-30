//! Only a bound repository can import issues. Comments need a second decision
//! for that binding. Only the author can send a comment, to one named thread.
use super::{
    activity::{Bound, bound},
    *,
};
use zack_proto::{IssueCommentInput, IssueCreateInput};

async fn token(
    app: &App,
    connected: &Connected,
    b: &Bound,
    access: &str,
) -> Result<Secret, ErrorCode> {
    let permissions = if access == "write" {
        json!({"issues":"write","pull_requests":"write"})
    } else {
        json!({"issues":"read"})
    };
    let wish = json!({"repository_ids":[b.repo],"permissions":permissions});
    grant(app, &app_token(connected)?, b.installation, wish).await
}

pub(crate) async fn consent(
    app: &App,
    caller: &Caller,
    repo: i64,
    rev: i64,
    enable: bool,
) -> Result<(), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    lock(&mut tx, p.workspace).await?;
    let result = sqlx::query(
        "UPDATE github_repositories r SET comments_rev=CASE WHEN $4 THEN $3 ELSE NULL END
         FROM connectors c,github_apps a
         WHERE r.workspace_id=$1 AND r.repo_id=$2 AND c.workspace_id=$1 AND c.id=r.connector_id
           AND c.enabled AND c.rev=$3 AND a.workspace_id=$1 AND a.ended_at IS NULL AND a.can_comment
           AND NOT r.gone AND c.archived_at IS NULL",
    )
    .bind(p.workspace)
    .bind(repo)
    .bind(rev)
    .bind(enable)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    if result.rows_affected() != 1 {
        return Err(StaleRevision);
    }
    tx.commit().await.map_err(db)?;
    tracing::info!(target:"security",workspace=%p.workspace,actor=%p.actor,repo,enable,"GitHub comment sharing changed");
    Ok(())
}

fn author(user: &Value) -> Option<&str> {
    user["login"].as_str().and_then(zack_i18n::github::login)
}

fn attributed(header: String, text: &str) -> String {
    if text.trim().is_empty() {
        return header;
    }
    let quote = crate::quoted(text);
    from_github(format!("{header}\n\n{}", quote.trim_end()))
}

/// Leave room for the source notice in the same 4,000 character limit as a Zack comment.
fn from_github(mut body: String) -> String {
    const END: &str = "\n\n[Cut here. The rest is on GitHub.]";
    if let Some((end, _)) = body.char_indices().nth(4000 - END.len())
        && body[end..].chars().nth(END.len()).is_some()
    {
        body.truncate(end);
        body.push_str(END);
    }
    body
}

/// Page through open issues in creation order. Each page commits atomically.
/// Repeating the import never overwrites a local edit.
pub(crate) async fn import(
    app: &App,
    caller: &Caller,
    repo: i64,
    rev: i64,
    page: u32,
) -> Result<(usize, bool), ErrorCode> {
    let p = caller.principal;
    let connected = connected(app, p.workspace).await?.ok_or(NotFound)?;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let b = bound(&mut tx, p.workspace, repo, connected.id)
        .await?
        .filter(|b| b.revision == rev)
        .ok_or(StaleRevision)?;
    drop(tx);
    let read = token(app, &connected, &b, "read").await?;
    let path = format!(
        "/repos/{}/issues?state=open&sort=created&direction=asc&per_page=100&page={page}",
        b.name
    );
    let (status, bytes) =
        call(app, "issues", Method::GET, &path, Some(read.expose()), None).await?;
    if status != 200 {
        return Err(Unavailable);
    }
    let rows: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| Unavailable)?;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    lock(&mut tx, p.workspace).await?;
    bound(&mut tx, p.workspace, repo, connected.id)
        .await?
        .filter(|now| {
            now.revision == rev
                && now.connector == b.connector
                && now.installation == b.installation
                && now.name == b.name
        })
        .ok_or(StaleRevision)?;
    let mut hints = vec![];
    for row in rows
        .iter()
        .filter(|row| row["pull_request"].is_null() && row["state"] == "open")
    {
        let Some(n) = row["number"].as_i64().filter(|n| *n > 0) else {
            continue;
        };
        let Some(title) = row["title"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let already:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM github_issues WHERE workspace_id=$1 AND repo_id=$2 AND number=$3)")
            .bind(p.workspace).bind(repo).bind(n).fetch_one(&mut *tx).await.map_err(db)?;
        if already {
            continue;
        }
        let id = Id::new_v4();
        let repo_name = &b.name;
        // GitHub may omit a deleted account. Never credit the importer instead.
        let login = author(&row["user"]).unwrap_or("[unknown]");
        let header = format!(
            "GitHub · {login} opened {repo_name}#{n}\nhttps://github.com/{repo_name}/issues/{n}"
        );
        let body = attributed(header, row["body"].as_str().unwrap_or_default());
        let input: IssueCreateInput =
            serde_json::from_value(json!({"id":id,"mode":"commit","fields":{
                "title":zack_core::sources::short(title,180),"body":body,"project":b.project
            }}))
            .map_err(|_| InvalidInput)?;
        let envelope = zack_core::Envelope {
            input: Input::IssueCreate(Box::new(input)),
            idempotency_key: Some(format!("github:import:{id}")),
        };
        let (_, hint) = app.core.within(&mut tx, p, envelope).await?;
        hints.extend(hint);
        sqlx::query(
            "INSERT INTO github_issues(workspace_id,repo_id,number,issue_id) VALUES($1,$2,$3,$4)",
        )
        .bind(p.workspace)
        .bind(repo)
        .bind(n)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    let count = hints.len();
    for h in hints {
        app.core.publish_hint(h)
    }
    Ok((count, rows.len() == 100))
}

/// Never reflect a bot's post or a stranger's words into a workspace.
pub(super) async fn incoming(
    app: &App,
    tx: &mut Tx<'_>,
    b: &Bound,
    v: &Value,
) -> Result<Vec<Hint>, ErrorCode> {
    let c = &v["comment"];
    if !b.comments
        || v["action"] != "created"
        || c["user"]["type"] != "User"
        || !matches!(
            c["author_association"].as_str(),
            Some("OWNER" | "MEMBER" | "COLLABORATOR")
        )
    {
        return Ok(vec![]);
    }
    let (Some(n), Some(external), Some(login), Some(text)) = (
        v["issue"]["number"].as_i64(),
        c["id"].as_i64(),
        author(&c["user"]),
        c["body"].as_str().map(str::trim).filter(|s| !s.is_empty()),
    ) else {
        return Ok(vec![]);
    };
    let p = b.principal;
    let body = attributed(format!("GitHub · {login} on {}#{n}", b.name), text);
    let origin = format!("in:{}:{external}", b.repo);
    let issues:Vec<Id>=sqlx::query_scalar(
        "SELECT i.id FROM issues i WHERE i.workspace_id=$1 AND i.scope='workspace' AND i.project_id=$2 AND i.archived_at IS NULL
           AND (EXISTS(SELECT FROM pr_links l WHERE l.workspace_id=$1 AND l.connector_id=$3 AND l.pr_number=$4
                     AND l.issue_id=i.id AND l.archived_at IS NULL AND l.by_name)
             OR EXISTS(SELECT FROM github_issues g WHERE g.workspace_id=$1 AND g.repo_id=$5 AND g.number=$4 AND g.issue_id=i.id))
           AND NOT EXISTS(SELECT FROM comments c WHERE c.workspace_id=$1 AND c.issue_id=i.id AND c.github_origin=$6)")
        .bind(p.workspace).bind(b.project).bind(b.connector).bind(n).bind(b.repo).bind(&origin)
        .fetch_all(&mut **tx).await.map_err(db)?;
    let mut hints = vec![];
    for issue in issues {
        let id = Id::new_v4();
        let input = Input::IssueComment(Box::new(IssueCommentInput {
            id,
            issue,
            body: body.clone(),
            evidence: None,
            link_pr: None,
        }));
        let envelope = zack_core::Envelope {
            input,
            idempotency_key: Some(format!("github:comment:{id}")),
        };
        hints.extend(app.core.within(tx, p, envelope).await?.1);
        sqlx::query("UPDATE comments SET github_origin=$3 WHERE workspace_id=$1 AND id=$2")
            .bind(p.workspace)
            .bind(id)
            .bind(&origin)
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    Ok(hints)
}

pub(crate) type Target = (i64, String, i64, i64);
pub(crate) async fn targets(tx: &mut Tx<'_>, ws: Id, issue: Id) -> Result<Vec<Target>, ErrorCode> {
    sqlx::query_as(
        "SELECT r.repo_id,r.full_name,t.number,c.rev FROM issues i
         JOIN github_repositories r ON r.workspace_id=$1 AND NOT r.gone
         JOIN connectors c ON c.workspace_id=$1 AND c.id=r.connector_id AND c.enabled AND c.archived_at IS NULL
            AND c.rev=r.comments_rev AND c.config->>'project'=i.project_id::text AND c.config->>'repo_id'=r.repo_id::text
            AND c.config->>'installation_id'=r.installation_id::text
         JOIN github_installations n ON n.workspace_id=$1 AND n.installation_id=r.installation_id AND n.state='active'
         CROSS JOIN LATERAL (
            SELECT l.pr_number AS number FROM pr_links l WHERE l.workspace_id=$1 AND l.issue_id=i.id AND l.connector_id=c.id AND l.by_name AND l.archived_at IS NULL
            UNION SELECT g.number FROM github_issues g WHERE g.workspace_id=$1 AND g.repo_id=r.repo_id AND g.issue_id=i.id
         ) t
         WHERE i.workspace_id=$1 AND i.id=$2 AND i.scope='workspace' AND i.archived_at IS NULL ORDER BY r.full_name,t.number")
        .bind(ws).bind(issue).fetch_all(&mut **tx).await.map_err(db)
}

pub(crate) enum Post {
    Sent(Id),
    Refused(Id),
}
pub(crate) async fn share(
    app: &App,
    caller: &Caller,
    comment: Id,
    comment_rev: i64,
    repo: i64,
    number: i64,
    rev: i64,
) -> Result<Post, ErrorCode> {
    let p = caller.principal;
    let connected = connected(app, p.workspace).await?.ok_or(NotFound)?;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let b = bound(&mut tx, p.workspace, repo, connected.id)
        .await?
        .filter(|b| b.revision == rev && b.comments)
        .ok_or(Forbidden)?;
    drop(tx);
    let write = token(app, &connected, &b, "write").await?;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    lock(&mut tx, p.workspace).await?;
    bound(&mut tx, p.workspace, repo, connected.id)
        .await?
        .filter(|now| {
            now.comments
                && now.revision == rev
                && now.connector == b.connector
                && now.name == b.name
                && now.installation == b.installation
        })
        .ok_or(Forbidden)?;
    let (issue, text): (Id, String) = sqlx::query_as(
        "UPDATE comments SET github_origin=$4 WHERE workspace_id=$1 AND id=$2 AND author_id=$3
           AND github_origin IS NULL AND archived_at IS NULL AND rev=$5 RETURNING issue_id,body",
    )
    .bind(p.workspace)
    .bind(comment)
    .bind(p.actor)
    .bind(format!("out:{repo}:{number}"))
    .bind(comment_rev)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?
    .ok_or(Forbidden)?;
    if !targets(&mut tx, p.workspace, issue)
        .await?
        .contains(&(repo, b.name.clone(), number, rev))
    {
        return Err(Forbidden);
    }
    // Claim before posting. Even a lost response must not trigger a second publication.
    tx.commit().await.map_err(db)?;
    let path = format!("/repos/{}/issues/{number}/comments", b.name);
    let body = json!({"body":format!("{} via Zack:\n\n{text}",caller.name)});
    let (status, _) = call(
        app,
        "comment",
        Method::POST,
        &path,
        Some(write.expose()),
        Some(body),
    )
    .await?;
    match status {
        201 => Ok(Post::Sent(issue)),
        400..=499 => {
            // A definitive refusal is safe to retry. A timeout or server error is ambiguous.
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            sqlx::query("UPDATE comments SET github_origin=NULL WHERE workspace_id=$1 AND id=$2 AND author_id=$3 AND github_origin=$4")
                .bind(p.workspace).bind(comment).bind(p.actor).bind(format!("out:{repo}:{number}"))
                .execute(&mut *tx).await.map_err(db)?;
            tx.commit().await.map_err(db)?;
            Ok(Post::Refused(issue))
        }
        _ => Err(Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn github_authors_always_stay_on_the_source_line() {
        assert_eq!(author(&json!({"login":"worker[bot]"})), Some("worker[bot]"));
        for user in [
            Value::Null,
            json!({"login":"someone\nMira"}),
            json!({"login":""}),
        ] {
            assert_eq!(author(&user), None);
        }
        assert_eq!(attributed("source".into(), ""), "source");
    }

    #[test]
    fn github_imports_mark_the_cut_without_splitting_a_character() {
        let exact = "ü".repeat(4000);
        assert_eq!(from_github(exact.clone()), exact);
        let clipped = from_github(exact + "!");
        assert_eq!(clipped.chars().count(), 4000);
        assert!(clipped.ends_with("[Cut here. The rest is on GitHub.]"));
    }
}
