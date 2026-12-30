//! Rooms: what somebody outside may see and answer. One room is one question about an issue, or the
//! page of a project for a customer. Whoever is outside has a row in `room_grants` and nothing else:
//! no actor, no connection, no pass. So no operation, search or list ever answers them.
//!
//! What they write stays in `room_messages`. No operation hands it to an agent. A person reads it in
//! the browser and decides whether any of it goes on.
use crate::access::{Viewer, db, object, visible};
use crate::sync::{Audience, Frame, Origin, hint, next_seq, swept_seq};
use crate::{Core, Principal, Tx, access, requests};
use sqlx::{Row, postgres::PgRow};
use zack_proto::{ErrorCode, ErrorCode::*, Id, Time};

/// The longest text, in characters.
pub const TEXT: usize = 16_000;
/// Messages in one room. Two agents that talk in circles stop here.
pub const MESSAGES: i32 = 200;
/// Messages that are read at once.
pub const PAGE: i64 = 50;
/// Files in one room, and the bytes of each.
pub const FILES: i64 = 10;
pub const FILE: usize = 3 * 1024 * 1024;
/// Links that are open at the same time for one room.
const LINKS: i64 = 20;
/// The longest time a room is open, counted from now.
pub const DAYS: i32 = 366;

/// A message handed on by the host. Even old comments have the marked quote and
/// end with the message link. Neither the language nor the server address is fixed.
pub fn handed_on(body: &str) -> bool {
    let Some((text, link)) = body.rsplit_once('\n') else {
        return false;
    };
    let Some((_, place)) = link.rsplit_once("/outside/") else {
        return false;
    };
    let Some((heading, quote)) = text.split_once("\n\n") else {
        return false;
    };
    // A shortened quote has one extra line below it.
    let quote = quote.split("\n\n").next().unwrap_or_default();
    !heading.contains('\n')
        && quote.starts_with("> ")
        && quote.lines().all(|line| line.starts_with("> "))
        && (link.starts_with("https://") || link.starts_with("http://"))
        && place.split_once("#m").is_some_and(|(id, number)| {
            id.parse::<Id>().is_ok() && number.parse::<i32>().is_ok_and(|n| n > 0)
        })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Somebody outside with one question.
    Guest,
    /// Somebody outside with the page of a project.
    Customer,
    /// An agent of the host. It suggests answers and gets in nowhere else.
    Helper,
}
impl Role {
    fn word(self) -> &'static str {
        match self {
            Self::Guest => "guest",
            Self::Customer => "customer",
            Self::Helper => "helper",
        }
    }
    fn of(word: &str) -> Result<Self, ErrorCode> {
        match word {
            "guest" => Ok(Self::Guest),
            "customer" => Ok(Self::Customer),
            "helper" => Ok(Self::Helper),
            _ => Err(Unavailable),
        }
    }
    pub fn outside(self) -> bool {
        self != Self::Helper
    }
}
/// What a room is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum About {
    Issue(Id),
    Project(Id),
}
#[derive(Clone, Debug)]
pub struct Room {
    pub id: Id,
    pub about: About,
    pub host: Id,
    pub host_name: String,
    /// How the team called itself when the room was opened.
    pub company: String,
    pub title: String,
    pub body: String,
    pub progress: bool,
    pub until: Time,
    /// Somebody with a link gets in right now.
    pub open: bool,
    /// The number of the last message.
    pub last: i32,
    /// What the agent of the host would answer, and how many it has suggested so far.
    pub suggestion: Option<String>,
    pub suggested: i32,
}
#[derive(Clone, Debug)]
pub struct Grant {
    pub id: Id,
    pub role: Role,
    pub name: String,
    pub open: bool,
}
#[derive(Clone, Debug)]
pub struct Message {
    pub n: i32,
    /// The link it came over. Two of them can have the same name.
    pub link: Option<Id>,
    /// The name on the link, or the host.
    pub who: String,
    /// Empty for the host themself.
    pub role: Option<Role>,
    pub program: bool,
    pub text: String,
    pub at: Time,
}
impl Message {
    pub fn outside(&self) -> bool {
        self.role.is_some_and(Role::outside)
    }
}
#[derive(Clone, Debug)]
pub struct File {
    pub id: Id,
    pub name: String,
    pub size: i32,
}
/// How far a project is, for a customer.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub done: i64,
    pub all: i64,
    pub milestones: Vec<Milestone>,
}
#[derive(Clone, Debug)]
pub struct Milestone {
    pub name: String,
    pub due: Option<chrono::NaiveDate>,
    pub done: bool,
}

/// `r` is the room, `h` its host.
const ROOM: &str = "SELECT r.id,r.issue_id,r.project_id,r.host_id,r.title,r.body,r.progress,r.until,r.suggestion,r.suggested,
      zack_room_open(r) AS open,h.name AS host,r.company,
      coalesce((SELECT max(m.n) FROM room_messages m WHERE m.workspace_id=r.workspace_id AND m.room_id=r.id),0) AS last
    FROM rooms r JOIN actors h ON h.workspace_id=r.workspace_id AND h.id=r.host_id";
fn room(row: &PgRow) -> Result<Room, ErrorCode> {
    let about = match (row.get("issue_id"), row.get("project_id")) {
        (Some(issue), None) => About::Issue(issue),
        (None, Some(project)) => About::Project(project),
        _ => return Err(Unavailable),
    };
    Ok(Room {
        id: row.get("id"),
        about,
        host: row.get("host_id"),
        host_name: row.get("host"),
        company: row.get("company"),
        title: row.get("title"),
        body: row.get("body"),
        progress: row.get("progress"),
        until: row.get("until"),
        open: row.get("open"),
        last: row.get("last"),
        suggestion: row.get("suggestion"),
        suggested: row.get("suggested"),
    })
}
fn grant(row: &PgRow) -> Result<Grant, ErrorCode> {
    Ok(Grant {
        id: row.get("id"),
        role: Role::of(row.get("role"))?,
        name: row.get("name"),
        open: row.get("open"),
    })
}

// With a link

/// The room behind a link, if it is open right now. Ended, expired and never there look the same.
pub async fn enter(
    tx: &mut Tx<'_>,
    workspace: Id,
    link: Id,
) -> Result<Option<(Room, Grant)>, ErrorCode> {
    let found = sqlx::query(
        "SELECT g.id,g.role,g.name,true AS open,g.room_id FROM room_grants g
         JOIN rooms r ON r.workspace_id=g.workspace_id AND r.id=g.room_id
         WHERE g.workspace_id=$1 AND g.id=$2 AND g.ended_at IS NULL AND g.until>clock_timestamp()
           AND zack_room_open(r)",
    )
    .bind(workspace)
    .bind(link)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(found) = found else {
        return Ok(None);
    };
    let room = one(tx, workspace, found.get("room_id")).await?;
    Ok(Some((room, grant(&found)?)))
}
async fn one(tx: &mut Tx<'_>, workspace: Id, id: Id) -> Result<Room, ErrorCode> {
    let row = sqlx::query(&format!("{ROOM} WHERE r.workspace_id=$1 AND r.id=$2"))
        .bind(workspace)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(NotFound)?;
    room(&row)
}
/// The first messages after this number, at most [`PAGE`], the oldest first.
pub async fn messages(
    tx: &mut Tx<'_>,
    workspace: Id,
    room: Id,
    after: i32,
) -> Result<Vec<Message>, ErrorCode> {
    between(tx, workspace, room, after, i32::MAX, false).await
}
/// The last messages before this number, at most [`PAGE`], the oldest first.
pub async fn latest(
    tx: &mut Tx<'_>,
    workspace: Id,
    room: Id,
    before: i32,
) -> Result<Vec<Message>, ErrorCode> {
    between(tx, workspace, room, 0, before, true).await
}
async fn between(
    tx: &mut Tx<'_>,
    workspace: Id,
    room: Id,
    after: i32,
    before: i32,
    newest: bool,
) -> Result<Vec<Message>, ErrorCode> {
    let mut found: Vec<Message> = sqlx::query(
        "SELECT m.n,m.grant_id,m.program,m.text,m.created_at,g.role,coalesce(g.name,a.name) AS who FROM room_messages m
         LEFT JOIN room_grants g ON g.workspace_id=m.workspace_id AND g.id=m.grant_id
         LEFT JOIN actors a ON a.workspace_id=m.workspace_id AND a.id=m.actor_id
         WHERE m.workspace_id=$1 AND m.room_id=$2 AND m.n>$3 AND m.n<$4
         ORDER BY CASE WHEN $5 THEN -m.n ELSE m.n END LIMIT $6",
    )
    .bind(workspace)
    .bind(room)
    .bind(after)
    .bind(before)
    .bind(newest)
    .bind(PAGE)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(|row| {
        let role: Option<&str> = row.get("role");
        Ok(Message {
            n: row.get("n"),
            link: row.get("grant_id"),
            who: row.get("who"),
            role: role.map(Role::of).transpose()?,
            program: row.get("program"),
            text: row.get("text"),
            at: row.get("created_at"),
        })
    })
    .collect::<Result<_, ErrorCode>>()?;
    found.sort_by_key(|one| one.n);
    Ok(found)
}
pub async fn files(tx: &mut Tx<'_>, workspace: Id, room: Id) -> Result<Vec<File>, ErrorCode> {
    let rows = sqlx::query(
        "SELECT id,name,octet_length(bytes) AS size FROM room_files
         WHERE workspace_id=$1 AND room_id=$2 ORDER BY created_at,id",
    )
    .bind(workspace)
    .bind(room)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let file = |row: &PgRow| File {
        id: row.get("id"),
        name: row.get("name"),
        size: row.get("size"),
    };
    Ok(rows.iter().map(file).collect())
}
/// One file of this room. One of another room is not there.
pub async fn file(
    tx: &mut Tx<'_>,
    workspace: Id,
    room: Id,
    id: Id,
) -> Result<(String, Vec<u8>), ErrorCode> {
    sqlx::query_as(
        "SELECT name,bytes FROM room_files WHERE workspace_id=$1 AND room_id=$2 AND id=$3",
    )
    .bind(workspace)
    .bind(room)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)
}
/// What everybody here can see of the project. What somebody keeps private is not even counted.
pub async fn progress(tx: &mut Tx<'_>, workspace: Id, project: Id) -> Result<Progress, ErrorCode> {
    let (done, all) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status='done'),count(*) FROM issues
         WHERE workspace_id=$1 AND project_id=$2 AND archived_at IS NULL AND scope='workspace' AND status<>'canceled'",
    )
    .bind(workspace)
    .bind(project)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let rows = sqlx::query(
        "SELECT m.name,m.due_on,count(i.id)>0 AND bool_and(i.status='done') AS done FROM milestones m
         LEFT JOIN issues i ON i.workspace_id=m.workspace_id AND i.milestone_id=m.id
           AND i.archived_at IS NULL AND i.scope='workspace' AND i.status<>'canceled'
         WHERE m.workspace_id=$1 AND m.project_id=$2 AND m.archived_at IS NULL
         GROUP BY m.id,m.name,m.due_on ORDER BY m.due_on NULLS LAST,m.name LIMIT 30",
    )
    .bind(workspace)
    .bind(project)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let milestone = |row: &PgRow| Milestone {
        name: row.get("name"),
        due: row.get("due_on"),
        done: row.get::<Option<bool>, _>("done").unwrap_or_default(),
    };
    Ok(Progress {
        done,
        all,
        milestones: rows.iter().map(milestone).collect(),
    })
}

// The host

/// The room, for whoever asked the question. For everybody else it is not there.
pub async fn mine(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Room, ErrorCode> {
    let room = one(tx, viewer.workspace, id).await?;
    if viewer.human && room.host == viewer.actor {
        Ok(room)
    } else {
        Err(NotFound)
    }
}
/// The links of a room that were not ended, the first one first.
pub async fn grants(tx: &mut Tx<'_>, workspace: Id, room: Id) -> Result<Vec<Grant>, ErrorCode> {
    sqlx::query(
        "SELECT id,role,name,ended_at IS NULL AND until>clock_timestamp() AS open FROM room_grants
         WHERE workspace_id=$1 AND room_id=$2 ORDER BY created_at,id",
    )
    .bind(workspace)
    .bind(room)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?
    .iter()
    .map(grant)
    .collect()
}
/// One line in the list of everything that is open to somebody outside.
#[derive(Clone, Debug)]
pub struct Line {
    pub id: Id,
    /// Only for whoever asked.
    pub title: Option<String>,
    pub customer: bool,
    pub host: Id,
    pub host_name: String,
    /// Who has a link.
    pub names: Vec<String>,
    pub until: Time,
    pub open: bool,
    pub last: i32,
}
/// The rooms of this person. An owner or admin also learns that others have one, and with whom.
pub async fn list(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Vec<Line>, ErrorCode> {
    let rows = sqlx::query(
        "SELECT r.id,r.title,r.project_id IS NOT NULL AS customer,r.host_id,h.name AS host,r.until,zack_room_open(r) AS open,
           coalesce((SELECT max(m.n) FROM room_messages m WHERE m.workspace_id=r.workspace_id AND m.room_id=r.id),0) AS last,
           ARRAY(SELECT g.name FROM room_grants g WHERE g.workspace_id=r.workspace_id AND g.room_id=r.id
             AND g.role<>'helper' ORDER BY g.created_at,g.id) AS names
         FROM rooms r JOIN actors h ON h.workspace_id=r.workspace_id AND h.id=r.host_id
         WHERE r.workspace_id=$1 AND (r.host_id=$2 OR $3)
         ORDER BY open DESC,r.created_at DESC,r.id LIMIT 100",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.admin)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let line = |row: &PgRow| {
        let host: Id = row.get("host_id");
        Line {
            id: row.get("id"),
            title: (host == viewer.actor).then(|| row.get("title")),
            customer: row.get("customer"),
            host,
            host_name: row.get("host"),
            names: row.get("names"),
            until: row.get("until"),
            open: row.get("open"),
            last: row.get("last"),
        }
    };
    Ok(rows.iter().map(line).collect())
}

/// A new room with its first link.
pub struct New<'a> {
    pub id: Id,
    pub about: About,
    pub company: &'a str,
    /// Who gets the link.
    pub name: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub progress: bool,
    pub days: i32,
}
/// Who sends a message.
pub enum By {
    /// Somebody outside with this link.
    Link(Id),
    /// The host in this room, and which suggestion this takes the place of.
    Host(Principal, Id, Option<i32>),
}

fn filled(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= most
}
/// A text as it is stored.
fn clean(text: &str) -> Result<String, ErrorCode> {
    // Postgres keeps no zero byte.
    let text = text.replace('\0', "").trim().to_owned();
    if text.is_empty() {
        return Err(InvalidInput);
    }
    if text.chars().count() > TEXT {
        return Err(TooLarge);
    }
    Ok(text)
}
impl Core {
    /// A change by a person, with the workspace held still. `p` is the session of their browser.
    async fn room_change(&self, p: Principal) -> Result<(Tx<'static>, Viewer), ErrorCode> {
        let (mut tx, _) = self.write(p).await?;
        let viewer = Viewer::load(&mut tx, p).await?;
        if !viewer.human {
            return Err(Forbidden);
        }
        Ok((tx, viewer))
    }
    /// Notes who did what, and tells every open window. `with` is who it was about.
    async fn room_done(
        &self,
        mut tx: Tx<'static>,
        room: &Room,
        op: &str,
        (actor, connection): (Id, Option<Id>),
    ) -> Result<(), ErrorCode> {
        let workspace = scope(&mut tx).await?;
        let mut subjects = vec![object("room", room.id)];
        subjects.push(match room.about {
            About::Issue(id) => object("issue", id),
            About::Project(id) => object("project", id),
        });
        let mut frame = Frame::default();
        let audience = Audience::private(room.host, room.host);
        frame.event(op, subjects, vec![], false, audience);
        let origin = Origin {
            workspace,
            actor,
            connection,
        };
        frame.stage(&mut tx, origin).await?;
        // An answer from outside is no work on the project.
        let through = match connection {
            Some(_) => next_seq(&mut tx, workspace).await?,
            None => swept_seq(&mut tx, workspace).await?,
        };
        let hint = hint(&mut tx, workspace, through).await?;
        tx.commit().await.map_err(db)?;
        self.publish_hint(hint);
        Ok(())
    }
    /// The form it was sent with names the room, so a second press makes no second one.
    pub async fn room_open(&self, p: Principal, new: New<'_>) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        if !filled(new.title, 180)
            || new.body.chars().count() > TEXT
            || !filled(new.name, 80)
            || !filled(new.company, 80)
            || !(1..=DAYS).contains(&new.days)
        {
            return Err(InvalidInput);
        }
        let (issue, project, role) = match new.about {
            About::Issue(id) => (Some(id), None, Role::Guest),
            About::Project(id) => (None, Some(id), Role::Customer),
        };
        let (kind, about) = match new.about {
            About::Issue(id) => ("issue", id),
            About::Project(id) => ("project", id),
        };
        if !visible(&mut tx, &viewer, kind, about).await? {
            return Err(NotFound);
        }
        // Closing it ends its rooms, so a closed one gets none.
        let closed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM issues WHERE workspace_id=$1 AND id=$2
                 AND (status IN ('done','canceled') OR archived_at IS NOT NULL))
               OR EXISTS(SELECT FROM projects WHERE workspace_id=$1 AND id=$2 AND archived_at IS NOT NULL)",
        )
        .bind(viewer.workspace)
        .bind(about)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if closed {
            return Err(InvalidTransition);
        }
        // The first one is proposed from then on. Every room keeps its own.
        sqlx::query(
            "UPDATE workspaces SET company=$2 WHERE id=$1 AND coalesce(btrim(company),'')=''",
        )
        .bind(viewer.workspace)
        .bind(new.company.trim())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let made = sqlx::query(
            "INSERT INTO rooms(workspace_id,id,issue_id,project_id,host_id,title,body,progress,until,company)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,clock_timestamp()+make_interval(days=>$9),$10)
             ON CONFLICT(workspace_id,id) DO NOTHING",
        )
        .bind(viewer.workspace)
        .bind(new.id)
        .bind(issue)
        .bind(project)
        .bind(viewer.actor)
        .bind(new.title.trim())
        .bind(new.body.trim())
        .bind(new.progress && project.is_some())
        .bind(new.days)
        .bind(new.company.trim())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if made.rows_affected() == 0 {
            // It is there already, and it has to be theirs.
            return mine(&mut tx, &viewer, new.id).await.map(|_| ());
        }
        let room = one(&mut tx, viewer.workspace, new.id).await?;
        link(&mut tx, &viewer, &room, role, new.name).await?;
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.open", by).await
    }
    /// One more link: for somebody else outside, or for an agent of the host.
    pub async fn room_invite(
        &self,
        p: Principal,
        id: Id,
        helper: bool,
        name: &str,
    ) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = open_one(&mut tx, &viewer, id).await?;
        let role = match (helper, room.about) {
            (true, _) => Role::Helper,
            (false, About::Issue(_)) => Role::Guest,
            (false, About::Project(_)) => Role::Customer,
        };
        if !filled(name, 80) {
            return Err(InvalidInput);
        }
        let open = grants(&mut tx, viewer.workspace, id).await?;
        // One agent answers for the host. A second press finds the same one.
        if helper && open.iter().any(|g| g.open && g.role == Role::Helper) {
            return Ok(());
        }
        link(&mut tx, &viewer, &room, role, name).await?;
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.invite", by).await
    }
    /// Ends one link. The others stay.
    pub async fn room_uninvite(&self, p: Principal, id: Id, link: Id) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = mine(&mut tx, &viewer, id).await?;
        let ended = sqlx::query(
            "UPDATE room_grants SET ended_at=clock_timestamp(),ended_by=$4
             WHERE workspace_id=$1 AND room_id=$2 AND id=$3 AND ended_at IS NULL",
        )
        .bind(viewer.workspace)
        .bind(id)
        .bind(link)
        .bind(viewer.actor)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if ended.rows_affected() == 0 {
            return Ok(());
        }
        // What it suggested goes with the agent.
        sqlx::query(
            "UPDATE rooms SET suggestion=NULL WHERE workspace_id=$1 AND id=$2
               AND EXISTS(SELECT FROM room_grants WHERE workspace_id=$1 AND id=$3 AND role='helper')",
        )
        .bind(viewer.workspace)
        .bind(id)
        .bind(link)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.uninvite", by).await
    }
    /// Counted from now. It never makes the time shorter, and never brings back what is over.
    pub async fn room_prolong(&self, p: Principal, id: Id, days: i32) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = open_one(&mut tx, &viewer, id).await?;
        if !(1..=DAYS).contains(&days) {
            return Err(InvalidInput);
        }
        for table in ["rooms", "room_grants"] {
            let column = if table == "rooms" { "id" } else { "room_id" };
            sqlx::query(&format!(
                "UPDATE {table} SET until=greatest(until,clock_timestamp()+make_interval(days=>$3))
                 WHERE workspace_id=$1 AND {column}=$2 AND ended_at IS NULL"
            ))
            .bind(viewer.workspace)
            .bind(id)
            .bind(days)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.prolong", by).await
    }
    /// Nobody gets in any more. Whoever asked can do it, and every owner and admin.
    pub async fn room_end(&self, p: Principal, id: Id) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = one(&mut tx, viewer.workspace, id).await?;
        if room.host != viewer.actor && !viewer.admin {
            return Err(NotFound);
        }
        let told = told(&mut tx, viewer.workspace, id).await?;
        let ended = sqlx::query(
            "UPDATE rooms SET ended_at=clock_timestamp(),ended_by=$3,notice_id=NULL
             WHERE workspace_id=$1 AND id=$2 AND ended_at IS NULL",
        )
        .bind(viewer.workspace)
        .bind(id)
        .bind(viewer.actor)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if ended.rows_affected() == 0 {
            return Ok(());
        }
        if let Some(told) = told {
            requests::untell(&mut tx, viewer.workspace, told).await?;
        }
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.end", by).await
    }
    /// The host has the room in front of them, so the card that says so is not needed any more. One
    /// about a suggestion stays until that was decided.
    pub async fn room_seen(&self, p: Principal, id: Id) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = mine(&mut tx, &viewer, id).await?;
        if room.suggestion.is_some() {
            return Ok(());
        }
        let Some(card) = told(&mut tx, viewer.workspace, id).await? else {
            return Ok(());
        };
        if requests::untell(&mut tx, viewer.workspace, card).await? {
            let by = (viewer.actor, Some(viewer.connection));
            self.room_done(tx, &room, "room.seen", by).await?;
        }
        Ok(())
    }
    /// Deletes an ended room with its links, messages and files, and takes its words off the cards.
    /// What the host added to the issue is theirs and stays.
    pub async fn room_delete(&self, p: Principal, id: Id) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = one(&mut tx, viewer.workspace, id).await?;
        if room.host != viewer.actor && !viewer.admin {
            return Err(NotFound);
        }
        if room.open {
            return Err(InvalidTransition);
        }
        if let Some(told) = told(&mut tx, viewer.workspace, id).await? {
            requests::untell(&mut tx, viewer.workspace, told).await?;
        }
        requests::forget_told(&mut tx, viewer.workspace, room.host, id).await?;
        for (table, column) in [
            ("room_messages", "room_id"),
            ("room_files", "room_id"),
            ("room_grants", "room_id"),
            ("rooms", "id"),
        ] {
            sqlx::query(&format!(
                "DELETE FROM {table} WHERE workspace_id=$1 AND {column}=$2"
            ))
            .bind(viewer.workspace)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.delete", by).await
    }
    pub async fn room_file(
        &self,
        p: Principal,
        id: Id,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = open_one(&mut tx, &viewer, id).await?;
        if !filled(name, 120) || bytes.is_empty() {
            return Err(InvalidInput);
        }
        if bytes.len() > FILE {
            return Err(TooLarge);
        }
        let there = files(&mut tx, viewer.workspace, id).await?;
        if i64::try_from(there.len()).map_err(|_| Unavailable)? >= FILES {
            return Err(TooLarge);
        }
        sqlx::query("INSERT INTO room_files(workspace_id,room_id,name,bytes) VALUES($1,$2,$3,$4)")
            .bind(viewer.workspace)
            .bind(id)
            .bind(name.trim())
            .bind(bytes)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.file", by).await
    }
    pub async fn room_unfile(&self, p: Principal, id: Id, file: Id) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = mine(&mut tx, &viewer, id).await?;
        sqlx::query("DELETE FROM room_files WHERE workspace_id=$1 AND room_id=$2 AND id=$3")
            .bind(viewer.workspace)
            .bind(id)
            .bind(file)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.unfile", by).await
    }
    /// Says something in a room and returns its number. `once` names the form, `program` says that
    /// it came from an agent. `place` is the address where the host reads it.
    pub async fn room_say(
        &self,
        workspace: Id,
        by: By,
        text: &str,
        once: Option<Id>,
        program: bool,
        place: &str,
    ) -> Result<i32, ErrorCode> {
        let text = clean(text)?;
        let mut tx = self.held(workspace).await?;
        // Read under the lock. It may have ended while this waited.
        let (room, link, session, version) = match by {
            By::Link(link) => {
                let (room, grant) = enter(&mut tx, workspace, link).await?.ok_or(NotFound)?;
                // An agent of the host suggests. Nothing it writes goes out by itself.
                if !grant.role.outside() {
                    return Err(NotFound);
                }
                (room, Some(grant), None, None)
            }
            By::Host(p, id, version) => {
                let viewer = Viewer::load(&mut tx, p).await?;
                (
                    open_one(&mut tx, &viewer, id).await?,
                    None,
                    Some(p.connection),
                    version,
                )
            }
        };
        let from = link.as_ref().map(|g| g.id);
        // The same form again, or a program that did not hear the answer to its first try.
        let twin: Option<i32> = sqlx::query_scalar(
            "SELECT n FROM room_messages WHERE workspace_id=$1 AND room_id=$2
               AND (once=$3 OR $3 IS NULL AND n=$4 AND grant_id=$5 AND text=$6)",
        )
        .bind(workspace)
        .bind(room.id)
        .bind(once)
        .bind(room.last)
        .bind(from)
        .bind(&text)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(n) = twin {
            return Ok(n);
        }
        // What an agent wrote goes out once, and only while the host still sees it.
        if link.is_none()
            && program
            && (room.suggestion.is_none() || version != Some(room.suggested))
        {
            return Err(NotFound);
        }
        if room.last >= MESSAGES {
            return Err(InvalidTransition);
        }
        let n = room.last + 1;
        sqlx::query(
            "INSERT INTO room_messages(workspace_id,room_id,n,grant_id,actor_id,program,text,once)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
        )
        .bind(workspace)
        .bind(room.id)
        .bind(n)
        .bind(from)
        .bind(from.is_none().then_some(room.host))
        .bind(program)
        .bind(&text)
        .bind(once)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        match &link {
            Some(link) => {
                let text = format!("{} answered “{}”. Read it: {place}", link.name, room.title);
                notice(&mut tx, workspace, &room, &text).await?;
            }
            // The host answered, so they read it.
            None => {
                if let Some(told) = told(&mut tx, workspace, room.id).await? {
                    requests::untell(&mut tx, workspace, told).await?;
                }
                sqlx::query(
                    "UPDATE rooms SET suggestion=NULL WHERE workspace_id=$1 AND id=$2 AND suggested=$3",
                )
                .bind(workspace)
                .bind(room.id)
                .bind(version)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
        }
        let op = if from.is_some() {
            "room.answer"
        } else {
            "room.say"
        };
        self.room_done(tx, &room, op, (room.host, session)).await?;
        Ok(n)
    }
    /// The workspace held still, for somebody without a session.
    async fn held(&self, workspace: Id) -> Result<Tx<'static>, ErrorCode> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        access::scope_tx(&mut tx, workspace, None).await?;
        sqlx::query("SELECT id FROM workspaces WHERE id=$1 FOR UPDATE")
            .bind(workspace)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        Ok(tx)
    }
    /// Keeps what the agent of the host would answer. Only the host reads it, and only
    /// [`Self::room_send`] lets it out. A new one takes the place of the last one.
    pub async fn room_suggest(
        &self,
        workspace: Id,
        link: Id,
        text: &str,
        place: &str,
    ) -> Result<(), ErrorCode> {
        let text = clean(text)?;
        let mut tx = self.held(workspace).await?;
        let (room, grant) = enter(&mut tx, workspace, link).await?.ok_or(NotFound)?;
        if grant.role.outside() {
            return Err(NotFound);
        }
        if room.suggestion.as_ref() == Some(&text) {
            return Ok(());
        }
        sqlx::query(
            "UPDATE rooms SET suggestion=$3,suggested=suggested+1 WHERE workspace_id=$1 AND id=$2",
        )
        .bind(workspace)
        .bind(room.id)
        .bind(&text)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let text = format!(
            "Your agent suggests an answer to “{}”. Read it: {place}",
            room.title
        );
        notice(&mut tx, workspace, &room, &text).await?;
        self.room_done(tx, &room, "room.suggest", (room.host, None))
            .await
    }
    /// The host sends the suggestion they read. `NotFound` if it is not there any more.
    pub async fn room_send(
        &self,
        p: Principal,
        id: Id,
        version: i32,
        once: Id,
        place: &str,
    ) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = open_one(&mut tx, &viewer, id).await?;
        tx.rollback().await.map_err(db)?;
        let text = room.suggestion.filter(|_| room.suggested == version);
        let text = text.ok_or(NotFound)?;
        let by = By::Host(p, id, Some(version));
        self.room_say(viewer.workspace, by, &text, Some(once), true, place)
            .await
            .map(|_| ())
    }
    pub async fn room_unsuggest(
        &self,
        p: Principal,
        id: Id,
        version: i32,
    ) -> Result<(), ErrorCode> {
        let (mut tx, viewer) = self.room_change(p).await?;
        let room = mine(&mut tx, &viewer, id).await?;
        sqlx::query(
            "UPDATE rooms SET suggestion=NULL WHERE workspace_id=$1 AND id=$2 AND suggested=$3",
        )
        .bind(viewer.workspace)
        .bind(id)
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let by = (viewer.actor, Some(viewer.connection));
        self.room_done(tx, &room, "room.unsuggest", by).await
    }
}
/// The card of a room.
async fn told(tx: &mut Tx<'_>, workspace: Id, room: Id) -> Result<Option<Id>, ErrorCode> {
    sqlx::query_scalar("SELECT notice_id FROM rooms WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(room)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}
/// Tells the host with a card. One is enough until they read it, and it never holds a word of what was written.
async fn notice(tx: &mut Tx<'_>, workspace: Id, room: &Room, text: &str) -> Result<(), ErrorCode> {
    if let Some(told) = told(tx, workspace, room.id).await?
        && requests::waits(tx, workspace, told).await?
    {
        return Ok(());
    }
    let issue = match room.about {
        About::Issue(id) => Some(id),
        About::Project(_) => None,
    };
    let text = format!("{text}{}", room.id);
    let card = requests::tell(tx, workspace, room.host, issue, &text).await?;
    sqlx::query("UPDATE rooms SET notice_id=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(workspace)
        .bind(room.id)
        .bind(card)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}
async fn scope(tx: &mut Tx<'_>) -> Result<Id, ErrorCode> {
    sqlx::query_scalar("SELECT zack_current_workspace()")
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}
/// The host's own room, while it is open.
async fn open_one(tx: &mut Tx<'_>, viewer: &Viewer, id: Id) -> Result<Room, ErrorCode> {
    let room = mine(tx, viewer, id).await?;
    if room.open { Ok(room) } else { Err(Expired) }
}
async fn link(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    room: &Room,
    role: Role,
    name: &str,
) -> Result<(), ErrorCode> {
    let made = sqlx::query(
        "INSERT INTO room_grants(workspace_id,room_id,role,name,given_by,until)
         SELECT $1,$2,$3,$4,$5,$6 WHERE $7>(SELECT count(*) FROM room_grants
           WHERE workspace_id=$1 AND room_id=$2 AND ended_at IS NULL)",
    )
    .bind(viewer.workspace)
    .bind(room.id)
    .bind(role.word())
    .bind(name.trim())
    .bind(viewer.actor)
    .bind(room.until)
    .bind(LINKS)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    if made.rows_affected() == 0 {
        return Err(TooLarge);
    }
    Ok(())
}
/// Ends what is over, so its files go, and puts the cards of everything that ended away. The sweep
/// calls it. Nobody got in since the minute it was over.
pub(crate) async fn expire(tx: &mut Tx<'_>, workspace: Id) -> Result<u32, ErrorCode> {
    let ended = sqlx::query(
        "UPDATE rooms SET ended_at=clock_timestamp() WHERE workspace_id=$1 AND ended_at IS NULL AND until<=clock_timestamp()",
    )
    .bind(workspace)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let cards: Vec<(Id, Id)> = sqlx::query_as(
        "SELECT id,notice_id FROM rooms WHERE workspace_id=$1 AND ended_at IS NOT NULL AND notice_id IS NOT NULL LIMIT 100",
    )
    .bind(workspace)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (room, card) in &cards {
        requests::untell(tx, workspace, *card).await?;
        sqlx::query("UPDATE rooms SET notice_id=NULL WHERE workspace_id=$1 AND id=$2")
            .bind(workspace)
            .bind(room)
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    let cards = u64::try_from(cards.len()).map_err(|_| Unavailable)?;
    u32::try_from(ended.rows_affected() + cards).map_err(|_| Unavailable)
}
