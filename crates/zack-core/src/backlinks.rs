//! Edges, links and backlinks that change because something else was written.
//!
//! A text that is written draws and drops edges, and a replica reads the links and backlinks of a
//! page from the page record. Whoever changes an edge therefore names it and the pages at its ends in
//! the same frame, although none of them was written itself.

use crate::Tx;
use crate::access::{db, object, provenance, wire};
use crate::sync::{Audience, Frame, Origin, edge_audience, links};
use sqlx::Row;
use std::collections::{HashMap, HashSet};
use zack_proto::{EntityKind, ErrorCode, Id, Ref, Rev, Scope, Time};

/// One edge, as far as a replica can tell.
#[derive(Clone, PartialEq)]
struct Strand {
    rev: Rev,
    from: Ref,
    to: Ref,
    source: Ref,
    source_at: Time,
    /// The only human who may know a private edge.
    owner: Option<Id>,
    /// Neither end nor the source was withdrawn, so the edge is a record of its own. Pages keep
    /// naming a withdrawn issue or comment.
    whole: bool,
}
impl Strand {
    fn pages(&self) -> impl Iterator<Item = Id> {
        [&self.from, &self.to].into_iter().filter_map(page)
    }
    /// Whoever may know the edge. Nobody else learns that anything happened to it or its pages.
    async fn audience(&self, tx: &mut Tx<'_>, workspace: Id) -> Result<Audience, ErrorCode> {
        let mut rests_on = vec![];
        for r in [&self.from, &self.to, &self.source] {
            rests_on.extend(provenance(tx, workspace, r).await?);
        }
        let open = edge_audience(tx, workspace, Id::nil(), &rests_on).await?;
        Ok(match self.owner {
            Some(owner) if open.workspace || open.owners == [owner] => {
                Audience::private(owner, owner)
            }
            Some(_) => Audience::default(),
            None => open,
        })
    }
}
fn page(r: &Ref) -> Option<Id> {
    match r {
        Ref::Object { kind, id } if kind == "page" => Some(*id),
        _ => None,
    }
}

/// The edges at some records, read before a write that may change them.
pub(crate) struct Around {
    ids: Vec<Id>,
    /// Also the edges that only cite one of the records.
    citing: bool,
    strands: HashMap<Id, Strand>,
    /// Where the texts lead that use a name whose meaning may change. Two names can lead to one
    /// record, so the order of the links can turn, or change for one reader, while every edge stays.
    links: HashMap<Id, HashMap<Id, Vec<Ref>>>,
}
impl Around {
    pub async fn read(
        tx: &mut Tx<'_>,
        workspace: Id,
        ids: Vec<Id>,
        citing: bool,
    ) -> Result<Self, ErrorCode> {
        let strands = strands(tx, workspace, &ids, citing).await?;
        Ok(Self {
            ids,
            citing,
            strands,
            links: HashMap::new(),
        })
    }
    /// Around a page that is about to be saved under this name and in this project. A text that used
    /// the name for another page may lead here afterwards, so every page that shares a name counts.
    pub async fn page(
        tx: &mut Tx<'_>,
        workspace: Id,
        id: Id,
        slug: &str,
        project: Option<Id>,
        scope: Scope,
    ) -> Result<Self, ErrorCode> {
        let ids = sqlx::query_scalar(
            "SELECT $2::uuid UNION SELECT page_id FROM page_aliases WHERE workspace_id=$1
               AND (slug=$3 OR slug IN (SELECT slug FROM page_aliases WHERE workspace_id=$1 AND page_id=$2))",
        )
        .bind(workspace)
        .bind(id)
        .bind(slug)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        let mut around = Self::read(tx, workspace, ids, false).await?;
        // In another project every name of the page changes its meaning, otherwise only a new one.
        let names: Vec<String> = sqlx::query_scalar(
            "WITH p AS (SELECT slug,scope,project_id IS DISTINCT FROM $4 AS moved FROM pages WHERE workspace_id=$1 AND id=$2)
             SELECT $3 WHERE NOT EXISTS(SELECT FROM p WHERE slug=$3 AND scope=$5 AND NOT moved)
             UNION SELECT a.slug FROM page_aliases a,p WHERE a.workspace_id=$1 AND a.page_id=$2 AND p.moved",
        )
        .bind(workspace)
        .bind(id)
        .bind(slug)
        .bind(project)
        .bind(wire(&scope))
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        let names: Vec<String> = names.iter().map(|name| literal(name)).collect();
        around.links = naming(tx, workspace, &names, Some(id)).await?;
        Ok(around)
    }
    /// The page is about to be put away or brought back, and with it everything that cites it.
    pub async fn whole(
        mut self,
        tx: &mut Tx<'_>,
        workspace: Id,
        id: Id,
        slug: &str,
    ) -> Result<Self, ErrorCode> {
        self.citing = true;
        self.strands = strands(tx, workspace, &self.ids, true).await?;
        self.links
            .extend(naming(tx, workspace, &[literal(slug)], Some(id)).await?);
        Ok(self)
    }
    /// Around a project that is about to be saved and its pages, which texts name by its slug.
    /// `[[project:slug]]` can also mean a page, so pages with one of the names count as well. Unless
    /// they are the same, the slugs are the one before and the one after.
    pub async fn project(
        tx: &mut Tx<'_>,
        workspace: Id,
        id: Id,
        slugs: &[&str],
    ) -> Result<Self, ErrorCode> {
        let ids = sqlx::query_scalar(
            "SELECT $2::uuid UNION SELECT id FROM pages WHERE workspace_id=$1 AND project_id=$2
             UNION SELECT page_id FROM page_aliases WHERE workspace_id=$1 AND slug=ANY($3)",
        )
        .bind(workspace)
        .bind(id)
        .bind(slugs)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        let mut around = Self::read(tx, workspace, ids, false).await?;
        if !matches!(slugs, [before, after] if before == after) {
            let names: Vec<String> = slugs
                .iter()
                .map(|slug| literal(slug))
                .flat_map(|slug| [format!("{slug}:"), format!("project:{slug}")])
                .collect();
            around.links = naming(tx, workspace, &names, None).await?;
        }
        Ok(around)
    }

    /// Name the edges and pages whose record changed since. With `all`, those that did not as well.
    pub async fn touch(
        self,
        tx: &mut Tx<'_>,
        workspace: Id,
        frame: &mut Frame,
        all: bool,
    ) -> Result<(), ErrorCode> {
        let mut after = strands(tx, workspace, &self.ids, self.citing).await?;
        let mut told = HashMap::new();
        let mut changed = vec![];
        // A new date alone only matters for the order among several backlinks.
        let mut dated = vec![];
        for (id, mut old) in self.strands {
            match after.remove(&id) {
                Some(new) if new == old && !all => {}
                Some(new) => {
                    let same = Strand {
                        rev: new.rev,
                        source_at: new.source_at,
                        ..old.clone()
                    };
                    if new == same && !all {
                        dated.push((id, new));
                    } else {
                        changed.push((id, old.whole, new));
                    }
                }
                None => {
                    let whole = std::mem::replace(&mut old.whole, false);
                    changed.push((id, whole, old));
                }
            }
        }
        changed.extend(after.into_iter().map(|(id, new)| (id, false, new)));
        let texts: Vec<Id> = self.links.keys().copied().collect();
        let now = links_of(tx, workspace, &texts).await?;
        for (id, old) in self.links {
            let Some(new) = now.get(&id) else { continue };
            for reader in old.keys().chain(new.keys()) {
                // Who has no list of their own reads the common one.
                let list = |lists: &HashMap<Id, Vec<Ref>>| {
                    lists.get(reader).or_else(|| lists.get(&Id::nil())).cloned()
                };
                if list(&old) != list(new) {
                    let audience = if reader.is_nil() {
                        Audience::workspace()
                    } else {
                        Audience::private(*reader, *reader)
                    };
                    tell(&mut told, id, &audience);
                }
            }
        }

        for (id, was, strand) in changed {
            let audience = strand.audience(tx, workspace).await?;
            for page in strand.pages() {
                tell(&mut told, page, &audience);
            }
            if audience.is_empty() {
                continue;
            }
            if strand.whole {
                frame.follow("memory_edge", id, strand.rev, audience);
            } else if was {
                frame.remove("memory_edge", id, strand.rev, audience);
            }
        }
        let targets: Vec<Id> = dated.iter().filter_map(|(_, s)| page(&s.to)).collect();
        let ordered = several(tx, workspace, &targets).await?;
        for (id, strand) in dated {
            let audience = strand.audience(tx, workspace).await?;
            if let Some(page) = page(&strand.to).filter(|page| ordered.contains(page)) {
                tell(&mut told, page, &audience);
            }
            if strand.whole && !audience.is_empty() {
                frame.follow("memory_edge", id, strand.rev, audience);
            }
        }
        name(tx, workspace, frame, told).await
    }
    /// The same for a write that has staged its own frame.
    pub async fn stage(
        self,
        tx: &mut Tx<'_>,
        origin: impl Into<Origin>,
        all: bool,
    ) -> Result<(), ErrorCode> {
        let origin = origin.into();
        let mut frame = Frame::default();
        self.touch(tx, origin.workspace, &mut frame, all).await?;
        frame.stage_any(tx, origin).await
    }
}

/// Bring the search document and the links of a written issue or comment up to date.
pub(crate) async fn refresh(
    tx: &mut Tx<'_>,
    origin: Origin,
    kind: EntityKind,
    id: Id,
) -> Result<(), ErrorCode> {
    let around = Around::read(tx, origin.workspace, vec![id], false).await?;
    zack_memory::index::refresh(tx, origin.workspace, kind, id).await?;
    around.stage(tx, origin, false).await
}

/// Name the pages at the ends of one edge for those who may know the edge.
pub(crate) async fn ends(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    ends: [&Ref; 2],
    audience: &Audience,
) -> Result<(), ErrorCode> {
    let mut told = HashMap::new();
    for id in ends.into_iter().filter_map(page) {
        tell(&mut told, id, audience);
    }
    name(tx, workspace, frame, told).await
}

/// A name as a pattern that matches only itself.
fn literal(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii() && !c.is_ascii_alphanumeric() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
/// Pages other than `except` with one of these patterns inside a link, and where they lead. It may
/// find too many of them: whether anything changed is compared.
async fn naming(
    tx: &mut Tx<'_>,
    workspace: Id,
    names: &[String],
    except: Option<Id>,
) -> Result<HashMap<Id, HashMap<Id, Vec<Ref>>>, ErrorCode> {
    if names.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<Id> = sqlx::query_scalar(
        "SELECT id FROM pages WHERE workspace_id=$1 AND archived_at IS NULL AND id IS DISTINCT FROM $3
           AND strpos(markdown,'[[')>0 AND markdown ~ $2",
    )
    .bind(workspace)
    .bind(format!(r"\[\[[^][|]*({})", names.join("|")))
    .bind(except)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    links_of(tx, workspace, &ids).await
}
/// The links of these pages for every possible reader.
async fn links_of(
    tx: &mut Tx<'_>,
    workspace: Id,
    pages: &[Id],
) -> Result<HashMap<Id, HashMap<Id, Vec<Ref>>>, ErrorCode> {
    let mut found = HashMap::with_capacity(pages.len());
    for id in pages {
        let markdown: Option<String> = sqlx::query_scalar(
            "SELECT markdown FROM pages WHERE workspace_id=$1 AND id=$2 AND archived_at IS NULL",
        )
        .bind(workspace)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        if let Some(markdown) = markdown {
            found.insert(*id, links(tx, workspace, *id, &markdown).await?);
        }
    }
    Ok(found)
}

fn tell(told: &mut HashMap<Id, Audience>, id: Id, audience: &Audience) {
    told.entry(id).or_default().join(audience);
}
/// Archived pages are gone from every replica and stay that way.
async fn name(
    tx: &mut Tx<'_>,
    workspace: Id,
    frame: &mut Frame,
    mut told: HashMap<Id, Audience>,
) -> Result<(), ErrorCode> {
    told.retain(|_, audience| !audience.is_empty());
    if told.is_empty() {
        return Ok(());
    }
    let live: Vec<(Id, i64)> = sqlx::query_as(
        "SELECT id,rev FROM pages WHERE workspace_id=$1 AND id=ANY($2) AND archived_at IS NULL ORDER BY id",
    )
    .bind(workspace)
    .bind(told.keys().copied().collect::<Vec<_>>())
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (id, rev) in live {
        let audience = told.remove(&id).unwrap_or_default();
        frame.follow("page", id, Rev::new(rev)?, audience);
    }
    Ok(())
}

/// Those pages that more than one record leads to.
async fn several(tx: &mut Tx<'_>, workspace: Id, pages: &[Id]) -> Result<HashSet<Id>, ErrorCode> {
    if pages.is_empty() {
        return Ok(HashSet::new());
    }
    let found: Vec<Id> = sqlx::query_scalar(
        "SELECT t.object_id FROM memory_entities t JOIN memory_edges e ON e.workspace_id=t.workspace_id AND e.to_id=t.id
         WHERE t.workspace_id=$1 AND t.kind='page' AND t.object_id=ANY($2) AND e.archived_at IS NULL
         GROUP BY t.object_id HAVING count(DISTINCT e.from_id)>1",
    )
    .bind(workspace)
    .bind(pages)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(found.into_iter().collect())
}

/// Live edges at these records. What touches or cites an archived page is
/// gone with it, as in the memory crate.
async fn strands(
    tx: &mut Tx<'_>,
    workspace: Id,
    ids: &[Id],
    citing: bool,
) -> Result<HashMap<Id, Strand>, ErrorCode> {
    let rows = sqlx::query(
        "WITH n AS MATERIALIZED (SELECT id,canonical_ref FROM memory_entities WHERE workspace_id=$1
             AND kind IN ('page','issue','comment','project') AND object_id=ANY($2)),
         near AS (SELECT id FROM memory_edges WHERE workspace_id=$1 AND from_id IN (SELECT id FROM n)
             UNION SELECT id FROM memory_edges WHERE workspace_id=$1 AND to_id IN (SELECT id FROM n)
             UNION SELECT id FROM memory_edges WHERE $3 AND workspace_id=$1
                 AND source_ref IN (SELECT canonical_ref FROM n))
         SELECT e.id,e.rev,f.kind AS from_kind,f.object_id AS from_object,t.kind AS to_kind,t.object_id AS to_object,
                e.source_ref,e.source_at,e.owner_id,f.archived_at IS NULL AND t.archived_at IS NULL
                  AND NOT EXISTS(SELECT FROM memory_entities s WHERE s.workspace_id=$1 AND s.kind=split_part(e.source_ref,':',1)
                    AND s.object_id=c.id AND s.archived_at IS NOT NULL) AS whole
         FROM near JOIN memory_edges e ON e.workspace_id=$1 AND e.id=near.id
         JOIN memory_entities f ON f.workspace_id=$1 AND f.id=e.from_id
         JOIN memory_entities t ON t.workspace_id=$1 AND t.id=e.to_id
         CROSS JOIN LATERAL (SELECT CASE WHEN e.source_ref ~ '^[a-z]+:[0-9a-f-]{36}$' THEN split_part(e.source_ref,':',2)::uuid END AS id) c
         WHERE e.archived_at IS NULL
           AND NOT EXISTS(SELECT FROM pages p WHERE p.workspace_id=$1 AND p.archived_at IS NOT NULL
             AND p.id=ANY(ARRAY[f.object_id,t.object_id,c.id]))",
    )
    .bind(workspace)
    .bind(ids)
    .bind(citing)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let mut found = HashMap::with_capacity(rows.len());
    for row in rows {
        // A source that names nothing keeps its edge out of every record.
        let Ok(source) = row.get::<&str, _>("source_ref").parse() else {
            continue;
        };
        let strand = Strand {
            rev: Rev::new(row.get("rev"))?,
            from: object(row.get("from_kind"), row.get("from_object")),
            to: object(row.get("to_kind"), row.get("to_object")),
            source,
            source_at: row.get("source_at"),
            owner: row.get("owner_id"),
            whole: row.get("whole"),
        };
        found.insert(row.get("id"), strand);
    }
    Ok(found)
}
