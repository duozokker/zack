//! Scrub the original in memory. No SQL parameter, event or result needs the passages.
use super::*;
use zeroize::Zeroizing;

pub(crate) async fn redact(
    tx: &mut Tx<'_>,
    auth: Principal,
    input: SavedRedactInput,
) -> Result<SavedRedactOutput, ErrorCode> {
    let viewer = reader(tx, auth).await?;
    let row = sqlx::query(
        "SELECT rev,transcript,note,title,folder,result FROM saved_chats
         WHERE workspace_id=$1 AND owner_id=$2 AND id=$3 FOR UPDATE",
    )
    .bind(auth.workspace)
    .bind(viewer.reader())
    .bind(input.id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?
    .ok_or(NotFound)?;
    if row.get::<i64, _>("rev") != input.expected.get() {
        return Err(StaleRevision);
    }
    let mut scrubber = scrub::Scrubber::new(
        input
            .passages
            .iter()
            .map(|s| Zeroizing::new(s.expose().as_bytes().to_vec()))
            .collect(),
    );
    let mut replace = |text: String| scrubber.replace_text(&Zeroizing::new(text), "[removed]");
    let (text, transcript_count) = replace(row.get("transcript"));
    let (title, title_count) = replace(row.get("title"));
    let mut optional = |field: &str| match row.get::<Option<String>, _>(field) {
        Some(value) => {
            let (clean, count) = replace(value);
            (Some(clean), count)
        }
        None => (None, 0),
    };
    let (note, note_count) = optional("note");
    let (folder, folder_count) = optional("folder");
    let (result, result_count) = optional("result");
    // The digest still describes the original. An upload retry must find this row.
    sqlx::query(
        "UPDATE saved_chats SET transcript=$4,note=$5,title=$6,folder=$7,result=$8,rev=rev+1,updated_at=now()
         WHERE workspace_id=$1 AND owner_id=$2 AND id=$3",
    )
    .bind(auth.workspace)
    .bind(viewer.reader())
    .bind(input.id)
    .bind(text)
    .bind(note)
    .bind(title)
    .bind(folder)
    .bind(result)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    record(tx, auth, viewer.owner, "saved.redact").await?;
    Ok(SavedRedactOutput {
        transcript: transcript_count,
        note: note_count,
        title: title_count,
        folder: folder_count,
        result: result_count,
    })
}
