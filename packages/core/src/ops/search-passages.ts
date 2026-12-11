import { and, desc, eq, isNull, ne, sql } from "drizzle-orm";
import * as s from "../db/schema.ts";
import { sourceVisible } from "../meetings/visibility.ts";
import type { OpContext } from "./define.ts";
import { discoverableDoc, memoryVisibility } from "./memory-visibility.ts";

/** How many passages a search returns, and how long each may be. */
export const passageLimit = 5;
const passageChars = 420;
const candidates = 12;

// Question words and fillers that say nothing about where an answer is.
const stopwords = new Set(
  "aber alle als also am an auch auf aus bei bin bis bitte das dass dem den der des die dies diese doch du ein eine einen einem einer eigentlich er es für hat hatte ich ihr im in ist ja jetzt kann man mit nach nicht noch nur ob oder schon sein sich sie sind so über um und uns von vor war was wann warum welche welcher wer wie wieder wir wird wo zu zum zur and are can did does for from has have how into not that the their them they this was were what when where which who why will with you".split(
    " ",
  ),
);

/** The query's words worth matching, lowercase, at most eight. */
export function passageTerms(query: string) {
  return [
    ...new Set(
      query
        .toLowerCase()
        .split(/[^\p{L}\p{N}]+/u)
        .filter((word) => word.length >= 3 && !stopwords.has(word)),
    ),
  ].slice(0, 8);
}

// German inflection and compounds: a word matches by its first letters.
const stem = (term: string) => term.slice(0, Math.max(4, term.length - 3));

export type Passage = {
  type: "page" | "entry" | "timeline" | "source";
  title: string;
  project: string | null;
  passage: string;
  /** Where the statement comes from, as its author gave it. */
  source: string | null;
  /** When it was said or last changed, YYYY-MM-DD. */
  date: string;
  /** The form doc.remember takes to cite it, where one exists. */
  ref?: string;
  open: string;
};

type Text = Omit<Passage, "passage" | "date"> & {
  text: string | null;
  /** When it was said or last changed; ties go to the newer statement. */
  at: string | Date;
};

function day(value: string | Date) {
  return new Date(value).toISOString().slice(0, 10);
}

function plain(text: string) {
  return text
    .replace(/<[^>]+>/g, " ")
    .replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, "$2")
    .replace(/\[\[([^\]]+)\]\]/g, "$1")
    .replace(/[*_`>#]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * The paragraph of `text` that holds most of the terms, and how many. A term
 * in the record's title counts for each of its paragraphs: a page found by
 * its name answers with its first paragraph.
 */
export function bestParagraph(text: string, terms: string[], title = "") {
  const named = title.toLowerCase();
  const stems = terms.map(stem);
  let best = { passage: "", score: 0, at: -1 };
  for (const block of text.split(/\n\s*\n|\n(?=\s*[-*] )/)) {
    const paragraph = plain(block);
    if (!paragraph) continue;
    const lower = paragraph.toLowerCase();
    let score = 0;
    let at = -1;
    for (const part of stems) {
      const found = lower.indexOf(part);
      if (found < 0) {
        if (named.includes(part)) score++;
        continue;
      }
      score++;
      if (at < 0 || found < at) at = found;
    }
    if (score > best.score) best = { passage: paragraph, score, at };
  }
  if (!best.score) return best;
  const { passage } = best;
  if (passage.length <= passageChars) return best;
  const at = Math.max(best.at, 0);
  const start = Math.max(0, Math.min(at - 80, passage.length - passageChars));
  const slice = passage.slice(start, start + passageChars - 2).trim();
  return {
    ...best,
    passage: `${start > 0 ? "…" : ""}${slice}${start + passageChars - 2 < passage.length ? "…" : ""}`,
  };
}

/**
 * The paragraphs that answer a query: from pages (Stand, agent notes, text),
 * accepted Verlauf entries, timeline entries and ingested sources, each with
 * its source and date. Every subquery keeps to what the caller may read and to
 * the enabled areas; no vectors, German stemming plus a prefix track.
 */
export async function searchPassages(
  ctx: OpContext,
  input: {
    query: string;
    project?: string;
    includeArchived?: boolean;
    wiki: boolean;
  },
): Promise<Passage[]> {
  const terms = passageTerms(input.query);
  if (!terms.length) return [];
  const vis = memoryVisibility(ctx.actor);
  // A meeting's content stays with its owner (and the owner's agents) until
  // it is shared: its source, and anything that points at that source.
  const reader = ctx.actor.ownerId ?? ctx.actor.id;
  const meetingOpen = sql`not exists (select 1 from meeting m where m.source_id = ${s.timelineEntry.sourceId} and not (m.owner_id = ${reader} or m.shared_at is not null))`;
  const de = sql`to_tsquery('german', ${terms.join(" | ")})`;
  const simple = sql`to_tsquery('simple', ${terms.map((t) => `${t}:*`).join(" | ")})`;
  const matches = (text: unknown) =>
    sql`(to_tsvector('german', ${text}) @@ ${de} or to_tsvector('simple', ${text}) @@ ${simple})`;
  const rank = (text: unknown) =>
    sql`ts_rank(to_tsvector('german', ${text}), ${de}) + ts_rank(to_tsvector('simple', ${text}), ${simple})`;
  const inProject = input.project
    ? eq(s.project.slug, input.project)
    : undefined;
  const liveProject = input.includeArchived
    ? undefined
    : and(isNull(s.project.archivedAt), isNull(s.project.dormantAt));
  const pageScope = input.includeArchived
    ? and(vis.canSeeDoc(), eq(s.doc.draft, false))
    : discoverableDoc(vis);
  const docText = s.docSearchText(s.doc);
  const entryText = s.docEntry.text;
  const timelineText = sql`(${s.timelineEntry.title} || ' ' || coalesce(${s.timelineEntry.body}, ''))`;
  const sourceText = sql`(${s.source.title} || ' ' || ${s.source.text})`;

  const [pages, entries, timeline, sources] = await Promise.all([
    input.wiki
      ? ctx.db
          .select({
            slug: s.doc.slug,
            title: s.doc.title,
            project: s.project.slug,
            standMd: s.doc.standMd,
            standSources: s.doc.standSources,
            standUpdatedAt: s.doc.standUpdatedAt,
            agentNotes: s.doc.agentNotes,
            agentNotesUpdatedAt: s.doc.agentNotesUpdatedAt,
            bodyMd: s.doc.bodyMd,
            updatedAt: s.doc.updatedAt,
          })
          .from(s.doc)
          .leftJoin(s.project, eq(s.project.id, s.doc.projectId))
          .where(and(pageScope, inProject, matches(docText)))
          .orderBy(desc(rank(docText)), desc(s.doc.updatedAt))
          .limit(candidates)
      : [],
    input.wiki
      ? ctx.db
          .select({
            id: s.docEntry.id,
            at: s.docEntry.at,
            text: s.docEntry.text,
            source: s.docEntry.source,
            sourceRef: s.docEntry.sourceRef,
            saidBy: s.docEntry.saidBy,
            slug: s.doc.slug,
            title: s.doc.title,
            project: s.project.slug,
          })
          .from(s.docEntry)
          .innerJoin(s.doc, eq(s.doc.id, s.docEntry.docId))
          .leftJoin(s.project, eq(s.project.id, s.doc.projectId))
          .where(
            and(
              pageScope,
              inProject,
              eq(s.docEntry.reviewState, "accepted"),
              isNull(s.docEntry.supersededById),
              matches(entryText),
            ),
          )
          .orderBy(desc(rank(entryText)), desc(s.docEntry.at))
          .limit(candidates)
      : [],
    ctx.db
      .select({
        id: s.timelineEntry.id,
        at: s.timelineEntry.at,
        kind: s.timelineEntry.kind,
        title: s.timelineEntry.title,
        body: s.timelineEntry.body,
        project: s.project.slug,
      })
      .from(s.timelineEntry)
      .leftJoin(s.project, eq(s.project.id, s.timelineEntry.projectId))
      .where(
        and(
          vis.canSeeProject(),
          ne(s.timelineEntry.kind, "done"),
          meetingOpen,
          inProject,
          liveProject,
          matches(timelineText),
        ),
      )
      .orderBy(desc(rank(timelineText)), desc(s.timelineEntry.at))
      .limit(candidates),
    ctx.db
      .select({
        id: s.source.id,
        kind: s.source.kind,
        title: s.source.title,
        text: s.source.text,
        occurredAt: s.source.occurredAt,
        project: s.project.slug,
      })
      .from(s.source)
      .leftJoin(s.project, eq(s.project.id, s.source.projectId))
      .where(
        and(
          vis.canSeeProject(),
          ne(s.source.status, "failed"),
          sourceVisible(reader),
          inProject,
          liveProject,
          matches(sourceText),
        ),
      )
      .orderBy(desc(rank(sourceText)), desc(s.source.occurredAt))
      .limit(candidates),
  ]);

  const texts: Text[] = [
    ...pages.flatMap((page): Text[] => {
      const base = {
        type: "page" as const,
        title: page.title,
        project: page.project,
        ref: `wiki:${page.slug}`,
        open: `doc.get ${page.slug}`,
      };
      return [
        {
          ...base,
          text: page.standMd,
          source: page.standSources.join(", ") || null,
          at: page.standUpdatedAt ?? page.updatedAt,
        },
        {
          ...base,
          text: page.bodyMd,
          source: null,
          at: page.updatedAt,
        },
        {
          ...base,
          text: page.agentNotes,
          source: null,
          at: page.agentNotesUpdatedAt ?? page.updatedAt,
        },
      ];
    }),
    ...entries.map(
      (entry): Text => ({
        type: "entry",
        title: entry.title,
        project: entry.project,
        text: entry.text,
        source:
          [
            entry.saidBy && `said by ${entry.saidBy}`,
            entry.source,
            entry.sourceRef,
          ]
            .filter(Boolean)
            .join(" · ") || null,
        at: entry.at,
        ref: `entry:${entry.id}`,
        open: `doc.get ${entry.slug}`,
      }),
    ),
    ...timeline.map(
      (item): Text => ({
        type: "timeline",
        title: item.title,
        project: item.project,
        text: `${item.title}\n\n${item.body ?? ""}`,
        source: item.kind,
        at: item.at,
        open: `timeline.list${item.project ? ` ${item.project}` : ""}`,
      }),
    ),
    ...sources.map(
      (source): Text => ({
        type: "source",
        title: source.title,
        project: source.project,
        text: `${source.title}\n\n${source.text}`,
        source: source.kind,
        at: source.occurredAt,
        ref: `source:${source.id}`,
        open: `source.get ${source.id} --text`,
      }),
    ),
  ];
  const found = texts.flatMap(({ text, at, ...rest }, order) => {
    if (!text?.trim()) return [];
    const best = bestParagraph(text, terms, rest.title);
    const time = new Date(at).getTime();
    return best.score
      ? [
          {
            ...rest,
            passage: best.passage,
            date: day(at),
            score: best.score,
            time,
            order,
          },
        ]
      : [];
  });
  // Most terms first; a tie goes to the newer statement, then to the
  // candidate order the database ranked.
  found.sort(
    (a, b) => b.score - a.score || b.time - a.time || a.order - b.order,
  );
  const seen = new Set<string>();
  const result: Passage[] = [];
  for (const { score: _score, time: _time, order: _order, ...hit } of found) {
    const key = hit.passage.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    result.push(hit);
    if (result.length === passageLimit) break;
  }
  return result;
}
