//! Who belongs to this server: its first owner, links for colleagues, roles and removal.
//!
//! None of this is an operation, so no agent, command or token reaches it. The only callers are the
//! forms in `html::people`, which take the browser session of a person. Every change locks the
//! workspace first and then reads again whether the caller is an owner.
//!
//! One rule keeps private things private: whoever is removed never comes back. What was theirs stays
//! under their old id, which nobody can sign in as, and a new link always makes a new person.
use crate::{
    App,
    auth::{self, Caller},
    db,
    keys::{b64, random, sha256},
    mail::{self, Mail},
    oauth, set_scope,
};
use axum::http::{HeaderValue, request::Parts};
use sqlx::{PgPool, Row, postgres::PgRow};
use std::time::Duration;
use zack_core::Tx;
use zack_proto::{ErrorCode, Id};

/// Any number, as long as every start of a server takes the same one.
const HOME_LOCK: i64 = 0x7A61_636B_0040;
/// Whether anybody was ever in the workspace $1. The owner who has not opened the first link yet has
/// the id of the workspace.
const LIVED_IN: &str =
    "EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND (id<>$1 OR verified_email IS NOT NULL))";
/// A person `a` who is not removed.
const ACTIVE: &str = "a.kind='human' AND a.enabled AND a.archived_at IS NULL
    AND NOT EXISTS(SELECT FROM removed_logins r WHERE r.workspace_id=a.workspace_id
      AND lower(r.email)=lower(a.verified_email))";

/// Why a change of the people did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum No {
    /// The link or the person is not there, or no longer.
    Gone,
    /// The address belongs to somebody here already.
    Taken,
    LastOwner,
    Code(ErrorCode),
}
impl From<ErrorCode> for No {
    fn from(code: ErrorCode) -> Self {
        Self::Code(code)
    }
}
impl From<sqlx::Error> for No {
    fn from(error: sqlx::Error) -> Self {
        Self::Code(db(error))
    }
}

// The server itself

/// The workspace of a server that names none: the one with people, else the first, made now if there
/// is none.
pub async fn home(pool: &PgPool) -> Result<Id, String> {
    let fault = |error| format!("the workspace is unknown: {}", db(error));
    let mut tx = pool.begin().await.map_err(fault)?;
    // Two processes that start together make one workspace. The policy `listing` shows every id.
    sqlx::query("SELECT pg_advisory_xact_lock($1),set_config('zack.listing','on',true)")
        .bind(HOME_LOCK)
        .execute(&mut *tx)
        .await
        .map_err(fault)?;
    let all: Vec<Id> = sqlx::query_scalar("SELECT id FROM workspaces ORDER BY created_at,id")
        .fetch_all(&mut *tx)
        .await
        .map_err(fault)?;
    let mut used = vec![];
    for id in &all {
        if lived_in(&mut tx, *id).await.map_err(|c| c.to_string())? {
            used.push(*id);
        }
    }
    if used.len() > 1 {
        return Err("several workspaces have people. Set ZACK_WORKSPACE_ID".into());
    }
    if let Some(id) = used.first().or(all.first()) {
        return Ok(*id);
    }
    let id = Id::new_v4();
    set_scope(&mut tx, id, Id::nil())
        .await
        .map_err(|c| c.to_string())?;
    sqlx::query("INSERT INTO workspaces(id,slug) VALUES($1,'team-'||left($1::uuid::text,8))")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(fault)?;
    tx.commit().await.map_err(fault)?;
    Ok(id)
}
async fn lived_in(tx: &mut Tx<'_>, workspace: Id) -> Result<bool, ErrorCode> {
    set_scope(tx, workspace, Id::nil()).await?;
    sqlx::query_scalar(&format!("SELECT {LIVED_IN}"))
        .bind(workspace)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}
/// Whether this server still waits for its first owner. In development the first person to sign in
/// becomes that.
pub(crate) async fn waiting(app: &App) -> Result<bool, ErrorCode> {
    let Some(home) = app.home().await?.filter(|_| !app.core.dev_mode) else {
        return Ok(false);
    };
    let mut tx = app.core.pool.begin().await.map_err(db)?;
    Ok(!lived_in(&mut tx, home).await?)
}
/// The link that makes the first owner, while nobody is here. It works once and for an hour, and a
/// new one ends the one before.
pub async fn start_link(
    pool: &PgPool,
    origin: &str,
    workspace: Id,
) -> Result<Option<String>, ErrorCode> {
    let mut tx = pool.begin().await.map_err(db)?;
    set_scope(&mut tx, workspace, Id::nil()).await?;
    oauth::lock_workspace(&mut tx, workspace).await?;
    let owner: Option<Id> = sqlx::query_scalar(&format!(
        "INSERT INTO actors(workspace_id,id,name,handle,kind,role)
         SELECT id,id,'Owner','owner','human','owner' FROM workspaces WHERE id=$1 AND NOT {LIVED_IN}
         ON CONFLICT (workspace_id,id) DO UPDATE SET updated_at=clock_timestamp() RETURNING id"
    ))
    .bind(workspace)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(owner) = owner else {
        return Ok(None);
    };
    let token = new_link(&mut tx, workspace, owner, None, None).await?;
    tx.commit().await.map_err(db)?;
    Ok(token.map(|token| format!("{origin}/start/{token}")))
}
/// A link that signs in somebody who is here already, for when no code can reach them. Only the
/// program on the machine of the server calls this, with the login of its database. `None` when
/// nobody here has the address.
pub async fn sign_in_link(
    pool: &PgPool,
    origin: &str,
    workspace: Id,
    email: &str,
) -> Result<Option<String>, ErrorCode> {
    let mut tx = pool.begin().await.map_err(db)?;
    set_scope(&mut tx, workspace, Id::nil()).await?;
    oauth::lock_workspace(&mut tx, workspace).await?;
    let who: Option<Id> = sqlx::query_scalar(&format!(
        "SELECT a.id FROM actors a WHERE a.workspace_id=$1 AND lower(a.verified_email)=lower($2) AND {ACTIVE}"
    ))
    .bind(workspace)
    .bind(email.trim())
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(who) = who else {
        return Ok(None);
    };
    let token = new_link(&mut tx, workspace, who, None, None).await?;
    oauth::record(
        &mut tx,
        workspace,
        who,
        None,
        "person.sign_in_link",
        &[("actor", who)],
    )
    .await?;
    tx.commit().await.map_err(db)?;
    Ok(token.map(|token| format!("{origin}/join/{token}")))
}

// Links

/// Stores a link for somebody and ends the one before. Without a maker it comes from the machine of
/// the server and lasts an hour. Nobody else gets a link for a person who has joined, or an owner
/// could sign in as them.
async fn new_link(
    tx: &mut Tx<'_>,
    workspace: Id,
    actor: Id,
    by: Option<Id>,
    email: Option<&str>,
) -> Result<Option<String>, ErrorCode> {
    end_links(tx, workspace, "actor_id", actor).await?;
    let token = b64(&random::<32>());
    let made = sqlx::query(
        "INSERT INTO invites(workspace_id,actor_id,created_by,email,lookup_digest,expires_at)
         SELECT $1,id,$3,lower($4),$5,clock_timestamp()
           +CASE WHEN $3::uuid IS NULL THEN interval '1 hour' ELSE interval '7 days' END
         FROM actors WHERE workspace_id=$1 AND id=$2 AND kind='human' AND enabled AND archived_at IS NULL
           AND ($3::uuid IS NULL OR verified_email IS NULL)",
    )
    .bind(workspace)
    .bind(actor)
    .bind(by)
    .bind(email)
    .bind(sha256(token.as_bytes()).as_slice())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok((made.rows_affected() == 1).then_some(token))
}
/// Ends the open links to somebody (`actor_id`), or from somebody (`created_by`).
async fn end_links(tx: &mut Tx<'_>, workspace: Id, side: &str, actor: Id) -> Result<(), ErrorCode> {
    sqlx::query(&format!(
        "UPDATE invites SET revoked_at=clock_timestamp()
         WHERE workspace_id=$1 AND {side}=$2 AND accepted_at IS NULL AND revoked_at IS NULL"
    ))
    .bind(workspace)
    .bind(actor)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

pub(crate) struct Link {
    id: Id,
    actor_id: Id,
    /// This browser used it a moment ago, so this is the second press of the same button.
    used: bool,
    /// It comes from the machine of the server.
    server: bool,
    /// They were here before and only sign in.
    pub joined: bool,
    pub name: String,
    /// Who made it.
    pub maker: Option<String>,
    /// The address its maker named.
    pub email: Option<String>,
}
impl Link {
    /// It makes the first owner.
    pub(crate) fn first(&self) -> bool {
        self.server && !self.joined
    }
}
/// What this link opens. Unknown, used, expired and ended ones are the same answer. Reading uses
/// nothing up, because mail scanners read.
pub(crate) async fn find(app: &App, token: &str) -> Result<Option<Link>, ErrorCode> {
    let home = app.home().await?.unwrap_or_default();
    look(&mut app.scoped(home, Id::nil()).await?, token, &[]).await
}
async fn look(tx: &mut Tx<'_>, token: &str, browser: &[u8]) -> Result<Option<Link>, ErrorCode> {
    let row = sqlx::query(
        "SELECT i.id,i.actor_id,i.accepted_at IS NOT NULL AS used,i.created_by IS NULL AS server,
           a.verified_email IS NOT NULL AS joined,a.name,m.name AS maker,i.email
         FROM invites i JOIN actors a ON a.workspace_id=i.workspace_id AND a.id=i.actor_id
         LEFT JOIN actors m ON m.workspace_id=i.workspace_id AND m.id=i.created_by
         WHERE i.workspace_id=zack_current_workspace() AND i.lookup_digest=$1
           AND a.enabled AND a.archived_at IS NULL AND i.revoked_at IS NULL
           AND (i.accepted_at IS NULL AND i.expires_at>clock_timestamp()
             OR i.accepted_at>clock_timestamp()-interval '60 seconds' AND i.browser_digest=$2)",
    )
    .bind(sha256(token.as_bytes()).as_slice())
    .bind(browser)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(row.map(|row| Link {
        id: row.get("id"),
        actor_id: row.get("actor_id"),
        used: row.get("used"),
        server: row.get("server"),
        joined: row.get("joined"),
        name: row.get("name"),
        maker: row.get("maker"),
        email: row.get("email"),
    }))
}
/// Whether an address belongs to somebody else who is here, or an open link promised it to them.
async fn taken(tx: &mut Tx<'_>, email: &str, but: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT FROM actors a WHERE a.workspace_id=zack_current_workspace() AND a.id<>$2 AND {ACTIVE}
           AND (lower(a.verified_email)=$1 OR EXISTS(SELECT FROM invites i WHERE i.workspace_id=a.workspace_id
             AND i.actor_id=a.id AND i.email=$1 AND i.accepted_at IS NULL AND i.revoked_at IS NULL)))"
    ))
    .bind(email)
    .bind(but)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// Uses the link up and signs this browser in. `name` and `email` count where the link has none.
pub(crate) async fn join(
    app: &App,
    parts: &Parts,
    token: &str,
    name: Option<&str>,
    email: &str,
    pre: &str,
) -> Result<HeaderValue, No> {
    let workspace = app.home().await?.unwrap_or_default();
    let browser = app.keys.mac("join", &[pre.as_bytes()]);
    let mut tx = app.scoped(workspace, Id::nil()).await?;
    oauth::lock_workspace(&mut tx, workspace).await?;
    // Read again now that nobody else can use it.
    let link = look(&mut tx, token, &browser).await?.ok_or(No::Gone)?;
    let actor = link.actor_id;
    let mut ended = vec![];
    if !link.joined {
        let email = link.email.as_deref().unwrap_or(email);
        if taken(&mut tx, email, actor).await? {
            return Err(No::Taken);
        }
        // Somebody removed had it. They end for good before the address counts again.
        let before: Vec<Id> = sqlx::query_scalar(
            "SELECT id FROM actors WHERE workspace_id=$1 AND lower(verified_email)=$2",
        )
        .bind(workspace)
        .bind(email)
        .fetch_all(&mut *tx)
        .await?;
        for id in before {
            ended.extend(retire(&mut tx, workspace, id).await?);
        }
        sqlx::query("DELETE FROM removed_logins WHERE workspace_id=$1 AND lower(email)=$2")
            .bind(workspace)
            .bind(email)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE actors SET verified_email=$3,name=coalesce($4,name),handle=coalesce($5,handle),
               rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
        )
        .bind(workspace)
        .bind(actor)
        .bind(email)
        .bind(name)
        .bind(name.map(auth::handle))
        .execute(&mut *tx)
        .await?;
    }
    let mut hint = None;
    if !link.used {
        sqlx::query(
            "UPDATE invites SET accepted_at=clock_timestamp(),browser_digest=$3 WHERE workspace_id=$1 AND id=$2",
        )
        .bind(workspace)
        .bind(link.id)
        .bind(browser.as_slice())
        .execute(&mut *tx)
        .await?;
        let subject = [("actor", actor)];
        hint = Some(oauth::record(&mut tx, workspace, actor, None, "person.join", &subject).await?);
    }
    let cookie = auth::open_browser_session(app, parts, &mut tx, workspace, actor).await?;
    tx.commit().await?;
    ended.into_iter().for_each(|id| app.forget(id));
    if let Some(hint) = hint {
        app.core.publish_hint(hint);
    }
    tracing::info!(target: "security", %workspace, %actor, "joined");
    Ok(cookie)
}

// What an owner does

pub(crate) struct Person {
    pub id: Id,
    pub name: String,
    pub role: String,
    pub email: Option<String>,
    pub joined: bool,
    /// Their link still works.
    pub invited: bool,
    pub agents: i64,
    /// Key collections that nobody else may open.
    pub closes: i64,
}
/// Everybody who is here or invited, held still while something changes.
pub(crate) struct Team {
    tx: Tx<'static>,
    workspace: Id,
    me: Id,
    connection: Id,
    pub all: Vec<Person>,
}
impl Team {
    pub(crate) async fn open(app: &App, caller: &Caller) -> Result<Self, No> {
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        oauth::lock_workspace(&mut tx, p.workspace).await?;
        let rows = sqlx::query(&format!(
            "SELECT a.id,a.name,a.role,lower(coalesce(a.verified_email,i.email)) AS email,
               a.verified_email IS NOT NULL AS joined,coalesce(i.open,false) AS invited,
               (SELECT count(*) FROM actors g WHERE g.workspace_id=$1 AND g.owner_id=a.id AND g.enabled
                 AND g.archived_at IS NULL) AS agents,
               (SELECT count(*) FROM key_collections c JOIN actors o ON o.workspace_id=$1 AND o.id=c.owner_id
                 WHERE c.workspace_id=$1 AND c.archived_at IS NULL AND a.id IN (o.id,o.owner_id)
                 AND NOT EXISTS(SELECT FROM actors h WHERE h.workspace_id=$1 AND h.id=ANY(c.approvers||c.writers)
                   AND h.id<>a.id AND h.kind='human' AND h.enabled AND h.archived_at IS NULL)) AS closes
             FROM actors a LEFT JOIN LATERAL (SELECT email,revoked_at IS NULL AND expires_at>clock_timestamp() AS open
               FROM invites WHERE workspace_id=$1 AND actor_id=a.id ORDER BY created_at DESC LIMIT 1) i ON true
             WHERE a.workspace_id=$1 AND {ACTIVE} ORDER BY a.created_at,a.id"
        ))
        .bind(p.workspace)
        .fetch_all(&mut *tx)
        .await?;
        let person = |row: &PgRow| Person {
            id: row.get("id"),
            name: row.get("name"),
            role: row.get("role"),
            email: row.get("email"),
            joined: row.get("joined"),
            invited: row.get("invited"),
            agents: row.get("agents"),
            closes: row.get("closes"),
        };
        Ok(Self {
            tx,
            workspace: p.workspace,
            me: p.actor,
            connection: p.connection,
            all: rows.iter().map(person).collect(),
        })
    }
    pub(crate) fn owner(&self) -> bool {
        self.all
            .iter()
            .any(|p| p.id == self.me && p.role == "owner")
    }
    /// Somebody an owner looks at, and whether they are the last owner who joined.
    pub(crate) fn one(&self, id: Id) -> Result<(&Person, bool), No> {
        if !self.owner() {
            return Err(ErrorCode::Forbidden.into());
        }
        let who = self.all.iter().find(|p| p.id == id).ok_or(No::Gone)?;
        let owners = |p: &&Person| p.role == "owner" && p.joined;
        let last = owners(&who) && self.all.iter().filter(owners).count() == 1;
        Ok((who, last))
    }
    async fn done(mut self, app: &App, op: &str, id: Id) -> Result<(), No> {
        let (by, subject) = (Some(self.connection), [("actor", id)]);
        let hint = oauth::record(&mut self.tx, self.workspace, self.me, by, op, &subject).await?;
        self.tx.commit().await?;
        app.core.publish_hint(hint);
        Ok(())
    }
    /// A link for somebody who has not joined, mailed where the server and the address allow it.
    async fn link(mut self, app: &App, id: Id, email: Option<&str>) -> Result<String, No> {
        let mine = self.all.iter().find(|p| p.id == self.me);
        let me = mine.map(|p| p.name.clone()).unwrap_or_default();
        if let Some(email) = email {
            app.limiter
                .hit(format!("email/{email}"), 5, Duration::from_secs(600))?;
        }
        let token = new_link(&mut self.tx, self.workspace, id, Some(self.me), email).await?;
        let link = format!("{}/join/{}", app.core.public_origin, token.ok_or(No::Gone)?);
        self.done(app, "person.invite", id).await?;
        if let Some(email) = email {
            let invitation = Mail {
                subject: &format!("{me} invited you to Zack"),
                title: &format!("{me} invited you"),
                line: "This link is only for you. It works once, for 7 days.",
                button: "Join Zack",
                link: &link,
            };
            mail::send(app, Id::new_v4(), email, &invitation);
        }
        Ok(link)
    }
}

/// Makes the person, so work can wait for them, and one link. `form` is the number of the page that
/// was sent: the same page sent twice is one person.
pub(crate) async fn invite(
    app: &App,
    caller: &Caller,
    form: Id,
    name: &str,
    role: &str,
    email: Option<&str>,
) -> Result<String, No> {
    let mut team = Team::open(app, caller).await?;
    if !team.owner() {
        return Err(ErrorCode::Forbidden.into());
    }
    let typed = [name, role, email.unwrap_or_default()].map(str::as_bytes);
    let parts = [typed[0], typed[1], typed[2], form.as_bytes()];
    let mac = app.keys.mac("invite", &parts);
    let id = uuid::Builder::from_random_bytes(mac[..16].try_into().expect("a 32 byte tag"));
    let id = id.into_uuid();
    if let Some(email) = email
        && taken(&mut team.tx, email, id).await?
    {
        return Err(No::Taken);
    }
    sqlx::query(
        "INSERT INTO actors(workspace_id,id,name,handle,kind,role)
         SELECT $1,$2,$3,CASE WHEN EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND handle=$4)
           THEN $4||'-'||left($2::uuid::text,8) ELSE $4 END,'human',$5
         ON CONFLICT (workspace_id,id) DO NOTHING",
    )
    .bind(team.workspace)
    .bind(id)
    .bind(name)
    .bind(auth::handle(name))
    .bind(role)
    .execute(&mut *team.tx)
    .await?;
    team.link(app, id, email).await
}
/// A new link for somebody who has not joined. The one before stops working.
pub(crate) async fn relink(app: &App, caller: &Caller, id: Id) -> Result<String, No> {
    let team = Team::open(app, caller).await?;
    let email = team.one(id)?.0.email.clone();
    team.link(app, id, email.as_deref()).await
}
pub(crate) async fn set_role(app: &App, caller: &Caller, id: Id, role: &str) -> Result<(), No> {
    let mut team = Team::open(app, caller).await?;
    let (who, last) = team.one(id)?;
    if who.role == role {
        return Ok(());
    }
    if last {
        return Err(No::LastOwner);
    }
    sqlx::query(
        "UPDATE actors SET role=$3,rev=rev+1,updated_at=clock_timestamp() WHERE workspace_id=$1 AND id=$2",
    )
    .bind(team.workspace)
    .bind(id)
    .bind(role)
    .execute(&mut *team.tx)
    .await?;
    // Or a link made just before would be a way back up.
    end_links(&mut team.tx, team.workspace, "created_by", id).await?;
    team.done(app, &format!("person.role.{role}"), id).await
}
/// Ends everything this person and their agents hold. What they wrote stays, under their name.
pub(crate) async fn remove(app: &App, caller: &Caller, id: Id) -> Result<(), No> {
    let mut team = Team::open(app, caller).await?;
    if team.one(id)?.1 {
        return Err(No::LastOwner);
    }
    let workspace = team.workspace;
    let ended = retire(&mut team.tx, workspace, id).await?;
    team.done(app, "person.remove", id).await?;
    ended.into_iter().for_each(|id| app.forget(id));
    tracing::info!(target: "security", %workspace, actor = %id, by = %caller.principal.actor, "removed");
    // Ends what waited for them. The hourly sweep repeats it if this one fails.
    if let Err(error) = zack_core::sweep::sweep_workspace(&app.core, workspace).await {
        tracing::warn!(
            ?error,
            "requests of a removed person wait for the next sweep"
        );
    }
    Ok(())
}
/// Nothing ever switches these actors on again. The address is free for somebody new. Returns the
/// connections to forget once this is committed.
async fn retire(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<Vec<Id>, ErrorCode> {
    // Their agents too, and those that were switched off before.
    let all: Vec<Id> = sqlx::query_scalar(
        "UPDATE actors SET enabled=false,verified_email=NULL,slack_user_id=NULL,rev=rev+1,updated_at=clock_timestamp()
         WHERE workspace_id=$1 AND (id=$2 OR owner_id=$2) RETURNING id",
    )
    .bind(workspace)
    .bind(id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    // Links they handed out as well: one of these could be a way back in.
    end_links(tx, workspace, "actor_id", id).await?;
    end_links(tx, workspace, "created_by", id).await?;
    // Nobody is left to answer these, or to hear the answer. A takeover ends with its handoff.
    sqlx::query(
        "UPDATE requests SET deadline=clock_timestamp() WHERE workspace_id=$1 AND kind<>'takeover'
           AND state IN ('pending','open','pending_release','released')
           AND (requester_id=ANY($2) OR target_id=ANY($2) OR claimed_by=ANY($2))",
    )
    .bind(workspace)
    .bind(&all)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let open = sqlx::query(
        "SELECT c.id,f.id AS family FROM connections c LEFT JOIN token_families f
           ON f.workspace_id=c.workspace_id AND f.connection_id=c.id
         WHERE c.workspace_id=$1 AND c.actor_id=ANY($2) AND c.revoked_at IS NULL",
    )
    .bind(workspace)
    .bind(&all)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut ended = vec![];
    for row in open {
        let family: Option<Id> = row.get("family");
        ended.push(row.get("id"));
        oauth::end_connection(tx, workspace, family.unwrap_or_default(), row.get("id")).await?;
    }
    Ok(ended)
}
