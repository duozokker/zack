//! What owners and admins decide about services, from their browser: connect, give, end, switch.
use super::{Known, Server, SignsIn, account, servers};
use crate::{
    App,
    auth::Caller,
    db,
    google::{self, Purpose, SignedIn},
    oauth,
};
use sqlx::Row;
use std::collections::HashMap;
use zack_core::{
    Principal, Tx,
    rights::{self, Give, Given},
};
use zack_proto::{ErrorCode, Id, Level, PassKind, PassObject, PassTo, Time};

/// `Forbidden` for everybody but an owner or admin.
pub(crate) async fn administers(tx: &mut Tx<'_>, p: Principal) -> Result<(), ErrorCode> {
    let may: Option<bool> = sqlx::query_scalar(
        "SELECT role IN ('owner','admin') FROM actors WHERE workspace_id=$1 AND id=$2
           AND kind='human' AND enabled AND archived_at IS NULL",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    (may == Some(true))
        .then_some(())
        .ok_or(ErrorCode::Forbidden)
}
/// The workspace, held still while an owner or admin changes a service.
pub(crate) struct Change {
    tx: Tx<'static>,
    workspace: Id,
    me: Id,
    connection: Id,
}
impl Change {
    pub async fn begin(app: &App, caller: &Caller) -> Result<Self, ErrorCode> {
        let p = caller.principal;
        let mut tx = app.scoped(p.workspace, p.actor).await?;
        oauth::lock_workspace(&mut tx, p.workspace).await?;
        // Read again under the lock. They may have lost the role a moment ago.
        administers(&mut tx, p).await?;
        Ok(Self {
            tx,
            workspace: p.workspace,
            me: p.actor,
            connection: p.connection,
        })
    }
    async fn done(mut self, app: &App, op: &str, server: Id) -> Result<(), ErrorCode> {
        let (by, subject) = (Some(self.connection), [("service", server)]);
        let hint = oauth::record(&mut self.tx, self.workspace, self.me, by, op, &subject).await?;
        self.tx.commit().await.map_err(db)?;
        app.core.publish_hint(hint);
        Ok(())
    }
    /// The service is there from now on. Its tools are read next, and until then nobody sees it.
    pub async fn connect(
        mut self,
        app: &App,
        caller: &Caller,
        known: &Known,
        allowed: Option<&account::Allowed>,
    ) -> Result<Server, ErrorCode> {
        let id: Id = sqlx::query_scalar(
            "INSERT INTO hub_servers(workspace_id,slug,name,url,account,connected_by,own)
             VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(workspace_id,slug) DO UPDATE SET name=EXCLUDED.name,
               url=EXCLUDED.url,account=EXCLUDED.account,own=EXCLUDED.own,connected_by=EXCLUDED.connected_by,
               connected_at=clock_timestamp()
             WHERE NOT hub_servers.own OR hub_servers.listed_at IS NULL OR hub_servers.url=EXCLUDED.url RETURNING id",
        )
        .bind(self.workspace)
        .bind(&*known.slug)
        .bind(&*known.name)
        .bind(&*known.url)
        .bind(known.signs_in.word())
        .bind(self.me)
        .bind(known.own)
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(db)?
        // Somebody else connected another address under this name a moment ago.
        .ok_or(ErrorCode::InvalidTransition)?;
        if let Some(allowed) = allowed {
            account::keep(&mut self.tx, app, caller, id, allowed).await?;
        }
        let all = servers(&mut self.tx, self.workspace).await?;
        self.done(app, "service.connect", id).await?;
        all.into_iter()
            .find(|server| server.id == id)
            .ok_or(ErrorCode::Unavailable)
    }
    /// Whether an own service can get this short name. Whatever was left there from an earlier address ends
    /// first, so no sign-in and no access ever moves to another one.
    pub async fn free(mut self, app: &App, slug: &str) -> Result<bool, ErrorCode> {
        let all = servers(&mut self.tx, self.workspace).await?;
        let Some(old) = all.into_iter().find(|server| server.slug == slug) else {
            return Ok(super::known(slug).is_none());
        };
        if !old.own || old.listed_at.is_some() {
            return Ok(false);
        }
        self.disconnect(app, old.id).await?;
        Ok(true)
    }
    /// The page as it is while nobody else changes anything.
    pub async fn shown(&mut self, slug: &str) -> Result<Option<Shown>, ErrorCode> {
        shown(&mut self.tx, self.workspace, self.me, slug).await
    }
    /// `decision` is what the person read before they pressed.
    pub async fn give(
        mut self,
        app: &App,
        server: Id,
        to: PassTo,
        level: Level,
        until: Option<Time>,
        decision: &str,
    ) -> Result<(), ErrorCode> {
        let give = Give {
            object: object(server),
            scope: None,
            to,
            level,
            until,
            issue: None,
            parent: None,
            decision,
        };
        rights::give_pass(&mut self.tx, self.workspace, self.me, give).await?;
        self.done(app, "service.give", server).await
    }
    pub async fn switch(
        mut self,
        app: &App,
        server: Id,
        tool: &str,
        on: bool,
    ) -> Result<(), ErrorCode> {
        let changed = sqlx::query(
            "UPDATE hub_tools SET state=$4 WHERE workspace_id=$1 AND server_id=$2 AND name=$3 AND NOT gone",
        )
        .bind(self.workspace)
        .bind(server)
        .bind(tool)
        .bind(if on { "on" } else { "off" })
        .execute(&mut *self.tx)
        .await
        .map_err(db)?;
        if changed.rows_affected() == 0 {
            return Err(ErrorCode::NotFound);
        }
        self.done(app, "service.switch", server).await
    }
    /// Nobody can use it any more, and the sign-in is deleted here. What a person decided about each
    /// tool stays for the next time.
    pub async fn disconnect(mut self, app: &App, server: Id) -> Result<(), ErrorCode> {
        account::forget(&mut self.tx, self.workspace, server).await?;
        let all = servers(&mut self.tx, self.workspace).await?;
        let signs_in = all.iter().find(|one| one.id == server);
        if let Some(SignsIn::Each(purpose)) = signs_in.map(|one| one.signs_in) {
            google::forget(&mut self.tx, self.workspace, purpose, None).await?;
        }
        rights::end_passes(&mut self.tx, self.workspace, object(server)).await?;
        sqlx::query("UPDATE hub_servers SET listed_at=NULL WHERE workspace_id=$1 AND id=$2")
            .bind(self.workspace)
            .bind(server)
            .execute(&mut *self.tx)
            .await
            .map_err(db)?;
        self.done(app, "service.disconnect", server).await
    }
}
pub(crate) fn object(server: Id) -> PassObject {
    PassObject {
        kind: PassKind::Service,
        id: server,
    }
}

/// A tool as the page shows it.
pub(crate) struct Listed {
    pub name: String,
    pub about: String,
    pub read_only: bool,
    pub destructive: bool,
    pub state: String,
}
/// Somebody who can get a pass.
pub(crate) struct Somebody {
    pub id: Id,
    pub name: String,
    pub human: bool,
    /// The person an agent works for.
    pub of: Option<String>,
    /// An agent of whoever looks.
    pub mine: bool,
}
/// Everything that the page of one service shows.
pub(crate) struct Shown {
    pub server: Server,
    /// Nobody signed in, or the service ended it.
    pub signed_out: bool,
    pub tools: Vec<Listed>,
    pub given: Vec<Given>,
    /// The numbers of the issues that access ends with.
    pub issues: HashMap<Id, String>,
    pub team: Vec<Somebody>,
    /// How far whoever looks may go, they or an agent of theirs.
    pub level: Option<Level>,
}
/// How far somebody is at Google.
pub(crate) struct Mine {
    pub client: Option<String>,
    pub signed_in: Option<SignedIn>,
}
pub(crate) async fn mine(app: &App, caller: &Caller, purpose: Purpose) -> Result<Mine, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    Ok(Mine {
        client: google::client(&mut tx, p.workspace).await?,
        signed_in: google::signed_in(&mut tx, p.workspace, p.actor, purpose).await?,
    })
}
/// Everybody here, `first` first.
pub(crate) async fn team(
    tx: &mut Tx<'_>,
    workspace: Id,
    first: Id,
) -> Result<Vec<Somebody>, ErrorCode> {
    let rows = sqlx::query(
        "SELECT a.id,a.name,a.kind='human' AS human,o.name AS of,
           a.owner_id IS NOT DISTINCT FROM $2 AS mine FROM actors a
         LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
         WHERE a.workspace_id=$1 AND a.enabled AND a.archived_at IS NULL
           AND (o.id IS NULL OR (o.enabled AND o.archived_at IS NULL))
         ORDER BY a.id<>$2,a.owner_id IS DISTINCT FROM $2,a.kind<>'human',lower(a.name),a.id LIMIT 200",
    )
    .bind(workspace)
    .bind(first)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let somebody = |row: &sqlx::postgres::PgRow| Somebody {
        id: row.get("id"),
        name: row.get("name"),
        human: row.get("human"),
        of: row.get("of"),
        mine: row.get("mine"),
    };
    Ok(rows.iter().map(somebody).collect())
}
pub(crate) async fn show(
    app: &App,
    caller: &Caller,
    slug: &str,
) -> Result<Option<Shown>, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    shown(&mut tx, p.workspace, p.actor, slug).await
}
/// How far a person may go with a service, or one of their agents.
struct Reach {
    pub server: Id,
    pub level: Level,
}
async fn reach(tx: &mut Tx<'_>, workspace: Id, person: Id) -> Result<Vec<Reach>, ErrorCode> {
    let agents: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM actors WHERE workspace_id=$1 AND owner_id=$2 AND kind='agent' AND enabled
           AND archived_at IS NULL",
    )
    .bind(workspace)
    .bind(person)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut all = vec![];
    for actor in std::iter::once(person).chain(agents) {
        let open = rights::passes(tx, workspace, actor, PassKind::Service).await?;
        all.extend(open.into_iter().map(|pass| Reach {
            server: pass.object,
            level: pass.level,
        }));
    }
    Ok(all)
}
async fn shown(
    tx: &mut Tx<'_>,
    workspace: Id,
    person: Id,
    slug: &str,
) -> Result<Option<Shown>, ErrorCode> {
    let all = servers(tx, workspace).await?;
    let Some(server) = all.into_iter().find(|server| server.slug == slug) else {
        return Ok(None);
    };
    let signed_out = matches!(server.signs_in, SignsIn::Shared(_) | SignsIn::Key)
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM hub_accounts WHERE workspace_id=$1 AND server_id=$2 AND NOT refused)",
        )
        .bind(workspace)
        .bind(server.id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    let tools = sqlx::query(
        "SELECT name,about,read_only,destructive,state FROM hub_tools
         WHERE workspace_id=$1 AND server_id=$2 AND NOT gone ORDER BY name",
    )
    .bind(workspace)
    .bind(server.id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let team = team(tx, workspace, person).await?;
    let given = rights::given(tx, workspace, PassKind::Service, &[server.id]).await?;
    let ends: Vec<Id> = given.iter().filter_map(|pass| pass.issue).collect();
    let issues: Vec<(Id, String)> =
        sqlx::query_as("SELECT id,CASE WHEN scope='workspace' THEN zack_issue_key(issues) ELSE 'Z-'||number END FROM issues WHERE workspace_id=$1 AND id=ANY($2)")
            .bind(workspace)
            .bind(ends)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
    let reach = reach(tx, workspace, person).await?;
    let here = reach.iter().filter(|one| one.server == server.id);
    let level = here.map(|one| one.level).max();
    Ok(Some(Shown {
        server,
        signed_out,
        tools: tools
            .iter()
            .map(|row| Listed {
                name: row.get("name"),
                about: row.get("about"),
                read_only: row.get("read_only"),
                destructive: row.get("destructive"),
                state: row.get("state"),
            })
            .collect(),
        given,
        issues: issues.into_iter().collect(),
        level,
        team,
    }))
}
