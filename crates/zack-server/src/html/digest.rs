//! The morning mail: what waits for this person, what is due and what their agents finished. It goes
//! out on workdays at eight in the time zone of the person, only to those who switched it on, and
//! not at all on a morning without anything to say.
//!
//! A mail lies on servers of others, so it holds titles only of issues that the whole workspace reads.
//! Everything else that waits is a number, and its words stay inside Zack.
use super::home::{Shown, chip, needs};
use super::*;
pub use crate::mail::Ready;
use crate::mail::{self, Body, Item, Mail};
use crate::set_scope;
use chrono::NaiveDate;
use sqlx::postgres::PgRow;
use std::time::Duration;
use tokio::sync::watch;
use zack_core::{Core, Principal, issue_acceptor, issue_live};

/// Rows per list. Below it the mail says how many more there are.
const ROWS: usize = 6;
/// A server that was down in the morning still sends until noon, and then not any more.
const HOURS: &str = "extract(hour FROM now() AT TIME ZONE a.digest_zone) BETWEEN 8 AND 11
    AND extract(isodow FROM now() AT TIME ZONE a.digest_zone)<6";

/// Until the server stops. Once a minute is enough for a mail at eight.
pub(crate) async fn run(app: Arc<App>, mut stop: watch::Receiver<bool>) {
    if !mail::ready(&app) {
        return;
    }
    while !*stop.borrow() {
        if tick(&app).await.is_err() {
            tracing::warn!("the morning mail is waiting, trying again");
        }
        tokio::select! {
            _ = stop.changed() => return,
            () = tokio::time::sleep(Duration::from_secs(60)) => {}
        }
    }
}
async fn tick(app: &App) -> Result<(), ErrorCode> {
    let Some(workspace) = app.home().await? else {
        return Ok(());
    };
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    let due: Vec<Id> = sqlx::query_scalar(&format!(
        "SELECT a.id FROM actors a WHERE a.workspace_id=$1 AND a.digest AND a.kind='human' AND a.enabled
           AND a.archived_at IS NULL AND a.verified_email IS NOT NULL AND {HOURS}
           AND a.digest_day IS DISTINCT FROM (now() AT TIME ZONE a.digest_zone)::date"
    ))
    .bind(workspace)
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    drop(tx);
    for actor in due {
        // One person whose mail cannot be written does not keep it from the others.
        if let Err(code) = write(app, workspace, actor).await {
            tracing::warn!(?code, %actor, "a morning mail was not written");
        }
    }
    Ok(())
}

struct Letter {
    to: String,
    title: String,
    line: String,
    lists: Vec<(&'static str, Vec<Item>)>,
}
async fn write(app: &App, workspace: Id, actor: Id) -> Result<(), ErrorCode> {
    if let Some(ready) = today(&app.core, workspace, actor).await? {
        mail::post(app, Id::new_v4(), ready);
    }
    Ok(())
}
/// The mail of today for this person, at most once a day. Without the clock, which only [`run`]
/// looks at.
#[doc(hidden)]
pub async fn today(core: &Core, workspace: Id, actor: Id) -> Result<Option<Ready>, ErrorCode> {
    let mut tx = core.pool.begin().await.map_err(db)?;
    set_scope(&mut tx, workspace, actor).await?;
    // Whoever changes the day sends the mail, so two servers never send it twice.
    let row = sqlx::query(
        "UPDATE actors a SET digest_day=(now() AT TIME ZONE digest_zone)::date
         WHERE workspace_id=$1 AND id=$2 AND digest
           AND digest_day IS DISTINCT FROM (now() AT TIME ZONE digest_zone)::date
         RETURNING name,verified_email,digest_day,digest_language,(SELECT c.id FROM connections c
           WHERE c.workspace_id=$1 AND c.actor_id=$2 AND c.revoked_at IS NULL AND c.archived_at IS NULL
           ORDER BY c.created_at DESC LIMIT 1) AS connection",
    )
    .bind(workspace)
    .bind(actor)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(row) = row else { return Ok(None) };
    // Signed out everywhere: nobody is there to read for.
    let Some(connection) = row.get("connection") else {
        tx.commit().await.map_err(db)?;
        return Ok(None);
    };
    let p = Principal {
        workspace,
        actor,
        connection,
        private: false,
    };
    // Nobody asks for this mail, so it speaks like the window that switched it on.
    let language: Option<String> = row.get("digest_language");
    let ready = crate::lang::follow(language.as_deref(), async {
        let letter = letter(&mut tx, p, &row).await?;
        Ok::<_, ErrorCode>(letter.map(|l| {
            let mail = Mail {
                subject: &l.line,
                title: &l.title,
                line: &format!("{}.", l.line),
                body: Body::Lists(l.lists),
                button: t!("auth.open_zack"),
                link: &core.public_origin,
                foot: t!("company.mail_foot"),
            };
            Ready::new(&core.public_origin, &l.to, &mail)
        }))
    });
    let ready = ready.await?;
    tx.commit().await.map_err(db)?;
    Ok(ready)
}

async fn letter(tx: &mut Tx<'_>, p: Principal, who: &PgRow) -> Result<Option<Letter>, ErrorCode> {
    let viewer = Viewer::load(tx, p).await?;
    let day: NaiveDate = who.get("digest_day");
    let waiting = needs(tx, &viewer, 200, Shown::Elsewhere).await?;
    let due = issues(tx, &viewer, "i.assignee_id=$2 AND i.due_on<=$5", day).await?;
    let handed_in = concat!("i.review_at IS NOT NULL AND ", issue_acceptor!(), "=$2");
    let handed_in = issues(tx, &viewer, handed_in, day).await?;
    let done = finished(tx, &viewer, day).await?;
    let line = sentence(waiting.len(), due.len(), done.len());
    let Some(line) = line else { return Ok(None) };

    let number = |row: &PgRow| {
        row.get::<Option<i64>, _>("number")
            .map(|n| format!("Z-{n}"))
    };
    let join =
        |parts: [Option<String>; 2]| parts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let issue = |row: &PgRow, said: String| Item {
        text: short(row.get("title"), 140),
        note: join([number(row), Some(said)]),
        path: format!("/issues/{}", row.get::<Id, _>("id")),
    };
    let late = due
        .iter()
        .map(|row| issue(row, when(row.get("due_on"), day)));
    let by = |row: &PgRow| {
        let name = short(&crate::spelled(row.get("name")), 60);
        t!("company.mail_finished_by", name = name)
    };
    let ready = done.iter().map(|row| issue(row, by(row)));
    let mut asked = some(
        handed_in
            .iter()
            .map(|row| issue(row, chip("review").into())),
    );
    let inside = waiting.len().saturating_sub(handed_in.len());
    if inside > 0 {
        asked.push(Item {
            text: match asked.is_empty() {
                true => tn!("company.mail_inside", inside),
                false => tn!("company.mail_inside_too", inside),
            },
            note: t!("company.mail_why_inside").into(),
            path: "/".into(),
        });
    }
    let lists = [
        (t!("model.needs_you"), asked),
        (t!("issues.due"), some(late)),
        (t!("company.mail_finished"), some(ready)),
    ];
    let first = who.get::<String, _>("name");
    let first = first.split_whitespace().next().unwrap_or_default();
    Ok(Some(Letter {
        to: who.get("verified_email"),
        title: t!("company.mail_morning", name = short(first, 40)),
        line,
        lists: lists
            .into_iter()
            .filter(|(_, items)| !items.is_empty())
            .collect(),
    }))
}
/// The first ones, and a line for the rest.
fn some(all: impl ExactSizeIterator<Item = Item>) -> Vec<Item> {
    let rest = all.len().saturating_sub(ROWS);
    let mut items: Vec<Item> = all.take(ROWS).collect();
    if rest > 0 {
        items.push(Item {
            text: t!("company.mail_more", count = rest),
            note: t!("company.mail_in_zack").into(),
            path: "/".into(),
        });
    }
    items
}
/// The one line that also is the subject. `None` on a quiet morning.
fn sentence(waiting: usize, due: usize, done: usize) -> Option<String> {
    let mut parts = vec![];
    if waiting > 0 {
        parts.push(tn!("company.mail_waiting", waiting));
    }
    if due > 0 {
        parts.push(tn!("company.mail_due", due));
    }
    if done > 0 {
        parts.push(tn!("company.mail_done", done));
    }
    let last = parts.pop()?;
    Some(match parts.is_empty() {
        true => last,
        false => t!("company.mail_and", first = parts.join(", "), last = last),
    })
}
fn when(due: NaiveDate, today: NaiveDate) -> String {
    match (today - due).num_days() {
        ..=0 => t!("company.mail_today").into(),
        1 => t!("company.mail_yesterday").into(),
        n => t!("company.mail_days_ago", count = n),
    }
}

/// Open issues that `which` names.
async fn issues(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    which: &str,
    day: NaiveDate,
) -> Result<Vec<PgRow>, ErrorCode> {
    let live = issue_live!();
    let from = "LEFT JOIN actors w ON w.workspace_id=i.workspace_id AND w.id=i.assignee_id";
    let which = format!(
        "i.status NOT IN ('done','canceled') AND {live} AND {which} ORDER BY i.due_on,i.number"
    );
    listed(tx, viewer, from, &which, day).await
}
/// What the agents of this person finished since the last workday, which on a Monday is Friday. The
/// log says when and who: an old issue that somebody edits is not finished again, and an undo only
/// puts back what was there.
async fn finished(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    day: NaiveDate,
) -> Result<Vec<PgRow>, ErrorCode> {
    let from = "JOIN LATERAL (SELECT e.actor_id,e.created_at FROM audit_events e
          WHERE e.workspace_id=i.workspace_id AND e.subjects @> ARRAY['issue:'||i.id::text] AND e.op<>'event.undo'
            AND e.safe_changes @> '[{\"field\":\"status\",\"after\":\"done\"}]'
          ORDER BY e.sync_seq DESC,e.id DESC LIMIT 1) d ON true
        JOIN actors w ON w.workspace_id=i.workspace_id AND w.id=d.actor_id";
    let since = "now()-CASE WHEN extract(isodow FROM $5::date)=1 THEN interval '3 days' ELSE interval '1 day' END";
    // The change of the issue is as new as its end, so the log is read for few.
    let which = format!(
        "i.status='done' AND i.archived_at IS NULL AND i.updated_at>{since} AND d.created_at>{since}
           AND w.owner_id=$2 ORDER BY d.created_at DESC,i.number"
    );
    listed(tx, viewer, from, &which, day).await
}
/// Only what the whole workspace reads.
async fn listed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    from: &str,
    which: &str,
    day: NaiveDate,
) -> Result<Vec<PgRow>, ErrorCode> {
    sqlx::query(&format!(
        "SELECT i.id,i.number,i.title,i.due_on,w.name FROM issues i {from}
         WHERE i.workspace_id=$1 AND i.scope='workspace' AND {} AND $5::date IS NOT NULL AND {which} LIMIT 100",
        open_sql("'issue'", "i.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(day)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subject_says_it_all_and_a_quiet_morning_says_nothing() {
        assert_eq!(sentence(0, 0, 0), None);
        assert_eq!(sentence(1, 0, 0).unwrap(), "1 thing needs you");
        let all = "2 things need you, 1 issue is due and 3 issues are finished";
        assert_eq!(sentence(2, 1, 3).unwrap(), all);
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        assert_eq!(when(day(28), day(29)), "due yesterday");
        assert_eq!(when(day(29), day(29)), "due today");
    }
}
