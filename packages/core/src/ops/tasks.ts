import { t } from "@zack/i18n";
import {
  and,
  desc,
  eq,
  inArray,
  isNotNull,
  isNull,
  notInArray,
  or,
  sql,
} from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import { requireAccess } from "../access.ts";
import { isAreaOn, readAreas, requireEnabled } from "../areas.ts";
import { resultRows } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, OpError, validation } from "../errors.ts";
import { resolvedWorkspaceLanguage } from "../language.ts";
import { fromMeeting, meetingReference } from "../meetings/visibility.ts";
import { agentCommentRule } from "../rules.ts";
import {
  bodySample,
  differentLabels,
  nearDuplicateSql,
  trigramFloor,
  withoutSharedSource,
  workThresholds,
} from "../similar.ts";
import { fieldLimits } from "../text-limits.ts";
import { elapsed, iso, spanEnd } from "../time/calendar.ts";
import { queryEntries } from "../time/entries.ts";
import { stopTaskTimer } from "../time/mutations.ts";
import {
  defineOp,
  idempotencyKey,
  type OpContext,
  type RunContext,
} from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import { dispatchableTask } from "./dispatch-policy.ts";
import {
  actorRef,
  addComment,
  body,
  checkText,
  clearTaskInbox,
  date,
  daysAfter,
  getActor,
  getIdea,
  getProject,
  getTask,
  human,
  ideaRef,
  limit,
  notify,
  offset,
  options,
  projectRef,
  recordId,
  reviewers,
  selectedOptions,
  selectionList,
  stamp,
  type Task,
  taskNo,
  taskRef,
  title,
  today,
  workspaceUrl,
} from "./fields.ts";
import { recordPlaybookLearning } from "./memory.ts";
import { ownerAutonomy } from "./memory-core.ts";
import { readableSignals } from "./recipients.ts";
import {
  inOwnCircle,
  isRecord,
  recordDays,
  recordSql,
  taskIsRecord,
  taskParties,
  type Who,
} from "./records.ts";
import { closeTaskRequests, recordTaskRunText } from "./requests.ts";
import {
  inheritedStand,
  ownerAssignee,
  requireStand,
  taskStand,
} from "./task-stand.ts";
import { taskSignalTransition } from "./wait.ts";

const claimableStatuses: readonly Task["status"][] = [
  "todo",
  "backlog",
  "doing",
];

const id = taskRef;
const byId = z.strictObject({ id });
export const taskPlacement = {
  project: projectRef.nullable().optional(),
  side: z
    .enum(s.side.enumValues)
    .nullable()
    .optional()
    .describe("Product side: sales or produkt."),
  weight: z
    .enum(s.weight.enumValues)
    .optional()
    .describe("Work weight: big, hard or easy."),
  priority: z
    .enum(s.priority.enumValues)
    .optional()
    .describe("Priority: low, mid or high."),
  dueOn: date.nullable().optional(),
  options: options.nullable().optional(),
  multiple: z
    .boolean()
    .optional()
    .describe("Allow several listed task answers."),
  tags: z
    .array(z.string().trim().min(1).max(fieldLimits.taskTag))
    .max(30)
    .optional()
    .describe("Free tags."),
  idea: ideaRef.nullable().optional().describe("Linked idea, e.g. I-12."),
  experiment: recordId
    .nullable()
    .optional()
    .describe("Linked experiment UUID."),
};
const details = { title, body: body.nullable().optional(), ...taskPlacement };
const status = z.enum(s.status.enumValues).describe("Task status.");
export const taskAssignment = {
  assignee: actorRef
    .nullable()
    .optional()
    .describe("Assignee handle; null leaves it unassigned."),
};
const listInput = z.strictObject({
  ...taskAssignment,
  dispatchable: z
    .boolean()
    .optional()
    .describe("Only my ready easy tasks in active projects."),
  mine: z.boolean().optional().describe("Only tasks assigned to me."),
  project: projectRef.optional(),
  subprojects: z.boolean().optional().describe("Include active subprojects."),
  tier: z.enum(s.tier.enumValues).optional(),
  status: status.optional(),
  statuses: z.array(status).optional(),
  weight: details.weight,
  priority: details.priority,
  tag: z.string().optional(),
  idea: ideaRef.optional(),
  experiment: recordId.optional(),
  blocked: z
    .boolean()
    .optional()
    .describe("With (true) or without (false) a blocker."),
  creatorKind: z.enum(["human", "agent"]).optional(),
  sort: z
    .enum(["priority", "due", "changed"])
    .optional()
    .describe("priority (default), due, or changed."),
  limit,
  offset,
});
type Details = z.output<z.ZodObject<typeof details>>;

function taskSide(
  project: typeof s.project.$inferSelect | null,
  side: Task["side"],
) {
  if (side && project?.tier !== "produkt")
    validation(
      "Only product projects have a side.",
      "Select a product project or clear the side.",
    );
  return project?.tier === "produkt" ? (side ?? "produkt") : null;
}

function expiry(ctx: OpContext, dueOn: string | null | undefined) {
  return dueOn ? null : daysAfter(ctx.now, 7).toISOString();
}
function checkAssignee(
  weight: Task["weight"],
  assignee: { kind: string } | null,
) {
  if (weight === "hard" && assignee?.kind === "agent")
    validation("Hard tasks require a human assignee.");
}

async function resolveTaskIdeaLinks(
  ctx: OpContext,
  current: { ideaId: string | null; experimentId: string | null },
  input: {
    idea?: string | number | null;
    ideaId?: string | null;
    experiment?: string | null;
    experimentId?: string | null;
  },
): Promise<{ ideaId: string | null; experimentId: string | null }> {
  if (
    [input.idea, input.ideaId, input.experiment, input.experimentId].some(
      (value) => value !== undefined,
    )
  )
    requireEnabled(await readAreas(ctx.db), "ideas");
  else return current;
  const hasExplicitIdea =
    input.idea !== undefined || input.ideaId !== undefined;
  let ideaId =
    input.idea !== undefined
      ? input.idea === null
        ? null
        : (await getIdea(ctx, input.idea)).id
      : input.ideaId !== undefined
        ? input.ideaId
        : current.ideaId;

  const experimentInput =
    input.experiment !== undefined ? input.experiment : input.experimentId;
  const experimentId =
    experimentInput !== undefined ? experimentInput : current.experimentId;

  if (experimentId !== null) {
    const [exp] = await ctx.db
      .select({ id: s.experiment.id, ideaId: s.experiment.ideaId })
      .from(s.experiment)
      .where(eq(s.experiment.id, experimentId));
    const foundExp = found(exp, "Experiment");
    if (hasExplicitIdea && ideaId !== foundExp.ideaId) {
      validation(
        "The linked experiment belongs to a different idea. Match the idea or unlink the experiment first.",
      );
    }
    ideaId = foundExp.ideaId;
  }

  return { ideaId, experimentId };
}

export async function createTask(
  ctx: RunContext,
  input: Details &
    z.output<z.ZodObject<typeof taskAssignment>> & {
      status?: "draft" | "todo" | "backlog";
      confirmed?: boolean;
      ideaId?: string | null;
      experimentId?: string | null;
      playbookDocId?: string | null;
      /** A playbook step's text, checked against its writer when the step was saved. */
      fromPlaybook?: boolean;
    },
  source?: { id: string; draft: boolean; extractorId?: string },
  look?: { checked?: ReadonlySet<number>; similar?: SimilarTask[] },
) {
  if (!input.fromPlaybook) {
    checkText(ctx, "title", input.title, !!source?.draft);
    checkText(ctx, "body", input.body, !!source?.draft);
  }
  const ownerStrict =
    ctx.actor.kind === "agent" && ctx.actor.ownerId
      ? (await ownerAutonomy(ctx, ctx.actor.ownerId)) === "approval"
      : false;
  // Look before creating, for task.create and always for a draft from a
  // source (extraction, import): an agent's or a source's near-duplicate is
  // refused with the task it repeats; a person sees what looks similar.
  if (look || source?.draft) {
    const checked = look?.checked ?? new Set<number>();
    const refuse = ctx.actor.kind === "agent" || !!source?.draft;
    const twin = refuse
      ? await openTwin(ctx, input, source, ownerStrict)
      : undefined;
    if (twin && !checked.has(twin.num)) throw new AlreadyThere(twin, twin);
    const similar = await similarOpenTasks(
      ctx,
      input,
      checked,
      source,
      ownerStrict,
    );
    if (refuse && similar[0]) throw new AlreadyThere(similar[0]);
    if (look) look.similar = similar;
  }
  const project = input.project ? await getProject(ctx, input.project) : null;
  const { ideaId, experimentId } = await resolveTaskIdeaLinks(
    ctx,
    { ideaId: null, experimentId: null },
    input,
  );
  const assignee =
    input.assignee === undefined
      ? ctx.actor
      : input.assignee === null
        ? null
        : await getActor(ctx, input.assignee);
  const weight = input.weight ?? "easy";
  checkAssignee(weight, assignee);
  const arrives = arrival(
    ctx,
    source,
    input.confirmed,
    assignee,
    input.status,
    ownerStrict,
  );
  // Before anything is written, so a caller that catches DraftCeiling can
  // keep the item elsewhere and go on.
  if (arrives === "blocker")
    await draftCeiling(
      ctx,
      await draftWaitsFor(
        ctx,
        { assigneeId: assignee?.id ?? null, creatorId: ctx.actor.id },
        source,
      ),
    );
  const initial = arrives === "open" ? (input.status ?? "todo") : "draft";
  // An agent's note for its own work (or its owner's other agents) is a
  // record: nobody waits for it and it expires when abandoned.
  const record = arrives === "record";
  if (input.multiple && !input.options?.length)
    validation("Multiple choice requires options.");
  const task = await ctx.audit.insert("task", {
    title: input.title,
    // A body left empty is null, never an empty string that reads as text.
    body: input.body?.trim() ? input.body : null,
    projectId: project?.id,
    side: taskSide(project, input.side ?? null),
    weight,
    priority: input.priority,
    dueOn: input.dueOn,
    multiple: input.multiple,
    options: input.options,
    askedBy: input.options ? ctx.actor.id : null,
    tags: input.tags,
    sourceId: source?.id,
    ideaId,
    experimentId,
    playbookDocId: input.playbookDocId ?? null,
    status: initial,
    assigneeId: assignee?.id,
    creatorId: ctx.actor.id,
    updatedAt: stamp(ctx),
    plannedOn: initial === "todo" && assignee ? today(ctx) : null,
    expiresAt: record
      ? daysAfter(ctx.now, recordDays).toISOString()
      : initial === "backlog"
        ? expiry(ctx, input.dueOn)
        : null,
  });
  if (initial === "draft") {
    const recipient = await draftWaitsFor(ctx, task, source);
    await notify(ctx, task, "draft", recipient, undefined, {
      initiatorId: source?.extractorId,
    });
  } else {
    await notifyAssignment(ctx, task);
  }
  return task;
}

/**
 * Whose pile a new draft lands on; the ceiling counts that same pile. An
 * agent's extraction is reviewed by the person it works for, whoever the
 * draft is assigned to; any other draft goes to draftRecipient.
 */
async function draftWaitsFor(
  ctx: RunContext,
  task: Pick<Task, "assigneeId" | "creatorId">,
  source?: { draft: boolean },
) {
  if (source?.draft)
    return ctx.actor.kind === "agent" && ctx.actor.ownerId
      ? ctx.actor.ownerId
      : ctx.actor.id;
  return draftRecipient(ctx, task as Task);
}

/** How many drafts one agent may leave waiting for one person. */
export const draftLimit = 10;

/** How many titles a note about unfiled items names before "and N more". */
const namedTitles = 20;

/**
 * The line an import or extraction returns, and its source keeps, for what it
 * did not file because a pile reached draftLimit: how many, whose pile and
 * which. Nothing else keeps them; the source text is the record.
 */
export function notFiledNote(items: readonly { title: string; for: string }[]) {
  const people = [...new Set(items.map((item) => item.for))].join(", ");
  const named = items
    .slice(0, namedTitles)
    .map((item) => item.title.replace(/\s+/gu, " "))
    .join("; ");
  const more =
    items.length > namedTitles ? ` and ${items.length - namedTitles} more` : "";
  return `${items.length} not filed as drafts: ${people} already has ${draftLimit} open drafts from this agent. Not filed: ${named}${more}.`;
}

/** What an import or extraction says for an item whose work is already open. */
export const alreadyThereNote = (title: string, error: AlreadyThere) =>
  `${title.replace(/\s+/gu, " ")}: already there: Z-${error.match.num}`;

/**
 * One agent may keep at most `draftLimit` drafts waiting in one person's
 * pile. The next one is refused, whatever the agent was told: a person's
 * pile is their time, and a loop or an over-eager reading of a meeting must
 * not fill it. People are never limited, and records and open work are not
 * drafts that wait.
 */
async function draftCeiling(ctx: RunContext, recipientId: string | null) {
  if (ctx.actor.kind !== "agent") return;
  if (!recipientId) return;
  const taskCreator = alias(s.actor, "draft_creator");
  const taskAssignee = alias(s.actor, "draft_assignee");
  const [{ waiting }] = await ctx.db
    .select({ waiting: sql<number>`count(*)::int` })
    .from(s.inboxItem)
    .innerJoin(s.task, eq(s.task.id, s.inboxItem.taskId))
    .innerJoin(taskCreator, eq(taskCreator.id, s.task.creatorId))
    .leftJoin(taskAssignee, eq(taskAssignee.id, s.task.assigneeId))
    .where(
      and(
        eq(s.inboxItem.kind, "draft"),
        eq(s.inboxItem.actorId, recipientId),
        isNull(s.inboxItem.clearedAt),
        eq(s.task.status, "draft"),
        eq(s.task.creatorId, ctx.actor.id),
        sql`not ${recordSql(s.task, taskCreator, taskAssignee)}`,
      ),
    );
  if (waiting < draftLimit) return;
  const [person] = await ctx.db
    .select({ handle: s.actor.handle })
    .from(s.actor)
    .where(eq(s.actor.id, recipientId));
  const who = person ? `@${person.handle}` : "This person";
  throw new DraftCeiling(
    who,
    waiting,
    `${who} already has ${waiting} open drafts from you. Nothing created.`,
    `Put further items where they belong instead: what was decided into the meeting entry on the project timeline, facts into the page they concern, your own work into your own task. Or wait until ${who} has looked at the drafts.`,
  );
}

/**
 * The refusal when an agent's drafts for one person reach draftLimit. Bulk
 * paths (extraction, import, a run's follow-ups) catch it and keep the
 * remaining items where they came from instead of failing half-way.
 */
export type SimilarTask = Awaited<ReturnType<typeof similarOpenTasks>>[number];

/**
 * What createTask throws when the work is already there: an exact twin
 * (task.create answers with it) or a near-duplicate (refused, named).
 */
export class AlreadyThere extends OpError {
  constructor(
    public match: Pick<SimilarTask, "num" | "title"> &
      Partial<Pick<SimilarTask, "status" | "assignee">>,
    public twin?: Task,
  ) {
    super(
      "conflict",
      twin
        ? `Nothing created: Z-${match.num} is open with the same title. Work on it, or pass notDuplicateOf: [${match.num}] to create another.`
        : `Z-${match.num} "${match.title}" (${match.status}${match.assignee ? `, @${match.assignee}` : ""}) looks like the same work. Nothing created.`,
      `Comment on Z-${match.num} or update its Stand instead. If yours is different work, create it again with notDuplicateOf: [${match.num}].`,
    );
  }
}

export class DraftCeiling extends OpError {
  constructor(
    public who: string,
    public waiting: number,
    message: string,
    hint: string,
  ) {
    super("conflict", message, hint);
  }
}

/**
 * How a new task arrives: as open work, as an agent's record, or as a draft
 * that waits for a person (a blocker). Creation and duplicate matching both
 * ask this, so a twin is only ever found on the same side of the line.
 */
function arrival(
  ctx: RunContext,
  source: { id?: string; draft: boolean } | undefined,
  confirmed: boolean | undefined,
  assignee: Who | null,
  // The status asked for: a draft asked for is a draft, confirmed or not.
  status?: string,
  ownerStrict = false,
): "open" | "record" | "blocker" {
  if (
    !draftOnCreate(ctx, source, confirmed, assignee, ownerStrict) &&
    status !== "draft"
  )
    return "open";
  return isRecord(
    { status: "draft", sourceId: source?.id ?? null },
    ctx.actor,
    assignee,
    ownerStrict,
  )
    ? "record"
    : "blocker";
}

/**
 * Agents' tasks start as drafts, and so does everything extracted from a
 * source. An agent's confirmed counts only within its own circle: itself, its
 * person and that person's other agents, and only when the person's autonomy
 * setting does not require approval first. Anyone else accepts a draft first.
 */
function draftOnCreate(
  ctx: RunContext,
  source: { draft: boolean } | undefined,
  confirmed: boolean | undefined,
  assignee: Who | null,
  ownerStrict = false,
) {
  if (source?.draft) return true;
  if (ctx.actor.kind !== "agent") return false;
  // A task the server makes from a source (the AI hand-over) is confirmed
  // by the server, not by the agent, so the own-circle limit does not apply.
  if (source) return !confirmed;
  if (ownerStrict) return true;
  return !(confirmed && inOwnCircle(ctx.actor, assignee));
}

/**
 * Who decides on a draft: the person it is for, the person of the agent it
 * is for, else the person the author works for.
 */
export async function draftRecipient(ctx: RunContext, task: Task) {
  if (task.assigneeId) {
    const [assignee] = await ctx.db
      .select()
      .from(s.actor)
      .where(eq(s.actor.id, task.assigneeId));
    if (assignee?.kind === "agent" && assignee.ownerId) {
      const [person] = await ctx.db
        .select()
        .from(s.actor)
        .where(eq(s.actor.id, assignee.ownerId));
      if (person && !person.disabledAt) return person.id;
    }
  }
  return reviewers(ctx, task);
}

/**
 * The one way a draft changes hands: assignment, undo and the removal of an
 * actor all ask this. It recomputes the role with isRecord; only a person
 * may move a draft across the line (an agent could otherwise take a draft
 * off someone's pile, or put its own note on a person's pile). The result
 * is the expiry that belongs to the new role: a record keeps or gets its
 * deadline, a blocker has none. Not a draft: nothing to decide.
 */
export async function moveDraft(
  ctx: RunContext,
  task: Pick<
    Task,
    "status" | "sourceId" | "creatorId" | "assigneeId" | "expiresAt"
  >,
  next: { status: string; sourceId: string | null; assignee: Who | null },
) {
  if (next.status !== "draft") return { expiresAt: undefined };
  const { creator, assignee, ownerStrict } = await taskParties(ctx.db, task);
  const before = isRecord(task, creator, assignee, ownerStrict);
  const after = isRecord(next, creator, next.assignee, ownerStrict);
  if (task.status === "draft" && before !== after && ctx.actor.kind !== "human")
    forbidden(
      before
        ? "Only a person can put your own note on someone else's plan."
        : "Only a person can turn a draft that waits for someone into your own note.",
      before
        ? "Create a new task for that person instead; it arrives as a draft they accept."
        : "Create your own task for the work, or ask your person.",
    );
  const kept = task.status === "draft" && before && after && task.expiresAt;
  return {
    expiresAt: after
      ? kept || daysAfter(ctx.now, recordDays).toISOString()
      : null,
  };
}

/**
 * After a draft changed hands some other way (undo), give it the expiry its
 * role needs, with the same rule as moveDraft.
 */
export async function settleDraft(ctx: RunContext, id: string) {
  const [task] = await ctx.db.select().from(s.task).where(eq(s.task.id, id));
  if (task?.status !== "draft") return;
  const record = await taskIsRecord(ctx.db, task);
  const expiresAt = record
    ? task.expiresAt || daysAfter(ctx.now, recordDays).toISOString()
    : null;
  if (expiresAt !== task.expiresAt)
    await ctx.audit.update("task", task, { expiresAt });
}

/** The acting agent created or holds this record. */
async function ownsRecord(ctx: RunContext, task: Task) {
  if (task.creatorId !== ctx.actor.id && task.assigneeId !== ctx.actor.id)
    return false;
  return taskIsRecord(ctx.db, task);
}

async function notifyAssignment(
  ctx: RunContext,
  task: Task,
  forOwnerId?: string,
) {
  if (task.assigneeId !== (forOwnerId ?? ctx.actor.id))
    await notify(ctx, task, "assigned", task.assigneeId, undefined, {
      forOwnerId,
    });
  if (task.options?.length && !task.answer)
    await notify(ctx, task, "answer", task.assigneeId, undefined, {
      forOwnerId,
    });
}

const assignee = alias(s.actor, "assignee");
const creator = alias(s.actor, "creator");
const taskCardFields = {
  id: s.task.id,
  num: s.task.num,
  title: s.task.title,
  preview: sql<string | null>`left(${s.task.body}, 140)`,
  status: s.task.status,
  weight: s.task.weight,
  priority: s.task.priority,
  assignee: assignee.handle,
  assigneeKind: assignee.kind,
  creator: creator.handle,
  creatorKind: creator.kind,
  project: s.project.slug,
  side: s.task.side,
  tags: s.task.tags,
  plannedOn: s.task.plannedOn,
  dueOn: s.task.dueOn,
  expiresAt: s.task.expiresAt,
  trashedAt: s.task.trashedAt,
  blocker: s.task.blocker,
  stand: s.task.stand,
  previousRun: s.task.previousRun,
  clarifications: s.task.clarifications,
  updatedAt: s.task.updatedAt,
  voiceFileId: s.source.voiceFileId,
  idea: s.idea.num,
  experimentId: s.task.experimentId,
  // Live record: an agent's own note, unconfirmed (see records.ts).
  record: recordSql(s.task, creator, assignee),
  // Finished record: an agent closed it without a person's confirmation.
  unconfirmed: s.task.unconfirmed,
};
export async function listTasks(
  ctx: OpContext,
  input: z.output<typeof listInput>,
  next = false,
) {
  const areas = await readAreas(ctx.db);
  if (input.dispatchable) requireEnabled(areas, "runner");
  if (input.idea || input.experiment) requireEnabled(areas, "ideas");
  const statuses = input.dispatchable
    ? (["todo", "doing"] as const)
    : (input.statuses ??
      (input.status
        ? [input.status]
        : (["draft", "backlog", "todo", "doing", "review"] as const)));
  const closedOnly = statuses.every(
    (status) => status === "done" || status === "trash",
  );
  const who =
    input.mine || input.dispatchable
      ? ctx.actor
      : input.assignee
        ? await getActor(ctx, input.assignee, false)
        : undefined;
  const project = input.project
    ? await getProject(ctx, input.project)
    : undefined;
  const ideaRow = input.idea ? await getIdea(ctx, input.idea) : undefined;
  const cards = await ctx.db
    .select(taskCardFields)
    .from(s.task)
    .leftJoin(assignee, eq(assignee.id, s.task.assigneeId))
    .innerJoin(creator, eq(creator.id, s.task.creatorId))
    .leftJoin(s.project, eq(s.project.id, s.task.projectId))
    .leftJoin(s.source, eq(s.source.id, s.task.sourceId))
    .leftJoin(s.idea, eq(s.idea.id, s.task.ideaId))
    .where(
      and(
        inArray(s.task.status, [...statuses]),
        who
          ? eq(s.task.assigneeId, who.id)
          : input.assignee === null
            ? isNull(s.task.assigneeId)
            : undefined,
        project
          ? or(
              eq(s.task.projectId, project.id),
              input.subprojects
                ? and(
                    eq(s.project.parentId, project.id),
                    isNull(s.project.archivedAt),
                  )
                : undefined,
            )
          : undefined,
        ideaRow ? eq(s.task.ideaId, ideaRow.id) : undefined,
        input.experiment
          ? eq(s.task.experimentId, input.experiment)
          : undefined,
        input.tier ? eq(s.project.tier, input.tier) : undefined,
        input.weight ? eq(s.task.weight, input.weight) : undefined,
        input.priority ? eq(s.task.priority, input.priority) : undefined,
        input.tag ? sql`${input.tag} = any(${s.task.tags})` : undefined,
        next || input.dispatchable || input.blocked === false
          ? isNull(s.task.blocker)
          : input.blocked
            ? isNotNull(s.task.blocker)
            : undefined,
        input.creatorKind ? eq(creator.kind, input.creatorKind) : undefined,
        input.dispatchable
          ? and(
              dispatchableTask(ctx.actor.id, ctx.now),
              sql`${s.project.id} is not null`,
              isNull(s.task.runPreference),
            )
          : undefined,
      ),
    )
    .orderBy(
      ...(input.sort === "due"
        ? [sql`${s.task.dueOn} asc nulls last`]
        : // Closed work reads newest first, before the limit cuts it.
          input.sort === "changed" || closedOnly
          ? [desc(s.task.updatedAt)]
          : []),
      desc(s.task.priority),
      ...(next ? [desc(sql`${s.task.status} = 'doing'`)] : []),
      s.task.num,
    )
    .limit(input.limit ?? 100)
    .offset(input.offset ?? 0);
  const entries = areas.time
    ? await queryEntries(ctx, {
        taskIds: cards.map((card) => card.id),
      })
    : [];
  const time = new Map<string, { trackedSeconds: number; timing: string[] }>();
  for (const { entry, person } of entries) {
    if (!entry.taskId) continue;
    const total = time.get(entry.taskId) ?? { trackedSeconds: 0, timing: [] };
    if (entry.endedAt)
      total.trackedSeconds += elapsed(
        Date.parse(entry.startedAt),
        Date.parse(entry.endedAt),
      );
    else total.timing.push(person.handle);
    time.set(entry.taskId, total);
  }
  return cards.map((card) => ({
    ...card,
    ...(!areas.ideas ? { idea: null, experimentId: null } : {}),
    ...(time.get(card.id) ?? { trackedSeconds: 0, timing: [] }),
  }));
}

export async function transition(
  ctx: RunContext,
  task: Task,
  next: Task["status"],
  {
    action,
    assigneeId,
  }: {
    action?: "approve" | "restore" | "sweep" | "reject";
    assigneeId?: string | null;
  } = {},
) {
  if (
    task.status === next &&
    (assigneeId === undefined || assigneeId === task.assigneeId)
  )
    return task;
  if (task.status === "trash" && action !== "restore") {
    if (ctx.actor.kind !== "human")
      forbidden(
        "Only humans can restore trashed tasks.",
        "Ask your owner to restore this task.",
      );
    action = "restore";
  }
  // An agent closes or discards its own record without a person; it stays
  // marked as never confirmed.
  const closingRecord =
    task.status === "draft" &&
    !action &&
    ctx.actor.kind === "agent" &&
    (next === "done" || next === "trash") &&
    (await ownsRecord(ctx, task));
  if (task.status === "draft" && !action && !closingRecord) {
    if (ctx.actor.kind !== "human")
      conflict(
        "Use task.approve or task.reject to resolve the draft.",
        "A record you noted for your own work you can close with task.status done and a line of proof.",
      );
    // A person moving a draft confirms it (or, into the trash, rejects it).
    action = next === "trash" ? "reject" : "approve";
  }
  if (next === "draft") validation("Draft status is set when creating a task.");
  if (task.status === "review" && next === "done" && action !== "approve") {
    if (ctx.actor.kind !== "human")
      conflict("Use task.approve to finish work in review.");
    action = "approve";
  }
  if (next === "done" && ctx.actor.kind === "agent") {
    const dispatched = await ctx.db.query.event.findFirst({
      columns: { id: true },
      where: and(
        eq(s.event.op, "run.start"),
        sql`${s.event.after}->>'taskId' = ${task.id}`,
      ),
    });
    if (dispatched) conflict("Dispatched tasks require human approval.");
  }
  if (
    next === "done" &&
    task.weight === "big" &&
    action !== "approve" &&
    ctx.actor.kind === "agent"
  )
    next = "review";
  if (
    task.status === next &&
    (assigneeId === undefined || assigneeId === task.assigneeId)
  )
    return task;
  const recipient = assigneeId === undefined ? task.assigneeId : assigneeId;
  if (recipient && next !== "done" && next !== "trash") {
    const former = await ctx.db.query.actor.findFirst({
      where: and(eq(s.actor.id, recipient), isNotNull(s.actor.removedAt)),
    });
    if (former) assigneeId = null;
  }
  if (next === "done" && (await isAreaOn(ctx.db, "time")))
    await stopTaskTimer(ctx, task);
  const changed = await ctx.audit.update("task", task, {
    assigneeId,
    runPreference:
      assigneeId !== undefined && assigneeId !== task.assigneeId
        ? null
        : undefined,
    stand:
      assigneeId !== undefined && assigneeId !== task.assigneeId
        ? inheritedStand(task)
        : undefined,
    status: next,
    updatedAt: stamp(ctx),
    plannedOn:
      next === "todo" &&
      (assigneeId === undefined ? task.assigneeId : assigneeId)
        ? today(ctx)
        : next === "doing"
          ? task.plannedOn
          : null,
    expiresAt: next === "backlog" ? expiry(ctx, task.dueOn) : null,
    doneAt: next === "done" ? stamp(ctx) : null,
    trashedAt: next === "trash" ? stamp(ctx) : null,
    approvedAt: action === "approve" ? stamp(ctx) : null,
    approvedBy: action === "approve" ? ctx.actor.id : null,
    unconfirmed: closingRecord && next === "done" ? true : undefined,
  });
  if (next === "trash" || task.status === "trash")
    await closeTaskRequests(ctx, task.id);
  if (task.status === "draft")
    await clearTaskInbox(ctx, task, "draft", action ?? "closed");
  if (task.status === "backlog")
    await clearTaskInbox(ctx, task, "expiry", next);
  if (task.status === "review")
    await clearTaskInbox(ctx, task, "approval", next);
  if (next === "trash" || next === "done") {
    for (const kind of ["assigned", "answer", "suggestion"] as const)
      await clearTaskInbox(ctx, task, kind, next);
  }
  if (next === "todo" && (task.status === "draft" || task.status === "trash"))
    await notifyAssignment(ctx, changed);
  if (next === "review" && task.weight === "big") {
    const [owner] = await ctx.db
      .select()
      .from(s.actor)
      .where(
        and(
          eq(s.actor.role, "owner"),
          eq(s.actor.kind, "human"),
          isNull(s.actor.disabledAt),
        ),
      );
    await notify(ctx, changed, "approval", owner?.id ?? null);
  }
  if (next === "done" && changed.projectId) {
    await ctx.audit.insert("timeline", {
      projectId: changed.projectId,
      at: stamp(ctx),
      kind: "done",
      level: 3,
      title: changed.title,
      taskId: changed.id,
      actorId: ctx.actor.id,
    });
  }
  return changed;
}

async function transferExpiryCards(ctx: RunContext, task: Task) {
  if (task.status !== "backlog") return;
  const cards = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        eq(s.inboxItem.taskId, task.id),
        eq(s.inboxItem.kind, "expiry"),
        isNull(s.inboxItem.clearedAt),
      ),
    );
  const recipient = task.assigneeId ?? task.creatorId;
  for (const card of cards)
    if (card.actorId !== recipient)
      await ctx.audit.update("inbox_item", card, { actorId: recipient });
}

const create = defineOp({
  name: "task.create",
  summary: "Create a task for ordered or lasting work.",
  kind: "write",
  positional: ["title"],
  input: z.strictObject({
    idempotencyKey: idempotencyKey.optional(),
    ...details,
    ...taskAssignment,
    confirmed: z
      .boolean()
      .optional()
      .describe(
        "Person ordered or promised this; skips draft for your circle unless autonomy is approval.",
      ),
    status: z
      .enum(["draft", "todo", "backlog"])
      .optional()
      .describe("Initial status (default todo)."),
    notDuplicateOf: z
      .array(taskRef)
      .max(20)
      .optional()
      .describe("Checked similar tasks that are different work."),
  }),
  async handler(ctx, { notDuplicateOf, ...input }) {
    const checked = new Set((notDuplicateOf ?? []).map(taskNo));
    const agent = ctx.actor.kind === "agent";
    const ownerStrict =
      agent && ctx.actor.ownerId
        ? (await ownerAutonomy(ctx, ctx.actor.ownerId)) === "approval"
        : false;
    const hints = (task: Task) =>
      agent
        ? [
            task.status === "draft" && ownerStrict
              ? "Arrives as a draft: your person's autonomy setting requires approval before tasks go onto their list."
              : input.confirmed && task.status === "draft"
                ? "Arrives as a draft the receiver accepts: confirmed counts only for you, your person and their agents."
                : undefined,
            onlyAChoice(input.title, input.body)
              ? "If you need a person to choose, use request.ask linked to this task."
              : undefined,
          ].filter((note) => note !== undefined)
        : [];
    const hint = (task: Task) => {
      const notes = hints(task);
      return {
        ...(agent && ownerStrict && task.status === "draft"
          ? { code: "approval_required" as const }
          : {}),
        ...(notes.length ? { hint: notes.join(" ") } : {}),
      };
    };
    // createTask looks first: an agent's exact twin comes back as it is,
    // its near-duplicate is refused; a person sees what looks similar.
    const look: { checked: Set<number>; similar?: SimilarTask[] } = { checked };
    let task: Task;
    try {
      task = await createTask(ctx, input, undefined, look);
    } catch (error) {
      if (!(error instanceof AlreadyThere) || !error.twin) throw error;
      const twin = error.twin;
      return {
        ...twin,
        url: workspaceUrl(ctx, `/?t=${twin.num}`),
        duplicate: true as const,
        notice: error.message,
        ...hint(twin),
      };
    }
    return {
      ...task,
      url: workspaceUrl(ctx, `/?t=${task.num}`),
      ...(look.similar?.length ? { similar: look.similar } : {}),
      ...hint(task),
    };
  },
});

const choiceLine =
  /^\s*(?:[-*•]\s*)?(?:(?:weg|option|variante|möglichkeit|way)\s*[1-9a-d]\b|[A-D]\s*[:)])/i;
// "Choose option A or B" asks as plainly as a question mark does.
const choiceVerb =
  /^\s*(?:choose|pick|decide|select|wähle|wählen|entscheide|entscheiden|auswählen)\b/i;
const choiceTitle =
  /\b(?:weg|option|variante|möglichkeit|way)\s*[1-9a-d]\s*(?:\/|,|oder|or)\s*(?:(?:weg|option|variante|möglichkeit|way)\s*)?[1-9a-d]\b/i;

/**
 * The text reads like a choice between ways and little else: at least two
 * option lines (or a question like "Weg 1/2/3?") and at most one sentence
 * around them. A guess from wording, so it only adds a hint to the result.
 */
export function onlyAChoice(title: string, body?: string | null) {
  const lines = (body ?? "").split(/\r?\n/).filter((line) => line.trim());
  const choices = lines.filter((line) => choiceLine.test(line)).length;
  // A title alone counts only when it asks: "Option A or B under load" is work.
  const asks = title.includes("?") || choiceVerb.test(title);
  if (choices < 2 && !(choiceTitle.test(title) && asks)) return false;
  const rest = lines
    .filter((line) => !choiceLine.test(line))
    .join(" ")
    .split(/[.!?]+(?:\s+|$)/)
    .filter((part) => part.trim()).length;
  return rest <= 1;
}

/**
 * Open work (a draft, backlog, todo, doing or review task) that reads like
 * the new task: in its project, or in every project when none is given.
 * The closest first, at most three; tasks the caller named as checked are
 * left out. Trigram similarity on title and body (similar.ts).
 */
async function similarOpenTasks(
  ctx: RunContext,
  input: {
    title: string;
    body?: string | null;
    project?: string | null;
    assignee?: string | null;
    confirmed?: boolean;
    status?: string;
  },
  checked: ReadonlySet<number>,
  source?: { id?: string; draft: boolean },
  ownerStrict = false,
) {
  const project = input.project ? await getProject(ctx, input.project) : null;
  const who =
    input.assignee === undefined
      ? ctx.actor
      : input.assignee === null
        ? null
        : await getActor(ctx, input.assignee);
  // As for exact twins (openTwin): an agent's own record matches only
  // another record, and open work or a draft for a person only its kind.
  const record =
    arrival(ctx, source, input.confirmed, who, input.status, ownerStrict) ===
    "record";
  const creator = alias(s.actor, "similar_creator");
  const open = ["draft", "backlog", "todo", "doing", "review"] as const;
  // Title and body are both trigram-indexed, workspace-wide (0025).
  await trigramFloor(ctx.db, workThresholds);
  const near = nearDuplicateSql(
    { title: s.task.title, body: s.task.body },
    input,
    workThresholds,
  );
  const rows = await ctx.db
    .select({
      num: s.task.num,
      title: s.task.title,
      status: s.task.status,
      assignee: assignee.handle,
      project: s.project.slug,
      score: sql<number>`round((${near.score})::numeric, 2)::float8`,
      titleScore: near.titleScore,
      body: s.task.body,
    })
    .from(s.task)
    .innerJoin(creator, eq(creator.id, s.task.creatorId))
    .leftJoin(assignee, eq(assignee.id, s.task.assigneeId))
    .leftJoin(s.project, eq(s.project.id, s.task.projectId))
    .where(
      and(
        inArray(s.task.status, [...open]),
        project ? eq(s.task.projectId, project.id) : undefined,
        checked.size ? notInArray(s.task.num, [...checked]) : undefined,
        record
          ? recordSql(s.task, creator, assignee)
          : sql`not ${recordSql(s.task, creator, assignee)}`,
        near.match,
      ),
    )
    .orderBy(
      desc(sql`${near.titleScore} >= ${workThresholds.title}`),
      desc(near.score),
      desc(s.task.num),
    )
    .limit(20);
  const alike: SimilarRow[] = [];
  for (const { titleScore, body, ...row } of rows) {
    if (differentLabels(input.title, row.title)) continue;
    if (
      titleScore >= workThresholds.title ||
      (await sameBody(ctx, input.body ?? "", body ?? ""))
    )
      alike.push(row);
    if (alike.length === 3) break;
  }
  return alike;
}
type SimilarRow = {
  num: number;
  title: string;
  status: Task["status"];
  assignee: string | null;
  project: string | null;
  score: number;
};

/**
 * A body that matched says the same once the source both tasks cite is left
 * out (withoutSharedSource): different work from one meeting is not a twin.
 */
async function sameBody(ctx: RunContext, mine: string, theirs: string) {
  const stripped = withoutSharedSource(mine, theirs);
  if (!stripped) return true; // The indexed body score already matched.
  const [left, right] = stripped;
  if (left.length < workThresholds.minBody) return false;
  const [row] = resultRows<{ score: number }>(
    await ctx.db.execute(
      sql`select similarity(lower(${right}), lower(${left.slice(0, bodySample)})) as score`,
    ),
  );
  return Number(row?.score ?? 0) >= workThresholds.body;
}

/** Case, accents' composition, punctuation and spacing do not make a new title. */
export function sameTitle(title: string) {
  return title
    .normalize("NFKC")
    .toLocaleLowerCase("de")
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}

/**
 * An open task with the same normalised title for the same assignee in the
 * same place (project, or none) that arrives the same way (arrival): open
 * work matches open work, a record a record, a blocker a blocker, so an
 * agent's own record never answers for a task meant for a person.
 */
async function openTwin(
  ctx: RunContext,
  input: {
    title: string;
    project?: string | null;
    assignee?: string | null;
    confirmed?: boolean;
    status?: string;
  },
  source?: { id?: string; draft: boolean },
  ownerStrict = false,
) {
  const project = input.project ? await getProject(ctx, input.project) : null;
  const assignee =
    input.assignee === undefined
      ? ctx.actor
      : input.assignee === null
        ? null
        : await getActor(ctx, input.assignee);
  const arrives = arrival(
    ctx,
    source,
    input.confirmed,
    assignee,
    input.status,
    ownerStrict,
  );
  const draft = arrives !== "open";
  const candidates = await ctx.db
    .select()
    .from(s.task)
    .where(
      and(
        draft
          ? eq(s.task.status, "draft")
          : inArray(s.task.status, ["backlog", "todo", "doing", "review"]),
        project ? eq(s.task.projectId, project.id) : isNull(s.task.projectId),
        assignee
          ? eq(s.task.assigneeId, assignee.id)
          : isNull(s.task.assigneeId),
      ),
    )
    .orderBy(s.task.num);
  const wanted = sameTitle(input.title);
  for (const task of candidates) {
    if (sameTitle(task.title) !== wanted) continue;
    if (!draft || (await taskIsRecord(ctx.db, task)) === (arrives === "record"))
      return task;
  }
  return undefined;
}
const get = defineOp({
  name: "task.get",
  summary: "Get task details, links and recent comments.",
  kind: "read",
  positional: ["id"],
  input: byId,
  async handler(ctx, { id }) {
    const task = await getTask(ctx, id);
    const areas = await readAreas(ctx.db);
    const [card] = await ctx.db
      .select({
        ...taskCardFields,
        // The answer and the addressed cursor must come from the same SQL snapshot.
        ...(ctx.actor.kind === "agent" && {
          answer: s.task.answer,
          answerCursor: sql<
            number | null
          >`case when ${s.task.answer} is not null or ${s.task.status} in ('done', 'trash') then (
          select max(${s.agentSignal.cursor}) from ${s.agentSignal}
          where ${s.agentSignal.agentId} = ${ctx.actor.id} and ${s.agentSignal.taskId} = ${s.task.id}
          and case when ${s.task.answer} is not null
            then ${taskSignalTransition("task-answer", true)}
            else ${taskSignalTransition("task-end", true)}
          end
        ) end`.mapWith((value): number | null =>
            value == null ? null : Number(value),
          ),
        }),
        assigneeName: assignee.name,
        assigneeRemovedAt: assignee.removedAt,
        creatorName: creator.name,
        creatorRemovedAt: creator.removedAt,
        agentDelivery: sql<
          "webhook" | "slack" | null
        >`${assignee.workerDelivery}->>'mode'`,
      })
      .from(s.task)
      .leftJoin(assignee, eq(assignee.id, s.task.assigneeId))
      .innerJoin(creator, eq(creator.id, s.task.creatorId))
      .leftJoin(s.project, eq(s.project.id, s.task.projectId))
      .leftJoin(s.source, eq(s.source.id, s.task.sourceId))
      .leftJoin(s.idea, eq(s.idea.id, s.task.ideaId))
      .where(eq(s.task.id, task.id));
    if (card.answerCursor) {
      const match = await ctx.db
        .select()
        .from(s.agentSignal)
        .where(eq(s.agentSignal.cursor, card.answerCursor));
      if (!(await readableSignals(ctx, match)).length) card.answerCursor = null;
    }
    const from = alias(s.task, "link_from");
    const to = alias(s.task, "link_to");
    const links = await ctx.db
      .select({
        id: s.taskLink.id,
        from: from.num,
        to: to.num,
        kind: s.taskLink.kind,
        // Whether what blocks this task is done yet, without another read.
        fromStatus: from.status,
        toStatus: to.status,
      })
      .from(s.taskLink)
      .innerJoin(from, eq(from.id, s.taskLink.fromId))
      .innerJoin(to, eq(to.id, s.taskLink.toId))
      .where(or(eq(s.taskLink.fromId, task.id), eq(s.taskLink.toId, task.id)));
    const entries = areas.time
      ? await queryEntries(ctx, { taskIds: [task.id] })
      : [];
    const byActor: Record<string, number> = Object.create(null);
    const running = [];
    let seconds = 0;
    for (const { entry, person } of entries) {
      if (!entry.endedAt) {
        running.push({ actor: person.handle, since: iso(entry.startedAt) });
        continue;
      }
      const tracked = elapsed(
        Date.parse(entry.startedAt),
        spanEnd(entry, ctx.now),
      );
      seconds += tracked;
      byActor[person.handle] = (byActor[person.handle] ?? 0) + tracked;
    }
    const [routine] = await ctx.db
      .select({
        id: s.routine.id,
        title: s.routine.title,
        assetId: s.routine.assetId,
      })
      .from(s.routineRun)
      .innerJoin(s.routine, eq(s.routineRun.routineId, s.routine.id))
      .where(eq(s.routineRun.taskId, task.id));
    const comments = await ctx.db
      .select({
        id: s.comment.id,
        body: s.comment.body,
        kind: s.comment.kind,
        author: s.actor.handle,
        createdAt: s.comment.createdAt,
      })
      .from(s.comment)
      .innerJoin(s.actor, eq(s.actor.id, s.comment.authorId))
      .where(eq(s.comment.taskId, task.id))
      .orderBy(desc(s.comment.createdAt), desc(s.comment.id))
      .limit(5);
    const reference = (await fromMeeting(ctx.db, task.id))
      ? meetingReference
      : undefined;
    return {
      ...task,
      ...card,
      ...(reference ? { reference } : {}),
      ...(!areas.ideas ? { idea: null, ideaId: null, experimentId: null } : {}),
      ...(!areas.runner
        ? { runPreference: null, uncertainRunId: null, agentDelivery: null }
        : {}),
      links,
      routine: routine
        ? { ...routine, assetId: areas.asse ? routine.assetId : null }
        : null,
      comments,
      trackedSeconds: seconds,
      timing: running.map(({ actor }) => actor),
      time: { seconds, running, byActor },
    };
  },
});
const list = defineOp({
  name: "task.list",
  summary: "List tasks, open by default.",
  kind: "read",
  input: listInput,
  handler: listTasks,
});
export function requireBigTaskDowngradeHuman(ctx: OpContext) {
  if (ctx.actor.kind !== "human")
    forbidden(
      "Only a human can lower the weight of a big task.",
      "Ask a human to change the weight.",
    );
}

const update = defineOp({
  name: "task.update",
  summary: "Edit a task or suggest text/side edits.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({ ...details, title: title.optional(), id }),
  async handler(
    ctx,
    { id, title, body, project, side, options, idea, experiment, ...fields },
  ) {
    const task = await getTask(ctx, id);
    checkText(ctx, "title", title);
    checkText(ctx, "body", body);
    if (
      task.weight === "big" &&
      fields.weight !== undefined &&
      fields.weight !== "big"
    )
      requireBigTaskDowngradeHuman(ctx);
    // Only a human may decide that hard work is easy enough for an agent.
    if (task.weight === "hard" && fields.weight === "easy") human(ctx);
    if (
      ctx.actor.kind === "agent" &&
      task.status === "done" &&
      fields.weight === "big" &&
      task.weight !== "big"
    )
      conflict("Reopen the task before changing its weight to big.");
    let suggestion: typeof s.comment.$inferSelect | null = null;
    const needsReview =
      ctx.actor.kind === "agent" &&
      (task.creatorId !== ctx.actor.id || task.status !== "draft");
    // Fields sent unchanged are not part of the edit (or of a suggestion).
    if (title === task.title) title = undefined;
    // An emptied body is null, never an empty string that reads as text.
    if (body != null && !body.trim()) body = null;
    if (body === task.body) body = undefined;
    const change: Partial<typeof s.task.$inferInsert> = { ...fields };
    let suggestedSide: NonNullable<Task["side"]> | undefined;
    if (project !== undefined || side !== undefined) {
      const current =
        project === undefined && task.projectId
          ? (
              await ctx.db
                .select()
                .from(s.project)
                .where(eq(s.project.id, task.projectId))
            )[0]
          : project
            ? await getProject(ctx, project)
            : null;
      const projectId = current?.id ?? null;
      const defaultSide = taskSide(
        current,
        current?.tier === "produkt" ? task.side : null,
      );
      const nextSide =
        side === undefined ? defaultSide : taskSide(current, side);
      const baseSide = projectId === task.projectId ? task.side : defaultSide;
      if (
        needsReview &&
        side !== undefined &&
        nextSide &&
        nextSide !== baseSide
      )
        suggestedSide = nextSide;
      if (projectId !== task.projectId) {
        change.projectId = projectId;
        change.previousRun = null;
      }
      const updatedSide = suggestedSide ? baseSide : nextSide;
      if (updatedSide !== task.side) change.side = updatedSide;
    }
    if (idea !== undefined || experiment !== undefined) {
      const resolved = await resolveTaskIdeaLinks(
        ctx,
        { ideaId: task.ideaId, experimentId: task.experimentId },
        { idea, experiment },
      );
      if (resolved.ideaId !== task.ideaId) change.ideaId = resolved.ideaId;
      if (resolved.experimentId !== task.experimentId)
        change.experimentId = resolved.experimentId;
    }
    if (fields.weight === "hard" && task.assigneeId) {
      const [person] = await ctx.db
        .select()
        .from(s.actor)
        .where(eq(s.actor.id, task.assigneeId));
      checkAssignee("hard", person);
    }
    if (fields.multiple !== undefined && options === undefined)
      validation("Send the options together with their selection mode.");
    if (options === null && fields.multiple)
      validation("Multiple choice requires options.");
    const prose = [
      title === undefined ? undefined : `Title: ${title}`,
      body === undefined ? undefined : `Description: ${body ?? "(clear)"}`,
      options === undefined
        ? undefined
        : `Options: ${options?.join("\n") || "(clear)"}`,
      fields.tags === undefined
        ? undefined
        : `Tags: ${fields.tags.join(", ") || "(clear)"}`,
    ].filter((line) => line !== undefined);
    const { status: privateStatus, recordedPrivately } = prose.length
      ? await recordTaskRunText(ctx, task.id, prose.join("\n"))
      : {};
    if (privateStatus) {
      title = undefined;
      body = undefined;
      options = undefined;
      delete change.tags;
      delete change.multiple;
      await addComment(ctx, task, { body: privateStatus });
    }
    const receipt = recordedPrivately ? { recordedPrivately } : {};
    const patch = {
      ...(title === undefined ? {} : { title }),
      ...(body === undefined ? {} : { body }),
      ...(suggestedSide === undefined ? {} : { side: suggestedSide }),
    };
    if (needsReview && Object.keys(patch).length) {
      suggestion = await addComment(ctx, task, {
        body: "Suggested task edit.",
        kind: "suggestion",
        patch: {
          ...patch,
          base: {
            ...(title === undefined ? {} : { title: task.title }),
            ...(body === undefined ? {} : { body: task.body }),
            ...(suggestedSide === undefined
              ? {}
              : {
                  side: change.side === undefined ? task.side : change.side,
                  projectId: change.projectId ?? task.projectId,
                }),
          },
        },
      });
      await notify(
        ctx,
        task,
        "suggestion",
        await reviewers(ctx, task),
        suggestion.id,
      );
    } else {
      Object.assign(change, patch);
    }
    if (options !== undefined) {
      change.multiple = options ? (fields.multiple ?? task.multiple) : false;
      change.selections = null;
      change.options = options;
      change.askedBy = options ? ctx.actor.id : null;
      change.answer = null;
      change.answerBy = null;
    }
    if (
      fields.dueOn !== undefined &&
      task.status === "backlog" &&
      fields.dueOn !== task.dueOn
    ) {
      change.expiresAt = expiry(ctx, fields.dueOn);
    }
    if (!Object.keys(change).length) return { ...task, suggestion, ...receipt };
    const result = await ctx.audit.update("task", task, {
      ...change,
      updatedAt: stamp(ctx),
    });
    if (change.expiresAt !== undefined)
      await clearTaskInbox(ctx, task, "expiry", "rescheduled");
    if (options !== undefined) {
      await clearTaskInbox(ctx, task, "answer", "options_updated");
      if (options && !["draft", "done", "trash"].includes(task.status))
        await notify(ctx, result, "answer", result.assigneeId);
    }
    return { ...result, suggestion, ...receipt };
  },
});
const setStatus = defineOp({
  name: "task.status",
  summary: "Change status (agents add a proof note for done).",
  kind: "write",
  positional: ["id", "status"],
  input: z.strictObject({
    id,
    status,
    note: z
      .string()
      .trim()
      .min(1)
      .optional()
      .describe("One-line proof for done."),
  }),
  async handler(ctx, { id, status, note }) {
    // Agents cannot restore from the trash: for a connection it counts as
    // deleting, which needs the highest level.
    if (status === "trash")
      requireAccess(ctx, "task.status trash", "destructive");
    const task = await getTask(ctx, id);
    const closing = status === "done" && task.status !== "done";
    if (closing && ctx.actor.kind === "agent" && !note)
      validation(
        "note: Add one line of proof, such as a commit, URL or test result.",
      );
    if (note) {
      if (!closing) validation("note: Supply proof only when closing a task.");
      if (ctx.actor.kind === "agent" && /[\r\n\u2028\u2029]/.test(note))
        validation("note: Keep the proof on one line.");
      checkText(ctx, "comment", note);
    }
    // Big work goes to review even when the agent asks to mark it done.
    const reviewing =
      task.status !== "review" &&
      (status === "review" || (closing && task.weight === "big"));
    if (
      task.status !== "draft" &&
      (reviewing ||
        (task.status === "doing" && ["todo", "backlog"].includes(status)))
    )
      requireStand(ctx, task);
    const routed = note
      ? await recordTaskRunText(ctx, task.id, note)
      : undefined;
    const result = await transition(ctx, task, status);
    if (note) await addComment(ctx, result, { body: routed?.status ?? note });
    if (note && !routed?.status && result.playbookDocId)
      await recordPlaybookLearning(ctx, result, note);
    return {
      ...result,
      ...(routed?.recordedPrivately && {
        recordedPrivately: routed.recordedPrivately,
      }),
    };
  },
});
const claim = defineOp({
  name: "task.claim",
  summary: "Set doing on an assigned or unassigned easy task.",
  kind: "write",
  positional: ["id"],
  input: byId,
  async handler(ctx, { id }) {
    const task = await getTask(ctx, id);
    if (task.assigneeId && task.assigneeId !== ctx.actor.id)
      conflict(
        "Another actor holds this task. Run zack next to find other work.",
      );
    if (!claimableStatuses.includes(task.status))
      conflict("Claim a task in todo, backlog or doing.");
    if (
      !task.assigneeId &&
      ctx.actor.kind === "agent" &&
      task.weight !== "easy"
    )
      validation("Nur Menschen können schwere oder große Aufgaben nehmen.");
    checkAssignee(task.weight, ctx.actor);
    if (task.status === "doing" && task.assigneeId === ctx.actor.id)
      return { ...task, assignee: ctx.actor.handle };
    // The operation registry serializes writes before reading the assignee.
    const assigned = await transition(ctx, task, "doing", {
      assigneeId: ctx.actor.id,
    });
    if (assigned.options?.length && !assigned.answer && !task.assigneeId)
      await notify(ctx, assigned, "answer", ctx.actor.id);
    return { ...assigned, assignee: ctx.actor.handle };
  },
});
const release = defineOp({
  name: "task.release",
  summary: "Return a task you hold to the bulletin board.",
  kind: "write",
  positional: ["id"],
  input: byId,
  async handler(ctx, { id }) {
    const task = await getTask(ctx, id);
    if (task.assigneeId !== ctx.actor.id)
      forbidden(
        "Du kannst nur deine eigenen Aufgaben an die Pinnwand zurückgeben.",
      );
    if (!claimableStatuses.includes(task.status))
      conflict("Diese Aufgabe kann gerade nicht an die Pinnwand zurück.");
    requireStand(ctx, task);
    const released = await transition(ctx, task, "todo", { assigneeId: null });
    for (const kind of ["assigned", "answer"] as const)
      await clearTaskInbox(ctx, task, kind, "released");
    return released;
  },
});
export const assignTask = defineOp({
  name: "task.assign",
  summary: "Stand first. For your owner, name someone else.",
  kind: "write",
  positional: ["id", "assignee"],
  input: z.strictObject({ id, assignee: actorRef.nullable() }),
  async handler(ctx, { id, assignee }) {
    const task = await getTask(ctx, id);
    const person = assignee ? await getActor(ctx, assignee) : null;
    checkAssignee(task.weight, person);
    if (
      !task.assigneeId &&
      task.weight === "big" &&
      person?.kind === "agent" &&
      claimableStatuses.includes(task.status)
    )
      validation("Nur Menschen können große Aufgaben von der Pinnwand nehmen.");
    const assigneeId = person?.id ?? null;
    if (task.assigneeId === assigneeId) return task;
    const forOwnerId = await ownerAssignee(ctx, task);
    if (forOwnerId && (!assigneeId || assigneeId === ctx.actor.id))
      forbidden("Assign your owner's task to another person or agent.");
    const role = await moveDraft(ctx, task, {
      status: task.status,
      sourceId: task.sourceId,
      assignee: person,
    });
    // Claiming an unassigned task begins work. Any other agent reassignment leaves work behind.
    if (task.assigneeId || assigneeId !== ctx.actor.id)
      requireStand(ctx, task, { forOwnerId });
    const changed = await ctx.audit.update("task", task, {
      assigneeId,
      expiresAt: role.expiresAt,
      runPreference: null,
      stand: inheritedStand(task),
      plannedOn:
        task.status !== "todo"
          ? undefined
          : assigneeId
            ? task.assigneeId
              ? task.plannedOn
              : today(ctx)
            : null,
      updatedAt: stamp(ctx),
    });
    const draftReviewer =
      task.status === "draft" ? await draftRecipient(ctx, changed) : null;
    // The owner already reviews a draft assigned to them.
    const keepDraft = forOwnerId && draftReviewer === forOwnerId;
    for (const kind of ["assigned", "answer", "draft"] as const) {
      if (kind === "draft" && keepDraft) continue;
      await clearTaskInbox(ctx, task, kind, "reassigned");
    }
    await transferExpiryCards(ctx, changed);
    if (draftReviewer) {
      if (!keepDraft)
        await notify(ctx, changed, "draft", draftReviewer, undefined, {
          forOwnerId,
        });
    } else if (!["done", "trash"].includes(task.status)) {
      await notifyAssignment(ctx, changed, forOwnerId);
    }
    return changed;
  },
});
const decline = defineOp({
  name: "task.decline",
  summary: "Return a task to its creator.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id,
    reason: z.string().trim().optional().describe("Optional reason."),
  }),
  async handler(ctx, { id, reason }) {
    const task = await getTask(ctx, id);
    if (task.assigneeId !== ctx.actor.id)
      forbidden(
        "Only the current assignee may decline this task.",
        "Ask the current assignee to return it.",
      );
    if (task.status === "draft")
      conflict("Use task.approve or task.reject to resolve the draft.");
    const [creator] = await ctx.db
      .select()
      .from(s.actor)
      .where(eq(s.actor.id, task.creatorId));
    let recipient = creator;
    if (creator.kind === "agent") {
      const hint = "Ask the workspace owner to reassign the task.";
      if (!creator.ownerId)
        conflict("This task's creator has no owner to receive it.", hint);
      [recipient] = await ctx.db
        .select()
        .from(s.actor)
        .where(eq(s.actor.id, creator.ownerId));
    }
    if (!recipient || recipient.disabledAt)
      conflict(
        "This task has no active recipient for the handoff.",
        "Ask the workspace owner to reassign the task.",
      );
    const assigneeId = recipient.id;
    if (assigneeId === ctx.actor.id)
      conflict("There is nothing to hand back.", "Delete or finish the task.");
    requireStand(ctx, task);
    const note = reason || undefined;
    checkText(ctx, "declineReason", note);
    const wsLanguage = await resolvedWorkspaceLanguage(ctx.db);
    const routed = note
      ? await recordTaskRunText(ctx, task.id, note)
      : undefined;
    const comment = note
      ? t(wsLanguage, "serverErrors.taskDeclinedNote", {
          note: routed?.status ?? note,
        })
      : t(wsLanguage, "serverErrors.taskDeclined");
    checkText(ctx, "comment", comment);
    const changed =
      task.status === "doing"
        ? await transition(ctx, task, "todo", { assigneeId })
        : await ctx.audit.update("task", task, {
            assigneeId,
            runPreference: null,
            stand: inheritedStand(task),
            updatedAt: stamp(ctx),
          });
    for (const kind of ["assigned", "answer"] as const)
      await clearTaskInbox(ctx, task, kind, "declined", {
        actorId: ctx.actor.id,
      });
    await transferExpiryCards(ctx, changed);
    const receipt = await addComment(ctx, changed, { body: comment });
    await notify(ctx, changed, "declined", assigneeId, receipt.id);
    return {
      ...changed,
      ...(routed?.recordedPrivately && {
        recordedPrivately: routed.recordedPrivately,
      }),
    };
  },
});
const block = defineOp({
  name: "task.block",
  summary: "Block a task; notifies your owner unless you mention someone.",
  kind: "write",
  positional: ["id", "text"],
  input: z.strictObject({
    id,
    text: z.string().trim().min(1).describe(agentCommentRule),
  }),
  async handler(ctx, { id, text }) {
    const task = await getTask(ctx, id);
    checkText(ctx, "comment", text);
    // Your own task waits while blocked: the next one starts from its Stand.
    if (task.assigneeId === ctx.actor.id) requireStand(ctx, task);
    const { status, recordedPrivately } = await recordTaskRunText(
      ctx,
      task.id,
      text,
      {
        blocked: true,
      },
    );
    const blocker = status ?? text;
    const changed = await ctx.audit.update("task", task, {
      blocker,
      updatedAt: stamp(ctx),
    });
    const mentions = { notified: [] as string[], unresolved: [] as string[] };
    const comment = await addComment(
      ctx,
      changed,
      { kind: "blocker", body: blocker },
      mentions,
    );
    // An unattended agent's problem must reach a person: unless a person
    // was notified (mentioning only another agent reaches nobody), its own
    // person gets the card.
    const reachedPerson = mentions.notified.length
      ? (
          await ctx.db
            .select({ id: s.actor.id })
            .from(s.actor)
            .where(
              and(
                inArray(s.actor.handle, mentions.notified),
                eq(s.actor.kind, "human"),
              ),
            )
            .limit(1)
        ).length > 0
      : false;
    if (ctx.actor.kind === "agent" && !reachedPerson && ctx.actor.ownerId) {
      const [owner] = await ctx.db
        .select()
        .from(s.actor)
        .where(eq(s.actor.id, ctx.actor.ownerId));
      if (owner && !owner.disabledAt) {
        await notify(ctx, changed, "mention", owner.id, comment.id);
        mentions.notified.push(owner.handle);
      }
    }
    return {
      ...changed,
      mentions,
      ...(recordedPrivately && { recordedPrivately }),
    };
  },
});
const unblock = defineOp({
  name: "task.unblock",
  summary: "Clear a task blocker.",
  kind: "write",
  positional: ["id"],
  input: byId,
  async handler(ctx, { id }) {
    const task = await getTask(ctx, id);
    if (!task.blocker) return task;
    const changed = await ctx.audit.update("task", task, {
      blocker: null,
      updatedAt: stamp(ctx),
    });
    await notify(ctx, changed, "unblocked", task.assigneeId ?? task.creatorId);
    return changed;
  },
});
const answer = defineOp({
  name: "task.answer",
  summary: "Choose an answer from a task's options.",
  kind: "write",
  positional: ["id", "answer"],
  input: z.strictObject({
    id,
    answer: z
      .string()
      .min(1)
      .optional()
      .describe("Exact text of the single chosen answer."),
    selections: selectionList.optional(),
  }),
  async handler(ctx, { id, answer, selections }) {
    const task = await getTask(ctx, id);
    // Whoever answered may still change the answer after it went back.
    if (
      task.assigneeId &&
      task.assigneeId !== ctx.actor.id &&
      task.answerBy !== ctx.actor.id
    )
      forbidden("Only the assignee may answer this task.");
    if (task.multiple) {
      if (answer !== undefined)
        validation("Use selections for multiple choice.");
      selections = selectedOptions(task.options, selections);
      answer = selections.join(" · ");
    } else if (!answer || selections || !task.options?.includes(answer))
      validation("Choose one of the task's answer options.");
    // An agent's question answered by a person goes back to the agent, so it
    // leaves the person's lists and the agent can carry on with the answer.
    const askerId = task.askedBy ?? task.creatorId;
    const [asker] = askerId
      ? await ctx.db.select().from(s.actor).where(eq(s.actor.id, askerId))
      : [];
    const handBack =
      ctx.actor.kind === "human" &&
      asker?.kind === "agent" &&
      (!task.assigneeId || task.assigneeId === ctx.actor.id);
    const changed = await ctx.audit.update("task", task, {
      answer,
      selections,
      answerBy: ctx.actor.id,
      ...(handBack ? { assigneeId: asker.id } : {}),
      updatedAt: stamp(ctx),
    });
    await addComment(ctx, changed, { kind: "answer", body: answer });
    await clearTaskInbox(ctx, changed, "answer", "answered");
    if (task.answer !== answer)
      await notify(ctx, changed, "answered", task.askedBy ?? task.creatorId);
    return changed;
  },
});
const approve = defineOp({
  name: "task.approve",
  summary: "Approve draft or review.",
  kind: "write",
  positional: ["id"],
  input: byId,
  async handler(ctx, { id }) {
    human(ctx);
    const task = await getTask(ctx, id);
    if (task.status === "draft")
      return transition(ctx, task, "todo", { action: "approve" });
    if (task.status !== "review")
      conflict("Only a draft or task in review can be approved.");
    return transition(ctx, task, "done", { action: "approve" });
  },
});
const reject = defineOp({
  name: "task.reject",
  summary: "Reject draft or return review.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id,
    reason: z
      .string()
      .trim()
      .min(1)
      .optional()
      .describe("Reason for rejection."),
  }),
  async handler(ctx, { id, reason }) {
    human(ctx);
    const task = await getTask(ctx, id);
    if (task.status !== "draft" && task.status !== "review")
      conflict("Only drafts and tasks in review can be rejected.");
    checkText(ctx, "comment", reason);
    const changed = await transition(
      ctx,
      task,
      task.status === "draft" ? "trash" : "todo",
      { action: "reject" },
    );
    if (reason) await addComment(ctx, changed, { body: reason });
    return changed;
  },
});
const extend = defineOp({
  name: "task.extend",
  summary: "Extend backlog expiry by 7 days.",
  kind: "write",
  positional: ["id"],
  input: byId,
  async handler(ctx, { id }) {
    const task = await getTask(ctx, id);
    if (task.status !== "backlog" || task.dueOn)
      conflict("Only backlog tasks without a due date can be extended.");
    const from = new Date(
      Math.max(
        ctx.now.getTime(),
        task.expiresAt ? new Date(task.expiresAt).getTime() : 0,
      ),
    );
    const result = await ctx.audit.update("task", task, {
      expiresAt: daysAfter(from, 7).toISOString(),
      updatedAt: stamp(ctx),
    });
    await clearTaskInbox(ctx, task, "expiry", "extended");
    return result;
  },
});
const restore = defineOp({
  name: "task.restore",
  summary: "Restore a trashed task.",
  kind: "write",
  positional: ["id", "reason"],
  input: z.strictObject({
    id,
    reason: z
      .string()
      .trim()
      .optional()
      .describe("Optional note why the task was restored."),
    status: z
      .enum(["todo", "backlog"])
      .optional()
      .describe("Restored status (default backlog)."),
  }),
  async handler(ctx, { id, reason, status }) {
    if (ctx.actor.kind !== "human")
      forbidden(
        "Only humans can restore trashed tasks.",
        "Ask your owner to restore this task.",
      );
    const task = await getTask(ctx, id);
    if (task.status !== "trash")
      conflict("Only trashed tasks can be restored.");
    const note = reason || undefined;
    if (note) checkText(ctx, "comment", note);
    const changed = await transition(ctx, task, status ?? "backlog", {
      action: "restore",
    });
    if (note) await addComment(ctx, changed, { body: note });
    return changed;
  },
});
const linkInput = z.strictObject({
  id,
  to: taskRef.describe("Linked task number."),
  kind: z
    .enum(s.linkKind.enumValues)
    .optional()
    .describe("Link kind (default relates)."),
});
async function linkTarget(
  ctx: RunContext,
  { id, to, kind = "relates" }: z.output<typeof linkInput>,
) {
  const first = await getTask(ctx, id);
  const second = await getTask(ctx, to);
  if (first.id === second.id) validation("Link two different tasks.");
  const [fromId, toId] =
    kind === "relates" && first.num > second.num
      ? [second.id, first.id]
      : [first.id, second.id];
  const [existing] = await ctx.db
    .select()
    .from(s.taskLink)
    .where(
      and(
        eq(s.taskLink.fromId, fromId),
        eq(s.taskLink.toId, toId),
        eq(s.taskLink.kind, kind),
      ),
    );
  return { fromId, toId, kind, existing };
}
const link = defineOp({
  name: "task.link",
  summary: "Link tasks.",
  kind: "write",
  positional: ["id", "to"],
  input: linkInput,
  async handler(ctx, input) {
    const { existing, ...values } = await linkTarget(ctx, input);
    return (
      existing ??
      ctx.audit.insert("task_link", { ...values, createdBy: ctx.actor.id })
    );
  },
});
const unlink = defineOp({
  name: "task.unlink",
  summary: "Remove task link.",
  kind: "destructive",
  positional: ["id", "to"],
  input: linkInput.extend({ dryRun }),
  async handler(ctx, { dryRun, ...input }) {
    const { existing } = await linkTarget(ctx, input);
    const link = found(existing, "Task link");
    const plan = new Deletion(ctx, link.id, dryRun);
    plan.remove("task_link", [link]);
    return plan.finish("Removed task link.");
  },
});
const openStatuses = ["draft", "backlog", "todo", "doing", "review"] as const;
const links = defineOp({
  name: "task.links",
  summary: "List open task links.",
  kind: "read",
  input: z.strictObject({ project: projectRef.optional() }),
  async handler(ctx, input) {
    const project = input.project
      ? await getProject(ctx, input.project)
      : undefined;
    const from = alias(s.task, "link_from");
    const to = alias(s.task, "link_to");
    return ctx.db
      .select({
        id: s.taskLink.id,
        from: from.num,
        to: to.num,
        kind: s.taskLink.kind,
      })
      .from(s.taskLink)
      .innerJoin(from, eq(from.id, s.taskLink.fromId))
      .innerJoin(to, eq(to.id, s.taskLink.toId))
      .where(
        and(
          inArray(from.status, [...openStatuses]),
          inArray(to.status, [...openStatuses]),
          project
            ? or(eq(from.projectId, project.id), eq(to.projectId, project.id))
            : undefined,
        ),
      )
      .orderBy(from.num, to.num);
  },
});
const tags = defineOp({
  name: "task.tags",
  summary: "List tags on open tasks.",
  kind: "read",
  input: z.strictObject({}),
  async handler(ctx) {
    return ctx.db
      .select({
        tag: sql<string>`unnest(${s.task.tags})`.as("tag"),
        count: sql<number>`count(*)::int`.as("count"),
      })
      .from(s.task)
      .where(inArray(s.task.status, [...openStatuses]))
      .groupBy(sql`1`)
      .orderBy(sql`2 desc, 1`);
  },
});
const next = defineOp({
  name: "task.next",
  summary: "Find my next unblocked task.",
  kind: "read",
  input: z.strictObject({}),
  async handler(ctx) {
    const [task] = await listTasks(
      ctx,
      { mine: true, statuses: ["doing", "todo"], limit: 1 },
      true,
    );
    return task ?? null;
  },
});
export const taskOps = [
  create,
  get,
  list,
  update,
  setStatus,
  claim,
  taskStand,
  release,
  assignTask,
  decline,
  block,
  unblock,
  answer,
  approve,
  reject,
  extend,
  restore,
  link,
  unlink,
  links,
  tags,
  next,
] as const;
