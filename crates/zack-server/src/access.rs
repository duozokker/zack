//! Who may use what, until when, and the one press that ends it. The page Access and the app read
//! this. Nothing is opened here: that is a question for the page of each thing.
//!
//! A new kind of thing adds one function to [`all`] that names what the reader knows of it. The
//! passes for it come from [`ways`], and [`end`] ends them. Whatever ends in another way has a line
//! there too.
use crate::{
    App, AppRef, Problem,
    auth::Caller,
    db, help, hub, oauth,
    road::{self, Asker, signed},
};
use axum::{
    Router,
    extract::{Request, State},
    response::Response,
    routing,
};
use sqlx::Row;
use std::{collections::HashMap, sync::Arc, time::Duration};
use zack_core::{
    Deadline, Envelope, Tx,
    access::{Get, wire},
    rights,
    shelves::{self, Place},
};
use zack_proto::{
    ErrorCode, Id, Input, KeyRevokeInput, Level, PassKind, Rev,
    access::{Access, End, Receiver, Stands, Thing, Way, What},
    road::{Computer, Stop},
    screen::TurnState,
};

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/v1/access", routing::get(list))
        .route("/api/v1/access/end", routing::post(stop))
        .route("/api/v1/connections/end", routing::post(disconnect))
}
/// The app of a person, never an agent.
async fn person(app: &App, request: Request) -> Result<(Caller, axum::body::Bytes), Problem> {
    let (caller, body) = signed(app, request).await?;
    if !caller.human {
        return Err(ErrorCode::Forbidden.into());
    }
    Ok((caller, body))
}
async fn list(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (caller, _) = person(&app, request).await?;
    let access = all(&app, &caller).await?;
    let body = serde_json::to_vec(&access).map_err(|_| ErrorCode::Unavailable)?;
    Ok(crate::json(200, body))
}
async fn stop(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (caller, body) = person(&app, request).await?;
    if !caller.writes() {
        return Err(ErrorCode::Forbidden.into());
    }
    let what: End = serde_json::from_slice(&body).map_err(|_| ErrorCode::InvalidInput)?;
    end(&app, &caller, what, false).await?;
    Ok(crate::json(200, b"{}".to_vec()))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Connection {
    id: Id,
}
/// Ends an agent as its person does in the browser: its sign-in, its keys and what it has open.
/// Whoever runs the workspace may do that to every agent.
async fn disconnect(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (caller, body) = person(&app, request).await?;
    if !caller.writes() {
        return Err(ErrorCode::Forbidden.into());
    }
    let Connection { id } = serde_json::from_slice(&body).map_err(|_| ErrorCode::InvalidInput)?;
    oauth::end_own(&app, &caller, id, caller.admin).await?;
    Ok(crate::json(200, b"{}".to_vec()))
}

/// Everything this person has, gave or may decide about.
pub(crate) async fn all(app: &App, caller: &Caller) -> Result<Access, ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let me = |agents| Receiver::Person {
        id: p.actor,
        name: caller.name.clone(),
        agents,
        me: true,
    };
    let mut things = computers(app, &mut tx, caller, &me(false)).await?;
    things.extend(services(&mut tx, caller).await?);
    things.extend(folders(app, &mut tx, caller).await?);
    things.extend(visitors(app, caller, me));
    things.extend(keys(&mut tx, caller).await?);
    Ok(Access { things })
}

/// Their own computers. Each one decides itself who of the others may come in, and says here only
/// whether it lets in anybody, and whether agents.
async fn computers(
    app: &App,
    tx: &mut Tx<'_>,
    caller: &Caller,
    me: &Receiver,
) -> Result<Vec<Thing>, ErrorCode> {
    let p = caller.principal;
    let asker = Asker::of(tx, p, true).await?;
    let found = road::computers(app, tx, &asker).await?.computers;
    let ids: Vec<Id> = found.iter().map(|c| c.id).collect();
    let rows = sqlx::query(
        "SELECT m.id,m.created_at,c.device_label FROM machines m
         JOIN connections c ON c.workspace_id=m.workspace_id AND c.id=m.connection_id
         WHERE m.workspace_id=$1 AND m.id=ANY($2)",
    )
    .bind(p.workspace)
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let rows: HashMap<Id, _> = rows.iter().map(|row| (row.get("id"), row)).collect();
    let mut given = ways(tx, caller, PassKind::Machine).await?;
    let mut all = vec![];
    let screens: Vec<Thing> = found.iter().filter_map(screen).collect();
    for c in found {
        let state = match (c.stop, c.removed) {
            // One that is gone and knows it is of no interest any more.
            (Stop::No | Stop::Done, true) => continue,
            (Stop::Asked, true) => Stands::Leaving,
            (Stop::Asked, false) => Stands::Closing,
            _ if c.closed => Stands::Closed,
            // Somebody is at its screen right now, whatever its last sign was.
            _ if c.online || c.screen.turn.is_some() => Stands::On,
            _ => Stands::Off,
        };
        let row = rows.get(&c.id).ok_or(ErrorCode::Unavailable)?;
        let mut ways = vec![];
        if matches!(state, Stands::On | Stands::Off | Stands::Closing) {
            let way = |id, to, ending: bool| Way {
                id,
                to,
                level: Level::Work,
                part: None,
                since: row.get("created_at"),
                until: None,
                issue: None,
                issue_key: None,
                used: None,
                ends: !ending,
                ending,
            };
            let closing = state == Stands::Closing;
            ways.push(way(c.id, me.clone(), closing));
            if c.agents_allowed {
                let ending = closing || c.agents_asked != 0;
                ways.push(way(Thing::agents_way(c.id), Receiver::Agents, ending));
            }
        }
        ways.extend(given.remove(&c.id).into_iter().flatten().map(|own| own.way));
        all.push(Thing {
            kind: What::Machine,
            id: c.id,
            name: c.name,
            about: match c.root {
                true => format!("{}, as administrator", c.system),
                false => c.system,
            },
            at: row.get("device_label"),
            sealed: vec![],
            state,
            page: None,
            removable: !c.removed,
            ways,
        });
    }
    all.extend(screens);
    Ok(all)
}
/// An agent that has the screen of a computer, or asks for it. The yes is said at the computers.
fn screen(c: &Computer) -> Option<Thing> {
    let turn = c.screen.turn.as_ref().filter(|_| !c.removed)?;
    let (level, state) = match turn.state {
        TurnState::Asks => (Level::Ask, Stands::Waiting),
        TurnState::Looks => (Level::Look, Stands::On),
        TurnState::Acts => (Level::Work, Stands::On),
    };
    let way = Way {
        id: turn.id,
        // Its name comes from the computer it runs on, which knows no more of it.
        to: Receiver::Person {
            id: turn.id,
            name: format!("{} ({})", turn.agent, turn.from),
            agents: false,
            me: false,
        },
        level,
        part: None,
        since: chrono::Utc::now(),
        until: Some(turn.until),
        issue: None,
        issue_key: None,
        used: None,
        ends: !turn.stopping,
        ending: turn.stopping,
    };
    Some(Thing {
        kind: What::Screen,
        id: c.id,
        name: c.name.clone(),
        about: turn.job.clone(),
        at: None,
        sealed: vec![],
        state: if turn.stopping {
            Stands::Closing
        } else {
            state
        },
        page: None,
        removable: false,
        ways: vec![way],
    })
}
/// The folders of this person, and those of others that they or their agents may read or ask for.
async fn folders(app: &App, tx: &mut Tx<'_>, caller: &Caller) -> Result<Vec<Thing>, ErrorCode> {
    let p = caller.principal;
    let mut all = shelves::of(tx, p.workspace, p.actor).await?;
    let held = shelves::held(tx, p.workspace, p.actor).await?;
    let others = held.into_iter().map(|held| held.shelf);
    all.extend(others.filter(|shelf| shelf.owner != p.actor));
    let mut given = ways(tx, caller, PassKind::Shelf).await?;
    let all = all.into_iter().map(|shelf| Thing {
        kind: What::Shelf,
        id: shelf.id,
        about: match shelf.owner == p.actor {
            true => String::new(),
            false => shelf.of,
        },
        name: shelf.name,
        at: None,
        sealed: vec![],
        state: match &shelf.place {
            Place::Computer { connection, .. } if !app.folders.on(*connection) => Stands::Off,
            _ => Stands::On,
        },
        page: Some(format!("/folders/{}", shelf.id)),
        removable: false,
        ways: given
            .remove(&shelf.id)
            .into_iter()
            .flatten()
            .map(|own| own.way)
            .collect(),
    });
    Ok(all.collect())
}
/// Whoever connects services sees all that are connected, everybody else what is open to them. Who may
/// only ask for one, or has just an agent that may use it, learns its name.
async fn services(tx: &mut Tx<'_>, caller: &Caller) -> Result<Vec<Thing>, ErrorCode> {
    let p = caller.principal;
    let servers = hub::servers(tx, p.workspace).await?;
    let accounts: Vec<Id> = sqlx::query_scalar(
        "SELECT server_id FROM hub_accounts WHERE workspace_id=$1 AND NOT refused",
    )
    .bind(p.workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    // Everybody signs in there for themselves.
    let own: Vec<String> = sqlx::query_scalar(
        "SELECT purpose FROM google_accounts WHERE workspace_id=$1 AND actor_id=$2 AND NOT refused",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut given = ways(tx, caller, PassKind::Service).await?;
    let connected = servers.into_iter().filter(|s| s.listed_at.is_some());
    let all = connected.filter_map(|server| {
        let given = given.remove(&server.id).unwrap_or_default();
        let level = |level| given.iter().any(|one| one.mine && one.way.level >= level);
        let (asks, looks) = (level(Level::Ask), caller.admin || level(Level::Look));
        let ways: Vec<Way> = given.into_iter().map(|one| one.way).collect();
        let known = server.known();
        let signed_in = match known.signs_in {
            hub::SignsIn::Nobody => true,
            hub::SignsIn::Each(purpose) => own.iter().any(|one| one == purpose.slug()),
            _ => accounts.contains(&server.id),
        };
        (caller.admin || !ways.is_empty()).then(|| Thing {
            kind: What::Service,
            id: server.id,
            name: server.name,
            about: match looks {
                true => known.about.into_owned(),
                false => String::new(),
            },
            at: None,
            sealed: vec![],
            state: match (looks, signed_in) {
                (false, _) => Stands::Named,
                (_, true) => Stands::On,
                _ => Stands::SignIn,
            },
            page: (looks || asks).then(|| format!("/tools/{}", server.slug)),
            removable: false,
            ways,
        })
    });
    Ok(all.collect())
}
/// Whoever shows this person their screen, or was asked to.
fn visitors(app: &App, caller: &Caller, me: impl Fn(bool) -> Receiver) -> Vec<Thing> {
    let open = app.help.of(caller.principal).into_iter();
    let open = open.filter_map(|visit| {
        let now = visit.state();
        let state = match now.stage {
            help::Stage::Invited => Stands::Waiting,
            help::Stage::Live => Stands::On,
            help::Stage::Ended(_) => return None,
        };
        let (since, until) = now.times();
        let way = Way {
            id: visit.id,
            to: me(now.agents),
            level: Level::Look,
            part: None,
            since: since.unwrap_or(until - help::INVITED),
            until: Some(until),
            issue: None,
            issue_key: None,
            used: None,
            ends: true,
            ending: false,
        };
        Some(Thing {
            kind: What::Visit,
            id: visit.id,
            // Without a contact nobody here knows who it is.
            name: visit
                .contact
                .as_ref()
                .map_or_else(String::new, |c| c.1.clone()),
            about: visit.code.clone(),
            at: None,
            sealed: vec![],
            state,
            page: Some(format!("/help/{}", visit.id)),
            removable: false,
            ways: vec![way],
        })
    });
    open.collect()
}

/// The keys that somebody can use right now, as far as this person sees all collections they are from.
/// Whoever decides about one of these collections ends it, see `zack_vault::leases::revoke`.
async fn keys(tx: &mut Tx<'_>, caller: &Caller) -> Result<Vec<Thing>, ErrorCode> {
    let p = caller.principal;
    let rows = sqlx::query(
        "SELECT l.id,l.created_at,l.target_actor_id,l.name,l.of,l.device_label,l.until,
                greatest(l.used_at,(SELECT max(started_at) FROM key_calls
                  WHERE workspace_id=l.workspace_id AND lease_id=l.id)) AS used,
                k.names,k.sealed,k.ends
         FROM (SELECT l.*,a.name,o.name AS of,c.device_label,least(l.expires_at,r.expires_at) AS until
           FROM key_leases l
           JOIN key_leases r ON r.workspace_id=l.workspace_id AND r.id=l.root_id
           JOIN connections c ON c.workspace_id=l.workspace_id AND c.id=l.target_connection_id
           JOIN actors a ON a.workspace_id=l.workspace_id AND a.id=l.target_actor_id
           LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
           WHERE l.workspace_id=$1 AND l.state='active' AND l.revoked_at IS NULL
             AND l.archived_at IS NULL AND r.state='active' AND r.revoked_at IS NULL
             AND r.archived_at IS NULL AND least(l.expires_at,r.expires_at)>clock_timestamp()) l
         CROSS JOIN LATERAL (SELECT array_agg(k.ref ORDER BY k.n) AS names,
             coalesce(array_agg(k.ref ORDER BY k.n)
               FILTER (WHERE NOT l.show AND v.use_host IS NOT NULL),'{}') AS sealed,
             bool_and(coalesce($2=c.owner_id OR $2=ANY(c.visible_to||c.writers||c.approvers),false))
               AS seen,
             bool_or(coalesce($2=c.owner_id OR $2=ANY(c.approvers),false)) AS ends
           FROM (SELECT k.n,k.key->>'ref' AS ref,(k.key->>'version')::bigint AS version
             FROM jsonb_array_elements(l.refs) WITH ORDINALITY k(key,n)) k
           LEFT JOIN key_collections c ON c.workspace_id=l.workspace_id AND c.archived_at IS NULL
             AND c.slug=split_part(k.ref,'/',1)
           LEFT JOIN secrets s ON s.workspace_id=l.workspace_id AND s.collection_id=c.id
             AND s.name=split_part(k.ref,'/',2) AND s.archived_at IS NULL
           LEFT JOIN secret_versions v ON v.workspace_id=l.workspace_id AND v.secret_id=s.id
             AND v.version=k.version) k
         WHERE k.seen ORDER BY l.created_at,l.id",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let all = rows.iter().map(|row| {
        let (id, actor): (Id, Id) = (row.get("id"), row.get("target_actor_id"));
        let name: String = row.get("name");
        let to = match row.get::<Option<String>, _>("of") {
            Some(of) => Receiver::Agent {
                id: actor,
                name,
                of,
            },
            None => Receiver::Person {
                id: actor,
                name,
                agents: false,
                me: actor == p.actor,
            },
        };
        let way = Way {
            id,
            to,
            level: Level::Work,
            part: None,
            since: row.get("created_at"),
            until: Some(row.get("until")),
            issue: None,
            issue_key: None,
            used: row.get("used"),
            ends: row.get("ends"),
            ending: false,
        };
        Thing {
            kind: What::Key,
            id,
            name: row.get::<Vec<String>, _>("names").join(", "),
            about: String::new(),
            at: Some(row.get("device_label")),
            sealed: row.get("sealed"),
            state: Stands::On,
            page: None,
            removable: false,
            ways: vec![way],
        }
    });
    Ok(all.collect())
}
/// The same press as in the Vault, with the version that is there now: it only takes away.
async fn revoke(app: &App, caller: &Caller, id: Id) -> Result<(), ErrorCode> {
    let p = caller.principal;
    let mut tx = app.scoped(p.workspace, p.actor).await?;
    let sql = "SELECT rev FROM key_leases WHERE workspace_id=$1 AND id=$2 AND state='active'";
    let rev = sqlx::query_scalar(sql).bind(p.workspace).bind(id);
    let rev: Option<i64> = rev.fetch_optional(&mut *tx).await.map_err(db)?;
    drop(tx);
    let expected = Rev::new(rev.ok_or(ErrorCode::NotFound)?);
    let input = Input::KeyRevoke(Box::new(KeyRevokeInput {
        id,
        expected: expected.map_err(|_| ErrorCode::Unavailable)?,
    }));
    let envelope = Envelope {
        input,
        idempotency_key: Some(format!("access-end-{}", Id::new_v4())),
    };
    let deadline = Deadline::now() + Duration::from_secs(5);
    app.core.dispatch(p, envelope, deadline).await.map(|_| ())
}

/// One open pass, and whether it lets in whoever reads this.
struct Given {
    way: Way,
    mine: bool,
}
/// The open passes of one kind that this person has, gave or may end, by their object. The oldest
/// comes first. A pass for others that does not concern them is not there.
async fn ways(
    tx: &mut Tx<'_>,
    caller: &Caller,
    kind: PassKind,
) -> Result<HashMap<Id, Vec<Given>>, ErrorCode> {
    let p = caller.principal;
    let rows = sqlx::query(
        "SELECT p.*,a.name,o.name AS of,i.number,u.used,
                CASE WHEN i.scope='workspace' THEN nullif(zack_issue_key(i),'Z-'||i.number) END AS issue_key,
                p.given_by=$2 OR $4 OR coalesce(a.owner_id,a.id)=$2 AS ends,
                zack_pass_opens(p,$2) AS mine
         FROM passes p
         LEFT JOIN actors a ON a.workspace_id=p.workspace_id AND a.id=p.to_actor
         LEFT JOIN actors o ON o.workspace_id=a.workspace_id AND o.id=a.owner_id
         LEFT JOIN issues i ON i.workspace_id=p.workspace_id AND i.id=p.issue_id
         LEFT JOIN LATERAL (SELECT max(started_at) AS used FROM pass_uses
           WHERE workspace_id=p.workspace_id AND pass_id=p.id) u ON true
         WHERE p.workspace_id=$1 AND p.object_kind=$3 AND p.ended_at IS NULL
           AND (p.until IS NULL OR p.until>clock_timestamp())
           AND (p.given_by=$2 OR $4 OR a.owner_id=$2 OR zack_pass_opens(p,$2))
         ORDER BY p.created_at,p.id",
    )
    .bind(p.workspace)
    .bind(p.actor)
    .bind(wire(&kind))
    .bind(caller.admin)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut all: HashMap<Id, Vec<Given>> = HashMap::new();
    for row in &rows {
        let text = |column| row.get::<Option<String>, _>(column).unwrap_or_default();
        let actor = || {
            row.get::<Option<Id>, _>("to_actor")
                .ok_or(ErrorCode::Unavailable)
        };
        let to = match (row.get("to_kind"), row.get("to_role")) {
            ("everyone", _) => Receiver::Everyone,
            (_, Some("owner")) => Receiver::Owners,
            (_, Some("admin")) => Receiver::Admins,
            (_, Some(_)) => Receiver::Members,
            ("person", _) => Receiver::Person {
                id: actor()?,
                name: text("name"),
                agents: true,
                me: row.get::<Option<Id>, _>("to_actor") == Some(p.actor),
            },
            _ => Receiver::Agent {
                id: actor()?,
                name: text("name"),
                of: text("of"),
            },
        };
        let way = Way {
            id: row.get("id"),
            to,
            level: row.code("level")?,
            part: row.get("scope_ref"),
            since: row.get("created_at"),
            until: row.get("until"),
            issue: row.get("number"),
            issue_key: row.get("issue_key"),
            used: row.get("used"),
            ends: row.get::<Option<bool>, _>("ends") == Some(true),
            ending: false,
        };
        let mine = row.get::<Option<bool>, _>("mine") == Some(true);
        let known = all.entry(row.get("object_id")).or_default();
        known.push(Given { way, mine });
    }
    Ok(all)
}

/// Ends one way, or takes the whole thing out. Twice is as good as once only where nobody can tell
/// the difference: an unknown one answers `NotFound`.
/// With `beside`, a computer that is removed takes along what else is signed in there.
pub(crate) async fn end(
    app: &App,
    caller: &Caller,
    what: End,
    beside: bool,
) -> Result<(), ErrorCode> {
    let p = caller.principal;
    match (what.kind, what.way) {
        (What::Machine, way) if way.is_none_or(|way| way == what.thing) => {
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            let asker = Asker::of(&mut tx, p, true).await?;
            drop(tx);
            match way {
                Some(_) => road::ask_to_close(app, &asker, what.thing).await,
                None => road::take_out(app, &asker, what.thing, beside).await,
            }
        }
        (What::Screen, Some(turn)) => {
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            let asker = Asker::of(&mut tx, p, true).await?;
            drop(tx);
            road::end_turn(app, &asker, what.thing, turn).await
        }
        (What::Machine, Some(way)) if way == Thing::agents_way(what.thing) => {
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            let asker = Asker::of(&mut tx, p, true).await?;
            drop(tx);
            road::ask_agents_out(app, &asker, what.thing).await
        }
        (What::Key, Some(way)) if way == what.thing => revoke(app, caller, way).await,
        (What::Key, _) => Err(ErrorCode::InvalidInput),
        (What::Visit, Some(way)) if way == what.thing => {
            let visit = app.help.one(p, way).ok_or(ErrorCode::NotFound)?;
            visit.end(help::By::Helper);
            app.access_changed();
            Ok(())
        }
        (_, Some(way)) => {
            let mut tx = app.scoped(p.workspace, p.actor).await?;
            oauth::lock_workspace(&mut tx, p.workspace).await?;
            rights::end_pass(&mut tx, p.workspace, p.actor, way).await?;
            let subjects = [("pass", way)];
            let by = Some(p.connection);
            let hint =
                oauth::record(&mut tx, p.workspace, p.actor, by, "access.end", &subjects).await?;
            tx.commit().await.map_err(db)?;
            app.core.publish_hint(hint);
            Ok(())
        }
        (_, None) => Err(ErrorCode::InvalidInput),
    }
}
