import { z } from "zod";
import { conflict, forbidden, validation } from "../errors.ts";
import { defineOp, idempotencyKey } from "../ops/define.ts";
import { Deletion, dryRun } from "../ops/deletion.ts";
import {
  actorRef,
  date,
  datetime,
  limit,
  projectRef,
  recordId,
  stamp,
  taskRef,
} from "../ops/fields.ts";
import { transition } from "../ops/tasks.ts";
import {
  checkEditable,
  isTimeOwner,
  linkedWeek,
  settings,
  subject,
} from "./access.ts";
import { checkProjectBudgets } from "./budgets.ts";
import {
  dayAt,
  duration,
  iso,
  midnight,
  parseDuration,
  range,
  timeBound,
  timezone,
} from "./calendar.ts";
import { checkRemovable } from "./deletion.ts";
import {
  description,
  entryView,
  getEntry,
  queryEntries,
  validateInterval,
  viewEntries,
} from "./entries.ts";
import { getFavourite } from "./favourites.ts";
import { clientRef } from "./master.ts";
import {
  activeEntry,
  createEntry,
  placement,
  requirement,
  stopEntry,
} from "./mutations.ts";
import { activeRunaway, clearTimeInbox } from "./preferences.ts";

export { description };

const tags = z
  .array(z.string().trim().min(1).max(120))
  .max(50)
  .optional()
  .describe("Time entry tags.");
const placementFields = {
  task: taskRef
    .nullable()
    .optional()
    .describe("Task number. Its project is used when project is omitted."),
  project: projectRef.nullable().optional(),
  description: description.optional(),
  billable: z.boolean().optional().describe("Whether the time is billable."),
  tags,
};
const actorField = actorRef
  .optional()
  .describe("Person handle. Defaults to your human identity.");
const id = recordId.describe("Time entry UUID.");
const at = datetime
  .optional()
  .describe("Timestamp with offset. Defaults to now.");

const startTimer = defineOp({
  name: "time.start",
  kind: "write",
  summary:
    "Start a timer for your human owner by default, stopping their previous timer.",
  positional: ["task"],
  input: z.strictObject({
    ...placementFields,
    actor: actorField,
    at,
    from: id.optional().describe("Copy fields from this earlier entry."),
    favourite: id.optional().describe("Pinned favourite UUID."),
    stopDescription: description
      .optional()
      .describe("Description for the previous timer."),
    previousId: id
      .nullable()
      .optional()
      .describe(
        "Expected running timer UUID, or null if no timer is expected.",
      ),
  }),
  async handler(
    ctx,
    {
      actor,
      task,
      project,
      description,
      billable,
      tags,
      at,
      from,
      favourite,
      stopDescription,
      previousId,
    },
  ) {
    const person = await subject(ctx, actor, true);
    const config = await settings(ctx);
    const money = await isTimeOwner(ctx);
    const fav = favourite ? await getFavourite(ctx, favourite) : undefined;
    if (fav && fav.actorId !== person.id)
      forbidden("This favourite belongs to another person.");
    const base = from
      ? await getEntry(ctx, from)
      : fav
        ? ({
            projectId: fav.projectId,
            taskId: fav.taskId,
            description: fav.description,
            billable: fav.billable ?? undefined,
            tags: fav.tags,
          } as typeof import("../db/schema.ts").timeEntry.$inferSelect)
        : undefined;
    const target = await placement(ctx, project, task, base);
    const startedAt = at ? iso(at) : stamp(ctx);
    const previous = await activeEntry(ctx, person.id);
    if (previousId !== undefined && previousId !== (previous?.id ?? null))
      conflict("The running timer changed. Refresh and try again.");
    const stopped =
      previous &&
      (await stopEntry(ctx, config, previous, startedAt, stopDescription));
    if (stopped) {
      await clearTimeInbox(
        ctx,
        person.id,
        "time_runaway",
        "stopped",
        stopped.id,
      );
    }
    const entry = await createEntry(ctx, config, person, target.project, {
      taskId: target.task?.id ?? null,
      description: description ?? base?.description ?? "",
      billable:
        billable ??
        (base?.projectId === target.project?.id ||
        (!target.project && !base?.projectId)
          ? base?.billable
          : undefined),
      tags: [...new Set(tags ?? base?.tags ?? [])],
      startedAt,
      endedAt: null,
      source: ctx.actor.kind === "agent" ? "agent" : "timer",
    });
    await clearTimeInbox(ctx, person.id, "time_reminder", "started");
    if (stopped?.projectId) {
      await checkProjectBudgets(ctx, [stopped.projectId]);
    }
    if (
      target.task?.status === "todo" &&
      [person.id, ctx.actor.id].includes(target.task.assigneeId ?? "")
    )
      await transition(ctx, target.task, "doing");
    const [running, prior] = await viewEntries(
      ctx,
      stopped ? [entry, stopped] : [entry],
      config,
      money,
    );
    return { entry: running, stopped: prior ?? null };
  },
});
const stopTimer = defineOp({
  name: "time.stop",
  kind: "write",
  summary: "Stop a person's running timer.",
  input: z.strictObject({
    actor: actorField,
    id: id.optional().describe("Expected running timer UUID."),
    at,
    description: description.optional(),
  }),
  async handler(ctx, { actor, id, at, description }) {
    const person = await subject(ctx, actor, true);
    const running = await activeEntry(ctx, person.id);
    if (id && id !== running?.id)
      conflict("The running timer changed. Refresh and try again.");
    if (!running)
      conflict("No timer is running. Start a timer with time.start.");
    const config = await settings(ctx);
    const entry = await stopEntry(
      ctx,
      config,
      running,
      at ? iso(at) : stamp(ctx),
      description,
    );
    await clearTimeInbox(ctx, person.id, "time_runaway", "stopped", entry.id);
    if (entry.projectId) {
      await checkProjectBudgets(ctx, [entry.projectId]);
    }
    return (await viewEntries(ctx, [entry], config, await isTimeOwner(ctx)))[0];
  },
});
const status = defineOp({
  name: "time.status",
  kind: "read",
  summary: "Get a person's running timer.",
  positional: ["actor"],
  input: z.strictObject({ actor: actorField }),
  async handler(ctx, { actor }) {
    const person = await subject(ctx, actor);
    const [entry] = await queryEntries(ctx, {
      actorIds: [person.id],
      onlyRunning: true,
    });
    return {
      serverNow: stamp(ctx),
      entry: entry
        ? entryView(ctx, await settings(ctx), entry, await isTimeOwner(ctx))
        : null,
      runaway: entry ? await activeRunaway(ctx, entry.entry) : null,
    };
  },
});
const active = defineOp({
  name: "time.active",
  kind: "read",
  summary: "List all running timers.",
  input: z.strictObject({}),
  async handler(ctx) {
    const config = await settings(ctx);
    const money = await isTimeOwner(ctx);
    return (await queryEntries(ctx, { onlyRunning: true })).map((row) =>
      entryView(ctx, config, row, money),
    );
  },
});
const add = defineOp({
  name: "time.add",
  kind: "write",
  summary: "Log completed work for your human owner by default.",
  input: z.strictObject({
    idempotencyKey: idempotencyKey.optional(),
    ...placementFields,
    actor: actorField,
    date: date
      .optional()
      .describe(
        "Pass either date or start. With duration, today ends now and past dates start at local midnight.",
      ),
    start: datetime
      .optional()
      .describe("Explicit start timestamp. Pass either start or date."),
    end: datetime
      .optional()
      .describe("Explicit end timestamp. Pass either end or duration."),
    duration: duration
      .optional()
      .describe(
        "Duration in minutes or as 1h 30m. Pass either duration or end.",
      ),
    suggestion: z
      .string()
      .trim()
      .min(1)
      .max(200)
      .optional()
      .describe(
        "Fingerprint from time.suggest_day when accepting it. A repeat returns the entry already booked with existing: true; time tracked over the interval meanwhile refuses it.",
      ),
  }),
  async handler(
    ctx,
    {
      actor,
      task,
      project,
      date,
      start,
      end,
      duration,
      description,
      billable,
      tags,
      suggestion,
    },
  ) {
    if (Boolean(date) === Boolean(start))
      validation(
        "Pass either date or start.",
        "A duration alone needs a local date or an explicit start timestamp.",
      );
    if (Boolean(end) === (duration !== undefined))
      validation("Pass either end or duration.");
    const person = await subject(ctx, actor, true);
    const config = await settings(ctx);
    const target = await placement(ctx, project, task);
    const zone = timezone(ctx);
    const seconds =
      duration === undefined ? undefined : parseDuration(duration);
    const dateStart = date === undefined ? undefined : midnight(date, zone);
    const endsNow = date === dayAt(ctx.now, zone) && seconds !== undefined;
    const startAt = start ? Date.parse(start) : (dateStart as number);
    const actualStart = endsNow
      ? ctx.now.getTime() - (seconds as number) * 1000
      : startAt;
    if (dateStart !== undefined && actualStart < dateStart)
      validation(
        "The duration does not fit between local midnight and now.",
        "Use an explicit start timestamp to log work from an earlier day.",
      );
    const startedAt = iso(actualStart);
    const endedAt = end
      ? iso(end)
      : endsNow
        ? stamp(ctx)
        : iso(actualStart + (seconds as number) * 1000);
    // An accepted suggestion is booked once. A repeat finds its entry, and
    // time tracked over it since the person looked is checked here, under the
    // write lock, instead of being recorded as an overlap.
    const key = suggestion && `suggestion:${person.id}:${suggestion}`;
    if (key) {
      const booked = await ctx.db.query.timeEntry.findFirst({
        where: (t, { eq }) => eq(t.externalRef, key),
      });
      if (booked) {
        const [view] = await viewEntries(
          ctx,
          [booked],
          config,
          await isTimeOwner(ctx),
        );
        return { ...view, existing: true as const };
      }
      const tracked = await queryEntries(ctx, {
        actorIds: [person.id],
        start: Date.parse(startedAt),
        end: Date.parse(endedAt),
      });
      if (tracked.length)
        conflict(
          "Time is already tracked in this interval, so the suggestion was not booked.",
        );
    }
    const entry = await createEntry(ctx, config, person, target.project, {
      taskId: target.task?.id ?? null,
      description: description ?? "",
      billable,
      tags: [...new Set(tags ?? [])],
      startedAt,
      endedAt,
      recordedManually: true,
      source: ctx.actor.kind === "agent" ? "agent" : "manual",
      externalRef: key || null,
    });
    if (dayAt(endedAt, zone) === dayAt(ctx.now, zone)) {
      await clearTimeInbox(ctx, person.id, "time_reminder", "logged");
    }
    if (entry.projectId) {
      await checkProjectBudgets(ctx, [entry.projectId]);
    }
    const overlaps = (
      await queryEntries(ctx, {
        actorIds: [person.id],
        start: Date.parse(startedAt),
        end: Date.parse(endedAt),
      })
    ).filter(({ entry: other }) => other.id !== entry.id);
    const [saved] = await viewEntries(
      ctx,
      [entry],
      config,
      await isTimeOwner(ctx),
    );
    return {
      ...saved,
      ...(overlaps.length
        ? {
            warnings: [
              {
                kind: "overlap" as const,
                message:
                  "Recorded as requested. This entry overlaps the following entries.",
                entries: overlaps.map(({ entry: other, task }) => ({
                  id: other.id,
                  startedAt: other.startedAt,
                  endedAt: other.endedAt,
                  task: task ? `Z-${task.num}` : null,
                  description: other.description,
                })),
              },
            ],
          }
        : {}),
    };
  },
});
const update = defineOp({
  name: "time.update",
  kind: "write",
  summary: "Edit an existing time entry.",
  positional: ["id"],
  input: z.strictObject({
    id,
    ...placementFields,
    start: datetime.optional(),
    end: datetime.optional(),
    duration: duration.optional(),
  }),
  async handler(
    ctx,
    { id, task, project, start, end, duration, description, billable, tags },
  ) {
    if (end && duration !== undefined)
      validation("Pass either end or duration.");
    const entry = await getEntry(ctx, id);
    const config = await settings(ctx);
    await checkEditable(ctx, entry, config);
    if (!entry.endedAt && (end || duration !== undefined))
      validation("Use time.stop to finish a running entry.");
    const target = await placement(ctx, project, task, entry);
    const startedAt = start ? iso(start) : entry.startedAt;
    const endedAt =
      duration !== undefined
        ? iso(Date.parse(startedAt) + 1000 * parseDuration(duration))
        : end
          ? iso(end)
          : entry.endedAt;
    const projectId = target.project?.id ?? null;
    const taskId = target.task?.id ?? null;
    const text = description ?? entry.description;
    validateInterval(ctx, startedAt, endedAt);
    requirement(config, projectId, text, !!endedAt);
    await checkEditable(ctx, { ...entry, startedAt, endedAt }, config);
    const changed = await ctx.audit.update("time_entry", entry, {
      startedAt,
      endedAt,
      projectId,
      taskId,
      description: text,
      tags: tags && [...new Set(tags)],
      billable:
        billable ??
        (projectId !== entry.projectId
          ? (target.project?.billable ?? false)
          : entry.billable),
      cellDate:
        start ||
        end ||
        duration !== undefined ||
        projectId !== entry.projectId ||
        taskId !== entry.taskId
          ? null
          : entry.cellDate,
      weekId: await linkedWeek(ctx, entry.actorId, startedAt),
      updatedAt: stamp(ctx),
    });
    if (changed.projectId) {
      await checkProjectBudgets(ctx, [changed.projectId]);
    }
    return (
      await viewEntries(ctx, [changed], config, await isTimeOwner(ctx))
    )[0];
  },
});
const remove = defineOp({
  name: "time.delete",
  kind: "destructive",
  summary: "Delete a time entry.",
  positional: ["id"],
  input: z.strictObject({ id, dryRun }),
  async handler(ctx, { id, dryRun }) {
    const entry = await getEntry(ctx, id);
    await checkRemovable(ctx, [entry]);
    const plan = new Deletion(ctx, id, dryRun);
    plan.remove("time_entry", [entry]);
    return plan.finish("Deleted time entry.");
  },
});
const split = defineOp({
  name: "time.split",
  kind: "write",
  summary: "Split a completed time entry into two.",
  positional: ["id", "at"],
  input: z.strictObject({ id, at: datetime }),
  async handler(ctx, { id, at }) {
    const entry = await getEntry(ctx, id);
    const config = await settings(ctx);
    await checkEditable(ctx, entry, config);
    if (!entry.endedAt) conflict("Stop the timer before splitting it.");
    const middle = Date.parse(at);
    if (
      middle <= Date.parse(entry.startedAt) ||
      middle >= Date.parse(entry.endedAt)
    )
      validation("Choose a split time strictly inside the entry.");
    const {
      id: _,
      createdAt: __,
      externalRef: ___,
      importFingerprint: ____,
      ...values
    } = entry;
    const first = await ctx.audit.update("time_entry", entry, {
      endedAt: iso(at),
      cellDate: null,
      updatedAt: stamp(ctx),
    });
    const second = await ctx.audit.insert("time_entry", {
      ...values,
      startedAt: iso(at),
      cellDate: null,
      updatedAt: stamp(ctx),
      weekId: await linkedWeek(ctx, entry.actorId, iso(at)),
    });
    const [left, right] = await viewEntries(
      ctx,
      [first, second],
      config,
      await isTimeOwner(ctx),
    );
    return { first: left, second: right };
  },
});
const list = defineOp({
  name: "time.list",
  kind: "read",
  summary: "List time entries, newest first.",
  input: z.strictObject({
    actor: z
      .union([actorRef, z.literal("*")])
      .optional()
      .describe(
        "Person handle; defaults to your human identity. * requests everyone and requires team-list access.",
      ),
    from: timeBound.optional(),
    to: timeBound.optional(),
    project: projectRef.optional(),
    client: clientRef.optional(),
    task: taskRef.optional(),
    billable: placementFields.billable,
    ids: z
      .array(id)
      .min(1)
      .max(500)
      .optional()
      .describe("Only these entry UUIDs."),
    invoiceRef: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .optional()
      .describe("Filter by this invoice reference."),
    invoiced: z.boolean().optional().describe("Filter by invoiced status."),
    finishedOnly: z.boolean().optional().describe("Exclude running timers."),
    tag: z.string().optional().describe("Filter by exact tag."),
    limit,
    before: id.optional().describe("Continue after this entry UUID."),
  }),
  async handler(
    ctx,
    {
      actor,
      from,
      to,
      project,
      client,
      task,
      ids,
      finishedOnly,
      limit = 100,
      ...filters
    },
  ) {
    const money = await isTimeOwner(ctx);
    if (actor === "*" && ctx.actor.kind !== "human" && !money)
      forbidden(
        "Ask a human with team access to list everyone, or omit actor to list your own entries.",
      );
    const person = actor === "*" ? undefined : await subject(ctx, actor);
    const rows = await queryEntries(ctx, {
      ...filters,
      entryIds: ids,
      onlyFinished: finishedOnly,
      ...range(timezone(ctx), from, to),
      limit: limit + 1,
      actorIds: person ? [person.id] : undefined,
      projects: project ? [project] : undefined,
      clients: client ? [client] : undefined,
      tasks: task ? [task] : undefined,
    });
    const config = await settings(ctx);
    return {
      entries: rows
        .slice(0, limit)
        .map((row) => entryView(ctx, config, row, money)),
      before: rows.length > limit ? rows[limit - 1].entry.id : null,
    };
  },
});
export const trackingOps = [
  startTimer,
  stopTimer,
  status,
  active,
  add,
  update,
  remove,
  split,
  list,
] as const;
