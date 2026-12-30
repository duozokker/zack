pub mod access;
pub mod account;
pub mod attachments;
pub mod audit;
pub mod auth;
mod backlinks;
pub mod connectors;
pub mod contacts;
pub mod crm;
mod index;
pub use index::{announce_made, catch_up_redactions, slack_request_visible_sql};
pub mod issues;
pub mod machines;
pub mod meaning;
mod mentions;
pub mod migrate_v1;
pub mod now;
pub mod nudge;
pub mod old_files;
pub mod parts;
pub mod projects;
pub mod ready;
pub mod requests;
pub mod rights;
pub mod rooms;
pub mod runner;
pub mod saved;
pub mod services;
pub mod shelves;
pub mod sources;
pub mod sweep;
pub mod sync;
pub mod time;
use sqlx::{
    PgConnection, PgPool,
    migrate::{MigrateError, Migrator},
};
use std::path::Path;
use tokio::sync::broadcast;
pub use zack_proto::AuthContext as Principal;
use zack_proto::{ErrorCode, Hint, Input, Kind, Secret, SecretMap};
use zack_vault::VaultRoot;

/// How a write holds its workspace against every other write. No key of the workspace changes, so
/// whoever only adds a row that belongs to it does not wait: every signed request does that once.
pub const HOLD: &str = "SELECT restores FROM workspaces WHERE id=$1 FOR NO KEY UPDATE";

pub type Deadline = tokio::time::Instant;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;
pub struct Core {
    pub pool: PgPool,
    pub root: Option<VaultRoot>,
    pub hints: broadcast::Sender<Hint>,
    pub pgvector_enabled: bool,
    /// Set once the search model is ready. Search works without it.
    pub model: std::sync::OnceLock<std::sync::Arc<dyn zack_memory::meaning::Model>>,
    pub public_origin: String,
    pub dev_mode: bool,
    /// The domain that mail for the team arrives at. None when the server cannot receive mail.
    pub mail_domain: Option<String>,
    /// The commit this server was built from, if it knows.
    pub commit: Option<String>,
    pub recent: requests::feedback::Recent,
}

#[derive(Clone, Copy)]
pub struct Call<'a> {
    pub core: &'a Core,
    pub auth: Principal,
    pub idempotency_key: Option<&'a str>,
    /// The owner of this agent wants to approve the write, so it becomes a suggestion. Only
    /// [`rights::gate`] decides that.
    pub waits: bool,
    /// Whether the program knows companies and deals. One of 1.0 does not, and means them when it
    /// writes a stage or a company into a contact.
    pub crm: bool,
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

/// How many migrations this database has. None before the first one.
async fn applied(conn: &mut PgConnection) -> i64 {
    let sql = "SELECT count(*) FROM _sqlx_migrations";
    sqlx::query_scalar(sql).fetch_one(conn).await.unwrap_or(0)
}
/// A database that was just restored has every migration and no numbers about its tables.
async fn unknown(conn: &mut PgConnection) -> bool {
    let sql = "SELECT EXISTS(SELECT FROM pg_class WHERE oid=to_regclass('search_postings') AND reltuples<0)";
    sqlx::query_scalar(sql)
        .fetch_one(conn)
        .await
        .unwrap_or(false)
}
/// Postgres plans with numbers about its tables. Old ones can lead a search through a way that
/// takes a hundred times as long. It collects them anew some time after much was written. This
/// does not wait for that. Nobody needs it to succeed.
pub(crate) async fn analyze(on: impl sqlx::PgExecutor<'_>) {
    if let Err(error) = sqlx::query("ANALYZE").execute(on).await {
        tracing::warn!(%error, "the numbers about the tables are not collected yet");
    }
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
            let before = applied(&mut conn).await;
            let result = migrator.run_direct(&mut *conn).await;
            if result.is_ok() && (applied(&mut conn).await != before || unknown(&mut conn).await) {
                analyze(&mut *conn).await;
            }
            result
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
            model: std::sync::OnceLock::new(),
            public_origin: "http://127.0.0.1:3000".into(),
            dev_mode: false,
            mail_domain: None,
            commit: None,
            recent: requests::feedback::Recent::default(),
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
        self.dispatch_for(principal, envelope, deadline, restores, true)
            .await
    }

    /// The REST projection also applies to receipts. Reject an unreadable save before committing it.
    pub async fn dispatch_for(
        &self,
        principal: Principal,
        envelope: Envelope,
        deadline: Deadline,
        restores: Option<zack_proto::Seq>,
        crm: bool,
    ) -> Result<Output, ErrorCode> {
        let work = async {
            // Waiting holds no transaction, so it cannot run inside the usual one.
            if let Input::RequestWait(input) = envelope.input {
                Input::RequestWait(input.clone()).validate()?;
                let page = requests::wait(self, principal, *input, deadline).await?;
                return Ok(Output::Public(access::json(&page)?));
            }
            self.with_tx(principal, envelope, restores, crm).await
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
        crm: bool,
    ) -> Result<Output, ErrorCode> {
        let op = envelope.input.name();
        let kind = permitted(p, &envelope.input)?;
        if kind == Kind::Read {
            // The model reads the query before a transaction begins.
            let question = match &envelope.input {
                Input::Search(input) => meaning::question(self, input).await,
                _ => None,
            };
            // Reading writes nothing, so what every team has from the start is made before.
            if matches!(envelope.input, Input::CrmSetup(_)) {
                crm::setup::begin(self, p).await?;
                crm::mail::address(self, p.workspace).await?;
            }
            let mut tx = self.read(p).await?;
            // A revoked connection reads nothing, whatever the operation checks itself.
            access::Viewer::load(&mut tx, p).await?;
            parts::check_input(&mut tx, p.workspace, &envelope.input).await?;
            let call = Call {
                core: self,
                auth: p,
                idempotency_key: envelope.idempotency_key.as_deref(),
                waits: false,
                crm,
            };
            let mut output = self
                .route(&mut tx, call, envelope.input, question.as_ref(), crm)
                .await?;
            if !crm {
                sync::legacy(&mut tx, p.workspace, op, &mut output).await?;
            }
            tx.commit().await.map_err(access::db)?;
            if op == "prime" {
                requests::feedback::claim(self, p, &mut output).await;
            }
            return Ok(output);
        }
        let key = envelope.idempotency_key.ok_or(ErrorCode::InvalidInput)?;
        well_formed(&key)?;
        let (mut tx, current) = self.write(p).await?;
        let restored = restores.is_some_and(|value| value.get() != current);
        let mut done = self
            .execute(&mut tx, p, envelope.input, key, restored, crm)
            .await?;
        if !crm {
            sync::legacy(&mut tx, p.workspace, op, &mut done.output).await?;
        }
        let hint = finish(&mut tx, p, &done).await?;
        // Neither the receipt nor the shared event may contain the private citation.
        if done.op == "fact.record"
            && let Output::Public(value) = &mut done.output
        {
            let mut fact = access::unjson(value.take())?;
            zack_memory::saved::citations(&mut tx, p, std::slice::from_mut(&mut fact)).await?;
            *value = access::json(&fact)?;
        }
        tx.commit().await.map_err(access::db)?;
        if let Some(hint) = hint {
            self.publish_hint(hint);
        }
        Ok(done.output)
    }

    /// One write inside a transaction of the caller, who holds the workspace lock, commits and then
    /// publishes the hint. For what has to be stored together with an operation or not at all.
    pub async fn within(
        &self,
        tx: &mut Tx<'_>,
        p: Principal,
        envelope: Envelope,
    ) -> Result<(Output, Option<Hint>), ErrorCode> {
        if permitted(p, &envelope.input)? == Kind::Read {
            return Err(ErrorCode::InvalidInput);
        }
        let key = envelope.idempotency_key.ok_or(ErrorCode::InvalidInput)?;
        well_formed(&key)?;
        let done = self
            .execute(tx, p, envelope.input, key, false, true)
            .await?;
        let hint = finish(tx, p, &done).await?;
        Ok((done.output, hint))
    }

    /// A transaction that holds the workspace lock to its end.
    pub(crate) async fn write(&self, p: Principal) -> Result<(Tx<'static>, i64), ErrorCode> {
        let mut tx = self.pool.begin().await.map_err(access::db)?;
        access::scope_tx(&mut tx, p.workspace, Some(p.actor)).await?;
        let restores = sqlx::query_scalar(HOLD)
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
        crm: bool,
    ) -> Result<Done, ErrorCode> {
        access::because(None);
        let op = input.name();
        let mut call = Call {
            core: self,
            auth: p,
            idempotency_key: Some(&key),
            waits: false,
            crm,
        };
        // Before the answer of an earlier try too, which holds what is off now.
        parts::check_input(tx, p.workspace, &input).await?;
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
        let looks = match &input {
            Input::TimeSave(v) => v.import.as_ref().is_some_and(|i| i.dry_run),
            Input::CrmImport(v) => crm::import::quiet(v),
            _ => false,
        };
        let start = sync::progress(tx, p.workspace).await?;
        let seen = sync::before(tx, p, &input).await?;
        // On the heap: it is as large as the largest operation, and this one is part of others.
        let output = match Box::pin(self.route(tx, call, input, None, true)).await {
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
        // A repeated heartbeat changes no shared state, so it wakes nobody. Neither does a preview.
        let quiet =
            (looks || op == "session.beat") && sync::progress(tx, p.workspace).await? == start;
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
        question: Option<&zack_memory::meaning::Question>,
        crm: bool,
    ) -> Result<Output, ErrorCode> {
        let auth = call.auth;
        let root = || self.root.as_ref().ok_or(ErrorCode::Unavailable);
        let value = match input {
            Input::Prime(v) => {
                let words = v.lines == Some(true);
                let brief = serde_json::to_value(sync::prime(tx, call, *v).await?);
                brief.map(|mut brief| {
                    // Programs of version 0.1 need every list, and they do not ask for words.
                    if let Some(brief) = brief.as_object_mut().filter(|_| words) {
                        brief.retain(|_, v| v.as_array().is_none_or(|list| !list.is_empty()));
                    }
                    brief
                })
            }
            Input::Ops(v) => {
                let off = parts::off(tx, auth.workspace).await?;
                serde_json::to_value(sync::ops(auth, &v, zack_proto::WebAccess::None, &off)?)
            }
            Input::Search(v) => serde_json::to_value(
                zack_memory::search::search_for(tx, auth, *v, question, crm).await?,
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
                serde_json::to_value(contacts::contact_list(tx, call, *v, crm).await?)
            }
            Input::ContactSave(v) => {
                serde_json::to_value(contacts::contact_save(tx, call, *v).await?)
            }
            Input::NoteSave(v) => serde_json::to_value(contacts::note_save(tx, call, *v).await?),
            Input::NoteList(v) => serde_json::to_value(crm::notes::note_list(tx, call, *v).await?),
            Input::CompanyList(v) => {
                serde_json::to_value(crm::companies::company_list(tx, call, *v).await?)
            }
            Input::CompanySave(v) => {
                serde_json::to_value(crm::companies::company_save(tx, call, *v).await?)
            }
            Input::DealList(v) => serde_json::to_value(crm::deals::deal_list(tx, call, *v).await?),
            Input::DealSave(v) => serde_json::to_value(crm::deals::deal_save(tx, call, *v).await?),
            Input::CrmSetup(v) => serde_json::to_value(crm::setup::crm_setup(tx, call, *v).await?),
            Input::CrmSave(v) => serde_json::to_value(crm::setup::crm_save(tx, call, *v).await?),
            Input::CrmMerge(v) => {
                serde_json::to_value(Box::pin(crm::merge::crm_merge(tx, call, *v)).await?)
            }
            Input::CrmImport(v) => {
                serde_json::to_value(Box::pin(crm::import::crm_import(tx, call, *v)).await?)
            }
            Input::SavedAdd(v) => serde_json::to_value(saved::add(tx, auth, *v).await?),
            Input::SavedList(v) => serde_json::to_value(saved::list(tx, auth, *v).await?),
            Input::SavedGet(v) => serde_json::to_value(saved::get(tx, auth, *v).await?),
            Input::SavedMark(v) => serde_json::to_value(saved::mark(tx, auth, *v).await?),
            Input::SavedRedact(v) => serde_json::to_value(saved::redact(tx, auth, *v).await?),
            Input::SavedDelete(v) => serde_json::to_value(saved::delete(tx, auth, *v).await?),
            Input::TimeList(v) => serde_json::to_value(time::time_list(tx, call, *v).await?),
            Input::TimeSave(v) => serde_json::to_value(time::time_save(tx, call, *v).await?),
            Input::IssueList(v) => serde_json::to_value(issues::issue_list(tx, call, *v).await?),
            Input::TalkRead(v) => serde_json::to_value(runner::talk::read(tx, call, *v).await?),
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
            Input::FeedbackSend(v) => {
                serde_json::to_value(requests::feedback::send(tx, call, *v).await?)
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
            Input::RequestDeliver(v) => {
                serde_json::to_value(requests::request_deliver(tx, call, *v).await?)
            }
            Input::RequestStop(v) => {
                serde_json::to_value(requests::request_stop(tx, call, *v).await?)
            }
            Input::RequestWait(v) => {
                serde_json::to_value(requests::request_wait(tx, call, *v).await?)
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
                let mut frame = sync::Frame::default();
                let batch = requests::grant_keys(tx, root()?, auth, &mut frame, *v).await?;
                sync::batch_changed(tx, auth.workspace, &mut frame, "key.grant", &batch).await?;
                frame.stage(tx, auth).await?;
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
            Input::ToolFind(v) => serde_json::to_value(services::tool_find(tx, call, *v).await?),
            // They leave the house, so the server makes them and nothing of them is written here.
            Input::ToolCall(_) | Input::FileFind(_) | Input::FileRead(_) => {
                return Err(ErrorCode::Unavailable);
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

/// Give everything the transaction staged one sequence number, and the write its receipt.
async fn finish(tx: &mut Tx<'_>, p: Principal, done: &Done) -> Result<Option<Hint>, ErrorCode> {
    let Some((digest, event)) = done.receipt else {
        return Ok(None);
    };
    let (seq, hint) = if event.is_some() {
        let (seq, hint) = sync::publish(tx, p, &done.key).await?;
        (seq, Some(hint))
    } else {
        (sync::head(tx, p.workspace).await?, None)
    };
    let receipt = sync::Receipt {
        op: done.op,
        key: &done.key,
        digest,
        event,
        output: &done.output,
    };
    sync::receipt(tx, p, seq, receipt).await?;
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
