//! Hybrid retrieval over authorized objects: full text, trigrams and optional vectors,
//! fused by reciprocal rank. No model is called here.
use crate::{
    Tx,
    index::{self, FOLDED},
    scope::{self, HIDDEN, OBJECTS, Viewer, object_ref},
    wire::{Cursor, count, db, from_micros, instant, nonblank, page_size, rev, word},
};
use std::cmp::Ordering;
use zack_proto::*;

/// A sum of `1 / (60 + rank)` kept as an exact fraction, because the rounded sum depends
/// on the order of its terms. Three ranks up to 100 give a denominator below 2^23.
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
        let part = |s: &str| s.parse::<u32>().ok().filter(|n| *n > 0).map(i128::from);
        let (top, bottom) = part(top).zip(part(bottom)).ok_or(ErrorCode::InvalidInput)?;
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

/// For a plain query a lexical match shares a lexeme with at least one of
/// the three dictionaries. A trigram match must share at least 30% of the
/// query's distinct grams, even if the best extent contains no other grams.
/// Combining title and body can only add candidates. All are rechecked below.
const CANDIDATES: &str = r#"terms AS MATERIALIZED (
    SELECT tsvector_to_array(to_tsvector('german',$6)||to_tsvector('english',$6)||to_tsvector('simple',$6)) AS words,
           show_trgm(fuzzy) AS grams FROM q
), candidates AS (
    SELECT object_id FROM search_sources WHERE workspace_id=$1 AND rev IS DISTINCT FROM document_rev
    UNION ALL
    SELECT e.object_id FROM (
        SELECT p.document_id FROM search_postings p
        WHERE p.workspace_id=$1 AND p.term=ANY(ARRAY(
            SELECT 'w'||unnest(words) FROM terms UNION ALL SELECT 't'||unnest(grams) FROM terms
        ))
        GROUP BY p.document_id
        HAVING bool_or(left(p.term,1)='w') OR count(*)*10 >= 3*(SELECT cardinality(grams) FROM terms)
    ) matches
    JOIN search_documents d ON d.workspace_id=$1 AND d.id=matches.document_id
    JOIN memory_entities e ON e.workspace_id=$1 AND e.id=d.entity_id
), "#;

/// `document`: the search form of every eligible object. Objects written without a
/// refresh have no current document and are folded on the fly, so nothing visible is missing.
const DOCUMENTS: &str = r#"q AS MATERIALIZED (
    SELECT websearch_to_tsquery('german',$6)||websearch_to_tsquery('english',$6)||websearch_to_tsquery('simple',$6) AS multi,
        websearch_to_tsquery('simple',$6) AS plain,
        websearch_to_tsquery('german',$8)||websearch_to_tsquery('english',$8)||websearch_to_tsquery('simple',$8) AS excluded,
        btrim(lower(regexp_replace(normalize($7),'\s+',' ','g'))) AS fuzzy
), CANDIDATE_CTE
eligible AS MATERIALIZED (
    SELECT o.*,o.kind||':'||o.id AS ref,d.id AS doc FROM objects o
    LEFT JOIN (memory_entities e JOIN search_documents d ON d.workspace_id=$1 AND d.entity_id=e.id)
        ON e.workspace_id=$1 AND e.kind=o.kind AND e.object_id=o.id AND d.source_rev=o.rev
    WHERE CANDIDATE_FILTER NOT o.archived AND ($3::uuid IS NULL OR o.project_id=$3) AND ($4::text[] IS NULL OR o.kind=ANY($4))
    AND (o.valid_from IS NULL OR o.valid_from<=$5) AND (o.valid_until IS NULL OR o.valid_until>$5)
    AND NOT EXISTS (SELECT FROM hidden h WHERE h.kind=o.kind AND h.id=o.id)
), loose AS MATERIALIZED (
    SELECT o.ref,f.title,f.body,setweight(to_tsvector('simple',f.title),'A')||setweight(to_tsvector('simple',f.body),'B') AS search,
        to_tsvector('german',f.title||' '||f.body)||to_tsvector('english',f.title||' '||f.body)||to_tsvector('simple',f.title||' '||f.body) AS ts_multi
    FROM eligible o CROSS JOIN LATERAL (SELECT title,left(body,100000) AS body FROM (SELECT ELIGIBLE_FOLDED) x) f WHERE o.doc IS NULL
), fts AS (
    SELECT ref,ts_rank_cd(ts_multi,q.multi)+ts_rank_cd(search,q.plain) AS score FROM loose,q
        WHERE ts_multi @@ q.multi OR search @@ q.plain
    UNION ALL
    SELECT o.ref,ts_rank_cd(d.ts_multi,q.multi)+ts_rank_cd(d.search,q.plain) FROM q
        JOIN search_documents d ON d.workspace_id=$1 AND (d.ts_multi @@ q.multi OR d.search @@ q.plain)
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
)"#;
/// Model and dimension are filtered before any distance is computed.
const NEAREST: &str = r#", comparable AS MATERIALIZED (
    SELECT o.ref,d.embedding FROM eligible o JOIN search_documents d ON d.workspace_id=$1 AND d.id=o.doc,q
    WHERE d.model=$9 AND d.embedding IS NOT NULL AND vector_dims(d.embedding)=$10 AND NOT d.ts_multi @@ q.excluded
), nearest AS (SELECT ref,embedding <=> $11::vector AS score FROM comparable)"#;

struct Ranked {
    kind: String,
    id: Id,
    rev: i64,
    title: String,
    at: Time,
    source_ref: Option<String>,
    rrf: Rrf,
}

pub async fn search(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    pgvector_enabled: bool,
    input: SearchInput,
) -> Result<SearchOutput, ErrorCode> {
    let size = page_size(input.limit)?;
    if input.query.contains('\0') {
        return Err(ErrorCode::InvalidInput);
    }
    let unit = input.vector.as_ref().map(unit_vector).transpose()?;
    let nearest = match unit {
        Some(unit) if pgvector_enabled && has_embeddings(tx).await? => Some(unit),
        _ => None,
    };
    let model = input.vector.as_ref().map(|v| v.model.as_str());
    let kinds = input.kinds.as_ref().filter(|k| !k.is_empty());
    let kinds: Option<Vec<String>> = kinds.map(|k| k.iter().map(word).collect());

    let filter = (
        &input.query,
        input.project,
        &kinds,
        input.as_of,
        &nearest,
        model,
    );
    let viewer = &Viewer::load(tx, auth).await?;
    let cursor = Cursor::new(viewer, "search", filter);
    let (mut at, mut after) = (instant(input.as_of), None);
    if let Some([pinned, top, bottom, reference]) = cursor.decode::<4>(input.cursor.as_deref())? {
        at = from_micros(&pinned)?;
        after = Some((Rrf::parse(&top, &bottom)?, reference));
    }

    let (included, excluded) = split_query(&input.query);
    // Score each body once. Evaluating the trigram operators and then the
    // scores for all survivors would parse the same large text twice.
    // Operators, phrases, negations and vectors can match without a shared
    // input word. Keep the general retrieval path for those queries.
    let plain = nearest.is_none()
        && input
            .query
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace());
    let documents = DOCUMENTS
        .replace("ELIGIBLE_FOLDED", FOLDED)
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
            "(SELECT ref,{number} AS channel,row_number() OVER (ORDER BY score {order},ref COLLATE \"C\") AS rank FROM {table} ORDER BY rank LIMIT 100)"
        )
    };
    let mut channels = vec![channel(1, "fts", "DESC"), channel(2, "trigram", "DESC")];
    let mut extra = "";
    if nearest.is_some() {
        extra = NEAREST;
        channels.push(channel(3, "nearest", "ASC"));
    }
    let sql = format!(
        "WITH RECURSIVE {HIDDEN}, {OBJECTS}, {documents}{extra}, ranked AS ({})
         SELECT o.kind,o.id,o.rev,o.title,o.at,o.source_ref,r.ranks FROM
            (SELECT ref,array_agg(rank ORDER BY channel) AS ranks FROM ranked GROUP BY ref) r JOIN eligible o USING (ref)",
        channels.join(" UNION ALL ")
    );
    type Row = (String, Id, i64, String, Time, Option<String>, Vec<i64>);
    let mut query = sqlx::query_as::<_, Row>(&sql)
        .bind(viewer.workspace)
        .bind(viewer.reader)
        .bind(input.project)
        .bind(&kinds)
        .bind(at)
        .bind(&input.query)
        .bind(included)
        .bind(excluded);
    if let Some(unit) = &nearest {
        query = query
            .bind(model)
            .bind(unit.len() as i32)
            .bind(vector_literal(unit));
    }
    let mut hits: Vec<(String, Ranked)> = query
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?
        .into_iter()
        .map(|(kind, id, rev, title, at, source_ref, ranks)| {
            let reference = format!("{kind}:{id}");
            let hit = Ranked {
                kind,
                id,
                rev,
                title,
                at,
                source_ref,
                rrf: Rrf::new(&ranks),
            };
            (reference, hit)
        })
        .collect();
    hits.sort_by(|a, b| b.1.rrf.cmp(&a.1.rrf).then_with(|| a.0.cmp(&b.0)));
    let total = hits.len() as i64;
    if let Some((rrf, reference)) = after {
        hits.retain(|(r, h)| h.rrf < rrf || h.rrf == rrf && *r > reference);
    }
    let more = hits.len() > size;
    hits.truncate(size);
    let next = hits.last().filter(|_| more).map(|(reference, hit)| {
        cursor.encode(&[
            at.timestamp_micros().to_string(),
            hit.rrf.top.to_string(),
            hit.rrf.bottom.to_string(),
            reference.clone(),
        ])
    });
    let mut excerpts = excerpts(tx, viewer, &hits, &input.query).await?;
    let items = hits
        .into_iter()
        .map(|(reference, hit)| {
            Ok(Hit {
                source: VersionedRef {
                    r#ref: object_ref(&hit.kind, hit.id),
                    rev: rev(hit.rev)?,
                },
                title: hit.title,
                excerpt: excerpts.remove(&reference).unwrap_or_default(),
                source_ref: hit
                    .source_ref
                    .map(|r| r.parse().map_err(|_| ErrorCode::Unavailable))
                    .transpose()?,
                rrf: hit.rrf.wire(),
                at: hit.at,
            })
        })
        .collect::<Result<Vec<_>, ErrorCode>>()?;
    Ok(List {
        items,
        cursor: next,
        total_count: count(total),
    })
}

/// Short passages around the matches, marked with `**`. Without a lexical match the
/// passage is the start of the text.
async fn excerpts(
    tx: &mut Tx<'_>,
    viewer: &Viewer,
    hits: &[(String, Ranked)],
    query: &str,
) -> Result<std::collections::HashMap<String, String>, ErrorCode> {
    let kinds: Vec<_> = hits.iter().map(|(_, h)| h.kind.clone()).collect();
    let ids: Vec<_> = hits.iter().map(|(_, h)| h.id).collect();
    let rows: Vec<(String, String)> = sqlx::query_as(&format!(
        "WITH RECURSIVE {HIDDEN}, {OBJECTS}
         SELECT o.kind||':'||o.id,ts_headline('german',left(coalesce(o.body,''),60000),
            websearch_to_tsquery('german',$5)||websearch_to_tsquery('english',$5)||websearch_to_tsquery('simple',$5),
            'StartSel=**,StopSel=**,MaxFragments=2,MinWords=10,MaxWords=30,FragmentDelimiter=\" … \"')
         FROM objects o JOIN unnest($3::text[],$4::uuid[]) t(kind,id) ON o.kind=t.kind AND o.id=t.id
         WHERE o.id=ANY($4) AND NOT EXISTS (SELECT FROM hidden h WHERE h.kind=o.kind AND h.id=o.id)"
    ))
    .bind(viewer.workspace)
    .bind(viewer.reader)
    .bind(kinds)
    .bind(ids)
    .bind(query)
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
fn split_query(query: &str) -> (String, String) {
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

/// Cosine ignores length, and pgvector computes in f32. Unit length avoids overflow
/// and underflow for every finite nonzero input.
fn unit_vector(vector: &Vector) -> Result<Vec<f32>, ErrorCode> {
    nonblank(&vector.model)?;
    let largest = vector.values.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    if !(1..=4096).contains(&vector.values.len())
        || vector.values.iter().any(|v| !v.is_finite())
        || largest == 0.0
    {
        return Err(ErrorCode::InvalidInput);
    }
    let scaled = vector.values.iter().map(|v| v / largest);
    let norm = scaled.clone().map(|v| v * v).sum::<f64>().sqrt();
    Ok(scaled.map(|v| (v / norm) as f32).collect())
}
fn vector_literal(unit: &[f32]) -> String {
    let values: Vec<_> = unit.iter().map(|v| format!("{v:e}")).collect();
    format!("[{}]", values.join(","))
}

/// The column is absent when the extension was missing at migration time.
async fn has_embeddings(tx: &mut Tx<'_>) -> Result<bool, ErrorCode> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM pg_attribute WHERE attrelid='search_documents'::regclass AND attname='embedding' AND NOT attisdropped)",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(db)
}

pub async fn embed(
    tx: &mut Tx<'_>,
    auth: AuthContext,
    pgvector_enabled: bool,
    input: MemoryEmbedInput,
) -> Result<MemoryEmbedOutput, ErrorCode> {
    let unit = unit_vector(&input.vector)?;
    let viewer = &Viewer::load(tx, auth).await?;
    scope::caller(tx, viewer).await?;
    let source = scope::resolve(tx, viewer, &input.source.r#ref).await?;
    if source.rev != input.source.rev.get() {
        return Err(ErrorCode::StaleRevision);
    }
    if !pgvector_enabled || !has_embeddings(tx).await? {
        return Err(ErrorCode::Unavailable);
    }
    let entity = index::refresh(tx, viewer.workspace, source.kind, source.id).await?;
    // A model has one dimension within an audience. Everyone gets the same answer about a
    // shared object, and only the owner of private vectors is held to them. The object's own
    // vector counts too, so its replacement cannot redefine the model.
    let private = scope::is_private(tx, viewer.workspace, &source).await?;
    let audience = if private { viewer.reader } else { Id::nil() };
    let conflict: bool = sqlx::query_scalar(&format!(
        "WITH RECURSIVE {HIDDEN}, known AS (
            SELECT vector_dims(d.embedding) AS dimensions FROM search_documents d
            JOIN memory_entities e ON e.workspace_id=$1 AND e.id=d.entity_id
            WHERE d.workspace_id=$1 AND d.model=$3 AND d.embedding IS NOT NULL
            AND NOT EXISTS (SELECT FROM hidden h WHERE h.kind=e.kind AND h.id=e.object_id)
         ) SELECT EXISTS (SELECT FROM known) AND NOT EXISTS (SELECT FROM known WHERE dimensions=$4)"
    ))
    .bind(viewer.workspace)
    .bind(audience)
    .bind(&input.vector.model)
    .bind(unit.len() as i32)
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    if conflict {
        return Err(ErrorCode::InvalidInput);
    }
    sqlx::query(
        "UPDATE search_documents SET model=$3,embedding=$4::vector WHERE workspace_id=$1 AND entity_id=$2",
    )
    .bind(viewer.workspace)
    .bind(entity)
    .bind(&input.vector.model)
    .bind(vector_literal(&unit))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(EmbeddingReceipt {
        source: input.source,
        dimensions: unit.len() as u32,
        model: input.vector.model,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        for bad in [("1", "0"), ("0", "1"), ("-1", "2"), ("1", "4294967296")] {
            assert_eq!(Rrf::parse(bad.0, bad.1), Err(ErrorCode::InvalidInput));
        }
    }

    #[test]
    fn vectors_are_checked_and_scaled() {
        let unit = |values: Vec<f64>| {
            unit_vector(&Vector {
                model: "m".into(),
                values,
            })
        };
        assert_eq!(unit(vec![3.0, 4.0]).unwrap(), [0.6, 0.8]);
        assert_eq!(unit(vec![1e300, 0.0]).unwrap(), [1.0, 0.0]);
        assert_eq!(unit(vec![0.0, 5e-324]).unwrap(), [0.0, 1.0]);
        for bad in [
            vec![],
            vec![0.0],
            vec![f64::NAN],
            vec![f64::INFINITY],
            vec![1.0; 4097],
        ] {
            assert_eq!(unit(bad), Err(ErrorCode::InvalidInput));
        }
    }
}
