import { inArray } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, validation } from "../errors.ts";
import { type Actor, defineOp, type RunContext } from "../ops/define.ts";
import { actorRef, date, projectRef, stamp, taskRef } from "../ops/fields.ts";
import {
  effectiveDayCapacity,
  loadCalendarContexts,
  targetMinutes,
} from "./absences.ts";
import {
  checkEditable,
  readsPersonalTime,
  type Settings,
  settings,
  subject,
} from "./access.ts";
import { checkProjectBudgets } from "./budgets.ts";
import {
  duration,
  elapsed,
  iso,
  midnight,
  parseDuration,
  plusDays,
  segments,
  spanEnd,
  timezone,
  weekday,
} from "./calendar.ts";
import { queryEntries, revision } from "./entries.ts";
import { createEntry, placement, requirement } from "./mutations.ts";
import { description } from "./tracking.ts";

export const weekDate = date.describe("ISO week Monday (YYYY-MM-DD).");
export function assertMonday(week: string) {
  if (weekday(week) !== 1) validation("Use the ISO week's Monday date.");
}
export function findWeek(ctx: RunContext, actorId: string, week: string) {
  return ctx.db.query.timeWeek.findFirst({
    where: (w, { and, eq }) => and(eq(w.actorId, actorId), eq(w.week, week)),
  });
}
type Position = { projectId: string | null; taskId: string | null };
const rowKey = ({ projectId, taskId }: Position) =>
  `${projectId ?? ""}:${taskId ?? ""}`;

async function grid(
  ctx: RunContext,
  person: Actor,
  week: string,
  config: Settings,
) {
  assertMonday(week);
  const zone = timezone(ctx);
  const start = midnight(week, zone);
  const end = midnight(plusDays(week, 7), zone);
  const rows = new Map<
    string,
    { projectId: string | null; taskId: string | null; seconds: number[] }
  >();
  const [entries, saved] = await Promise.all([
    queryEntries(ctx, { actorIds: [person.id], start, end }),
    findWeek(ctx, person.id, week),
  ]);
  const ensureRow = (position: Position) => {
    const key = rowKey(position);
    const row = rows.get(key) ?? {
      projectId: position.projectId,
      taskId: position.taskId,
      seconds: Array<number>(7).fill(0),
    };
    rows.set(key, row);
    return row;
  };
  const total = Array<number>(7).fill(0);
  const days = Array.from({ length: 7 }, (_, index) => plusDays(week, index));
  for (const row of saved?.templateRows ?? []) ensureRow(row);
  for (const { entry } of entries) {
    const row = ensureRow(entry);
    for (const part of segments(
      Math.max(start, Date.parse(entry.startedAt)),
      Math.min(end, spanEnd(entry, ctx.now)),
      zone,
    )) {
      const index = days.indexOf(part.day);
      row.seconds[index] += part.seconds;
      total[index] += part.seconds;
    }
  }
  const projects = await ctx.db
    .select({ id: s.project.id, slug: s.project.slug, name: s.project.name })
    .from(s.project)
    .where(
      inArray(
        s.project.id,
        [...rows.values()].flatMap((row) => row.projectId ?? []),
      ),
    );
  const tasks = await ctx.db
    .select({ id: s.task.id, num: s.task.num, title: s.task.title })
    .from(s.task)
    .where(
      inArray(
        s.task.id,
        [...rows.values()].flatMap((row) => row.taskId ?? []),
      ),
    );
  const contexts = await loadCalendarContexts(
    ctx,
    config,
    [person.id],
    week,
    plusDays(week, 6),
  );
  const personContext = contexts.get(person.id);
  // Colleagues see the hours an absence leaves, not what the absence was.
  const personal = await readsPersonalTime(ctx, person.id);
  const dayInfo = days.map((day) =>
    effectiveDayCapacity(config, person, day, zone, personContext),
  );
  const capacitySeconds = dayInfo.map((info) => info.seconds);
  // Targets show only for people who set their own daily target.
  const own = (await targetMinutes(ctx, [person.id])).get(person.id) ?? null;
  const target =
    own === null
      ? null
      : days.map(
          (day) =>
            effectiveDayCapacity(
              config,
              { ...person, dailyCapacityMinutes: own },
              day,
              zone,
              personContext,
            ).seconds,
        );
  return {
    actor: person.handle,
    week,
    state: saved?.state ?? ("open" as const),
    approval: saved ?? null,
    days,
    holidays: dayInfo.map((info) => info.holiday),
    absences: dayInfo.map((info) =>
      info.absence && personal
        ? {
            id: info.absence.id,
            kind: info.absence.kind,
            halfDay: info.absence.halfDay,
            note: info.absence.note,
          }
        : null,
    ),
    rows: [...rows.values()]
      .map((row) => ({
        ...row,
        project:
          projects.find((project) => project.id === row.projectId) ?? null,
        task: tasks.find((task) => task.id === row.taskId) ?? null,
      }))
      .sort(
        (a, b) =>
          (a.project?.name ?? "").localeCompare(b.project?.name ?? "") ||
          (a.task?.num ?? 0) - (b.task?.num ?? 0),
      ),
    dayTotals: total,
    /** Pass to time.approve: it fails if the week changed since. */
    revision: revision(entries),
    capacitySeconds,
    target,
    totalSeconds: total.reduce((sum, value) => sum + value, 0),
  };
}
const week = defineOp({
  name: "time.week",
  kind: "read",
  summary: "Read a person's seven-day timesheet.",
  positional: ["week"],
  input: z.strictObject({ actor: actorRef.optional(), week: weekDate }),
  async handler(ctx, { actor, week }) {
    return grid(ctx, await subject(ctx, actor), week, await settings(ctx));
  },
});

async function setCell(
  ctx: RunContext,
  config: Settings,
  person: Actor,
  day: string,
  target: Awaited<ReturnType<typeof placement>>,
  desired: number,
  text?: string,
  defaultDescription?: string,
) {
  const zone = timezone(ctx);
  const localStart = midnight(day, zone);
  const localEnd = midnight(plusDays(day, 1), zone);
  const end = Math.min(localEnd, ctx.now.getTime());
  if (end <= localStart) validation("Choose a date on or before today.");
  const projectId = target.project?.id ?? null;
  const taskId = target.task?.id ?? null;
  const entries = (
    await queryEntries(ctx, { actorIds: [person.id], start: localStart, end })
  ).map(({ entry }) => entry);
  const candidates = entries.filter(
    (entry) => entry.projectId === projectId && entry.taskId === taskId,
  );
  const manual = candidates.filter(
    (entry) =>
      entry.endedAt &&
      (entry.recordedManually ||
        entry.source === "manual" ||
        entry.cellDate === day) &&
      !entry.invoiceRef &&
      Date.parse(entry.startedAt) >= localStart &&
      Date.parse(entry.endedAt) <= localEnd,
  );
  const seconds = (entry: (typeof entries)[number]) =>
    elapsed(
      Math.max(localStart, Date.parse(entry.startedAt)),
      Math.min(end, spanEnd(entry, ctx.now)),
    );
  const current = candidates.reduce((sum, entry) => sum + seconds(entry), 0);
  await checkEditable(
    ctx,
    {
      actorId: person.id,
      startedAt: iso(localStart),
      endedAt: iso(end),
      invoiceRef: null,
    },
    config,
  );
  if (!desired) {
    for (const entry of manual) {
      await checkEditable(ctx, entry, config);
      await ctx.audit.remove("time_entry", entry);
    }
    return current - manual.reduce((sum, entry) => sum + seconds(entry), 0);
  }
  const delta = desired - current;
  if (!delta && (text === undefined || !manual.length)) return current;
  const fitsExtension = (entry: (typeof entries)[number]) => {
    const oldEnd = spanEnd(entry, ctx.now);
    const newEnd = oldEnd + delta * 1000;
    return (
      newEnd <= end &&
      entries.every(
        (other) =>
          other.id === entry.id ||
          Date.parse(other.startedAt) >= newEnd ||
          spanEnd(other, ctx.now) <= oldEnd,
      )
    );
  };
  const previous =
    manual.find(
      (entry) => entry.cellDate === day && seconds(entry) + delta >= 0,
    ) ??
    (delta <= 0
      ? manual.find((entry) => seconds(entry) + delta >= 0)
      : manual.find(fitsExtension));
  if (delta < 0 && !previous)
    conflict(
      "Reducing this cell would change multiple entries or fixed time. Edit the entries individually.",
    );
  const length = (delta + (previous ? seconds(previous) : 0)) * 1000;
  if (previous) {
    await checkEditable(ctx, previous, config);
    if (!length) {
      if (delta < 0) await ctx.audit.remove("time_entry", previous);
      else if (text !== undefined)
        await ctx.audit.update("time_entry", previous, {
          description: text,
          updatedAt: stamp(ctx),
        });
      return desired;
    }
  }
  const other = entries
    .filter((entry) => entry.id !== previous?.id)
    .sort((a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt));
  let start = previous ? Date.parse(previous.startedAt) : localStart;
  // Shortening an existing interval preserves its start even if it overlaps other time.
  if (!previous || (delta > 0 && !fitsExtension(previous))) {
    const fits =
      start + length <= end &&
      other.every(
        (entry) =>
          Date.parse(entry.startedAt) >= start + length ||
          spanEnd(entry, ctx.now) <= start,
      );
    if (!fits) {
      start = localStart;
      for (const entry of other) {
        if (Date.parse(entry.startedAt) >= start + length) break;
        start = Math.max(start, spanEnd(entry, ctx.now));
      }
    }
  }
  if (start + length > end)
    conflict(
      "There is no free interval long enough on this date. Edit the entries individually.",
    );
  const values = {
    startedAt: iso(start),
    endedAt: iso(start + length),
    taskId,
    cellDate: day,
    description:
      text ??
      (previous?.description ||
        defaultDescription ||
        (config.requireDescription
          ? (target.task?.title ?? target.project?.name ?? "Stundenzettel")
          : "")),
  };
  requirement(config, projectId, values.description, true);
  if (previous) {
    await ctx.audit.update("time_entry", previous, {
      ...values,
      updatedAt: stamp(ctx),
    });
  } else {
    await createEntry(ctx, config, person, target.project, {
      ...values,
      tags: [],
      recordedManually: true,
      source: ctx.actor.kind === "agent" ? "agent" : "manual",
    });
  }
  if (projectId) {
    await checkProjectBudgets(ctx, [projectId]);
  }
  return desired;
}
const set = defineOp({
  name: "time.set",
  kind: "write",
  summary: "Set a timesheet cell's total with a manual adjustment.",
  positional: ["date", "project", "duration"],
  input: z.strictObject({
    actor: actorRef.optional(),
    date,
    project: projectRef.nullable(),
    task: taskRef.optional(),
    duration,
    description: description.optional(),
    defaultDescription: description
      .optional()
      .describe("Used when the cell has no description yet."),
  }),
  async handler(ctx, input) {
    const person = await subject(ctx, input.actor, true);
    const target = await placement(ctx, input.project, input.task);
    const seconds = await setCell(
      ctx,
      await settings(ctx),
      person,
      input.date,
      target,
      parseDuration(input.duration),
      input.description,
      input.defaultDescription,
    );
    return {
      actor: person.handle,
      date: input.date,
      project: target.project?.slug ?? null,
      task: target.task?.num ?? null,
      seconds,
    };
  },
});
const copy = defineOp({
  name: "time.copy_week",
  kind: "write",
  summary: "Copy project and task rows to another timesheet week.",
  positional: ["from", "to"],
  input: z.strictObject({
    from: weekDate,
    to: weekDate,
    withTime: z.boolean().optional().describe("Copy the cell totals too."),
  }),
  async handler(ctx, { from, to, withTime }) {
    assertMonday(to);
    if (from === to) validation("Choose a different destination week.");
    const person = await subject(ctx);
    const config = await settings(ctx);
    const source = await grid(ctx, person, from, config);
    const target = await findWeek(ctx, person.id, to);
    const zone = timezone(ctx);
    await checkEditable(
      ctx,
      {
        actorId: person.id,
        startedAt: iso(midnight(to, zone)),
        endedAt: iso(midnight(plusDays(to, 7), zone)),
        invoiceRef: null,
      },
      config,
    );
    const rows = new Map(
      (target?.templateRows ?? []).map((row) => [rowKey(row), row]),
    );
    for (const row of source.rows)
      rows.set(rowKey(row), { projectId: row.projectId, taskId: row.taskId });
    const templateRows = [...rows.values()];
    if (target) await ctx.audit.update("time_week", target, { templateRows });
    else
      await ctx.audit.insert("time_week", {
        actorId: person.id,
        week: to,
        templateRows,
      });
    if (withTime)
      for (const row of source.rows) {
        const target = await placement(
          ctx,
          row.project?.slug ?? null,
          row.task?.num,
        );
        for (const [index, seconds] of row.seconds.entries()) {
          if (seconds > 0)
            await setCell(
              ctx,
              config,
              person,
              plusDays(to, index),
              target,
              seconds,
            );
        }
      }
    return grid(ctx, person, to, config);
  },
});
export const gridOps = [week, set, copy] as const;
