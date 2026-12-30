//! What somebody asks a person to open for them, all of it on one card.
use super::{Give, give_pass, pass};
use crate::access::{Viewer, Why, because, db};
use crate::{Tx, services, shelves};
use chrono::{TimeDelta, Utc};
use zack_proto::{ErrorCode::*, *};

/// How long a folder stays open when nobody says otherwise, and at most.
const DAY: u32 = 24 * 60;
const LONGEST: u32 = 31 * DAY;

/// How long access lasts that an agent asked for without an issue.
pub const WEEK: TimeDelta = TimeDelta::days(7);
/// When access ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends<'a> {
    /// When a person ends it.
    Never,
    After(TimeDelta),
    /// When the issue with this number is closed.
    Issue(&'a str),
}
/// What a person reads before they say yes. It is kept with what they gave.
pub fn says(who: &str, name: &str, level: Level, ends: Ends<'_>) -> String {
    let what = match level {
        Level::Ask => format!("{who} may ask for {name}"),
        Level::Look => format!("{who} may look at everything in {name}, and change nothing"),
        Level::Work => format!(
            "{who} may change things in {name}. Whatever could delete something asks a person first, each time"
        ),
    };
    match ends {
        Ends::Never => format!("{what}. It stays until a person ends it."),
        Ends::After(time) if time.num_hours() < 48 => {
            format!("{what}. It ends after {} hours.", time.num_hours())
        }
        Ends::After(time) => format!("{what}. It ends after {} days.", time.num_days()),
        Ends::Issue(number) => format!("{what}. It ends when {number} is closed."),
    }
}
/// The sentences for a card.
pub async fn sentences(
    tx: &mut Tx<'_>,
    workspace: Id,
    requester: Id,
    issue: Option<Id>,
    open: &[Opens],
) -> Result<Vec<String>, ErrorCode> {
    if open.is_empty() {
        return Ok(vec![]);
    }
    let (name, human, number): (String, bool, Option<String>) = sqlx::query_as(
        "SELECT name,kind='human',(SELECT CASE WHEN scope='workspace' THEN zack_issue_key(issues) ELSE 'Z-'||number END FROM issues WHERE workspace_id=$1 AND id=$3)
         FROM actors WHERE workspace_id=$1 AND id=$2",
    )
    .bind(workspace)
    .bind(requester)
    .bind(issue)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let who = if human {
        format!("{name} and their agents")
    } else {
        name
    };
    let ends = number.as_deref().map_or(Ends::After(WEEK), Ends::Issue);
    let all = open.iter();
    Ok(all
        .map(|one| match one.kind {
            PassKind::Shelf => {
                format!("{who} may read what you pick in the folder {}.", one.name)
            }
            _ => says(&who, &one.name, one.level, ends),
        })
        .collect())
}
/// What a person agrees to when others may ask for a folder.
pub fn may_ask(who: &str, folder: &str) -> String {
    let folder = format!("the folder {folder}");
    says(who, &folder, Level::Ask, Ends::Never)
}
/// What a person agrees to for a folder. `what` is the names of the parts, or nothing for all of it.
pub fn reads(who: &str, folder: &str, what: &[&str], until: Option<Time>) -> String {
    let what = match what {
        [] => format!("everything in the folder {folder}, also what is put there later"),
        names => {
            let mut all: String = names.join(", ").chars().take(1500).collect();
            if all.len() < names.join(", ").len() {
                all.push('…');
            }
            format!("{all} in the folder {folder}")
        }
    };
    match until {
        Some(until) => format!("{who} may read {what}, until {}.", moment(until)),
        None => format!("{who} may read {what}."),
    }
}
fn moment(at: Time) -> String {
    at.format("%b %-d, %H:%M UTC").to_string()
}

/// Only what the caller may ask for has a name here, and `to` has to be somebody who can give it.
pub(crate) async fn asked(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    to: Id,
    wants: &[Want],
) -> Result<Vec<Opens>, ErrorCode> {
    let mut open: Vec<Opens> = vec![];
    for want in wants {
        if want.level == Level::Ask {
            return Err(InvalidInput);
        }
        let (id, name, changes) = match want.kind {
            PassKind::Service => {
                services::named(tx, viewer.workspace, viewer.actor, &want.name).await?
            }
            // Nothing in a folder is ever changed from here.
            PassKind::Shelf => {
                let held = shelves::held(tx, viewer.workspace, viewer.actor).await?;
                let found = shelves::named(&held, &want.name);
                if let Some(found) = found {
                    // A yes needs it too, and nobody is asked for what cannot be given.
                    let object = found.shelf.object();
                    pass(tx, viewer.workspace, viewer.actor, object, Level::Ask).await?;
                }
                found.map(|held| (held.shelf.id, held.shelf.name.clone(), false))
            }
            // The other kinds follow with their modules.
            _ => return Err(InvalidInput),
        }
        .ok_or(NotFound)?;
        if open.iter().all(|one| one.id != id) {
            open.push(Opens {
                kind: want.kind,
                id,
                name,
                // Nobody has to agree to more than there is.
                level: if changes { want.level } else { Level::Look },
            });
        }
    }
    for one in &open {
        if !gives(tx, viewer.workspace, to, one).await? {
            because(Why::Giver);
            return Err(Forbidden);
        }
    }
    Ok(open)
}
/// Whether this person decides about it.
async fn gives(tx: &mut Tx<'_>, workspace: Id, person: Id, one: &Opens) -> Result<bool, ErrorCode> {
    match one.kind {
        PassKind::Shelf => {
            let shelf = shelves::one(tx, workspace, one.id).await?;
            Ok(shelf.is_some_and(|shelf| shelf.owner == person))
        }
        _ => runs(tx, workspace, person).await,
    }
}
/// Services belong to everybody here, so owners and admins decide about them.
async fn runs(tx: &mut Tx<'_>, workspace: Id, person: Id) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM actors WHERE workspace_id=$1 AND id=$2 AND kind='human'
           AND role IN ('owner','admin') AND enabled AND archived_at IS NULL)",
    )
    .bind(workspace)
    .bind(person)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

/// The person said yes in the browser. All of it opens, or nothing does. This is what the requester reads.
pub(crate) async fn opened(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    requester: Id,
    issue: Option<Id>,
    open: &[Opens],
    (parts, minutes): (&[Part], Option<u32>),
) -> Result<String, ErrorCode> {
    if open.is_empty() {
        return Err(InvalidTransition);
    }
    for one in open {
        if !gives(tx, viewer.workspace, viewer.actor, one).await? {
            return Err(Forbidden);
        }
    }
    let minutes = minutes.unwrap_or(DAY);
    let ours = |part: &Part| {
        let of = |one: &Opens| one.kind == PassKind::Shelf && one.id == part.id;
        open.iter().any(of)
    };
    if !(1..=LONGEST).contains(&minutes) || !parts.iter().all(ours) {
        return Err(InvalidInput);
    }
    let until = crate::access::now(tx).await? + TimeDelta::minutes(minutes.into());
    let (human, who): (bool, String) =
        sqlx::query_as("SELECT kind='human',name FROM actors WHERE workspace_id=$1 AND id=$2")
            .bind(viewer.workspace)
            .bind(requester)
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
    let to = if human {
        PassTo::Person(requester)
    } else {
        PassTo::Agent(requester)
    };
    let told = sentences(tx, viewer.workspace, requester, issue, open).await?;
    let mut names = vec![];
    for (one, decision) in open.iter().zip(&told) {
        let object = PassObject {
            kind: one.kind,
            id: one.id,
        };
        // It may be gone since they asked, and with it the right to ask for it.
        pass(tx, viewer.workspace, requester, object, Level::Ask).await?;
        let give = Give {
            object,
            scope: None,
            to,
            level: one.level,
            until: issue.is_none().then(|| Utc::now() + WEEK),
            issue,
            parent: None,
            decision,
        };
        if one.kind != PassKind::Shelf {
            give_pass(tx, viewer.workspace, viewer.actor, give).await?;
            names.push(one.name.clone());
            continue;
        }
        let mut picked: Vec<&Part> = parts.iter().filter(|part| part.id == one.id).collect();
        // Nobody opens a whole folder by leaving something out.
        if picked.is_empty() {
            return Err(InvalidInput);
        }
        if let Some(&whole) = picked.iter().find(|part| part.scope.is_none()) {
            picked = vec![whole];
        }
        for part in picked {
            let name = part.name.as_deref().unwrap_or("a file");
            let what: &[&str] = if part.scope.is_none() { &[] } else { &[name] };
            let give = Give {
                scope: part.scope.as_deref(),
                until: Some(until),
                decision: &reads(&who, &one.name, what, Some(until)),
                ..give
            };
            give_pass(tx, viewer.workspace, viewer.actor, give).await?;
            names.push(match part.scope {
                None => format!("all of {}", one.name),
                Some(_) => format!("{name} in {}", one.name),
            });
        }
    }
    let mut text = format!("Yes, open to you now: {}.", names.join(", "));
    if open.iter().any(|one| one.kind == PassKind::Shelf) {
        text = text.chars().take(3500).collect();
        text += &format!(
            " Folders until {}. file.find lists what you may read.",
            moment(until)
        );
    }
    Ok(text)
}
