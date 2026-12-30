//! Deterministic `[[wikilink]]` extraction and the graph edges derived from it.
use crate::{
    Tx,
    scope::{OBJECTS, Viewer, object_ref, open},
    wire::db,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};
use zack_proto::{ErrorCode, Id, Ref, Time};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Page(String),
    /// `[[project:slug]]`: a page inside the named project, or with the literal
    /// prefix `project` the project itself.
    Qualified(String, String),
    Issue(i64),
    IssueKey(String),
}
impl Target {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        match text.parse() {
            Ok(Ref::Issue(n)) => return Some(Self::Issue(n.into())),
            Ok(Ref::IssueKey(key)) => return Some(Self::IssueKey(key)),
            _ => {}
        }
        let slug = |s: &str| matches!(format!("wiki:{s}").parse(), Ok(Ref::Wiki(_)));
        match text.split_once(':') {
            None => slug(text).then(|| Self::Page(text.into())),
            Some(("wiki", s)) => slug(s).then(|| Self::Page(s.into())),
            Some((q, s)) => (slug(q) && slug(s)).then(|| Self::Qualified(q.into(), s.into())),
        }
    }
}

/// Distinct link targets in order of appearance, ignoring fenced and inline code.
pub(crate) fn parse(markdown: &str) -> Vec<Target> {
    let (mut seen, mut found) = (HashSet::new(), Vec::new());
    blocks(markdown, |text| {
        inline(text, |inner| {
            let target = inner.split('|').next().unwrap_or_default();
            // Tables escape the separator as `\|`.
            let target = target.strip_suffix('\\').unwrap_or(target);
            if let Some(target) = Target::parse(target)
                && seen.insert(target.clone())
            {
                found.push(target);
            }
        });
    });
    found
}

struct Fence {
    mark: u8,
    len: usize,
    quotes: usize,
    indent: usize,
}

/// Turns the tabs before a line's text into the spaces up to their tab stops, so block
/// structure is measured in columns whatever mix of markers and tabs precedes the text.
fn untab(line: &str) -> Cow<'_, str> {
    let prefix = line
        .find(|c: char| {
            !matches!(
                c,
                ' ' | '\t' | '>' | '-' | '*' | '+' | '.' | ')' | '0'..='9'
            )
        })
        .unwrap_or(line.len());
    if !line[..prefix].contains('\t') {
        return line.into();
    }
    let mut out = String::with_capacity(line.len() + 8);
    for c in line[..prefix].chars() {
        match c {
            '\t' => out.extend(std::iter::repeat_n(' ', 4 - out.len() % 4)),
            c => out.push(c),
        }
    }
    out.push_str(&line[prefix..]);
    out.into()
}
fn leading(line: &str) -> usize {
    line.bytes().take_while(|b| *b == b' ').count()
}
fn strip_quotes(mut line: &str, most: usize) -> (usize, &str) {
    let mut depth = 0;
    while depth < most
        && let Some(rest) = line.trim_start().strip_prefix('>')
    {
        line = rest.strip_prefix(' ').unwrap_or(rest);
        depth += 1;
    }
    (depth, line)
}
/// Bytes of a list marker including its following spaces.
fn list_marker(line: &str) -> Option<usize> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let mark = match line.as_bytes().get(digits)? {
        b'-' | b'*' | b'+' if digits == 0 => 1,
        b'.' | b')' if (1..=9).contains(&digits) => digits + 1,
        _ => return None,
    };
    let spaces = line[mark..].bytes().take_while(|b| *b == b' ').count();
    match spaces {
        0 if line.len() == mark => Some(mark),
        0 => None,
        1..=4 => Some(mark + spaces),
        _ => Some(mark + 1),
    }
}
fn fence_run(line: &str) -> Option<(u8, usize)> {
    let mark = *line.as_bytes().first()?;
    let len = line.bytes().take_while(|b| *b == mark).count();
    (matches!(mark, b'`' | b'~') && len >= 3).then_some((mark, len))
}

/// Passes each paragraph of inline content to `text`. Returns true when the
/// document ends inside an open fence.
pub(crate) fn blocks(markdown: &str, mut text: impl FnMut(&str)) -> bool {
    let mut fence: Option<Fence> = None;
    let mut lists: Vec<usize> = Vec::new();
    let mut depth = 0;
    let mut paragraph = String::new();
    let mut flush = |paragraph: &mut String| {
        if !paragraph.is_empty() {
            text(paragraph);
            paragraph.clear();
        }
    };
    for line in markdown.lines() {
        let line = &*untab(line);
        if let Some(open) = &fence {
            let (quotes, rest) = strip_quotes(line, open.quotes);
            let (indent, body) = (leading(rest), rest.trim());
            let inside = quotes == open.quotes && (body.is_empty() || indent >= open.indent);
            if inside {
                let closes = indent < open.indent + 4
                    && body.len() >= open.len
                    && body.bytes().all(|b| b == open.mark);
                if closes {
                    fence = None;
                }
                continue;
            }
            // The surrounding quote or list item ended, and the fence with it.
            fence = None;
        }
        let (mut quotes, mut rest) = strip_quotes(line, usize::MAX);
        if quotes != depth {
            flush(&mut paragraph);
            lists.clear();
        }
        if rest.trim().is_empty() {
            flush(&mut paragraph);
            depth = quotes;
            continue;
        }
        let mut column = 0;
        loop {
            let indent = column + leading(rest);
            while lists.last().is_some_and(|top| indent < *top) {
                lists.pop();
            }
            let top = lists.last().copied().unwrap_or(0);
            let body = rest.trim_start();
            if indent >= top + 4 {
                break;
            }
            if let Some(inner) = body.strip_prefix('>') {
                flush(&mut paragraph);
                lists.clear();
                quotes += 1;
                column = 0;
                rest = inner.strip_prefix(' ').unwrap_or(inner);
            } else if let Some(width) = list_marker(body) {
                flush(&mut paragraph);
                column = indent + width;
                lists.push(column);
                rest = &body[width..];
            } else {
                if let Some((mark, len)) = fence_run(body)
                    && (mark == b'~' || !body[len..].contains('`'))
                {
                    flush(&mut paragraph);
                    fence = Some(Fence {
                        mark,
                        len,
                        quotes,
                        indent: top,
                    });
                }
                break;
            }
        }
        depth = quotes;
        if fence.is_some() {
            continue;
        }
        let body = rest.trim_start();
        let heading = body.starts_with('#');
        if heading {
            flush(&mut paragraph);
        }
        paragraph.push_str(body);
        paragraph.push('\n');
        if heading {
            flush(&mut paragraph);
        }
    }
    flush(&mut paragraph);
    fence.is_some()
}

/// Reports the inner text of every `[[...]]` that is not part of a code span.
fn inline(text: &str, mut link: impl FnMut(&str)) {
    let bytes = text.as_bytes();
    let run = |at: usize| bytes[at..].iter().take_while(|b| **b == b'`').count();
    let mut runs: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut i = 0;
    while i < bytes.len() {
        let n = run(i);
        if n > 0 {
            runs.entry(n).or_default().push(i);
        }
        i += n.max(1);
    }
    // A code span ends at the next run of equal length, otherwise the ticks are text.
    let skip_code = |at: usize| {
        let n = run(at);
        let ends = &runs.get(&n).map(Vec::as_slice).unwrap_or_default();
        let next = ends.partition_point(|p| *p <= at);
        at + n + ends.get(next).map_or(0, |end| end - at)
    };
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            // Only the next character is escaped. More ticks after it can open a span.
            b'\\' => i += 2,
            b'`' => i = skip_code(i),
            b'[' if bytes[i..].starts_with(b"[[") => {
                let start = i + 2;
                let mut j = start;
                i = loop {
                    match bytes.get(j) {
                        None | Some(b'\n') => break start,
                        Some(b'\\') if bytes.get(j + 1) == Some(&b'`') => j += 2,
                        Some(b'`') => j = skip_code(j),
                        Some(b'[') if bytes[j..].starts_with(b"[[") => break j,
                        Some(b']') if bytes[j..].starts_with(b"]]") => {
                            link(&text[start..j]);
                            break j + 2;
                        }
                        Some(_) => j += 1,
                    }
                };
            }
            _ => i += 1,
        }
    }
}

struct Resolved {
    kind: String,
    id: Id,
    title: String,
    /// Set when only this human's private name leads to the target.
    owner: Option<Id>,
}
impl Resolved {
    fn canonical(&self) -> Ref {
        object_ref(&self.kind, self.id)
    }
}

/// Keep the offsets into each page even when targets repeat or are invisible.
pub(crate) async fn visible(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    pages: &mut [zack_proto::Page],
) -> Result<(), ErrorCode> {
    let mut targets = Vec::new();
    let mut positions = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        for target in parse(&page.markdown) {
            positions.push(index);
            targets.push(target);
        }
    }
    let mut seen = HashSet::new();
    for (ord, kind, id, _, _) in
        resolve_rows(tx, viewer.workspace, Some(viewer.reader), &targets).await?
    {
        let index = positions[ord as usize - 1];
        if seen.insert((index, kind.clone(), id)) {
            pages[index].links.push(object_ref(&kind, id));
        }
    }
    Ok(())
}

type Match = (i64, String, Id, String, Option<Id>);

/// Resolves targets by workspace key, in document order. Unknown keys are omitted. A
/// shared page name wins over private ones. Without a reader nothing is hidden, and a
/// name that several members use privately yields the page of each.
async fn resolve(
    tx: &mut Tx<'_>,
    workspace: Id,
    reader: Option<Id>,
    targets: &[Target],
) -> Result<Vec<Resolved>, ErrorCode> {
    let rows = resolve_rows(tx, workspace, reader, targets).await?;
    let (mut at, mut found) = (HashMap::new(), Vec::<Resolved>::new());
    for (_, kind, id, title, owner) in rows {
        let place = *at.entry((kind.clone(), id)).or_insert(found.len());
        match found.get_mut(place) {
            // One shared name is enough.
            Some(known) if owner.is_none() => known.owner = None,
            Some(_) => {}
            None => found.push(Resolved {
                kind,
                id,
                title,
                owner,
            }),
        }
    }
    Ok(found)
}

async fn resolve_rows(
    tx: &mut Tx<'_>,
    workspace: Id,
    reader: Option<Id>,
    targets: &[Target],
) -> Result<Vec<Match>, ErrorCode> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let (mut qualifiers, mut slugs, mut numbers) = (vec![], vec![], vec![]);
    for target in targets {
        let (qualifier, slug, number) = match target {
            Target::Page(s) => (None, Some(s.as_str()), None),
            Target::Qualified(q, s) => (Some(q.as_str()), Some(s.as_str()), None),
            Target::Issue(n) => (None, None, Some(*n)),
            Target::IssueKey(key) => (None, Some(key.as_str()), None),
        };
        qualifiers.push(qualifier);
        slugs.push(slug);
        numbers.push(number);
    }
    sqlx::query_as(&format!(
        "WITH t AS MATERIALIZED (
            SELECT * FROM unnest($3::text[],$4::text[],$5::bigint[]) WITH ORDINALITY t(qualifier,slug,number,ord)
         ), named(ord,pick,kind,id,title,owner) AS (
            SELECT t.ord,0,'project',j.id,j.name,NULL::uuid
                FROM t JOIN projects j ON j.workspace_id=$1 AND j.slug=t.slug WHERE t.qualifier='project'
            UNION ALL
            SELECT t.ord,1,'page',p.id,p.title,CASE WHEN a.scope='private' THEN a.owner_id END
                FROM t JOIN page_aliases a ON a.workspace_id=$1 AND a.slug=t.slug
                JOIN pages p ON p.workspace_id=$1 AND p.id=a.page_id AND p.archived_at IS NULL
                LEFT JOIN projects j ON j.workspace_id=$1 AND j.id=p.project_id
                WHERE t.qualifier IS NULL OR t.qualifier=j.slug
            UNION ALL
            SELECT t.ord,2,'issue',i.id,i.title,NULL FROM t JOIN issues i ON i.workspace_id=$1 AND i.number=t.number
            UNION ALL
            SELECT t.ord,2,'issue',i.id,i.title,NULL FROM t JOIN issue_aliases k ON k.workspace_id=$1 AND k.key=t.slug
                JOIN issues i ON i.workspace_id=$1 AND i.id=k.issue_id
         ), placed AS (
            SELECT n.*,rank() OVER (PARTITION BY ord ORDER BY pick,owner IS NOT NULL) AS place FROM named n
            WHERE $2::uuid IS NULL OR (n.owner IS NULL OR n.owner=$2) AND {}
         ) SELECT ord,kind,id,title,owner FROM placed WHERE place=1 ORDER BY ord,id",
        open("n.kind", "n.id")
    ))
    .bind(workspace)
    .bind(reader)
    .bind(qualifiers)
    .bind(slugs)
    .bind(numbers)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)
}

/// The text links are derived from.
pub(crate) struct Text<'a> {
    pub entity: Id,
    pub source: &'a Ref,
    pub rev: i64,
    pub changed_at: Time,
    pub markdown: &'a str,
}

/// Replaces the wikilink edges derived from one source. The edges always match its current
/// text, so whoever may read that text and the target may read them. The exception is a
/// target only reachable by a private name: that edge belongs to the owner of the name.
pub(crate) async fn sync(tx: &mut Tx<'_>, workspace: Id, text: Text<'_>) -> Result<(), ErrorCode> {
    let source = text.source.to_string();
    let mut found = resolve(tx, workspace, None, &parse(text.markdown)).await?;
    found.retain(|r| r.canonical() != *text.source);
    if found.is_empty() {
        sqlx::query("DELETE FROM memory_edges WHERE workspace_id=$1 AND from_id=$2 AND predicate='wikilink' AND source_ref=$3")
        .bind(workspace).bind(text.entity).bind(source).execute(&mut **tx).await.map_err(db)?;
        return Ok(());
    }
    let kinds: Vec<_> = found.iter().map(|r| r.kind.clone()).collect();
    let ids: Vec<_> = found.iter().map(|r| r.id).collect();
    let titles: Vec<_> = found.iter().map(|r| r.title.clone()).collect();
    let owners: Vec<_> = found.iter().map(|r| r.owner).collect();
    sqlx::query(
        "INSERT INTO memory_entities(workspace_id,kind,object_id,display_name,canonical_ref)
         SELECT $1,k,o,n,k||':'||o FROM unnest($2::text[],$3::uuid[],$4::text[]) t(k,o,n)
         ON CONFLICT (workspace_id,kind,object_id) DO NOTHING",
    )
    .bind(workspace)
    .bind(&kinds)
    .bind(&ids)
    .bind(&titles)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let targets: Vec<(Id, Option<Id>)> = sqlx::query_as(
        "SELECT e.id,t.owner FROM unnest($2::text[],$3::uuid[],$4::uuid[]) t(k,o,owner)
         JOIN memory_entities e ON e.workspace_id=$1 AND e.kind=t.k AND e.object_id=t.o",
    )
    .bind(workspace)
    .bind(&kinds)
    .bind(&ids)
    .bind(&owners)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let (to, owners): (Vec<Id>, Vec<Option<Id>>) = targets.into_iter().unzip();
    sqlx::query(
        "DELETE FROM memory_edges e WHERE workspace_id=$1 AND from_id=$2 AND predicate='wikilink' AND source_ref=$3
         AND NOT EXISTS (SELECT FROM unnest($4::uuid[],$5::uuid[]) t(id,owner)
            WHERE t.id=e.to_id AND t.owner IS NOT DISTINCT FROM e.owner_id)",
    )
    .bind(workspace)
    .bind(text.entity)
    .bind(&source)
    .bind(&to)
    .bind(&owners)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "INSERT INTO memory_edges(workspace_id,from_id,to_id,predicate,source_ref,source_rev,source_at,scope,owner_id)
         SELECT $1,$2,t.id,'wikilink',$3,$6,$7,CASE WHEN t.owner IS NULL THEN 'workspace' ELSE 'private' END,t.owner
         FROM unnest($4::uuid[],$5::uuid[]) t(id,owner)
         ON CONFLICT (workspace_id,from_id,to_id,predicate,source_ref,owner_id) DO UPDATE
         SET source_rev=EXCLUDED.source_rev,source_at=EXCLUDED.source_at,rev=memory_edges.rev+1,updated_at=now()
         WHERE memory_edges.source_rev<>EXCLUDED.source_rev",
    )
    .bind(workspace)
    .bind(text.entity)
    .bind(&source)
    .bind(&to)
    .bind(&owners)
    .bind(text.rev)
    .bind(text.changed_at)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Re-derives the links of every page, issue, comment and contact that mentions one of `keys`, whose
/// meaning changed. With a project, also of those that already lead to it or its pages by a
/// qualified link, because its previous name is not known here.
pub(crate) async fn revisit(
    tx: &mut Tx<'_>,
    workspace: Id,
    keys: &[String],
    project: Option<Id>,
) -> Result<(), ErrorCode> {
    let candidates: Vec<Id> = sqlx::query_scalar(
        "SELECT object_id FROM link_mentions WHERE workspace_id=$1 AND name=ANY($2)
         UNION SELECT f.object_id FROM memory_edges e
            JOIN memory_entities t ON t.workspace_id=$1 AND t.id=e.to_id
            JOIN memory_entities f ON f.workspace_id=$1 AND f.id=e.from_id
            WHERE $3::uuid IS NOT NULL AND e.workspace_id=$1 AND e.predicate='wikilink'
              AND (t.kind='project' AND t.object_id=$3
                OR t.kind='page' AND t.object_id IN (SELECT id FROM pages WHERE workspace_id=$1 AND project_id=$3))"
    ).bind(workspace).bind(keys).bind(project).fetch_all(&mut **tx).await.map_err(db)?;
    if candidates.is_empty() {
        return Ok(());
    }
    let texts: Vec<(String, Id, i64, Time, String, Id)> = sqlx::query_as(&format!(
        "WITH {OBJECTS}
         SELECT o.kind,o.id,o.rev,o.changed_at,o.body,e.id FROM objects o
         JOIN memory_entities e ON e.workspace_id=$1 AND e.kind=o.kind AND e.object_id=o.id
         WHERE o.kind IN ('page','issue','comment','contact','company','deal','contact_note') AND o.id=ANY($2)
         ORDER BY o.kind,o.id"
    ))
    .bind(workspace)
    .bind(candidates)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for (kind, id, rev, changed_at, markdown, entity) in texts {
        let text = Text {
            entity,
            source: &object_ref(&kind, id),
            rev,
            changed_at,
            markdown: &markdown,
        };
        sync(tx, workspace, text).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(markdown: &str) -> Vec<String> {
        parse(markdown)
            .into_iter()
            .map(|t| match t {
                Target::Page(s) => s,
                Target::Qualified(q, s) => format!("{q}:{s}"),
                Target::Issue(n) => format!("#{n}"),
                Target::IssueKey(key) => key,
            })
            .collect()
    }

    #[test]
    fn accepts_every_documented_form_once() {
        assert_eq!(
            keys("[[a/b]] [[c|Label `x`]] [[proj:d]] [[Z-12]] [[ZCK-13]] [[a/b]] [[wiki:e]]"),
            ["a/b", "c", "proj:d", "#12", "#13", "e"]
        );
        assert_eq!(keys("| [[a\\|b]] |"), ["a"]);
        assert!(keys("[[Not A Slug]] [[]] [[a\nb]] [[Z-0]] \\[[a]] [a]").is_empty());
    }

    #[test]
    fn ignores_inline_code() {
        assert_eq!(keys("`[[a]]` ``x ` [[b]]`` [[c]]"), ["c"]);
        assert_eq!(keys("`open [[a]]\nstill` [[b]]"), ["b"]);
        assert_eq!(keys("lone ` tick [[a]]\n\n` [[b]]"), ["a", "b"]);
        assert_eq!(keys("\\`[[a]]\\`"), ["a"]);
        assert_eq!(keys("[[a `]]` [[b]]"), ["b"]);
        assert_eq!(keys("[[x [[y]] ü[[z]]"), ["y", "z"]);
    }

    #[test]
    fn ignores_fences() {
        assert_eq!(keys("```\n[[a]]\n```\n[[b]]"), ["b"]);
        assert_eq!(keys("~~~ md\n[[a]]\n```\n[[a]]\n~~~~\n[[b]]"), ["b"]);
        assert_eq!(keys("````\n```\n[[a]]\n````\n[[b]]"), ["b"]);
        assert_eq!(keys("```\n[[a]]"), [""; 0]);
        assert_eq!(keys("``` not`a fence\n[[a]]"), ["a"]);
        assert_eq!(keys("text\r\n```\r\n[[a]]\r\n```\r\n[[b]]\r\n"), ["b"]);
    }

    #[test]
    fn fences_end_with_their_container() {
        assert_eq!(keys("- item\n\n  ```\n  [[a]]\n  ```\n- [[b]]"), ["b"]);
        assert_eq!(keys("- ```\n  [[a]]\n[[b]]"), ["b"]);
        assert_eq!(
            keys("1. x\n   - ~~~\n     [[a]]\n     ~~~\n     [[b]]"),
            ["b"]
        );
        assert_eq!(keys("> ```\n> [[a]]\n[[b]]"), ["b"]);
        assert_eq!(keys("- > ```\n  > [[a]]\n  > ```\n\n[[b]]"), ["b"]);
        assert_eq!(keys("text\n\n    ```\n\n[[b]]"), ["b"]);
    }

    #[test]
    fn an_escape_covers_one_backtick() {
        assert_eq!(keys("\\``[[a]]` [[b]]"), ["b"]);
        assert_eq!(keys("\\```[[a]]`` [[b]]"), ["b"]);
        assert_eq!(keys("\\``[[a]]`` [[b]]"), ["a", "b"]);
        assert_eq!(keys("\\\\`[[a]]` [[b]]"), ["b"]);
        assert_eq!(keys("[[a|\\`]] `[[b]]` [[c]]"), ["a", "c"]);
        // Backslashes are literal inside a span and cannot keep it open.
        assert_eq!(keys("`[[a]]\\` [[b]]"), ["b"]);
        assert_eq!(keys("[[a]]\\"), ["a"]);
    }

    #[test]
    fn tabs_count_as_columns_before_fences() {
        for marker in ["-", "*", "+", "1.", "12)"] {
            for fence in ["~~~", "```"] {
                let text = format!("{marker}\t{fence}\n\t[[a]]\n\t{fence}\n\n[[b]]");
                assert_eq!(keys(&text), ["b"], "{text:?}");
            }
        }
        assert_eq!(keys("-\t~~~\n    [[a]]\n    ~~~\n    [[b]]"), ["b"]);
        assert_eq!(keys("- x\n\t-\t~~~\n\t\t[[a]]\n\t\t~~~\n[[b]]"), ["b"]);
        assert_eq!(keys(">\t~~~\n>\t[[a]]\n>\t~~~\n\n[[b]]"), ["b"]);
        assert_eq!(keys("> -\t~~~\n>   [[a]]\n>   ~~~\n\n[[b]]"), ["b"]);
        // The item ended, and its fence with it.
        assert_eq!(keys("-\t~~~\n\t[[a]]\n[[b]]"), ["b"]);
        // Too far right for a fence: indented code.
        assert_eq!(keys("-\t\t~~~\n\n[[b]]"), ["b"]);
        assert_eq!(keys("a\t[[b]]"), ["b"]);
    }

    #[test]
    fn hostile_input_stays_linear() {
        let started = std::time::Instant::now();
        for unit in ["[[", "`", "[[a|", "` ``", "> ", "- ", "\\`", "-\t", "\t"] {
            keys(&unit.repeat(262_144 / unit.len()));
        }
        assert!(started.elapsed().as_secs() < 5);
    }
}
