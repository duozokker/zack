import { t } from "@zack/i18n";
import { and, eq, isNull, like, type SQLWrapper, sql } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { forbidden, found, OpError, validation } from "../errors.ts";
import { configuredPush, sendPush } from "../push.ts";
import { agentBodyRule } from "../rules.ts";
import { fieldLimits, type TextField, textLimit } from "../text-limits.ts";
import type { OpContext, RunContext } from "./define.ts";
import { ownAgentDraftFor, taskIsRecord } from "./records.ts";
import { rejectCredential } from "./request-text.ts";

export const taskRef = z
  .union([
    z.number().int().positive().max(2147483647),
    z.string().regex(/^(?:Z-)?\d{1,10}$/i),
  ])
  .describe("Task number, e.g. Z-12.");
export const ideaRef = z
  .union([
    z.number().int().positive().max(2147483647),
    z.string().regex(/^(?:I-)?\d{1,10}$/i),
  ])
  .describe("Idea number, e.g. I-12.");
export const slug = z
  .string()
  .regex(new RegExp(`^[a-z0-9][a-z0-9-]{0,${fieldLimits.slug - 1}}$`))
  .describe("Lowercase slug with hyphens.");
export const projectRef = slug.describe("Project slug.");
export const actorRef = slug.describe("Actor handle.");
export const recordId = z.uuid().describe("Record UUID.");
export const date = z.iso.date().describe("Calendar date (YYYY-MM-DD).");
export const datetime = z.iso
  .datetime({ offset: true })
  .describe("Timestamp with timezone (ISO 8601).");
export const title = z
  .string()
  .trim()
  .min(1)
  .describe(
    "Short, actionable title. Agents: at most 100 characters and no emoji.",
  );
export const body = z.string().describe(agentBodyRule);
export const limit = z
  .number()
  .int()
  .min(1)
  .max(500)
  .optional()
  .describe("Maximum items to return (default 100).");
export const offset = z
  .number()
  .int()
  .min(0)
  .max(2147483647)
  .optional()
  .describe("Skip this many matching records when paging (default 0).");
export const selectionList = z
  .array(z.string().trim().min(1).max(fieldLimits.answerOption))
  .min(1)
  .max(4);
export function selectedOptions(
  options: string[] | null,
  selections?: string[],
) {
  if (
    !options ||
    !selections?.length ||
    new Set(selections).size !== selections.length ||
    selections.some((choice) => !options.includes(choice))
  )
    validation("Choose one or more distinct listed options.");
  return options.filter((choice) => selections.includes(choice));
}
export const options = z
  .array(z.string().trim().min(1).max(fieldLimits.answerOption))
  .min(2)
  .max(4)
  .refine(
    (value) => new Set(value).size === value.length,
    "Answer options must be distinct.",
  )
  .describe("Two to four distinct choices.");

const textLimitLabels: Record<TextField, string> = {
  title: "Title",
  body: "Body",
  comment: "Comment",
  timelineTitle: "Timeline title",
  timelineBody: "Timeline body",
  status: "Status",
  doc: "Document",
  docTitle: "Document title",
  ideaTitle: "Idea title",
  ideaShort: "Idea summary",
  ideaNotes: "Idea notes",
  declineReason: "Reason",
  fact: "Fact",
};
export function checkText(
  ctx: OpContext,
  field: TextField,
  value: string | null | undefined,
  useAgentLimits = false,
) {
  if (value == null) return;
  const agent = useAgentLimits || ctx.actor.kind === "agent";
  const cap = textLimit(field, agent ? "agent" : "human");
  const length = Array.from(value).length;
  const title = field === "title" || field.endsWith("Title");
  const example = title
    ? 'Example: "Check the export".'
    : 'Example: "The test link is missing. Request it from the owner."';
  if (length > cap)
    validation(
      `${textLimitLabels[field]} is too long: ${length}/${cap} characters (limit ${cap}).`,
      example,
    );
  if (!agent) return;
  // Titles show in lists and notifications.
  if (title) {
    const emoji =
      value.match(/\p{Extended_Pictographic}|\p{Regional_Indicator}|\u20e3/gu)
        ?.length ?? 0;
    if (emoji)
      validation(
        `Remove emoji from the title: ${emoji} emoji symbols (limit 0).`,
        example,
      );
  }
  // Task, comment and timeline text is audited and shown to people. Wiki
  // pages are left out: they document setups such as "token=$ZACK_TOKEN".
  if (!field.startsWith("doc") && !field.startsWith("idea"))
    rejectCredential(value, field);
}

export function workspaceUrl(ctx: Pick<OpContext, "origin">, path: string) {
  return ctx.origin ? new URL(path, ctx.origin).href : path;
}

export const stamp = (ctx: OpContext) => ctx.now.toISOString();
export const daysAfter = (date: Date, days: number) =>
  new Date(date.getTime() + days * 86_400_000);
export function today(ctx: OpContext, previous = false) {
  const format = new Intl.DateTimeFormat("en-CA", {
    timeZone: ctx.tz ?? process.env.ZACK_TZ ?? "Europe/Berlin",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  });
  const localDate = format.format(ctx.now);
  return previous
    ? daysAfter(new Date(localDate), -1).toISOString().slice(0, 10)
    : localDate;
}

export const taskNo = (id: string | number) =>
  Number(String(id).replace(/^Z-/i, ""));
/**
 * Task numbers named in text (`Z-12`, `z-12`, up to a task number's ten
 * digits): the one reading of task references in prose.
 */
export const taskNumsIn = (text: string) =>
  [...text.matchAll(/(?<![\p{L}\p{N}_-])z-(\d{1,10})(?!\d)/giu)]
    .map((match) => Number(match[1]))
    .filter((num) => num <= 2147483647);
export const ideaNo = (id: string | number) =>
  Number(String(id).replace(/^I-/i, ""));
export async function getTask(ctx: OpContext, id: string | number) {
  const num = taskNo(id);
  if (num < 1 || num > 2147483647)
    validation("Use a valid task number, e.g. Z-12.");
  const [row] = await ctx.db.select().from(s.task).where(eq(s.task.num, num));
  return found(row, "Task");
}
export async function getIdea(ctx: OpContext, id: string | number) {
  const num = ideaNo(id);
  if (num < 1 || num > 2147483647)
    validation("Use a valid idea number, e.g. I-12.");
  const [row] = await ctx.db.select().from(s.idea).where(eq(s.idea.num, num));
  return found(row, "Idea");
}
export async function getProject(ctx: OpContext, slug: string) {
  const [row] = await ctx.db
    .select()
    .from(s.project)
    .where(eq(s.project.slug, slug));
  if (row) return row;
  // A wiki page's slug is no project: name the open ones to choose from.
  const open = await ctx.db
    .select({ slug: s.project.slug })
    .from(s.project)
    .where(isNull(s.project.archivedAt))
    .orderBy(s.project.sort, s.project.slug)
    .limit(10);
  throw new OpError(
    "not_found",
    open.length
      ? `Project not found. Open projects: ${open.map((p) => p.slug).join(", ")}.`
      : "Project not found. There are no open projects; leave project out.",
  );
}
export async function getActor(ctx: OpContext, handle: string, active = true) {
  const [row] = await ctx.db
    .select()
    .from(s.actor)
    .where(
      and(
        eq(s.actor.handle, handle),
        active ? isNull(s.actor.disabledAt) : undefined,
      ),
    );
  return found(row, "Actor");
}
export async function getDoc(ctx: OpContext, slug: string) {
  const [row] = await ctx.db.select().from(s.doc).where(eq(s.doc.slug, slug));
  return found(row, "Document");
}
export function human(ctx: OpContext) {
  if (ctx.actor.kind !== "human")
    forbidden("A human must perform this operation.");
}
export function owner(ctx: OpContext) {
  human(ctx);
  if (ctx.actor.role !== "owner")
    forbidden("Only the workspace owner can perform this operation.");
}
export function searchLike(column: SQLWrapper, query: string, prefix = false) {
  const escaped = query.toLowerCase().replace(/[\\%_]/g, "\\$&");
  return like(sql`lower(${column})`, `${prefix ? "" : "%"}${escaped}%`);
}

export type Task = typeof s.task.$inferSelect;
const pushTitles = {
  assigned: "push.assigned",
  draft: "push.draft",
  approval: "push.approval",
  suggestion: "push.suggestion",
  mention: "push.mention",
  declined: "push.declined",
  unblocked: "push.unblocked",
  answered: "push.answered",
  experiment_due: "push.experimentDue",
  idea_revisit: "push.ideaRevisit",
  idea_draft: "push.ideaDraft",
  idea_suggestion: "push.ideaSuggestion",
} as const;

export async function notify(
  ctx: RunContext,
  task: Task,
  kind:
    | Exclude<
        (typeof s.inboxKind.enumValues)[number],
        | "time_submitted"
        | "time_rejected"
        | "memory_digest"
        | "time_reminder"
        | "time_runaway"
        | "time_budget"
        | "notice"
        | "agent_connected"
        | "key_ended"
        | "doc_change"
        | "request"
        | "meeting"
      >
    | "declined"
    | "unblocked"
    | "answered",
  actorId: string | null,
  commentId?: string,
  {
    initiatorId = ctx.actor.id,
    forOwnerId,
  }: {
    initiatorId?: string;
    forOwnerId?: string;
  } = {},
) {
  if (!actorId) return;
  const push = ctx.push ?? configuredPush;
  if (
    push &&
    actorId !== (forOwnerId ?? initiatorId) &&
    kind !== "expiry" &&
    kind !== "answer" &&
    // A record is listed for its person but never pushed: nobody waits.
    !(
      kind === "draft" &&
      ((await taskIsRecord(ctx.db, task)) ||
        (await ownAgentDraftFor(ctx.db, task, actorId)))
    )
  ) {
    ctx.afterCommit.push((db) =>
      sendPush(db, push, actorId, (language) => ({
        title: t(language, pushTitles[kind]),
        body: [
          `Z-${task.num} · ${task.title}`,
          ...(kind === "assigned" && task.stand
            ? [task.stand.next, task.stand.open]
            : []),
        ].join(" · "),
        path: `/inbox?t=${task.num}`,
        tag: `zack-task-${task.num}`,
      })),
    );
  }
  if (kind === "unblocked" || kind === "answered") return;
  return ctx.audit.insert("inbox_item", {
    actorId,
    kind: kind === "declined" ? "assigned" : kind,
    taskId: task.id,
    commentId,
    meta: forOwnerId
      ? { assignmentOwnerId: forOwnerId, assignmentAgentId: ctx.actor.id }
      : undefined,
  });
}
export async function clearTaskInbox(
  ctx: RunContext,
  task: Task,
  kind: (typeof s.inboxKind.enumValues)[number],
  action: string,
  { commentId, actorId }: { commentId?: string; actorId?: string } = {},
) {
  const items = await ctx.db
    .select()
    .from(s.inboxItem)
    .where(
      and(
        eq(s.inboxItem.taskId, task.id),
        eq(s.inboxItem.kind, kind),
        isNull(s.inboxItem.clearedAt),
        commentId ? eq(s.inboxItem.commentId, commentId) : undefined,
        actorId ? eq(s.inboxItem.actorId, actorId) : undefined,
      ),
    );
  for (const item of items)
    await ctx.audit.update("inbox_item", item, {
      clearedAt: stamp(ctx),
      action,
    });
}
export async function reviewers(ctx: RunContext, task: Task) {
  if (task.assigneeId) {
    const [assignee] = await ctx.db
      .select()
      .from(s.actor)
      .where(eq(s.actor.id, task.assigneeId));
    if (assignee?.kind === "human" && !assignee.disabledAt) return assignee.id;
  }
  const [creator] = await ctx.db
    .select()
    .from(s.actor)
    .where(eq(s.actor.id, task.creatorId));
  if (!creator || creator.disabledAt) return ctx.actor.id;
  return creator.ownerId ?? creator.id;
}
export async function addComment(
  ctx: RunContext,
  task: Task,
  values: Pick<typeof s.comment.$inferInsert, "body" | "kind" | "patch">,
  mentions?: { notified: string[]; unresolved: string[] },
) {
  const comment = await ctx.audit.insert("comment", {
    taskId: task.id,
    authorId: ctx.actor.id,
    ...values,
  });
  const handles = new Set(
    Array.from(
      values.body.matchAll(/(?<![\w@.+-])@([a-z0-9][a-z0-9-]*)\b/gi),
      (match) => match[1].toLowerCase(),
    ),
  );
  for (const handle of handles) {
    const [recipient] = await ctx.db
      .select()
      .from(s.actor)
      .where(and(eq(s.actor.handle, handle), isNull(s.actor.disabledAt)));
    if (!recipient) mentions?.unresolved.push(handle);
    else if (recipient.id !== ctx.actor.id) {
      // A mention signals an agent; one that cannot see the task cannot act on it.
      // Loaded lazily: request-access reaches back into this module.
      const { canSeeRequestTask } = await import("./request-access.ts");
      if (
        recipient.kind === "agent" &&
        !(await canSeeRequestTask({ ...ctx, actor: recipient }, task.id))
      )
        validation(
          `@${handle} cannot see Z-${task.num}, so a mention would not reach it. Ask it without the task: request.handoff with form question and target ${handle}.`,
        );
      await notify(ctx, task, "mention", recipient.id, comment.id);
      mentions?.notified.push(handle);
    }
  }
  return comment;
}
