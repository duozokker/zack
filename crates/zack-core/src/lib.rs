pub mod access;
pub mod audit;
pub mod auth;
mod backlinks;
pub mod connectors;
pub mod contacts;
mod index;
pub mod issues;
pub mod migrate_v1;
pub mod projects;
mod quiet;
pub mod ready;
pub mod requests;
pub mod rights;
pub mod sweep;
pub mod sync;
use sqlx::{
    PgPool,
    migrate::{MigrateError, Migrator},
};
use std::path::Path;
use tokio::sync::broadcast;
pub use zack_proto::AuthContext as Principal;
use zack_proto::{ErrorCode, Hint, Input, Kind, Secret, SecretMap};
use zack_vault::VaultRoot;

// Only sibling reads of a single MCP execute share this gate. They can
// wait for hints concurrently without reserving any database slots.
tokio::task_local! {
    pub static READ_BATCH: std::sync::Arc<tokio::sync::Semaphore>;
}

pub async fn read_slot() -> Option<tokio::sync::OwnedSemaphorePermit> {
    let gate = READ_BATCH.try_with(std::sync::Arc::clone).ok()?;
    Some(gate.acquire_owned().await.expect("batch gate stays open"))
}

pub type Deadline = tokio::time::Instant;
pub type AppState = std::sync::Arc<Core>;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;
pub struct Core {
    pub pool: PgPool,
    pub root: Option<VaultRoot>,
    pub hints: broadcast::Sender<Hint>,
    pub pgvector_enabled: bool,
    pub public_origin: String,
    pub dev_mode: bool,
}

#[derive(Clone, Copy)]
pub struct Call<'a> {
    pub core: &'a Core,
    pub auth: Principal,
    pub idempotency_key: Option<&'a str>,
    /// The owner of this agent wants to approve the write, so it becomes a suggestion. Only
    /// [`rights::gate`] decides that.
    pub waits: bool,
}

pub struct Envelope {
    pub input: Input,
    pub idempotency_key: Option<String>,
}
pub enum Output {
    Public(serde_json::Value),
    Secret(Secret),
    SecretMap(SecretMap),
}

// With 2 s lock waits and pauses of 0.5, 1, 2 and then 4 s this is
// 59.5 s of contention. Do not time out a successful long backfill.
const MIGRATION_ATTEMPTS: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum MigrationFailure {
    #[error(transparent)]
    Sql(#[from] MigrateError),
    #[error(
        "migration lock contention persisted after {MIGRATION_ATTEMPTS} attempts. Retry after the competing transaction finishes. {0}"
    )]
    Busy(#[source] MigrateError),
}

pub async fn run_migrations(pool: &PgPool, path: &Path) -> Result<(), MigrationFailure> {
    let migrator = Migrator::new(path).await?;
    let mut attempts = 0;
    loop {
        attempts += 1;
        // A failed migration can leave SQLx's session advisory lock held.
        // Never put this session, its timeout or its lock back in the pool.
        let result = {
            let mut conn = pool.acquire().await.map_err(MigrateError::from)?;
            conn.close_on_drop();
            sqlx::query("SET lock_timeout='2s'")
                .execute(&mut *conn)
                .await
                .map_err(MigrateError::from)?;
            migrator.run_direct(&mut *conn).await
        };
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                let busy = matches!(&error, MigrateError::Execute(e)|MigrateError::ExecuteMigration(e,_)
                    if matches!(e.as_database_error().and_then(|d| d.code()).as_deref(),
                        Some("55P03" | "40P01")));
                if !busy {
                    return Err(error.into());
                }
                if attempts == MIGRATION_ATTEMPTS {
                    return Err(MigrationFailure::Busy(error));
                }
                // SQLx retries only unapplied files. A deadlock victim has
                // already rolled back, so let old readers finish before retrying.
                let pause = 500_u64 << (attempts - 1).min(3);
                tokio::time::sleep(std::time::Duration::from_millis(pause)).await;
            }
        }
    }
}

impl Core {
    pub fn new(pool: PgPool, root: Option<VaultRoot>) -> Self {
        Self {
            pool,
            root,
            hints: broadcast::channel(256).0,
            pgvector_enabled: false,
            public_origin: "http://127.0.0.1:3000".into(),
            dev_mode: false,
        }
    }

    pub fn subscribe_hints(&self) -> broadcast::Receiver<Hint> {
        self.hints.subscribe()
    }

    pub fn publish_hint(&self, hint: Hint) {
        let _ = self.hints.send(hint);
    }
    pub async fn dispatch(
        &self,
        principal: Principal,
        envelope: Envelope,
        deadline: Deadline,
    ) -> Result<Output, ErrorCode> {
        self.dispatch_at_restore(principal, envelope, deadline, None)
            .await
    }

    /// An offline edit can name the restore generation in which it was queued.
    /// After a restore, even the same revision can describe a different edit.
    pub async fn dispatch_at_restore(
        &self,
        principal: Principal,
        envelope: Envelope,
        deadline: Deadline,
        restores: Option<zack_proto::Seq>,
    ) -> Result<Output, ErrorCode> {
        let work = async {
            // Waiting holds no transaction, so it cannot run inside the usual one.
            if let Input::RequestWait(input) = envelope.input {
                Input::RequestWait(input.clone()).validate()?;
                let page = requests::wait(self, principal, *input, deadline).await?;
                return Ok(Output::Public(access::json(&page)?));
            }
            self.with_tx(principal, envelope, restores).await
        };
        tokio::time::timeout_at(deadline, work)
            .await
            .map_err(|_| ErrorCode::Unavailable)?
    }
    async fn with_tx(
        &self,
        p: Principal,
        envelope: Envelope,
        restores: Option<zack_proto::Seq>,
    ) -> Result<Output, ErrorCode> {
        let kind = permitted(p, &envelope.input)?;
        if kind == Kind::Read {
            let _slot = read_slot().await;
            let mut tx = self.read(p).await?;
            // A revoked connection reads nothing, whatever the operation checks itself.
            access::Viewer::load(&mut tx, p).await?;
            let call = Call {
                core: self,
                auth: p,
                idempotency_key: envelope.idempotency_key.as_deref(),
                waits: false,
            };
            let output = self.route(&mut tx, call, envelope.input).await?;
            tx.commit().await.map_err(access::db)?;
            return Ok(output);
        }
        let key = envelope.idempotency_key.ok_or(ErrorCode::InvalidInput)?;
        well_formed(&key)?;
        let (mut tx, current) = self.write(p).await?;
        let restored = restores.is_some_and(|value| value.get() != current);
        let done = self
            .execute(&mut tx, p, envelope.input, key, restored)
            .await?;
        let hint = finish(&mut tx, p, std::slice::from_ref(&done)).await?;
        tx.commit().await.map_err(access::db)?;
        if let Some(hint) = hint {
            self.publish_hint(hint);
        }
        Ok(done.output)
    }

    /// Run 1 to 20 writes as one commit under one workspace lock. Either all of them happen or none,
    /// and the error names the item that stopped the batch.
    ///
    /// Every item carries its own idempotency key and `outer_key` binds the whole list, so a retry
    /// gets the same answers. A review cannot be half of an atomic change, so more than one item may
    /// not ask for one.
    pub async fn dispatch_batch(
        &self,
        principal: Principal,
        outer_key: &str,
        items: Vec<(Input, String)>,
        deadline: Deadline,
    ) -> Result<Vec<Output>, (usize, ErrorCode)> {
        let at = std::sync::atomic::AtomicUsize::new(0);
        let place = || at.load(std::sync::atomic::Ordering::Relaxed);
        let work = self.batch(principal, outer_key, items, &at);
        match tokio::time::timeout_at(deadline, work).await {
            Ok(Ok(outputs)) => Ok(outputs),
            Ok(Err(code)) => Err((place(), code)),
            Err(_) => Err((place(), ErrorCode::Unavailable)),
        }
    }
    /// `at` always holds the item that is being looked at.
    async fn batch(
        &self,
        p: Principal,
        outer_key: &str,
        items: Vec<(Input, String)>,
        at: &std::sync::atomic::AtomicUsize,
    ) -> Result<Vec<Output>, ErrorCode> {
        let reach = |n| at.store(n, std::sync::atomic::Ordering::Relaxed);
        if !(1..=20).contains(&items.len()) {
            return Err(ErrorCode::InvalidInput);
        }
        well_formed(outer_key)?;
        let several = items.len() > 1;
        for (n, (input, key)) in items.iter().enumerate() {
            reach(n);
            well_formed(key)?;
            let batched =
                zack_proto::operation(input.name()).is_some_and(|o| o.code_tool == Some("apply"));
            // One item may share the key of its batch. Two items may never share one.
            if permitted(p, input)? == Kind::Read
                || !batched
                || several && (key == outer_key || asks_for_review(input))
                || items[..n].iter().any(|(_, earlier)| earlier == key)
            {
                return Err(ErrorCode::InvalidInput);
            }
        }
        reach(0);
        let (mut tx, _) = self.write(p).await?;
        if several || items[0].1 != outer_key {
            let call = Call {
                core: self,
                auth: p,
                idempotency_key: Some(outer_key),
                waits: false,
            };
            auth::prepare_batch(&mut tx, call, outer_key, &items).await?;
        }
        let mut done = Vec::with_capacity(items.len());
        for (n, (input, key)) in items.into_iter().enumerate() {
            reach(n);
            let one = self.execute(&mut tx, p, input, key, false).await?;
            if several && one.receipt.is_some() && opened_review(&one) {
                return Err(ErrorCode::InvalidInput);
            }
            // The next item is no part of an undo.
            sqlx::query("SELECT set_config('zack.undo','',true)")
                .execute(&mut *tx)
                .await
                .map_err(access::db)?;
            done.push(one);
        }
        let hint = finish(&mut tx, p, &done).await?;
        tx.commit().await.map_err(access::db)?;
        if let Some(hint) = hint {
            self.publish_hint(hint);
        }
        Ok(done.into_iter().map(|d| d.output).collect())
    }

    /// A transaction that holds the workspace lock to its end.
    async fn write(&self, p: Principal) -> Result<(Tx<'static>, i64), ErrorCode> {
        let mut tx = self.pool.begin().await.map_err(access::db)?;
        access::scope_tx(&mut tx, p.workspace, Some(p.actor)).await?;
        let restores = sqlx::query_scalar("SELECT restores FROM workspaces WHERE id=$1 FOR UPDATE")
            .bind(p.workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(access::db)?
            .ok_or(ErrorCode::Forbidden)?;
        Ok((tx, restores))
    }

    /// Run one write, or answer it from its receipt.
    async fn execute(
        &self,
        tx: &mut Tx<'_>,
        p: Principal,
        input: Input,
        key: String,
        restored: bool,
    ) -> Result<Done, ErrorCode> {
        access::because(None);
        let op = input.name();
        let mut call = Call {
            core: self,
            auth: p,
            idempotency_key: Some(&key),
            waits: false,
        };
        let digest = match auth::prepare_write(tx, call, &input, &key).await? {
            auth::Write::Replay(output) => {
                return Ok(Done {
                    op,
                    key,
                    output,
                    receipt: None,
                });
            }
            // Only new work can overwrite a restored record. A committed
            // retry must still return its receipt after a restore.
            auth::Write::Fresh(_) if restored => return Err(ErrorCode::CursorExpired),
            auth::Write::Fresh(digest) => digest,
        };
        // Before anything of the operation runs. A retry of what was already done got its answer above.
        let viewer = access::Viewer::load(tx, p).await?;
        call.waits = rights::gate(tx, &viewer, &input).await?;
        // One open suggestion of a kind is enough. A second one would only be another card.
        let wanted = rights::outline(&input);
        let twin = match &wanted {
            Some(wanted) => rights::twin(tx, p, wanted).await?,
            None => None,
        };
        let creates = wanted.is_some_and(|w| w.creates());
        let start = sync::progress(tx, p.workspace).await?;
        let seen = sync::before(tx, p, &input).await?;
        let output = match self.route(tx, call, input).await {
            // The first one reserved the id of this new record. That it exists is the answer.
            Err(ErrorCode::StaleRevision) if creates && twin.is_some() => {
                return Err(ErrorCode::InvalidTransition);
            }
            output => output?,
        };
        if twin.is_some() && waits(&output) {
            return Err(ErrorCode::InvalidTransition);
        }
        // The operation had to make a card of it. If it did not, nothing happens at all.
        if call.waits && !waits(&output) && !rights::own_step(&viewer, op, &output) {
            access::because(access::Why::Switch);
            return Err(ErrorCode::Forbidden);
        }
        if sync::progress(tx, p.workspace).await? == start {
            sync::after(tx, p, seen, &output).await?;
        }
        // A repeated heartbeat and an acknowledgment change no shared state, so they wake nobody.
        let quiet = match op {
            "session.beat" => sync::progress(tx, p.workspace).await? == start,
            "request.ack" => true,
            _ => false,
        };
        let event = if quiet {
            None
        } else {
            Some(sync::attributed(tx, p, op, start).await?)
        };
        Ok(Done {
            op,
            key,
            output,
            receipt: Some((digest, event)),
        })
    }

    /// One consistent, read-only view scoped to its caller.
    pub(crate) async fn read(&self, p: Principal) -> Result<Tx<'static>, ErrorCode> {
        let mut tx = self.pool.begin().await.map_err(access::db)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ,READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(access::db)?;
        access::scope_tx(&mut tx, p.workspace, Some(p.actor)).await?;
        Ok(tx)
    }

    async fn route(
        &self,
        tx: &mut Tx<'_>,
        call: Call<'_>,
        input: Input,
    ) -> Result<Output, ErrorCode> {
        let auth = call.auth;
        let root = || self.root.as_ref().ok_or(ErrorCode::Unavailable);
        let value = match input {
            Input::Prime(v) => serde_json::to_value(sync::prime(tx, call, *v).await?),
            Input::Ops(v) => serde_json::to_value(sync::ops(tx, call, *v).await?),
            Input::Search(v) => serde_json::to_value(
                zack_memory::search::search(tx, auth, self.pgvector_enabled, *v).await?,
            ),
            Input::Directory(v) => serde_json::to_value(auth::directory(tx, call, *v).await?),
            Input::SessionBeat(v) => serde_json::to_value(auth::session_beat(tx, call, *v).await?),
            Input::InboxList(v) => serde_json::to_value(requests::inbox_list(tx, call, *v).await?),
            Input::EventList(v) => serde_json::to_value(audit::event_list(tx, call, *v).await?),
            Input::EventUndo(v) => serde_json::to_value(audit::event_undo(tx, call, *v).await?),
            Input::ProjectList(v) => {
                serde_json::to_value(projects::project_list(tx, call, *v).await?)
            }
            Input::ProjectSave(v) => {
                serde_json::to_value(projects::project_save(tx, call, *v).await?)
            }
            Input::MilestoneSave(v) => {
                serde_json::to_value(projects::milestone_save(tx, call, *v).await?)
            }
            Input::CycleSave(v) => serde_json::to_value(projects::cycle_save(tx, call, *v).await?),
            Input::LabelSave(v) => serde_json::to_value(projects::label_save(tx, call, *v).await?),
            Input::ViewSave(v) => serde_json::to_value(projects::view_save(tx, call, *v).await?),
            Input::ContactList(v) => {
                serde_json::to_value(contacts::contact_list(tx, call, *v).await?)
            }
            Input::ContactSave(v) => {
                serde_json::to_value(contacts::contact_save(tx, call, *v).await?)
            }
            Input::NoteSave(v) => serde_json::to_value(contacts::note_save(tx, call, *v).await?),
            Input::IssueList(v) => serde_json::to_value(issues::issue_list(tx, call, *v).await?),
            Input::IssueGet(v) => serde_json::to_value(issues::issue_get(tx, call, *v).await?),
            Input::IssueCreate(v) => {
                serde_json::to_value(issues::issue_create(tx, call, *v).await?)
            }
            Input::IssueUpdate(v) => {
                serde_json::to_value(issues::issue_update(tx, call, *v).await?)
            }
            Input::IssueTransition(v) => {
                serde_json::to_value(issues::issue_transition(tx, call, *v).await?)
            }
            Input::IssueRelate(v) => {
                serde_json::to_value(issues::issue_relate(tx, call, *v).await?)
            }
            Input::IssueComment(v) => {
                serde_json::to_value(issues::issue_comment(tx, call, *v).await?)
            }
            Input::ProposalList(v) => {
                serde_json::to_value(issues::proposal_list(tx, call, *v).await?)
            }
            Input::ProposalResolve(v) => {
                serde_json::to_value(issues::proposal_resolve(tx, call, *v).await?)
            }
            Input::PageGet(v) => serde_json::to_value(zack_memory::pages::get(tx, auth, *v).await?),
            Input::PageSave(v) => {
                serde_json::to_value(zack_memory::pages::save(tx, auth, *v).await?)
            }
            Input::PageHistory(v) => {
                serde_json::to_value(zack_memory::pages::history(tx, auth, *v).await?)
            }
            Input::FactList(v) => {
                serde_json::to_value(zack_memory::facts::list(tx, auth, *v).await?)
            }
            Input::FactRecord(v) => {
                serde_json::to_value(zack_memory::facts::record(tx, auth, *v).await?)
            }
            Input::GraphGet(v) => {
                serde_json::to_value(zack_memory::graph::get(tx, auth, *v).await?)
            }
            Input::GraphLink(v) => {
                serde_json::to_value(zack_memory::graph::link(tx, auth, *v).await?)
            }
            Input::MemoryEmbed(v) => serde_json::to_value(
                zack_memory::search::embed(tx, auth, self.pgvector_enabled, *v).await?,
            ),
            Input::SkillExport(v) => {
                serde_json::to_value(zack_memory::export::export(tx, auth, *v).await?)
            }
            Input::RequestList(v) => {
                serde_json::to_value(requests::request_list(tx, call, *v).await?)
            }
            Input::RequestAsk(v) => {
                serde_json::to_value(requests::request_ask(tx, call, *v).await?)
            }
            Input::RequestHandoff(v) => {
                serde_json::to_value(requests::request_handoff(tx, call, *v).await?)
            }
            Input::RequestClaim(v) => {
                serde_json::to_value(requests::request_claim(tx, call, *v).await?)
            }
            Input::RequestAnswer(v) => {
                serde_json::to_value(requests::request_answer(tx, call, *v).await?)
            }
            Input::RequestTakeover(v) => {
                serde_json::to_value(requests::request_takeover(tx, call, *v).await?)
            }
            Input::RequestDeliver(v) => {
                serde_json::to_value(requests::request_deliver(tx, call, *v).await?)
            }
            Input::RequestStop(v) => {
                serde_json::to_value(requests::request_stop(tx, call, *v).await?)
            }
            Input::RequestWait(v) => {
                serde_json::to_value(requests::request_wait(tx, call, *v).await?)
            }
            Input::RequestAck(v) => {
                serde_json::to_value(requests::request_ack(tx, call, *v).await?)
            }
            Input::KeyList(v) => {
                serde_json::to_value(zack_vault::store::list(tx, root()?, auth, *v).await?)
            }
            Input::KeyGet(v) => {
                serde_json::to_value(zack_vault::store::get(tx, root()?, auth, *v).await?)
            }
            Input::KeyCollection(v) => {
                serde_json::to_value(zack_vault::store::collection(tx, root()?, auth, *v).await?)
            }
            Input::KeySet(v) => {
                serde_json::to_value(zack_vault::store::set(tx, root()?, auth, *v).await?)
            }
            Input::KeyRequest(v) => {
                let viewer = access::Viewer::load(tx, auth).await?;
                if let Some(issue) = v.issue
                    && !access::visible(tx, &viewer, "issue", issue).await?
                {
                    return Err(ErrorCode::NotFound);
                }
                let key = call.idempotency_key.ok_or(ErrorCode::InvalidInput)?;
                let batch = zack_vault::leases::request(tx, root()?, auth, key, *v).await?;
                serde_json::to_value(requests::masked(tx, &viewer, batch).await?)
            }
            Input::KeyGrant(v) => {
                let viewer = access::Viewer::load(tx, auth).await?;
                // A handoff and its keys are one decision. `request.answer` makes it.
                if requests::decided_by_handoff(tx, auth.workspace, v.id).await? {
                    let known = access::visible(tx, &viewer, "request", v.id).await?;
                    return Err(if known {
                        ErrorCode::InvalidTransition
                    } else {
                        ErrorCode::NotFound
                    });
                }
                let batch = zack_vault::leases::grant(tx, root()?, auth, *v).await?;
                serde_json::to_value(requests::masked(tx, &viewer, batch).await?)
            }
            Input::KeyExtend(v) => {
                serde_json::to_value(zack_vault::leases::extend(tx, root()?, auth, *v).await?)
            }
            Input::KeyRevoke(v) => {
                serde_json::to_value(zack_vault::leases::revoke(tx, root()?, auth, *v).await?)
            }
            Input::KeyRedeem(v) => {
                return Ok(Output::SecretMap(
                    zack_vault::leases::redeem(tx, root()?, auth, *v).await?,
                ));
            }
            Input::KeySsh(v) => {
                serde_json::to_value(zack_vault::ssh::ssh(tx, root()?, auth, *v).await?)
            }
            Input::KeyReceive(v) => {
                return Ok(Output::Secret(
                    zack_vault::one_use::receive(tx, root()?, auth, *v).await?,
                ));
            }
            Input::ConnectorList(v) => {
                serde_json::to_value(connectors::connector_list(tx, call, *v).await?)
            }
            Input::ConnectorSave(v) => {
                serde_json::to_value(connectors::connector_save(tx, call, *v).await?)
            }
        }
        .map_err(|_| ErrorCode::Unavailable)?;
        Ok(Output::Public(value))
    }
}

/// One write that ran in the current transaction.
struct Done {
    op: &'static str,
    key: String,
    output: Output,
    /// Digest and audit entry of a fresh write. A replay already has its receipt.
    receipt: Option<([u8; 32], Option<zack_proto::Id>)>,
}

/// Give everything the transaction staged one sequence number, and every write its receipt.
async fn finish(tx: &mut Tx<'_>, p: Principal, done: &[Done]) -> Result<Option<Hint>, ErrorCode> {
    let fresh = || done.iter().filter_map(|d| Some((d, d.receipt?)));
    let (seq, hint) = if fresh().any(|(_, (_, event))| event.is_some()) {
        let keys: Vec<&str> = fresh().map(|(d, _)| d.key.as_str()).collect();
        let (seq, hint) = sync::publish(tx, p, &keys).await?;
        (seq, Some(hint))
    } else {
        (sync::head(tx, p.workspace).await?, None)
    };
    for (d, (digest, event)) in fresh() {
        let receipt = sync::Receipt {
            op: d.op,
            key: &d.key,
            digest,
            event,
            output: &d.output,
        };
        sync::receipt(tx, p, seq, receipt).await?;
    }
    Ok(hint)
}

fn well_formed(key: &str) -> Result<(), ErrorCode> {
    if (16..=128).contains(&key.len()) && key.bytes().all(|c| matches!(c, 32..=126)) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidInput)
    }
}
/// What needs no database: a valid input, on a channel that may carry it.
fn permitted(p: Principal, input: &Input) -> Result<Kind, ErrorCode> {
    input.validate()?;
    let op = zack_proto::operation(input.name()).ok_or(ErrorCode::InvalidInput)?;
    let secret = op.channel == zack_proto::OpChannel::Private
        || matches!(input,Input::RequestDeliver(v) if matches!(v.result,zack_proto::Delivery::Credential{..}));
    if secret && !p.private {
        return Err(ErrorCode::Forbidden);
    }
    Ok(op.kind)
}
/// Writes that always put a card in front of somebody.
fn asks_for_review(input: &Input) -> bool {
    match input {
        Input::RequestAsk(_)
        | Input::RequestHandoff(_)
        | Input::RequestTakeover(_)
        | Input::KeyRequest(_) => true,
        Input::IssueCreate(v) => v.mode == zack_proto::Mode::Draft,
        _ => false,
    }
}
/// Writes that turned into a question because the caller may not decide alone.
fn opened_review(done: &Done) -> bool {
    let Output::Public(value) = &done.output else {
        return false;
    };
    match done.op {
        "issue.create" | "issue.update" | "issue.transition" | "page.save" | "project.save"
        | "label.save" => waits(&done.output),
        "request.claim" => value["state"] == "pending_release",
        _ => false,
    }
}
/// A proposal in place of the record that was to be written.
fn waits(output: &Output) -> bool {
    matches!(output, Output::Public(value) if value["type"] == "proposal")
}

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error("database extensions unavailable")]
    Database(#[from] sqlx::Error),
    #[error("required search or crypto extension is missing")]
    MissingExtension,
}

pub async fn check_extensions(pool: &PgPool) -> Result<Option<String>, StartupError> {
    let rows:Vec<(String,String)>=sqlx::query_as("SELECT extname::text,extversion FROM pg_extension WHERE extname IN ('pgcrypto','pg_trgm','vector')").fetch_all(pool).await?;
    if !["pgcrypto", "pg_trgm"]
        .iter()
        .all(|n| rows.iter().any(|(s, v)| s == n && !v.is_empty()))
    {
        return Err(StartupError::MissingExtension);
    }
    Ok(rows
        .into_iter()
        .find(|(s, _)| s == "vector")
        .map(|(_, v)| v))
}
