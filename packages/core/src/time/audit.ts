import { and, eq, inArray, isNull, lte, min, ne, sql } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { forbidden, validation } from "../errors.ts";
import { defineOp, type RunContext } from "../ops/define.ts";
import { actorRef } from "../ops/fields.ts";
import { effectiveDayCapacity, loadCalendarContexts } from "./absences.ts";
import {
  humanActor,
  type Settings,
  settings,
  subject,
  timeOwner,
} from "./access.ts";
import {
  dayAt,
  elapsed,
  iso,
  midnight,
  monday,
  plusDays,
  segments,
  spanEnd,
  timezone,
  weekday,
} from "./calendar.ts";
import {
  calculations,
  type EntryRow,
  entryView,
  filterFields,
  queryEntries,
  revision,
} from "./entries.ts";
import { period, periodFields } from "./workflow.ts";

const hour = 3600;
const thresholds = {
  entrySeconds: 10 * hour,
  runningSeconds: 12 * hour,
  daySeconds: 10 * hour,
  underCapacityShare: 0.5,
  lateDays: 7,
  easyTaskSeconds: 4 * hour,
  otherTaskSeconds: 16 * hour,
};
type Bounds = { start: number; end: number };
type Person = {
  id: string;
  handle: string;
  name: string;
  dailyCapacityMinutes: number | null;
};
type FindingKind =
  | "overlap"
  | "long_entry"
  | "long_timer"
  | "missing_day"
  | "long_day"
  | "low_capacity"
  | "billable_without_description"
  | "archived_project"
  | "trashed_task"
  | "late_change"
  | "changed_after_approval"
  | "changed_after_invoice"
  | "duplicate"
  | "weekend"
  | "task_over_weight"
  | "after_done"
  | "agent_written";
type Finding = {
  kind: FindingKind;
  severity: "info" | "warning" | "error";
  people: string[];
  entries: string[];
  tasks: number[];
  date?: string;
  numbers: Record<string, number | string>;
};
type Slice = { start: number; end: number; row: EntryRow };
const unique = <T>(values: T[]) => [...new Set(values)];

function parts(ctx: RunContext, bounds: Bounds, row: EntryRow) {
  return segments(
    Math.max(bounds.start, Date.parse(row.entry.startedAt)),
    Math.min(bounds.end, spanEnd(row.entry, ctx.now)),
    timezone(ctx),
  );
}
function dates(ctx: RunContext, bounds: Bounds) {
  const zone = timezone(ctx);
  const end = dayAt(bounds.end - 1, zone);
  const start = dayAt(bounds.start, zone);
  if (Date.parse(end) - Date.parse(start) > 3660 * 86400000)
    validation("Choose a range of at most ten years.");
  const days = [];
  for (let day = start; day <= end; day = plusDays(day, 1)) days.push(day);
  return days;
}

function daySlices(ctx: RunContext, bounds: Bounds, entries: EntryRow[]) {
  const days = new Map<string, Slice[]>();
  for (const row of entries)
    for (const part of parts(ctx, bounds, row)) {
      const key = `${row.person.id}:${part.day}`;
      const list = days.get(key) ?? [];
      list.push({ ...part, row });
      days.set(key, list);
    }
  return days;
}
function unionSeconds(slices: Slice[]) {
  let total = 0;
  let end = -Infinity;
  for (const span of [...slices].sort((a, b) => a.start - b.start)) {
    total += elapsed(Math.max(span.start, end), span.end);
    end = Math.max(end, span.end);
  }
  return total;
}
async function activity(ctx: RunContext, people: Person[]) {
  const rows = await ctx.db
    .select({
      actorId: s.timeEntry.actorId,
      first: min(s.timeEntry.startedAt),
      last: sql<string>`max(coalesce(${s.timeEntry.endedAt}, ${s.timeEntry.startedAt}))`,
    })
    .from(s.timeEntry)
    .where(
      inArray(
        s.timeEntry.actorId,
        people.map(({ id }) => id),
      ),
    )
    .groupBy(s.timeEntry.actorId);
  return new Map(rows.map((row) => [row.actorId, row]));
}
async function peopleInScope(ctx: RunContext, actorId?: string) {
  return ctx.db
    .select({
      id: s.actor.id,
      handle: s.actor.handle,
      name: s.actor.name,
      dailyCapacityMinutes: s.actor.dailyCapacityMinutes,
      disabledAt: s.actor.disabledAt,
      removedAt: s.actor.removedAt,
    })
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "human"),
        actorId ? eq(s.actor.id, actorId) : undefined,
      ),
    )
    .orderBy(s.actor.handle);
}
async function inspect(
  ctx: RunContext,
  config: Settings,
  bounds: Bounds,
  people: Awaited<ReturnType<typeof peopleInScope>>,
  entries: EntryRow[],
) {
  const findings: Finding[] = [];
  const zone = timezone(ctx);
  const days = dates(ctx, bounds);
  const today = dayAt(ctx.now, zone);
  const scopedActors = people.map(({ id }) => id);
  const saved = await ctx.db
    .select()
    .from(s.timeWeek)
    .where(
      and(
        inArray(s.timeWeek.actorId, scopedActors),
        eq(s.timeWeek.state, "approved"),
        lte(s.timeWeek.week, monday(days.at(-1) ?? today)),
      ),
    );
  const approved = new Map(
    saved.map((row) => [`${row.actorId}:${row.week}`, row]),
  );
  const firstTime = await activity(ctx, people);
  const calendarContexts = days.length
    ? await loadCalendarContexts(
        ctx,
        config,
        scopedActors,
        days[0],
        days[days.length - 1],
      )
    : new Map();
  const slices = daySlices(ctx, bounds, entries);
  const add = (
    kind: FindingKind,
    severity: Finding["severity"],
    rows: EntryRow[],
    numbers: Finding["numbers"],
    date?: string,
    fallbackPeople: string[] = [],
  ) => {
    findings.push({
      kind,
      severity,
      people: unique([
        ...rows.map((row) => row.person.handle),
        ...fallbackPeople,
      ]),
      entries: unique(rows.map(({ entry }) => entry.id)),
      tasks: unique(rows.flatMap(({ task }) => (task ? [task.num] : []))),
      ...(date ? { date } : {}),
      numbers,
    });
  };
  const duplicate = new Map<string, EntryRow[]>();
  const historyAgents = await agentWrites(ctx, entries);
  for (const row of entries) {
    const { entry, task, project } = row;
    const day = dayAt(entry.startedAt, zone);
    const start = Date.parse(entry.startedAt);
    const end = spanEnd(entry, ctx.now);
    const seconds = elapsed(start, end);
    if (entry.endedAt && seconds > thresholds.entrySeconds)
      add(
        "long_entry",
        "warning",
        [row],
        { seconds, thresholdSeconds: thresholds.entrySeconds },
        day,
      );
    if (!entry.endedAt && seconds > thresholds.runningSeconds)
      add(
        "long_timer",
        "error",
        [row],
        { seconds, thresholdSeconds: thresholds.runningSeconds },
        day,
      );
    if (entry.endedAt && entry.billable && !entry.description.trim())
      add("billable_without_description", "warning", [row], { seconds }, day);
    if (project?.archivedAt)
      add(
        "archived_project",
        "warning",
        [row],
        { archivedAt: iso(project.archivedAt) },
        day,
      );
    if (task?.trashedAt)
      add(
        "trashed_task",
        "warning",
        [row],
        { trashedAt: iso(task.trashedAt) },
        day,
      );
    const workFinished = dayAt(Math.max(start, end - 1), zone);
    const changed = dayAt(entry.updatedAt, zone);
    const lateDays =
      (Date.parse(changed) - Date.parse(workFinished)) / 86400000;
    if (lateDays > thresholds.lateDays)
      add(
        "late_change",
        "info",
        [row],
        { lateDays, thresholdDays: thresholds.lateDays },
        day,
      );
    const touchedWeeks = unique(
      segments(start, end, zone).map(({ day }) => monday(day)),
    );
    for (const week of touchedWeeks) {
      const decision = approved.get(`${entry.actorId}:${week}`)?.decidedAt;
      if (decision && Date.parse(entry.updatedAt) > Date.parse(decision))
        add(
          "changed_after_approval",
          "error",
          [row],
          { approvedAt: iso(decision), updatedAt: iso(entry.updatedAt) },
          week,
        );
    }
    if (
      entry.invoicedAt &&
      Date.parse(entry.updatedAt) > Date.parse(entry.invoicedAt)
    )
      add(
        "changed_after_invoice",
        "error",
        [row],
        {
          invoicedAt: iso(entry.invoicedAt),
          updatedAt: iso(entry.updatedAt),
          invoiceRef: entry.invoiceRef ?? "",
        },
        day,
      );
    if (task?.doneAt && end > Date.parse(task.doneAt))
      add(
        "after_done",
        "warning",
        [row],
        {
          seconds: elapsed(Math.max(start, Date.parse(task.doneAt)), end),
          doneAt: iso(task.doneAt),
        },
        day,
      );
    if (entry.source === "agent" || historyAgents.has(entry.id))
      add(
        "agent_written",
        "info",
        [row],
        { agent: historyAgents.get(entry.id) ?? entry.createdBy, seconds },
        day,
      );
    if (entry.endedAt) {
      const key = JSON.stringify([
        entry.actorId,
        entry.projectId,
        entry.taskId,
        start,
        end,
        entry.description,
        entry.billable,
        [...entry.tags].sort(),
      ]);
      const same = duplicate.get(key) ?? [];
      same.push(row);
      duplicate.set(key, same);
    }
  }
  for (const rows of duplicate.values())
    if (rows.length > 1)
      add("duplicate", "warning", rows, { count: rows.length });
  for (const person of people) {
    const timeline = entries
      .filter(({ entry }) => entry.actorId === person.id)
      .map((row) => ({
        row,
        start: Math.max(bounds.start, Date.parse(row.entry.startedAt)),
        end: Math.min(bounds.end, spanEnd(row.entry, ctx.now)),
      }))
      .filter(({ start, end }) => end > start)
      .sort((a, b) => a.start - b.start);
    let active: typeof timeline = [];
    for (const next of timeline) {
      active = active.filter((previous) => previous.end > next.start);
      for (const previous of active) {
        const seconds = elapsed(next.start, Math.min(next.end, previous.end));
        if (seconds < 120) continue;
        add(
          "overlap",
          "error",
          [previous.row, next.row],
          { seconds },
          dayAt(next.start, zone),
        );
      }
      active.push(next);
    }
    const first = firstTime.get(person.id)?.first;
    const personContext = calendarContexts.get(person.id);
    for (const day of days) {
      const dayRows = slices.get(`${person.id}:${day}`) ?? [];
      const seconds = unionSeconds(dayRows);
      const rows = dayRows.map(({ row }) => row);
      const dayCap = effectiveDayCapacity(
        config,
        person,
        day,
        zone,
        personContext,
      );
      const capacitySeconds = dayCap.seconds;
      if (seconds > thresholds.daySeconds)
        add(
          "long_day",
          "warning",
          rows,
          { seconds, thresholdSeconds: thresholds.daySeconds },
          day,
        );
      if (seconds && weekday(day) >= 6)
        add("weekend", "info", rows, { seconds }, day);
      const complete =
        midnight(day, zone) >= bounds.start &&
        midnight(plusDays(day, 1), zone) <= bounds.end;
      const eligible =
        first &&
        day >= dayAt(first, zone) &&
        day < today &&
        (!person.disabledAt || day < dayAt(person.disabledAt, zone)) &&
        config.workdays.includes(weekday(day));
      if (!complete || !eligible || capacitySeconds === 0) continue;
      if (!seconds)
        add("missing_day", "warning", [], { seconds, capacitySeconds }, day, [
          person.handle,
        ]);
      else if (seconds < capacitySeconds * thresholds.underCapacityShare)
        add(
          "low_capacity",
          "info",
          rows,
          {
            seconds,
            capacitySeconds,
            thresholdShare: thresholds.underCapacityShare,
          },
          day,
        );
    }
  }
  const taskIds = unique(entries.flatMap(({ task }) => task?.id ?? []));
  const allTaskRows = taskIds.length
    ? await queryEntries(ctx, { taskIds, actorIds: scopedActors })
    : [];
  const taskRows = new Map<string, EntryRow[]>();
  for (const row of allTaskRows) {
    if (!row.task) continue;
    const rows = taskRows.get(row.task.id) ?? [];
    rows.push(row);
    taskRows.set(row.task.id, rows);
  }
  for (const rows of taskRows.values()) {
    const seconds = rows.reduce(
      (sum, { entry }) =>
        sum + elapsed(Date.parse(entry.startedAt), spanEnd(entry, ctx.now)),
      0,
    );
    const thresholdSeconds =
      rows[0].task?.weight === "easy"
        ? thresholds.easyTaskSeconds
        : thresholds.otherTaskSeconds;
    if (seconds > thresholdSeconds)
      add("task_over_weight", "warning", rows, { seconds, thresholdSeconds });
  }
  return findings;
}

async function agentWrites(ctx: RunContext, entries: EntryRow[]) {
  if (!entries.length) return new Map<string, string>();
  const ids = entries.map(({ entry }) => entry.id);
  const records = await ctx.db
    .select({ handle: s.actor.handle, changes: s.event.changes })
    .from(s.event)
    .innerJoin(s.actor, eq(s.actor.id, s.event.actorId))
    .where(
      and(
        eq(s.actor.kind, "agent"),
        ne(s.event.op, "history.revert"),
        sql`exists (
      select 1 from jsonb_array_elements(${s.event.changes}) as change
      where change->>'entity' = 'time_entry' and change->'after' <> 'null'::jsonb
      and change->>'id' = any(array[${sql.join(
        ids.map((id) => sql`${id}`),
        sql`,`,
      )}]::text[])
    )`,
      ),
    );
  const results = new Map<string, string>();
  for (const record of records)
    for (const change of record.changes) {
      if (change.entity !== "time_entry" || !change.after) continue;
      if (change.before && change.before.updatedAt === change.after.updatedAt)
        continue;
      results.set(change.id, record.handle);
    }
  return results;
}

export const audit = defineOp({
  name: "time.audit",
  kind: "read",
  summary: "Find recording anomalies, policy exceptions and gaps.",
  input: z.strictObject({
    ...periodFields,
    actor: actorRef.optional(),
    tasks: filterFields.tasks,
    projects: filterFields.projects,
  }),
  async handler(ctx, { from, to, actor, tasks, projects }) {
    const me = await humanActor(ctx);
    const selected = actor
      ? await subject(ctx, actor)
      : me.role === "owner"
        ? undefined
        : me;
    if (me.role !== "owner" && selected?.id !== me.id)
      forbidden("Only the workspace owner can audit another person's time.");
    const bounds = period(ctx, from, to);
    const people = await peopleInScope(ctx, selected?.id);
    const entries = await queryEntries(ctx, {
      ...bounds,
      actorIds: people.map(({ id }) => id),
    });
    const findings = await inspect(
      ctx,
      await settings(ctx),
      bounds,
      people,
      entries,
    );
    const matching =
      tasks || projects
        ? new Set(
            (
              await queryEntries(ctx, {
                ...bounds,
                actorIds: people.map(({ id }) => id),
                tasks,
                projects,
              })
            ).map(({ entry }) => entry.id),
          )
        : undefined;
    return {
      from,
      to,
      timezone: timezone(ctx),
      /** For one person's week: pass to time.approve with these findings. */
      revision: revision(entries),
      findings: matching
        ? findings.filter(({ entries }) =>
            entries.some((id) => matching.has(id)),
          )
        : findings,
    };
  },
});
export const overview = defineOp({
  name: "time.overview",
  mcp: "code-only",
  kind: "read",
  summary: "Get the owner dashboard's time, capacity, billing and approvals.",
  input: z.strictObject(periodFields),
  async handler(ctx, { from, to }) {
    await timeOwner(ctx);
    const bounds = period(ctx, from, to);
    const config = await settings(ctx);
    const people = await peopleInScope(ctx);
    const [entries, running, firstAndLast, projects, clients, pending] =
      await Promise.all([
        queryEntries(ctx, bounds),
        queryEntries(ctx, { onlyRunning: true }),
        activity(ctx, people),
        ctx.db.select().from(s.project).where(isNull(s.project.archivedAt)),
        ctx.db.select().from(s.client).where(isNull(s.client.archivedAt)),
        ctx.db
          .select()
          .from(s.timeWeek)
          .where(eq(s.timeWeek.state, "submitted")),
      ]);
    const findings = await inspect(ctx, config, bounds, people, entries);
    const activePending = pending.filter((week) =>
      people.some(({ id, removedAt }) => id === week.actorId && !removedAt),
    );
    const days = dates(ctx, bounds);
    const zone = timezone(ctx);
    const calendarContexts = days.length
      ? await loadCalendarContexts(
          ctx,
          config,
          people.map(({ id }) => id),
          days[0],
          days[days.length - 1],
        )
      : new Map();
    const totals = (select: EntryRow[]) =>
      select.reduce(
        (total, row) => {
          const values = calculations(
            ctx,
            config,
            row,
            true,
            bounds.start,
            bounds.end,
          );
          return {
            seconds: total.seconds + values.seconds,
            billableSeconds: total.billableSeconds + values.billableSeconds,
            amountCents: total.amountCents + values.amountCents,
          };
        },
        { seconds: 0, billableSeconds: 0, amountCents: 0 },
      );
    return {
      from,
      to,
      currency: config.currency,
      people: people
        .filter(({ removedAt }) => !removedAt)
        .map(({ removedAt: _, ...person }) => {
          const values = totals(
            entries.filter((row) => row.person.id === person.id),
          );
          const active = running.find((row) => row.person.id === person.id);
          const last = firstAndLast.get(person.id)?.last;
          const personContext = calendarContexts.get(person.id);
          const capacitySeconds = days.reduce(
            (sum, day) =>
              sum +
              effectiveDayCapacity(config, person, day, zone, personContext)
                .seconds,
            0,
          );
          return {
            ...person,
            ...values,
            billableShare: values.seconds
              ? values.billableSeconds / values.seconds
              : 0,
            capacitySeconds,
            balanceSeconds: values.seconds - capacitySeconds,
            daysWithoutTime: findings
              .filter(
                (finding) =>
                  finding.kind === "missing_day" &&
                  finding.people.includes(person.handle),
              )
              .map((finding) => finding.date),
            currentTimer: active ? entryView(ctx, config, active, true) : null,
            lastActivity: last ? iso(last) : null,
          };
        }),
      projects: [
        ...new Map(
          [...projects, ...entries.flatMap((row) => row.project ?? [])].map(
            (row) => [row.id, row],
          ),
        ).values(),
      ].map(
        ({ id, slug, name, budgetMinutes, budgetCents, budgetMonthly }) => ({
          id,
          slug,
          name,
          budgetMinutes,
          budgetCents,
          budgetMonthly,
          ...totals(entries.filter((row) => row.project?.id === id)),
        }),
      ),
      clients: [
        ...new Map(
          [...clients, ...entries.flatMap((row) => row.client ?? [])].map(
            (row) => [row.id, row],
          ),
        ).values(),
      ].map(({ id, name }) => ({
        id,
        name,
        ...totals(
          entries.filter(
            (row) =>
              row.client?.id === id &&
              row.entry.endedAt &&
              row.entry.billable &&
              !row.entry.invoicedAt,
          ),
        ),
      })),
      openFindings: findings.length,
      weeksAwaitingApproval: activePending.length,
      pendingWeeks: activePending
        .map((week) => ({
          id: week.id,
          week: week.week,
          submittedAt: week.submittedAt,
          person: people.find(({ id }) => id === week.actorId)?.handle ?? null,
        }))
        .sort((a, b) =>
          (a.submittedAt ?? "").localeCompare(b.submittedAt ?? ""),
        ),
    };
  },
});
