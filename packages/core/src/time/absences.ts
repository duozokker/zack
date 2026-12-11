import { and, desc, eq, gte, inArray, lte } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { type Actor, defineOp, type RunContext } from "../ops/define.ts";
import { actorRef, date, recordId } from "../ops/fields.ts";
import {
  humanActor,
  isTimeOwner,
  type Settings,
  settings,
  subject,
} from "./access.ts";
import {
  dayAt,
  elapsed,
  midnight,
  plusDays,
  segments,
  spanEnd,
  timezone,
  weekday,
} from "./calendar.ts";
import { queryEntries } from "./entries.ts";
import {
  GERMAN_STATE_NAMES,
  type GermanState,
  germanState,
  holidaysForYear,
  holidaysMap,
  normalizeState,
} from "./holidays.ts";

export type AbsenceRow = typeof s.timeAbsence.$inferSelect;

export type PersonCalendarContext = {
  state: GermanState;
  holidays: Map<string, string>;
  absences: Map<string, AbsenceRow>;
};

export function datesInRange(fromDate: string, toDate: string): string[] {
  if (toDate < fromDate)
    validation("Choose an end date on or after the start date.");
  if (Date.parse(toDate) - Date.parse(fromDate) > 3660 * 86_400_000)
    validation("Choose a range of at most ten years.");
  const days: string[] = [];
  for (let day = fromDate; day <= toDate; day = plusDays(day, 1))
    days.push(day);
  return days;
}

export async function loadCalendarContexts(
  ctx: RunContext,
  config: Settings,
  actorIds: string[],
  fromDate: string,
  toDate: string,
): Promise<Map<string, PersonCalendarContext>> {
  const result = new Map<string, PersonCalendarContext>();
  if (!actorIds.length) return result;
  const [prefs, absences] = await Promise.all([
    ctx.db
      .select({
        actorId: s.timePreference.actorId,
        holidayState: s.timePreference.holidayState,
      })
      .from(s.timePreference)
      .where(inArray(s.timePreference.actorId, actorIds)),
    ctx.db
      .select()
      .from(s.timeAbsence)
      .where(
        and(
          inArray(s.timeAbsence.actorId, actorIds),
          lte(s.timeAbsence.fromDate, toDate),
          gte(s.timeAbsence.toDate, fromDate),
        ),
      ),
  ]);
  const prefByActor = new Map(prefs.map((row) => [row.actorId, row]));
  const holidayCache = new Map<GermanState, Map<string, string>>();
  const holidaysFor = (state: GermanState) => {
    let map = holidayCache.get(state);
    if (!map) {
      map = holidaysMap(fromDate, toDate, state);
      holidayCache.set(state, map);
    }
    return map;
  };
  for (const actorId of actorIds) {
    const state = normalizeState(
      prefByActor.get(actorId)?.holidayState,
      config.holidayState,
    );
    result.set(actorId, {
      state,
      holidays: holidaysFor(state),
      absences: new Map(),
    });
  }
  for (const absence of absences) {
    const context = result.get(absence.actorId);
    if (!context) continue;
    const start = absence.fromDate < fromDate ? fromDate : absence.fromDate;
    const end = absence.toDate > toDate ? toDate : absence.toDate;
    for (let day = start; day <= end; day = plusDays(day, 1)) {
      const existing = context.absences.get(day);
      // Full-day absence takes precedence if multiple somehow exist.
      if (!existing || (existing.halfDay && !absence.halfDay)) {
        context.absences.set(day, absence);
      }
    }
  }
  return result;
}

/** Daily target minutes per person; a missing key or null means no target. */
export async function targetMinutes(ctx: RunContext, actorIds: string[]) {
  const result = new Map<string, number | null>();
  if (!actorIds.length) return result;
  const rows = await ctx.db
    .select({
      actorId: s.timePreference.actorId,
      targetMinutes: s.timePreference.targetMinutes,
    })
    .from(s.timePreference)
    .where(inArray(s.timePreference.actorId, actorIds));
  for (const row of rows) result.set(row.actorId, row.targetMinutes);
  return result;
}

export function effectiveDayCapacity(
  config: Settings,
  person: Pick<Actor, "dailyCapacityMinutes" | "disabledAt">,
  day: string,
  zone: string,
  context?: PersonCalendarContext,
) {
  const baseSeconds =
    (person.dailyCapacityMinutes ?? config.dailyCapacityMinutes) * 60;
  const isWorkday = config.workdays.includes(weekday(day));
  const disabled = Boolean(
    person.disabledAt && day >= dayAt(person.disabledAt, zone),
  );
  const holiday = context?.holidays.get(day) ?? null;
  const absence = context?.absences.get(day) ?? null;
  if (!isWorkday || disabled || holiday || baseSeconds === 0) {
    return { seconds: 0, baseSeconds, isWorkday, holiday, absence };
  }
  if (absence) {
    return {
      seconds: absence.halfDay ? Math.round(baseSeconds / 2) : 0,
      baseSeconds,
      isWorkday,
      holiday,
      absence,
    };
  }
  return { seconds: baseSeconds, baseSeconds, isWorkday, holiday, absence };
}

function countAbsenceWorkdays(
  absence: Pick<AbsenceRow, "fromDate" | "toDate" | "halfDay">,
  workdays: number[],
  holidays: Map<string, string>,
) {
  let count = 0;
  for (
    let day = absence.fromDate;
    day <= absence.toDate;
    day = plusDays(day, 1)
  ) {
    if (!workdays.includes(weekday(day))) continue;
    if (holidays.has(day)) continue;
    count += absence.halfDay ? 0.5 : 1;
  }
  return count;
}

const holidaysOp = defineOp({
  name: "time.holidays",
  mcp: "code-only",
  kind: "read",
  summary: "List German public holidays for a year and federal state.",
  input: z.strictObject({
    year: z
      .number()
      .int()
      .min(1970)
      .max(2100)
      .optional()
      .describe("Calendar year (defaults to current year)."),
    state: germanState.optional(),
    actor: actorRef
      .optional()
      .describe("Person handle to resolve effective federal state."),
  }),
  async handler(ctx, { year, state, actor }) {
    const config = await settings(ctx);
    const targetYear =
      year ?? Number(dayAt(ctx.now, timezone(ctx)).slice(0, 4));
    let resolvedState: GermanState;
    if (state) {
      resolvedState = state;
    } else {
      const person = await subject(ctx, actor);
      const [pref] = await ctx.db
        .select({ holidayState: s.timePreference.holidayState })
        .from(s.timePreference)
        .where(eq(s.timePreference.actorId, person.id));
      resolvedState = normalizeState(pref?.holidayState, config.holidayState);
    }
    return {
      year: targetYear,
      state: resolvedState,
      stateName: GERMAN_STATE_NAMES[resolvedState],
      holidays: holidaysForYear(targetYear, resolvedState),
    };
  },
});

const absenceList = defineOp({
  name: "time.absence_list",
  mcp: "code-only",
  kind: "read",
  summary: "List vacation, sick days and other absences.",
  input: z.strictObject({
    actor: z
      .union([actorRef, z.literal("*")])
      .optional()
      .describe(
        "Person handle (defaults to yourself). Only the workspace owner may pass another person or *.",
      ),
    from: date.optional().describe("Filter absences overlapping from date."),
    to: date.optional().describe("Filter absences overlapping to date."),
    kind: z
      .enum(s.timeAbsenceKind.enumValues)
      .optional()
      .describe("Filter by absence kind."),
  }),
  async handler(ctx, { actor, from, to, kind }) {
    if (from && to && to < from)
      validation("Choose a to date on or after from.");
    const me = await humanActor(ctx);
    const owner = await isTimeOwner(ctx);
    let actorIds: string[] | undefined;
    if (actor === "*") {
      if (!owner)
        forbidden("Only the workspace owner can view everyone's absences.");
    } else {
      const person = await subject(ctx, actor);
      if (person.id !== me.id && !owner)
        forbidden(
          "Only the workspace owner can view another person's absences.",
        );
      actorIds = [person.id];
    }
    const rows = await ctx.db
      .select({
        absence: s.timeAbsence,
        person: {
          id: s.actor.id,
          handle: s.actor.handle,
          name: s.actor.name,
        },
      })
      .from(s.timeAbsence)
      .innerJoin(s.actor, eq(s.actor.id, s.timeAbsence.actorId))
      .where(
        and(
          actorIds ? inArray(s.timeAbsence.actorId, actorIds) : undefined,
          from ? gte(s.timeAbsence.toDate, from) : undefined,
          to ? lte(s.timeAbsence.fromDate, to) : undefined,
          kind ? eq(s.timeAbsence.kind, kind) : undefined,
        ),
      )
      .orderBy(desc(s.timeAbsence.fromDate), desc(s.timeAbsence.createdAt));

    const config = await settings(ctx);
    const ids = [...new Set(rows.map((r) => r.person.id))];
    const fromDates = rows.map((r) => r.absence.fromDate).sort();
    const toDates = rows.map((r) => r.absence.toDate).sort();
    const minDate = fromDates[0] ?? "9999-12-31";
    const maxDate = toDates.at(-1) ?? "0000-01-01";
    const contexts = rows.length
      ? await loadCalendarContexts(ctx, config, ids, minDate, maxDate)
      : new Map<string, PersonCalendarContext>();
    return rows.map(({ absence, person }) => {
      const context = contexts.get(person.id);
      return {
        id: absence.id,
        kind: absence.kind,
        fromDate: absence.fromDate,
        toDate: absence.toDate,
        halfDay: absence.halfDay,
        note: absence.note,
        person,
        workingDays: countAbsenceWorkdays(
          absence,
          config.workdays,
          context?.holidays ?? new Map(),
        ),
      };
    });
  },
});

const absenceAdd = defineOp({
  name: "time.absence_add",
  mcp: "code-only",
  kind: "write",
  summary: "Record vacation, sick days or another absence.",
  positional: ["kind", "from", "to"],
  input: z.strictObject({
    actor: actorRef
      .optional()
      .describe("Person handle (defaults to yourself)."),
    kind: z
      .enum(s.timeAbsenceKind.enumValues)
      .describe("Absence kind: vacation, sick or other."),
    from: date.describe("First day of absence (inclusive)."),
    to: date.describe("Last day of absence (inclusive)."),
    halfDay: z
      .boolean()
      .optional()
      .describe("Half-day absence (only valid for a single date)."),
    note: z
      .string()
      .trim()
      .max(300)
      .nullable()
      .optional()
      .describe("Optional short note."),
  }),
  async handler(ctx, { actor, kind, from, to, halfDay = false, note }) {
    if (to < from) validation("Choose a to date on or after from.");
    if (halfDay && from !== to)
      validation("A half-day absence must have the same start and end date.");
    const person = await subject(ctx, actor, true);
    const overlapping = await ctx.db
      .select({
        id: s.timeAbsence.id,
        fromDate: s.timeAbsence.fromDate,
        toDate: s.timeAbsence.toDate,
      })
      .from(s.timeAbsence)
      .where(
        and(
          eq(s.timeAbsence.actorId, person.id),
          lte(s.timeAbsence.fromDate, to),
          gte(s.timeAbsence.toDate, from),
        ),
      )
      .limit(1);
    if (overlapping.length) {
      conflict(
        `An absence already covers ${overlapping[0].fromDate}..${overlapping[0].toDate}. Remove it first before replacing it.`,
      );
    }
    const created = await ctx.audit.insert("time_absence", {
      actorId: person.id,
      kind,
      fromDate: from,
      toDate: to,
      halfDay,
      note: note ?? null,
      createdBy: ctx.actor.id,
    });
    const config = await settings(ctx);
    const contexts = await loadCalendarContexts(
      ctx,
      config,
      [person.id],
      from,
      to,
    );
    return {
      ...created,
      person: { id: person.id, handle: person.handle, name: person.name },
      workingDays: countAbsenceWorkdays(
        created,
        config.workdays,
        contexts.get(person.id)?.holidays ?? new Map(),
      ),
    };
  },
});

const absenceDelete = defineOp({
  name: "time.absence_delete",
  mcp: "code-only",
  kind: "destructive",
  summary: "Remove an absence entry.",
  positional: ["id"],
  input: z.strictObject({ id: recordId.describe("Absence UUID.") }),
  async handler(ctx, { id }) {
    const [row] = await ctx.db
      .select()
      .from(s.timeAbsence)
      .where(eq(s.timeAbsence.id, id));
    const absence = found(row, "Absence");
    const me = await humanActor(ctx);
    if (absence.actorId !== me.id && me.role !== "owner")
      forbidden("Ask the workspace owner to remove another person's absence.");
    await ctx.audit.remove("time_absence", absence);
    return { id: absence.id, deleted: true };
  },
});

const balance = defineOp({
  name: "time.balance",
  mcp: "code-only",
  kind: "read",
  summary:
    "Compute working-time target, tracked hours, holidays, absences and balance per person.",
  input: z.strictObject({
    from: date.describe("Start local date (inclusive)."),
    to: date.describe("End local date (inclusive)."),
    actor: z
      .union([actorRef, z.literal("*")])
      .optional()
      .describe(
        "Person handle (defaults to yourself). Only the workspace owner may pass another person or *.",
      ),
  }),
  async handler(ctx, { from, to, actor }) {
    const days = datesInRange(from, to);
    const me = await humanActor(ctx);
    const owner = await isTimeOwner(ctx);
    const config = await settings(ctx);
    const zone = timezone(ctx);

    let people: Pick<
      Actor,
      | "id"
      | "handle"
      | "name"
      | "dailyCapacityMinutes"
      | "disabledAt"
      | "removedAt"
    >[];
    if (actor === "*") {
      if (!owner)
        forbidden("Only the workspace owner can view everyone's balance.");
      people = await ctx.db
        .select({
          id: s.actor.id,
          handle: s.actor.handle,
          name: s.actor.name,
          dailyCapacityMinutes: s.actor.dailyCapacityMinutes,
          disabledAt: s.actor.disabledAt,
          removedAt: s.actor.removedAt,
        })
        .from(s.actor)
        .where(eq(s.actor.kind, "human"))
        .orderBy(s.actor.handle);
      people = people.filter((p) => !p.removedAt);
    } else {
      const person = await subject(ctx, actor);
      if (person.id !== me.id && !owner)
        forbidden(
          "Only the workspace owner can view another person's balance.",
        );
      people = [person];
    }

    const actorIds = people.map((p) => p.id);
    const startMs = midnight(from, zone);
    const endMs = midnight(plusDays(to, 1), zone);
    const [contexts, entries] = await Promise.all([
      loadCalendarContexts(ctx, config, actorIds, from, to),
      actorIds.length
        ? queryEntries(ctx, { actorIds, start: startMs, end: endMs })
        : [],
    ]);

    const trackedByActor = new Map<string, number>();
    for (const row of entries) {
      const parts = segments(
        Math.max(startMs, Date.parse(row.entry.startedAt)),
        Math.min(endMs, spanEnd(row.entry, ctx.now)),
        zone,
      );
      const sec = parts.reduce(
        (sum, part) => sum + elapsed(part.start, part.end),
        0,
      );
      trackedByActor.set(
        row.person.id,
        (trackedByActor.get(row.person.id) ?? 0) + sec,
      );
    }

    const targets = await targetMinutes(ctx, actorIds);
    return {
      from,
      to,
      timezone: zone,
      people: people.map((person) => {
        const context = contexts.get(person.id);
        // A person's own target replaces capacity; without one, balance
        // still counts against capacity but clients do not show it.
        const own = targets.get(person.id) ?? null;
        const basis =
          own === null ? person : { ...person, dailyCapacityMinutes: own };
        let targetSeconds = 0;
        let workdays = 0;
        let holidayDays = 0;
        let vacationDays = 0;
        let sickDays = 0;
        let otherAbsenceDays = 0;
        const holidays: { date: string; name: string }[] = [];

        for (const day of days) {
          const info = effectiveDayCapacity(config, basis, day, zone, context);
          targetSeconds += info.seconds;
          if (!info.isWorkday) continue;
          if (person.disabledAt && day >= dayAt(person.disabledAt, zone))
            continue;
          if (info.holiday) {
            holidayDays += 1;
            holidays.push({ date: day, name: info.holiday });
            continue;
          }
          if (info.absence) {
            const weight = info.absence.halfDay ? 0.5 : 1;
            if (info.absence.kind === "vacation") vacationDays += weight;
            else if (info.absence.kind === "sick") sickDays += weight;
            else otherAbsenceDays += weight;
            if (info.absence.halfDay) workdays += 0.5;
            continue;
          }
          workdays += 1;
        }

        const trackedSeconds = trackedByActor.get(person.id) ?? 0;
        const state =
          context?.state ?? normalizeState(null, config.holidayState);
        return {
          id: person.id,
          handle: person.handle,
          name: person.name,
          state,
          stateName: GERMAN_STATE_NAMES[state],
          dailyCapacityMinutes:
            person.dailyCapacityMinutes ?? config.dailyCapacityMinutes,
          target: own !== null,
          targetMinutes: own,
          workdays,
          holidayDays,
          vacationDays,
          sickDays,
          otherAbsenceDays,
          targetSeconds,
          trackedSeconds,
          balanceSeconds: trackedSeconds - targetSeconds,
          holidays,
        };
      }),
    };
  },
});

export const absenceOps = [
  holidaysOp,
  absenceList,
  absenceAdd,
  absenceDelete,
  balance,
] as const;
