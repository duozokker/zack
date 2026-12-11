import { randomUUID } from "node:crypto";
import { isAreaOn, type SlackReceipt, schema } from "@zack/core";
import { isLanguage, t } from "@zack/i18n";
import { sql } from "drizzle-orm";
import { getRuntime } from "../runtime.server";
import {
  fingerprint,
  openActionView,
  openTaskModal,
  slackActionKind,
} from "./actions";
import { slackClient } from "./client";
import { type SlackConfig, slackConfig } from "./config";
import { hasSession, sessionKey, stopSession } from "./conversation";
import {
  object,
  slackFailureReason,
  slackProblem,
  slackReceipt,
} from "./health";
import {
  createUserLookup,
  languageOfSlackUser,
  slackLanguage,
  unmappedHint,
} from "./identity";
import { slackBodyVerifier } from "./signature";
import { notificationThread } from "./thread-replies";
import { runSlackJobs } from "./worker";

const ack = () => new Response(null, { status: 200 });
/** Answered at once in the task modal's own language; one from before is German. */
function titleMissing(metadata: string | undefined) {
  try {
    const { language } = object(JSON.parse(metadata ?? "{}")) ?? {};
    if (isLanguage(language)) return t(language, "serverSlack.titleMissing");
  } catch {
    // Unreadable metadata reads as a modal from before.
  }
  return t("de", "serverSlack.titleMissing");
}
const skip = (reason: string, problem = true) => ({ reason, problem });
const slackId = (id: unknown): id is string =>
  typeof id === "string" && /^[A-Z0-9]{2,40}$/u.test(id);
const slackEventId = (id: unknown): id is string =>
  typeof id === "string" && /^Ev[A-Z0-9]{1,38}$/u.test(id);
const timestamp = (value: unknown): value is string =>
  typeof value === "string" && /^\d{1,12}\.\d{1,9}$/u.test(value);
const stopWords = /^\s*(?:stopp?|halt|abbrechen)[.!]?\s*$/iu;

async function readBytes(
  request: Request,
  verifier: NonNullable<ReturnType<typeof slackBodyVerifier>>,
) {
  const chunks: Uint8Array[] = [];
  let size = 0;
  const reader = request.body?.getReader();
  if (reader) {
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        verifier.update(value);
        size += value.length;
        if (size <= 256_000) chunks.push(value);
        else chunks.length = 0;
      }
    } finally {
      reader.releaseLock();
    }
  }
  return size <= 256_000 ? Buffer.concat(chunks, size) : undefined;
}

type Job = { id: string; payload: Record<string, unknown> };
type Outcome = Job | Response | ReturnType<typeof skip>;
type Plan = Outcome | (() => Promise<Outcome>);

/** Persists the receipt before the ack, within Slack's three-second deadline. */
async function settle(config: SlackConfig, receipt: SlackReceipt, plan: Plan) {
  const work = async () => {
    const runtime = await getRuntime();
    const enabled = await isAreaOn(runtime.db, "slack");
    let result: Outcome;
    try {
      result =
        typeof plan === "function"
          ? enabled
            ? await plan()
            : skip("area_disabled")
          : !enabled && "payload" in plan
            ? skip("area_disabled")
            : plan;
      // No queue runs while Slack is off: a bare `/zack` still gets its hint.
      const bare = "payload" in plan && plan.payload.kind === "command";
      if (!enabled && bare && !plan.payload.text) {
        const user = String(plan.payload.user);
        const language = await languageOfSlackUser(runtime.db, user);
        result = Response.json({
          response_type: "ephemeral",
          text: t(language, "serverSlack.commandHint"),
        });
      }
    } catch (error) {
      result = skip(slackFailureReason(error));
    }
    const job = "payload" in result ? result : undefined;
    const skipped = "reason" in result ? result : undefined;
    const state = {
      slackReceipt: receipt,
      ...(skipped ? { slackSkipReason: skipped.reason } : {}),
      ...(skipped?.problem
        ? { slackProblem: slackProblem(skipped.reason) }
        : {}),
      ...(receipt.request === "commands" && result instanceof Response
        ? { slackReplyAt: new Date().toISOString() }
        : {}),
    };
    await runtime.db.transaction(async (db) => {
      await db.execute(sql`set local statement_timeout = '1400ms'`);
      await db
        .insert(schema.slackJob)
        .values({
          id: job?.id ?? `receipt:${randomUUID()}`,
          payload: job?.payload,
          state,
        })
        .onConflictDoNothing();
    });
    if (job)
      void runSlackJobs(runtime, config).catch(() =>
        console.error("Zack konnte Slack-Aufträge nicht verarbeiten."),
      );
    return result instanceof Response ? result : ack();
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      work(),
      new Promise<Response>((resolve) => {
        timer = setTimeout(
          () => resolve(new Response(null, { status: 503 })),
          2_400,
        );
      }),
    ]);
  } catch {
    return new Response(null, { status: 503 });
  } finally {
    clearTimeout(timer);
  }
}

function fileSummary(files: unknown) {
  if (!Array.isArray(files)) return undefined;
  return files.slice(0, 5).flatMap((file) =>
    file && typeof file === "object" && slackId(file.id)
      ? [
          {
            id: file.id,
            name: file.name,
            title: file.title,
            mimetype: file.mimetype,
            filetype: file.filetype,
            size: file.size,
            url_private_download: file.url_private_download,
            vtt: file.vtt,
            huddle_transcript_file_id: file.huddle_transcript_file_id,
            transcription: file.transcription,
          },
        ]
      : [],
  );
}

/** The Zack human behind a Slack user, checked before anything is touched. */
async function identify(config: SlackConfig, team: string, user: string) {
  const { db } = await getRuntime();
  const lookup = createUserLookup(db, slackClient(config), config, team);
  return (await lookup(user)).actor;
}

/**
 * Huddles: the huddle_thread message (started), its message_changed update
 * (ended, with everyone who took part), a canvas posted into a huddle
 * thread (the AI notes), and a canvas shared with Zack in a DM.
 */
function huddlePlan(
  team: string,
  eventKey: string,
  event: Record<string, unknown>,
): Job | Response | undefined {
  const changed =
    event.subtype === "message_changed" ? object(event.message) : undefined;
  const message = changed ?? event;
  if (message.subtype === "huddle_thread") {
    const room = object(message.room) ?? {};
    if (!slackId(event.channel) || !timestamp(message.ts) || !slackId(room.id))
      return ack();
    return {
      id: `${team}:huddle:${event.channel}:${room.id}:${room.has_ended ? "end" : "start"}`,
      payload: {
        kind: "huddle",
        team,
        channel: event.channel,
        root: message.ts,
        room: message.room,
      },
    };
  }
  if (changed) return ack();
  const canvases = (fileSummary(event.files) ?? []).filter(
    (file) => file.filetype === "canvas" || file.filetype === "quip",
  );
  if (!canvases.length || !slackId(event.channel)) return;
  if (event.channel_type === "im" && slackId(event.user) && timestamp(event.ts))
    return {
      id: `${eventKey}:share`,
      payload: {
        kind: "huddle_share",
        team,
        channel: event.channel,
        user: event.user,
        ts: event.ts,
        files: canvases.map((file) => file.id),
      },
    };
  // AI notes posted into a huddle thread: look again at that huddle.
  if (timestamp(event.thread_ts) && event.thread_ts !== event.ts)
    return {
      id: `${eventKey}:notes`,
      payload: {
        kind: "huddle",
        team,
        channel: event.channel,
        root: event.thread_ts,
      },
    };
  return;
}

function eventPlan(
  config: SlackConfig,
  envelope: Record<string, unknown>,
  event: Record<string, unknown> | undefined,
  team: string,
): Plan {
  if (!event) return skip("event_payload");
  if (!slackEventId(envelope.event_id)) return skip("event_id");
  const botUser = Array.isArray(envelope.authorizations)
    ? object(
        envelope.authorizations.find(
          (authorization) => object(authorization)?.is_bot,
        ),
      )?.user_id
    : undefined;
  const bot = slackId(botUser) ? botUser : undefined;
  const eventKey = `${team}:event:${envelope.event_id}`;

  switch (event.type) {
    case "agent_session_stopped": {
      if (
        !slackId(event.channel) ||
        !timestamp(event.thread_ts) ||
        !slackId(event.user)
      )
        return skip("stop_fields");
      const key = sessionKey(team, event.channel, event.thread_ts);
      const user = event.user;
      const before = timestamp(event.event_ts)
        ? Number(event.event_ts)
        : Date.now() / 1000;
      return async () => {
        const actor = await identify(config, team, user);
        // Only the person whose turn is running can stop it.
        if (!actor) return skip("unmapped_user");
        const stopped = await stopSession((await getRuntime()).db, key, {
          actorId: actor.id,
          before,
        });
        return stopped ? ack() : skip("no_active_turn", false);
      };
    }
    case "app_home_opened":
      if (event.tab !== "home") return skip("other_home_tab", false);
      return slackId(event.user)
        ? { id: eventKey, payload: { kind: "home", team, user: event.user } }
        : skip("home_user_id");
    case "link_shared": {
      const channel = event.channel;
      const messageTs = event.message_ts;
      // Slack uses an opaque message_ts for links in the composer.
      const validAddress =
        event.source === "composer"
          ? channel === "COMPOSER" &&
            typeof messageTs === "string" &&
            /^[A-Za-z0-9-]{1,255}$/u.test(messageTs)
          : slackId(channel) && timestamp(messageTs);
      if (!validAddress || !slackId(event.user) || !Array.isArray(event.links))
        return skip("link_fields");
      const links = event.links
        .map((link) => object(link)?.url)
        .filter((url): url is string => typeof url === "string")
        .slice(0, 5);
      if (!links.length) return skip("link_fields");
      return {
        id: eventKey,
        payload: {
          kind: "unfurl",
          team,
          user: event.user,
          channel,
          ts: messageTs,
          links,
        },
      };
    }
    case "message": {
      const huddle = huddlePlan(team, eventKey, event);
      if (huddle) return huddle;
      break;
    }
    case "app_mention":
      break;
    default:
      return skip("unsupported_event", typeof event.type !== "string");
  }

  if (
    event.bot_id ||
    (bot && event.user === bot) ||
    (event.subtype && event.subtype !== "file_share")
  )
    return skip("bot_or_message_subtype", false);
  if (
    !slackId(event.user) ||
    !slackId(event.channel) ||
    !timestamp(event.ts) ||
    (event.thread_ts != null && !timestamp(event.thread_ts)) ||
    typeof (event.text ?? "") !== "string"
  )
    return skip("message_fields");
  const channel = event.channel;
  const text = String(event.text ?? "");
  const channelType =
    typeof event.channel_type === "string"
      ? event.channel_type
      : channel.startsWith("D")
        ? "im"
        : "channel";
  const root = event.thread_ts ?? event.ts;
  const key = sessionKey(team, channel, root);
  const turn: Job = {
    // One turn per message: an app_mention and its message event collapse here.
    id: `${team}:turn:${channel}:${event.ts}`,
    payload: {
      kind: "turn",
      team,
      channel,
      channelType,
      user: event.user,
      ts: event.ts,
      root,
      text,
      files: fileSummary(event.files),
      botUser: bot,
    },
  };
  const mentionsBot = bot ? text.includes(`<@${bot}>`) : false;
  const addressedElsewhere = /^\s*<@([A-Z0-9]+)>/.exec(text);
  return async () => {
    const { db } = await getRuntime();
    if (
      root !== event.ts &&
      (await notificationThread(db, channel, String(root)))
    )
      return { ...turn, payload: { ...turn.payload, cardReply: true } };
    const known = await hasSession(db, key);
    if (stopWords.test(text.replace(/<@[A-Z0-9]+>/g, "")) && known) {
      const actor = await identify(config, team, String(event.user));
      if (!actor) return skip("unmapped_user");
      const stopped = await stopSession(db, key, {
        actorId: actor.id,
        before: Number(event.ts),
      });
      return stopped ? ack() : skip("no_active_turn", false);
    }
    if (event.type === "app_mention" || channelType === "im") return turn;
    // In channels, a reply continues a thread Zack is already part of.
    if (
      event.thread_ts &&
      known &&
      !mentionsBot &&
      !(addressedElsewhere && addressedElsewhere[1] !== bot)
    )
      return turn;
    return skip("not_addressed", false);
  };
}

const interactiveActions = new Set([
  "zack:view",
  "zack:submit-choices",
  "zack:yes",
  "zack:no",
  "zack:retry",
  "zack:source",
  "zack:digest",
  "zack:home",
]);

function interactionPlan(
  config: SlackConfig,
  body: Record<string, unknown>,
  team: string,
): Plan {
  const user = object(body.user)?.id;
  if (!slackId(user)) return skip("interaction_user_id");

  if (body.type === "block_actions") {
    const action = Array.isArray(body.actions)
      ? object(body.actions[0])
      : undefined;
    if (!action) return skip("interaction_action");
    const actionId = action?.action_id;
    if (typeof actionId !== "string") return skip("interaction_action");
    if (!interactiveActions.has(slackActionKind(actionId)))
      return skip("unsupported_action", false);
    const container = (body.container ?? {}) as Record<string, unknown>;
    const message = body.message as
      | { blocks?: unknown[]; thread_ts?: string }
      | undefined;
    const stamp = action.action_ts ?? body.trigger_id;
    const channel =
      (container.channel_id as string | undefined) ??
      (body.channel as { id?: string } | undefined)?.id;
    if (actionId === "zack:view") {
      const trigger = body.trigger_id;
      const value = action.value;
      if (typeof trigger !== "string" || !trigger)
        return skip("interaction_trigger_id");
      if (typeof value !== "string") return skip("interaction_action");
      return async () => {
        // A modal must open within the request; identity comes first.
        const actor = await identify(config, team, user);
        if (!actor) return skip("unmapped_user");
        await openActionView(await getRuntime(), config, {
          triggerId: trigger,
          actor,
          action: value,
          channel: slackId(channel) ? channel : undefined,
          messageTs: timestamp(container.message_ts)
            ? container.message_ts
            : undefined,
          threadTs: timestamp(message?.thread_ts)
            ? message.thread_ts
            : undefined,
        });
        return ack();
      };
    }
    if (typeof stamp !== "string" || !stamp || typeof action.value !== "string")
      return skip("interaction_action");
    let selections: string[] | undefined;
    if (actionId === "zack:submit-choices") {
      const state = body.state as
        | {
            values?: Record<
              string,
              Record<string, { selected_options?: { value?: unknown }[] }>
            >;
          }
        | undefined;
      const block = action.block_id;
      const chosen =
        typeof block === "string"
          ? state?.values?.[block]?.["zack:choices"]?.selected_options
          : undefined;
      selections = Array.isArray(chosen)
        ? chosen
            .flatMap((item) =>
              typeof item?.value === "string" && item.value.length <= 120
                ? [item.value]
                : [],
            )
            .slice(0, 4)
        : [];
    }
    return {
      // Dedupe per click; the action row itself only runs once anyway.
      id: `${team}:action:${user}:${stamp}`,
      payload: {
        kind: "action",
        team,
        user,
        actionId,
        selections,
        value: action.value,
        channel,
        messageTs: container.message_ts,
        ephemeral: !!container.is_ephemeral,
        responseUrl: body.response_url,
        blocks: message?.blocks,
        view: container.type === "view",
      },
    };
  }

  if (body.type === "message_action" && body.callback_id === "zack_task") {
    const message = (body.message ?? {}) as {
      text?: string;
      ts?: string;
      user?: string;
    };
    const channel = (body.channel as { id?: string } | undefined)?.id;
    const trigger = body.trigger_id;
    if (typeof trigger !== "string" || !trigger)
      return skip("interaction_trigger_id");
    if (message.text != null && typeof message.text !== "string")
      return skip("interaction_message");
    return async () => {
      const runtime = await getRuntime();
      // Team and project choices are only for mapped people.
      const actor = await identify(config, team, user);
      // The modal and the hint are for the person who opened them.
      const language = await slackLanguage(runtime.db, actor);
      if (!actor) {
        if (slackId(channel))
          await slackClient(config)
            .ephemeral({ channel, user, text: unmappedHint(language) })
            .catch(() => undefined);
        return skip("unmapped_user");
      }
      await openTaskModal(runtime, config, {
        triggerId: trigger,
        channel,
        ts: message.ts,
        text: message.text ?? "",
        own: message.user === user,
        language,
      });
      return ack();
    };
  }

  if (body.type === "view_submission") {
    const view = (body.view ?? {}) as {
      id?: string;
      callback_id?: string;
      private_metadata?: string;
      state?: {
        values?: Record<
          string,
          Record<
            string,
            { value?: string; selected_option?: { value?: string } }
          >
        >;
      };
    };
    if (
      view.callback_id === "zack_action_view" &&
      typeof view.id === "string"
    ) {
      // Approving from "Ganz ansehen" is the same click as on the card.
      let meta: {
        action?: string;
        channel?: string;
        ts?: string;
        thread?: string;
      } = {};
      try {
        meta = object(JSON.parse(view.private_metadata ?? "{}")) ?? {};
      } catch {
        return skip("interaction_metadata");
      }
      if (typeof meta.action !== "string") return skip("interaction_metadata");
      return {
        id: `${team}:action:${user}:view:${view.id}`,
        payload: {
          kind: "action",
          team,
          user,
          actionId: "zack:yes",
          value: meta.action,
          channel: slackId(meta.channel) ? meta.channel : undefined,
          messageTs: timestamp(meta.ts) ? meta.ts : undefined,
          threadTs: timestamp(meta.thread) ? meta.thread : undefined,
        },
      };
    }
    if (view.callback_id !== "zack_task_modal" || typeof view.id !== "string")
      return skip("unsupported_view", view.callback_id === "zack_task_modal");
    const values = view.state?.values ?? {};
    const field = (block: string) => {
      const value =
        values[block]?.v?.value ?? values[block]?.v?.selected_option?.value;
      return typeof value === "string" ? value : undefined;
    };
    const title = field("title")?.trim();
    if (!title)
      return Response.json({
        response_action: "errors",
        errors: { title: titleMissing(view.private_metadata) },
      });
    let meta: { channel?: string; ts?: string; pre?: string[] } = {};
    try {
      meta = object(JSON.parse(view.private_metadata ?? "{}")) ?? {};
    } catch {
      meta = {};
    }
    const text = field("body")?.trim();
    // Text kept as it came from someone else's message is not the person's own.
    const kept = Array.isArray(meta.pre) ? meta.pre : [];
    const imported =
      kept.includes(fingerprint(title)) ||
      (!!text && kept.includes(fingerprint(text)));
    return {
      id: `${team}:submit:${view.id}`,
      payload: {
        kind: "submit",
        team,
        user,
        channel: slackId(meta.channel) ? meta.channel : undefined,
        messageTs: timestamp(meta.ts) ? meta.ts : undefined,
        title,
        body: text,
        assignee: field("assignee"),
        project: field("project"),
        imported,
      },
    };
  }
  return skip("unsupported_interaction", typeof body.type !== "string");
}

export async function receiveSlack(
  request: Request,
  mode: "events" | "commands" | "interactions",
) {
  const config = slackConfig();
  if (!config) return new Response(null, { status: 404 });
  const verifier = slackBodyVerifier(request.headers, config.signingSecret);
  if (!verifier) return new Response(null, { status: 401 });
  const raw = await readBytes(request, verifier);
  if (!verifier.matches()) return new Response(null, { status: 401 });
  if (!raw) return settle(config, slackReceipt(mode), skip("body_too_large"));
  const text = raw.toString("utf8");

  const forbidden = (team: unknown, app: unknown) =>
    (slackId(team) && config.teamId && team !== config.teamId) ||
    (slackId(app) && config.appId && app !== config.appId);

  let body: Record<string, unknown> | undefined;
  let form: URLSearchParams | undefined;
  if (mode === "commands") {
    form = new URLSearchParams(text);
    body = Object.fromEntries(form);
  } else {
    form = mode === "interactions" ? new URLSearchParams(text) : undefined;
    try {
      body = object(JSON.parse(form ? (form.get("payload") ?? "") : text));
    } catch {
      return settle(
        config,
        slackReceipt(mode, form && Object.fromEntries(form)),
        skip(mode === "events" ? "event_json" : "interaction_json"),
      );
    }
  }
  if (!body)
    return settle(
      config,
      slackReceipt(mode),
      skip(mode === "events" ? "event_envelope" : "interaction_payload"),
    );

  const event = mode === "events" ? object(body.event) : undefined;
  const receipt = slackReceipt(mode, body, event);
  const settlePlan = (plan: Plan) => settle(config, receipt, plan);
  const app = body.api_app_id;
  const team =
    mode === "interactions"
      ? ((body.type === "view_submission"
          ? object(body.view)?.app_installed_team_id
          : undefined) ??
        body.context_team_id ??
        (body.team === null
          ? object(body.user)?.team_id
          : object(body.team)?.id))
      : mode === "events"
        ? (body.context_team_id ?? body.team_id)
        : body.team_id;

  if (forbidden(team, app)) return new Response(null, { status: 403 });
  if (mode === "events" && body.type === "url_verification")
    return typeof body.challenge === "string"
      ? Response.json({ challenge: body.challenge })
      : settlePlan(skip("challenge"));

  if (slackId(team)) receipt.workspace = team;
  if (mode === "events" && body.type === "app_rate_limited")
    return settlePlan(skip("events_rate_limited"));
  if (mode === "events" && body.type !== "event_callback")
    return settlePlan(skip("unsupported_envelope"));
  if (!slackId(team))
    return settlePlan(
      skip(
        mode === "events"
          ? "event_team_id"
          : mode === "interactions"
            ? "interaction_team_id"
            : "command_fields",
      ),
    );
  if (
    (app != null || (config.appId && mode !== "interactions")) &&
    !slackId(app)
  )
    return settlePlan(skip("app_id"));

  if (mode === "events")
    return settlePlan(eventPlan(config, body, event, team));
  if (mode === "interactions")
    return settlePlan(interactionPlan(config, body, team));

  const user = body.user_id;
  const channel = body.channel_id;
  const trigger = body.trigger_id;
  if (
    body.command !== "/zack" ||
    !slackId(user) ||
    !slackId(channel) ||
    typeof trigger !== "string" ||
    !/^[\w.]{1,255}$/u.test(trigger)
  )
    return settlePlan(skip("command_fields"));
  // A bare `/zack` is answered with the hint from the queue, in the person's
  // language: nothing is looked up before Slack gets its acknowledgement
  // while Slack is on.
  const command = form?.get("text")?.trim();
  return settlePlan({
    id: `${team}:command:${trigger}`,
    payload: {
      kind: "command",
      team,
      user,
      channel,
      text: command,
      responseUrl: form?.get("response_url") ?? undefined,
    },
  });
}
