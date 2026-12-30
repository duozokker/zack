//! Which work may start by itself on one computer.
//!
//! The server never starts anything. It says what a person gave to the calling agent. `ready` decides whether an issue could be started at all, and this adds only
//! who said so. See docs/RUNNER.md.
use crate::access::{Viewer, db};
use crate::{Call, Core, Tx, issue_free, issue_ready, issue_visible, sync};
use sqlx::Row;
use zack_proto::{
    ErrorCode, Id, Time,
    runner::{
        Arrived, Files, Handed, Known, Leaving, Left, Offer, Place, Readiness, Talk, Task, Work,
    },
};

/// More than this waits its turn.
const MOST: i64 = 50;
/// The event of an issue that one computer gave away.
pub(crate) const LEFT: &str = "runner.left";

/// Whether a person did this event themselves. An API token and a connected service write in the name
/// of a person too, but no person is there.
macro_rules! by_hand {
    ($e:literal) => {
        concat!(
            "EXISTS(SELECT FROM actors h JOIN connections hc ON hc.workspace_id=h.workspace_id AND hc.actor_id=h.id
               WHERE h.workspace_id=$1 AND h.id=", $e, ".actor_id AND hc.id=", $e, ".connection_id
                 AND h.kind='human' AND h.enabled AND hc.client_id IN ('zack-app','zack-web','slack-action'))"
        )
    };
}
/// Whether this event is the word of a person that counts for agent $2 of person $3.
macro_rules! persons_word {
    ($e:literal) => {
        concat!(
            "(", by_hand!($e), " AND (", $e, ".actor_id=$3
               OR EXISTS(SELECT FROM actors g WHERE g.workspace_id=$1 AND g.id=$2 AND g.policy->>'work_from'='anyone')))"
        )
    };
}
/// Whether the change of the assignee alias `given` lets agent $2 give its work away: its own person
/// did it, or proposed it, and somebody else said yes.
macro_rules! lets_go {
    () => {
        concat!(
            "(", persons_word!("given"), " OR given.op='runner.passed' AND given.actor_id=$2 OR given.op='issue.update' AND ", by_hand!("given"), "
               AND EXISTS(SELECT FROM audit_events yes JOIN proposals p ON p.workspace_id=$1 AND 'proposal:'||p.id=yes.subjects[1] AND p.author_id=$3
                 JOIN audit_events made ON made.workspace_id=$1 AND made.subjects[1]=yes.subjects[1] AND made.actor_id=$3 AND made.sync_seq<yes.sync_seq
                 WHERE yes.workspace_id=$1 AND yes.sync_seq=given.sync_seq AND yes.op='proposal.resolve' AND ", by_hand!("made"), "))"
        )
    };
}
/// Whether agent $2 got the issue by a word of its person: this pick, or what they allowed before for
/// the case that another agent of theirs is at its limit.
macro_rules! picked {
    () => {
        concat!(
            "(", persons_word!("given"), " OR given.op='runner.passed'
               AND EXISTS(SELECT FROM actors p WHERE p.workspace_id=$1 AND p.id=given.actor_id AND p.owner_id=$3))"
        )
    };
}
/// The newest event that set this field of issue alias `i`.
macro_rules! last_change {
    ($field:literal) => {
        concat!(
            "LATERAL (SELECT e.actor_id,e.connection_id,e.sync_seq,e.op,e.created_at FROM audit_events e
               WHERE e.workspace_id=$1 AND e.subjects[1]='issue:'||i.id
                 AND e.safe_changes @> '[{\"field\":\"",
            $field,
            "\"}]'::jsonb
               ORDER BY e.sync_seq DESC LIMIT 1)"
        )
    };
}
/// Whether agent $2 waits for an answer about issue alias `i`. A yes to giving the whole issue away
/// is the answer, and nothing comes back for it. The keys that go with it are for the other agent.
macro_rules! asks {
    () => {
        "EXISTS(SELECT FROM requests r WHERE r.workspace_id=$1 AND r.issue_id=i.id AND r.requester_id=$2
           AND r.body->>'notice' IS DISTINCT FROM 'true' AND (r.state IN ('pending','open','pending_release')
             OR r.state='released' AND r.body->'_gives_issue' IS DISTINCT FROM 'true')
           AND NOT EXISTS(SELECT FROM requests h WHERE h.workspace_id=$1 AND h.key_batch_id=r.id AND h.body->'_gives_issue'='true')
           AND NOT EXISTS(SELECT FROM talk_shares s WHERE s.workspace_id=$1 AND s.request_id=r.id))"
    };
}

/// The last time an agent began issue alias `i`, and how it left it. See migration 0074.
macro_rules! last_run {
    () => {
        "LATERAL (SELECT r.* FROM runs r WHERE r.workspace_id=$1 AND r.issue_id=i.id ORDER BY r.seq DESC LIMIT 1)"
    };
}
/// The folder in which connection `$c` may start work of project `$p`, as long as everybody who has
/// to allow it does.
macro_rules! folder {
    ($c:literal, $p:literal) => {
        concat!(
            "(SELECT f.folder FROM work_folders f JOIN projects q ON q.workspace_id=$1 AND q.id=f.project_id
               JOIN connections o ON o.workspace_id=$1 AND o.id=f.connection_id
               WHERE f.workspace_id=$1 AND f.connection_id=", $c, " AND f.project_id=", $p, "
                 AND o.starts_work AND o.revoked_at IS NULL AND o.archived_at IS NULL AND q.starts_work AND q.archived_at IS NULL)"
        )
    };
}
/// Whether anybody but a person whose word counts changed what is to be done since this event. The
/// agent of the last run wrote its Stand itself, until it left.
macro_rules! changed {
    ($since:literal) => {
        concat!(
            "EXISTS(SELECT FROM audit_events e WHERE e.workspace_id=$1 AND e.subjects[1]='issue:'||i.id
               AND e.sync_seq>", $since, "
               AND (e.safe_changes @? '$[*].field ? (@==\"title\" || @==\"body\" || @==\"project\" || @==\"scope\")'
                 OR e.safe_changes @? '$[*].field ? (@==\"stand\")'
                   AND NOT COALESCE(e.actor_id=run.actor_id AND (run.left_at IS NULL OR e.created_at<run.left_at),false))
               AND NOT ", persons_word!("e"), ")"
        )
    };
}

/// Whether this run of issue alias `i` still goes on: it did not leave, and nobody moved the issue
/// since it began. A person who opens the issue again later does not bring it back. The last change
/// of the status is the alias `moved`.
macro_rules! alive {
    ($run:literal) => {
        concat!(
            "(i.status='in_progress' AND ",
            $run,
            ".left_at IS NULL AND moved.sync_seq=",
            $run,
            ".seq)"
        )
    };
}
/// Whether issue alias `i` is at work with another agent whose computer gives no sign, or may not
/// give it away. One that is there says so while it hands over, and even then nobody waits for ever.
/// A computer ends its own client after three minutes without a sign (`SILENCE` in
/// `zack-cli/src/runner.rs`), and only after that somebody else begins.
macro_rules! orphan {
    () => {
        concat!(
            "i.status='in_progress' AND ",
            issue_free!(),
            " AND ",
            alive!("run"),
            " AND run.actor_id<>$2 AND given.sync_seq>run.seq
           AND given.created_at<now()-interval '1 minute'
           AND (given.created_at<now()-interval '15 minutes' OR ",
            folder!("run.connection_id", "i.project_id"),
            " IS NULL AND given.created_at<now()-interval '4 minutes' OR NOT EXISTS(SELECT FROM agent_sessions s
                 WHERE s.workspace_id=$1 AND s.connection_id=run.connection_id AND (s.listener OR s.session_id=s.connection_id)
                   AND s.last_seen>now()-interval '4 minutes'))"
        )
    };
}
/// The five values that every question here begins with.
macro_rules! asked {
    ($viewer:ident, $($sql:tt)+) => {
        sqlx::query(concat!($($sql)+)).bind($viewer.workspace).bind($viewer.actor)
            .bind($viewer.owner).bind($viewer.delegated).bind($viewer.connection)
    };
}

pub(crate) mod talk;
pub use talk::readable_talks;

/// What connection $5 of the viewer may start, how the issue in `known` stands, and which of `held`
/// it has to give away. Without `held` it is a computer that cannot take over what another one had.
pub async fn work(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    known: Option<Id>,
    held: Option<&[Id]>,
) -> Result<Work, ErrorCode> {
    if viewer.human {
        return Err(ErrorCode::Forbidden);
    }
    let on: bool =
        sqlx::query_scalar("SELECT starts_work FROM connections WHERE workspace_id=$1 AND id=$2")
            .bind(viewer.workspace)
            .bind(viewer.connection)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
    let takes_over = held.is_some();
    let mut issues = if on { tasks(tx, viewer).await? } else { vec![] };
    issues.retain(|(task, orphan)| takes_over || task.handed.is_none() && !orphan);
    let known = stand(tx, viewer, known).await?;
    let leaving = leaving(tx, viewer, held.unwrap_or_default()).await?;
    let offers = if on && takes_over {
        offers(tx, viewer).await?
    } else {
        vec![]
    };
    Ok(Work {
        on,
        hands_over: true,
        issues: issues.into_iter().map(|(task, _)| task).collect(),
        known,
        leaving,
        offers,
    })
}

/// Another one has it, or a person gave it to somebody else after this very computer began it. That
/// takes a word that counts for this agent, and computer, project and folder switched on now.
async fn leaving(tx: &mut Tx<'_>, viewer: &Viewer, held: &[Id]) -> Result<Vec<Leaving>, ErrorCode> {
    let rows = asked!(viewer,
        "SELECT i.id,i.number,nullif(zack_issue_key(i),'Z-'||i.number) AS key,i.project_id,own.id AS run,i.status<>'in_progress' OR run.id<>own.id AS gone,given.actor_id AS by,
             here.folder,CASE WHEN t.kind='human' THEN t.name END AS person
         FROM issues i JOIN LATERAL (SELECT r.id,r.seq,r.left_at FROM runs r WHERE r.workspace_id=$1 AND r.issue_id=i.id
             AND r.actor_id=$2 AND r.connection_id=$5 ORDER BY r.seq DESC LIMIT 1) own ON true JOIN ",
        last_run!(),
        " run ON true JOIN LATERAL (SELECT ",
        folder!("$5", "i.project_id"),
        " AS folder) here ON true LEFT JOIN ",
        last_change!("status"),
        " moved ON true LEFT JOIN actors t ON t.workspace_id=$1 AND t.id=i.assignee_id LEFT JOIN ",
        last_change!("assignee"),
        " given ON given.sync_seq>own.seq
         WHERE i.workspace_id=$1 AND i.id=ANY($6) AND i.archived_at IS NULL AND i.status IN ('todo','in_progress')
           AND (run.id<>own.id OR i.assignee_id<>$2 AND here.folder IS NOT NULL AND (i.status='todo' OR ",
        alive!("own"),
        ") AND ",
        lets_go!(),
        ") AND ",
        issue_visible!()
    )
    .bind(held)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let leaving = |row: &sqlx::postgres::PgRow| Leaving {
        id: row.get("id"),
        run: row.get("run"),
        number: row.get("number"),
        key: row.get("key"),
        project: row.get("project_id"),
        folder: row.get("folder"),
        gone: row.get("gone"),
        person: row.get("person"),
        by: row.get("by"),
    };
    Ok(rows.iter().map(leaving).collect())
}
/// Another agent wants to give its issue to this one. The claim puts the card in front of the person.
async fn offers(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Vec<Offer>, ErrorCode> {
    let rows = asked!(viewer,
        "SELECT r.id,r.rev FROM requests r JOIN issues i ON i.workspace_id=$1 AND i.id=r.issue_id AND i.assignee_id=r.requester_id
         WHERE r.workspace_id=$1 AND r.target_id=$2 AND r.kind='handoff' AND r.body->'_gives_issue'='true'
           AND r.state='open' AND r.deadline>now() AND i.status='in_progress' AND i.archived_at IS NULL AND ",
        folder!("$5", "i.project_id"),
        " IS NOT NULL AND ",
        issue_visible!(),
        " ORDER BY r.created_at LIMIT 20"
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let offer = |row: &sqlx::postgres::PgRow| Offer {
        id: row.get("id"),
        rev: row.get::<i64, _>("rev").to_string(),
    };
    Ok(rows.iter().map(offer).collect())
}

/// How a computer names the claims it makes by itself.
const CLAIM: &str = "run:";
/// The caller begins this issue. It starts with the files of the last one that was at work on it and
/// left, and if there was none, where the one before it did.
pub(crate) async fn begin(tx: &mut Tx<'_>, call: Call<'_>, issue: Id) -> Result<(), ErrorCode> {
    let seq = sync::pending_seq(tx, call.auth.workspace).await?;
    let claim = call.idempotency_key.filter(|key| key.starts_with(CLAIM));
    sqlx::query(
        "INSERT INTO runs(workspace_id,issue_id,actor_id,connection_id,seq,claim,source_id,arrived_at)
         SELECT $1,$2,$3,$4,$5,$6,CASE WHEN p.left_at IS NULL OR p.arrived_at IS NULL THEN p.source_id ELSE p.id END,
           CASE WHEN $6::text IS NULL OR p.left_at IS NULL AND p.actor_id=$3 AND p.connection_id=$4 AND p.arrived_at IS NOT NULL
             THEN clock_timestamp() END
         FROM (SELECT) one LEFT JOIN LATERAL (SELECT r.* FROM runs r WHERE r.workspace_id=$1 AND r.issue_id=$2
             ORDER BY r.seq DESC LIMIT 1) p ON true",
    )
    .bind(call.auth.workspace)
    .bind(issue)
    .bind(call.auth.actor)
    .bind(call.auth.connection)
    .bind(seq.get())
    .bind(claim)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}
/// Whether this agent is at work on the issue, so that somebody has to hear it before it goes.
pub(crate) async fn runs(tx: &mut Tx<'_>, viewer: &Viewer, issue: Id) -> Result<bool, ErrorCode> {
    asked!(
        viewer,
        "SELECT EXISTS(SELECT FROM issues i JOIN ",
        last_run!(),
        " run ON run.actor_id=$2 JOIN ",
        last_change!("status"),
        " moved ON true WHERE i.workspace_id=$1 AND i.id=$6 AND ",
        alive!("run"),
        " AND $3::uuid IS NOT NULL AND $4::boolean IS NOT NULL AND $5::uuid IS NOT NULL)"
    )
    .bind(issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
    .map(|row| row.get(0))
}
/// The agent of this run is at work with the files that it was to start with.
pub(crate) async fn arrived(
    tx: &mut Tx<'_>,
    who: crate::Principal,
    issue: Id,
    claim: Option<&str>,
) -> Result<bool, ErrorCode> {
    let done = sqlx::query(
        "UPDATE runs SET arrived_at=COALESCE(arrived_at,clock_timestamp()) WHERE workspace_id=$1 AND connection_id=$4
           AND left_at IS NULL AND ($5::text IS NULL OR claim=$5) AND id=(SELECT r.id FROM runs r
             WHERE r.workspace_id=$1 AND r.issue_id=$2 ORDER BY r.seq DESC LIMIT 1) AND actor_id=$3",
    )
    .bind(who.workspace)
    .bind(issue)
    .bind(who.actor)
    .bind(who.connection)
    .bind(claim)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(done.rows_affected() == 1)
}

impl Core {
    /// The client of this claim is at work.
    pub async fn arrive(&self, who: crate::Principal, input: Arrived) -> Result<(), ErrorCode> {
        let (mut tx, _) = self.write(who).await?;
        Viewer::load(&mut tx, who).await?;
        if !arrived(&mut tx, who, input.issue, Some(&input.claim)).await? {
            return Err(ErrorCode::InvalidTransition);
        }
        tx.commit().await.map_err(db)
    }
    /// The computer whose run it is gives it away: this very run, once. The issue goes back to `todo`,
    /// where everything that starts work begins.
    pub async fn leave(&self, who: crate::Principal, input: Left) -> Result<(), ErrorCode> {
        let hex = |c: &String| {
            (40..=64).contains(&c.len())
                && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        if !input.commit.as_ref().is_none_or(hex) {
            return Err(ErrorCode::InvalidInput);
        }
        let (mut tx, _) = self.write(who).await?;
        let viewer = Viewer::load(&mut tx, who).await?;
        let found = leaving(&mut tx, &viewer, &[input.issue]).await?;
        let fits = |l: &&Leaving| !l.gone && l.run == input.run;
        let found = found.iter().find(fits).filter(|_| !viewer.human);
        let given = found.ok_or(ErrorCode::InvalidTransition)?.by;
        sqlx::query(
            "UPDATE runs SET left_at=clock_timestamp(),given_by=$3,commit=$4,noted=$5,
               arrived_at=CASE WHEN $4 IS NOT NULL OR $5 THEN COALESCE(arrived_at,clock_timestamp()) ELSE arrived_at END
             WHERE workspace_id=$1 AND id=$2 AND left_at IS NULL",
        )
        .bind(who.workspace)
        .bind(input.run)
        .bind(given)
        .bind(&input.commit)
        .bind(input.noted)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let call = Call {
            core: self,
            auth: who,
            idempotency_key: None,
            waits: false,
            crm: true,
        };
        crate::issues::hand_over(&mut tx, call, input.issue).await?;
        sqlx::query("UPDATE talks SET whole=$3 WHERE workspace_id=$1 AND run_id=$2")
            .bind(who.workspace)
            .bind(input.run)
            .bind(input.talk)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        talk::ask_to_share(&mut tx, call, input.issue).await;
        let key = format!("left:{}", input.run);
        let (_, hint) = sync::publish(&mut tx, who, &key).await?;
        tx.commit().await.map_err(db)?;
        self.publish_hint(hint);
        Ok(())
    }
}
/// Whether this agent starts by itself on this computer. Then a person accepts all it finishes there.
pub(crate) async fn starts(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM work_folders WHERE workspace_id=$1 AND connection_id=$2)",
    )
    .bind(viewer.workspace)
    .bind(viewer.connection)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Each with whether it is at work elsewhere, on a computer that gives no sign.
pub(crate) async fn tasks(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
) -> Result<Vec<(Task, bool)>, ErrorCode> {
    let rows = asked!(viewer,
        "SELECT i.id,i.number,nullif(zack_issue_key(i),'Z-'||i.number) AS key,i.rev,i.project_id,own.folder,i.status='in_progress' AS orphan,
           ARRAY(SELECT a.key FROM issue_aliases a WHERE a.workspace_id=i.workspace_id AND a.issue_id=i.id ORDER BY a.key) AS aliases,
           COALESCE(run.left_at IS NULL AND run.arrived_at IS NOT NULL AND run.actor_id=$2 AND run.connection_id=$5,false) AS mine,
           at_work.name AS from_name,at_work.id=source.id AND source.noted AS noted,
           source.commit,source.left_at,source.name AS files_name,
           talk.steps AS talk_steps,talk.keys AS talk_keys,talk.open AS talk_open,talk.until AS talk_until FROM issues i
         JOIN LATERAL (SELECT ",
        folder!("$5", "i.project_id"),
        " AS folder) own ON own.folder IS NOT NULL JOIN ",
        last_change!("status"),
        " moved ON true JOIN ",
        last_change!("assignee"),
        " given ON true LEFT JOIN ",
        last_run!(),
        // Whose files it goes on with, and who was at work on it last.
        " run ON true LEFT JOIN LATERAL (SELECT r.id,r.commit,r.left_at,r.noted,a.name FROM runs r JOIN actors a ON a.workspace_id=$1 AND a.id=r.actor_id
             WHERE r.workspace_id=$1 AND r.id=CASE WHEN run.left_at IS NULL OR run.arrived_at IS NULL THEN run.source_id ELSE run.id END) source ON true
         LEFT JOIN LATERAL (SELECT r.id,a.name FROM runs r JOIN actors a ON a.workspace_id=$1 AND a.id=r.actor_id
             WHERE r.workspace_id=$1 AND r.issue_id=i.id AND r.arrived_at IS NOT NULL
             ORDER BY r.seq DESC LIMIT 1) at_work ON true LEFT JOIN ",
        talk::last_talk!(),
        " talk ON true
         WHERE i.workspace_id=$1 AND i.assignee_id=$2 AND i.archived_at IS NULL AND ",
        issue_visible!(),
        " AND ",
        picked!(),
        " AND (",
        issue_ready!(),
        // A pick after the departure is a new pick, whoever it was meant for before.
        " AND (moved.op='runner.left' OR ",
        persons_word!("moved"),
        ") OR ",
        orphan!(),
        ") AND NOT ",
        // Whoever gave work in progress to another agent saw its text at that moment.
        changed!("CASE WHEN moved.op='runner.left' OR i.status='in_progress' THEN given.sync_seq ELSE GREATEST(moved.sync_seq,given.sync_seq) END"),
        " AND NOT ",
        asks!(),
        // Its files are on the computer that has it, as long as that one starts work.
        " AND NOT COALESCE(run.left_at IS NULL AND run.arrived_at IS NOT NULL AND run.actor_id=$2 AND run.connection_id<>$5 AND ",
        folder!("run.connection_id", "i.project_id"),
        " IS NOT NULL,false)
         ORDER BY array_position(ARRAY['urgent','high','medium','low','none'],i.priority),COALESCE(NULLIF(i.position,0),i.number),i.number LIMIT $6"
    )
    .bind(MOST)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let task = |row: &sqlx::postgres::PgRow| {
        let files = row.get::<Option<String>, _>("commit").map(|commit| Files {
            commit,
            by: row.get("files_name"),
            at: row.get("left_at"),
        });
        let from = row.get::<Option<String>, _>("from_name");
        let handed = from
            .filter(|_| !row.get::<bool, _>("mine"))
            .map(|from| Handed {
                from,
                noted: row.get::<Option<bool>, _>("noted") == Some(true),
                files,
            });
        let task = Task {
            id: row.get("id"),
            number: row.get("number"),
            key: row.get("key"),
            aliases: row.get("aliases"),
            rev: row.get::<i64, _>("rev").to_string(),
            project: row.get("project_id"),
            folder: row.get("folder"),
            handed,
            talk: row.get::<Option<i32>, _>("talk_steps").map(|steps| Talk {
                steps: steps.into(),
                keys: row.get("talk_keys"),
                open: row.get("talk_open"),
                until: row.get("talk_until"),
            }),
        };
        (task, row.get("orphan"))
    };
    Ok(rows.iter().map(task).collect())
}

pub(crate) async fn stand(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    known: Option<Id>,
) -> Result<Option<Known>, ErrorCode> {
    let row = asked!(viewer,
        "SELECT i.status,COALESCE(i.archived_at IS NULL AND i.assignee_id=$2 AND run.actor_id=$2 AND run.connection_id=$5
             AND run.left_at IS NULL AND (i.status<>'in_progress' OR moved.sync_seq=run.seq),false) AS mine,run.claim,",
        folder!("$5", "i.project_id"),
        " AS folder,",
        changed!("run.seq"),
        " AS changed,",
        asks!(),
        " AS asks FROM issues i LEFT JOIN ",
        last_run!(),
        " run ON true LEFT JOIN ",
        last_change!("status"),
        " moved ON true WHERE i.workspace_id=$1 AND i.id=$6 AND ",
        issue_visible!()
    )
    .bind(known)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(row.map(|row| {
        let mine = row.get("mine");
        Known {
            status: row.get("status"),
            mine,
            claim: row.get::<Option<_>, _>("claim").filter(|_| mine),
            folder: row.get("folder"),
            changed: row.get("changed"),
            asked: row.get("asks"),
        }
    }))
}

/// Where the agents of this workspace are, and whether they can take an issue now. An agent that is
/// on several computers has one answer: the best, with every computer for which it is true. The
/// runner asks the same questions before it starts.
pub async fn places(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    issue: Option<Id>,
    project: Option<Id>,
) -> Result<Vec<Place>, ErrorCode> {
    let rows = asked!(viewer,
        "WITH one AS (SELECT $6::uuid AS id,COALESCE(i.project_id,$7) AS project_id,i.scope,",
        crate::human_of!("i.workspace_id", "i.creator_id"),
        " AS owner,COALESCE(run.source_id IS NOT NULL OR run.left_at IS NOT NULL OR i.status='in_progress',false) AS moves
           FROM (SELECT) o LEFT JOIN issues i ON i.workspace_id=$1 AND i.id=$6 AND ",
        issue_visible!(),
        " LEFT JOIN ",
        last_run!(),
        " run ON true),
         there AS (SELECT c.actor_id,c.device_label,CASE WHEN c.limited_until>now() THEN c.limited_until END AS limited,CASE
             WHEN NOT COALESCE(s.here,false) THEN 'offline'
             WHEN c.signed_out OR c.limited_until>now() THEN 'halted'
             WHEN ",
        folder!("c.id", "one.project_id"),
        " IS NULL OR one.scope='private' AND NOT ('private'=ANY(c.scopes) AND one.owner=a.owner_id) THEN 'by_hand'
             WHEN one.moves AND NOT c.hands_over THEN 'old'
             WHEN s.busy THEN 'working' ELSE 'ready' END AS state,s.seen
           FROM one CROSS JOIN connections c JOIN actors a ON a.workspace_id=$1 AND a.id=c.actor_id AND a.kind='agent' AND a.enabled AND a.archived_at IS NULL
           LEFT JOIN LATERAL (SELECT max(s.last_seen) AS seen,bool_or(n.here AND (s.listener OR s.state<>'idle')) AS here,
               COALESCE(bool_or(n.here AND s.state<>'idle') FILTER (WHERE s.session_id=c.id),bool_or(n.here AND s.state<>'idle')) AS busy
             FROM agent_sessions s CROSS JOIN LATERAL (SELECT s.last_seen>now()-interval '90 seconds' AS here) n
             WHERE s.workspace_id=$1 AND s.connection_id=c.id AND s.archived_at IS NULL) s ON true
           WHERE c.workspace_id=$1 AND c.revoked_at IS NULL AND c.archived_at IS NULL AND $5::uuid IS NOT NULL),
         best AS (SELECT DISTINCT ON (actor_id) actor_id,state FROM there
           ORDER BY actor_id,array_position(ARRAY['ready','working','halted','old','by_hand','offline'],state))
         SELECT actor_id,state,CASE state WHEN 'offline' THEN (array_agg(device_label ORDER BY seen DESC NULLS LAST))[1:1]
             ELSE array_agg(device_label ORDER BY device_label) END AS computers,min(limited) AS limited
         FROM there JOIN best USING (actor_id,state) GROUP BY actor_id,state"
    )
    .bind(issue)
    .bind(project)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let place = |row: &sqlx::postgres::PgRow| Place {
        agent: row.get("actor_id"),
        computers: row.get("computers"),
        halted: (row.get::<&str, _>("state") == "halted")
            .then(|| {
                crate::account::halted(
                    row.get("limited"),
                    row.get::<Option<Time>, _>("limited").is_none(),
                )
            })
            .flatten(),
        state: match row.get("state") {
            "ready" => Readiness::Ready,
            // An app from before `halted` shows this one, and that is no worse than the truth.
            "working" | "halted" => Readiness::Working,
            "old" => Readiness::Old,
            "by_hand" => Readiness::ByHand,
            _ => Readiness::Offline,
        },
    };
    Ok(rows.iter().map(place).collect())
}
