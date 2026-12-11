import {
  type Actor,
  canSeeRequestTask,
  inboxRoleSql,
  invokeOp,
  isAreaOn,
  type Language,
  languageOfActor,
  requestArea,
  requestParticipant,
  resolvedWorkspaceLanguage,
  schema,
  taskIsRecord,
} from "@zack/core";
import { createAction, statusLabel } from "@zack/core/agent";
import {
  isBurstCard,
  requestRole,
  waitingCards,
  waitingCount,
} from "@zack/core/inbox-cards";
import {
  renderRequestCopy,
  renderSshApproval,
  requestOptionLabel,
} from "@zack/core/inbox-copy";
import { formatDate, type PlainKey, t } from "@zack/i18n";
import { and, eq, isNull, sql } from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import {
  actBlock,
  actionRow,
  context,
  docUrl,
  mrkdwnTask,
  taskUrl,
  threadHelpBlock,
} from "./blocks";
import { type Block, escapeSlack, slackClient } from "./client";
import type { SlackConfig } from "./config";
import type { Job, Runtime } from "./conversation";
import { createUserLookup, slackUserFor, unmappedHint } from "./identity";
import { once, postOnce, RetryLater } from "./outbox";

const tz = () => process.env.ZACK_TZ ?? "Europe/Berlin";
const requestDeadline = (language: Language, value: string) =>
  formatDate(language, value, {
    dateStyle: "short",
    timeStyle: "short",
    timeZone: tz(),
  });

/** Who caused a card, for the "… from @handle" variants of its first line. */
const byWhom = (by: { handle: string } | undefined) =>
  by ? { who: "by", by: by.handle } : { who: "none", by: "" };

const queuedCreator = alias(schema.actor, "queued_creator");
const queuedAssignee = alias(schema.actor, "queued_assignee");

/** Queues one DM job per new inbox item or resolved blocker; the job id dedupes. */
export async function scanNotifications(runtime: Runtime) {
  // An agent's own record waits for nobody, so it is never queued.
  const records = runtime.db
    .select({ id: schema.inboxItem.id })
    .from(schema.inboxItem)
    .innerJoin(schema.task, eq(schema.task.id, schema.inboxItem.taskId))
    .innerJoin(queuedCreator, eq(queuedCreator.id, schema.task.creatorId))
    .leftJoin(queuedAssignee, eq(queuedAssignee.id, schema.task.assigneeId))
    .where(
      and(
        isNull(schema.inboxItem.clearedAt),
        sql`${inboxRoleSql(schema.inboxItem, schema.task, queuedCreator, queuedAssignee)} = 'record'`,
      ),
    );
  await runtime.db.execute(sql`
    insert into ${schema.slackJob} (id, payload)
    select case
             when i.action like 'request-rerouted:%' then 'notify:' || i.id || ':' || i.action
             when i.action = 'request-rerouted' then 'notify:reroute:' || i.id
             else 'notify:' || i.id
           end,
           jsonb_build_object('kind', 'notify', 'item', i.id, 'revision', i.action)
    from ${schema.inboxItem} i
    join ${schema.actor} a on a.id = i.actor_id
    where i.cleared_at is null
      and i.created_at > now() - interval '2 hours'
      and a.kind = 'human' and a.disabled_at is null
      and i.id not in (${records})
    on conflict do nothing`);
  await runtime.db.execute(sql`
    insert into ${schema.slackJob} (id, payload)
    select 'notify:event:' || e.id, jsonb_build_object('kind', 'notify', 'event', e.id)
    from ${schema.event} e
    where e.op = 'task.unblock' and e.reverts_id is null
      and e.at > now() - interval '2 hours'
    on conflict do nothing`);
}

type Button = {
  yes: string;
  no?: string;
  op: string;
  input: Record<string, unknown>;
  declineOp?: string;
  declineInput?: Record<string, unknown>;
  label: string;
  style?: "primary" | "danger";
};

async function actorById(runtime: Runtime, id: string | null | undefined) {
  if (!id) return undefined;
  const [row] = await runtime.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.id, id));
  return row;
}

export async function runNotify(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  payload: Record<string, unknown>,
) {
  const { db } = runtime;
  const client = slackClient(config);
  let recipient: Actor | undefined;
  let lines: string[] = [];
  let buttons: Button[] = [];
  let options: string[] = [];
  let multiple: string[] | undefined;
  let itemId: string | undefined;
  let task: typeof schema.task.$inferSelect | undefined;
  let recoveryRunId: string | null = null;
  let requestId: string | undefined;
  let replyCard = false;
  let numberedOptions = false;
  let requestSections: string[] = [];
  let threadHint: PlainKey | undefined;
  let handoffDecisions: ("once" | "deny")[] = [];
  /** How a reply value reads on its button, where that differs from the value. */
  const optionText = new Map<string, string>();
  // A DM to one person, worded in the recipient's language: read once.
  let recipientLanguage: Promise<Language> | undefined;
  const languageOf = (who: Actor) =>
    (recipientLanguage ??= languageOfActor(db, who));

  if (typeof payload.event === "string") {
    const [event] = await db
      .select()
      .from(schema.event)
      .where(eq(schema.event.id, payload.event));
    [task] = event
      ? await db
          .select()
          .from(schema.task)
          .where(eq(schema.task.id, event.entityId))
      : [];
    recipient = await actorById(runtime, task?.assigneeId);
    if (!task || !recipient || recipient.id === event.actorId) return true;
    if (["done", "trash", "draft"].includes(task.status)) return true;
    const by = await actorById(runtime, event.actorId);
    const language = await languageOf(recipient);
    lines = [
      t(language, "serverSlack.unblocked", {
        ...byWhom(by),
        task: mrkdwnTask(config, task),
      }),
    ];
    if (task.status !== "doing")
      buttons = [
        {
          yes: t(language, "serverSlack.start"),
          op: "task.status",
          input: { id: task.num, status: "doing" },
          label: t("de", "serverSlack.startedLabel", { num: task.num }),
          style: "primary",
        },
      ];
  } else {
    const [item] = await db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.id, String(payload.item)));
    if (!item || item.clearedAt) return true;
    if (
      item.requestId &&
      (payload.revision !== undefined ||
        item.action?.startsWith("request-rerouted:")) &&
      payload.revision !== item.action
    )
      return true;
    itemId = item.id;
    replyCard =
      !!item.requestId || item.kind === "approval" || item.kind === "answer";
    numberedOptions = !!item.requestId || item.kind === "answer";
    recipient = await actorById(runtime, item.actorId);
    if (item.requestId && recipient) {
      // The same reader check as inbox.list: a card whose recipient is no
      // longer a participant (a former reviewer) is never sent.
      const [row] = await db
        .select()
        .from(schema.request)
        .where(
          and(
            eq(schema.request.id, item.requestId),
            requestParticipant({ actor: recipient, now: new Date() }),
          ),
        );
      // Only a card that asks its recipient now (the Inbox role, as push).
      if (!row || requestRole(row, recipient.id, new Date()) !== "blocker")
        return true;
      if (
        !(await canSeeRequestTask(
          {
            ...runtime,
            actor: recipient,
            via: "slack",
            now: new Date(),
          },
          row.taskId,
        ))
      )
        return true;
      const area = requestArea(row);
      if (area && !(await isAreaOn(db, area))) throw new RetryLater(30);
      requestId = row.id;
      const [author, target] = await Promise.all([
        actorById(runtime, row.requesterId),
        actorById(runtime, row.targetId),
      ]);
      const language = await languageOf(recipient);
      const shown = renderSshApproval(
        renderRequestCopy(row, language),
        language,
      );
      const q = shown.question;
      recoveryRunId = row.recoveryRunId;
      const deadline = requestDeadline(language, row.deadline);
      lines = [
        `${t(language, "serverSlack.requestHeader", {
          kind: row.handoff ? "handoff" : "question",
          to: target ? "target" : "none",
          author: escapeSlack(author?.handle ?? "agent"),
          target: target ? escapeSlack(target.handle) : "",
        })} · <${config.appUrl}/inbox?r=${row.id}|${t(language, "serverSlack.openInZack")}>`,
      ];
      requestSections = [
        `*${escapeSlack(q.question)}*`,
        ...(row.approval ||
        row.action ||
        row.clarify ||
        row.handoff ||
        row.prompt
          ? []
          : [
              escapeSlack(
                t(language, "slackThread.recommended", {
                  option: requestOptionLabel(
                    recoveryRunId,
                    q.recommended,
                    language,
                  ),
                }),
              ),
            ]),
        [
          q.activity,
          q.blocker,
          ...(!row.approval &&
          !row.action &&
          !row.clarify &&
          !row.handoff &&
          !row.prompt
            ? [q.reason]
            : []),
        ]
          .map(escapeSlack)
          .join("\n"),
        t(language, "serverSlack.noAnswerBy", {
          deadline,
          fallback: escapeSlack(q.fallback),
        }),
      ];
      threadHint = "slackThread.hint";
      if (shown.approval) {
        if (!shown.approval.payload) return true;
        lines = [
          `${t(language, "serverSlack.approvalHeader", {
            author: escapeSlack(author?.handle ?? "agent"),
          })} · <${config.appUrl}/inbox?r=${row.id}|${t(language, "serverSlack.checkAction")}>`,
        ];
        requestSections = [
          escapeSlack(shown.approval.payload.target).slice(0, 3_000),
        ];
        threadHint = "slackThread.approval";
      } else if (row.clarify) {
        requestSections.splice(
          1,
          0,
          ...row.clarify.map((question) =>
            [
              `*${escapeSlack(question.question)}*`,
              ...question.options.map(
                (option, index) => `${index + 1}. ${escapeSlack(option)}`,
              ),
            ].join("\n"),
          ),
        );
        threadHint = "slackThread.clarify";
      } else if (row.action) {
        // The reply the request expects; the button shows it in the recipient's words.
        options = [t("de", "serverSlack.actionDone")];
        optionText.set(options[0], t(language, "serverSlack.actionDone"));
        threadHint = "slackThread.buttons";
      } else if (row.handoff) {
        requestSections.splice(
          2,
          0,
          t(language, "serverSlack.doneWhen", {
            evidence: escapeSlack(row.handoff.evidenceNeeded),
          }),
        );
        if (row.handoff.form === "credential" || row.handoff.slot) {
          threadHint = "slackThread.inbox";
        } else if (target?.kind === "agent") {
          handoffDecisions = ["once", "deny"];
          // Stored as main stored them; the buttons word them for the reader.
          for (const key of [
            "serverSlack.allowOnce",
            "serverSlack.decline",
          ] as const) {
            options.push(t("de", key));
            optionText.set(t("de", key), t(language, key));
          }
          threadHint = "slackThread.buttons";
        } else options = q.options;
      } else {
        if (row.prompt) {
          requestSections.splice(
            2,
            0,
            escapeSlack(row.prompt.cwd),
            t(language, "serverSlack.session", {
              session: escapeSlack(row.prompt.session),
            }),
          );
          if (!row.prompt.interactive) threadHint = "slackThread.terminal";
        }
        if (q.multiple) {
          multiple = q.options;
          threadHint = "slackThread.buttons";
        } else options = q.options;
        if (row.recoveryRunId) threadHint = "slackThread.buttons";
      }
    } else {
      [task] = item.taskId
        ? await db
            .select()
            .from(schema.task)
            .where(eq(schema.task.id, item.taskId))
        : [];
      if (!recipient || !task || ["done", "trash"].includes(task.status))
        return true;
      // Who caused it, and was it the recipient themself (directly or via their Slack session)?
      const [cause] = await db
        .select()
        .from(schema.event)
        .where(
          sql`${schema.event.changes} @> ${JSON.stringify([{ entity: "inbox_item", id: item.id }])}::jsonb`,
        )
        .limit(1);
      const by = await actorById(runtime, cause?.actorId);
      if (
        by &&
        (by.id === recipient.id ||
          (by.ownerId === recipient.id && cause?.via === "slack"))
      )
        return true;
      if (task.sourceId) {
        const [source] = await db
          .select()
          .from(schema.source)
          .where(eq(schema.source.id, task.sourceId));
        // Extracted in the recipient's own Slack turn (by them or their agent):
        // the drafts are already in that thread.
        const author = source?.meta?.slackJobId
          ? await actorById(runtime, source.createdBy)
          : undefined;
        if (
          author &&
          (author.id === recipient.id || author.ownerId === recipient.id)
        )
          return true;
      }
      const language = await languageOf(recipient);
      const from = { ...byWhom(by), task: mrkdwnTask(config, task) };
      const id = task.num;
      switch (item.kind) {
        case "assigned":
          lines = [
            t(
              language,
              cause?.op === "task.decline"
                ? "serverSlack.handedBack"
                : "serverSlack.assigned",
              from,
            ),
          ];
          buttons = [
            {
              yes: t(language, "serverSlack.start"),
              op: "task.status",
              input: { id, status: "doing" },
              no: t(language, "serverSlack.handBack"),
              declineOp: "task.decline",
              declineInput: { id },
              label: `Z-${id}`,
              style: "primary",
            },
          ];
          break;
        case "approval":
          lines = [t(language, "serverSlack.awaitingApproval", from)];
          buttons = [
            {
              yes: t(language, "serverSlack.complete"),
              op: "task.approve",
              input: { id },
              no: t(language, "serverSlack.sendBack"),
              declineOp: "task.reject",
              declineInput: { id },
              label: t("de", "serverSlack.completedLabel", { num: id }),
              style: "primary",
            },
          ];
          break;
        case "draft":
          // An agent's own record waits for nobody: listed in Zack, not sent.
          if (await taskIsRecord(db, task)) return true;
          lines = [t(language, "serverSlack.draftFrom", from)];
          buttons = [
            {
              yes: t(language, "serverSlack.accept"),
              op: "task.approve",
              input: { id },
              no: t(language, "serverSlack.discard"),
              declineOp: "task.reject",
              declineInput: { id },
              label: t("de", "serverSlack.acceptedLabel", { num: id }),
              style: "primary",
            },
          ];
          break;
        case "suggestion": {
          const [comment] = item.commentId
            ? await db
                .select()
                .from(schema.comment)
                .where(eq(schema.comment.id, item.commentId))
            : [];
          if (!comment || comment.resolvedAt) return true;
          const patch = comment.patch ?? {};
          lines = [
            t(language, "serverSlack.suggested", from),
            ...(patch.title
              ? [
                  t(language, "serverSlack.titleChange", {
                    title: escapeSlack(patch.title),
                  }),
                ]
              : []),
            ...(patch.body
              ? [
                  t(language, "serverSlack.textChange", {
                    text: escapeSlack(patch.body.slice(0, 300)),
                  }),
                ]
              : []),
            ...(patch.side
              ? [
                  t(
                    language,
                    patch.side === "sales"
                      ? "projectTaskSide.moveSales"
                      : "projectTaskSide.moveProduct",
                  ),
                ]
              : []),
          ];
          buttons = [
            {
              yes: t(language, "serverSlack.apply"),
              op: "suggestion.apply",
              input: { id: comment.id },
              no: t(language, "serverSlack.discard"),
              declineOp: "suggestion.dismiss",
              declineInput: { id: comment.id },
              label: t("de", "serverSlack.suggestionLabel", { num: id }),
              style: "primary",
            },
          ];
          break;
        }
        case "answer":
          if (task.answer || !task.options?.length) return true;
          lines = [t(language, "serverSlack.questionForYou", from)];
          if (task.multiple) multiple = task.options;
          else options = task.options.slice(0, 4);
          break;
        case "expiry":
          lines = [t(language, "serverSlack.expiring", { task: from.task })];
          buttons = [
            {
              yes: t(language, "serverSlack.extend"),
              op: "task.extend",
              input: { id },
              no: t(language, "serverSlack.throwAway"),
              declineOp: "task.status",
              declineInput: { id, status: "trash" },
              label: t("de", "serverSlack.extendedLabel", { num: id }),
            },
          ];
          break;
        case "mention": {
          const [comment] = item.commentId
            ? await db
                .select()
                .from(schema.comment)
                .where(eq(schema.comment.id, item.commentId))
            : [];
          lines = [
            t(language, "serverSlack.mentioned", from),
            ...(comment
              ? [`> ${escapeSlack(comment.body.slice(0, 300))}`]
              : []),
          ];
          buttons = [
            {
              yes: t(language, "serverSlack.read"),
              op: "inbox.clear",
              input: { id: item.id, action: "slack" },
              label: t("de", "serverSlack.read"),
            },
          ];
          break;
        }
      }
    }
  }
  const slackUser = await slackUserFor(db, client, config, recipient);
  if (!slackUser) return true;
  const language = await languageOf(recipient);
  // Post and recover in the DM channel itself; history does not take a user id.
  const channel = await client.openDm(slackUser);

  const key = job.id;
  // Buttons are created once per job, so a retried job reuses them.
  let state = job.state as {
    actions?: string[];
    group?: string;
    replyCard?: boolean;
    numberedOptions?: boolean;
  } | null;
  if (!state?.actions) {
    const actions: string[] = [];
    const meta = itemId && !requestId ? { inboxItem: itemId } : null;
    for (const button of buttons)
      actions.push(
        (
          await createAction(db, {
            kind: "inbox",
            actorId: recipient.id,
            op: button.op,
            input: button.input,
            declineOp: button.declineOp,
            declineInput: button.declineInput,
            label: button.label,
            meta,
          })
        ).id,
      );
    const group = crypto.randomUUID();
    if (multiple) {
      const action = await createAction(db, {
        kind: "inbox",
        actorId: recipient.id,
        op: requestId ? "request.answer" : "task.answer",
        input: { id: requestId ?? task?.num },
        label: t("de", "serverSlack.choiceSent"),
        meta: { ...meta, group, options: multiple },
      });
      actions.push(action.id);
    }
    for (const [index, option] of options.entries())
      actions.push(
        (
          await createAction(db, {
            kind: "inbox",
            actorId: recipient.id,
            op: handoffDecisions.length
              ? "request.decide"
              : requestId
                ? "request.answer"
                : "task.answer",
            input: handoffDecisions.length
              ? { id: requestId, decision: handoffDecisions[index] }
              : requestId
                ? { id: requestId, reply: option }
                : { id: task?.num, answer: option },
            label: handoffDecisions.length
              ? option
              : t("de", "serverSlack.answerLabel", { option }),
            meta: { ...meta, group },
          })
        ).id,
      );
    state = { actions, group, replyCard, numberedOptions };
    await db
      .update(schema.slackJob)
      .set({ state })
      .where(eq(schema.slackJob.id, job.id));
  }
  const ids = state.actions ?? [];
  const optionLabel = (value: string, index: number) => {
    const label =
      optionText.get(value) ??
      requestOptionLabel(recoveryRunId, value, language);
    return (state?.numberedOptions ? `${index + 1}. ${label}` : label).slice(
      0,
      75,
    );
  };
  const blocks: Block[] = [];
  if (buttons.length) {
    const button = buttons[0];
    blocks.push(
      ...actionRow(
        ids[0],
        lines.join("\n"),
        language,
        button.yes,
        button.no,
        button.style,
      ),
    );
  } else {
    blocks.push({
      type: "section",
      text: { type: "mrkdwn", text: lines.join("\n") },
    });
    for (const section of requestSections)
      blocks.push({
        type: "section",
        expand: true,
        text: { type: "mrkdwn", text: section },
      });
    if (threadHint)
      blocks.push({
        ...context(t(language, threadHint)),
        block_id: threadHelpBlock(language),
      });
    if (multiple)
      blocks.push({
        type: "actions",
        block_id: actBlock(`${state.group}`, language),
        elements: [
          {
            type: "checkboxes",
            action_id: "zack:choices",
            options: multiple.map((value, index) => ({
              text: { type: "plain_text", text: optionLabel(value, index) },
              value,
            })),
          },
          {
            type: "button",
            action_id: "zack:submit-choices",
            text: {
              type: "plain_text",
              text: t(language, "serverSlack.sendChoice"),
            },
            value: ids[0],
          },
        ],
      });
    if (options.length)
      blocks.push({
        type: "actions",
        block_id: actBlock(`${state.group}`, language),
        elements: options.map((option, index) => ({
          type: "button",
          text: { type: "plain_text", text: optionLabel(option, index) },
          action_id: index ? `zack:yes:${index}` : "zack:yes",
          value: ids[index],
        })),
      });
  }
  if (task?.body)
    blocks.splice(1, 0, context(escapeSlack(task.body.slice(0, 200))));
  await postOnce(db, client, key, {
    channel,
    text: [lines[0], ...requestSections.slice(0, 2)]
      .join("\n")
      .replace(/\*/g, ""),
    blocks,
  });
  return true;
}

function localParts(now: Date) {
  const parts = Object.fromEntries(
    new Intl.DateTimeFormat("en-CA", {
      timeZone: tz(),
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      hourCycle: "h23",
      weekday: "short",
    })
      .formatToParts(now)
      .map((part) => [part.type, part.value]),
  );
  return {
    date: `${parts.year}-${parts.month}-${parts.day}`,
    hour: Number(parts.hour),
    weekend: parts.weekday === "Sat" || parts.weekday === "Sun",
  };
}

/** Morning digest: queued once per person and day, weekdays from 8 to 11. */
export async function scanDigests(runtime: Runtime, now = new Date()) {
  const local = localParts(now);
  if (local.weekend || local.hour < 8 || local.hour > 11) return;
  await runtime.db.execute(sql`
    insert into ${schema.slackJob} (id, payload)
    select 'digest:' || m.actor_id || ':' || ${local.date},
           jsonb_build_object('kind', 'digest', 'actor', m.actor_id, 'date', ${local.date}::text)
    from ${schema.slackMember} m
    where m.digest
    on conflict do nothing`);
}

type TaskCard = {
  num: number;
  title: string;
  status: string;
  priority: string;
  blocker?: string | null;
};
type InboxCard = {
  kind: string;
  task: number | null;
  title: string | null;
  requestId: string | null;
  from?: string | null;
  card: string;
  role: "blocker" | "record";
};
const inboxLabel: Record<string, PlainKey> = {
  request: "serverSlack.kindQuestion",
  time_submitted: "serverSlack.kindTimesheet",
  experiment_due: "serverSlack.kindExperiment",
  idea_revisit: "serverSlack.kindIdea",
  idea_draft: "serverSlack.kindIdea",
  idea_suggestion: "serverSlack.kindSuggestion",
  assigned: "serverSlack.kindAssigned",
  draft: "serverSlack.draft",
  expiry: "serverSlack.kindExpiry",
  answer: "serverSlack.kindQuestion",
  approval: "serverSlack.kindApproval",
  suggestion: "serverSlack.kindSuggestion",
  mention: "serverSlack.kindMention",
  memory_digest: "serverSlack.kindWiki",
};

export async function today(runtime: Runtime, actor: Actor) {
  const ctx = {
    ...runtime,
    actor,
    via: "slack" as const,
    now: new Date(),
    readonly: true,
  };
  const [tasks, inbox] = await Promise.all([
    invokeOp(ctx, "task.list", {
      mine: true,
      statuses: ["doing", "todo"],
      limit: 15,
    }) as Promise<TaskCard[]>,
    // The same listing as the web Inbox, so the digest counts its pile.
    invokeOp(ctx, "inbox.list", {
      includeAllKinds: true,
    }) as Promise<InboxCard[]>,
  ]);
  return { tasks, inbox };
}

/** The person's day for their DM and App Home, in their language. */
export function todayBlocks(
  config: SlackConfig,
  { tasks, inbox }: Awaited<ReturnType<typeof today>>,
  language: Language,
) {
  const blocks: Block[] = [];
  const taskLines = tasks.map((task) =>
    [
      `• ${mrkdwnTask(config, task)}`,
      ...(task.status === "doing" ? [t(language, "serverSlack.doing")] : []),
      ...(task.priority === "high" ? [t(language, "serverSlack.high")] : []),
      ...(task.blocker ? [t(language, "serverSlack.blocked")] : []),
    ].join(" · "),
  );
  blocks.push({
    type: "section",
    text: {
      type: "mrkdwn",
      text: tasks.length
        ? `${t(language, "serverSlack.todayHeading", { count: tasks.length })}\n${taskLines.join("\n")}`
        : t(language, "serverSlack.todayEmpty"),
    },
  });
  // The cards in the person's pile (inbox-cards.ts), one line each.
  const waiting = waitingCards(inbox);
  blocks.push({
    type: "section",
    text: {
      type: "mrkdwn",
      text: waiting.length
        ? `${t(language, "serverSlack.waitingHeading", { count: waitingCount(inbox) })}\n${waiting
            .slice(0, 8)
            .map(({ rows }) => {
              const [item] = rows;
              // A burst of drafts is one line for the whole batch.
              if (isBurstCard(item.card))
                return t(language, "serverSlack.burst", {
                  count: rows.length,
                  from: String(item.from),
                  url: `${config.appUrl}/inbox`,
                });
              const label = Object.hasOwn(inboxLabel, item.kind)
                ? t(language, inboxLabel[item.kind])
                : item.kind;
              const title = escapeSlack(item.title ?? label);
              if (item.task != null)
                return `• ${label}: ${mrkdwnTask(config, { num: item.task, title: item.title ?? "" })}`;
              if (item.requestId)
                return `• ${label}: <${config.appUrl}/inbox?r=${item.requestId}|${title}>`;
              return `• ${label}: <${config.appUrl}/inbox|${title}>`;
            })
            .join("\n")}`
        : t(language, "serverSlack.inboxEmpty"),
    },
  });
  return blocks;
}

export async function runDigest(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  payload: Record<string, unknown>,
) {
  const actor = await actorById(runtime, String(payload.actor));
  if (actor?.kind !== "human" || actor.disabledAt) return true;
  const client = slackClient(config);
  const slackUser = await slackUserFor(runtime.db, client, config, actor);
  if (!slackUser) return true;
  const channel = await client.openDm(slackUser);
  const data = await today(runtime, actor);
  const language = await languageOfActor(runtime.db, actor);
  await postOnce(runtime.db, client, job.id, {
    channel,
    text: t(language, "serverSlack.digestText", {
      tasks: data.tasks.length,
      waiting: waitingCount(data.inbox),
    }),
    blocks: [
      ...todayBlocks(config, data, language),
      {
        type: "actions",
        elements: [
          {
            type: "button",
            text: {
              type: "plain_text",
              text: t(language, "serverSlack.openZack"),
            },
            url: config.appUrl,
            action_id: "zack:open",
          },
        ],
      },
    ],
  });
  return true;
}

export async function publishHome(
  runtime: Runtime,
  config: SlackConfig,
  team: string,
  user: string,
) {
  const client = slackClient(config);
  const lookup = createUserLookup(runtime.db, client, config, team);
  const { actor } = await lookup(user);
  if (!actor) {
    const language = await resolvedWorkspaceLanguage(runtime.db);
    await client.publishHome(user, [
      {
        type: "section",
        text: { type: "mrkdwn", text: unmappedHint(language) },
      },
    ]);
    return true;
  }
  const [member] = await runtime.db
    .select()
    .from(schema.slackMember)
    .where(eq(schema.slackMember.actorId, actor.id));
  const data = await today(runtime, actor);
  const language = await languageOfActor(runtime.db, actor);
  await client.publishHome(user, [
    ...todayBlocks(config, data, language),
    {
      type: "actions",
      elements: [
        {
          type: "button",
          text: {
            type: "plain_text",
            text: t(language, "serverSlack.openZack"),
          },
          url: config.appUrl,
          action_id: "zack:open",
        },
        {
          type: "button",
          text: {
            type: "plain_text",
            text: t(
              language,
              member?.digest
                ? "serverSlack.digestTurnOff"
                : "serverSlack.digestTurnOn",
            ),
          },
          action_id: "zack:digest",
          value: "toggle",
        },
        {
          type: "button",
          text: {
            type: "plain_text",
            text: t(language, "serverSlack.refresh"),
          },
          action_id: "zack:home",
          value: "refresh",
        },
      ],
    },
    context(t(language, "serverSlack.homeHint")),
  ]);
  return true;
}

/** Compact cards for shared Zack links, only for people mapped to Zack. */
export async function runUnfurl(
  runtime: Runtime,
  config: SlackConfig,
  payload: Record<string, unknown>,
) {
  const client = slackClient(config);
  const lookup = createUserLookup(
    runtime.db,
    client,
    config,
    String(payload.team),
  );
  const { actor } = await lookup(String(payload.user));
  if (!actor) return true;
  const ctx = {
    ...runtime,
    actor,
    via: "slack" as const,
    now: new Date(),
    readonly: true,
  };
  // Unfurls show in the channel for everyone: the workspace language.
  const language = await resolvedWorkspaceLanguage(runtime.db);
  const host = new URL(config.appUrl).host;
  const unfurls: Record<string, { blocks: Block[] }> = {};
  for (const link of (payload.links as string[]).slice(0, 5)) {
    const url = URL.parse(link);
    if (!url || url.host !== host) continue;
    const num = Number(url.searchParams.get("t"));
    const wiki = /^\/wiki\/([^/]+)$/.exec(url.pathname)?.[1];
    try {
      if (Number.isInteger(num) && num > 0) {
        const task = (await invokeOp(ctx, "task.get", { id: num })) as {
          num: number;
          title: string;
          status: string;
          assignee: string | null;
          project: string | null;
          priority: string;
          weight: string;
          blocker: string | null;
          body: string | null;
        };
        const facts = [
          statusLabel(task.status, language),
          task.assignee
            ? `@${task.assignee}`
            : t(language, "serverSlack.unassigned"),
          task.project,
          task.priority === "high" ? t(language, "serverSlack.high") : null,
          task.weight === "big" ? t(language, "serverSlack.big") : null,
        ].filter(Boolean);
        unfurls[link] = {
          blocks: [
            {
              type: "section",
              text: {
                type: "mrkdwn",
                text: `*<${taskUrl(config, task.num)}|Z-${task.num}> ${escapeSlack(task.title)}*\n${facts.join(" · ")}${task.blocker ? `\n${t(language, "serverSlack.blockedBy", { blocker: escapeSlack(task.blocker) })}` : ""}`,
              },
            },
          ],
        };
      } else if (wiki) {
        const doc = (await invokeOp(ctx, "doc.get", {
          slug: decodeURIComponent(wiki),
        })) as { slug: string; title: string; bodyMd: string };
        const preview = doc.bodyMd
          .replace(/```[\s\S]*?```/g, "")
          .replace(/[#>*_`[\]]/g, "")
          .replace(/\s+/g, " ")
          .trim()
          .slice(0, 200);
        unfurls[link] = {
          blocks: [
            {
              type: "section",
              text: {
                type: "mrkdwn",
                text: `*<${docUrl(config, doc.slug)}|${escapeSlack(doc.title)}>*\n${escapeSlack(preview)}`,
              },
            },
          ],
        };
      }
    } catch {
      // Unknown task or page: leave the link as it is.
    }
  }
  if (!Object.keys(unfurls).length) return true;
  await once(
    runtime.db,
    `unfurl:${payload.channel}:${payload.ts}`,
    String(payload.channel),
    () => client.unfurl(String(payload.channel), String(payload.ts), unfurls),
  );
  return true;
}
