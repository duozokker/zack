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

/// The end of a draft, a suggestion or a backlog issue in the workspace `$1` that has time until
/// `$until`. While nothing expires there it is `zack_proto::parts::NEVER`, so whatever compares an end
/// with now, such as the sweep, needs to know nothing about it.
#[macro_export]
macro_rules! ends_at {
    ($until:literal) => {
        concat!(
            "(CASE WHEN EXISTS(SELECT FROM workspace_parts WHERE workspace_id=$1 AND 'expiry'=ANY(off))
               THEN '9999-12-31T23:59:59Z'::timestamptz ELSE ",
            $until,
            " END)"
        )
    };
}

/// Whether somebody takes part in the request `$r`: they asked, were asked or picked it up, or it is
/// still open to everybody with the tag they carry. The issue it hangs on changes nothing about that.
/// `$actor` is the caller, `$reader` the human whose private records the caller reads, or null.
#[macro_export]
macro_rules! takes_part {
    ($r:literal,$actor:literal,$reader:literal) => {
        concat!(
            "coalesce(",
            $actor,
            " IN (",
            $r,
            ".requester_id,",
            $r,
            ".target_id,",
            $r,
            ".claimed_by),false)
          OR coalesce(",
            $r,
            ".state='open' AND ",
            $r,
            ".target_id IS NULL AND ",
            $r,
            ".body->>'capability' IN
               (SELECT unnest(capabilities) FROM actors WHERE workspace_id=$1 AND id=",
            $actor,
            "),false)
          OR EXISTS(SELECT FROM actors _t WHERE _t.workspace_id=$1 AND ",
            $reader,
            " IN (_t.id,_t.owner_id)
               AND _t.id IN (",
            $r,
            ".requester_id,",
            $r,
            ".target_id,",
            $r,
            ".claimed_by))"
        )
    };
}
/// Two verdicts about one record: whether it is closed to the reader, and whether it was taken away.
macro_rules! level {
    ($closed:expr, $gone:expr) => {
        concat!(
            "CASE WHEN ",
            $closed,
            " THEN 2 WHEN ",
            $gone,
            " THEN 1 ELSE 0 END"
        )
    };
}
/// The same for a record that belongs to the human behind whoever created it.
macro_rules! made_level {
    ($alias:literal) => {
        level!(
            concat!(
                $alias,
                ".scope='private' AND (SELECT CASE WHEN _a.kind='agent' THEN _a.owner_id ELSE _a.id END FROM actors _a
                    WHERE _a.workspace_id=$1 AND _a.id=",
                $alias,
                ".creator_id) IS DISTINCT FROM {reader}"
            ),
            concat!($alias, ".archived_at IS NOT NULL")
        )
    };
}
/// Whether the caller is a person who runs the workspace.
macro_rules! runs_it {
    () => {
        "EXISTS(SELECT FROM actors _a WHERE _a.workspace_id=$1 AND _a.id={actor} AND _a.kind='human'
            AND _a.role IN ('owner','admin') AND _a.enabled AND _a.archived_at IS NULL)"
    };
}
/// The verdict on one record by itself, without what a fact was taken from. Every kind that can be
/// named is here. An unknown one yields null, and so does a record without a row.
const OWN: &str = concat!(
    "CASE {kind}
    WHEN 'page' THEN (SELECT ",
    level!(
        "_p.scope='private' AND _p.owner_id IS DISTINCT FROM {reader}",
        "_p.archived_at IS NOT NULL"
    ),
    " FROM pages _p WHERE _p.workspace_id=$1 AND _p.id={id})
    WHEN 'fact' THEN (SELECT greatest(",
    level!(
        "_p.scope='private' AND _p.owner_id IS DISTINCT FROM {reader}",
        "_p.archived_at IS NOT NULL"
    ),
    ",",
    level!(
        "_f.scope='private' AND _f.owner_id IS DISTINCT FROM {reader}",
        "_f.archived_at IS NOT NULL"
    ),
    ") FROM memory_facts _f JOIN pages _p ON _p.workspace_id=$1 AND _p.id=_f.page_id WHERE _f.workspace_id=$1 AND _f.id={id})
    WHEN 'issue' THEN (SELECT ",
    made_level!("_i"),
    " FROM issues _i WHERE _i.workspace_id=$1 AND _i.id={id})
    WHEN 'comment' THEN (SELECT greatest(",
    made_level!("_i"),
    ",(_c.archived_at IS NOT NULL)::int) FROM comments _c JOIN issues _i ON _i.workspace_id=$1 AND _i.id=_c.issue_id
        WHERE _c.workspace_id=$1 AND _c.id={id})
    WHEN 'pr_link' THEN (SELECT greatest(",
    made_level!("_i"),
    ",(_c.archived_at IS NOT NULL)::int) FROM pr_links _c JOIN issues _i ON _i.workspace_id=$1 AND _i.id=_c.issue_id
        WHERE _c.workspace_id=$1 AND _c.id={id})
    WHEN 'issue_relation' THEN (SELECT max(",
    made_level!("_i"),
    ") FROM issue_relations _c JOIN issues _i ON _i.workspace_id=$1 AND _i.id IN (_c.from_id,_c.to_id)
        WHERE _c.workspace_id=$1 AND _c.id={id})
    WHEN 'request' THEN (SELECT greatest(coalesce((SELECT ",
    made_level!("_i"),
    " FROM issues _i WHERE _i.workspace_id=$1 AND _i.id=_r.issue_id),0),(_r.archived_at IS NOT NULL)::int,
        CASE WHEN ",
    takes_part!("_r", "{actor}", "{reader}"),
    " OR EXISTS(SELECT FROM key_batches _b JOIN actors _a ON _a.workspace_id=$1 AND _a.id=_b.target_actor_id
            WHERE _b.workspace_id=$1 AND _b.id=_r.id AND (_a.id={actor} OR {reader} IN (_a.id,_a.owner_id)))
          THEN 0 ELSE 2 END)
        FROM requests _r WHERE _r.workspace_id=$1 AND _r.id={id})
    WHEN 'contact' THEN (SELECT ",
    made_level!("_k"),
    " FROM contacts _k WHERE _k.workspace_id=$1 AND _k.id={id})
    WHEN 'company' THEN (SELECT ",
    made_level!("_k"),
    " FROM companies _k WHERE _k.workspace_id=$1 AND _k.id={id})
    WHEN 'deal' THEN (SELECT ",
    made_level!("_k"),
    " FROM deals _k WHERE _k.workspace_id=$1 AND _k.id={id})
    WHEN 'crm_pipeline' THEN (SELECT (archived_at IS NOT NULL)::int FROM crm_pipelines WHERE workspace_id=$1 AND id={id})
    WHEN 'crm_field' THEN (SELECT (archived_at IS NOT NULL)::int FROM crm_fields WHERE workspace_id=$1 AND id={id})
    WHEN 'crm_settings' THEN (SELECT 0 FROM crm_settings WHERE workspace_id=$1 AND id={id})
    WHEN 'contact_note' THEN (SELECT CASE WHEN coalesce(_on.worst,2)=2 THEN 2 WHEN _c.archived_at IS NOT NULL OR _on.best=1 THEN 1 ELSE 0 END
        FROM contact_notes _c CROSS JOIN LATERAL (SELECT max(_each.level) AS worst,min(_each.level) AS best FROM (
            SELECT ",
    made_level!("_k"),
    " AS level FROM contacts _k WHERE _k.workspace_id=$1 AND _k.id=ANY(_c.contacts)
            UNION ALL SELECT ",
    made_level!("_k"),
    " FROM companies _k WHERE _k.workspace_id=$1 AND _k.id=ANY(_c.companies)
            UNION ALL SELECT ",
    made_level!("_k"),
    " FROM deals _k WHERE _k.workspace_id=$1 AND _k.id=ANY(_c.deals)) _each) _on
        WHERE _c.workspace_id=$1 AND _c.id={id})
    WHEN 'time_entry' THEN (SELECT ",
    level!(
        concat!(
            "_t.person_id IS DISTINCT FROM {reader} AND NOT EXISTS(SELECT FROM actors _a WHERE _a.workspace_id=$1 AND _a.id={actor}
                AND _a.id=_t.author_id AND _a.kind='agent' AND _a.owner_id=_t.person_id) AND NOT ",
            runs_it!()
        ),
        "_t.archived_at IS NOT NULL"
    ),
    " FROM time_entries _t WHERE _t.workspace_id=$1 AND _t.id={id})
    WHEN 'time_project' THEN (SELECT 0 FROM time_projects WHERE workspace_id=$1 AND id={id})
    WHEN 'time_lock' THEN (SELECT ",
    level!(
        concat!(
            "_t.person_id IS NOT NULL AND _t.person_id IS DISTINCT FROM {reader} AND NOT ",
            runs_it!()
        ),
        "_t.archived_at IS NOT NULL"
    ),
    " FROM time_locks _t WHERE _t.workspace_id=$1 AND _t.id={id})
    WHEN 'saved_view' THEN (SELECT ",
    level!(
        "_v.visibility='private' AND _v.owner_id<>{actor} AND _v.owner_id IS DISTINCT FROM {reader}",
        "_v.archived_at IS NOT NULL"
    ),
    " FROM saved_views _v WHERE _v.workspace_id=$1 AND _v.id={id})
    WHEN 'memory_edge' THEN (SELECT ",
    level!(
        "_e.scope='private' AND _e.owner_id IS DISTINCT FROM {reader}",
        "_e.archived_at IS NOT NULL"
    ),
    " FROM memory_edges _e WHERE _e.workspace_id=$1 AND _e.id={id})
    WHEN 'milestone' THEN (SELECT (archived_at IS NOT NULL)::int FROM milestones WHERE workspace_id=$1 AND id={id})
    WHEN 'cycle' THEN (SELECT (archived_at IS NOT NULL)::int FROM cycles WHERE workspace_id=$1 AND id={id})
    WHEN 'label' THEN (SELECT (archived_at IS NOT NULL)::int FROM labels WHERE workspace_id=$1 AND id={id})
    WHEN 'connector' THEN (SELECT (archived_at IS NOT NULL)::int FROM connectors WHERE workspace_id=$1 AND id={id})
    WHEN 'proposal' THEN (SELECT (archived_at IS NOT NULL)::int FROM proposals WHERE workspace_id=$1 AND id={id})
    WHEN 'key_collection' THEN (SELECT (archived_at IS NOT NULL)::int FROM key_collections WHERE workspace_id=$1 AND id={id})
    WHEN 'key_lease' THEN (SELECT 0 FROM key_leases WHERE workspace_id=$1 AND id={id})
    WHEN 'agent_session' THEN (SELECT 0 FROM agent_sessions WHERE workspace_id=$1 AND id={id})
    WHEN 'project' THEN (SELECT 0 FROM projects WHERE workspace_id=$1 AND id={id})
    WHEN 'actor' THEN (SELECT 0 FROM actors WHERE workspace_id=$1 AND id={id}) END"
);

/// The one answer to "is this hidden?", as SQL for the record (`kind`, `id`) of workspace $1: 0 when
/// the reader may open it, 1 when it was archived, or what it belongs to was, and 2 when it is not
/// for them. No row and an unknown kind are 2 as well, and so is a fact that rests on such a source:
/// it is as open as the worst link of its chain. Projects and people hold nothing private, and
/// archiving only marks them, so those stay 0.
///
/// A request stays between those who take part, with or without an issue, and closes with the issue it
/// hangs on. Whoever gets a key through it takes part as well. An answer that was written on the issue
/// as a comment is a comment, and as open as the issue.
///
/// A note is about several customers. It closes with any of them that is hidden, and goes with the last
/// one that is not archived.
///
/// `reader` is the human whose private records the caller reads, null or nil for nobody. `actor`
/// only matters for saved views and requests, where an agent can take part itself.
///
/// Whoever shows a text, a quote or a reference wants 0. An entry of the history is about something
/// that may be gone, so it only asks for less than 2.
pub fn standing(kind: &str, id: &str, actor: &str, reader: &str) -> String {
    let own = |kind: &str, id: &str| {
        OWN.replace("{kind}", kind)
            .replace("{id}", id)
            .replace("{actor}", actor)
            .replace("{reader}", reader)
    };
    // Older private facts name their source in a form that stands for no record.
    format!(
        "coalesce(CASE WHEN {kind}='fact' THEN (WITH RECURSIVE _chain(kind,id) AS (
            SELECT 'fact'::text,{id} UNION
            SELECT split_part(_s.source_ref,':',1),split_part(_s.source_ref,':',2)::uuid FROM _chain _b
                JOIN memory_facts _s ON _s.workspace_id=$1 AND _s.id=_b.id
                WHERE _b.kind='fact' AND _s.source_ref !~ '^(wiki:|Z-|ZCK-)'
         ) SELECT max(coalesce({},2)) FROM _chain) ELSE {} END,2)",
        own("_chain.kind", "_chain.id"),
        own(kind, id)
    )
}
/// Those of the records that not everybody may open, each with the people who may. Nobody means that it
/// is gone or hidden from all. Kinds that [`standing`] does not judge are passed over.
pub async fn closed(
    tx: &mut Tx<'_>,
    workspace: Id,
    records: &[(String, Id)],
) -> Result<Vec<(Id, Option<Id>)>, ErrorCode> {
    let judged = records
        .iter()
        .filter(|(kind, _)| OWN.contains(&format!("WHEN '{kind}' THEN")));
    let (kinds, ids): (Vec<_>, Vec<_>) = judged.cloned().unzip();
    let nobody = "'00000000-0000-0000-0000-000000000000'::uuid";
    sqlx::query_as(&format!(
        "WITH _all AS MATERIALIZED (SELECT DISTINCT kind,id FROM unnest($2::text[],$3::uuid[]) _u(kind,id)),
            _shut AS MATERIALIZED (SELECT * FROM _all WHERE {}=2)
         SELECT _shut.id,_h.id FROM _shut LEFT JOIN actors _h ON _h.workspace_id=$1 AND _h.kind='human' AND {}<2",
        standing("_all.kind", "_all.id", nobody, nobody),
        standing("_shut.kind", "_shut.id", "_h.id", "_h.id")
    ))
    .bind(workspace)
    .bind(kinds)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}
/// Whether the human $2 may open the record. In this crate nobody asks about saved views.
pub(crate) fn open(kind: &str, id: &str) -> String {
    format!("{}=0", standing(kind, id, "$2", "$2"))
}
/// Fails like a missing record unless the caller may open this one.
pub(crate) async fn known(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    kind: &str,
    id: Id,
) -> Result<(), ErrorCode> {
    let known: bool = sqlx::query_scalar(&format!("SELECT {}", open("$3::text", "$4::uuid")))
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(kind)
        .bind(id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    known.then_some(()).ok_or(ErrorCode::NotFound)
}
/// Whether the human $2 may open what the stored reference names. An older form names no record.
pub(crate) fn open_ref(reference: &str) -> String {
    let part = |n: u8| format!("split_part({reference},':',{n})");
    open(&part(1), &format!("{}::uuid", part(2)))
}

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
    UNION ALL
    SELECT 'contact',k.id,k.rev,k.name,zack_customer_text(k),k.updated_at,k.updated_at,k.project_id,
        k.archived_at IS NOT NULL,NULL,NULL,NULL FROM contacts k WHERE k.workspace_id=$1
    UNION ALL
    SELECT 'company',k.id,k.rev,k.name,zack_customer_text(k),k.updated_at,k.updated_at,NULL,
        k.archived_at IS NOT NULL,NULL,NULL,NULL FROM companies k WHERE k.workspace_id=$1
    UNION ALL
    SELECT 'deal',k.id,k.rev,k.name,zack_customer_text(k),k.updated_at,k.updated_at,k.project_id,
        k.archived_at IS NOT NULL,NULL,NULL,NULL FROM deals k WHERE k.workspace_id=$1
    UNION ALL
    SELECT 'contact_note',n.id,n.rev,left(coalesce(nullif(n.title,''),k.name,c.name,d.name,n.kind),180),
        zack_customer_text(n),n.at,n.updated_at,coalesce(k.project_id,d.project_id),n.archived_at IS NOT NULL,
        coalesce('contact:'||k.id,'company:'||c.id,'deal:'||d.id),NULL,NULL
        FROM contact_notes n
        LEFT JOIN contacts k ON k.workspace_id=$1 AND k.id=coalesce(n.contact_id,n.contacts[1])
        LEFT JOIN companies c ON c.workspace_id=$1 AND c.id=n.companies[1]
        LEFT JOIN deals d ON d.workspace_id=$1 AND d.id=n.deals[1]
        WHERE n.workspace_id=$1
)"#;

pub(crate) struct Object {
    pub kind: EntityKind,
    pub id: Id,
    pub title: String,
    pub body: String,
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
        let id = id.ok_or(ErrorCode::NotFound)?;
        let (title, body) = sqlx::query_as(&format!(
            "SELECT title,markdown FROM pages WHERE workspace_id=$1 AND id=$3 AND {}",
            open("'page'", "$3")
        ))
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?
        .ok_or(ErrorCode::NotFound)?;
        return Ok(Object {
            kind: EntityKind::Page,
            id,
            title,
            body,
        });
    }
    let row: Option<(String, String)> = sqlx::query_as(&format!(
        "WITH {OBJECTS}
         SELECT o.title,coalesce(o.body,'') FROM objects o WHERE o.kind=$3 AND o.id=$4 AND {}",
        open("$3", "$4")
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(&kind)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let ((title, body), id) = row.zip(id).ok_or(ErrorCode::NotFound)?;
    Ok(Object {
        kind: unword(kind)?,
        id,
        title,
        body,
    })
}

/// True when some workspace members cannot see the object.
pub(crate) async fn is_private(
    tx: &mut Tx<'_>,
    workspace: Id,
    object: &Object,
) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(&format!(
        "SELECT {}=2",
        standing("$3::text", "$4::uuid", "$2::uuid", "$2::uuid")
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
