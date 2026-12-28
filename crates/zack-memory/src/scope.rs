//! Who is reading, object lookup and row visibility. A private object belongs to one
//! human: the owner of a page, the person behind the creator of an issue. Everything
//! derived from it inherits that audience.
use crate::{
    Tx,
    wire::{db, unword, word},
};
use zack_proto::*;

/// The caller as reads see it. Loaded in every operation, so a revoked connection
/// loses its private grant at once.
#[derive(Clone, Copy)]
pub(crate) struct Viewer {
    pub workspace: Id,
    pub actor: Id,
    pub connection: Id,
    /// The human whose private objects are readable: the caller, or the owner of an agent
    /// whose own live connection carries the `private` scope. Otherwise nil, which owns nothing.
    pub reader: Id,
    pub epoch: i64,
}
impl Viewer {
    pub async fn load(tx: &mut Tx<'_>, auth: AuthContext) -> Result<Self, ErrorCode> {
        let row: Option<(i64, Option<Id>)> = sqlx::query_as(
            "SELECT w.access_epoch,(SELECT CASE WHEN a.kind='human' THEN a.id ELSE o.id END FROM actors a
                LEFT JOIN actors o ON o.workspace_id=$1 AND o.id=a.owner_id AND o.enabled AND o.archived_at IS NULL
                    AND EXISTS (SELECT FROM connections c WHERE c.workspace_id=$1 AND c.id=$3 AND c.actor_id=a.id
                        AND c.revoked_at IS NULL AND c.archived_at IS NULL AND 'private'=ANY(c.scopes))
                WHERE a.workspace_id=$1 AND a.id=$2 AND a.enabled AND a.archived_at IS NULL)
             FROM workspaces w WHERE w.id=$1",
        )
        .bind(auth.workspace)
        .bind(auth.actor)
        .bind(auth.connection)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        let (epoch, reader) = row.ok_or(ErrorCode::NotFound)?;
        Ok(Self {
            workspace: auth.workspace,
            actor: auth.actor,
            connection: auth.connection,
            reader: reader.unwrap_or_default(),
            epoch,
        })
    }
    /// A private grant lets an agent read. Changing private knowledge stays with its owner.
    pub fn may_change(&self, private: bool) -> Result<(), ErrorCode> {
        if private && self.actor != self.reader {
            return Err(ErrorCode::Forbidden);
        }
        Ok(())
    }
}

/// `hidden(kind,id,ref)`: objects of workspace $1 that the human $2 must not learn about.
/// Nil hides everything private. A fact needs the audience it was recorded for, its page
/// and, transitively, its source. Stored references are canonical, so `ref` finds them.
/// Use with `WITH RECURSIVE`.
pub(crate) const HIDDEN: &str = r#"hidden(kind,id,ref) AS (
    SELECT 'page',p.id,'page:'||p.id FROM pages p WHERE p.workspace_id=$1 AND p.scope='private' AND p.owner_id<>$2
    UNION
    SELECT r.kind,r.id,r.kind||':'||r.id FROM issues i
        JOIN actors a ON a.workspace_id=$1 AND a.id=i.creator_id
        CROSS JOIN LATERAL (SELECT 'issue' AS kind,i.id UNION ALL
            SELECT 'comment',c.id FROM comments c WHERE c.workspace_id=$1 AND c.issue_id=i.id) r
        WHERE i.workspace_id=$1 AND i.scope='private' AND CASE WHEN a.kind='agent' THEN a.owner_id ELSE a.id END<>$2
    UNION
    SELECT 'fact',f.id,'fact:'||f.id FROM memory_facts f
        JOIN pages p ON p.workspace_id=$1 AND p.id=f.page_id
        WHERE f.workspace_id=$1 AND p.scope='private' AND p.owner_id<>$2
    UNION
    SELECT 'fact',f.id,'fact:'||f.id FROM memory_facts f
        WHERE f.workspace_id=$1 AND f.scope='private' AND f.owner_id<>$2
    UNION
    SELECT 'fact',f.id,'fact:'||f.id FROM memory_facts f
        JOIN hidden h ON h.ref=f.source_ref WHERE f.workspace_id=$1
)"#;

/// `objects`: the live, current form of every referencable object in workspace $1.
/// `at` dates the content for readers, `changed_at` dates the revision.
/// Tombstoned pages and their facts do not exist here.
pub(crate) const OBJECTS: &str = r#"objects(kind,id,rev,title,body,at,changed_at,project_id,archived,source_ref,valid_from,valid_until) AS (
    SELECT 'page',p.id,p.rev,p.title,p.markdown,p.updated_at,p.updated_at,p.project_id,false,NULL::text,NULL::timestamptz,NULL::timestamptz
        FROM pages p WHERE p.workspace_id=$1 AND p.archived_at IS NULL
    UNION ALL
    SELECT 'fact',f.id,f.rev,p.title,f.text,f.valid_from,f.updated_at,p.project_id,false,f.source_ref,f.valid_from,f.valid_until
        FROM memory_facts f JOIN pages p ON p.workspace_id=$1 AND p.id=f.page_id
        WHERE f.workspace_id=$1 AND f.archived_at IS NULL AND p.archived_at IS NULL
    UNION ALL
    SELECT 'issue',i.id,i.rev,i.title,concat_ws(E'\n',i.body,i.stand->>'goal',i.stand->>'done',i.stand->>'next',i.stand->>'where',i.stand->>'open'),
        i.updated_at,i.updated_at,i.project_id,i.archived_at IS NOT NULL,NULL,NULL,NULL FROM issues i WHERE i.workspace_id=$1
    UNION ALL
    SELECT 'project',j.id,j.rev,j.name,concat_ws(E'\n',j.slug,j.goal),j.updated_at,j.updated_at,j.id,j.archived_at IS NOT NULL,NULL,NULL,NULL
        FROM projects j WHERE j.workspace_id=$1
    UNION ALL
    SELECT 'actor',a.id,a.rev,a.name,a.handle,a.updated_at,a.updated_at,NULL,a.archived_at IS NOT NULL,NULL,NULL,NULL
        FROM actors a WHERE a.workspace_id=$1
    UNION ALL
    SELECT 'comment',c.id,c.rev,i.title,c.body,c.created_at,c.updated_at,i.project_id,c.archived_at IS NOT NULL OR i.archived_at IS NOT NULL,NULL,NULL,NULL
        FROM comments c JOIN issues i ON i.workspace_id=$1 AND i.id=c.issue_id WHERE c.workspace_id=$1
)"#;

pub(crate) struct Object {
    pub kind: EntityKind,
    pub id: Id,
    pub rev: i64,
    pub title: String,
    pub body: String,
    pub changed_at: Time,
}
impl Object {
    pub fn canonical(&self) -> Ref {
        object_ref(&word(self.kind), self.id)
    }
}
pub(crate) fn object_ref(kind: &str, id: Id) -> Ref {
    Ref::Object {
        kind: kind.into(),
        id,
    }
}

/// Finds a page by a current or historical name the reader may know. A shared name wins
/// over a private one, so it means the same page to everyone.
async fn page_by_slug(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    slug: &str,
) -> Result<Option<Id>, ErrorCode> {
    let found: Option<Id> = sqlx::query_scalar(
        "SELECT a.page_id FROM page_aliases a JOIN pages p ON p.workspace_id=$1 AND p.id=a.page_id
         WHERE a.workspace_id=$1 AND a.slug=$2 AND p.archived_at IS NULL
         AND (a.scope='workspace' OR a.owner_id=$3) AND (p.scope='workspace' OR p.owner_id=$3)
         ORDER BY a.scope='workspace' DESC LIMIT 1",
    )
    .bind(viewer.workspace)
    .bind(slug)
    .bind(viewer.reader)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    Ok(found.or_else(|| slug.parse().ok()))
}

/// Resolves a reference the viewer may see. Hidden and missing are both `NotFound`.
pub(crate) async fn resolve(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    reference: &Ref,
) -> Result<Object, ErrorCode> {
    let (kind, id) = match reference {
        Ref::Issue(number) => {
            let id =
                sqlx::query_scalar("SELECT id FROM issues WHERE workspace_id=$1 AND number=$2")
                    .bind(viewer.workspace)
                    .bind(i64::from(*number))
                    .fetch_optional(&mut **tx)
                    .await
                    .map_err(db)?;
            ("issue".to_owned(), id)
        }
        Ref::Wiki(slug) => ("page".to_owned(), page_by_slug(tx, viewer, slug).await?),
        Ref::Object { kind, id } => (kind.clone(), Some(*id)),
    };
    if kind == "page" {
        let (id,rev,title,body,changed_at)=sqlx::query_as("SELECT id,rev,title,markdown,updated_at FROM pages
            WHERE workspace_id=$1 AND id=$2 AND archived_at IS NULL AND (scope='workspace' OR owner_id=$3)")
            .bind(viewer.workspace).bind(id).bind(viewer.reader).fetch_optional(&mut **tx).await.map_err(db)?.ok_or(ErrorCode::NotFound)?;
        return Ok(Object {
            kind: EntityKind::Page,
            id,
            rev,
            title,
            body,
            changed_at,
        });
    }
    let row: Option<(i64, String, String, Time)> = sqlx::query_as(&format!(
        "WITH RECURSIVE {HIDDEN}, {OBJECTS}
         SELECT o.rev,o.title,coalesce(o.body,''),o.changed_at FROM objects o WHERE o.kind=$3 AND o.id=$4
         AND NOT EXISTS (SELECT FROM hidden h WHERE h.kind=o.kind AND h.id=o.id)"
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(&kind)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let ((rev, title, body, changed_at), id) = row.zip(id).ok_or(ErrorCode::NotFound)?;
    Ok(Object {
        kind: unword(kind)?,
        id,
        rev,
        title,
        body,
        changed_at,
    })
}

/// True when some workspace members cannot see the object.
pub(crate) async fn is_private(
    tx: &mut Tx<'_>,
    workspace: Id,
    object: &Object,
) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(&format!(
        "WITH RECURSIVE {HIDDEN} SELECT EXISTS (SELECT FROM hidden WHERE kind=$3 AND id=$4)"
    ))
    .bind(workspace)
    .bind(Id::nil())
    .bind(word(object.kind))
    .bind(object.id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

pub(crate) struct Caller {
    pub kind: ActorKind,
    pub owner: Option<Id>,
}
pub(crate) async fn caller(tx: &mut Tx<'_>, viewer: &Viewer) -> Result<Caller, ErrorCode> {
    let row: Option<(String, Option<Id>)> = sqlx::query_as(
        "SELECT kind,owner_id FROM actors WHERE workspace_id=$1 AND id=$2 AND enabled AND archived_at IS NULL",
    )
    .bind(viewer.workspace)
    .bind(viewer.actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let (kind, owner) = row.ok_or(ErrorCode::Forbidden)?;
    Ok(Caller {
        kind: unword(kind)?,
        owner,
    })
}
