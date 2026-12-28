//! Who is calling, what they may see, and the small SQL helpers every domain module shares.
use crate::Tx;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use sqlx::{Row, postgres::PgRow};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use zack_proto::{ErrorCode::*, *};

/// A connection scope with which a human lets one agent installation read their private records.
pub const PRIVATE_SCOPE: &str = "private";

/// Database messages can quote row values, so only a code leaves this function.
pub fn db(error: sqlx::Error) -> ErrorCode {
    let code = error
        .as_database_error()
        .and_then(|e| e.code())
        .unwrap_or_default()
        .into_owned();
    match code.as_str() {
        // Unique, foreign key, check, not null, malformed text and numeric range.
        "23505" | "23503" | "23514" | "23502" | "22P02" | "22P05" | "22021" | "22003" => {
            InvalidInput
        }
        _ => Unavailable,
    }
}

tokio::task_local! {
    /// The field a refused write has to correct. A code alone cannot say it.
    static WRONG: std::cell::Cell<Option<&'static str>>;
}
/// Runs one request, so that its refusal can be explained with [`wrong_field`].
pub async fn explained<T>(request: impl Future<Output = T>) -> T {
    WRONG.scope(Default::default(), request).await
}
pub fn wrong_field() -> Option<&'static str> {
    WRONG.try_with(|w| w.get()).ok().flatten()
}
pub(crate) fn no_field_yet() {
    let _ = WRONG.try_with(|w| w.set(None));
}
/// This field is why the input is refused.
pub(crate) fn wrong(field: &'static str) -> ErrorCode {
    let _ = WRONG.try_with(|w| w.set(Some(field)));
    InvalidInput
}

pub fn wire<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(s)) => s,
        _ => unreachable!("only unit enums use the text wire form"),
    }
}
pub fn unwire<T: DeserializeOwned>(text: &str) -> Result<T, ErrorCode> {
    serde_json::from_value(serde_json::Value::String(text.into())).map_err(|_| Unavailable)
}
pub fn json<T: Serialize>(value: &T) -> Result<serde_json::Value, ErrorCode> {
    serde_json::to_value(value).map_err(|_| Unavailable)
}
pub fn unjson<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, ErrorCode> {
    serde_json::from_value(value).map_err(|_| Unavailable)
}
pub fn object(kind: &str, id: Id) -> Ref {
    Ref::Object {
        kind: kind.into(),
        id,
    }
}

pub trait Get {
    fn rev_of(&self, column: &str) -> Result<Rev, ErrorCode>;
    fn code<T: DeserializeOwned>(&self, column: &str) -> Result<T, ErrorCode>;
    fn maybe<T: DeserializeOwned>(&self, column: &str) -> Result<Option<T>, ErrorCode>;
    fn document<T: DeserializeOwned>(&self, column: &str) -> Result<Option<T>, ErrorCode>;
}
impl Get for PgRow {
    fn rev_of(&self, column: &str) -> Result<Rev, ErrorCode> {
        Rev::new(self.try_get(column).map_err(db)?)
    }
    fn code<T: DeserializeOwned>(&self, column: &str) -> Result<T, ErrorCode> {
        unwire(self.try_get::<&str, _>(column).map_err(db)?)
    }
    fn maybe<T: DeserializeOwned>(&self, column: &str) -> Result<Option<T>, ErrorCode> {
        self.try_get::<Option<&str>, _>(column)
            .map_err(db)?
            .map(unwire)
            .transpose()
    }
    fn document<T: DeserializeOwned>(&self, column: &str) -> Result<Option<T>, ErrorCode> {
        self.try_get::<Option<serde_json::Value>, _>(column)
            .map_err(db)?
            .map(unjson)
            .transpose()
    }
}

/// Deadlines compare against the wall clock, not the start of a transaction that waited for a lock.
pub async fn now(tx: &mut Tx<'_>) -> Result<Time, ErrorCode> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}

// JIT cost estimates for recursive permissions include the entire workspace.
// Compiling those plans on every call costs more than reading the block.
pub async fn scope_tx(tx: &mut Tx<'_>, workspace: Id, actor: Option<Id>) -> Result<(), ErrorCode> {
    sqlx::query(
        "SELECT set_config('zack.workspace_id',$1,true),set_config('zack.actor_id',$2,true),set_config('jit','off',true)",
    )
    .bind(workspace.to_string())
    .bind(actor.map(|a| a.to_string()).unwrap_or_default())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// The live caller, reloaded in every transaction so a revocation takes effect at once.
#[derive(Debug, Clone, PartialEq)]
pub struct Viewer {
    pub workspace: Id,
    pub actor: Id,
    pub connection: Id,
    pub human: bool,
    /// The accountable human, which is the actor itself for people.
    pub owner: Id,
    pub admin: bool,
    /// May read the owner's private records.
    pub delegated: bool,
    pub capabilities: Vec<String>,
    pub policy: serde_json::Value,
    pub head: Seq,
    pub epoch: Seq,
    pub retained_from: Seq,
}

impl Viewer {
    pub async fn load(tx: &mut Tx<'_>, auth: AuthContext) -> Result<Self, ErrorCode> {
        let row = sqlx::query(
            "SELECT a.kind='human' AS human,CASE WHEN a.kind='human' THEN a.id ELSE o.id END AS owner,
                    a.role IN ('owner','admin') AS admin,a.capabilities,a.policy,c.scopes,
                    w.sync_seq,w.access_epoch,w.retained_from
             FROM connections c
             JOIN actors a ON a.workspace_id=c.workspace_id AND a.id=c.actor_id
             JOIN workspaces w ON w.id=c.workspace_id
             LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
             WHERE c.workspace_id=$1 AND c.id=$2 AND a.id=$3 AND a.enabled AND a.archived_at IS NULL
               AND c.revoked_at IS NULL AND c.archived_at IS NULL
               AND (a.kind='human' OR (o.enabled AND o.archived_at IS NULL))",
        )
        .bind(auth.workspace)
        .bind(auth.connection)
        .bind(auth.actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(Unauthenticated)?;
        let human = row.get("human");
        Ok(Self {
            workspace: auth.workspace,
            actor: auth.actor,
            connection: auth.connection,
            human,
            owner: row.get("owner"),
            admin: human && row.get("admin"),
            delegated: human
                || row
                    .get::<Vec<String>, _>("scopes")
                    .iter()
                    .any(|s| s == PRIVATE_SCOPE),
            capabilities: row.get("capabilities"),
            policy: row.get("policy"),
            head: Seq::new(row.get("sync_seq"))?,
            epoch: Seq::new(row.get("access_epoch"))?,
            retained_from: Seq::new(row.get("retained_from"))?,
        })
    }

    /// An explicit grant the owning human stored on their agent, for example `{"commit":true}`.
    pub fn granted(&self, policy: &str) -> bool {
        self.human || self.policy.get(policy) == Some(&serde_json::Value::Bool(true))
    }

    /// What an agent does alone unless its owner said no.
    pub fn allowed(&self, policies: &[&str]) -> bool {
        self.human || crate::rights::allows(&self.policy, policies)
    }

    /// The human whose private records are readable. Nil owns nothing.
    pub fn reader(&self) -> Id {
        if self.delegated {
            self.owner
        } else {
            Id::nil()
        }
    }

    /// Whether this viewer reads what `human` keeps private.
    pub fn reads_private_of(&self, human: Id) -> bool {
        self.delegated && self.owner == human
    }

    pub fn context(
        &self,
        now: Time,
        authorized: bool,
        expected: Rev,
        current: Rev,
    ) -> fsm::Context {
        fsm::Context {
            now,
            actor: self.actor,
            human: self.human,
            authorized,
            expected,
            current,
        }
    }
}

/// The accountable human behind an actor column.
#[macro_export]
macro_rules! human_of {
    ($workspace:literal,$actor:literal) => {
        concat!(
            "(SELECT CASE WHEN h.kind='agent' THEN h.owner_id ELSE h.id END FROM actors h WHERE h.workspace_id=",
            $workspace, " AND h.id=", $actor, ")"
        )
    };
}
/// Row filter for issue alias `i`. Binds $2 actor, $3 owning human, $4 delegated. An agent needs the
/// private grant on its own connection even for what it created, as in the memory crate.
#[macro_export]
macro_rules! issue_visible {
    () => {
        concat!(
            "(i.scope='workspace' OR ($4 AND (i.creator_id=$2 OR $3=",
            $crate::human_of!("i.workspace_id", "i.creator_id"),
            ")))"
        )
    };
}

/// Row filter for page alias `p`, with the same binds.
#[macro_export]
macro_rules! page_visible {
    () => {
        "(p.scope='workspace' OR ($4 AND p.owner_id IN ($2,$3)))"
    };
}

/// Row filter for request alias `r`, with the same binds. It decides who may know that a request
/// exists. Its body, issue and outcome need the closer look in `requests`.
#[macro_export]
macro_rules! request_visible {
    () => {
        "($2 IN (r.requester_id,r.target_id,r.claimed_by)
          OR (r.state='open' AND r.target_id IS NULL AND r.body->>'capability' IN
               (SELECT unnest(capabilities) FROM actors WHERE workspace_id=$1 AND id=$2))
          OR ($4 AND EXISTS(SELECT FROM actors a WHERE a.workspace_id=$1 AND $3 IN (a.id,a.owner_id)
               AND a.id IN (r.requester_id,r.target_id,r.claimed_by))))"
    };
}

/// Enabled actor with the human accountable for it.
#[derive(Debug, Clone)]
pub struct Person {
    pub id: Id,
    pub human: bool,
    pub owner: Id,
    pub capabilities: Vec<String>,
    pub policy: serde_json::Value,
}
pub async fn person(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<Person, ErrorCode> {
    let row = sqlx::query(
        "SELECT kind='human' AS human,CASE WHEN kind='agent' THEN owner_id ELSE id END AS owner,capabilities,policy
         FROM actors WHERE workspace_id=$1 AND id=$2 AND enabled AND archived_at IS NULL",
    )
    .bind(workspace)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    Ok(Person {
        id,
        human: row.get("human"),
        owner: row.get("owner"),
        capabilities: row.get("capabilities"),
        policy: row.get("policy"),
    })
}
/// Disabled and removed actors still own their records.
pub async fn accountable(tx: &mut Tx<'_>, workspace: Id, actor: Id) -> Result<Id, ErrorCode> {
    sqlx::query_scalar(
        "SELECT CASE WHEN kind='agent' THEN owner_id ELSE id END FROM actors WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)
}

/// Whether an actor other than the caller could read a private issue on some live connection.
pub async fn actor_sees_issue(
    tx: &mut Tx<'_>,
    workspace: Id,
    actor: Id,
    issue: Id,
) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(concat!(
        "SELECT EXISTS(SELECT FROM issues i JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=$2
         WHERE i.workspace_id=$1 AND i.id=$3 AND i.archived_at IS NULL AND (i.scope='workspace'
           OR (CASE WHEN a.kind='human' THEN a.id ELSE a.owner_id END=",
        human_of!("i.workspace_id", "i.creator_id"),
        " AND (a.kind='human' OR EXISTS(SELECT FROM connections c WHERE c.workspace_id=$1 AND c.actor_id=$2
              AND c.revoked_at IS NULL AND c.archived_at IS NULL AND 'private'=ANY(c.scopes))))))"
    ))
    .bind(workspace)
    .bind(actor)
    .bind(issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Current authorization for one record. Missing and hidden records are the same answer.
pub async fn visible(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
) -> Result<bool, ErrorCode> {
    Ok(!visible_ids(tx, viewer, kind, &[id]).await?.is_empty())
}

/// Resolve repeated references once, checking all canonical IDs of each kind together.
pub async fn resolve_many(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    references: &BTreeSet<Ref>,
) -> Result<BTreeMap<Ref, (String, Id)>, ErrorCode> {
    let mut groups = BTreeMap::<String, Vec<(Ref, Id)>>::new();
    for reference in references {
        match canonical(tx, viewer, reference).await {
            Ok((kind, id)) => groups
                .entry(kind)
                .or_default()
                .push((reference.clone(), id)),
            Err(NotFound) => (),
            Err(e) => return Err(e),
        }
    }
    let mut resolved = BTreeMap::new();
    for (kind, group) in groups {
        let ids: Vec<_> = group.iter().map(|(_, id)| *id).collect();
        let open: HashSet<_> = visible_ids(tx, viewer, &kind, &ids)
            .await?
            .into_iter()
            .collect();
        for (reference, id) in group {
            if open.contains(&id) {
                resolved.insert(reference, (kind.clone(), id));
            }
        }
    }
    Ok(resolved)
}

async fn visible_ids(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    ids: &[Id],
) -> Result<Vec<Id>, ErrorCode> {
    let sql: &str = match kind {
        "issue" => concat!(
            "SELECT EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND i.id=candidate.id AND i.archived_at IS NULL AND ",
            issue_visible!(),
            ")"
        ),
        "comment" => concat!(
            "SELECT EXISTS(SELECT FROM comments c JOIN issues i ON i.workspace_id=c.workspace_id AND i.id=c.issue_id
              WHERE c.workspace_id=$1 AND c.id=candidate.id AND c.archived_at IS NULL AND i.archived_at IS NULL AND ",
            issue_visible!(),
            ")"
        ),
        "issue_relation" => concat!(
            "SELECT count(*)=2 FROM issue_relations r JOIN issues i ON i.workspace_id=r.workspace_id AND i.id IN (r.from_id,r.to_id)
              WHERE r.workspace_id=$1 AND r.id=candidate.id AND i.archived_at IS NULL AND ",
            issue_visible!()
        ),
        "page" => concat!(
            "SELECT EXISTS(SELECT FROM pages p WHERE p.workspace_id=$1 AND p.id=candidate.id AND p.archived_at IS NULL AND ",
            page_visible!(),
            ")"
        ),
        "fact" | "memory_fact" => {
            return visible_facts(tx, viewer, ids).await;
        }
        "saved_view" | "view" => {
            "SELECT EXISTS(SELECT FROM saved_views WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL
              AND (visibility='workspace' OR owner_id=$2 OR ($4 AND owner_id=$3)))"
        }
        "proposal" => concat!(
            "SELECT EXISTS(SELECT FROM proposals p WHERE p.workspace_id=$1 AND p.id=candidate.id
              AND ($2 IN (p.author_id,p.reviewer_id) OR ($4 AND $3 IN (p.reviewer_id,",
            human_of!("p.workspace_id", "p.author_id"),
            "))))"
        ),
        "request" => concat!(
            "SELECT EXISTS(SELECT FROM requests r WHERE r.workspace_id=$1 AND r.id=candidate.id AND r.archived_at IS NULL AND ",
            request_visible!(),
            ")"
        ),
        "key_collection" | "collection" => {
            "SELECT EXISTS(SELECT FROM key_collections WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL
              AND $2=ANY(owner_id||visible_to||writers||approvers))"
        }
        "key_batch" | "batch" => {
            return Box::pin(visible_ids(tx, viewer, "request", ids)).await;
        }
        "key_lease" | "lease" => {
            "SELECT EXISTS(SELECT FROM key_leases l JOIN requests r ON r.workspace_id=l.workspace_id AND r.id=l.batch_id
              WHERE l.workspace_id=$1 AND l.id=candidate.id AND $2 IN (l.target_actor_id,r.requester_id,r.target_id))"
        }
        "actor" => "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=candidate.id)",
        "project" => {
            "SELECT EXISTS(SELECT FROM projects WHERE workspace_id=$1 AND id=candidate.id)"
        }
        "milestone" => {
            "SELECT EXISTS(SELECT FROM milestones WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL)"
        }
        "cycle" => {
            "SELECT EXISTS(SELECT FROM cycles WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL)"
        }
        "label" => {
            "SELECT EXISTS(SELECT FROM labels WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL)"
        }
        "connector" => {
            "SELECT EXISTS(SELECT FROM connectors WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL)"
        }
        "agent_session" => {
            "SELECT EXISTS(SELECT FROM agent_sessions WHERE workspace_id=$1 AND id=candidate.id)"
        }
        _ => return Ok(vec![]),
    };
    // Unused parameters need a type, so every statement sees all five.
    sqlx::query_scalar(&format!(
        "WITH _ AS (SELECT $2::uuid,$3::uuid,$4::boolean) SELECT candidate.id FROM unnest($5::uuid[]) candidate(id) WHERE ({sql})"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}

/// Those of the given facts that this viewer may read. A fact needs the audience it was recorded for,
/// its page and, through every fact it cites, the last source.
pub(crate) async fn visible_facts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    ids: &[Id],
) -> Result<Vec<Id>, ErrorCode> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    sqlx::query_scalar(concat!(
        "WITH RECURSIVE chain(root,id,page_id,scope,owner_id,kind,source) AS (
           SELECT f.id,f.id,f.page_id,f.scope,f.owner_id,split_part(f.source_ref,':',1),f.source_ref FROM memory_facts f
             JOIN pages p ON p.workspace_id=f.workspace_id AND p.id=f.page_id AND p.archived_at IS NULL
             WHERE f.workspace_id=$1 AND f.id=ANY($5) AND f.archived_at IS NULL
           UNION SELECT c.root,f.id,f.page_id,f.scope,f.owner_id,split_part(f.source_ref,':',1),f.source_ref FROM chain c
             JOIN memory_facts f ON f.workspace_id=$1
              AND f.id=CASE WHEN c.kind IN ('fact','memory_fact') THEN split_part(c.source,':',2)::uuid END
         ), refs AS MATERIALIZED (
           SELECT *,CASE WHEN kind IN ('page','issue','comment') THEN split_part(source,':',2)::uuid END AS target FROM chain
         )
         SELECT root FROM refs c
         LEFT JOIN comments m ON c.kind='comment' AND m.workspace_id=$1 AND m.id=c.target
         LEFT JOIN issues i ON i.workspace_id=$1 AND i.id=CASE WHEN c.kind='issue' THEN c.target ELSE m.issue_id END
         GROUP BY root HAVING NOT bool_or(
             c.scope='private' AND NOT ($4 AND c.owner_id IN ($2,$3))
             OR EXISTS(SELECT FROM pages p WHERE p.workspace_id=$1
                  AND p.id IN (c.page_id,CASE WHEN c.kind='page' THEN c.target END) AND NOT ",
        page_visible!(),
        ") OR (i.id IS NOT NULL AND NOT ",
        issue_visible!(),
        ")",
        ") ORDER BY root"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}

/// Resolve an alias to its record, answering hidden and missing alike.
pub async fn resolve(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    reference: &Ref,
) -> Result<(String, Id), ErrorCode> {
    let (kind, id) = canonical(tx, viewer, reference).await?;
    if visible(tx, viewer, &kind, id).await? {
        Ok((kind, id))
    } else {
        Err(NotFound)
    }
}

/// The object behind an alias. Issue numbers and ids carry no decision about access. A page name
/// means the page everyone knows by it, otherwise the one the reader privately calls so.
pub(crate) async fn canonical(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    reference: &Ref,
) -> Result<(String, Id), ErrorCode> {
    match reference {
        Ref::Object { kind, id } => Ok((kind.clone(), *id)),
        Ref::Issue(n) => {
            let id =
                sqlx::query_scalar("SELECT id FROM issues WHERE workspace_id=$1 AND number=$2")
                    .bind(viewer.workspace)
                    .bind(i64::from(*n))
                    .fetch_optional(&mut **tx)
                    .await
                    .map_err(db)?;
            Ok(("issue".into(), id.ok_or(NotFound)?))
        }
        Ref::Wiki(slug) => {
            let named: Option<Id> = sqlx::query_scalar(
                "SELECT a.page_id FROM page_aliases a JOIN pages p ON p.workspace_id=a.workspace_id AND p.id=a.page_id
                 WHERE a.workspace_id=$1 AND a.slug=$2 AND p.archived_at IS NULL
                   AND (a.scope='workspace' OR a.owner_id=$3) AND (p.scope='workspace' OR p.owner_id=$3)
                 ORDER BY a.scope='workspace' DESC LIMIT 1",
            )
            .bind(viewer.workspace)
            .bind(slug)
            .bind(viewer.reader())
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
            // Names win over ids, as in the wiki itself.
            let id = named.or_else(|| slug.parse().ok()).ok_or(NotFound)?;
            Ok(("page".into(), id))
        }
    }
}

/// Every page a stored name may have meant when it was written. A shared name is never reused, so it
/// decides alone. Otherwise each private holder of the name counts.
async fn named_pages(tx: &mut Tx<'_>, workspace: Id, slug: &str) -> Result<Vec<Id>, ErrorCode> {
    let held: Vec<(Id, bool)> = sqlx::query_as(
        "SELECT page_id,scope='workspace' FROM page_aliases WHERE workspace_id=$1 AND slug=$2 ORDER BY 2 DESC,1",
    )
    .bind(workspace)
    .bind(slug)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(match held.first() {
        Some((page, true)) => vec![*page],
        Some(_) => held.into_iter().map(|h| h.0).collect(),
        None => slug.parse().into_iter().collect(),
    })
}

/// The object a reference names and, through facts, everything that one rests on. Empty when nothing
/// is left of it.
pub(crate) async fn provenance(
    tx: &mut Tx<'_>,
    workspace: Id,
    reference: &Ref,
) -> Result<Vec<Ref>, ErrorCode> {
    let mut found = vec![];
    let mut next = vec![reference.clone()];
    while let Some(reference) = next.pop() {
        let (kind, id) = match reference {
            Ref::Object { kind, id } if kind == "memory_fact" => ("fact".to_owned(), id),
            Ref::Object { kind, id } => (kind, id),
            Ref::Wiki(slug) => {
                let pages = named_pages(tx, workspace, &slug).await?;
                next.extend(pages.into_iter().map(|id| object("page", id)));
                continue;
            }
            Ref::Issue(n) => {
                let id: Option<Id> =
                    sqlx::query_scalar("SELECT id FROM issues WHERE workspace_id=$1 AND number=$2")
                        .bind(workspace)
                        .bind(i64::from(n))
                        .fetch_optional(&mut **tx)
                        .await
                        .map_err(db)?;
                next.extend(id.map(|id| object("issue", id)));
                continue;
            }
        };
        let this = object(&kind, id);
        if found.contains(&this) {
            continue;
        }
        found.push(this);
        if kind == "fact" {
            let row: Option<(Id, String)> = sqlx::query_as(
                "SELECT page_id,source_ref FROM memory_facts WHERE workspace_id=$1 AND id=$2",
            )
            .bind(workspace)
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
            if let Some((page, source)) = row {
                next.extend([source.parse()?, object("page", page)]);
            }
        }
    }
    Ok(found)
}

/// Whether a reference rests on something private that this viewer may not read. Unlike `visible`,
/// an archived or vanished source is no secret.
pub(crate) async fn concealed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    reference: &Ref,
) -> Result<bool, ErrorCode> {
    let sources = provenance(tx, viewer.workspace, reference).await?;
    let of = |wanted: &str| -> Vec<Id> {
        sources
            .iter()
            .filter_map(|r| match r {
                Ref::Object { kind, id } if kind == wanted => Some(*id),
                _ => None,
            })
            .collect()
    };
    sqlx::query_scalar(concat!(
        "SELECT EXISTS(SELECT FROM pages p WHERE p.workspace_id=$1 AND p.id=ANY($5) AND NOT ",
        page_visible!(),
        ") OR EXISTS(SELECT FROM issues i WHERE i.workspace_id=$1 AND (i.id=ANY($6)
              OR i.id IN (SELECT issue_id FROM comments WHERE workspace_id=$1 AND id=ANY($7))
              OR i.id IN (SELECT issue_id FROM requests WHERE workspace_id=$1 AND id=ANY($9))) AND NOT ",
        issue_visible!(),
        ") OR EXISTS(SELECT FROM memory_facts f WHERE f.workspace_id=$1 AND f.id=ANY($8) AND f.scope='private'
              AND NOT ($4 AND f.owner_id IN ($2,$3)))"
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(of("page"))
    .bind(of("issue"))
    .bind(of("comment"))
    .bind(of("fact"))
    .bind(of("request"))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Those of the given references that are `concealed`. Many pages, issues and comments cost one query.
pub(crate) async fn concealed_among(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    refs: impl IntoIterator<Item = &Ref>,
) -> Result<HashSet<Ref>, ErrorCode> {
    let (mut pages, mut issues, mut comments) = (vec![], vec![], vec![]);
    let mut closed = HashSet::new();
    for reference in refs.into_iter().collect::<HashSet<_>>() {
        match reference {
            Ref::Object { kind, id } if kind == "page" => pages.push(*id),
            Ref::Object { kind, id } if kind == "issue" => issues.push(*id),
            Ref::Object { kind, id } if kind == "comment" => comments.push(*id),
            // Facts rest on further sources, and names have to be looked up first.
            other => {
                if concealed(tx, viewer, other).await? {
                    closed.insert(other.clone());
                }
            }
        }
    }
    let rows: Vec<(String, Id)> = sqlx::query_as(concat!(
        "SELECT 'page',p.id FROM pages p WHERE p.workspace_id=$1 AND p.id=ANY($5) AND NOT ",
        page_visible!(),
        " UNION ALL SELECT 'issue',i.id FROM issues i WHERE i.workspace_id=$1 AND i.id=ANY($6) AND NOT ",
        issue_visible!(),
        " UNION ALL SELECT 'comment',c.id FROM comments c JOIN issues i ON i.workspace_id=c.workspace_id AND i.id=c.issue_id
          WHERE c.workspace_id=$1 AND c.id=ANY($7) AND NOT ",
        issue_visible!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(pages)
    .bind(issues)
    .bind(comments)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    closed.extend(rows.into_iter().map(|(kind, id)| object(&kind, id)));
    Ok(closed)
}

/// Drop a proof whose source this viewer may no longer read. The quote would repeat it.
pub(crate) async fn redact(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    proof: &mut Option<Proof>,
) -> Result<(), ErrorCode> {
    if let Some(p) = proof
        && concealed(tx, viewer, &p.source_ref).await?
    {
        *proof = None;
    }
    Ok(())
}

/// Whether an id that is already taken may be reported as such. A hidden record looks missing.
pub(crate) async fn taken(tx: &mut Tx<'_>, viewer: &Viewer, record: &Ref) -> ErrorCode {
    match concealed(tx, viewer, record).await {
        Ok(false) => StaleRevision,
        Ok(true) => NotFound,
        Err(e) => e,
    }
}

/// Structural provenance: a note, a readable source and a quote that occurs in it.
/// Shared records cannot cite a private source, so `private` says whether the target is private.
pub async fn check_proof(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    proof: Option<&Proof>,
    private: bool,
) -> Result<Option<bool>, ErrorCode> {
    let Some(proof) = proof else { return Ok(None) };
    if proof.note.trim().is_empty() {
        return Ok(Some(false));
    }
    let (kind, id) = match resolve(tx, viewer, &proof.source_ref).await {
        Ok(found) => found,
        Err(NotFound) => return Ok(Some(false)),
        Err(e) => return Err(e),
    };
    if !private {
        // What nobody in particular cannot read is not for everybody.
        let anyone = Viewer {
            actor: Id::nil(),
            owner: Id::nil(),
            delegated: false,
            ..viewer.clone()
        };
        let hidden = concealed(tx, &anyone, &object(&kind, id)).await?;
        if hidden {
            return Ok(Some(false));
        }
    }
    let Some(quote) = &proof.quote else {
        return Ok(Some(true));
    };
    let sql = match kind.as_str() {
        "issue" => {
            "SELECT concat_ws(E'\\n',title,body,stand->>'goal',stand->>'done',stand->>'next',stand->>'where',stand->>'open')
             FROM issues WHERE workspace_id=$1 AND id=$2"
        }
        "comment" => "SELECT body FROM comments WHERE workspace_id=$1 AND id=$2",
        "page" => "SELECT title||E'\\n'||markdown FROM pages WHERE workspace_id=$1 AND id=$2",
        "fact" | "memory_fact" => "SELECT text FROM memory_facts WHERE workspace_id=$1 AND id=$2",
        "request" => {
            "SELECT concat_ws(E'\\n',body->>'question',body->>'need',body->>'reason',body->>'success',body->>'instruction',outcome->>'text',
               (SELECT string_agg(reply->>'text',E'\\n') FROM request_messages WHERE workspace_id=$1 AND request_id=$2))
             FROM requests WHERE workspace_id=$1 AND id=$2"
        }
        _ => return Ok(Some(false)),
    };
    let text: Option<String> = sqlx::query_scalar(sql)
        .bind(viewer.workspace)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .flatten();
    Ok(Some(
        !quote.trim().is_empty() && text.is_some_and(|t| t.contains(quote.as_str())),
    ))
}

/// Work across workspaces needs a login that row security does not filter. Without this check it
/// would find nothing and call that a success.
pub(crate) async fn all_workspaces(pool: &sqlx::PgPool) -> Result<(), ErrorCode> {
    let filtered: bool = sqlx::query_scalar("SELECT row_security_active('workspaces')")
        .fetch_one(pool)
        .await
        .map_err(db)?;
    if filtered { Err(Unavailable) } else { Ok(()) }
}

pub fn page_size(limit: Option<u32>) -> Result<i64, ErrorCode> {
    match limit.unwrap_or(25) {
        n @ 1..=100 => Ok(n.into()),
        _ => Err(InvalidInput),
    }
}
pub fn total(rows: &[PgRow]) -> Result<u32, ErrorCode> {
    rows.first()
        .map_or(Ok(0), |r| r.try_get::<i64, _>("total").map_err(db))?
        .try_into()
        .map_err(|_| Unavailable)
}

/// Binds a page position to its caller and query. Cursors carry no authority: every page rechecks access.
pub struct Cursor(String);
impl Cursor {
    pub fn new<T: Serialize>(auth: AuthContext, query: &T) -> Result<Self, ErrorCode> {
        let bytes = serde_json::to_vec(&(auth.workspace, auth.actor, auth.connection, query))
            .map_err(|_| Unavailable)?;
        Ok(Self(URL_SAFE_NO_PAD.encode(&Sha256::digest(bytes)[..12])))
    }
    pub fn read<T: DeserializeOwned>(&self, cursor: Option<&str>) -> Result<Option<T>, ErrorCode> {
        let Some(cursor) = cursor else {
            return Ok(None);
        };
        let bytes = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| CursorExpired)?;
        let (binding, position): (String, T) =
            serde_json::from_slice(&bytes).map_err(|_| CursorExpired)?;
        if binding != self.0 {
            return Err(CursorExpired);
        }
        Ok(Some(position))
    }
    pub fn write<T: Serialize>(&self, position: &T) -> Result<String, ErrorCode> {
        serde_json::to_vec(&(&self.0, position))
            .map(|b| URL_SAFE_NO_PAD.encode(b))
            .map_err(|_| Unavailable)
    }
}
