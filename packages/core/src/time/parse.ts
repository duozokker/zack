import {
  formatDate,
  type Language,
  languages,
  locales,
  type Translate,
  translator,
} from "@zack/i18n";
import { and, desc, eq, inArray, isNull } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { defineOp, type OpContext } from "../ops/define.ts";
import { actorRef, date, getProject, getTask } from "../ops/fields.ts";
import { fieldLimits } from "../text-limits.ts";
import { subject } from "./access.ts";
import { dayAt, plusDays, timezone } from "./calendar.ts";
import { queryEntries } from "./entries.ts";
import { fold, parseTimePhrase, tokens } from "./phrase.ts";

const wall = new Map<string, Intl.DateTimeFormat>();
/** A local wall-clock time as "YYYY-MM-DD HH:MM". */
function wallClock(at: number, zone: string) {
  let formatter = wall.get(zone);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat("sv-SE", {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    });
    wall.set(zone, formatter);
  }
  return formatter.format(at);
}
/** The instant of a local wall-clock time, correct across DST changes. */
export function localInstant(day: string, time: string, zone: string) {
  if (time === "24:00") return localInstant(plusDays(day, 1), "00:00", zone);
  const target = Date.parse(`${day}T${time}:00Z`);
  let guess = target;
  for (let i = 0; i < 3; i++) {
    const local = Date.parse(`${wallClock(guess, zone).replace(" ", "T")}:00Z`);
    guess += target - local;
  }
  return guess;
}

const shortDay = (day: string) =>
  `${Number(day.slice(8))}.${Number(day.slice(5, 7))}.`;
/**
 * What to ask when a wall-clock time does not name one instant: it falls in
 * the hour the clocks skip, or in the hour they repeat.
 */
function unclearClock(
  day: string,
  time: string,
  zone: string,
  language: Language,
  t: Translate,
) {
  if (time === "24:00") return null;
  const at = localInstant(day, time, zone);
  const wanted = `${day} ${time}`;
  const date =
    language === "de"
      ? shortDay(day)
      : formatDate(language, day, {
          day: "numeric",
          month: "short",
          timeZone: "UTC",
        });
  if (wallClock(at, zone) !== wanted)
    return t("webTime.phraseMissingClock", { date });
  if (
    wallClock(at - 3_600_000, zone) === wanted ||
    wallClock(at + 3_600_000, zone) === wanted
  )
    return t("webTime.phraseAmbiguousClock", {
      date,
      time: time.replace(/^0/, ""),
    });
  return null;
}
const clockOf = (at: number, zone: string, language: Language) =>
  formatDate(language, at, {
    timeZone: zone,
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
const length = (seconds: number) =>
  `${Math.floor(seconds / 3600)}:${String(Math.floor(seconds / 60) % 60).padStart(2, "0")}`;
function dayName(day: string, today: string, language: Language, t: Translate) {
  if (day === today) return t("dates.today");
  if (day === plusDays(today, -1)) return t("dates.yesterday");
  return formatDate(language, day, {
    timeZone: "UTC",
    weekday: "short",
    day: "numeric",
    month: "short",
  });
}

type Candidate = {
  project: { slug: string; name: string } | null;
  task: { num: number; title: string } | null;
  description: string;
  words: string[];
};
// Prefix match on folded words: "angeb" finds "Angebot", "flockentakt" finds "Flockentakt".
const hits = (word: string, words: string[]) =>
  words.some(
    (other) =>
      other === word ||
      (word.length >= 4 && other.startsWith(word)) ||
      (other.length >= 4 && word.startsWith(other)),
  );

// Words that join or point but never identify the work.
const glue = new Set([
  "und",
  "oder",
  "mit",
  "der",
  "die",
  "das",
  "den",
  "dem",
  "fur",
  "bei",
  "kunde",
  "kunden",
  "kundin",
  "projekt",
]);

async function resolve(ctx: OpContext, personId: string, text: string) {
  const typed = tokens(text);
  const projects = await ctx.db
    .select({
      id: s.project.id,
      slug: s.project.slug,
      name: s.project.name,
      client: s.client.name,
    })
    .from(s.project)
    .leftJoin(s.client, eq(s.project.clientId, s.client.id))
    .where(isNull(s.project.archivedAt));
  const recent = await queryEntries(ctx, { actorIds: [personId], limit: 300 });
  const used = new Map<string, number>();
  recent.forEach(({ project }, index) => {
    if (project && !used.has(project.slug)) used.set(project.slug, index);
  });
  // The project whose name, slug or client the phrase names; recent use breaks ties.
  let project: (typeof projects)[number] | undefined;
  let consumed = new Set<string>();
  let best = 0;
  for (const item of projects) {
    const name = tokens(item.name);
    const slug = tokens(item.slug.replace(/-/g, " "));
    const client = tokens(item.client ?? "");
    const words = new Set<string>();
    let score = 0;
    for (const word of typed) {
      const weight = hits(word, name)
        ? 3
        : hits(word, slug)
          ? 2
          : hits(word, client)
            ? 1
            : 0;
      if (weight && word.length >= 3) {
        score += weight;
        words.add(word);
      }
    }
    const rank = (slug: string) => used.get(slug) ?? Number.MAX_SAFE_INTEGER;
    if (
      score > best ||
      (score === best &&
        score > 0 &&
        project &&
        rank(item.slug) < rank(project.slug))
    ) {
      best = score;
      project = item;
      consumed = words;
    }
  }
  const rest = typed.filter(
    (word) => !consumed.has(word) && !glue.has(word) && word.length >= 3,
  );
  // What the person did before, newest first, then their open tasks.
  const seen = new Set<string>();
  const candidates: Candidate[] = [];
  for (const row of recent) {
    const key = `${row.project?.slug}:${row.task?.num}:${fold(row.entry.description)}`;
    if (seen.has(key)) continue;
    seen.add(key);
    candidates.push({
      project: row.project && {
        slug: row.project.slug,
        name: row.project.name,
      },
      task: row.task && { num: row.task.num, title: row.task.title },
      description: row.entry.description,
      words: tokens(`${row.entry.description} ${row.task?.title ?? ""}`),
    });
  }
  const history = candidates.length;
  const open = await ctx.db
    .select({
      num: s.task.num,
      title: s.task.title,
      slug: s.project.slug,
      name: s.project.name,
    })
    .from(s.task)
    .leftJoin(s.project, eq(s.task.projectId, s.project.id))
    .where(
      and(
        eq(s.task.assigneeId, personId),
        inArray(s.task.status, ["todo", "doing", "review", "backlog"]),
      ),
    )
    .orderBy(desc(s.task.updatedAt))
    .limit(100);
  for (const task of open)
    candidates.push({
      project: task.slug ? { slug: task.slug, name: task.name ?? "" } : null,
      task: { num: task.num, title: task.title },
      description: "",
      words: tokens(task.title),
    });
  // Rows to pick from while typing: work, tasks and projects the plain words name.
  const clientOf = new Map(projects.map((item) => [item.slug, item.client]));
  const significant = typed.filter(
    (word) => !glue.has(word) && word.length >= 3,
  );
  const ranked: { found: number; order: number; choice: Choice }[] = [];
  const enough = (found: number) =>
    found > 0 && found * 2 >= significant.length;
  candidates.forEach((candidate, order) => {
    const slug = candidate.project?.slug;
    const words = [
      ...candidate.words,
      ...tokens(candidate.project?.name ?? ""),
      ...tokens((slug && clientOf.get(slug)) ?? ""),
    ];
    const found = significant.filter((word) => hits(word, words)).length;
    if (enough(found))
      ranked.push({
        found,
        order,
        choice: {
          kind: order < history ? "recent" : "task",
          project: candidate.project?.slug ?? null,
          task: candidate.task,
          description: candidate.description,
        },
      });
  });
  projects.forEach((item, order) => {
    const words = [
      ...tokens(item.name),
      ...tokens(item.slug.replace(/-/g, " ")),
      ...tokens(item.client ?? ""),
    ];
    const found = significant.filter((word) => hits(word, words)).length;
    if (enough(found))
      ranked.push({
        found,
        order:
          candidates.length + (used.get(item.slug) ?? recent.length + order),
        choice: {
          kind: "project",
          project: item.slug,
          task: null,
          description: "",
        },
      });
  });
  const choices = ranked
    .sort((a, b) => b.found - a.found || a.order - b.order)
    .map(({ choice }) => choice);

  let match: Candidate | undefined;
  let score = 0;
  for (const candidate of candidates) {
    if (project && candidate.project?.slug !== project.slug) continue;
    const found = rest.filter((word) => hits(word, candidate.words)).length;
    // Most typed words must be found, so "Angebot" never lands on an unrelated task.
    if (found > score && found * 2 >= rest.length) {
      score = found;
      match = candidate;
    }
  }
  const words = text.split(/\s+/);
  const remaining = words
    .filter(
      (word, i) =>
        !consumed.has(fold(word)) &&
        // "Angebot Kunde Flockentakt": the pointer word goes with the client.
        !(
          /^(kunde|kunden|kundin|projekt)$/i.test(word) &&
          consumed.has(fold(words[i + 1] ?? ""))
        ),
    )
    .join(" ")
    .replace(/^(?:(?:für|fuer|bei|an|am|im|zu)\s+)+/iu, "")
    .replace(/\s+(?:für|fuer|bei|an|am|im|zu)$/iu, "")
    .trim();
  const description =
    match?.description &&
    rest.every((word) => hits(word, tokens(match.description)))
      ? match.description
      : match?.task &&
          rest.every((word) => hits(word, tokens(match.task?.title ?? "")))
        ? ""
        : remaining;
  return {
    project:
      match?.project ??
      (project ? { slug: project.slug, name: project.name } : null),
    task: match?.task ?? null,
    description,
    choices,
  };
}

/**
 * Five rows at most: up to three pieces of work, then up to two projects the
 * words name (a client name finds its projects), filled up in rank order.
 */
function rows(ranked: Choice[]) {
  const work = ranked.filter((choice) => choice.kind !== "project");
  const places = ranked.filter((choice) => choice.kind === "project");
  const picked = new Set([...work.slice(0, 3), ...places.slice(0, 2)]);
  for (const choice of ranked) if (picked.size < 5) picked.add(choice);
  return ranked.filter((choice) => picked.has(choice));
}

type Choice = {
  kind: "recent" | "task" | "project";
  project: string | null;
  task: { num: number; title: string } | null;
  description: string;
};
const areas = {
  firma: "labels.tierCompany",
  produkt: "labels.tierProducts",
  beratung: "labels.tierConsulting",
} as const;

/** Area, client and billing default of projects, by slug. */
async function details(ctx: OpContext, slugs: string[], t: Translate) {
  const wanted = [...new Set(slugs)];
  if (!wanted.length) return new Map<string, Detail>();
  const rows = await ctx.db
    .select({
      slug: s.project.slug,
      name: s.project.name,
      tier: s.project.tier,
      billable: s.project.billable,
      clientId: s.client.id,
      clientName: s.client.name,
    })
    .from(s.project)
    .leftJoin(s.client, eq(s.project.clientId, s.client.id))
    .where(inArray(s.project.slug, wanted));
  return new Map(
    rows.map((row) => [
      row.slug,
      {
        slug: row.slug,
        name: row.name,
        tier: row.tier,
        area: t(areas[row.tier]),
        billable: row.billable,
        client: row.clientId
          ? { id: row.clientId, name: row.clientName ?? "" }
          : null,
      },
    ]),
  );
}
type Detail = {
  slug: string;
  name: string;
  tier: keyof typeof areas;
  area: string;
  billable: boolean;
  client: { id: string; name: string } | null;
};
/** "Töpferei Flockentakt · Brennplan · Z-4 Angebot · Beratung · abrechenbar" */
function describe(
  project: Detail | undefined,
  task: { num: number; title: string } | null,
  description: string,
  billable: boolean | undefined,
  t: Translate,
) {
  const client =
    project?.client && !fold(project.name).includes(fold(project.client.name))
      ? project.client.name
      : null;
  return [
    client,
    project?.name ?? t("webTime.ohneProjekt"),
    task ? `Z-${task.num} ${task.title}` : null,
    description && description !== task?.title ? description : null,
    project && fold(project.area) !== fold(project.name) ? project.area : null,
    (billable ?? project?.billable)
      ? t("webTime.billableLowercase")
      : t("webTime.intern"),
  ]
    .filter(Boolean)
    .join(" · ");
}

const parse = defineOp({
  name: "time.phrase",
  mcp: "code-only",
  kind: "read",
  summary:
    "Read a plain German or English phrase such as '2h gestern Angebot Flockentakt' or '9 to 11 Daily' into a ready time.start or time.add input, or say what is missing.",
  positional: ["text"],
  input: z.strictObject({
    text: z
      .string()
      .trim()
      .min(1)
      .max(fieldLimits.timePhrase)
      .describe(
        "What happened, in German or English: a duration (2h, 90 min, 1:30), an interval (9 bis 11), seit/ab 9:30, a day (gestern, Montag, 3.12.), Z-12 or #project, and the work.",
      ),
    day: date
      .optional()
      .describe("Day for phrases that name none. Defaults to today."),
    language: z
      .enum(languages)
      .optional()
      .describe(
        "Language for the preview text. Defaults to German for existing callers.",
      ),
    actor: actorRef
      .optional()
      .describe("Person handle. Defaults to your human identity."),
  }),
  async handler(ctx, { text, day, actor, language = "de" }) {
    const t = translator(language);
    const person = await subject(ctx, actor);
    const zone = timezone(ctx);
    const today = dayAt(ctx.now, zone);
    const phrase = parseTimePhrase(text, day ?? today);
    const missing: string[] = [];
    let place: Awaited<ReturnType<typeof resolve>>;
    if (phrase.task) {
      const task = await getTask(ctx, phrase.task);
      const project = task.projectId
        ? await ctx.db.query.project.findFirst({
            where: (p, { eq }) => eq(p.id, task.projectId as string),
          })
        : undefined;
      place = {
        task: { num: task.num, title: task.title },
        project: project ? { slug: project.slug, name: project.name } : null,
        description: phrase.text,
        choices: [],
      };
    } else if (phrase.project) {
      const project = await getProject(ctx, phrase.project);
      const found = await resolve(
        ctx,
        person.id,
        `${project.name} ${phrase.text}`,
      );
      place = {
        project: { slug: project.slug, name: project.name },
        task: found.project?.slug === project.slug ? found.task : null,
        description:
          found.project?.slug === project.slug
            ? found.description
            : phrase.text,
        choices: [],
      };
    } else place = await resolve(ctx, person.id, phrase.text);

    const now = Math.floor(ctx.now.getTime() / 60000) * 60000;
    let startAt: number | undefined;
    let endAt: number | undefined;
    let timer = false;
    if (phrase.invalid)
      missing.push(
        phrase.invalid.kind === "day"
          ? t("webTime.phraseInvalidDay", { text: phrase.invalid.text })
          : t("webTime.phraseInvalidClock", { text: phrase.invalid.text }),
      );
    const endDay =
      phrase.start && phrase.end && phrase.end < phrase.start
        ? plusDays(phrase.day, 1)
        : phrase.day;
    for (const [day, time] of [
      [phrase.day, phrase.start],
      [endDay, phrase.end],
    ] as const) {
      const unclear = time && unclearClock(day, time, zone, language, t);
      if (unclear) missing.push(unclear);
    }
    if (phrase.start && phrase.end && phrase.start === phrase.end)
      missing.push(t("webTime.phraseEndAfterStart"));
    else if (phrase.start && phrase.end) {
      startAt = localInstant(phrase.day, phrase.start, zone);
      endAt = localInstant(endDay, phrase.end, zone);
    } else if (phrase.start && phrase.seconds) {
      startAt = localInstant(phrase.day, phrase.start, zone);
      endAt = startAt + phrase.seconds * 1000;
    } else if (phrase.start) {
      startAt = localInstant(phrase.day, phrase.start, zone);
      if (phrase.day === today && startAt <= now) timer = true;
      else missing.push(t("webTime.phraseDurationOrEnd"));
    } else if (phrase.seconds) {
      if (phrase.day === today) {
        endAt = now;
        startAt = now - phrase.seconds * 1000;
      } else if (phrase.day < today) {
        // A forgotten block goes into the first free gap from nine on.
        const dayStart = localInstant(phrase.day, "00:00", zone);
        const dayEnd = localInstant(plusDays(phrase.day, 1), "00:00", zone);
        const busy = (
          await queryEntries(ctx, {
            actorIds: [person.id],
            start: dayStart,
            end: dayEnd,
            onlyFinished: true,
            limit: 200,
          })
        )
          .map(({ entry }) => [
            Math.max(dayStart, Date.parse(entry.startedAt)),
            Math.min(dayEnd, Date.parse(entry.endedAt as string)),
          ])
          .sort((a, b) => a[0] - b[0]);
        const need = phrase.seconds * 1000;
        let slot = localInstant(phrase.day, "09:00", zone);
        for (const [from, to] of busy) {
          if (to <= slot) continue;
          if (from - slot >= need) break;
          slot = Math.max(slot, to);
        }
        startAt = Math.min(slot, dayEnd - need);
        endAt = startAt + phrase.seconds * 1000;
      } else missing.push(t("webTime.phrasePastDay"));
    } else if (phrase.dayNamed && phrase.day !== today) {
      missing.push(t("webTime.phraseDurationOrTime"));
    } else timer = true;
    if (endAt !== undefined && startAt !== undefined && endAt <= startAt)
      missing.push(t("webTime.phraseEndAfterStart"));

    const fields = {
      ...(place.task ? { task: place.task.num } : {}),
      ...(place.project && !place.task ? { project: place.project.slug } : {}),
      ...(place.description ? { description: place.description } : {}),
      ...(phrase.billable !== undefined ? { billable: phrase.billable } : {}),
      ...(actor ? { actor } : {}),
    };
    const info = await details(
      ctx,
      [
        ...(place.project ? [place.project.slug] : []),
        ...place.choices.flatMap((choice) => choice.project ?? []),
      ],
      t,
    );
    const primary = place.project ? info.get(place.project.slug) : undefined;
    const label = describe(
      primary,
      place.task,
      place.description,
      phrase.billable,
      t,
    );
    const ready = !missing.length;
    const startTimer = ready && timer;
    const addEntry =
      ready && !timer && startAt !== undefined && endAt !== undefined;
    return {
      action: startTimer
        ? ("start" as const)
        : addEntry
          ? ("add" as const)
          : null,
      summary: startTimer
        ? `${phrase.start ? t("webTime.startTimerAt", { time: phrase.start }) : t("webTime.timerStarten")} · ${label}`
        : addEntry
          ? `${length(((endAt as number) - (startAt as number)) / 1000)} · ${dayName(phrase.day, today, language, t)} ${clockOf(startAt as number, zone, language)}–${clockOf(endAt as number, zone, language)} · ${label}`
          : t("webTime.phraseMissing", {
              details:
                language === "de"
                  ? missing.join(" und ")
                  : new Intl.ListFormat(locales[language]).format(missing),
            }),
      missing,
      day: phrase.day,
      project: primary ?? place.project,
      task: place.task,
      description: place.description,
      startedAt: startAt === undefined ? null : new Date(startAt).toISOString(),
      endedAt: endAt === undefined ? null : new Date(endAt).toISOString(),
      timer: startTimer
        ? {
            ...fields,
            ...(phrase.start
              ? { at: new Date(startAt as number).toISOString() }
              : {}),
          }
        : null,
      entry: addEntry
        ? {
            ...fields,
            start: new Date(startAt as number).toISOString(),
            end: new Date(endAt as number).toISOString(),
          }
        : null,
      // Up to five other readings of the words; each input goes to
      // time.start or time.add (per action) unchanged.
      choices: rows(
        (startTimer || addEntry ? place.choices : []).filter(
          (choice) =>
            !(
              choice.project === (place.project?.slug ?? null) &&
              choice.task?.num === place.task?.num &&
              (choice.kind === "project" ||
                choice.description === place.description)
            ),
        ),
      ).map((choice) => {
        const project = choice.project ? info.get(choice.project) : undefined;
        const own = {
          ...(choice.task ? { task: choice.task.num } : {}),
          ...(choice.project && !choice.task
            ? { project: choice.project }
            : {}),
          ...(choice.description ? { description: choice.description } : {}),
          ...(phrase.billable !== undefined
            ? { billable: phrase.billable }
            : {}),
          ...(actor ? { actor } : {}),
        };
        return {
          kind: choice.kind,
          label:
            choice.kind === "project"
              ? (project?.name ?? choice.project ?? "")
              : choice.description ||
                (choice.task
                  ? `Z-${choice.task.num} ${choice.task.title}`
                  : (project?.name ?? t("webTime.ohneProjekt"))),
          detail: describe(
            project,
            choice.kind === "project" || !choice.description
              ? null
              : choice.task,
            "",
            phrase.billable,
            t,
          ),
          project: project ?? null,
          task: choice.task,
          description: choice.description,
          input: startTimer
            ? {
                ...own,
                ...(phrase.start
                  ? { at: new Date(startAt as number).toISOString() }
                  : {}),
              }
            : {
                ...own,
                start: new Date(startAt as number).toISOString(),
                end: new Date(endAt as number).toISOString(),
              },
        };
      }),
    };
  },
});
export const parseOps = [parse] as const;
