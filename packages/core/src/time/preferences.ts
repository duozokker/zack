import { t } from "@zack/i18n";
import {
  and,
  desc,
  eq,
  gte,
  inArray,
  isNotNull,
  isNull,
  lte,
} from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, forbidden, validation } from "../errors.ts";
import { formatTimeRunaway } from "../inbox-copy.ts";
import { languageOfActor } from "../language.ts";
import { defineOp, type OpContext, type RunContext } from "../ops/define.ts";
import { actorRef, datetime, recordId, stamp } from "../ops/fields.ts";
import { configuredPush, sendPush } from "../push.ts";
import { loadCalendarContexts } from "./absences.ts";
import {
  checkEditable,
  type Entry,
  humanActor,
  isTimeOwner,
  settings,
  subject,
} from "./access.ts";
import {
  dayAt,
  iso,
  localDateTime,
  localInstant,
  midnight,
  plusDays,
  timezone,
  weekday,
} from "./calendar.ts";
import { checkRemovable } from "./deletion.ts";
import { description, getEntry, viewEntries } from "./entries.ts";
import { germanState, holidayOn, normalizeState } from "./holidays.ts";
import { activeEntry, stopEntry } from "./mutations.ts";

export const clockField = z
  .string()
  .regex(/^(?:[01]\d|2[0-3]):[0-5]\d$/)
  .describe("Local clock time in HH:MM (24-hour).");

export const DEFAULT_PREFERENCE = {
  reminderEnabled: true,
  workStart: "09:00",
  workEnd: "17:30",
  reminderAfterMinutes: 30,
  reminderMaxPerDay: 3,
  cutoffTime: "20:00" as string | null,
  longRunMinutes: 480,
  holidayState: null as string | null,
  targetMinutes: null as number | null,
};

export type ResolvedPreference = {
  actorId: string;
  reminderEnabled: boolean;
  workStart: string;
  workEnd: string;
  reminderAfterMinutes: number;
  reminderMaxPerDay: number;
  cutoffTime: string | null;
  longRunMinutes: number;
  holidayState: string | null;
  targetMinutes: number | null;
  effectiveHolidayState: ReturnType<typeof normalizeState>;
};

export async function getPreference(
  ctx: OpContext,
  actorId: string,
  workspaceHolidayState?: string,
): Promise<ResolvedPreference> {
  const [row] = await ctx.db
    .select()
    .from(s.timePreference)
    .where(eq(s.timePreference.actorId, actorId));
  const wsState = workspaceHolidayState ?? (await settings(ctx)).holidayState;
  const merged = row ?? { ...DEFAULT_PREFERENCE, actorId };
  return {
    actorId,
    reminderEnabled: merged.reminderEnabled,
    workStart: merged.workStart,
    workEnd: merged.workEnd,
    reminderAfterMinutes: merged.reminderAfterMinutes,
    reminderMaxPerDay: merged.reminderMaxPerDay,
    cutoffTime: merged.cutoffTime,
    longRunMinutes: merged.longRunMinutes,
    holidayState: merged.holidayState,
    targetMinutes: merged.targetMinutes ?? null,
    effectiveHolidayState: normalizeState(merged.holidayState, wsState),
  };
}

export type RunawayState = {
  reason: "cutoff" | "long_run" | "both";
  cutoffAt: string | null;
  suggestedEndAt: string;
  elapsedMinutes: number;
  longRunMinutes: number;
  cutoffTime: string | null;
};

/**
 * Evaluate whether a running timer crossed the person's daily cut-off or
 * continuous long-run limit. Returns null when within normal bounds.
 */
export function detectRunaway(
  entry: Pick<Entry, "startedAt" | "endedAt">,
  pref: Pick<ResolvedPreference, "cutoffTime" | "longRunMinutes" | "workEnd">,
  now: Date,
  zone: string,
): RunawayState | null {
  if (entry.endedAt) return null;
  const startMs = Date.parse(entry.startedAt);
  const nowMs = now.getTime();
  if (nowMs <= startMs) return null;

  const elapsedMinutes = Math.floor((nowMs - startMs) / 60_000);
  const longRun = elapsedMinutes >= pref.longRunMinutes;

  const startDay = dayAt(startMs, zone);
  let cutoffMs: number | null = null;
  if (pref.cutoffTime) {
    let candidate = localInstant(startDay, pref.cutoffTime, zone);
    // If the person intentionally started after today's cutoff, apply next day's cutoff.
    if (candidate <= startMs) {
      candidate = localInstant(plusDays(startDay, 1), pref.cutoffTime, zone);
    }
    cutoffMs = candidate;
  }
  const pastCutoff = cutoffMs !== null && nowMs >= cutoffMs;

  if (!pastCutoff && !longRun) return null;
  const reason: RunawayState["reason"] =
    pastCutoff && longRun ? "both" : pastCutoff ? "cutoff" : "long_run";

  const longRunEndMs = startMs + pref.longRunMinutes * 60_000;
  const workEndMs = localInstant(startDay, pref.workEnd, zone);
  let suggestedEndMs =
    workEndMs > startMs && workEndMs <= nowMs
      ? workEndMs
      : pastCutoff
        ? (cutoffMs as number)
        : longRunEndMs;
  if (pastCutoff && longRun) {
    suggestedEndMs = Math.min(suggestedEndMs, cutoffMs as number, longRunEndMs);
  }
  suggestedEndMs = Math.min(nowMs, Math.max(startMs + 60_000, suggestedEndMs));

  return {
    reason,
    cutoffAt: cutoffMs !== null ? iso(cutoffMs) : null,
    suggestedEndAt: iso(suggestedEndMs),
    elapsedMinutes,
    longRunMinutes: pref.longRunMinutes,
    cutoffTime: pref.cutoffTime,
  };
}

export async function activeRunaway(
  ctx: OpContext,
  entry: Entry,
  pref?: ResolvedPreference,
): Promise<RunawayState | null> {
  if (entry.endedAt) return null;
  const resolved = pref ?? (await getPreference(ctx, entry.actorId));
  const state = detectRunaway(entry, resolved, ctx.now, timezone(ctx));
  if (!state) return null;
  const [alert] = await ctx.db
    .select()
    .from(s.timeRunawayAlert)
    .where(eq(s.timeRunawayAlert.timeEntryId, entry.id));
  if (alert?.resolution === "keep") return null;
  return state;
}

export async function clearTimeInbox(
  ctx: RunContext,
  actorId: string,
  kind: "time_reminder" | "time_runaway",
  action: string,
  timeEntryId?: string,
) {
  const items = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        eq(s.inboxItem.actorId, actorId),
        eq(s.inboxItem.kind, kind),
        isNull(s.inboxItem.clearedAt),
        timeEntryId ? eq(s.inboxItem.timeEntryId, timeEntryId) : undefined,
      ),
    );
  for (const item of items) {
    await ctx.audit.update("inbox_item", item, {
      clearedAt: stamp(ctx),
      action,
    });
  }
}

export async function sweepTimeGuardrails(ctx: RunContext) {
  const config = await settings(ctx);
  const zone = timezone(ctx);
  const today = dayAt(ctx.now, zone);
  const nowMs = ctx.now.getTime();
  const push = ctx.push ?? configuredPush;

  let remindersSent = 0;
  let runawayAlertsSent = 0;

  const humans = await ctx.db
    .select()
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "human"),
        isNull(s.actor.disabledAt),
        isNull(s.actor.removedAt),
      ),
    );
  if (!humans.length) return { remindersSent, runawayAlertsSent };

  const actorIds = humans.map((h) => h.id);
  const dayStartMs = midnight(today, zone);
  const dayEndMs = midnight(plusDays(today, 1), zone);

  const [prefs, runningEntries, todayFinished, todayLogs, calendarContexts] =
    await Promise.all([
      ctx.db
        .select()
        .from(s.timePreference)
        .where(inArray(s.timePreference.actorId, actorIds)),
      ctx.db
        .select()
        .from(s.timeEntry)
        .where(
          and(
            inArray(s.timeEntry.actorId, actorIds),
            isNull(s.timeEntry.endedAt),
          ),
        ),
      ctx.db
        .select({
          actorId: s.timeEntry.actorId,
          endedAt: s.timeEntry.endedAt,
        })
        .from(s.timeEntry)
        .where(
          and(
            inArray(s.timeEntry.actorId, actorIds),
            isNotNull(s.timeEntry.endedAt),
            gte(s.timeEntry.endedAt, iso(dayStartMs)),
            lte(s.timeEntry.startedAt, iso(dayEndMs)),
          ),
        ),
      ctx.db
        .select()
        .from(s.timeReminderLog)
        .where(
          and(
            inArray(s.timeReminderLog.actorId, actorIds),
            eq(s.timeReminderLog.day, today),
          ),
        ),
      loadCalendarContexts(ctx, config, actorIds, today, today),
    ]);

  const prefMap = new Map(prefs.map((p) => [p.actorId, p]));
  const runningByActor = new Map(runningEntries.map((e) => [e.actorId, e]));
  const logsByActor = new Map<string, (typeof todayLogs)[number][]>();
  for (const log of todayLogs) {
    const list = logsByActor.get(log.actorId) ?? [];
    list.push(log);
    logsByActor.set(log.actorId, list);
  }
  const latestEndByActor = new Map<string, number>();
  for (const row of todayFinished) {
    if (!row.endedAt) continue;
    const ms = Date.parse(row.endedAt);
    if (ms > (latestEndByActor.get(row.actorId) ?? 0)) {
      latestEndByActor.set(row.actorId, ms);
    }
  }

  const isWorkday = config.workdays.includes(weekday(today));

  // 1. Reminders when no timer runs.
  for (const person of humans) {
    const raw = prefMap.get(person.id);
    const pref: ResolvedPreference = {
      actorId: person.id,
      reminderEnabled:
        raw?.reminderEnabled ?? DEFAULT_PREFERENCE.reminderEnabled,
      workStart: raw?.workStart ?? DEFAULT_PREFERENCE.workStart,
      workEnd: raw?.workEnd ?? DEFAULT_PREFERENCE.workEnd,
      reminderAfterMinutes:
        raw?.reminderAfterMinutes ?? DEFAULT_PREFERENCE.reminderAfterMinutes,
      reminderMaxPerDay:
        raw?.reminderMaxPerDay ?? DEFAULT_PREFERENCE.reminderMaxPerDay,
      cutoffTime:
        raw !== undefined ? raw.cutoffTime : DEFAULT_PREFERENCE.cutoffTime,
      longRunMinutes: raw?.longRunMinutes ?? DEFAULT_PREFERENCE.longRunMinutes,
      holidayState: raw?.holidayState ?? DEFAULT_PREFERENCE.holidayState,
      targetMinutes: raw?.targetMinutes ?? null,
      effectiveHolidayState: normalizeState(
        raw?.holidayState,
        config.holidayState,
      ),
    };

    const running = runningByActor.get(person.id);

    // Check runaway timer for this person if running.
    if (running) {
      const runaway = detectRunaway(running, pref, ctx.now, zone);
      if (runaway) {
        const [existing] = await ctx.db
          .select()
          .from(s.timeRunawayAlert)
          .where(eq(s.timeRunawayAlert.timeEntryId, running.id));
        if (!existing) {
          const [linkedTask] = running.taskId
            ? await ctx.db
                .select({
                  id: s.task.id,
                  num: s.task.num,
                  title: s.task.title,
                })
                .from(s.task)
                .where(eq(s.task.id, running.taskId))
            : [];
          const [linkedProject] = running.projectId
            ? await ctx.db
                .select({
                  id: s.project.id,
                  slug: s.project.slug,
                  name: s.project.name,
                })
                .from(s.project)
                .where(eq(s.project.id, running.projectId))
            : [];
          await ctx.audit.insert("time_runaway_alert", {
            timeEntryId: running.id,
            actorId: person.id,
            reason: runaway.reason,
            suggestedEndAt: runaway.suggestedEndAt,
            alertedAt: stamp(ctx),
          });
          const label =
            linkedTask?.title ??
            linkedProject?.name ??
            (running.description || undefined);
          const since = localDateTime(running.startedAt, zone).slice(11, 16);
          const runawayData = {
            reason: runaway.reason,
            cutoffTime: pref.cutoffTime,
            elapsedMinutes: runaway.elapsedMinutes,
            label,
            since,
          };
          const personLanguage = await languageOfActor(ctx.db, person);
          const { title } = formatTimeRunaway(runawayData, personLanguage);
          await ctx.audit.insert("inbox_item", {
            kind: "time_runaway",
            actorId: person.id,
            timeEntryId: running.id,
            taskId: linkedTask?.id ?? null,
            projectId: linkedProject?.id ?? null,
            title,
            meta: {
              reason: runaway.reason,
              suggestedEndAt: runaway.suggestedEndAt,
              cutoffAt: runaway.cutoffAt,
              cutoffTime: pref.cutoffTime,
              elapsedMinutes: runaway.elapsedMinutes,
              startedAt: running.startedAt,
              taskNum: linkedTask?.num ?? null,
              taskTitle: linkedTask?.title ?? null,
              projectSlug: linkedProject?.slug ?? null,
              projectName: linkedProject?.name ?? null,
              description: running.description,
            },
          });
          if (push) {
            ctx.afterCommit.push((db) =>
              sendPush(db, push, person.id, (language) => {
                const copy = formatTimeRunaway(runawayData, language);
                return {
                  title: copy.title,
                  body: copy.body,
                  path: "/zeit",
                  tag: `zack-time-runaway-${running.id}`,
                };
              }),
            );
          }
          await ctx.audit.flush(
            `Warnung für laufenden Timer von @${person.handle}.`,
          );
          runawayAlertsSent++;
        }
      }
      continue;
    }

    // No timer running -> evaluate reminder rules.
    if (!pref.reminderEnabled || pref.reminderMaxPerDay <= 0) continue;
    if (!isWorkday) continue;
    if (holidayOn(today, pref.effectiveHolidayState)) continue;
    if (calendarContexts.get(person.id)?.absences.has(today)) continue;

    const workStartMs = localInstant(today, pref.workStart, zone);
    const workEndMs = localInstant(today, pref.workEnd, zone);
    if (workEndMs <= workStartMs) continue;
    if (nowMs < workStartMs || nowMs > workEndMs) continue;

    const personLogs = logsByActor.get(person.id) ?? [];
    if (personLogs.length >= pref.reminderMaxPerDay) continue;

    const latestLogMs = personLogs.reduce(
      (max, item) => Math.max(max, Date.parse(item.sentAt)),
      0,
    );
    const latestEndMs = latestEndByActor.get(person.id) ?? 0;
    const idleSince = Math.max(workStartMs, latestEndMs, latestLogMs);
    if (nowMs - idleSince < pref.reminderAfterMinutes * 60_000) continue;

    // Look up the person's most recent entry to offer one-click "Timer starten".
    const [lastEntry] = await ctx.db
      .select({
        entry: s.timeEntry,
        task: {
          id: s.task.id,
          num: s.task.num,
          title: s.task.title,
          status: s.task.status,
        },
        project: {
          id: s.project.id,
          slug: s.project.slug,
          name: s.project.name,
          archivedAt: s.project.archivedAt,
        },
      })
      .from(s.timeEntry)
      .leftJoin(s.task, eq(s.task.id, s.timeEntry.taskId))
      .leftJoin(s.project, eq(s.project.id, s.timeEntry.projectId))
      .where(eq(s.timeEntry.actorId, person.id))
      .orderBy(desc(s.timeEntry.startedAt), desc(s.timeEntry.id))
      .limit(1);

    const lastTask =
      lastEntry?.task && lastEntry.task.status !== "trash"
        ? lastEntry.task
        : null;
    const lastProject =
      lastEntry?.project && !lastEntry.project.archivedAt
        ? lastEntry.project
        : null;

    await clearTimeInbox(ctx, person.id, "time_reminder", "superseded");
    await ctx.db.insert(s.timeReminderLog).values({
      actorId: person.id,
      day: today,
      sentAt: stamp(ctx),
    });

    const idleMinutes = Math.floor((nowMs - idleSince) / 60_000);
    const contextHint = lastTask
      ? `Z-${lastTask.num} · ${lastTask.title}`
      : lastProject
        ? lastProject.name
        : null;
    // A reminder is a push and a quiet state on the shell timer, never an
    // Inbox item: it is about now, not something to work through later.
    if (push) {
      ctx.afterCommit.push((db) =>
        sendPush(db, push, person.id, (language) => ({
          title: t(language, "serverPush.timeReminderTitle"),
          body: t(language, "serverPush.timeReminderBody", {
            minutes: idleMinutes,
            hint:
              contextHint ?? t(language, "serverPush.timeReminderStartHint"),
          }),
          path: "/zeit",
          tag: `zack-time-reminder-${person.id}`,
        })),
      );
    }
    await ctx.audit.flush(`Timer-Erinnerung für @${person.handle}.`);
    remindersSent++;
  }

  return { remindersSent, runawayAlertsSent };
}

const preferencesRead = defineOp({
  name: "time.preferences",
  mcp: "code-only",
  kind: "read",
  summary:
    "Read a person's working hours, reminder, cut-off, long-run and holiday-state settings.",
  positional: ["actor"],
  input: z.strictObject({
    actor: actorRef
      .optional()
      .describe("Person handle (defaults to yourself)."),
  }),
  async handler(ctx, { actor }) {
    const me = await humanActor(ctx);
    const person = await subject(ctx, actor);
    if (person.id !== me.id && !(await isTimeOwner(ctx)))
      forbidden("Ask the workspace owner to view another person's settings.");
    const config = await settings(ctx);
    const pref = await getPreference(ctx, person.id, config.holidayState);
    return {
      actor: person.handle,
      workspaceHolidayState: config.holidayState,
      ...pref,
    };
  },
});

const preferencesUpdate = defineOp({
  name: "time.preferences_update",
  mcp: "code-only",
  kind: "write",
  summary:
    "Update working hours, no-timer reminders, daily cut-off, long-run alert or federal state.",
  input: z.strictObject({
    actor: actorRef
      .optional()
      .describe("Person handle (defaults to yourself)."),
    reminderEnabled: z
      .boolean()
      .optional()
      .describe("Enable no-timer reminders during working hours."),
    workStart: clockField
      .optional()
      .describe("Start of working hours (HH:MM)."),
    workEnd: clockField.optional().describe("End of working hours (HH:MM)."),
    reminderAfterMinutes: z
      .number()
      .int()
      .min(5)
      .max(480)
      .optional()
      .describe("Minutes without a timer or entry before reminding (5..480)."),
    reminderMaxPerDay: z
      .number()
      .int()
      .min(0)
      .max(20)
      .optional()
      .describe("Maximum reminders per day (0..20)."),
    cutoffTime: clockField
      .nullable()
      .optional()
      .describe("Daily timer cut-off time (HH:MM), or null to disable."),
    longRunMinutes: z
      .number()
      .int()
      .min(60)
      .max(1440)
      .optional()
      .describe(
        "Continuous timer minutes before asking what happened (60..1440).",
      ),
    holidayState: germanState
      .nullable()
      .optional()
      .describe(
        "German federal state override, or null to inherit workspace setting.",
      ),
    targetMinutes: z
      .number()
      .int()
      .min(0)
      .max(1440)
      .nullable()
      .optional()
      .describe(
        "Daily target minutes on workdays, or null for no target (default). Shows targets and balance only when set.",
      ),
  }),
  async handler(ctx, { actor, ...input }) {
    const person = await subject(ctx, actor, true);
    const config = await settings(ctx);
    const [existing] = await ctx.db
      .select()
      .from(s.timePreference)
      .where(eq(s.timePreference.actorId, person.id));
    const nextWorkStart =
      input.workStart ?? existing?.workStart ?? DEFAULT_PREFERENCE.workStart;
    const nextWorkEnd =
      input.workEnd ?? existing?.workEnd ?? DEFAULT_PREFERENCE.workEnd;
    if (nextWorkEnd <= nextWorkStart)
      validation("End of working hours must be after start of working hours.");

    const values = {
      ...input,
      updatedAt: stamp(ctx),
    };
    const saved = existing
      ? await ctx.audit.update("time_preference", existing, values)
      : await ctx.audit.insert("time_preference", {
          ...DEFAULT_PREFERENCE,
          ...values,
          actorId: person.id,
        });
    return {
      actor: person.handle,
      workspaceHolidayState: config.holidayState,
      actorId: saved.actorId,
      reminderEnabled: saved.reminderEnabled,
      workStart: saved.workStart,
      workEnd: saved.workEnd,
      reminderAfterMinutes: saved.reminderAfterMinutes,
      reminderMaxPerDay: saved.reminderMaxPerDay,
      cutoffTime: saved.cutoffTime,
      longRunMinutes: saved.longRunMinutes,
      holidayState: saved.holidayState,
      targetMinutes: saved.targetMinutes ?? null,
      effectiveHolidayState: normalizeState(
        saved.holidayState,
        config.holidayState,
      ),
    };
  },
});

const resolveRunaway = defineOp({
  name: "time.resolve_runaway",
  mcp: "code-only",
  kind: "write",
  summary:
    "Resolve a timer that ran past cut-off or long-run limit: keep running, cut at a time, or discard.",
  positional: ["decision"],
  input: z.strictObject({
    id: recordId
      .optional()
      .describe("Running time entry UUID (defaults to your active timer)."),
    actor: actorRef.optional(),
    decision: z
      .enum(["keep", "cut", "discard"])
      .describe("What really happened: keep, cut, or discard."),
    end: datetime
      .optional()
      .describe(
        "Cut-off timestamp when decision is cut (defaults to suggested cut-off time).",
      ),
    description: description
      .optional()
      .describe("Optional description when cutting the timer."),
  }),
  async handler(ctx, { id, actor, decision, end, description }) {
    const person = await subject(ctx, actor, true);
    const entry = id
      ? await getEntry(ctx, id)
      : await activeEntry(ctx, person.id);
    if (!entry) conflict("No running timer to resolve.");
    if (entry.endedAt) conflict("This timer has already stopped.");
    const config = await settings(ctx);
    await checkEditable(ctx, entry, config);

    const pref = await getPreference(ctx, entry.actorId, config.holidayState);
    const runaway = detectRunaway(entry, pref, ctx.now, timezone(ctx));
    const [existingAlert] = await ctx.db
      .select()
      .from(s.timeRunawayAlert)
      .where(eq(s.timeRunawayAlert.timeEntryId, entry.id));

    await clearTimeInbox(
      ctx,
      entry.actorId,
      "time_runaway",
      decision,
      entry.id,
    );

    if (decision === "keep") {
      if (existingAlert) {
        await ctx.audit.update("time_runaway_alert", existingAlert, {
          resolvedAt: stamp(ctx),
          resolution: "keep",
        });
      } else {
        await ctx.audit.insert("time_runaway_alert", {
          timeEntryId: entry.id,
          actorId: entry.actorId,
          reason: runaway?.reason ?? "long_run",
          suggestedEndAt: runaway?.suggestedEndAt ?? stamp(ctx),
          alertedAt: stamp(ctx),
          resolvedAt: stamp(ctx),
          resolution: "keep",
        });
      }
      const [view] = await viewEntries(
        ctx,
        [entry],
        config,
        await isTimeOwner(ctx),
      );
      return { decision, entry: view };
    }

    if (decision === "cut") {
      const cutAt = end
        ? iso(end)
        : (existingAlert?.suggestedEndAt ?? runaway?.suggestedEndAt);
      if (!cutAt) validation("Pass an end timestamp to cut the timer.");
      if (existingAlert) {
        await ctx.audit.update("time_runaway_alert", existingAlert, {
          resolvedAt: stamp(ctx),
          resolution: "cut",
        });
      }
      const stopped = await stopEntry(ctx, config, entry, cutAt, description);
      const [view] = await viewEntries(
        ctx,
        [stopped],
        config,
        await isTimeOwner(ctx),
      );
      return { decision, entry: view };
    }

    // decision === "discard": only a timer that ran away, by whoever may delete it.
    if (!existingAlert && !runaway)
      conflict(
        "This timer is not running away. Stop it with time.stop or delete it with time.delete.",
      );
    await checkRemovable(ctx, [entry]);
    if (existingAlert) {
      await ctx.audit.remove("time_runaway_alert", existingAlert);
    }
    await ctx.audit.remove("time_entry", entry);
    return { decision, entry: null, discardedId: entry.id };
  },
});

export const preferenceOps = [
  preferencesRead,
  preferencesUpdate,
  resolveRunaway,
] as const;
