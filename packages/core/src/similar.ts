import { and, type Column, or, type SQL, sql } from "drizzle-orm";
import type { Db } from "./db/index.ts";

/**
 * Near-duplicate text, measured by Postgres' pg_trgm: lower-cased words cut
 * into three-character pieces; similarity is the share of pieces two texts
 * have in common. Word order does not matter. Pages (findDuplicateDoc),
 * tasks and timeline entries all ask through `nearDuplicateSql`, each with
 * its thresholds.
 */
export type Thresholds = {
  /** A title this close names the same thing. */
  title: number;
  /** A body (or a page's Stand) this close says the same thing… */
  body: number;
  /** …when the new one has at least this many characters to compare. */
  minBody: number;
};

/** Pages are named by nouns: 0.55 on the title. */
export const pageThresholds: Thresholds = {
  title: 0.55,
  body: 0.5,
  minBody: 40,
};

/**
 * Tasks and timeline entries differ by their verb: "Angebot an X schicken"
 * and "Angebot an X nachfassen" score 0.59, "Termin mit X vereinbaren" and
 * "… absagen" 0.59, while reworded twins scored 0.64 to 0.82 (German titles
 * in duplicates.test.ts). Hence 0.6 on the title.
 */
export const workThresholds: Thresholds = { ...pageThresholds, title: 0.6 };

/** How much of the new body is compared. */
export const bodySample = 1200;

/**
 * The condition that a row's title or body reads like `input`, and the score
 * to order candidates by (the closer of the two). `%` lets a trigram index
 * narrow the rows first where there is one.
 */
export function nearDuplicateSql(
  columns: { title: Column | SQL; body?: Column | SQL },
  input: { title: string; body?: string | null },
  limits: Thresholds,
) {
  const name = input.title.trim().toLowerCase();
  const sample = (input.body ?? "").trim().toLowerCase().slice(0, bodySample);
  const compareBody = !!columns.body && sample.length >= limits.minBody;
  const title = sql`lower(${columns.title})`;
  const body = sql`lower(coalesce(${columns.body}, ''))`;
  const titleScore = sql<number>`similarity(${title}, ${name})`;
  const bodyScore = compareBody
    ? sql<number>`similarity(${body}, ${sample})`
    : sql<number>`0`;
  return {
    titleScore,
    match: or(
      and(sql`${title} % ${name}`, sql`${titleScore} >= ${limits.title}`),
      compareBody
        ? and(sql`${body} % ${sample}`, sql`${bodyScore} >= ${limits.body}`)
        : undefined,
    ) as SQL,
    score: sql<number>`greatest(${titleScore}, ${bodyScore})`,
  };
}

/**
 * Raises pg_trgm's `%` cut-off for the rest of this transaction to the lower
 * of `limits`, so the trigram indexes (task_title_trgm, task_body_trgm) hand
 * back only rows that can pass; every caller's thresholds are at least 0.5.
 */
export async function trigramFloor(db: Db, limits: Thresholds) {
  await db.execute(
    sql`select set_config('pg_trgm.similarity_threshold', ${String(Math.min(limits.title, limits.body))}, true)`,
  );
}

/**
 * Two titles that both carry labels (numbers or single letters), and not
 * the same ones, name different work however alike their words:
 * "Protokoll 3" and "Protokoll 4", "Variante A" and "Variante B", an
 * invoice for 11/2026 and one for 12/2026. A number is compared by value,
 * so "09.12.2026" and "9.12.2026" carry the same labels.
 */
export function differentLabels(a: string, b: string) {
  const labels = (text: string) =>
    [
      ...new Set(
        (
          text
            .toLowerCase()
            .match(/(?<![\p{L}\p{N}])(?:\p{N}+|\p{L})(?![\p{L}\p{N}])/gu) ?? []
        ).map((label) => label.replace(/^0+(?=\d)/u, "")),
      ),
    ]
      .sort()
      .join(" ");
  const left = labels(a);
  const right = labels(b);
  return !!left && !!right && left !== right;
}

/** Recognize attribution and quotes, including Markdown block quote lines. */
const citation =
  /^\s*>|["„“”»«]|\b(?:jour fixe|meeting|besprechung|protokoll|notizen|transkript|quelle|source|laut)\b/iu;

// An attributed sentence may also contain task details. Match the dated
// meeting reference separately so those details stay available for comparison.
const meetingCitation =
  /\b(?:jour fixe|meeting|besprechung|protokoll|notizen|transkript)\b[^():\n]{0,80}?\b\d{4}-\d{2}-\d{2}\b/iu;

const sentences = (text: string) =>
  text
    .split(/\n+/u)
    .flatMap((line) =>
      /^\s*[>"„»]/u.test(line) ? [line] : line.split(/(?<=[.!?])\s+/u),
    )
    .map((part) => part.replace(/\s+/gu, " ").trim())
    .filter(Boolean);

/** Drop verifiably shared source text before comparing what the tasks describe. */
export function withoutSharedSource(a: string, b: string) {
  const key = (sentence: string) => sentence.toLowerCase();
  const left = sentences(a);
  const right = sentences(b);
  const theirs = new Set(right.map(key));
  const shared = new Set(
    left
      .filter(
        (sentence) => theirs.has(key(sentence)) && citation.test(sentence),
      )
      .map(key),
  );
  const references = (parts: string[]) =>
    parts.flatMap((sentence) => {
      const match = sentence.match(meetingCitation)?.[0];
      return match ? [key(match)] : [];
    });
  const rightReferences = new Set(references(right));
  const sharedReferences = new Set(
    references(left).filter((ref) => rightReferences.has(ref)),
  );
  if (!shared.size && !sharedReferences.size) return;
  const keep = (parts: string[]) =>
    parts
      .filter((sentence) => !shared.has(key(sentence)))
      .map((sentence) =>
        sentence.replace(meetingCitation, (ref) =>
          sharedReferences.has(key(ref)) ? "" : ref,
        ),
      )
      .join(" ")
      .trim();
  return [keep(left), keep(right)] as const;
}
