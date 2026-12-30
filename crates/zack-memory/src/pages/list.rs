//! Wiki folders follow current slugs. Never infer a private parent from a shared child.
use super::*;

pub async fn list(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageListInput,
) -> Result<List<PageSummary>, ErrorCode> {
    let size = page_size(input.limit)?;
    let viewer = Viewer::load(tx, auth).await?;
    let cursor = Cursor::new(&viewer, "page.list", (input.parent, input.changed_since));
    let after = cursor
        .decode::<1>(input.cursor.as_deref())?
        .map(|[id]| id.parse::<Id>().map_err(|_| ErrorCode::InvalidInput))
        .transpose()?;
    // Resolve parents before applying either filter. A parent can be older than its child.
    let visible = format!(
        "WITH visible AS MATERIALIZED (
            SELECT p.id,p.rev,p.slug,p.title,p.scope,p.updated_at FROM pages p
            WHERE p.workspace_id=$1 AND {}
         ), parents AS (
            SELECT DISTINCT ON (slug) slug,id FROM visible ORDER BY slug,scope='workspace' DESC,id
         ), matching AS (
            SELECT p.*,a.id AS parent FROM visible p LEFT JOIN parents a
                ON strpos(p.slug,'/')>0 AND a.slug=regexp_replace(p.slug,'/[^/]*$','')
            WHERE ($3::uuid IS NULL OR a.id=$3) AND ($4::timestamptz IS NULL OR p.updated_at>$4)
         )",
        open("'page'", "p.id")
    );
    let total = sqlx::query_scalar(&format!("{visible} SELECT count(*) FROM matching"))
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(input.parent)
        .bind(input.changed_since)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    type Row = (Id, i64, String, String, Option<Id>, String, Time);
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "{visible} SELECT id,rev,slug,title,parent,scope,updated_at FROM matching
         WHERE $5::uuid IS NULL OR id>$5 ORDER BY id LIMIT $6"
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(input.parent)
    .bind(input.changed_since)
    .bind(after)
    .bind(size as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let more = rows.len() > size;
    let items = rows
        .into_iter()
        .take(size)
        .map(|(id, number, slug, title, parent, scope, updated_at)| {
            Ok(PageSummary {
                id,
                rev: rev(number)?,
                slug,
                title,
                parent,
                scope: unword(scope)?,
                updated_at,
            })
        })
        .collect::<Result<Vec<_>, ErrorCode>>()?;
    Ok(List {
        cursor: items
            .last()
            .filter(|_| more)
            .map(|p| cursor.encode(&[p.id.to_string()])),
        items,
        total_count: count(total),
    })
}
