import {
  type Language,
  languages,
  resolveLanguage,
  translator,
} from "@zack/i18n";
import { and, asc, eq, gte, inArray, lt, or } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { forbidden } from "../errors.ts";
import { workspaceLanguage } from "../language.ts";
import { type Actor, defineOp, type RunContext } from "../ops/define.ts";
import { actorRef, date } from "../ops/fields.ts";
import { humanActor, isTimeOwner, subject } from "./access.ts";
import {
  dayAt,
  elapsed,
  iso,
  midnight,
  plusDays,
  spanEnd,
  timezone,
} from "./calendar.ts";
import { queryEntries } from "./entries.ts";

/**
 * Extensible day-signal contract.
 *
 * Add future signal sources (for example ICS/CalDAV calendar events or local
 * activity blocks from the desktop app) by implementing `DaySignalProvider`
 * and registering it via `registerSignalProvider()` below. Providers are
 * strictly read-only: suggestions are never written as time entries without
 * explicit human confirmation.
 */
export type DaySignal = {
  fingerprint: string;
  sourceKind: string;
  title: string;
  evidence: string;
  startedAt: string;
  endedAt: string;
  projectId: string | null;
  taskId: string | null;
  description: string;
};

export type DaySignalContext = {
  ctx: RunContext;
  person: Actor;
  date: string;
  dayStart: number;
  dayEnd: number;
  zone: string;
  language?: Language;
};

export interface DaySignalProvider {
  readonly id: string;
  collect(input: DaySignalContext): Promise<DaySignal[]>;
}

const MIN_BLOCK_MS = 15 * 60_000;
const MERGE_GAP_MS = 45 * 60_000;
const COMMENT_GAP_MS = 30 * 60_000;
const DEFAULT_MEETING_MS = 30 * 60_000;
const TASK_WORK_OPS = new Set([
  "task.status",
  "task.claim",
  "task.approve",
  "task.answer",
  "task.create",
  "task.update",
]);

function clampInterval(
  startMs: number,
  endMs: number,
  minMs: number,
  maxMs: number,
): [number, number] | null {
  const sMs = Math.max(minMs, Math.min(maxMs, startMs));
  const eMs = Math.max(minMs, Math.min(maxMs, endMs));
  if (eMs <= sMs) return null;
  return [sMs, eMs];
}

function buildClusterInterval(
  firstMs: number,
  lastMs: number,
  minDurationMs: number,
  dayStart: number,
  dayEnd: number,
): [number, number] | null {
  let start = firstMs;
  let end = lastMs;
  if (end - start < minDurationMs) {
    // Prefer ending at the recorded action (work happened leading up to it).
    start = end - minDurationMs;
    if (start < dayStart) {
      start = dayStart;
      end = Math.min(dayEnd, start + minDurationMs);
    }
  }
  return clampInterval(start, end, dayStart, dayEnd);
}

function parseMetaTime(value: unknown): number | null {
  if (typeof value !== "string") return null;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function parseMetaDurationMs(
  meta: Record<string, unknown> | null,
): number | null {
  if (!meta) return null;
  if (typeof meta.durationSeconds === "number" && meta.durationSeconds > 0) {
    return meta.durationSeconds * 1000;
  }
  if (typeof meta.durationMinutes === "number" && meta.durationMinutes > 0) {
    return meta.durationMinutes * 60_000;
  }
  return null;
}

/** Extract the final timestamp from VTT/SRT transcript lines when available. */
function transcriptDurationMs(text: string): number | null {
  const matches = [
    ...text.matchAll(/(?:-->|\b)(\d{2}):(\d{2}):(\d{2})(?:[.,]\d{1,3})?/g),
  ];
  if (!matches.length) return null;
  let maxMs = 0;
  for (const m of matches) {
    const ms = (Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3])) * 1000;
    if (ms > maxMs && ms <= 12 * 3600_000) maxMs = ms;
  }
  return maxMs >= 60_000 ? maxMs : null;
}

function mentionsPerson(
  meta: Record<string, unknown> | null,
  person: Actor,
): boolean {
  const list = meta?.participants ?? meta?.attendees;
  if (!Array.isArray(list)) return false;
  const handle = person.handle.toLowerCase();
  const name = person.name.toLowerCase();
  return list.some((item) => {
    const text = String(item).toLowerCase();
    return text === handle || text === name || text.includes(handle);
  });
}

/** 1. Meetings that arrived as sources (with their start and end). */
const meetingsProvider: DaySignalProvider = {
  id: "meetings",
  async collect({ ctx, person, date, dayStart, dayEnd, language = "de" }) {
    const ownedAgents = await ctx.db
      .select({ id: s.actor.id })
      .from(s.actor)
      .where(eq(s.actor.ownerId, person.id));
    const actorIds = new Set([person.id, ...ownedAgents.map((a) => a.id)]);

    // Query sources within a wide 2-day window around the target date to catch meta.startedAt too.
    const windowStart = iso(dayStart - 86_400_000);
    const windowEnd = iso(dayEnd + 86_400_000);
    const sources = await ctx.db
      .select()
      .from(s.source)
      .where(
        and(
          gte(s.source.occurredAt, windowStart),
          lt(s.source.occurredAt, windowEnd),
        ),
      )
      .orderBy(asc(s.source.occurredAt));

    const signals: DaySignal[] = [];
    for (const src of sources) {
      const meta = (src.meta ?? null) as Record<string, unknown> | null;
      const isMeeting =
        src.kind === "transcript" ||
        Boolean(meta?.endedAt || meta?.end || meta?.meeting);
      if (!isMeeting) continue;
      const relevant =
        actorIds.has(src.createdBy) || mentionsPerson(meta, person);
      if (!relevant) continue;

      const startMs =
        parseMetaTime(meta?.startedAt) ??
        parseMetaTime(meta?.start) ??
        Date.parse(src.occurredAt);
      const explicitEnd =
        parseMetaTime(meta?.endedAt) ?? parseMetaTime(meta?.end);
      const durMs =
        explicitEnd && explicitEnd > startMs
          ? explicitEnd - startMs
          : (parseMetaDurationMs(meta) ??
            transcriptDurationMs(src.text) ??
            DEFAULT_MEETING_MS);
      const endMs = startMs + Math.max(60_000, Math.min(durMs, 8 * 3600_000));

      if (endMs <= dayStart || startMs >= dayEnd) continue;
      const interval = clampInterval(startMs, endMs, dayStart, dayEnd);
      if (!interval) continue;

      signals.push({
        fingerprint: `meeting:${src.id}`,
        sourceKind: "meeting",
        title: translator(language)("webTime.signalMeetingTitle", {
          title: src.title,
        }),
        evidence: explicitEnd
          ? translator(language)("webTime.signalMeetingSource", { date })
          : translator(language)("webTime.signalMeetingTranscript"),
        startedAt: iso(interval[0]),
        endedAt: iso(interval[1]),
        projectId: src.projectId,
        taskId: null,
        description: src.title,
      });
    }
    return signals;
  },
};

/** 2. Tasks moved or worked on by the person during the day. */
const taskEventsProvider: DaySignalProvider = {
  id: "task_events",
  async collect({ ctx, person, dayStart, dayEnd, language = "de" }) {
    const events = await ctx.db
      .select()
      .from(s.event)
      .where(
        and(
          eq(s.event.actorId, person.id),
          eq(s.event.entity, "task"),
          gte(s.event.at, iso(dayStart)),
          lt(s.event.at, iso(dayEnd)),
        ),
      )
      .orderBy(asc(s.event.at));

    const relevant = events.filter((ev) => TASK_WORK_OPS.has(ev.op));
    if (!relevant.length) return [];

    const taskIds = [...new Set(relevant.map((ev) => ev.entityId))];
    const tasks = await ctx.db
      .select({
        id: s.task.id,
        num: s.task.num,
        title: s.task.title,
        projectId: s.task.projectId,
        status: s.task.status,
      })
      .from(s.task)
      .where(inArray(s.task.id, taskIds));
    const taskMap = new Map(tasks.map((t) => [t.id, t]));

    const byTask = new Map<string, (typeof relevant)[number][]>();
    for (const ev of relevant) {
      const list = byTask.get(ev.entityId) ?? [];
      list.push(ev);
      byTask.set(ev.entityId, list);
    }

    const signals: DaySignal[] = [];
    for (const [taskId, list] of byTask) {
      const task = taskMap.get(taskId);
      if (!task || task.status === "trash") continue;

      // Check for an explicit doing -> review/done/todo span first.
      let doingStart: number | null = null;
      const used = new Set<string>();
      for (const ev of list) {
        const afterStatus = ev.after?.status;
        const atMs = Date.parse(ev.at);
        if (afterStatus === "doing") {
          doingStart = atMs;
          used.add(ev.id);
        } else if (
          doingStart !== null &&
          typeof afterStatus === "string" &&
          afterStatus !== "doing"
        ) {
          used.add(ev.id);
          const interval = buildClusterInterval(
            doingStart,
            atMs,
            MIN_BLOCK_MS,
            dayStart,
            dayEnd,
          );
          if (interval) {
            signals.push({
              fingerprint: `task-span:${task.id}:${Math.floor(interval[0] / 60_000)}`,
              sourceKind: "task_event",
              title: `Z-${task.num} ${task.title}`,
              evidence: translator(language)("webTime.signalTaskSpan", {
                status: afterStatus ?? "",
              }),
              startedAt: iso(interval[0]),
              endedAt: iso(interval[1]),
              projectId: task.projectId,
              taskId: task.id,
              description: task.title,
            });
          }
          doingStart = null;
        }
      }

      // Cluster remaining task events on this task within 45 min.
      const remaining = list.filter((ev) => !used.has(ev.id));
      const clusters: (typeof remaining)[] = [];
      for (const ev of remaining) {
        const last = clusters.at(-1);
        const tail = last?.at(-1);
        if (
          last &&
          tail &&
          Date.parse(ev.at) - Date.parse(tail.at) <= MERGE_GAP_MS
        ) {
          last.push(ev);
        } else {
          clusters.push([ev]);
        }
      }
      for (const cluster of clusters) {
        const firstMs = Date.parse(cluster[0].at);
        const tail = cluster.at(-1) ?? cluster[0];
        const lastMs = Date.parse(tail.at);
        const interval = buildClusterInterval(
          firstMs,
          lastMs,
          MIN_BLOCK_MS,
          dayStart,
          dayEnd,
        );
        if (!interval) continue;
        const ops = [...new Set(cluster.map((e) => e.op))].join(", ");
        signals.push({
          fingerprint: `task:${task.id}:${Math.floor(firstMs / (30 * 60_000))}`,
          sourceKind: "task_event",
          title: `Z-${task.num} ${task.title}`,
          evidence: translator(language)("webTime.signalTaskMoved", {
            operations: ops,
          }),
          startedAt: iso(interval[0]),
          endedAt: iso(interval[1]),
          projectId: task.projectId,
          taskId: task.id,
          description: task.title,
        });
      }
    }
    return signals;
  },
};

/** 3. Comments written by the person on tasks during the day. */
const commentsProvider: DaySignalProvider = {
  id: "comments",
  async collect({ ctx, person, dayStart, dayEnd, language = "de" }) {
    const comments = await ctx.db
      .select({
        comment: s.comment,
        task: {
          id: s.task.id,
          num: s.task.num,
          title: s.task.title,
          projectId: s.task.projectId,
          status: s.task.status,
        },
      })
      .from(s.comment)
      .innerJoin(s.task, eq(s.task.id, s.comment.taskId))
      .where(
        and(
          eq(s.comment.authorId, person.id),
          gte(s.comment.createdAt, iso(dayStart)),
          lt(s.comment.createdAt, iso(dayEnd)),
        ),
      )
      .orderBy(asc(s.comment.createdAt));

    const byTask = new Map<string, typeof comments>();
    for (const row of comments) {
      if (row.task.status === "trash") continue;
      const list = byTask.get(row.task.id) ?? [];
      list.push(row);
      byTask.set(row.task.id, list);
    }

    const signals: DaySignal[] = [];
    for (const [taskId, list] of byTask) {
      const clusters: (typeof list)[] = [];
      for (const item of list) {
        const last = clusters.at(-1);
        const tail = last?.at(-1);
        if (
          last &&
          tail &&
          Date.parse(item.comment.createdAt) -
            Date.parse(tail.comment.createdAt) <=
            COMMENT_GAP_MS
        ) {
          last.push(item);
        } else {
          clusters.push([item]);
        }
      }
      for (const cluster of clusters) {
        const task = cluster[0].task;
        const firstMs = Date.parse(cluster[0].comment.createdAt);
        const tail = cluster.at(-1) ?? cluster[0];
        const lastMs = Date.parse(tail.comment.createdAt);
        const interval = buildClusterInterval(
          firstMs,
          lastMs,
          MIN_BLOCK_MS,
          dayStart,
          dayEnd,
        );
        if (!interval) continue;
        signals.push({
          fingerprint: `comment:${taskId}:${Math.floor(firstMs / (30 * 60_000))}`,
          sourceKind: "comment",
          title: `Z-${task.num} ${task.title}`,
          evidence: translator(language)("webTime.signalComments", {
            count: cluster.length,
          }),
          startedAt: iso(interval[0]),
          endedAt: iso(interval[1]),
          projectId: task.projectId,
          taskId: task.id,
          description: task.title,
        });
      }
    }
    return signals;
  },
};

/** 4. Agent runs owned/supervised by the person on that day. */
const agentRunsProvider: DaySignalProvider = {
  id: "agent_runs",
  async collect({ ctx, person, dayStart, dayEnd, language = "de" }) {
    const ownedAgents = await ctx.db
      .select({ id: s.actor.id, handle: s.actor.handle })
      .from(s.actor)
      .where(eq(s.actor.ownerId, person.id));
    if (!ownedAgents.length) return [];

    const runs = await ctx.db
      .select({
        run: s.agentRun,
        agent: { handle: s.actor.handle },
        task: {
          id: s.task.id,
          num: s.task.num,
          title: s.task.title,
          projectId: s.task.projectId,
          status: s.task.status,
        },
      })
      .from(s.agentRun)
      .innerJoin(s.actor, eq(s.actor.id, s.agentRun.agentId))
      .innerJoin(s.task, eq(s.task.id, s.agentRun.taskId))
      .where(
        and(
          inArray(
            s.agentRun.agentId,
            ownedAgents.map((a) => a.id),
          ),
          lt(s.agentRun.createdAt, iso(dayEnd)),
          or(
            gte(s.agentRun.endedAt, iso(dayStart)),
            eq(s.agentRun.state, "running"),
          ),
        ),
      )
      .orderBy(asc(s.agentRun.createdAt));

    const signals: DaySignal[] = [];
    if (!runs.length) return signals;
    const workspaceText = translator(
      resolveLanguage({ workspace: await workspaceLanguage(ctx.db) }),
    );
    for (const { run, agent, task } of runs) {
      if (task.status === "trash") continue;
      const startMs = Date.parse(run.createdAt);
      const endMs = run.endedAt ? Date.parse(run.endedAt) : dayEnd;
      const interval = buildClusterInterval(
        Math.max(dayStart, startMs),
        Math.min(dayEnd, endMs),
        MIN_BLOCK_MS,
        dayStart,
        dayEnd,
      );
      if (!interval) continue;
      signals.push({
        fingerprint: `agent_run:${run.id}`,
        sourceKind: "agent_run",
        title: `Z-${task.num} ${task.title}`,
        evidence: translator(language)("webTime.signalAgentRun", {
          name: agent.handle,
        }),
        startedAt: iso(interval[0]),
        endedAt: iso(interval[1]),
        projectId: task.projectId,
        taskId: task.id,
        description: workspaceText("webTime.signalAgentDescription", {
          title: task.title,
        }),
      });
    }
    return signals;
  },
};

const providers: DaySignalProvider[] = [
  meetingsProvider,
  taskEventsProvider,
  commentsProvider,
  agentRunsProvider,
];

/** Register an additional read-only signal provider (e.g. calendar or desktop activity). */
export function registerSignalProvider(provider: DaySignalProvider) {
  const index = providers.findIndex((item) => item.id === provider.id);
  if (index >= 0) providers[index] = provider;
  else providers.push(provider);
}

export function listSignalProviders(): readonly DaySignalProvider[] {
  return providers;
}

function mergeSignals(signals: DaySignal[]): DaySignal[] {
  const sorted = [...signals].sort(
    (a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt),
  );
  const merged: DaySignal[] = [];
  for (const sig of sorted) {
    const prev = merged.find(
      (item) =>
        item.taskId !== null &&
        item.taskId === sig.taskId &&
        Date.parse(sig.startedAt) <= Date.parse(item.endedAt) + 15 * 60_000 &&
        Date.parse(sig.endedAt) >= Date.parse(item.startedAt) - 15 * 60_000,
    );
    if (prev) {
      const start = Math.min(
        Date.parse(prev.startedAt),
        Date.parse(sig.startedAt),
      );
      const end = Math.max(Date.parse(prev.endedAt), Date.parse(sig.endedAt));
      prev.startedAt = iso(start);
      prev.endedAt = iso(end);
      if (!prev.evidence.includes(sig.evidence)) {
        prev.evidence = `${prev.evidence} · ${sig.evidence}`;
      }
      continue;
    }
    merged.push({ ...sig });
  }
  return merged;
}

function overlapSeconds(
  startA: number,
  endA: number,
  intervals: { start: number; end: number }[],
) {
  let covered = 0;
  for (const b of intervals) {
    const start = Math.max(startA, b.start);
    const end = Math.min(endA, b.end);
    if (end > start) covered += elapsed(start, end);
  }
  return covered;
}

const suggestDay = defineOp({
  name: "time.suggest_day",
  mcp: "code-only",
  kind: "read",
  summary:
    "Propose time entries for a day from tasks moved, comments written, supervised agent runs and meetings without writing them.",
  positional: ["date"],
  input: z.strictObject({
    date: date
      .optional()
      .describe("Local date YYYY-MM-DD (defaults to today)."),
    actor: actorRef
      .optional()
      .describe("Person handle (defaults to your human identity)."),
    language: z
      .enum(languages)
      .optional()
      .describe(
        "Language for suggestion text. Defaults to German for existing callers.",
      ),
    includeDismissed: z
      .boolean()
      .optional()
      .describe("Include suggestions the person already dismissed."),
  }),
  async handler(
    ctx,
    { date: targetDate, actor, includeDismissed = false, language },
  ) {
    const zone = timezone(ctx);
    const day = targetDate ?? dayAt(ctx.now, zone);
    const me = await humanActor(ctx);
    const person = await subject(ctx, actor);
    if (person.id !== me.id && !(await isTimeOwner(ctx))) {
      forbidden(
        "Only the workspace owner can inspect another person's day suggestions.",
      );
    }
    const dayStart = midnight(day, zone);
    const dayEnd = Math.min(
      midnight(plusDays(day, 1), zone),
      ctx.now.getTime(),
    );
    if (dayEnd <= dayStart) {
      return {
        date: day,
        actor: person.handle,
        providers: providers.map((p) => p.id),
        suggestions: [],
      };
    }

    const signalCtx: DaySignalContext = {
      ctx,
      person,
      date: day,
      dayStart,
      dayEnd,
      zone,
      language,
    };

    const [collected, existingEntries, dismissals] = await Promise.all([
      Promise.all(providers.map((provider) => provider.collect(signalCtx))),
      queryEntries(ctx, {
        actorIds: [person.id],
        start: dayStart,
        end: dayEnd,
      }),
      ctx.db
        .select({ fingerprint: s.timeSuggestionDismissal.fingerprint })
        .from(s.timeSuggestionDismissal)
        .where(
          and(
            eq(s.timeSuggestionDismissal.actorId, person.id),
            eq(s.timeSuggestionDismissal.day, day),
          ),
        ),
    ]);

    const dismissedSet = new Set(dismissals.map((d) => d.fingerprint));
    const trackedIntervals = existingEntries.map(({ entry }) => ({
      start: Math.max(dayStart, Date.parse(entry.startedAt)),
      end: Math.min(dayEnd, spanEnd(entry, ctx.now)),
    }));

    const merged = mergeSignals(collected.flat());
    const projectIds = [
      ...new Set(merged.flatMap((m) => (m.projectId ? [m.projectId] : []))),
    ];
    const taskIds = [
      ...new Set(merged.flatMap((m) => (m.taskId ? [m.taskId] : []))),
    ];
    const [projects, tasks] = await Promise.all([
      projectIds.length
        ? ctx.db
            .select({
              id: s.project.id,
              slug: s.project.slug,
              name: s.project.name,
              billable: s.project.billable,
            })
            .from(s.project)
            .where(inArray(s.project.id, projectIds))
        : [],
      taskIds.length
        ? ctx.db
            .select({
              id: s.task.id,
              num: s.task.num,
              title: s.task.title,
            })
            .from(s.task)
            .where(inArray(s.task.id, taskIds))
        : [],
    ]);
    const projectMap = new Map(projects.map((p) => [p.id, p]));
    const taskMap = new Map(tasks.map((t) => [t.id, t]));

    const suggestions = [];
    for (const sig of merged) {
      const startMs = Date.parse(sig.startedAt);
      const endMs = Date.parse(sig.endedAt);
      const seconds = elapsed(startMs, endMs);
      if (seconds < 60) continue;
      // Skip intervals already mostly covered by recorded entries.
      const covered = overlapSeconds(startMs, endMs, trackedIntervals);
      if (covered >= seconds * 0.5) continue;

      const dismissed = dismissedSet.has(sig.fingerprint);
      if (dismissed && !includeDismissed) continue;

      const project = sig.projectId
        ? (projectMap.get(sig.projectId) ?? null)
        : null;
      const task = sig.taskId ? (taskMap.get(sig.taskId) ?? null) : null;
      suggestions.push({
        fingerprint: sig.fingerprint,
        sourceKind: sig.sourceKind,
        title: sig.title,
        evidence: sig.evidence,
        startedAt: sig.startedAt,
        endedAt: sig.endedAt,
        seconds,
        description: sig.description,
        billable: project?.billable ?? false,
        project,
        task,
        dismissed,
      });
    }

    return {
      date: day,
      actor: person.handle,
      providers: providers.map((p) => p.id),
      suggestions,
    };
  },
});

const suggestionDismiss = defineOp({
  name: "time.suggestion_dismiss",
  mcp: "code-only",
  kind: "write",
  summary: "Dismiss or restore a day time suggestion.",
  positional: ["date", "fingerprint"],
  input: z.strictObject({
    date: date.describe("Local date YYYY-MM-DD."),
    fingerprint: z
      .string()
      .trim()
      .min(1)
      .max(200)
      .describe("Suggestion fingerprint from time.suggest_day."),
    actor: actorRef.optional(),
    restore: z
      .boolean()
      .optional()
      .describe("Set true to un-dismiss a previously dismissed suggestion."),
  }),
  async handler(ctx, { date: day, fingerprint, actor, restore = false }) {
    const person = await subject(ctx, actor, true);
    const [existing] = await ctx.db
      .select()
      .from(s.timeSuggestionDismissal)
      .where(
        and(
          eq(s.timeSuggestionDismissal.actorId, person.id),
          eq(s.timeSuggestionDismissal.day, day),
          eq(s.timeSuggestionDismissal.fingerprint, fingerprint),
        ),
      );
    if (restore) {
      if (existing)
        await ctx.audit.remove("time_suggestion_dismissal", existing);
      return { date: day, fingerprint, dismissed: false };
    }
    if (!existing) {
      await ctx.audit.insert("time_suggestion_dismissal", {
        actorId: person.id,
        day,
        fingerprint,
      });
    }
    return { date: day, fingerprint, dismissed: true };
  },
});

export const signalOps = [suggestDay, suggestionDismiss] as const;
