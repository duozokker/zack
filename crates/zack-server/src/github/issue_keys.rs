//! Translate only names that this repository can act on. Let the same parser
//! handle whole words, lists, reverts and conflicting mentions of one issue.
use super::*;

fn candidates(text: &str) -> impl Iterator<Item = (usize, usize, String)> + '_ {
    text.match_indices('-').filter_map(|(dash, _)| {
        let start = text[..dash]
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric())
            .len();
        let end = dash
            + 1
            + text[dash + 1..]
                .bytes()
                .take_while(u8::is_ascii_digit)
                .count();
        match text[start..end].to_ascii_uppercase().parse().ok()? {
            zack_proto::Ref::IssueKey(key) => Some((start, end, key)),
            _ => None,
        }
    })
}

pub(super) async fn read(
    tx: &mut Tx<'_>,
    workspace: Id,
    connector: Id,
    branch: &str,
    title: &str,
) -> Result<BTreeMap<u32, bool>, ErrorCode> {
    let (branch, title) = (short(branch), without_links(&short(title)));
    let keys: Vec<_> = candidates(&branch)
        .chain(candidates(&title))
        .map(|(_, _, key)| key)
        .collect();
    if keys.is_empty() {
        return Ok(parse(&branch, &title));
    }
    let found: Vec<(String, i64)> = sqlx::query_as(
        "SELECT a.key,i.number FROM issue_aliases a
         JOIN issues i ON i.workspace_id=$1 AND i.id=a.issue_id
         JOIN connectors c ON c.workspace_id=$1 AND c.id=$2 AND i.project_id::text=c.config->>'project'
         WHERE a.workspace_id=$1 AND a.key=ANY($3) AND i.scope='workspace'
           AND i.archived_at IS NULL AND NOT i.withdrawn"
    ).bind(workspace).bind(connector).bind(keys).fetch_all(&mut **tx).await.map_err(db)?;
    let replace = |text: &str| {
        let mut out = text.to_owned();
        for (start, end, key) in candidates(text).collect::<Vec<_>>().into_iter().rev() {
            if let Some((_, number)) = found.iter().find(|(name, _)| *name == key) {
                out.replace_range(start..end, &format!("z-{number}"));
            }
        }
        out
    };
    Ok(parse(&replace(&branch), &replace(&title)))
}
