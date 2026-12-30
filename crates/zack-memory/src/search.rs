//! Hybrid retrieval over authorized objects: full text, trigrams and passages by meaning,
//! fused by reciprocal rank behind an exact name. No model is called here.
use crate::{
    Tx,
    index::FOLDED,
    meaning::{self, Question, READ},
    scope::{OBJECTS, Viewer, object_ref, open},
    wire::{Cursor, count, db, from_micros, instant, page_size, rev, word},
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};
use zack_proto::*;

/// A sum of `1 / (60 + rank)` kept as an exact fraction, because the rounded sum depends
/// on the order of its terms. Four ranks up to 100 give a denominator below 2^30.
#[derive(Clone, Copy, Debug)]
struct Rrf {
    top: i128,
    bottom: i128,
}
impl Rrf {
    fn new(ranks: &[i64]) -> Self {
        let zero = Self { top: 0, bottom: 1 };
        ranks.iter().fold(zero, |sum, rank| {
            let k = 60 + i128::from(*rank);
            Self {
                top: sum.top * k + sum.bottom,
                bottom: sum.bottom * k,
            }
        })
    }
    /// Reads a cursor. Bounded parts keep the comparison below from overflowing.
    fn parse(top: &str, bottom: &str) -> Result<Self, ErrorCode> {
        let part = |s: &str| s.parse::<u32>().ok().map(i128::from);
        let bottom = part(bottom).filter(|n| *n > 0);
        let (top, bottom) = part(top).zip(bottom).ok_or(ErrorCode::InvalidInput)?;
        Ok(Self { top, bottom })
    }
    /// Rounded once, so equal sums give equal numbers.
    fn wire(self) -> f64 {
        self.top as f64 / self.bottom as f64
    }
}
impl Ord for Rrf {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.top * other.bottom).cmp(&(other.top * self.bottom))
    }
}
impl PartialOrd for Rrf {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Rrf {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Rrf {}

/// Whether a connection keeps the statement of a search. After five runs Postgres may take one plan for
/// every workspace, made for one of average size. With many small ones and a large one that took
/// 13 s instead of 0.4 s by words, and more than 30 s with meaning. So each search is planned for its
/// own workspace, which takes some milliseconds.
pub(crate) const KEPT: bool = false;

/// The current document of object `o`, looked up by its whole key. As a join, a Postgres that expected
/// one row went through all documents again for every object: 36 million reads for 6,000 of them.
const DOCUMENT_OF: &str = "(SELECT d.id FROM search_documents d
        WHERE d.workspace_id=$1 AND d.source_rev=o.rev AND d.entity_id=(SELECT e.id FROM memory_entities e
            WHERE e.workspace_id=$1 AND e.kind=o.kind AND e.object_id=o.id))";

/// For a plain query a lexical match shares a lexeme with at least one of
/// the dictionaries. A whole title needs 30% of the query's grams.
/// A passage needs 35%, even if the best extent contains no other grams.
///
/// Common grams (such as a mail suffix) can fetch most of a workspace. Sample
/// the first 1/256 of the document UUID range to pick which lists to skip.
/// Count every skipped gram as a match for every document. This can only
/// add candidates. Keep at least two lists when two matches are required.
/// The title lists and word lists are always read in full. Recheck spelling
/// before loading parents, then authorize every result before ranking.
/// OFFSET 0 keeps the concatenation out of the index condition under RLS.
///
/// `matches` is counted once. Without `MATERIALIZED` a Postgres whose numbers about the table
/// do not know this workspace yet expects one row and counts it all again for each document.
const CANDIDATES: &str = r#"terms AS MATERIALIZED (
    SELECT tsvector_to_array(to_tsvector('german',$6)||to_tsvector('english',$6)||to_tsvector('simple',$6)||zack_russian($6)) AS words,
           show_trgm(fuzzy) AS grams FROM q
), skipped AS MATERIALIZED (
    SELECT gram FROM terms,unnest(grams) gram
    CROSS JOIN LATERAL (SELECT 't'||gram COLLATE "C" AS key OFFSET 0) k
    CROSS JOIN LATERAL (
        SELECT count(*) n FROM (SELECT 1 FROM search_postings
            WHERE workspace_id=$1 AND term=k.key
              AND document_id < '01000000-0000-0000-0000-000000000000' LIMIT 512) sample
    ) freq
    WHERE n>=16 ORDER BY n DESC,gram
    LIMIT (SELECT greatest(0,(7*cardinality(grams)+19)/20-2) FROM terms)
), matches AS MATERIALIZED (
    SELECT p.document_id,bool_or(left(p.term,1)='w') AS lexical,
           count(*) FILTER (WHERE left(p.term,1)='h')*10 >= 3*(SELECT cardinality(grams) FROM terms) AS heading
    FROM search_postings p
    WHERE p.workspace_id=$1 AND p.term=ANY(ARRAY(
        SELECT 'w'||unnest(words) FROM terms
        UNION ALL SELECT 't'||gram FROM terms,unnest(grams) gram WHERE gram NOT IN (SELECT gram FROM skipped)
        UNION ALL SELECT 'h'||unnest(grams) FROM terms
    ))
    GROUP BY p.document_id
    HAVING bool_or(left(p.term,1)='w')
        OR count(*) FILTER (WHERE left(p.term,1)='h')*10 >= 3*(SELECT cardinality(grams) FROM terms)
        OR count(*) FILTER (WHERE left(p.term,1)='t') >= (SELECT (7*cardinality(grams)+19)/20 FROM terms)-(SELECT count(*) FROM skipped)
), candidates AS (
    SELECT $9::uuid AS object_id
    UNION ALL
    -- Keep the partial index scan even when the planner assumes two revision
    -- columns almost always differ. A steady workspace has few pending rows.
    (SELECT object_id FROM search_sources WHERE workspace_id=$1 AND rev IS DISTINCT FROM document_rev ORDER BY object_id)
    UNION ALL
    SELECT e.object_id FROM matches m
    CROSS JOIN q
    JOIN LATERAL (SELECT title,normalized_text,entity_id FROM search_documents
        WHERE workspace_id=$1 AND id=m.document_id LIMIT 1) d ON true
    JOIN LATERAL (SELECT object_id FROM memory_entities
        WHERE workspace_id=$1 AND id=d.entity_id LIMIT 1) e ON true
    WHERE m.lexical OR (m.heading AND (similarity(lower(d.title),q.fuzzy)>=0.3::float8
       OR word_similarity(q.fuzzy,lower(d.title))>=0.35::float8))
       OR word_similarity(q.fuzzy,d.normalized_text)>=0.35::float8
), "#;

/// The query as both ways through the search read it. `$7` has its words without operators, `$8`
/// what it excludes.
pub(crate) const QUERY: &str = r"q AS MATERIALIZED (
    SELECT websearch_to_tsquery('german',$6)||websearch_to_tsquery('english',$6)||websearch_to_tsquery('simple',$6) AS multi,
        CASE WHEN $6 ~ '[А-Яа-яЁё]' THEN websearch_to_tsquery('russian',zack_russian_text($6)) END AS ru,
        websearch_to_tsquery('simple',$6) AS plain,
        websearch_to_tsquery('german',$8)||websearch_to_tsquery('english',$8)||websearch_to_tsquery('simple',$8) AS excluded,
        CASE WHEN $8 ~ '[А-Яа-яЁё]' THEN websearch_to_tsquery('russian',zack_russian_text($8)) END AS excluded_ru,
        btrim(lower(regexp_replace(normalize($7),'\s+',' ','g'))) AS fuzzy
)";
/// The words the dictionaries keep, each as typed and by its stems. A text that matches
/// has them all. Empty when the query has operators or only words like "the".
pub(crate) const ASKED: &str = r#"asked AS MATERIALIZED (
    SELECT w,x,'w'||x AS term FROM (SELECT w,ts_lexize('german_stem',w) AS g,ts_lexize('english_stem',w) AS e,
        CASE WHEN w ~ '[а-яё]' THEN ts_lexize('russian_stem',zack_russian_text(w)) END AS r
        FROM unnest(tsvector_to_array(to_tsvector('simple',$7))) w) t CROSS JOIN LATERAL unnest(g||e||r||w) x
    WHERE g<>'{}' AND e<>'{}' AND r IS DISTINCT FROM '{}' AND $6 !~* '"|\yor\y'
)"#;
/// How well document `d` has the words.
pub(crate) const SCORE: &str = "ts_rank_cd(d.ts_multi,q.multi)+ts_rank_cd(d.search,q.plain)+coalesce(ts_rank_cd(d.ts_ru,q.ru),0)";
/// Whether the query is the whole name of object `o`. Case, spaces and marks at the ends do
/// not matter. A fact or a comment has no name of its own.
pub(crate) fn named() -> String {
    let name = |text: &str| format!("btrim({text},' ?!.,:;')");
    let title = "lower(regexp_replace(normalize(o.title),'\\s+',' ','g'))";
    format!(
        "(o.kind NOT IN ('fact','comment','contact_note') AND {asked}<>'' AND {own}={asked})",
        own = name(title),
        asked = name("q.fuzzy")
    )
}
/// From this share of equal letters on a text comes first when none has the words.
const CLOSE: f64 = 0.5;

/// `document`: the search form of every eligible object. Objects written without a
/// refresh have no current document and are folded on the fly, so nothing visible is missing.
const DOCUMENTS: &str = r#"CANDIDATE_CTE
eligible AS MATERIALIZED (
    SELECT o.*,o.kind||':'||o.id AS ref,DOCUMENT_OF AS doc FROM objects o CROSS JOIN q
    WHERE CANDIDATE_FILTER NOT o.archived AND ($4::text[] IS NULL OR o.kind=ANY($4))
    AND (o.valid_from IS NULL OR o.valid_from<=$5) AND (o.valid_until IS NULL OR o.valid_until>$5)
    AND ELIGIBLE_OPEN
    AND (q.excluded_ru IS NULL OR NOT coalesce(
        (SELECT ts_ru FROM search_documents WHERE workspace_id=$1 AND id=DOCUMENT_OF),
        (SELECT zack_russian(title||' '||left(body,100000)) FROM (SELECT ELIGIBLE_FOLDED) f)) @@ q.excluded_ru)
), loose AS MATERIALIZED (
    SELECT o.ref,f.title,f.body,setweight(to_tsvector('simple',f.title),'A')||setweight(to_tsvector('simple',f.body),'B') AS search,
        to_tsvector('german',f.title||' '||f.body)||to_tsvector('english',f.title||' '||f.body)||to_tsvector('simple',f.title||' '||f.body) AS ts_multi,
        zack_russian(f.title||' '||f.body) AS ts_ru
    FROM eligible o CROSS JOIN LATERAL (SELECT title,left(body,100000) AS body FROM (SELECT ELIGIBLE_FOLDED) x) f WHERE o.doc IS NULL
), fts AS MATERIALIZED (
    SELECT d.ref,DOCUMENT_SCORE AS score,d.search @@ q.plain AS said FROM loose d,q WHERE d.ts_multi @@ q.multi OR d.search @@ q.plain OR d.ts_ru @@ q.ru
    UNION ALL
    SELECT o.ref,DOCUMENT_SCORE,d.search @@ q.plain FROM q
        JOIN search_documents d ON d.workspace_id=$1 AND (d.ts_multi @@ q.multi OR d.search @@ q.plain OR d.ts_ru @@ q.ru)
        JOIN eligible o ON o.doc=d.id
), similarities AS MATERIALIZED (
    SELECT ref,similarity(lower(title),q.fuzzy) AS whole,word_similarity(q.fuzzy,lower(title)) AS heading,
           word_similarity(q.fuzzy,body) AS passage
        FROM loose,q WHERE NOT ts_multi @@ q.excluded
    UNION ALL
    SELECT o.ref,similarity(lower(d.title),q.fuzzy),word_similarity(q.fuzzy,lower(d.title)),
           word_similarity(q.fuzzy,d.normalized_text)
        FROM eligible o JOIN search_documents d ON d.workspace_id=$1 AND d.id=o.doc,q
        WHERE NOT d.ts_multi @@ q.excluded
), trigram AS (
    SELECT ref,greatest(whole,heading,passage) AS score FROM similarities
        WHERE whole>=0.3::float8 OR heading>=0.35::float8 OR passage>=0.35::float8
), named AS (
    SELECT ref,0::float8 AS score FROM eligible o,q
    WHERE (IS_NAMED OR o.kind='issue' AND o.id=$9)
        AND ($8='' OR ref IN (SELECT ref FROM similarities))
)"#;
/// An object with its places in the lists that name it.
pub(crate) struct Found {
    pub kind: String,
    pub id: Id,
    pub rev: i64,
    pub title: String,
    pub at: Time,
    pub source_ref: Option<String>,
    /// The query is its whole title, name or number.
    pub named: bool,
    /// It contains every word as it was typed, also "not" and "off". Nothing less is found by words.
    pub said: bool,
    pub words: Option<i64>,
    pub letters: Option<i64>,
    /// How many letters are equal, from 0 to 1.
    pub alike: Option<f64>,
    pub near: Option<i64>,
}
impl Found {
    fn found_by(&self) -> FoundBy {
        if self.named || self.said {
            FoundBy::Words
        } else {
            FoundBy::Similarity
        }
    }
}
/// Best first: the issue with this number, what is named exactly, the text that has the words best
/// or, when none has them, the closest spelling, then the sum of the ranks. The first three do not
/// need the model, so it cannot take the first place from what the words alone put there.
type Place = (u8, Rrf);

/// `question` is the query as the server's own model reads it. Without one the words decide.
pub async fn search(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: SearchInput,
    question: Option<&Question>,
) -> Result<SearchOutput, ErrorCode> {
    search_for(tx, auth, input, question, true).await
}

// A pre-CRM installation can open a note only through a contact with a project.
// Keep the note as the object being authorized, scored and excerpted.
const FIRST_CONTACT: &str = "FROM contact_notes n CROSS JOIN LATERAL (
    SELECT c.id,c.rev,c.name,c.project_id FROM unnest(n.contacts) WITH ORDINALITY a(id,ord)
    JOIN contacts c ON c.workspace_id=$1 AND c.id=a.id
    WHERE c.project_id IS NOT NULL AND c.archived_at IS NULL ORDER BY a.ord LIMIT 1
) k WHERE n.workspace_id=$1 AND n.kind IN ('note','meeting')";

async fn legacy_contacts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    found: &[Found],
) -> Result<HashMap<Id, (Id, i64, String)>, ErrorCode> {
    let ids: Vec<_> = found
        .iter()
        .filter(|f| f.kind == "contact_note")
        .map(|f| f.id)
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(Id, Id, i64, String)> = sqlx::query_as(&format!(
        "SELECT n.id,k.id,k.rev,k.name {FIRST_CONTACT} AND n.id=ANY($2)"
    ))
    .bind(viewer.workspace)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(note, id, rev, name)| (note, (id, rev, name)))
        .collect())
}

/// Apply the reader's vocabulary before ranking and paging in both search paths.
pub async fn search_for(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    input: SearchInput,
    question: Option<&Question>,
    crm: bool,
) -> Result<SearchOutput, ErrorCode> {
    let mut eligible = open("o.kind", "o.id");
    if crm {
        eligible.push_str(" AND ($3::uuid IS NULL OR o.project_id=$3)");
    } else {
        eligible.push_str(&format!(
            " AND o.kind NOT IN ('company','deal')
            AND (o.kind<>'contact' OR o.project_id IS NOT NULL)
            AND CASE WHEN o.kind='contact_note' THEN EXISTS (
                SELECT 1 {FIRST_CONTACT} AND n.id=o.id AND ($3::uuid IS NULL OR k.project_id=$3)
            ) ELSE $3::uuid IS NULL OR o.project_id=$3 END"
        ));
    }
    let size = page_size(input.limit)?;
    if input.query.contains('\0') {
        return Err(ErrorCode::InvalidInput);
    }
    let kinds = input.kinds.as_ref().filter(|k| !k.is_empty());
    let mut kinds: Option<Vec<String>> = kinds.map(|k| k.iter().map(word).collect());
    if !crm
        && let Some(kinds) = &mut kinds
        && kinds.iter().any(|k| k == "contact")
    {
        kinds.push("contact_note".into());
    }

    let viewer = &Viewer::load(tx, auth).await?;
    let cursor = Cursor::new(
        viewer,
        "search",
        (&input.query, input.project, &kinds, input.as_of),
    );
    let (mut at, mut after) = (instant(input.as_of), None);
    if let Some([pinned, lead, top, bottom, reference]) =
        cursor.decode::<5>(input.cursor.as_deref())?
    {
        at = from_micros(&pinned)?;
        let lead: u8 = lead.parse().map_err(|_| ErrorCode::InvalidInput)?;
        after = Some(((lead, Rrf::parse(&top, &bottom)?), reference));
    }

    let number = numbered(tx, viewer, &input.query).await?;
    let question = match question {
        Some(q) if meaning::available(tx).await? => Some(q),
        _ => None,
    };
    let mut found = match question {
        None => vec![],
        Some(question) => {
            meaning::found(tx, viewer, question, &input, &kinds, at, &eligible).await?
        }
    };
    let worded = |found: &[Found]| found.iter().any(|f| f.words.is_some());
    // A misspelled word or two can stand anywhere in a long text, so all are compared.
    let short = input.query.split_whitespace().count() <= 3;
    if question.is_none() || short && !worded(&found) {
        found = join(
            words(tx, viewer, &input, &kinds, at, number, &eligible).await?,
            found,
        );
    }
    let worded = worded(&found);
    let only_related = found.iter().all(|f| f.found_by() == FoundBy::Similarity);
    let place = |f: &Found| -> Place {
        let best = f.words == Some(1);
        let closest = !worded && f.letters == Some(1) && f.alike.is_some_and(|a| a >= CLOSE);
        let lead = if f.kind == "issue" && number == Some(f.id) {
            3
        } else if f.named {
            2
        } else {
            u8::from(best || closest)
        };
        // Beside the server's model an exact word counts twice, so it keeps its lead over a page
        // that only means something similar.
        let twice = f.words.filter(|_| question.is_some());
        let ranks: Vec<i64> = [f.words, twice, f.letters, f.near]
            .into_iter()
            .flatten()
            .collect();
        (lead, Rrf::new(&ranks))
    };
    let mut contacts = if crm {
        HashMap::new()
    } else {
        legacy_contacts(tx, viewer, &found).await?
    };
    let mut hits: Vec<(String, Place, Found)> = found
        .into_iter()
        .map(|f| (format!("{}:{}", f.kind, f.id), place(&f), f))
        .collect();
    hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if !crm {
        // Collapse several matching notes and a matching name before counting or paging.
        let mut seen = HashSet::new();
        hits.retain(|(_, _, hit)| match hit.kind.as_str() {
            "contact" => seen.insert(hit.id),
            "contact_note" => contacts
                .get(&hit.id)
                .is_some_and(|(id, _, _)| seen.insert(*id)),
            _ => true,
        });
    }
    let total = hits.len() as i64;
    if let Some((last, reference)) = after {
        hits.retain(|(r, place, _)| *place < last || *place == last && *r > reference);
    }
    let more = hits.len() > size;
    hits.truncate(size);
    let next = hits.last().filter(|_| more).map(|(reference, place, _)| {
        cursor.encode(&[
            at.timestamp_micros().to_string(),
            place.0.to_string(),
            place.1.top.to_string(),
            place.1.bottom.to_string(),
            reference.clone(),
        ])
    });
    let mut excerpts = excerpts(tx, viewer, &hits, &input.query, question).await?;
    let items = hits
        .into_iter()
        .map(|(reference, (_, rrf), mut hit)| {
            if hit.kind == "contact_note"
                && let Some((id, rev, name)) = contacts.remove(&hit.id)
            {
                hit.kind = "contact".into();
                hit.id = id;
                hit.rev = rev;
                hit.title = name;
                hit.source_ref = None;
            }
            Ok(Hit {
                source: VersionedRef {
                    r#ref: object_ref(&hit.kind, hit.id),
                    rev: rev(hit.rev)?,
                },
                found_by: hit.found_by(),
                title: hit.title,
                excerpt: excerpts.remove(&reference).unwrap_or_default(),
                source_ref: hit
                    .source_ref
                    .map(|r| r.parse().map_err(|_| ErrorCode::Unavailable))
                    .transpose()?,
                rrf: rrf.wire(),
                at: hit.at,
            })
        })
        .collect::<Result<Vec<_>, ErrorCode>>()?;
    let hint = "Nothing contains all of these words. These are related.";
    Ok(SearchOutput {
        items,
        cursor: next,
        total_count: count(total),
        hint: (only_related && total > 0).then(|| hint.into()),
    })
}

/// The issue that is asked for by its number.
async fn numbered(tx: &mut Tx<'_>, viewer: &Viewer, query: &str) -> Result<Option<Id>, ErrorCode> {
    let Some(number) = Ref::typed_issue(query) else {
        return Ok(None);
    };
    sqlx::query_scalar("SELECT id FROM issues WHERE workspace_id=$1 AND number=$2")
        .bind(viewer.workspace)
        .bind(i64::from(number))
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)
}

/// Addresses, domains, phone numbers and hyphenated names use the same
/// dictionaries and trigrams as the documents. A leading dash excludes a
/// term, which can match a document without any of the query's lexemes.
fn indexed_query(query: &str) -> bool {
    query.split_whitespace().all(|term| {
        !term.starts_with('-')
            && term
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '@' | '.' | '+' | '-'))
    })
}

/// The search by words and letters.
async fn words(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    input: &SearchInput,
    kinds: &Option<Vec<String>>,
    at: Time,
    number: Option<Id>,
    eligible: &str,
) -> Result<Vec<Found>, ErrorCode> {
    let (included, excluded) = split_query(&input.query);
    // Operators, phrases and negations can match without a shared
    // input word. Keep the general retrieval path for those queries.
    let plain = indexed_query(&input.query);
    let documents = DOCUMENTS
        .replace("ELIGIBLE_FOLDED", FOLDED)
        .replace("DOCUMENT_OF", DOCUMENT_OF)
        .replace("ELIGIBLE_OPEN", eligible)
        .replace("DOCUMENT_SCORE", SCORE)
        .replace("IS_NAMED", &named())
        .replace("CANDIDATE_CTE", if plain { CANDIDATES } else { "" })
        .replace(
            "CANDIDATE_FILTER",
            if plain {
                "o.id=ANY(ARRAY(SELECT object_id FROM candidates)) AND"
            } else {
                ""
            },
        );
    let channel = |number: u8, table: &str, order: &str| {
        format!(
            "(SELECT ref,{number} AS channel,score::float8 AS score,row_number() OVER (ORDER BY {order},ref LIKE 'fact:%',ref COLLATE \"C\") AS rank FROM {table} ORDER BY rank LIMIT 100)"
        )
    };
    let channels = [
        channel(0, "named", "score"),
        channel(1, "fts", "said DESC,score DESC"),
        channel(2, "trigram", "score DESC"),
    ];
    let sql = format!(
        "WITH {OBJECTS}, {QUERY}, {documents}, ranked AS ({})
         SELECT o.kind,o.id,o.rev,o.title,o.at,o.source_ref,r.named,o.ref IN (SELECT ref FROM fts WHERE said),r.words,r.letters,r.alike FROM
            (SELECT ref,bool_or(channel=0) AS named,min(rank) FILTER (WHERE channel=1) AS words,min(rank) FILTER (WHERE channel=2) AS letters,
                max(score) FILTER (WHERE channel=2) AS alike
             FROM ranked GROUP BY ref) r JOIN eligible o USING (ref)",
        channels.join(" UNION ALL ")
    );
    type Columns = (
        String,
        Id,
        i64,
        String,
        Time,
        Option<String>,
        bool,
        bool,
        Option<i64>,
        Option<i64>,
        Option<f64>,
    );
    let rows = sqlx::query_as::<_, Columns>(&sql)
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(input.project)
        .bind(kinds)
        .bind(at)
        .bind(&input.query)
        .bind(included)
        .bind(&excluded)
        .bind(number)
        .persistent(KEPT)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    let found = |row: Columns| Found {
        kind: row.0,
        id: row.1,
        rev: row.2,
        title: row.3,
        at: row.4,
        source_ref: row.5,
        named: row.6,
        said: row.7,
        words: row.8,
        letters: row.9,
        alike: row.10,
        near: None,
    };
    Ok(rows.into_iter().map(found).collect())
}

/// Every text was compared with the query, so those letters count. The model only adds.
fn join(mut rows: Vec<Found>, found: Vec<Found>) -> Vec<Found> {
    let place = |(n, row): (usize, &Found)| ((row.kind.clone(), row.id), n);
    let places: std::collections::HashMap<_, _> = rows.iter().enumerate().map(place).collect();
    for mut more in found {
        match places.get(&(more.kind.clone(), more.id)) {
            Some(n) => rows[*n].near = more.near,
            None if more.near.is_some() => {
                (more.letters, more.alike) = (None, None);
                rows.push(more);
            }
            None => {}
        }
    }
    rows
}

/// Short passages around the matches, marked with `**`. With a question it is the passage that
/// answers it best. What was found by its words or letters shows them: of the three nearest
/// passages the one with all of those the text has, or else the place in the text itself, which
/// may be a heading or lie where the model does not read. A passage of another text than the
/// current one is never shown. Without any match it is the start.
async fn excerpts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    hits: &[(String, Place, Found)],
    query: &str,
    question: Option<&Question>,
) -> Result<std::collections::HashMap<String, String>, ErrorCode> {
    let kinds: Vec<_> = hits.iter().map(|(_, _, h)| h.kind.clone()).collect();
    let ids: Vec<_> = hits.iter().map(|(_, _, h)| h.id).collect();
    let shows = |(_, place, h): &(String, Place, Found)| {
        place.0 > 0 || h.words.is_some() || h.near.is_none()
    };
    let shows: Vec<bool> = hits.iter().map(shows).collect();
    // The Russian dictionary reads English words too. Mark the original spelling in either case.
    let russian = query.contains(|c| matches!(c, 'А'..='я' | 'ё' | 'Ё'));
    let first = if russian { "russian" } else { "german" };
    let input = if russian {
        "zack_russian_text($6)"
    } else {
        "$6"
    };
    let web = format!(
        "websearch_to_tsquery('{first}',{input})||websearch_to_tsquery('english',$6)||websearch_to_tsquery('simple',$6)"
    );
    let read = |text: &str| {
        [first, "english", "simple"]
            .map(|c| format!("to_tsvector('{c}',{text})"))
            .join("||")
    };
    let body = "left(coalesce(o.body,''),60000)";
    let place = |config: &str| {
        format!(
            "ts_headline('{config}',{body},coalesce(w.here,w.every),
                'StartSel=**,StopSel=**,MaxFragments=2,MinWords=10,MaxWords=30,FragmentDelimiter=\" … \"')"
        )
    };
    let (passage, best) = match question {
        Some(_) => (
            "b.content",
            format!(
                "LEFT JOIN LATERAL (SELECT p.content FROM (SELECT p.* FROM (SELECT {READ} AS digest OFFSET 0) r
                    JOIN search_passages p ON p.workspace_id=$1 AND p.document_id={DOCUMENT_OF} AND p.model=$8 AND p.embedding IS NOT NULL AND p.digest=r.digest
                    WHERE p.content<>''
                    ORDER BY p.embedding <=> (SELECT $9::vector),p.ordinal LIMIT 3) p
                    WHERE w.here IS NULL OR ({}) @@ w.here
                    ORDER BY p.embedding <=> (SELECT $9::vector),p.ordinal LIMIT 1) b ON true",
                read("p.content")
            ),
        ),
        None => ("NULL::text", String::new()),
    };
    let sql = format!(
        "WITH {OBJECTS}, {ASKED}, words AS MATERIALIZED (
            SELECT string_agg(quote_literal(x),'|')::tsquery AS word FROM asked GROUP BY w
            UNION ALL SELECT {web} WHERE NOT EXISTS (SELECT FROM asked) AND numnode({web})>0
         )
         SELECT o.kind||':'||o.id,CASE WHEN {passage} IS NOT NULL
            THEN ts_headline('{first}',{passage},w.every,'StartSel=**,StopSel=**,HighlightAll=true')
            WHEN w.here IS NULL OR strpos(h.text,'**')>0 THEN h.text ELSE {} END
         FROM objects o JOIN unnest($3::text[],$4::uuid[],$5::bool[]) t(kind,id,shows) ON o.kind=t.kind AND o.id=t.id
         CROSS JOIN LATERAL (
            SELECT (string_agg('('||word::text||')','&') FILTER (WHERE x.ts @@ word))::tsquery AS here,
                coalesce(string_agg('('||word::text||')','|'),'')::tsquery AS every
            FROM words CROSS JOIN (SELECT CASE WHEN t.shows THEN {} END AS ts OFFSET 0) x
         ) w {best}
         LEFT JOIN LATERAL (SELECT {} AS text OFFSET 0) h ON {passage} IS NULL
         WHERE o.kind=ANY($3) AND o.id=ANY($4) AND {}",
        place("english"),
        read(body),
        place(first),
        open("o.kind", "o.id")
    );
    let mut rows = sqlx::query_as::<_, (String, String)>(&sql)
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(kinds)
        .bind(ids)
        .bind(shows)
        .bind(query)
        .bind(split_query(query).0);
    if let Some(question) = question {
        rows = rows
            .bind(&question.model)
            .bind(vector_literal(&question.unit));
    }
    let rows = rows
        .persistent(KEPT)
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(reference, text)| {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let short = match text.char_indices().nth(600) {
                Some((end, _)) => format!("{}…", &text[..end]),
                None => text,
            };
            (reference, short)
        })
        .collect())
}

/// Splits a web-style query into the words to match loosely and the `-excluded` terms,
/// the latter as a query of their own. Quotes and `OR` carry no meaning for trigrams.
pub(crate) fn split_query(query: &str) -> (String, String) {
    let (mut included, mut excluded) = (Vec::new(), Vec::new());
    let mut rest = query.trim_start();
    while !rest.is_empty() {
        let negated = rest.starts_with('-');
        let term = rest.trim_start_matches('-');
        let (term, tail) = match term.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => {
                let end = term.find(char::is_whitespace).unwrap_or(term.len());
                term.split_at(end)
            }
        };
        rest = tail.trim_start();
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        if negated {
            excluded.push(format!("\"{term}\""));
        } else if term != "OR" && term != "or" {
            included.push(term);
        }
    }
    (included.join(" "), excluded.join(" OR "))
}

pub(crate) fn vector_literal(unit: &[f32]) -> String {
    let values: Vec<_> = unit.iter().map(|v| format!("{v:e}")).collect();
    format!("[{}]", values.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_numbers_use_postings_but_exclusions_and_phrases_do_not() {
        for term in [
            "a.b+sales@cedarworks.test",
            "cedarworks.test",
            "+49 123-456",
            "Arden-Pierce",
        ] {
            assert!(indexed_query(term));
        }
        for term in ["-closed", "team -sales", "\"exact words\""] {
            assert!(!indexed_query(term));
        }
    }

    #[test]
    fn query_terms_split_by_polarity() {
        let split = |q| split_query(q);
        assert_eq!(
            split("Rechnung OR \"zwei Worte\""),
            ("Rechnung zwei Worte".into(), String::new())
        );
        assert_eq!(
            split("a -b -\"c d\" e-f"),
            ("a e-f".into(), "\"b\" OR \"c d\"".into())
        );
        assert_eq!(split(" - \"open"), ("open".into(), String::new()));
    }

    #[test]
    fn equal_rank_sums_tie_in_any_order() {
        let ranks = [[1, 2, 8], [2, 8, 1], [8, 1, 2], [2, 1, 8]];
        let float = |r: [i64; 3]| r.iter().map(|r| 1.0 / (60 + r) as f64).sum::<f64>();
        assert_ne!(float(ranks[0]), float(ranks[1]), "the case being guarded");
        for other in ranks {
            let (a, b) = (Rrf::new(&ranks[0]), Rrf::new(&other));
            assert_eq!(a, b);
            assert_eq!(a.wire().to_bits(), b.wire().to_bits());
        }
        // Different ranks can add up to the same value: 1/120 + 1/120 = 1/100 + 1/150.
        assert_eq!(Rrf::new(&[60, 60]), Rrf::new(&[40, 90]));
        assert!(Rrf::new(&[1, 2]) > Rrf::new(&[1, 3]));
        assert!(Rrf::new(&[100, 100, 100]) > Rrf::new(&[1]));
        assert_eq!(Rrf::new(&[1]).wire(), 1.0 / 61.0);
        let worst = Rrf::new(&[100, 100, 100]);
        let (top, bottom) = (worst.top.to_string(), worst.bottom.to_string());
        assert_eq!(Rrf::parse(&top, &bottom), Ok(worst));
        // Found by its number alone.
        assert_eq!(Rrf::parse("0", "1"), Ok(Rrf::new(&[])));
        for bad in [("1", "0"), ("-1", "2"), ("1", "4294967296")] {
            assert_eq!(Rrf::parse(bad.0, bad.1), Err(ErrorCode::InvalidInput));
        }
    }
}
