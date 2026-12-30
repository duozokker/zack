//! Search by meaning: short passages, their vectors, and the nearest ones a reader may see.
//! The model itself lives elsewhere. Without one, or without pgvector, nothing here runs
//! and search stays a word search.
use crate::{
    Tx,
    index::FOLDED,
    scope::{OBJECTS, Viewer},
    search::{ASKED, Found, KEPT, QUERY, SCORE, named, split_query, vector_literal},
    wire::db,
};
use zack_proto::*;

/// Turns text into a vector. Equal text gives equal vectors.
pub trait Model: Send + Sync {
    /// Stored beside every vector. Another name means every document is read again.
    fn name(&self) -> &str;
    /// The cosine similarity below which a passage does not answer a question.
    fn floor(&self) -> f32;
    /// `None` when the text has no words or the model cannot answer now.
    fn embed(&self, text: &str) -> Option<Vec<f32>>;
}

/// A query in the space of the model.
#[derive(Clone, Debug)]
pub struct Question {
    pub(crate) model: String,
    pub(crate) unit: Vec<f32>,
    pub(crate) floor: f32,
}
impl Question {
    /// Quotes ask for exact words, a number for its issue, and a query without a word has no
    /// meaning to compare. Only the text decides, or a number would tell that a hidden issue exists.
    pub fn new(model: &dyn Model, input: &SearchInput) -> Option<Self> {
        let (words, _) = split_query(&input.query);
        let word = |w: &str| w.chars().filter(|c| c.is_alphabetic()).count() > 2;
        if input.query.contains(['"', '\0'])
            || Ref::typed_issue(&input.query).is_some()
            || !words.split_whitespace().any(word)
        {
            return None;
        }
        Some(Self {
            model: model.name().into(),
            unit: unit(model.embed(&words)?)?,
            floor: model.floor(),
        })
    }
}
fn unit(mut values: Vec<f32>) -> Option<Vec<f32>> {
    let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !norm.is_normal() {
        return None;
    }
    values.iter_mut().for_each(|v| *v /= norm);
    Some(values)
}

/// A document the model has to read, with the title it borrows from its issue or page.
pub struct Source {
    pub document: Id,
    pub title: String,
    pub body: String,
    /// Names exactly this text. `None` when the record is gone or ahead of its document.
    digest: Option<Vec<u8>>,
    since: Time,
}
/// What is shown, and its vector. No vector marks a document without words.
pub type Ready = Vec<(String, Option<Vec<f32>>)>;

/// The digest of everything the model reads of object `o`.
pub const READ: &str =
    "sha256(convert_to(length(o.title)||':'||o.title||coalesce(o.body,''),'UTF8'))";

/// The tables are absent when the extension was missing at migration time.
pub async fn available(tx: &mut Tx<'_>) -> Result<bool, ErrorCode> {
    sqlx::query_scalar("SELECT to_regclass('search_unread') IS NOT NULL")
        .fetch_one(&mut **tx)
        .await
        .map_err(db)
}

/// Lists everything this model has not read as it is now, behind what is written from now on.
/// Needed once per start. After that the database keeps the list itself. A passage that says
/// it was made from another text is made again, however that came about.
pub async fn renew(tx: &mut Tx<'_>, workspace: Id, model: &str) -> Result<(), ErrorCode> {
    sqlx::query(&format!(
        "WITH {OBJECTS} INSERT INTO search_unread(workspace_id,document_id,since)
         SELECT $1,d.id,clock_timestamp()-interval '1000 years' FROM search_documents d
         JOIN memory_entities e ON e.workspace_id=$1 AND e.id=d.entity_id
         LEFT JOIN objects o ON o.kind=e.kind AND o.id=e.object_id
         WHERE d.workspace_id=$1 AND e.kind<>'actor' AND (
            SELECT bool_and(p.model=$2 AND coalesce(p.digest=t.digest,false)) FROM (SELECT {READ} AS digest OFFSET 0) t
            JOIN search_passages p ON p.workspace_id=$1 AND p.document_id=d.id
         ) IS NOT TRUE
         ON CONFLICT DO NOTHING"
    ))
    .bind(workspace)
    .bind(model)
    .execute(&mut **tx)
    .await
    .map(drop)
    .map_err(db)
}

/// What was just written comes first, then knowledge, then the rest from new to old.
pub async fn pending(tx: &mut Tx<'_>, workspace: Id, limit: i64) -> Result<Vec<Source>, ErrorCode> {
    type Waiting = (Id, Time, String, String, Option<Vec<u8>>);
    let rows: Vec<Waiting> = sqlx::query_as(&format!(
        "WITH {OBJECTS}, next AS MATERIALIZED (
            SELECT u.document_id,u.since,d.source_rev,e.kind,e.object_id,
                row_number() OVER (ORDER BY u.since DESC,e.kind NOT IN ('page','fact'),d.created_at DESC,d.id) AS turn
            FROM search_unread u JOIN search_documents d ON d.workspace_id=$1 AND d.id=u.document_id
            JOIN memory_entities e ON e.workspace_id=$1 AND e.id=d.entity_id
            WHERE u.workspace_id=$1 ORDER BY turn LIMIT $2
         ) SELECT n.document_id,n.since,coalesce(o.title,''),coalesce(o.body,''),{READ} FROM next n
         LEFT JOIN objects o ON o.kind=n.kind AND o.id=n.object_id AND o.rev=n.source_rev
            AND o.id=ANY(ARRAY(SELECT object_id FROM next)) ORDER BY n.turn"
    ))
    .bind(workspace)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    let source = |(document, since, title, body, digest)| Source {
        document,
        title,
        body,
        digest,
        since,
    };
    Ok(rows.into_iter().map(source).collect())
}

/// What is stored for a document that cannot be read. It is not tried again before its
/// text changes, or one bad document would keep the server busy for good.
pub fn unreadable() -> Ready {
    vec![(String::new(), None)]
}

/// Reads a document with the model. Runs outside any transaction. `None` means the model
/// failed.
pub fn prepare(model: &dyn Model, title: &str, body: &str) -> Option<Ready> {
    let passages = passages(body);
    if passages.is_empty() {
        let title = title.trim();
        if !title.chars().any(char::is_alphanumeric) {
            return Some(unreadable());
        }
        let vector = unit(model.embed(title)?)?;
        return Some(vec![(String::new(), Some(vector))]);
    }
    let read = |p: Passage| {
        let context = [title, &p.heading, &p.text];
        let context: Vec<_> = context.into_iter().filter(|s| !s.is_empty()).collect();
        let vector = unit(model.embed(&context.join("\n"))?)?;
        Some((p.text, Some(vector)))
    };
    passages.into_iter().map(read).collect()
}

/// Replaces the passages of a document, if they were made from the text it has now. Whoever
/// takes the document off the list may write. A server that read an older version, or was
/// overtaken by another one, finds its line gone or changed and leaves everything as it is.
pub async fn store(
    tx: &mut Tx<'_>,
    workspace: Id,
    model: &str,
    source: &Source,
    ready: &Ready,
) -> Result<bool, ErrorCode> {
    // In the order a writer takes them, the document before its line on the list.
    for sql in [
        "SELECT id FROM search_documents WHERE workspace_id=$1 AND id=$2 AND $3::timestamptz IS NOT NULL FOR KEY SHARE",
        "DELETE FROM search_unread WHERE workspace_id=$1 AND document_id=$2 AND since=$3 RETURNING document_id",
    ] {
        let mine: Option<Id> = sqlx::query_scalar(sql)
            .bind(workspace)
            .bind(source.document)
            .bind(source.since)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db)?;
        if mine.is_none() {
            return Ok(false);
        }
    }
    sqlx::query("DELETE FROM search_passages WHERE workspace_id=$1 AND document_id=$2")
        .bind(workspace)
        .bind(source.document)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    // Its next revision puts it on the list again.
    let Some(digest) = &source.digest else {
        return Ok(false);
    };
    let texts: Vec<&str> = ready.iter().map(|(text, _)| text.as_str()).collect();
    let literal = |(_, v): &(String, Option<Vec<f32>>)| v.as_deref().map(vector_literal);
    let vectors: Vec<Option<String>> = ready.iter().map(literal).collect();
    sqlx::query(
        "INSERT INTO search_passages(workspace_id,document_id,ordinal,model,content,embedding,digest)
         SELECT $1,$2,(n-1)::int,$3,content,embedding::vector,$6
         FROM unnest($4::text[],$5::text[]) WITH ORDINALITY t(content,embedding,n)",
    )
    .bind(workspace)
    .bind(source.document)
    .bind(model)
    .bind(texts)
    .bind(vectors)
    .bind(digest)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(true)
}

/// Everything found by exact words, by letters and by meaning. A rank is given only after
/// everything hidden is gone, so what is hidden can neither take a place nor push another
/// object out of the list.
///
/// `(SELECT $10::vector)` reads the vector once. A bare cast is read again for every passage
/// when Postgres keeps the plan.
///
/// Row security keeps Postgres from using a text index here. `search_postings` finds the
/// words, and only what matched is looked up. A page stands before a fact with the same text.
pub(crate) async fn found(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    question: &Question,
    input: &SearchInput,
    kinds: &Option<Vec<String>>,
    at: Time,
    eligible: &str,
) -> Result<Vec<Found>, ErrorCode> {
    // The nearest few hundred are enough, unless the reader may not see most of them.
    for most in [600, 6_000, i64::MAX] {
        if let Some(found) =
            found_among(tx, viewer, question, input, kinds, at, most, eligible).await?
        {
            return Ok(found);
        }
    }
    Err(ErrorCode::Unavailable)
}

/// Looks up only the nearest texts, a quarter of `most`, among the `most` nearest passages. `None`
/// when the list could differ from the one among all: fewer than 100 visible texts are nearer
/// than the cut.
#[allow(clippy::too_many_arguments)]
async fn found_among(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    question: &Question,
    input: &SearchInput,
    kinds: &Option<Vec<String>>,
    at: Time,
    most: i64,
    eligible: &str,
) -> Result<Option<Vec<Found>>, ErrorCode> {
    let (included, excluded) = split_query(&input.query);
    let only = if kinds.is_some() {
        "AND document_id IN (SELECT d.id FROM memory_entities e JOIN search_documents d ON d.workspace_id=$1 AND d.entity_id=e.id
            WHERE e.workspace_id=$1 AND e.kind=ANY($4))"
    } else {
        ""
    };
    // One row without an object says that nothing was found.
    type Columns = (
        bool,
        Option<String>,
        Option<Id>,
        Option<i64>,
        Option<String>,
        Option<Time>,
        Option<String>,
        Option<bool>,
        Option<bool>,
        Option<i64>,
        Option<i64>,
        Option<f64>,
        Option<i64>,
    );
    // `OFFSET 0` keeps Postgres from reading texts that the condition before it leaves out.
    // Letters are compared with the 50 nearest passages, and with the whole of the ten texts that
    // have most of the words, wherever their meaning is. So the closest spelling is found when no text
    // has all of them. A whole unread body can score 0.35 only if it shares at least 35% of
    // the query's distinct trigrams. Postings also include the title, so they only overestimate.
    let rows: Vec<Columns> = sqlx::query_as(&format!(
        "WITH {OBJECTS}, {QUERY}, {ASKED}, taken AS MATERIALIZED (
            SELECT * FROM (SELECT document_id,ordinal,digest,-(embedding <#> (SELECT $10::vector)) AS near
                FROM search_passages WHERE workspace_id=$1 AND model=$9 AND embedding IS NOT NULL {only}) p
            ORDER BY near DESC,document_id,ordinal LIMIT $12
         ), nearest AS MATERIALIZED (
            SELECT * FROM (SELECT DISTINCT ON (document_id) * FROM taken ORDER BY document_id,near DESC,ordinal) n
            ORDER BY near DESC,document_id LIMIT $12/4
         ), unread AS MATERIALIZED (
            SELECT document_id AS doc FROM search_unread WHERE workspace_id=$1
            UNION SELECT document_id FROM search_passages WHERE workspace_id=$1 AND embedding IS NULL
            UNION SELECT d.id FROM memory_entities e JOIN search_documents d ON d.workspace_id=$1 AND d.entity_id=e.id
                WHERE e.workspace_id=$1 AND e.kind='actor'
         ), grams AS MATERIALIZED (
            SELECT show_trgm(fuzzy) AS query FROM q
         ), spelling_candidates AS (
            SELECT p.document_id FROM search_postings p JOIN unread u ON u.doc=p.document_id
            WHERE p.workspace_id=$1 AND p.term=ANY(ARRAY(SELECT 't'||unnest(query) FROM grams))
            GROUP BY p.document_id HAVING count(*)*100 >= 35*(SELECT cardinality(query) FROM grams)
         ), counted AS MATERIALIZED (
            SELECT p.document_id AS doc,count(DISTINCT a.w) AS has FROM asked a JOIN search_postings p ON p.workspace_id=$1 AND p.term=a.term
                GROUP BY p.document_id HAVING count(DISTINCT a.w)*2>=(SELECT count(DISTINCT w) FROM asked)
            UNION ALL SELECT id,0 FROM search_documents WHERE workspace_id=$1 AND NOT EXISTS (SELECT FROM asked)
         ), partly AS MATERIALIZED (
            SELECT doc,has FROM counted WHERE has<(SELECT count(DISTINCT w) FROM asked) ORDER BY has DESC,doc LIMIT $12/4
         ), texts AS MATERIALIZED (
            SELECT doc,max(words) AS words,bool_or(whole) AS whole,max(has) AS has FROM (
                SELECT d.id AS doc,{SCORE} AS words,false AS whole,NULL::bigint AS has FROM q,counted c
                    JOIN search_documents d ON d.workspace_id=$1 AND d.id=c.doc
                    WHERE c.has=(SELECT count(DISTINCT w) FROM asked) AND (d.ts_multi @@ q.multi OR d.ts_ru @@ q.ru)
                UNION ALL SELECT document_id,NULL,false,NULL FROM nearest
                UNION ALL SELECT doc,NULL,true,NULL FROM unread
                UNION ALL SELECT doc,NULL,false,has FROM partly
            ) x GROUP BY doc
         ), known AS MATERIALIZED (
            SELECT e.kind,e.object_id AS id,d.source_rev AS rev,t.doc,t.words,t.whole,t.has,n.near,n.ordinal,n.digest,
                    d.search @@ q.plain AS said
                FROM q,texts t LEFT JOIN nearest n ON n.document_id=t.doc
                JOIN LATERAL (SELECT * FROM search_documents WHERE workspace_id=$1 AND id=t.doc LIMIT 1) d ON true
                JOIN memory_entities e ON e.workspace_id=$1 AND e.id=d.entity_id
                WHERE $8='' OR NOT d.ts_multi @@ q.excluded AND (d.ts_ru @@ q.excluded_ru) IS NOT TRUE
            UNION ALL
            SELECT kind,object_id,NULL,NULL,NULL,true,NULL,NULL,NULL,NULL,NULL FROM search_sources
                WHERE workspace_id=$1 AND rev IS DISTINCT FROM document_rev
         ), visible AS MATERIALIZED (
            SELECT o.kind,o.id,o.rev,o.title,o.at,o.source_ref,k.doc,k.ordinal,k.whole,k.has,f.body AS folded,k.near AS close,
                CASE WHEN k.near>=$11 AND k.digest={READ} THEN k.near END AS near,
                coalesce(k.words,CASE WHEN f.ts @@ q.multi OR f.ru @@ q.ru
                    THEN ts_rank_cd(f.ts,q.multi)+coalesce(ts_rank_cd(f.ru,q.ru),0) END) AS words,
                coalesce(k.said,f.plain @@ q.plain) AS said,
                {named} AS named
            FROM q,known k JOIN objects o ON o.kind=k.kind AND o.id=k.id AND (k.rev IS NULL OR o.rev=k.rev)
            LEFT JOIN LATERAL (
                SELECT body,to_tsvector('german',title||' '||body)||to_tsvector('english',title||' '||body)||to_tsvector('simple',title||' '||body) AS ts,
                    to_tsvector('simple',title||' '||body) AS plain,zack_russian(title||' '||body) AS ru
                    FROM (SELECT title,left(body,100000) AS body FROM (SELECT {FOLDED}) x) x WHERE k.rev IS NULL OFFSET 0
            ) f ON true
            WHERE o.id=ANY(ARRAY(SELECT id FROM known)) AND (k.rev IS NOT NULL OR $8=''
                OR NOT f.ts @@ q.excluded AND (f.ru @@ q.excluded_ru) IS NOT TRUE)
            AND NOT o.archived AND ($4::text[] IS NULL OR o.kind=ANY($4))
            AND (o.valid_from IS NULL OR o.valid_from<=$5) AND (o.valid_until IS NULL OR o.valid_until>$5)
            AND {open}
         ), spelled AS (
            SELECT v.*,l.alike FROM (SELECT *,bool_or(words IS NOT NULL) OVER () AS worded,
                row_number() OVER (ORDER BY close DESC NULLS LAST,kind,id) AS turn,
                row_number() OVER (ORDER BY has DESC NULLS LAST,doc) AS most FROM visible) v
            CROSS JOIN q LEFT JOIN LATERAL (
                SELECT greatest(similarity(t.title,q.fuzzy),word_similarity(q.fuzzy,t.title),word_similarity(q.fuzzy,t.body)) AS alike,
                    similarity(t.title,q.fuzzy) AS title FROM (
                    SELECT CASE WHEN v.kind IN ('fact','comment','contact_note') THEN '' ELSE lower(v.title) END AS title,
                        CASE WHEN v.folded IS NOT NULL THEN v.folded
                            WHEN v.whole AND v.doc NOT IN (SELECT document_id FROM spelling_candidates) THEN NULL
                            WHEN v.whole OR v.has IS NOT NULL AND v.most<=10 AND NOT v.worded THEN (SELECT normalized_text FROM search_documents WHERE workspace_id=$1 AND id=v.doc)
                            ELSE (SELECT lower(content) FROM search_passages WHERE workspace_id=$1 AND document_id=v.doc AND ordinal=v.ordinal)
                        END AS body) t
                WHERE v.whole OR v.close IS NOT NULL AND v.turn<=50 OR v.has IS NOT NULL AND v.most<=10 AND NOT v.worded OFFSET 0
            ) l ON l.alike>=0.35::float8 OR l.title>=0.3::float8
         ), ranked AS (
            SELECT kind,id,rev,title,at,source_ref,named,said,alike,
                CASE WHEN words IS NOT NULL THEN row_number() OVER (ORDER BY said DESC,words DESC NULLS LAST,kind='fact',kind,id) END AS words,
                CASE WHEN alike IS NOT NULL THEN row_number() OVER (ORDER BY alike DESC NULLS LAST,kind='fact',kind,id) END AS letters,
                CASE WHEN near IS NOT NULL THEN row_number() OVER (ORDER BY near DESC NULLS LAST,kind='fact',kind,id) END AS near
            FROM spelled
         ) SELECT ((SELECT count(*) FROM taken)<$12 AND (SELECT count(*) FROM nearest)<$12/4
                    OR (SELECT count(*) FROM visible WHERE close>(SELECT min(near) FROM nearest))>=100)
                AND ((SELECT count(*) FROM partly)<$12/4 OR EXISTS (SELECT FROM visible WHERE words IS NOT NULL)
                    OR (SELECT count(*) FROM visible WHERE has IS NOT NULL)>=10) AS complete,
                kind,id,rev,title,at,source_ref,named,said,CASE WHEN words<=100 THEN words END,
                CASE WHEN letters<=100 THEN letters END,alike::float8,CASE WHEN near<=100 THEN near END
            FROM (SELECT) one LEFT JOIN ranked ON named OR words<=100 OR letters<=100 OR near<=100",
        named = named(),
        open = eligible,
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(input.project)
    .bind(kinds)
    .bind(at)
    .bind(&input.query)
    .bind(included)
    .bind(&excluded)
    .bind(&question.model)
    .bind(vector_literal(&question.unit))
    .bind(f64::from(question.floor))
    .bind(most)
    .persistent(KEPT)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    if rows.iter().any(|row| !row.0) {
        return Ok(None);
    }
    let found = |row: Columns| {
        Some(Found {
            kind: row.1?,
            id: row.2?,
            rev: row.3?,
            title: row.4?,
            at: row.5?,
            source_ref: row.6,
            named: row.7?,
            said: row.8?,
            words: row.9,
            letters: row.10,
            alike: row.11,
            near: row.12,
        })
    };
    Ok(Some(rows.into_iter().filter_map(found).collect()))
}

#[derive(Debug, PartialEq)]
struct Passage {
    heading: String,
    text: String,
}
/// Shorter pieces are joined, longer ones are cut between sentences. A passage fits into
/// an excerpt as a whole.
const SHORT: usize = 160;
const LONG: usize = 420;
/// Bounds the work for one document. The text behind it is still found by its words.
const MOST: usize = 600;

/// Cuts Markdown into passages of one to three sentences under their heading. Rows of a
/// table keep the names of their columns.
fn passages(body: &str) -> Vec<Passage> {
    let mut out = Splitter::default();
    let mut lines = without_front_matter(body).lines().peekable();
    let mut columns: Option<String> = None;
    let mut fenced = false;
    while let Some(line) = lines.next().filter(|_| out.done.len() < MOST) {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            out.flush();
            continue;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        if !fenced && (1..=6).contains(&level) && line[level..].starts_with(' ') {
            out.heading(line[level..].trim_matches([' ', '#']));
            columns = None;
            continue;
        }
        if !fenced && line.starts_with('|') {
            if is_rule(line) {
                continue;
            }
            if lines.peek().is_some_and(|next| is_rule(next.trim())) {
                out.flush();
                columns = Some(cells(line).join(" | "));
                continue;
            }
            let row = cells(line);
            let row = match &columns {
                Some(names) => {
                    let named = names.split(" | ").zip(&row);
                    named
                        .filter(|(_, cell)| !cell.is_empty())
                        .map(|(name, cell)| match name {
                            "" => cell.clone(),
                            name => format!("{name}: {cell}"),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                }
                None => row.join(", "),
            };
            out.flush();
            out.add(&row);
            out.flush();
            continue;
        }
        columns = None;
        if line.is_empty() {
            if out.text.chars().count() >= SHORT {
                out.flush();
            }
        } else if !line.chars().any(char::is_alphanumeric) {
            out.flush();
        } else {
            for sentence in sentences(line) {
                out.add(sentence);
            }
        }
    }
    out.flush();
    out.unused();
    out.done.truncate(MOST);
    out.done
}

#[derive(Default)]
struct Splitter {
    heading: String,
    /// The heading has no passage of its own yet.
    bare: bool,
    text: String,
    done: Vec<Passage>,
}
impl Splitter {
    fn add(&mut self, piece: &str) {
        for piece in cut(piece) {
            let long = self.text.chars().count() + piece.chars().count() >= LONG;
            if long {
                self.flush();
            }
            if !self.text.is_empty() {
                self.text.push(' ');
            }
            self.text.push_str(piece);
        }
    }
    fn flush(&mut self) {
        if !self.text.is_empty() {
            self.bare = false;
            self.done.push(Passage {
                heading: self.heading.clone(),
                text: std::mem::take(&mut self.text),
            });
        }
    }
    fn unused(&mut self) {
        if std::mem::take(&mut self.bare) && !self.heading.is_empty() {
            self.done.push(Passage {
                heading: String::new(),
                text: self.heading.clone(),
            });
        }
    }
    fn heading(&mut self, text: &str) {
        self.flush();
        self.unused();
        // It is repeated for every passage below it.
        self.heading = cut(text).next().unwrap_or_default().to_owned();
        self.bare = true;
    }
}

fn without_front_matter(body: &str) -> &str {
    let rest = body.strip_prefix("---\n");
    rest.and_then(|r| r.split_once("\n---\n"))
        .map_or(body, |(_, rest)| rest)
}
fn cells(line: &str) -> Vec<String> {
    let inner = line.trim_matches('|');
    inner.split('|').map(|c| c.trim().to_owned()).collect()
}
fn is_rule(line: &str) -> bool {
    line.starts_with('|') && line.contains("--") && line.chars().all(|c| "|-: ".contains(c))
}
/// Ends of sentences: punctuation, a space, and something that can begin a sentence.
/// "z. B." and "14. Januar" stay whole because what comes before is short or a number.
fn sentences(line: &str) -> Vec<&str> {
    let (mut out, mut start) = (vec![], 0);
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    for n in 1..chars.len().saturating_sub(1) {
        if !matches!(chars[n].1, '.' | '!' | '?') || chars[n + 1].1 != ' ' {
            continue;
        }
        let word = || {
            let back = chars[..n].iter().rev().map(|(_, c)| *c);
            back.take_while(|c| *c != ' ')
        };
        if word().nth(2).is_some() && !word().all(|c| c.is_ascii_digit()) {
            out.push(line[start..chars[n + 1].0].trim());
            start = chars[n + 1].0;
        }
    }
    out.push(line[start..].trim());
    out.retain(|s| !s.is_empty());
    out
}
/// Pieces below the limit, cut between words where there are any.
fn cut(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        text = text.trim_start();
        if text.is_empty() {
            return None;
        }
        let Some((end, _)) = text.char_indices().nth(LONG - 1) else {
            return Some(std::mem::take(&mut text));
        };
        let end = text[..end].rfind(' ').filter(|n| *n > 0).unwrap_or(end);
        let piece = &text[..end];
        text = &text[end..];
        Some(piece)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split(body: &str) -> Vec<(String, String)> {
        let pair = |p: Passage| (p.heading, p.text);
        passages(body).into_iter().map(pair).collect()
    }
    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        let pair = |(a, b): &(&str, &str)| ((*a).to_owned(), (*b).to_owned());
        expected.iter().map(pair).collect()
    }

    #[test]
    fn passages_follow_headings_and_tables() {
        assert_eq!(split(""), []);
        assert_eq!(split("Kurz."), pairs(&[("", "Kurz.")]));
        assert_eq!(
            split(
                "---\nportable: true\n---\n# Reisen\n\nBahn vor Flug.\n\n## Sätze\n| Land | Satz |\n|---|---|\n| AT | 40 Euro |\n| FR | 53 Euro |\n## Offen"
            ),
            pairs(&[
                ("Reisen", "Bahn vor Flug."),
                ("Sätze", "Land: AT, Satz: 40 Euro"),
                ("Sätze", "Land: FR, Satz: 53 Euro"),
                ("", "Offen"),
            ])
        );
        // A comment in code is no heading.
        assert_eq!(
            split("```\n# build\nmake\n```"),
            pairs(&[("", "# build make")])
        );
    }
    #[test]
    fn long_text_is_cut_and_nothing_is_lost() {
        let sentence = "Der Vertrag gilt z. B. ab dem 14. Januar für alle Standorte. ";
        let word = "ä".repeat(3000);
        for body in [sentence.repeat(40), word.clone(), format!("a {word} b")] {
            let parts = split(&body);
            assert!(parts.len() > 1);
            assert!(parts.iter().all(|(_, t)| t.chars().count() < 600));
            let letters = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
            let kept: usize = parts.iter().map(|(_, t)| letters(t)).sum();
            assert_eq!(kept, letters(&body));
        }
        assert_eq!(
            sentences("Gilt z. B. ab dem 14. Januar. Danach nicht."),
            ["Gilt z. B. ab dem 14. Januar.", "Danach nicht."]
        );
        assert_eq!(split(&"Ein Satz. ".repeat(100_000)).len(), MOST);
        // One line without a break. Looking back at every letter would take minutes.
        assert_eq!(split(&"x".repeat(1_000_000)).len(), MOST);
        // A heading without a break is not copied whole for every passage.
        let endless = format!(
            "# {}\n{}",
            "x".repeat(1_000_000),
            "Ein Satz.\n\n".repeat(100_000)
        );
        let parts = split(&endless);
        assert_eq!(parts.len(), MOST);
        assert!(parts.iter().all(|(h, _)| h.chars().count() < LONG));
    }
}
