//! A check applies to the exact revision the person read. It never travels with
//! a suggested edit, and nobody can supply the name or time of the checker.
use super::*;
use sqlx::types::Json;

pub async fn review(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageReviewInput,
) -> Result<PageReviewOutput, ErrorCode> {
    let viewer = &Viewer::load(tx, auth).await?;
    if scope::caller(tx, viewer).await?.kind != ActorKind::Human {
        return Err(ErrorCode::Forbidden);
    }
    let page = lock(tx, viewer, input.id)
        .await?
        .filter(|p| !p.archived)
        .ok_or(ErrorCode::NotFound)?;
    if matches!(House::of(&page.slug), Some(House::Own(id)) if id != viewer.actor) {
        return Err(ErrorCode::Forbidden);
    }
    if page.rev != input.expected.get() {
        return Err(ErrorCode::StaleRevision);
    }
    let mut review = page.review.unwrap_or(PageReview {
        fixed: false,
        due: false,
        checked_by: None,
        checked_at: None,
    });
    match input.action {
        PageAction::Check => {
            review.checked_at = Some(crate::wire::instant(None));
            review.checked_by = Some(viewer.actor);
            review.due = false;
        }
        PageAction::Due => review.due = true,
        PageAction::Fix => review.fixed = true,
        PageAction::Unfix => review.fixed = false,
    }
    // The audit event records the review. Only saves advance the text revision
    // that pending suggestions and Undo refer to.
    sqlx::query("UPDATE pages SET review=$3 WHERE workspace_id=$1 AND id=$2")
        .bind(viewer.workspace)
        .bind(input.id)
        .bind(Json(&review))
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(PageReviewOutput {
        id: input.id,
        rev: input.expected,
        review,
    })
}

/// Count and page over the same visible set. A cursor says where to continue,
/// never which pages the next call may open.
pub async fn due(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: PageDueInput,
) -> Result<PageDueOutput, ErrorCode> {
    let size = page_size(input.limit)?;
    let viewer = Viewer::load(tx, auth).await?;
    let cursor = Cursor::new(&viewer, "page.due", ());
    let after = cursor
        .decode::<1>(input.cursor.as_deref())?
        .map(|[id]| id.parse::<Id>().map_err(|_| ErrorCode::InvalidInput))
        .transpose()?;
    let visible = format!(
        "FROM pages p WHERE p.workspace_id=$1 AND p.review->>'due'='true' AND {}",
        open("'page'", "p.id")
    );
    let total = sqlx::query_scalar(&format!("SELECT count(*) {visible}"))
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    type Row = (Id, i64, String, String, Json<PageReview>);
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT p.id,p.rev,p.slug,p.title,p.review {visible}
         AND ($3::uuid IS NULL OR p.id>$3) ORDER BY p.id LIMIT $4"
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(after)
    .bind(size as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let more = rows.len() > size;
    let items = rows
        .into_iter()
        .take(size)
        .map(|(id, number, slug, title, review)| {
            Ok(DuePage {
                id,
                rev: rev(number)?,
                slug,
                title,
                review: review.0,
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
