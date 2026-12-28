//! Projects nobody touches step aside, and come back with the next thing that happens in them.

use crate::access::{db, json, object};
use crate::projects::told;
use crate::sync::{Audience, Frame, Origin, diff};
use crate::{Tx, human_of, issue_asked, ready};
use std::collections::BTreeMap;
use zack_proto::{EntityKind, ErrorCode, Id, SignalKind, Time};

const QUIET_DAYS: i64 = 14;

/// The projects in which something happened, by the entries of alias `e` that match. A sweep is no
/// sign of life. An issue or page that left a project happened in that one too.
macro_rules! touched {
    ($entries:literal) => {
        concat!(
            "WITH entries AS MATERIALIZED (
               SELECT e.subjects,e.safe_changes FROM audit_events e
               WHERE e.workspace_id=$1 AND e.op NOT LIKE 'sweep.%' AND ", $entries, "
             ), refs AS MATERIALIZED (
               SELECT DISTINCT split_part(s,':',1) AS kind,
                 CASE WHEN s ~ '^[a-z_]+:[0-9a-f-]{36}$' THEN split_part(s,':',2)::uuid END AS id
               FROM entries,unnest(subjects) s
             ), left_behind AS (
               SELECT CASE WHEN c->>'before' ~ '^[0-9a-f-]{36}$' THEN (c->>'before')::uuid END AS id
               FROM entries,jsonb_array_elements(safe_changes) c WHERE c->>'field'='project'
             )
             SELECT id FROM refs WHERE kind='project'
             UNION SELECT id FROM left_behind
             UNION SELECT i.project_id FROM refs r JOIN issues i ON i.workspace_id=$1 AND i.id=r.id WHERE r.kind='issue'
             UNION SELECT i.project_id FROM refs r JOIN comments c ON c.workspace_id=$1 AND c.id=r.id
               JOIN issues i ON i.workspace_id=$1 AND i.id=c.issue_id WHERE r.kind='comment'
             UNION SELECT i.project_id FROM refs r JOIN requests q ON q.workspace_id=$1 AND q.id=r.id
               JOIN issues i ON i.workspace_id=$1 AND i.id=q.issue_id WHERE r.kind='request'
             UNION SELECT p.project_id FROM refs r JOIN pages p ON p.workspace_id=$1 AND p.id=r.id WHERE r.kind='page'
             UNION SELECT p.project_id FROM refs r JOIN memory_facts f ON f.workspace_id=$1 AND f.id=r.id
               JOIN pages p ON p.workspace_id=$1 AND p.id=f.page_id WHERE r.kind='fact'
             UNION SELECT m.project_id FROM refs r JOIN milestones m ON m.workspace_id=$1 AND m.id=r.id WHERE r.kind='milestone'
             UNION SELECT c.project_id FROM refs r JOIN cycles c ON c.workspace_id=$1 AND c.id=r.id WHERE r.kind='cycle'
             UNION SELECT k.project_id FROM refs r JOIN contacts k ON k.workspace_id=$1 AND k.id=r.id WHERE r.kind='contact'
             UNION SELECT k.project_id FROM refs r JOIN contact_notes n ON n.workspace_id=$1 AND n.id=r.id
               JOIN contacts k ON k.workspace_id=$1 AND k.id=n.contact_id WHERE r.kind='contact_note'
             UNION SELECT (c.config->>'project')::uuid FROM refs r JOIN connectors c ON c.workspace_id=$1 AND c.id=r.id
               WHERE r.kind='connector'
             UNION SELECT CASE WHEN o.op='project.save' THEN o.target_id ELSE coalesce(i.project_id,p.project_id,
                 (o.frozen_input->'fields'->>'project')::uuid,(o.frozen_input->>'project')::uuid) END
               FROM refs r JOIN proposals o ON o.workspace_id=$1 AND o.id=r.id
               LEFT JOIN issues i ON i.workspace_id=$1 AND i.id=o.target_id
               LEFT JOIN pages p ON p.workspace_id=$1 AND p.id=o.target_id WHERE r.kind='proposal'"
        )
    };
}

/// A project with its name and the person who leads it, if there is one.
type Still = (Id, String, Option<Id>);
/// What the options of the question mean, and what they say.
const ARCHIVE: (&str, &str) = ("archive", "Archive them");
const KEEP: (&str, &str) = ("keep", "Keep them");
/// How many names a question holds. The project list has the rest.
const NAMED: usize = 8;

/// What a sweep did.
#[derive(Default)]
pub(crate) struct Swept {
    pub archived: u32,
    /// Questions asked, and questions taken back.
    pub asked: u32,
    pub closed: u32,
    /// An answer was used up, and nothing else has to have happened.
    pub settled: bool,
}

/// Archive every project without an entry for two weeks and tell its lead, or the owners of the
/// workspace if it has none. Whatever still waits for somebody, or for a day to come, keeps a project
/// here. More than half of all projects at once is no quiet project any more, so an owner decides that.
///
/// The yes counts for the projects that the question named, one time, and only from somebody who is an
/// owner now. All others are a new question.
pub(crate) async fn sweep(tx: &mut Tx<'_>, workspace: Id, time: Time) -> Result<Swept, ErrorCode> {
    let since = time - chrono::Duration::days(QUIET_DAYS);
    let mut done = Swept::default();
    let owners = owners(tx, workspace).await?;
    let mut agreed: Option<Vec<Id>> = None;
    let mut refused = false;
    let question: Option<Id> = sqlx::query_scalar("SELECT quiet_ask FROM workspaces WHERE id=$1")
        .bind(workspace)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    if let Some(id) = question {
        let q = crate::requests::asked(tx, workspace, id).await?;
        let owner = q.to.is_some_and(|to| owners.contains(&to));
        let yes = q.choice.as_deref() == Some(ARCHIVE.0);
        // Nothing happens while the owner thinks about it. A no gives all of them two more weeks. From
        // somebody who is no owner any more nothing counts, neither a word nor silence.
        if owner && (q.open || !yes && q.at > since) {
            return Ok(done);
        }
        refused = owner && !q.open && !yes;
        if q.open {
            crate::requests::unask(tx, workspace, id).await?;
            done.closed = 1;
        } else if yes {
            agreed = owner.then_some(q.names);
        }
        if !refused {
            done.settled = true;
            set_question(tx, workspace, None).await?;
        }
    }
    let mut quiet = candidates(tx, workspace, time, since).await?;
    if let Some(names) = &agreed {
        quiet.retain(|q| names.contains(&q.0));
    }
    let Some(owner) = owners.first().filter(|_| !quiet.is_empty()) else {
        return Ok(done);
    };
    let by = |actor: Id| Origin {
        workspace,
        actor,
        connection: None,
    };
    let all: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM projects WHERE workspace_id=$1 AND archived_at IS NULL",
    )
    .bind(workspace)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if quiet.len() as i64 * 2 > all && agreed.is_none() {
        // Once is enough. Whoever said no does not have to say it again.
        if refused {
            return Ok(done);
        }
        let names: Vec<&str> = quiet.iter().take(NAMED).map(|q| q.1.as_str()).collect();
        let more = match quiet.len().saturating_sub(NAMED) {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        let question = format!(
            "Nothing happened in {} of {all} projects for two weeks. Archive them? {}{more}",
            quiet.len(),
            names.join(", ")
        );
        let deadline = time + chrono::Duration::days(QUIET_DAYS);
        let ids: Vec<Id> = quiet.iter().map(|q| q.0).collect();
        let options = [ARCHIVE, KEEP];
        let ask =
            crate::requests::ask_owner(tx, by(*owner), question, options, &ids, deadline).await?;
        set_question(tx, workspace, Some(ask)).await?;
        done.asked = 1;
        return Ok(done);
    }
    // Everybody hears of their projects in one notice, however many there are.
    let mut news: BTreeMap<Id, Vec<(Id, &Still)>> = BTreeMap::new();
    for project in &quiet {
        let people = match &project.2 {
            Some(lead) => std::slice::from_ref(lead),
            None => &owners[..],
        };
        let mut frame = Frame::default();
        let event = turn(tx, workspace, &mut frame, project.0, true).await?;
        frame.stage(tx, by(people[0])).await?;
        for person in people {
            news.entry(*person).or_default().push((event, project));
        }
    }
    for (person, projects) in news {
        let mut frame = Frame::default();
        let subject = object("project", projects[0].1.0);
        let (event, text) = if let [(event, project)] = projects[..] {
            (event, format!("{} is quiet, archived", project.1))
        } else {
            let list = projects.iter().map(|(_, p)| object("project", p.0));
            let mine = Audience::actors([person]);
            (
                frame.event("sweep.projects", list.collect(), vec![], false, mine),
                format!(
                    "{} projects went quiet. They are archived, open one to bring it back.",
                    projects.len()
                ),
            )
        };
        let to = vec![person];
        frame.signal(event, SignalKind::Outcome, subject, Some(text), to, None);
        frame.stage(tx, by(person)).await?;
    }
    if refused {
        set_question(tx, workspace, None).await?;
    }
    done.archived = u32::try_from(quiet.len()).unwrap_or(u32::MAX);
    Ok(done)
}
/// The projects in which nothing happened since then, and nothing waits either.
async fn candidates(
    tx: &mut Tx<'_>,
    workspace: Id,
    time: Time,
    since: Time,
) -> Result<Vec<Still>, ErrorCode> {
    let still: Vec<Still> = sqlx::query_as(concat!(
        "SELECT p.id,p.name,(SELECT l.id FROM actors l WHERE l.workspace_id=$1 AND l.enabled AND l.archived_at IS NULL AND l.id=",
        human_of!("p.workspace_id", "p.lead_id"),
        ") FROM projects p
         WHERE p.workspace_id=$1 AND p.archived_at IS NULL AND p.quiet_from<=$2
           AND (p.target_date IS NULL OR p.target_date<$3)
           AND NOT EXISTS(SELECT FROM milestones m WHERE m.workspace_id=$1 AND m.project_id=p.id AND m.archived_at IS NULL AND m.due_on>=$3)
           -- The end of a cycle is the first day after it.
           AND NOT EXISTS(SELECT FROM cycles c WHERE c.workspace_id=$1 AND c.project_id=p.id AND c.archived_at IS NULL AND c.end_date>$3)
           AND NOT EXISTS(SELECT FROM contacts k JOIN issues n ON n.workspace_id=$1 AND n.id=k.next_id
             WHERE k.workspace_id=$1 AND k.project_id=p.id AND k.archived_at IS NULL
               AND n.archived_at IS NULL AND n.status NOT IN ('done','canceled'))
           AND NOT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.project_id=p.id AND i.archived_at IS NULL AND (
             i.status IN ('in_progress','in_review')
             OR i.due_on>=$3 AND i.status NOT IN ('done','canceled')
             OR ",
        issue_asked!(),
        "    OR EXISTS(SELECT FROM agent_sessions s WHERE s.workspace_id=$1 AND s.issue_id=i.id AND s.archived_at IS NULL
                  AND s.state<>'idle' AND s.last_seen>clock_timestamp()-make_interval(secs=>$4))))
         ORDER BY p.name,p.id"
    ))
    .bind(workspace)
    .bind(since)
    .bind(time.date_naive())
    .bind(crate::auth::STALE_SECONDS as f64)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if still.is_empty() {
        return Ok(vec![]);
    }
    let busy: Vec<Option<Id>> = sqlx::query_scalar(touched!("e.created_at>$2"))
        .bind(workspace)
        .bind(since)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    Ok(still
        .into_iter()
        .filter(|(id, ..)| !busy.contains(&Some(*id)))
        .collect())
}
async fn set_question(
    tx: &mut Tx<'_>,
    workspace: Id,
    request: Option<Id>,
) -> Result<(), ErrorCode> {
    sqlx::query("UPDATE workspaces SET quiet_ask=$2 WHERE id=$1")
        .bind(workspace)
        .bind(request)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}
/// The owners of the workspace. Without one it is whoever has been here longest.
async fn owners(tx: &mut Tx<'_>, workspace: Id) -> Result<Vec<Id>, ErrorCode> {
    let people: Vec<(Id, bool)> = sqlx::query_as(
        "SELECT id,role='owner' FROM actors WHERE workspace_id=$1 AND kind='human' AND enabled AND archived_at IS NULL
         ORDER BY role<>'owner',created_at,id",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let owners = people.iter().take_while(|p| p.1).count();
    Ok(people.iter().take(owners.max(1)).map(|p| p.0).collect())
}

/// Bring back the quiet projects in which the running commit did something. `next_seq` calls this,
/// so no way to write can forget it.
pub(crate) async fn wake(tx: &mut Tx<'_>, workspace: Id) -> Result<(), ErrorCode> {
    let quiet: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE workspace_id=$1 AND quiet_at IS NOT NULL ORDER BY id",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if quiet.is_empty() {
        return Ok(());
    }
    let next = crate::sync::pending_seq(tx, workspace).await?;
    // A save of the project itself says whether it is there. One that is only suggested would be
    // outdated at once if it moved the project it is about.
    // Presence leaves no entry about an issue, so a session that begins to work is looked at itself.
    let entries = concat!(
        touched!("e.sync_seq=$2 AND e.op<>'project.save'"),
        " UNION SELECT i.project_id FROM agent_sessions s JOIN issues i ON i.workspace_id=$1 AND i.id=s.issue_id
           WHERE s.workspace_id=$1 AND s.updated_at=now() AND s.state<>'idle' AND s.archived_at IS NULL"
    );
    let touched: Vec<Option<Id>> = sqlx::query_scalar(entries)
        .bind(workspace)
        .bind(next.get())
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    let mut frame = Frame::default();
    for id in quiet.into_iter().filter(|id| touched.contains(&Some(*id))) {
        turn(tx, workspace, &mut frame, id, false).await?;
    }
    let by: Option<(Id, Option<Id>)> = sqlx::query_as(
        "SELECT actor_id,connection_id FROM audit_events WHERE workspace_id=$1 AND sync_seq=$2 AND op NOT LIKE 'sweep.%'
         ORDER BY id LIMIT 1",
    )
    .bind(workspace)
    .bind(next.get())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some((actor, connection)) = by else {
        return Ok(());
    };
    // An undo names the event it takes back on every entry. This one follows from the undo.
    sqlx::query("SELECT set_config('zack.undo','',true)")
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let origin = Origin {
        workspace,
        actor,
        connection,
    };
    frame.stage_any(tx, origin).await
}

/// Archive one project or bring it back, with the entry about it. An archived project makes its
/// issues wait, so they go along.
async fn turn(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    id: Id,
    quiet: bool,
) -> Result<Id, ErrorCode> {
    let find = crate::projects::projects;
    let gone = ErrorCode::Unavailable;
    let old = find(tx, workspace, &[id]).await?.pop().ok_or(gone)?;
    sqlx::query(
        "UPDATE projects SET archived_at=CASE WHEN $3 THEN now() END,quiet_at=CASE WHEN $3 THEN now() END,
           rev=rev+1,updated_at=now() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(id)
    .bind(quiet)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let new = find(tx, workspace, &[id]).await?.pop().ok_or(gone)?;
    zack_memory::index::refresh(tx, workspace, EntityKind::Project, id).await?;
    let subject = object("project", id);
    let changes = diff(&subject, Some(&told(json(&old)?)), Some(&told(json(&new)?)));
    let op = if quiet {
        "sweep.project"
    } else {
        "project.save"
    };
    let event = frame.event(op, vec![subject], changes, quiet, Audience::workspace());
    frame.upsert("project", id, new.rev);
    ready::follow(tx, workspace, frame, &[], Some(id)).await?;
    Ok(event)
}
