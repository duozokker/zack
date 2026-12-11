import { createHash } from "node:crypto";
import {
  disabledAreaMessage,
  invokeOpWithEvents,
  type Language,
  normalizeOpError,
  OpError,
  schema,
} from "@zack/core";
import { actionFailure, actionLabel, decideAction } from "@zack/core/agent";
import { type PlainKey, t } from "@zack/i18n";
import { and, eq, inArray, isNull, sql } from "drizzle-orm";
import { cardLanguage, context, isThreadHelp, mrkdwnTask } from "./blocks";
import { type Block, escapeSlack, slackClient } from "./client";
import type { SlackConfig } from "./config";
import type {
  ExtractedPayload,
  Job,
  Runtime,
  TurnPayload,
} from "./conversation";
import { recordSlackProblem } from "./health";
import { createUserLookup, slackLanguage, unmappedHint } from "./identity";
import { publishHome } from "./notify";
import { once } from "./outbox";
import { slackTask } from "./task";
import { slackDeps } from "./worker";

export type ActionPayload = {
  kind: "action";
  team: string;
  user: string;
  actionId: string;
  selections?: string[];
  value: string;
  channel?: string;
  messageTs?: string;
  /** Set when the click came from the "Ganz ansehen" modal. */
  threadTs?: string;
  ephemeral?: boolean;
  responseUrl?: string;
  blocks?: Block[];
  view?: boolean;
};

export async function respond(
  url: string | undefined,
  body: Record<string, unknown>,
) {
  if (!url) return;
  const target = new URL(url);
  // Slack response URLs live on hooks.slack.com; the replay serves them locally.
  if (target.hostname !== "hooks.slack.com" && target.hostname !== "127.0.0.1")
    return;
  await fetch(target, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(5_000),
  });
}

/** Who decided an action, as a Slack mention when the person is mapped. */
async function decider(
  db: Runtime["db"],
  actorId: string | null,
  fallback: string,
) {
  if (!actorId) return `<@${fallback}>`;
  const [member] = await db
    .select({ slackUserId: schema.slackMember.slackUserId })
    .from(schema.slackMember)
    .where(eq(schema.slackMember.actorId, actorId));
  if (member) return `<@${member.slackUserId}>`;
  const [person] = await db
    .select({ handle: schema.actor.handle })
    .from(schema.actor)
    .where(eq(schema.actor.id, actorId));
  return person ? `@${escapeSlack(person.handle)}` : `<@${fallback}>`;
}

type ActionRow = typeof schema.agentAction.$inferSelect;
/** The most a Slack text field takes (Block Kit's plain_text_input). */
const SLACK_INPUT_MAX = 3000;
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** An action's label as its card shows it (`txt:<id>`), "✓ " of an undo aside. */
function shownLabel(blocks: Block[], id: string) {
  const line = (
    blocks.find((block) => block.block_id === `txt:${id}`)?.elements as
      | { elements?: { text?: string; style?: unknown }[] }[]
      | undefined
  )?.[0]?.elements;
  const text = line
    ?.filter((part) => !part.style)
    .map((part) => part.text ?? "")
    .join("");
  return text?.replace(/^✓ /, "") || undefined;
}

/**
 * The recorded outcome of a decided action on `card`: what happened, and who
 * decided, in the card's language. An undo's label is the one its card shows.
 */
async function outcomeLine(
  db: Runtime["db"],
  action: ActionRow,
  fallback: string,
  card: Block[],
) {
  const language = cardLanguage(card);
  const who = await decider(db, action.decidedBy, fallback);
  // "Erledigt" is Zack's own choice only on a request for an action.
  const [request] =
    action.op === "request.answer" &&
    action.input.reply === t("de", "serverSlack.actionDone")
      ? await db
          .select({ action: schema.request.action })
          .from(schema.request)
          .where(eq(schema.request.id, String(action.input.id)))
      : [];
  const label = escapeSlack(
    action.kind === "undo"
      ? (shownLabel(card, action.id) ?? action.label)
      : actionLabel(action, language, !!request?.action),
  );
  return action.status === "done"
    ? `✓ ${label} · ${who}`
    : action.status === "declined"
      ? t(language, "serverSlack.outcomeDeclined", { label, who })
      : `⚠ ${escapeSlack(actionFailure(action, language))}`;
}

/**
 * Renders a card from the stored outcomes of all actions on it: every row
 * whose action is decided shows that outcome, the others keep their buttons.
 * A stale copy of the message never brings back buttons of a decided action.
 */
export async function renderCard(
  db: Runtime["db"],
  blocks: Block[],
  fallback: string,
) {
  const rows: Block[] = [];
  for (const block of blocks) {
    const id = String(block.block_id ?? "");
    if (block.type !== "actions" || !id.startsWith("act:")) {
      rows.push(block);
      continue;
    }
    const ids = [
      ...new Set(
        ((block.elements as { value?: unknown }[] | undefined) ?? [])
          .map((element) => element.value)
          .filter(
            (value): value is string =>
              typeof value === "string" && uuid.test(value),
          ),
      ),
    ];
    const actions = ids.length
      ? await db
          .select()
          .from(schema.agentAction)
          .where(inArray(schema.agentAction.id, ids))
      : [];
    const decided = actions.find(
      (action) => !["pending", "running"].includes(action.status),
    );
    // The outcome keeps the row's block id, and with it the card's language.
    rows.push(
      decided
        ? {
            ...context(await outcomeLine(db, decided, fallback, blocks)),
            block_id: id,
          }
        : block,
    );
  }
  return rows;
}

export function slackActionKind(id: string) {
  return id.replace(/^(zack:yes):\d+$/, "$1");
}

export function withCardLock<T>(
  db: Runtime["db"],
  channel: string | undefined,
  ts: string | undefined,
  render: (tx: Runtime["db"]) => Promise<T>,
) {
  return db.transaction(async (tx) => {
    await tx.execute(
      sql`select pg_advisory_xact_lock(60217003, hashtext(${`${channel}:${ts ?? ""}`}))`,
    );
    return render(tx);
  });
}

export async function handleAction(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  raw: Record<string, unknown>,
) {
  const payload = raw as ActionPayload;
  const { db } = runtime;
  const client = slackClient(config);
  const lookup = createUserLookup(db, client, config, payload.team);
  const { actor } = await lookup(payload.user);
  // The person who clicked: the card and its replies are theirs to read.
  const language = await slackLanguage(db, actor);
  const say = (key: PlainKey) => tell(t(language, key));
  const tell = (text: string) =>
    payload.channel
      ? once(db, `tell:${job.id}`, payload.channel, () =>
          client.ephemeral({
            channel: payload.channel as string,
            user: payload.user,
            text,
          }),
        )
      : undefined;
  if (!actor) {
    await recordSlackProblem(db, job, "unmapped_user");
    await tell(unmappedHint(language));
    return true;
  }
  /** Renders the card again; its text is the action's outcome, once decided. */
  const refreshCard = async (action: ActionRow, pending: string) => {
    // From the modal there are no message blocks: read the card message. A
    // failed read throws, so the job retries instead of skipping the card.
    let current = payload.blocks;
    if (!current && payload.channel && payload.messageTs) {
      const messages = await (payload.threadTs
        ? client.thread(payload.channel, payload.threadTs)
        : client.history(
            payload.channel,
            String(Number(payload.messageTs) - 1),
          ));
      current = messages.find((item) => item.ts === payload.messageTs)?.blocks;
    }
    if (!current) return;
    const card = current;
    // One render-and-update per message at a time: overlapping clicks on the
    // same card each render after the other's update, from fresh outcomes.
    await withCardLock(
      db,
      payload.channel,
      payload.messageTs ?? payload.responseUrl,
      async (tx) => {
        // A thread answer can settle this notification while a click is in
        // flight with an older copy of the message.
        if (
          payload.channel &&
          payload.messageTs &&
          !payload.ephemeral &&
          (await tx.query.slackPost.findFirst({
            where: and(
              eq(schema.slackPost.channel, payload.channel),
              eq(schema.slackPost.ts, payload.messageTs),
              sql`${schema.slackPost.key} like 'notify:%'`,
            ),
          }))
        ) {
          const latest = await client.rootMessage(
            payload.channel,
            payload.messageTs,
          );
          if (
            latest?.blocks?.some((block) =>
              String(block.block_id).startsWith("zack:thread-outcome"),
            )
          )
            return;
        }
        const rendered = await renderCard(tx, card, payload.user);
        const blocks = rendered.some((block) => block.type === "actions")
          ? rendered
          : rendered.filter((block) => !isThreadHelp(block));
        if (payload.ephemeral)
          await respond(payload.responseUrl, {
            replace_original: true,
            blocks,
          });
        else if (payload.channel && payload.messageTs)
          await client.update({
            channel: payload.channel,
            ts: payload.messageTs,
            text: ["done", "declined", "failed"].includes(action.status)
              ? await outcomeLine(tx, action, payload.user, card)
              : pending,
            blocks,
          });
      },
    );
  };

  /** Replaces one block of the clicked message with a line. */
  const replaceBlock = async (blockId: string, line: string, text = line) => {
    if (!payload.channel || !payload.messageTs || !payload.blocks) return;
    await client.update({
      channel: payload.channel,
      ts: payload.messageTs,
      text,
      blocks: payload.blocks.map((block) =>
        block.block_id === blockId ? context(line) : block,
      ),
    });
  };

  const actionId = slackActionKind(payload.actionId);
  switch (actionId) {
    case "zack:submit-choices":
    case "zack:yes":
    case "zack:no": {
      if (actionId === "zack:submit-choices" && !payload.selections?.length) {
        await say("serverSlack.chooseOne");
        return true;
      }
      const approve = actionId !== "zack:no";
      const outcome = await decideAction(
        runtime,
        payload.value,
        actor,
        approve,
        "slack",
        actionId === "zack:submit-choices" ? payload.selections : undefined,
      );
      if (outcome.status === "missing") return true;
      if (outcome.status === "forbidden") {
        await tell(
          outcome.area
            ? disabledAreaMessage(outcome.area, language)
            : outcome.message,
        );
        return true;
      }
      const action = outcome.action;
      // "already": a retried job or a second click after the decision
      // committed. Finish what the first run may not have: the inbox item and
      // the card, which shows the recorded outcome instead of live buttons.
      const status =
        outcome.status === "already" ? action.status : outcome.status;
      if (status === "done" && action.meta?.inboxItem)
        await invokeOpWithEvents(
          { ...runtime, actor, via: "slack", now: new Date() },
          "inbox.clear",
          { id: String(action.meta.inboxItem), action: "slack" },
        ).catch((error: unknown) => {
          // Gone or already cleared is fine; anything transient retries the
          // job, which lands on "already" and clears again.
          if (error instanceof OpError && error.code !== "internal") return;
          throw error;
        });
      await refreshCard(action, escapeSlack(outcome.message));
      if (payload.view)
        await publishHome(runtime, config, payload.team, payload.user);
      return true;
    }
    case "zack:retry": {
      // The button names the failed attempt it belongs to.
      const [jobId, attemptText = "0"] = payload.value.split("#");
      const attempt = Number(attemptText);
      const [failed] = await db
        .select()
        .from(schema.slackJob)
        .where(eq(schema.slackJob.id, jobId));
      // A failed turn keeps a copy of its payload; a queued one is left alone.
      const base = failed?.state?.payload as TurnPayload | undefined;
      if (!failed || base?.kind !== "turn") return true;
      // A turn resumes only for the person who asked.
      if (base.user !== payload.user) {
        await say("serverSlack.restartOwnOnly");
        return true;
      }
      // Requeued once, and only from the attempt that failed last: an old
      // button never requeues a newer failure.
      const current = (base.retry ?? 0) === attempt;
      if (current && !failed.payload)
        await db
          .update(schema.slackJob)
          .set({
            payload: { ...base, retry: attempt + 1 },
            state: {
              slackReceipt: failed.state?.slackReceipt,
              slackProblem: failed.state?.slackProblem,
              slackReplyAt: failed.state?.slackReplyAt,
            },
            attempts: 0,
            availableAt: sql`now()`,
          })
          .where(
            and(
              eq(schema.slackJob.id, failed.id),
              sql`${schema.slackJob.payload} is null`,
              sql`coalesce((${schema.slackJob.state}->'payload'->>'retry')::int, 0) = ${attempt}`,
            ),
          );
      await replaceBlock(
        `retry:${jobId}:${attempt}`,
        current
          ? t(language, "serverSlack.retried", { user: `<@${payload.user}>` })
          : t(language, "serverSlack.retryStale"),
        current ? t(language, "serverSlack.retryRunning") : undefined,
      );
      return true;
    }
    case "zack:source": {
      // Late extraction results that failed or never arrived, per source and round.
      const [sourceId, roundText = "0"] = payload.value.split("#");
      const round = Number(roundText);
      const [job] = await db
        .select()
        .from(schema.slackJob)
        .where(eq(schema.slackJob.id, `${payload.team}:extracted:${sourceId}`));
      const base = (job?.payload ?? job?.state?.payload) as
        | ExtractedPayload
        | undefined;
      if (!job || base?.kind !== "extracted") return true;
      if (base.requesterId !== actor.id) {
        await say("serverSlack.restartOwnOnly");
        return true;
      }
      const current = (base.round ?? 0) === round && !job.payload;
      if (current) {
        const [source] = await db
          .select()
          .from(schema.source)
          .where(eq(schema.source.id, sourceId));
        if (source?.status === "failed") {
          // The extraction runs again as the person's own agent, which made it.
          const [owner] = await db
            .select()
            .from(schema.actor)
            .where(
              and(
                eq(schema.actor.id, source.createdBy),
                eq(schema.actor.ownerId, actor.id),
              ),
            );
          if (!owner) {
            await say("serverSlack.onlyInZack");
            return true;
          }
          await invokeOpWithEvents(
            {
              ...runtime,
              extractor: slackDeps(config, runtime.db).extractor,
              actor: owner,
              via: "slack",
              now: new Date(),
            },
            "source.retry",
            { id: sourceId },
          );
        }
        await db
          .update(schema.slackJob)
          .set({
            payload: { ...base, round: round + 1, notice: undefined },
            state: {},
            attempts: 0,
            availableAt: sql`now()`,
          })
          .where(
            and(
              eq(schema.slackJob.id, job.id),
              sql`${schema.slackJob.payload} is null`,
            ),
          );
      }
      await replaceBlock(
        `source:${sourceId}:${round}`,
        current
          ? t(language, "serverSlack.retried", { user: `<@${payload.user}>` })
          : t(language, "serverSlack.retryStale"),
        current ? t(language, "serverSlack.retryRunning") : undefined,
      );
      return true;
    }
    case "zack:digest": {
      const [member] = await db
        .select()
        .from(schema.slackMember)
        .where(eq(schema.slackMember.actorId, actor.id));
      await db
        .update(schema.slackMember)
        .set({ digest: !member?.digest, updatedAt: new Date().toISOString() })
        .where(eq(schema.slackMember.actorId, actor.id));
      await publishHome(runtime, config, payload.team, payload.user);
      return true;
    }
    case "zack:home":
      await publishHome(runtime, config, payload.team, payload.user);
      return true;
  }
  return true;
}

export type SubmitPayload = {
  kind: "submit";
  team: string;
  user: string;
  channel?: string;
  messageTs?: string;
  title: string;
  body?: string;
  assignee?: string;
  project?: string;
  /** Title or text kept unchanged from someone else's message. */
  imported?: boolean;
};

/** What a prefilled modal field held, to tell on submit whether it was kept. */
export const fingerprint = (text: string) =>
  createHash("sha256")
    .update(text.replace(/\s+/g, " ").trim())
    .digest("hex")
    .slice(0, 16);

/** The task modal from the message shortcut: a direct human action. */
export async function handleSubmit(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  raw: Record<string, unknown>,
) {
  const payload = raw as SubmitPayload;
  const { db } = runtime;
  const client = slackClient(config);
  const lookup = createUserLookup(db, client, config, payload.team);
  const { actor } = await lookup(payload.user);
  const language = await slackLanguage(db, actor);
  const tell = (text: string) =>
    once(db, `tell:${job.id}`, payload.channel ?? payload.user, () =>
      payload.channel
        ? client.ephemeral({
            channel: payload.channel,
            user: payload.user,
            text,
          })
        : client.post({ channel: payload.user, text }).then(() => undefined),
    );
  if (!actor) {
    await recordSlackProblem(db, job, "unmapped_user");
    await tell(unmappedHint(language));
    return true;
  }
  let num = job.taskNum;
  if (!num) {
    let link = "";
    if (payload.channel && payload.messageTs)
      link = await client
        .call<{ permalink: string }>("chat.getPermalink", {
          channel: payload.channel,
          message_ts: payload.messageTs,
        })
        .then((result) => result.permalink)
        .catch(() => "");
    try {
      const created = await slackTask(
        runtime,
        job,
        actor,
        {
          title: payload.title,
          body: payload.body || undefined,
          assignee: payload.assignee || undefined,
          project: payload.project || undefined,
        },
        link || undefined,
        payload.imported,
      );
      if (!created) {
        await tell(unmappedHint(language));
        return true;
      }
      num = created.num;
    } catch (error) {
      await tell(
        t(language, "serverSlack.notCreated", {
          message: normalizeOpError(error).message,
        }),
      );
      return true;
    }
  }
  const [task] = await db
    .select({ num: schema.task.num, title: schema.task.title })
    .from(schema.task)
    .where(eq(schema.task.num, num));
  await tell(
    t(language, "serverSlack.taskCreated", { task: mrkdwnTask(config, task) }),
  );
  return true;
}

/** Opens the "Aufgabe daraus machen" modal. Runs inside the 3-second request. */
export async function openTaskModal(
  runtime: Runtime,
  config: SlackConfig,
  input: {
    triggerId: string;
    channel?: string;
    ts?: string;
    text: string;
    /** The person's own message: its text is their own words. */
    own?: boolean;
    /** The language of the person who opens the modal. */
    language: Language;
  },
) {
  const { language } = input;
  const { db } = runtime;
  const [people, projects] = await Promise.all([
    db
      .select({ handle: schema.actor.handle, name: schema.actor.name })
      .from(schema.actor)
      .where(
        and(eq(schema.actor.kind, "human"), isNull(schema.actor.disabledAt)),
      )
      .orderBy(schema.actor.name)
      .limit(100),
    db
      .select({ slug: schema.project.slug, name: schema.project.name })
      .from(schema.project)
      .where(isNull(schema.project.archivedAt))
      .orderBy(schema.project.sort, schema.project.name)
      .limit(100),
  ]);
  const text = input.text
    .replace(/<@[A-Z0-9]+(?:\|([^>]*))?>/g, (_m, name?: string) => name ?? "")
    .replace(/<(https?:[^>|]+)\|([^>]+)>/g, "$2")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&")
    .trim();
  // A long first line keeps its first words as the title and the whole text
  // as the description. The server takes either at any length from a
  // person; only Slack caps a text field, at 3,000 characters.
  const [first = "", ...rest] = text.split(/\r?\n/);
  const title = Array.from(first.trim()).slice(0, 120).join("");
  const body = Array.from(
    (Array.from(first).length > 120 ? text : rest.join("\n")).trim(),
  )
    .slice(0, SLACK_INPUT_MAX)
    .join("");
  const option = (label: string, value: string) => ({
    text: { type: "plain_text", text: label.slice(0, 75) },
    value,
  });
  const select = (block: string, label: string, options: object[]) =>
    options.length
      ? [
          {
            type: "input",
            block_id: block,
            optional: true,
            label: { type: "plain_text", text: label },
            element: { type: "static_select", action_id: "v", options },
          },
        ]
      : [];
  const textInput = (
    block: string,
    label: string,
    value: string,
    max: number,
    multiline = false,
  ) => ({
    type: "input",
    block_id: block,
    optional: block !== "title",
    label: { type: "plain_text", text: label },
    element: {
      type: "plain_text_input",
      action_id: "v",
      max_length: max,
      multiline,
      ...(value ? { initial_value: value } : {}),
    },
  });
  const slack = slackClient(config);
  await slack.openView(input.triggerId, {
    type: "modal",
    callback_id: "zack_task_modal",
    title: { type: "plain_text", text: t(language, "serverSlack.modalTitle") },
    submit: { type: "plain_text", text: t(language, "serverSlack.create") },
    close: { type: "plain_text", text: t(language, "serverSlack.cancel") },
    private_metadata: JSON.stringify({
      channel: input.channel,
      ts: input.ts,
      // A missing title is answered at once, from here, without a lookup.
      language,
      pre: input.own ? [] : [title, body].filter(Boolean).map(fingerprint),
    }),
    blocks: [
      textInput(
        "title",
        t(language, "serverSlack.fieldTitle"),
        title,
        SLACK_INPUT_MAX,
      ),
      textInput(
        "body",
        t(language, "serverSlack.fieldBody"),
        body,
        SLACK_INPUT_MAX,
        true,
      ),
      ...select(
        "assignee",
        t(language, "serverSlack.fieldFor"),
        people.map((person) =>
          option(`${person.name} (@${person.handle})`, person.handle),
        ),
      ),
      ...select(
        "project",
        t(language, "serverSlack.fieldProject"),
        projects.map((project) => option(project.name, project.slug)),
      ),
    ],
  });
}

const fieldLabels: Record<string, PlainKey> = {
  title: "serverSlack.fieldTitle",
  body: "serverSlack.fieldBody",
  bodyMd: "serverSlack.fieldContent",
  text: "serverSlack.fieldText",
  answer: "serverSlack.fieldAnswer",
  reason: "serverSlack.fieldReason",
  find: "serverSlack.fieldFind",
  replace: "serverSlack.fieldReplace",
};
const fieldLabel = (key: string, language: Language) =>
  Object.hasOwn(fieldLabels, key) ? t(language, fieldLabels[key]) : key;

/**
 * The complete stored input of an action, every value verbatim with its line
 * breaks and spacing, as modal blocks. `complete` is false when the modal
 * cannot hold it all; then it offers no way to approve.
 */
export async function actionView(
  db: Runtime["db"],
  action: typeof schema.agentAction.$inferSelect,
  language: Language,
) {
  let values: Record<string, unknown> = action.input;
  if (action.op === "suggestion.apply") {
    // What a click applies is the stored suggestion itself.
    const [comment] = await db
      .select({ patch: schema.comment.patch })
      .from(schema.comment)
      .where(eq(schema.comment.id, String(action.input.id)));
    const patch = (comment?.patch ?? {}) as Record<string, unknown>;
    values = Object.fromEntries(
      Object.entries(patch).filter(([key]) => key !== "base"),
    );
  }
  const blocks: Block[] = [
    // The label carries values too: plain text, never mrkdwn.
    {
      type: "section",
      text: { type: "plain_text", text: actionLabel(action, language) },
    },
  ];
  for (const [key, value] of Object.entries(values)) {
    if (value === undefined) continue;
    const text =
      typeof value === "string" ? value : JSON.stringify(value, null, 2);
    blocks.push({
      type: "context",
      elements: [
        { type: "mrkdwn", text: `*${escapeSlack(fieldLabel(key, language))}*` },
      ],
    });
    const chars = Array.from(text || " ");
    for (let at = 0; at < chars.length; at += 2_900)
      blocks.push({
        type: "rich_text",
        elements: [
          {
            type: "rich_text_preformatted",
            elements: [
              { type: "text", text: chars.slice(at, at + 2_900).join("") },
            ],
          },
        ],
      });
  }
  const complete = blocks.length <= 99;
  return {
    complete,
    blocks: complete
      ? blocks
      : [...blocks.slice(0, 98), context(t(language, "serverSlack.tooLarge"))],
  };
}

/**
 * "Ganz ansehen": opens the full stored input of a card's action. Runs inside
 * the 3-second request; approving from the modal is the same action.
 */
export async function openActionView(
  runtime: Runtime,
  config: SlackConfig,
  input: {
    triggerId: string;
    actor: { id: string };
    action: string;
    channel?: string;
    messageTs?: string;
    threadTs?: string;
  },
) {
  const [action] = await runtime.db
    .select()
    .from(schema.agentAction)
    .where(eq(schema.agentAction.id, input.action));
  const client = slackClient(config);
  if (!action || (action.actorId && action.actorId !== input.actor.id)) return;
  // The modal is for the person who opened it.
  const language = await slackLanguage(runtime.db, input.actor.id);
  const { complete, blocks } = await actionView(runtime.db, action, language);
  const open = action.status === "pending";
  const yes = t(
    language,
    action.kind === "confirm"
      ? "serverSlack.confirm"
      : action.kind === "suggestion"
        ? "serverSlack.apply"
        : "serverSlack.run",
  );
  await client.openView(input.triggerId, {
    type: "modal",
    callback_id: "zack_action_view",
    title: { type: "plain_text", text: t(language, "serverSlack.viewFull") },
    close: { type: "plain_text", text: t(language, "serverSlack.close") },
    ...(complete && open ? { submit: { type: "plain_text", text: yes } } : {}),
    private_metadata: JSON.stringify({
      action: action.id,
      channel: input.channel,
      ts: input.messageTs,
      thread: input.threadTs,
    }),
    blocks: open
      ? blocks
      : [...blocks, context(t(language, "serverSlack.decided"))],
  });
}
