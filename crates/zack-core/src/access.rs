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

/// Why a write was refused, where the code alone cannot say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// This field has to be corrected.
    Field(&'static str),
    /// The value is fine, but the sub-issues of the record stand against this field.
    Children(&'static str),
    /// The owner of the agent wants to approve what it does.
    Switch,
    /// The same, for a pull request on an issue that is not assigned to the agent.
    Link,
    /// The person who was asked to open something cannot open it.
    Giver,
    /// Only the session that Zack started for an issue can give the whole issue away.
    Gives,
    /// An agent uses the computer that this yes comes from.
    Driven,
    /// Plain words open nothing. The yes is given on the page of the request.
    Words,
    /// The company does not use this part of Zack.
    Off(zack_proto::parts::Part),
}
tokio::task_local! {
    static WHY: std::cell::Cell<Option<Why>>;
    static SAID: std::cell::RefCell<Option<Said>>;
}
/// A refusal in words, where it depends on the records: what is wrong, and what to do instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub message: String,
    pub next: String,
    /// How long it stays refused, if that is known.
    pub wait: Option<std::time::Duration>,
}
/// Runs one request, so that its refusal can be explained with [`why`] and [`said`].
pub async fn explained<T>(request: impl Future<Output = T>) -> T {
    let request = SAID.scope(Default::default(), request);
    WHY.scope(Default::default(), request).await
}
pub fn why() -> Option<Why> {
    WHY.try_with(|w| w.get()).ok().flatten()
}
/// The words of the last refusal, if it had some of its own.
pub fn said() -> Option<Said> {
    SAID.try_with(|s| s.borrow().clone()).ok().flatten()
}
pub fn wrong_field() -> Option<&'static str> {
    match why()? {
        Why::Field(name) | Why::Children(name) => Some(name),
        Why::Switch | Why::Link | Why::Giver | Why::Gives => None,
        Why::Driven | Why::Words | Why::Off(_) => None,
    }
}
pub(crate) fn because(why: impl Into<Option<Why>>) {
    let _ = WHY.try_with(|w| w.set(why.into()));
    let _ = SAID.try_with(|s| s.take());
}
/// Refuses with words of its own. They may name only what the caller can open.
pub fn refuse(code: ErrorCode, message: String, next: &str) -> ErrorCode {
    refuse_for(None, code, message, next)
}
/// The same, and it will do after `wait`.
pub(crate) fn refuse_for(
    wait: Option<std::time::Duration>,
    code: ErrorCode,
    message: String,
    next: &str,
) -> ErrorCode {
    let next = next.to_owned();
    let said = Said {
        message,
        next,
        wait,
    };
    let _ = SAID.try_with(|s| s.replace(Some(said)));
    code
}
/// This field is why the input is refused.
pub(crate) fn wrong(field: &'static str) -> ErrorCode {
    because(Why::Field(field));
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
/// The rows with these ids, whoever they belong to. `sql` takes the workspace and the ids.
pub(crate) async fn rows_by_id(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
    sql: &str,
) -> Result<Vec<PgRow>, ErrorCode> {
    sqlx::query(sql)
        .bind(workspace)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)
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
    /// This person, looking at the same moment.
    pub fn as_person(&self, person: Id) -> Self {
        Self {
            actor: person,
            owner: person,
            human: true,
            delegated: true,
            ..self.clone()
        }
    }

    /// The human whose private records are readable. Nil owns nothing.
    pub fn reader(&self) -> Id {
        if self.delegated {
            self.owner
        } else {
            Id::nil()
        }
    }

    /// Whether this is the person that a record belongs to. Only they decide who else may see it. An
    /// agent that reads what they keep private does not publish it for them, and does not take away
    /// what is shared.
    pub fn decides_audience(&self, owner: Id) -> bool {
        self.human && self.actor == owner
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

/// Whether issue `i` is work that anybody still sees: neither it nor its project is archived.
#[macro_export]
macro_rules! issue_live {
    () => {
        "(i.archived_at IS NULL AND NOT EXISTS(SELECT FROM projects _o
           WHERE _o.workspace_id=i.workspace_id AND _o.id=i.project_id AND _o.archived_at IS NOT NULL))"
    };
}
/// Row filter for page alias `p`, with the same binds.
#[macro_export]
macro_rules! page_visible {
    () => {
        "(p.scope='workspace' OR ($4 AND p.owner_id IN ($2,$3)))"
    };
}

/// Row filter for contact alias `k`, with the same binds.
#[macro_export]
macro_rules! contact_visible {
    () => {
        concat!(
            "(k.scope='workspace' OR ($4 AND (k.creator_id=$2 OR $3=",
            $crate::human_of!("k.workspace_id", "k.creator_id"),
            ")))"
        )
    };
}

/// Row filter for company alias `c`, with the same binds.
#[macro_export]
macro_rules! company_visible {
    () => {
        concat!(
            "(c.scope='workspace' OR ($4 AND (c.creator_id=$2 OR $3=",
            $crate::human_of!("c.workspace_id", "c.creator_id"),
            ")))"
        )
    };
}
/// Row filter for deal alias `d`, with the same binds.
#[macro_export]
macro_rules! deal_visible {
    () => {
        concat!(
            "(d.scope='workspace' OR ($4 AND (d.creator_id=$2 OR $3=",
            $crate::human_of!("d.workspace_id", "d.creator_id"),
            ")))"
        )
    };
}
/// Row filter for note alias `n`, with the same binds: whoever sees everything it is about. It uses
/// the aliases `k`, `c` and `d` inside.
#[macro_export]
macro_rules! note_visible {
    () => {
        concat!(
            "(NOT EXISTS(SELECT FROM contacts k WHERE k.workspace_id=n.workspace_id AND k.id=ANY(n.contacts) AND NOT ",
            $crate::contact_visible!(),
            ") AND NOT EXISTS(SELECT FROM companies c WHERE c.workspace_id=n.workspace_id AND c.id=ANY(n.companies) AND NOT ",
            $crate::company_visible!(),
            ") AND NOT EXISTS(SELECT FROM deals d WHERE d.workspace_id=n.workspace_id AND d.id=ANY(n.deals) AND NOT ",
            $crate::deal_visible!(),
            "))"
        )
    };
}
/// Whether an entry names no firm, itself or through a deal. What names one counts for that firm
/// wherever its people go. What names none counts for the firm that its person is in now. It takes the
/// columns of its companies and its deals, `$1` is the workspace, and it uses the aliases `_x` and
/// `_f` inside. The deals with a firm are looked up once for all entries: one by one Postgres can take
/// a bad index, right after an import.
#[macro_export]
macro_rules! names_no_firm {
    ($companies:literal,$deals:literal) => {
        concat!(
            "(",
            $companies,
            "='{}' AND (",
            $deals,
            "='{}' OR NOT (SELECT bool_or(_x IN (SELECT _f.id FROM deals _f WHERE _f.workspace_id=$1 AND _f.companies<>'{}')) FROM unnest(",
            $deals,
            ") _x)))"
        )
    };
}

/// Row filter for request alias `r`, with the same binds. It decides who may know that a request
/// exists. Its body, issue and outcome need the closer look in `requests`.
#[macro_export]
macro_rules! request_visible {
    () => {
        concat!(
            "(",
            zack_memory::takes_part!("r", "$2", "(CASE WHEN $4 THEN $3 END)"),
            ")"
        )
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
         WHERE i.workspace_id=$1 AND i.id=$3 AND (i.scope='workspace'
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

/// How much of a record this viewer has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standing {
    Open,
    /// It was archived, or what it belongs to was.
    Archived,
    /// It is somebody else's, or there is no such record.
    Hidden,
}
/// `zack_memory::scope::standing` as SQL for this crate's binds: $1 workspace, $2 actor, $3 owning
/// human, $4 delegated.
pub fn standing_sql(kind: &str, id: &str) -> String {
    zack_memory::scope::standing(kind, id, "$2", "(CASE WHEN $4 THEN $3 END)")
}
/// Whether the viewer may open the record, as part of a statement with those binds.
pub fn open_sql(kind: &str, id: &str) -> String {
    format!("{}=0", standing_sql(kind, id))
}
/// The one answer to "is this hidden?" for records of any kind, in one query. Every way out asks here.
pub async fn standings(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    records: &[(String, Id)],
) -> Result<Vec<Standing>, ErrorCode> {
    if records.is_empty() {
        return Ok(vec![]);
    }
    let (kinds, ids): (Vec<&str>, Vec<Id>) = records
        .iter()
        .map(|(kind, id)| match kind.as_str() {
            "memory_fact" => ("fact", *id),
            "view" => ("saved_view", *id),
            kind => (kind, *id),
        })
        .unzip();
    let found: Vec<i32> = sqlx::query_scalar(&format!(
        "SELECT {} FROM unnest($5::text[],$6::uuid[]) WITH ORDINALITY r(kind,id,place) ORDER BY place",
        standing_sql("r.kind", "r.id")
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(kinds)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(found
        .into_iter()
        .map(|level| match level {
            0 => Standing::Open,
            1 => Standing::Archived,
            _ => Standing::Hidden,
        })
        .collect())
}
pub async fn standing(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
) -> Result<Standing, ErrorCode> {
    let found = standings(tx, viewer, &[(kind.to_owned(), id)]).await?;
    found.into_iter().next().ok_or(Unavailable)
}

/// Current authorization for one record. Missing and hidden records are the same answer.
///
/// For what somebody takes part in, `standing` only knows whether the record is there. Who may open
/// it is said here.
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
    let sql = match kind {
        "proposal" => concat!(
            "SELECT EXISTS(SELECT FROM proposals p WHERE p.workspace_id=$1 AND p.id=candidate.id
              AND ($2 IN (p.author_id,p.reviewer_id) OR ($4 AND $3 IN (p.reviewer_id,",
            human_of!("p.workspace_id", "p.author_id"),
            "))))"
        ),
        "request" | "key_batch" | "batch" => concat!(
            "SELECT EXISTS(SELECT FROM requests r WHERE r.workspace_id=$1 AND r.id=candidate.id AND r.archived_at IS NULL AND ",
            request_visible!(),
            ")"
        ),
        "key_collection" | "collection" => {
            "SELECT EXISTS(SELECT FROM key_collections WHERE workspace_id=$1 AND id=candidate.id AND archived_at IS NULL
              AND $2=ANY(owner_id||visible_to||writers||approvers))"
        }
        "key_lease" | "lease" => {
            "SELECT EXISTS(SELECT FROM key_leases l JOIN requests r ON r.workspace_id=l.workspace_id AND r.id=l.batch_id
              WHERE l.workspace_id=$1 AND l.id=candidate.id AND $2 IN (l.target_actor_id,r.requester_id,r.target_id))"
        }
        _ => {
            let records: Vec<_> = ids.iter().map(|id| (kind.to_owned(), *id)).collect();
            let found = standings(tx, viewer, &records).await?;
            // An archived customer stays in every replica, with a flag, as projects do. A removed note
            // does not: it may have been written and removed before others could see them. Whoever
            // removed an entry of time gets the answer to that again.
            let shown = |s: &Standing| {
                *s == Standing::Open
                    || *s == Standing::Archived && matches!(kind, "contact" | "company" | "deal" | "time_entry")
            };
            let found = ids.iter().zip(found);
            return Ok(found.filter(|(_, s)| shown(s)).map(|(id, _)| *id).collect());
        }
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
    let records: Vec<_> = ids.iter().map(|id| ("fact".to_owned(), *id)).collect();
    let found = standings(tx, viewer, &records).await?;
    let open = ids.iter().zip(found);
    Ok(open
        .filter(|(_, standing)| *standing == Standing::Open)
        .map(|(id, _)| *id)
        .collect())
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
        Ref::Issue(_) | Ref::IssueKey(_) => {
            let id = zack_memory::scope::issue_id(tx, viewer.workspace, reference).await?;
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

/// Every page that ever held this name. New proofs name the page itself. In an older one nobody can
/// tell any more which of them was meant, because a private page can hold a name beside the shared one.
async fn named_pages(tx: &mut Tx<'_>, workspace: Id, slug: &str) -> Result<Vec<Id>, ErrorCode> {
    let held: Vec<Id> = sqlx::query_scalar(
        "SELECT page_id FROM page_aliases WHERE workspace_id=$1 AND slug=$2
         UNION SELECT page_id FROM page_versions WHERE workspace_id=$1 AND slug=$2",
    )
    .bind(workspace)
    .bind(slug)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if held.is_empty() {
        return Ok(slug.parse().into_iter().collect());
    }
    Ok(held)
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
            Ref::Issue(_) | Ref::IssueKey(_) => {
                let id = zack_memory::scope::issue_id(tx, workspace, &reference).await?;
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

/// Whether a text that rests on this reference stays away from the viewer: what it names, or anything
/// that one was taken from, is hidden or was taken away.
pub(crate) async fn concealed(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    reference: &Ref,
) -> Result<bool, ErrorCode> {
    Ok(!concealed_among(tx, viewer, [reference]).await?.is_empty())
}

/// Those of the given references that are `concealed`, with one query for all that name a record.
pub(crate) async fn concealed_among(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    refs: impl IntoIterator<Item = &Ref>,
) -> Result<HashSet<Ref>, ErrorCode> {
    let mut asked: Vec<(&Ref, (String, Id))> = vec![];
    let mut closed = HashSet::new();
    for reference in refs.into_iter().collect::<HashSet<_>>() {
        // A name may have meant several records. It is as closed as the most closed of them.
        let mut named = match reference {
            Ref::Object { .. } => vec![reference.clone()],
            _ => provenance(tx, viewer.workspace, reference).await?,
        };
        if named.is_empty() {
            closed.insert(reference.clone());
        }
        for r in named.drain(..) {
            if let Ref::Object { kind, id } = r {
                asked.push((reference, (kind, id)));
            }
        }
    }
    let (refs, records): (Vec<_>, Vec<_>) = asked.into_iter().unzip();
    let found = standings(tx, viewer, &records).await?;
    for (reference, standing) in refs.into_iter().zip(found) {
        if standing != Standing::Open {
            closed.insert(reference.clone());
        }
    }
    Ok(closed)
}

/// Whether a record is not for this viewer, where one that is only archived still counts: for what a
/// commit left of it, and for what was written for an issue, a request or the reason for a key.
pub(crate) async fn withheld(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
) -> Result<bool, ErrorCode> {
    Ok(standing(tx, viewer, kind, id).await? == Standing::Hidden)
}

/// Whether a text somewhere rests on this record, on what belongs to it or on a fact taken from it.
/// Such a text goes and comes back with its source, and no revision tells a replica.
pub(crate) async fn cited(
    tx: &mut Tx<'_>,
    workspace: Id,
    kind: &str,
    id: Id,
) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "WITH own(ref) AS (SELECT $2||':'||$3::uuid
            UNION ALL SELECT key FROM issue_aliases WHERE $2='issue' AND workspace_id=$1 AND issue_id=$3
            UNION ALL SELECT 'Z-'||number FROM issues WHERE $2='issue' AND workspace_id=$1 AND id=$3
            UNION ALL SELECT 'wiki:'||slug FROM page_aliases WHERE $2='page' AND workspace_id=$1 AND page_id=$3
            UNION ALL SELECT 'comment:'||id FROM comments WHERE $2='issue' AND workspace_id=$1 AND issue_id=$3
            UNION ALL SELECT 'request:'||id FROM requests WHERE $2='issue' AND workspace_id=$1 AND issue_id=$3
            UNION ALL SELECT 'fact:'||id FROM memory_facts WHERE $2='page' AND workspace_id=$1 AND page_id=$3
            UNION ALL SELECT 'contact_note:'||id FROM contact_notes WHERE workspace_id=$1
              AND ($2='contact' AND contacts @> ARRAY[$3] OR $2='company' AND companies @> ARRAY[$3] OR $2='deal' AND deals @> ARRAY[$3]))
         SELECT EXISTS(SELECT FROM memory_facts WHERE workspace_id=$1 AND source_ref IN (SELECT ref FROM own))
           OR EXISTS(SELECT FROM comments WHERE workspace_id=$1 AND evidence->>'source_ref' IN (SELECT ref FROM own))
           OR EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND evidence->>'source_ref' IN (SELECT ref FROM own))
           OR EXISTS(SELECT FROM proposals WHERE workspace_id=$1 AND evidence->>'source_ref' IN (SELECT ref FROM own))
           OR EXISTS(SELECT FROM requests WHERE workspace_id=$1 AND outcome->'evidence'->>'source_ref' IN (SELECT ref FROM own))
           OR EXISTS(SELECT FROM contacts WHERE $2='issue' AND workspace_id=$1 AND next_id=$3)
           OR $2 IN ('contact','contact_note','company','deal') AND (
              EXISTS(SELECT FROM memory_edges WHERE workspace_id=$1 AND source_ref IN (SELECT ref FROM own))
              OR EXISTS(SELECT FROM memory_entities n JOIN memory_edges e ON e.workspace_id=$1 AND n.id IN (e.from_id,e.to_id)
                 WHERE n.workspace_id=$1 AND n.kind=$2 AND n.object_id=$3))",
    )
    .bind(workspace)
    .bind(kind)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Drop a proof whose source this viewer may no longer read. The quote would repeat it.
pub async fn redact(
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
pub(crate) async fn taken(tx: &mut Tx<'_>, viewer: &Viewer, kind: &str, id: Id) -> ErrorCode {
    match standing(tx, viewer, kind, id).await {
        Ok(Standing::Hidden) => NotFound,
        Ok(_) => StaleRevision,
        Err(e) => e,
    }
}

/// Structural provenance: a note, a readable source and a quote that occurs in it. The source is
/// written back as the record it names now, because a name can mean another page tomorrow. So this
/// comes before anything stores the proof.
///
/// Shared records cannot cite a private source, so `private` says whether the target is private. A
/// request is the exception: whoever takes part may cite the work they do, and [`redact`] keeps the
/// proof from everybody else.
pub async fn check_proof(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    proof: Option<&mut Proof>,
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
    let kind = if kind == "memory_fact" {
        "fact".into()
    } else {
        kind
    };
    proof.source_ref = object(&kind, id);
    // Nobody would get to read what rests on something that was taken away.
    if concealed(tx, viewer, &object(&kind, id)).await? {
        return Ok(Some(false));
    }
    if !private && kind != "request" {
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
        "contact_note" => "SELECT text FROM contact_notes WHERE workspace_id=$1 AND id=$2",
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

/// Records whose visibility must be checked again before returning a stored result.
/// Quoted rows guard the result. Incidental links can also name missing records.
pub async fn result_sources(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    rows: &BTreeSet<Ref>,
    others: &BTreeSet<Ref>,
) -> Result<Option<Vec<(String, Id, Standing)>>, ErrorCode> {
    let references = rows.union(others).cloned().collect();
    let resolved = resolve_many(tx, viewer, &references).await?;
    // A history names what was taken away. That can still become private.
    let gone: Vec<(String, Id)> = references
        .iter()
        .filter(|r| !resolved.contains_key(r))
        .filter_map(|r| match r {
            Ref::Object { kind, id } => Some((kind.clone(), *id)),
            _ => None,
        })
        .collect();
    let standings = standings(tx, viewer, &gone).await?;
    // An archived row can still be checked on later reads. A hidden one cannot
    // guard a result which quotes it, even if the operation itself just succeeded.
    if gone.iter().zip(&standings).any(|((kind, id), standing)| {
        *standing == Standing::Hidden
            && matches!(
                kind.as_str(),
                "issue" | "page" | "contact" | "company" | "deal" | "contact_note"
            )
            && rows.contains(&object(kind, *id))
    }) {
        return Ok(None);
    }
    let gone = gone.into_iter().zip(standings);
    let found: HashSet<_> = gone
        .filter(|(_, standing)| *standing == Standing::Archived)
        .map(|((kind, id), standing)| (kind, id, standing))
        .chain(
            resolved
                .into_values()
                .map(|(kind, id)| (kind, id, Standing::Open)),
        )
        .collect();
    Ok(Some(found.into_iter().collect()))
}
