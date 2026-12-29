//! Which customers a record may name. A shared record never points at a private one, so whoever
//! sees a record sees everything it names, and nothing has to be hidden when it is read.
use crate::access::{
    Get, Viewer, accountable, because, db, json, object, person, refuse, standing_sql, wrong,
};
use crate::contacts::some;
use crate::sync::{Audience, Frame};
use crate::{Tx, human_of, issue_live, issue_visible, rights};
use sqlx::Row;
use std::collections::HashMap;
use zack_proto::{ErrorCode::*, crm_fields, *};

/// The kinds that have an audience of their own, with their tables.
pub(crate) const KINDS: [(&str, &str); 3] = [
    ("contact", "contacts"),
    ("company", "companies"),
    ("deal", "deals"),
];

/// Everybody, or the human behind whoever created a private record.
pub(crate) async fn circle(
    tx: &mut Tx<'_>,
    workspace: Id,
    scope: Scope,
    creator: Id,
) -> Result<Audience, ErrorCode> {
    Ok(match scope {
        Scope::Workspace => Audience::workspace(),
        Scope::Private => {
            let owner = accountable(tx, workspace, creator).await?;
            Audience::private(owner, owner)
        }
    })
}
/// Whoever sees all of these.
pub(crate) async fn audience(
    tx: &mut Tx<'_>,
    workspace: Id,
    about: &About,
) -> Result<Audience, ErrorCode> {
    let owners: Vec<Id> = sqlx::query_scalar(concat!(
        "SELECT ",
        human_of!("k.workspace_id", "k.creator_id"),
        " FROM contacts k WHERE k.workspace_id=$1 AND k.scope='private' AND k.id=ANY($2)
         UNION SELECT ",
        human_of!("c.workspace_id", "c.creator_id"),
        " FROM companies c WHERE c.workspace_id=$1 AND c.scope='private' AND c.id=ANY($3)
         UNION SELECT ",
        human_of!("d.workspace_id", "d.creator_id"),
        " FROM deals d WHERE d.workspace_id=$1 AND d.scope='private' AND d.id=ANY($4)"
    ))
    .bind(workspace)
    .bind(about.contacts())
    .bind(about.companies())
    .bind(about.deals())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(match owners[..] {
        [] => Audience::workspace(),
        [owner] => Audience::private(owner, owner),
        _ => Audience::default(),
    })
}

/// Whether a record with this audience may name all of `about`. Call it when the links are new, when
/// a private record becomes a shared one, and when an archived one comes back.
///
/// Every id has to be there for the writer, `field` says where a wrong one was. With `None` as the
/// scope the record has no audience of its own, like a note, and takes the one of what it names.
pub(crate) async fn fits(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    scope: Option<Scope>,
    about: &About,
    field: &'static str,
) -> Result<(), ErrorCode> {
    let named = [about.contacts(), about.companies(), about.deals()];
    for ((kind, table), ids) in KINDS.into_iter().zip(named) {
        if ids.is_empty() {
            continue;
        }
        let open = standing_sql("r.kind", "r.id");
        let rows = sqlx::query(&format!(
            "SELECT k.name,k.scope='private' AS private FROM (SELECT $5::text AS kind,id FROM unnest($6::uuid[]) id) r
             JOIN {table} k ON k.workspace_id=$1 AND k.id=r.id WHERE {open}<2 ORDER BY k.name,k.id"
        ))
        .bind(viewer.workspace)
        .bind(viewer.actor)
        .bind(viewer.owner)
        .bind(viewer.delegated)
        .bind(kind)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        if rows.len() != ids.len() {
            return Err(wrong(field));
        }
        let private = rows.iter().find(|r| r.get("private"));
        if let Some(row) = private.filter(|_| scope == Some(Scope::Workspace)) {
            return Err(refuse(
                InvalidTransition,
                format!(
                    "The {kind} {} is private, and a shared record cannot point at it.",
                    row.get::<&str, _>("name")
                ),
                "Share it first, or keep this record private as well.",
            ));
        }
    }
    Ok(())
}

/// What of `about` a record with this audience may still name, for one that comes back.
pub(crate) async fn fitting(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    scope: Option<Scope>,
    about: &About,
) -> Result<About, ErrorCode> {
    let mut left = [vec![], vec![], vec![]];
    let named = [about.contacts(), about.companies(), about.deals()];
    for (n, ((kind, _), ids)) in KINDS.into_iter().zip(named).enumerate() {
        for id in ids {
            let one = |of: &str| (of == kind).then(|| vec![*id]);
            let one = About {
                contacts: one("contact"),
                companies: one("company"),
                deals: one("deal"),
            };
            match fits(tx, viewer, scope, &one, "about").await {
                Ok(()) => left[n].push(*id),
                Err(Unavailable) => return Err(Unavailable),
                Err(_) => because(None),
            }
        }
    }
    let [contacts, companies, deals] = left.map(some);
    Ok(About {
        contacts,
        companies,
        deals,
    })
}

/// The customers that the rules of a view name.
pub(crate) fn ruled(rules: &Rules) -> About {
    use crm_fields::{Holds, Points};
    const ALL: [CrmKind; 4] = [
        CrmKind::Contact,
        CrmKind::Company,
        CrmKind::Deal,
        CrmKind::Task,
    ];
    fn ids(value: &RuleValue, to: &mut Vec<Id>) {
        match value {
            RuleValue::Text(id) => to.extend(id.parse::<Id>().ok()),
            RuleValue::Many(all) => all.iter().for_each(|v| ids(v, to)),
            _ => {}
        }
    }
    let [mut contacts, mut companies, mut deals] = [vec![], vec![], vec![]];
    for rule in rules.any.iter().flat_map(|g| &g.all) {
        // A name points at the same kind of record wherever it is a field.
        let found = ALL
            .into_iter()
            .find_map(|of| crm_fields::find(of, &rule.field, &[]));
        let to = match found.map(|f| f.holds()) {
            Some(Holds::One(Points::Contact) | Holds::Many(Points::Contact)) => &mut contacts,
            Some(Holds::One(Points::Company) | Holds::Many(Points::Company)) => &mut companies,
            Some(Holds::One(Points::Deal) | Holds::Many(Points::Deal)) => &mut deals,
            _ => continue,
        };
        rule.value.iter().for_each(|v| ids(v, to));
    }
    let once = |mut all: Vec<Id>| {
        all.sort_unstable();
        all.dedup();
        some(all)
    };
    About {
        contacts: once(contacts),
        companies: once(companies),
        deals: once(deals),
    }
}

/// Refuses to make a record private while shared ones point at it. Everybody sees those, so the
/// answer can name the first one. Archived tasks lose the link instead, see [`loosen`].
pub(crate) async fn unnamed(
    tx: &mut Tx<'_>,
    workspace: Id,
    kind: &str,
    id: Id,
) -> Result<(), ErrorCode> {
    // An issue that was withdrawn and a view that was archived are checked again when they come back.
    let by: Option<(String, Id, String)> = sqlx::query_as(
        "SELECT 'contact',id,name FROM contacts WHERE $2='company' AND workspace_id=$1 AND scope='workspace' AND companies @> ARRAY[$3::uuid]
         UNION ALL SELECT 'company',id,name FROM companies WHERE $2='company' AND workspace_id=$1 AND scope='workspace' AND parent_id=$3
         UNION ALL SELECT 'deal',id,name FROM deals WHERE workspace_id=$1 AND scope='workspace'
           AND ($2='company' AND companies @> ARRAY[$3] OR $2='contact' AND contacts @> ARRAY[$3])
         UNION ALL SELECT 'issue',id,title FROM issues WHERE workspace_id=$1 AND scope='workspace' AND NOT withdrawn AND archived_at IS NULL
           AND ($2='company' AND about_companies @> ARRAY[$3] OR $2='contact' AND about_contacts @> ARRAY[$3]
             OR $2='deal' AND about_deals @> ARRAY[$3])
         UNION ALL SELECT 'crm_view',id,name FROM crm_views WHERE workspace_id=$1 AND visibility='workspace' AND archived_at IS NULL
           AND position($3::text IN rules::text)>0
         LIMIT 1",
    )
    .bind(workspace)
    .bind(kind)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    match by {
        None => Ok(()),
        Some((of, by, name)) => Err(refuse(
            InvalidTransition,
            format!(
                "This {kind} cannot be private, because the shared {} {name} ({}) points at it.",
                of.trim_start_matches("crm_"),
                object(&of, by)
            ),
            "Take the link away there first, or keep this record shared.",
        )),
    }
}

/// Takes a record that went private off the shared tasks that are archived. Nobody works with them,
/// and an archived one cannot be edited, so nobody could take the link away there. Only `audience`,
/// who still sees the record, reads the line about it in the history of the task. Nobody changed the
/// task, so its revision stays.
pub(crate) async fn loosen(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    kind: &str,
    id: Id,
    audience: &Audience,
) -> Result<(), ErrorCode> {
    let Some((_, table)) = KINDS.into_iter().find(|(k, _)| *k == kind) else {
        return Err(Unavailable);
    };
    let rows = sqlx::query(&format!(
        "UPDATE issues SET about_{table}=array_remove(about_{table},$2)
         WHERE workspace_id=$1 AND scope='workspace' AND archived_at IS NOT NULL AND NOT withdrawn
           AND about_{table}<>'{{}}' AND about_{table} @> ARRAY[$2::uuid]
         RETURNING id,rev,about_contacts,about_companies,about_deals"
    ))
    .bind(workspace)
    .bind(id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for row in &rows {
        let issue: Id = row.get("id");
        let left = About {
            contacts: some(row.get("about_contacts")),
            companies: some(row.get("about_companies")),
            deals: some(row.get("about_deals")),
        };
        let mut before = left.clone();
        let list = match kind {
            "contact" => &mut before.contacts,
            "company" => &mut before.companies,
            _ => &mut before.deals,
        };
        list.get_or_insert_default().push(id);
        let change = Change {
            subject: object("issue", issue),
            field: "about".into(),
            before: Some(json(&before)?),
            after: (left != About::default())
                .then(|| json(&left))
                .transpose()?,
        };
        let subjects = vec![object("issue", issue)];
        frame.event(
            "issue.update",
            subjects,
            vec![change],
            false,
            audience.clone(),
        );
        frame.follow("issue", issue, row.rev_of("rev")?, Audience::workspace());
    }
    Ok(())
}

/// Whose a contact, a company or a deal is, and who sees it.
#[derive(Clone, Copy)]
pub(crate) struct Whose {
    pub scope: Scope,
    pub creator: Id,
    pub owner: Option<Id>,
}
/// Whether this caller may leave the record like this. Everybody works on what is shared, an agent
/// not on what somebody else looks after, and only the person it belongs to takes it private or
/// publishes it. Answers whether the audience is a new one.
pub(crate) async fn settle(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    old: Option<Whose>,
    new: Whose,
) -> Result<bool, ErrorCode> {
    let workspace = viewer.workspace;
    let turned = old.is_none_or(|o| o.scope != new.scope);
    if let Some(old) = old {
        if !rights::keeps(tx, viewer, old.owner).await? {
            return Err(Forbidden);
        }
        if turned {
            let owner = accountable(tx, workspace, old.creator).await?;
            if !viewer.decides_audience(owner) {
                return Err(Forbidden);
            }
        }
    }
    let private = new.scope == Scope::Private;
    // An agent that reads nothing private would lock itself out of what it wrote.
    if turned && private && !viewer.delegated {
        return Err(Forbidden);
    }
    if let Some(owner) = new.owner {
        let given = old.and_then(|o| o.owner) != Some(owner);
        if given {
            let found = person(tx, workspace, owner).await;
            found.map_err(|_| wrong("owner"))?;
        }
        // Nobody looks after a record that is hidden from them.
        if private
            && (given || turned)
            && accountable(tx, workspace, owner).await?
                != accountable(tx, workspace, new.creator).await?
        {
            return Err(refuse(
                InvalidTransition,
                "A private record can only be looked after by the person it belongs to.".into(),
                "Share it, or leave out the owner.",
            ));
        }
    }
    Ok(turned)
}
/// The labels that a save adds have to be there. One that was taken away since stands in nobody's way.
pub(crate) async fn labelled(
    tx: &mut Tx<'_>,
    workspace: Id,
    old: Option<&Vec<Id>>,
    new: &Option<Vec<Id>>,
) -> Result<(), ErrorCode> {
    let added = new.iter().flatten();
    let added: Vec<Id> = added
        .filter(|id| !old.is_some_and(|o| o.contains(id)))
        .copied()
        .collect();
    let found = crate::projects::labels(tx, workspace, &added).await?;
    if found.len() == added.len() {
        Ok(())
    } else {
        Err(wrong("labels"))
    }
}

/// The open issue about each of these records that is due first, among those that the viewer sees.
/// One without a day comes last.
pub(crate) async fn next_tasks(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    ids: &[Id],
) -> Result<HashMap<Id, NextTask>, ErrorCode> {
    let Some((_, table)) = KINDS.into_iter().find(|(k, _)| *k == kind) else {
        return Err(Unavailable);
    };
    let rows = sqlx::query(&format!(
        "SELECT DISTINCT ON (o.id) o.id AS about,i.id,i.title,i.task,i.due_on,i.due_time,i.assignee_id
         FROM issues i CROSS JOIN LATERAL unnest(i.about_{table}) o(id)
         WHERE i.workspace_id=$1 AND i.about_{table}<>'{{}}' AND i.about_{table} && $5 AND o.id=ANY($5)
           AND i.status NOT IN ('done','canceled') AND {} AND {}
         ORDER BY o.id,i.due_on NULLS LAST,i.due_time NULLS LAST,i.number",
        issue_live!(),
        issue_visible!()
    ))
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .bind(viewer.owner)
    .bind(viewer.delegated)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let task = |row: &sqlx::postgres::PgRow| {
        let task = NextTask {
            id: row.get("id"),
            title: row.get("title"),
            task: row.maybe("task")?,
            due_on: row.get("due_on"),
            due_time: row.get("due_time"),
            assignee: row.get("assignee_id"),
        };
        Ok((row.get("about"), task))
    };
    rows.iter().map(task).collect()
}
