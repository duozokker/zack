import {
  type Actor,
  type Db,
  type EventBus,
  type Extractor,
  isAreaOn,
  type Language,
  languageOfActor,
  OpError,
  schema,
} from "@zack/core";
import {
  type AgentAttachment,
  type AgentModel,
  type AgentProgress,
  type Authorizer,
  composeUserMessage,
  openSession,
  requestStop,
  resetSession,
  runAgentTurn,
  Superseded,
  sourceCards,
  startTurn,
  unresolvedMention,
} from "@zack/core/agent";
import { t } from "@zack/i18n";
import { and, eq, inArray, isNull, lt, or, sql } from "drizzle-orm";
import {
  answerBlocks,
  cardBlocks,
  linkTasks,
  plainText,
  retryBlocks,
  sourceRetryBlocks,
} from "./blocks";
import {
  SlackApiError,
  type SlackClient,
  type SlackFile,
  type SlackMessage,
  type StreamChunk,
  slackClient,
} from "./client";
import type { SlackConfig } from "./config";
import { recordSlackProblem, recordSlackReply } from "./health";
import {
  createUserLookup,
  languageOfSlackUser,
  slackLanguage,
  unmappedHint,
} from "./identity";
import { once, postOnce, RetryLater, requireSlackDelivery } from "./outbox";

export type Runtime = { db: Db; bus: EventBus };
export type SlackDeps = {
  model?: AgentModel;
  extractor?: Extractor;
  authorizer?: Authorizer;
  /** Tests: how long extraction waits before results come later (ms). */
  extractionWait?: number;
};
export type Job = typeof schema.slackJob.$inferSelect;
export type TurnPayload = {
  kind: "turn";
  team: string;
  channel: string;
  channelType: string;
  user: string;
  ts: string;
  root: string;
  text: string;
  files?: SlackFile[];
  botUser?: string;
  retry?: number;
  cardReply?: true;
};

const shared = globalThis as typeof globalThis & {
  zackSlackAborts?: Map<string, AbortController>;
};
shared.zackSlackAborts ??= new Map();
const aborts = shared.zackSlackAborts;

export const sessionKey = (team: string, channel: string, root: string) =>
  `slack:${team}:${channel}:${root}`;

/**
 * Stop control for one turn: the newest turn this person started before the
 * stop. Flags it (any process) and aborts a local run at once.
 */
export async function stopSession(
  db: Db,
  key: string,
  by: { actorId: string; before: number },
) {
  const turnId = await requestStop(db, key, by);
  if (turnId) aborts.get(`${key}|${turnId}`)?.abort(new Error("stopped"));
  return turnId;
}

export async function hasSession(db: Db, key: string) {
  const [row] = await db
    .select({ id: schema.agentSession.id })
    .from(schema.agentSession)
    .where(eq(schema.agentSession.key, key));
  return !!row;
}

function decode(text: string) {
  return text
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&");
}

/** Slack markup to plain text: mentions become names, links keep label and URL. */
function readable(text: string, labels: Map<string, string>, botUser?: string) {
  return decode(
    text
      .replace(/<@([A-Z0-9]+)(?:\|[^>]*)?>/g, (mention, id: string) =>
        id === botUser ? "" : (labels.get(id) ?? mention),
      )
      .replace(/<(https?:[^>|]+)\|([^>]+)>/g, "$2 ($1)")
      .replace(/<(https?:[^>]+)>/g, "$1")
      .replace(/<#[A-Z0-9]+\|([^>]*)>/g, "#$1"),
  ).trim();
}

function vttText(vtt: string) {
  return vtt
    .split(/\r?\n[ \t]*\r?\n/u)
    .flatMap((cue) => {
      const lines = cue.split(/\r?\n/u);
      const timing = lines.findIndex((line) =>
        /^\s*[\d:. ,]+ --> [\d:. ,]+/u.test(line),
      );
      if (timing < 0 || timing > 1 || /^(?:NOTE|STYLE|REGION)\b/u.test(cue))
        return [];
      return lines
        .slice(timing + 1)
        .map((line) =>
          decode(
            line
              .replace(/<v(?:\.[^ >]+)? +([^>]+)>/gu, "$1: ")
              .replace(/<\/v>/gu, ""),
          ),
        );
    })
    .join("\n")
    .trim();
}

const textual = new Set(["text", "markdown", "md", "vtt", "srt", "csv"]);
async function fileAttachment(
  client: SlackClient,
  file: SlackFile,
): Promise<AgentAttachment | undefined> {
  if (file.huddle_transcript_file_id || !(file.mimetype || file.filetype)) {
    const id = file.huddle_transcript_file_id ?? file.id;
    if (!/^F[A-Z0-9]+$/u.test(id)) return;
    file = (await client.call<{ file: SlackFile }>("files.info", { file: id }))
      .file;
  }
  const title = file.title || file.name || "Datei";
  const media =
    file.mimetype?.startsWith("audio/") || file.mimetype?.startsWith("video/");
  if (media || file.transcription) {
    let text = file.transcription?.preview?.content ?? "";
    if (file.vtt && (!text || file.transcription?.preview?.has_more))
      text = vttText(
        /^\uFEFF?WEBVTT/u.test(file.vtt)
          ? file.vtt
          : await client.download(file.vtt),
      );
    return text.trim()
      ? { id: file.id, kind: "voice", title, text }
      : undefined;
  }
  if (
    (file.mimetype?.startsWith("text/") || textual.has(file.filetype ?? "")) &&
    (file.size ?? 0) <= 1_000_000 &&
    file.url_private_download
  ) {
    const raw = await client.download(file.url_private_download);
    const text =
      file.filetype === "vtt" || file.filetype === "srt" ? vttText(raw) : raw;
    return text.trim()
      ? { id: file.id, kind: "transcript", title, text: text.slice(0, 400_000) }
      : undefined;
  }
}

function waitingTranscription(files: SlackFile[] | undefined) {
  return (files ?? []).some(
    (file) =>
      (file.mimetype?.startsWith("audio/") ||
        file.mimetype?.startsWith("video/")) &&
      file.transcription?.status !== "complete" &&
      file.transcription?.status !== "failed" &&
      file.transcription?.status !== "none",
  );
}

/** Live progress in one streamed message: a task line per tool call. */
class StreamWriter {
  ts?: string;
  disabled = false;
  private pending: StreamChunk[] = [];
  private timer?: ReturnType<typeof setTimeout>;
  private chain: Promise<void> = Promise.resolve();

  constructor(
    private db: Db,
    private client: SlackClient,
    private job: Job,
    private turnId: string,
    private target: {
      channel: string;
      thread_ts: string;
      user: string;
      team: string;
    },
  ) {
    const ts = job.state?.streamTs;
    if (typeof ts === "string") this.ts = ts;
  }

  progress(update: AgentProgress) {
    if (this.disabled) return;
    const chunk: StreamChunk = {
      type: "task_update",
      id: update.id.slice(0, 64),
      title: update.title.slice(0, 150),
      status: update.status,
      ...(update.output ? { output: update.output.slice(0, 200) } : {}),
    };
    this.chain = this.chain.then(async () => {
      if (this.disabled || !(await isAreaOn(this.db, "slack"))) return;
      if (!this.ts) {
        try {
          const key = `stream:${this.turnId}`;
          const claimed = await this.db
            .insert(schema.slackPost)
            .values({ key, channel: this.target.channel })
            .onConflictDoNothing()
            .returning();
          if (!claimed.length) {
            const [prior] = await this.db
              .select()
              .from(schema.slackPost)
              .where(eq(schema.slackPost.key, key));
            // An earlier run may have opened a stream we never heard back
            // about: start no second one, the answer goes out as a message.
            if (!prior?.ts) {
              this.disabled = true;
              return;
            }
            this.ts = prior.ts;
          } else {
            this.ts = await this.client.startStream({
              channel: this.target.channel,
              thread_ts: this.target.thread_ts,
              recipient_user_id: this.target.user,
              recipient_team_id: this.target.team,
              chunks: [chunk],
            });
            await this.db
              .update(schema.slackPost)
              .set({ ts: this.ts })
              .where(eq(schema.slackPost.key, key));
          }
          const ts = this.ts;
          await this.db
            .update(schema.slackJob)
            .set({ state: { ...this.job.state, streamTs: ts } })
            .where(eq(schema.slackJob.id, this.job.id));
        } catch {
          this.disabled = true;
        }
        return;
      }
      this.pending.push(chunk);
      clearTimeout(this.timer);
      this.timer = setTimeout(() => void this.flush(), 700);
    });
    return this.chain;
  }

  private async flush() {
    if (!this.ts || !this.pending.length || !(await isAreaOn(this.db, "slack")))
      return;
    const chunks = this.pending.splice(0);
    try {
      await this.client.appendStream(this.target.channel, this.ts, chunks);
    } catch (error) {
      if (error instanceof SlackApiError && error.code === "ratelimited") {
        this.pending.unshift(...chunks);
        this.timer = setTimeout(
          () => void this.flush(),
          error.retryAfter * 1000,
        );
      }
      // Progress is best effort; the final message carries the answer.
    }
  }

  /** Ends the stream with the answer; `key` marks the final message as ours. */
  async finish(markdown: string, key: string) {
    await this.chain;
    clearTimeout(this.timer);
    await requireSlackDelivery(this.db);
    if (!this.ts) throw new Error("No stream.");
    const ts = this.ts;
    const chunks = this.pending.splice(0);
    await this.client.stopStream({
      channel: this.target.channel,
      ts,
      chunks: [...chunks, { type: "markdown_text", text: markdown }],
      metadata: { event_type: "zack_post", event_payload: { key } },
    });
  }
}

async function lock(db: Db, sessionId: string, jobId: string) {
  const now = new Date();
  const rows = await db
    .update(schema.agentSession)
    .set({ lockedBy: jobId, lockedAt: now.toISOString() })
    .where(
      and(
        eq(schema.agentSession.id, sessionId),
        or(
          isNull(schema.agentSession.lockedBy),
          eq(schema.agentSession.lockedBy, jobId),
          lt(
            schema.agentSession.lockedAt,
            new Date(now.getTime() - 10 * 60_000).toISOString(),
          ),
        ),
      ),
    )
    .returning({ id: schema.agentSession.id });
  return rows.length > 0;
}
async function unlock(db: Db, sessionId: string, jobId: string) {
  await db
    .update(schema.agentSession)
    .set({ lockedBy: null, lockedAt: null })
    .where(
      and(
        eq(schema.agentSession.id, sessionId),
        eq(schema.agentSession.lockedBy, jobId),
      ),
    );
}

export async function privateReply(
  db: Db,
  client: SlackClient,
  key: string,
  payload: Pick<TurnPayload, "channel" | "channelType" | "user" | "root">,
  text: string,
) {
  if (payload.channelType === "im")
    await postOnce(db, client, key, {
      channel: payload.channel,
      thread_ts: payload.root,
      text,
    });
  else
    await once(db, key, payload.channel, () =>
      client.ephemeral({
        channel: payload.channel,
        user: payload.user,
        ...(payload.root ? { thread_ts: payload.root } : {}),
        text,
      }),
    );
}

const restartWords = /^\s*(?:!restart|neu starten|neue sitzung)\s*$/i;

export async function runTurn(
  runtime: Runtime,
  config: SlackConfig,
  deps: SlackDeps,
  job: Job,
  payload: TurnPayload,
): Promise<boolean> {
  const { db } = runtime;
  await requireSlackDelivery(db);
  const client = slackClient(config);
  const lookup = createUserLookup(db, client, config, payload.team);
  const { actor: requester } = await lookup(payload.user);
  await requireSlackDelivery(db);
  if (!requester) {
    await recordSlackProblem(db, job, "unmapped_user");
    await privateReply(
      db,
      client,
      `hint:${job.id}`,
      payload,
      unmappedHint(await slackLanguage(db, undefined)),
    );
    await recordSlackReply(db, job);
    return true;
  }
  // A turn answers the person who asked, also in a channel thread.
  const language = await languageOfActor(db, requester);
  const key = sessionKey(payload.team, payload.channel, payload.root);
  const session = await openSession(db, key, {
    team: payload.team,
    channel: payload.channel,
    root: payload.root,
    channelType: payload.channelType,
  });
  if (restartWords.test(payload.text.replace(/<@[A-Z0-9]+>/g, ""))) {
    await resetSession(db, session.id);
    await postOnce(db, client, `answer:${job.id}`, {
      channel: payload.channel,
      thread_ts: payload.root,
      text: t(language, "serverSlack.newSession"),
    });
    await recordSlackReply(db, job);
    return true;
  }
  if (!deps.model) {
    await recordSlackProblem(db, job, "ai_unavailable");
    await postOnce(db, client, `answer:${job.id}`, {
      channel: payload.channel,
      thread_ts: payload.root,
      text: t(language, "serverSlack.aiMissing"),
    });
    await recordSlackReply(db, job);
    return true;
  }
  if (!(await lock(db, session.id, job.id))) throw new RetryLater(2);
  const turnId = `${payload.channel}:${payload.ts}`;
  const controller = new AbortController();
  aborts.set(`${key}|${turnId}`, controller);
  try {
    if (!session.journal.turns[turnId]) {
      // A voice message is transcribed by Slack shortly after upload.
      const waits = Number(job.state?.waits ?? 0);
      if (waitingTranscription(payload.files) && waits < 6) {
        const refreshed = await Promise.all(
          (payload.files ?? []).map((file) =>
            client
              .call<{ file: SlackFile }>("files.info", { file: file.id })
              .then((result) => result.file)
              .catch(() => file),
          ),
        );
        payload.files = refreshed;
        if (waitingTranscription(refreshed)) {
          await db
            .update(schema.slackJob)
            .set({ state: { ...job.state, waits: waits + 1 }, payload })
            .where(eq(schema.slackJob.id, job.id));
          throw new RetryLater(5);
        }
      }
      await db
        .update(schema.agentSession)
        .set({ stopRequestedAt: null })
        .where(eq(schema.agentSession.id, session.id));
      await requireSlackDelivery(db);
      await acknowledge(client, payload);
      await startTurn(
        db,
        session.id,
        turnId,
        requester.id,
        await buildMessage(
          client,
          lookup,
          payload,
          requester,
          session.meta,
          language,
        ),
      );
      await db
        .update(schema.agentSession)
        .set({
          meta: sql`coalesce(${schema.agentSession.meta}, '{}'::jsonb) || ${JSON.stringify({ lastTs: payload.ts })}::jsonb`,
        })
        .where(eq(schema.agentSession.id, session.id));
    }
    const attachments = await collectAttachments(client, lookup, payload);
    const attempt = `${turnId}:${payload.retry ?? 0}`;
    const writer = new StreamWriter(db, client, job, attempt, {
      channel: payload.channel,
      thread_ts: payload.root,
      user: payload.user,
      team: payload.team,
    });
    const result = await runAgentTurn({
      runtime: { ...runtime, extractor: deps.extractor },
      model: deps.model,
      sessionId: session.id,
      turnId,
      requester,
      language,
      via: "slack",
      request: await requestText(lookup, payload),
      authorizer: deps.authorizer,
      extractionWait: deps.extractionWait,
      appUrl: config.appUrl,
      attachments,
      signal: controller.signal,
      onProgress: (update) => writer.progress(update),
    }).catch(async (error: unknown) => {
      // A newer run of this session took over: it answers, this one stops.
      if (error instanceof Superseded) throw new RetryLater(30);
      if (
        error instanceof OpError &&
        error.code === "area_disabled" &&
        !(await isAreaOn(db, "slack"))
      )
        throw new RetryLater(3);
      throw error;
    });
    // Extractions still running: a durable job delivers their cards once,
    // stored before this turn's job can complete.
    if (result.pending.length)
      await db
        .insert(schema.slackJob)
        .values(
          result.pending.map((sourceId) => ({
            id: `${payload.team}:extracted:${sourceId}`,
            payload: {
              kind: "extracted",
              team: payload.team,
              channel: payload.channel,
              root: payload.root,
              sessionId: session.id,
              requesterId: requester.id,
              sourceId,
            } satisfies ExtractedPayload,
          })),
        )
        .onConflictDoNothing();
    await requireSlackDelivery(db);
    const answer = linkTasks(result.answer, config);
    const final = {
      channel: payload.channel,
      text: plainText(answer),
      blocks: answerBlocks(result.answer, result.cards, config, language),
    };
    const finishReply = async (ts: string) => {
      await requireSlackDelivery(db);
      // Slack retains task cards after stopStream. Replace the stopped message
      // in place, keeping its thread, reply timestamp and delivery marker.
      await client.update({ ...final, ts });
      await recordSlackReply(db, job);
      return true;
    };
    // An earlier attempt may already have delivered this answer.
    const earlier = await deliveredBefore(db, client, payload, turnId);
    if (earlier) return await finishReply(earlier);
    if (writer.ts) {
      const stopKey = `stop:${attempt}`;
      const streamTs = writer.ts;
      let stopped = false;
      try {
        await once(db, stopKey, payload.channel, async () => {
          await writer.finish(answer, stopKey);
          return streamTs;
        });
        stopped = true;
      } catch (error) {
        const ended =
          error instanceof SlackApiError &&
          ["message_not_in_streaming_state", "message_not_found"].includes(
            error.code,
          );
        // Timeouts and 5xx: retry the same stop.
        if (!ended) throw error;
        if (await delivered(client, payload, streamTs, stopKey)) {
          await db
            .update(schema.slackPost)
            .set({ ts: streamTs })
            .where(eq(schema.slackPost.key, stopKey));
          stopped = true;
        }
      }
      if (stopped) return await finishReply(streamTs);
    }
    await requireSlackDelivery(db);
    await postOnce(db, client, `answer:${turnId}`, {
      ...final,
      thread_ts: payload.root,
    });
    await recordSlackReply(db, job);
    await client
      .setStatus(payload.channel, payload.root, "active")
      .catch(() => undefined);
    return true;
  } finally {
    aborts.delete(`${key}|${turnId}`);
    await unlock(db, session.id, job.id);
  }
}

/**
 * Whether a stream of an earlier attempt of this turn carries its final
 * marker. Stream and stop references live in the outbox, which survives
 * retries; a failed read throws and is retried, never taken as "no".
 */
async function deliveredBefore(
  db: Db,
  client: SlackClient,
  payload: TurnPayload,
  turnId: string,
) {
  for (let earlier = 0; earlier < (payload.retry ?? 0); earlier++) {
    const attempt = `${turnId}:${earlier}`;
    const rows = await db
      .select()
      .from(schema.slackPost)
      .where(
        inArray(schema.slackPost.key, [`stream:${attempt}`, `stop:${attempt}`]),
      );
    const stop = rows.find((row) => row.key === `stop:${attempt}`);
    const stream = rows.find((row) => row.key === `stream:${attempt}`);
    if (stop?.ts && stop.ts !== "done") return stop.ts;
    if (stop?.ts && stream?.ts) return stream.ts;
    if (
      stream?.ts &&
      (await delivered(client, payload, stream.ts, `stop:${attempt}`))
    ) {
      await db
        .insert(schema.slackPost)
        .values({
          key: `stop:${attempt}`,
          channel: payload.channel,
          ts: stream.ts,
        })
        .onConflictDoUpdate({
          target: schema.slackPost.key,
          set: { ts: stream.ts },
        });
      return stream.ts;
    }
  }
}

/** Whether the streamed message carries the final payload's own marker. */
async function delivered(
  client: SlackClient,
  payload: TurnPayload,
  ts: string,
  key: string,
) {
  const thread = await client.thread(payload.channel, payload.root, true);
  const message = thread.find((item) => item.ts === ts);
  return message?.metadata?.event_payload?.key === key;
}

async function acknowledge(client: SlackClient, payload: TurnPayload) {
  try {
    await client.setStatus(payload.channel, payload.root, "processing");
  } catch {
    await client
      .react(payload.channel, payload.ts, "eyes")
      .catch(() => undefined);
  }
}

/**
 * Exactly what the requester typed. A mention becomes the Zack handle of the
 * mapped person, resolved by code; Slack display names and channel names,
 * which other people control, never appear. This text is what authorises.
 */
async function requestText(lookup: Lookup, payload: TurnPayload) {
  const handles = new Map<string, string>();
  for (const [, id] of payload.text.matchAll(/<@([A-Z0-9]+)/g)) {
    if (handles.has(id) || id === payload.botUser) continue;
    const { actor } = await lookup(id).catch(() => ({ actor: undefined }));
    // Someone outside Zack stays unresolved; the marker never matches a handle.
    handles.set(id, actor ? `@${actor.handle}` : unresolvedMention);
  }
  // A blank only where a token touches other text ("für<@U1>", "<link>—fertig"),
  // so it keeps its edges; whitespace the person typed stays as it is.
  const apart = (token: string, at: number, whole: string) =>
    `${at > 0 && /\S/.test(whole[at - 1]) ? " " : ""}${token}${
      /\S/.test(whole[at + token.length] ?? " ") ? " " : ""
    }`;
  const text = readable(
    payload.text
      .replace(/<#[A-Z0-9]+(?:\|[^>]*)?>/g, "#kanal")
      .replace(/<@[A-Z0-9]+(?:\|[^>]*)?>/g, apart)
      // A link names a task by where it leads, never by its label.
      .replace(
        /<(https?:[^>|]+)\|[^>]*z-\d[^>]*>/gi,
        (token, url: string, at: number, whole: string) =>
          apart(token, at, whole).replace(token, () => `<${url}>`),
      ),
    handles,
    payload.botUser,
  );
  if (text) return text;
  // The request the model and the authoriser read, never shown to a person.
  return payload.files?.length
    ? "Mach aus dem Anhang Aufgaben." // i18n-ignore
    : "Was steht für mich an?"; // i18n-ignore
}

type Lookup = ReturnType<typeof createUserLookup>;

async function readThread(client: SlackClient, payload: TurnPayload) {
  if (payload.root === payload.ts) return [];
  try {
    return await client.thread(payload.channel, payload.root);
  } catch (error) {
    if (
      error instanceof SlackApiError &&
      [
        "not_in_channel",
        "missing_scope",
        "not_allowed_token_type",
        "thread_not_found",
      ].includes(error.code)
    ) {
      const root = await client
        .rootMessage(payload.channel, payload.root)
        .catch((failure: unknown) => {
          if (
            failure instanceof SlackApiError &&
            ["not_in_channel", "missing_scope", "channel_not_found"].includes(
              failure.code,
            )
          )
            return undefined;
          throw failure;
        });
      return root ? [root] : [];
    }
    throw error;
  }
}

function human(message: SlackMessage, botUser?: string) {
  return (
    !message.bot_id &&
    (!message.subtype || message.subtype === "file_share") &&
    message.user &&
    message.user !== botUser
  );
}

async function labelsFor(lookup: Lookup, messages: SlackMessage[]) {
  const ids = [
    ...new Set(
      messages.flatMap((message) => [
        ...(message.user ? [message.user] : []),
        ...[...(message.text ?? "").matchAll(/<@([A-Z0-9]+)/g)].map(
          (match) => match[1],
        ),
      ]),
    ),
  ].slice(0, 30);
  const labels = new Map<string, string>();
  await Promise.all(
    ids.map(async (id) => {
      const { name, actor } = await lookup(id).catch(() => ({
        name: id,
        actor: undefined,
      }));
      labels.set(id, actor ? `${actor.name} (@${actor.handle})` : name);
    }),
  );
  return labels;
}

function format(
  messages: SlackMessage[],
  labels: Map<string, string>,
  botUser?: string,
) {
  return messages
    .map((message) => {
      const time = new Date(Number(message.ts) * 1000).toLocaleTimeString(
        "de-DE",
        {
          hour: "2-digit",
          minute: "2-digit",
          timeZone: process.env.ZACK_TZ ?? "Europe/Berlin",
        },
      );
      const files = message.files?.length
        ? ` [Datei: ${message.files.map((file) => file.title || file.name).join(", ")}]`
        : "";
      return `[${time}] ${labels.get(message.user ?? "") ?? "Jemand"}: ${readable(message.text ?? "", labels, botUser)}${files}`;
    })
    .join("\n");
}

async function buildMessage(
  client: SlackClient,
  lookup: Lookup,
  payload: TurnPayload,
  requester: Actor,
  meta: Record<string, unknown> | null,
  language: Language,
) {
  const messages = await readThread(client, payload);
  const ownPosts = messages.filter(
    (message) =>
      payload.botUser &&
      message.user === payload.botUser &&
      Number(message.ts) < Number(payload.ts),
  );
  const ownRoot = ownPosts.find((message) => message.ts === payload.root);
  const thread = messages.filter(
    (message) => human(message, payload.botUser) && message.ts !== payload.ts,
  );
  const lastTs = typeof meta?.lastTs === "string" ? meta.lastTs : "0";
  const fresh = thread.filter(
    (message) =>
      Number(message.ts) > Number(lastTs) &&
      Number(message.ts) < Number(payload.ts),
  );
  const labels = await labelsFor(lookup, fresh);
  let text = format(fresh, labels, payload.botUser);
  if (text.length > 12_000) text = `…\n${text.slice(-12_000)}`;
  const recentBot = ownPosts
    .filter(
      (message) => message !== ownRoot && Number(message.ts) > Number(lastTs),
    )
    .slice(-2);
  const botContext = [...(ownRoot ? [ownRoot] : []), ...recentBot].map(
    (message) => {
      const sections =
        message.blocks?.flatMap((block) => {
          const value = block.text as { text?: unknown } | undefined;
          return typeof value?.text === "string" ? [value.text] : [];
        }) ?? [];
      const post = sections.join("\n") || message.text || "";
      return post ? `Zack: ${post.slice(0, 4_000)}` : "";
    },
  );
  text = [...botContext, text].filter(Boolean).join("\n");
  const attachments = await collectAttachments(client, lookup, payload);
  return composeUserMessage({
    requester,
    language,
    now: new Date(),
    // What the model is told about the place; agent-facing, not shown.
    place:
      payload.channelType === "im"
        ? "Direktnachricht an Zack in Slack" // i18n-ignore
        : "Slack-Thread in einem Kanal; andere lesen mit", // i18n-ignore
    request: await requestText(lookup, payload),
    thread: text,
    attachments,
  });
}

const attachmentCache = new WeakMap<TurnPayload, Promise<AgentAttachment[]>>();
function collectAttachments(
  client: SlackClient,
  lookup: Lookup,
  payload: TurnPayload,
) {
  let pending = attachmentCache.get(payload);
  if (!pending) {
    pending = (async () => {
      const thread = (await readThread(client, payload)).filter((message) =>
        human(message, payload.botUser),
      );
      const attachments: AgentAttachment[] = [];
      if (thread.length >= 2) {
        const labels = await labelsFor(lookup, thread);
        attachments.push({
          id: "thread",
          kind: "thread",
          title: "Dieser Slack-Thread", // i18n-ignore: an attachment the model reads
          text: format(thread, labels, payload.botUser).slice(0, 200_000),
          occurredAt: new Date(Number(payload.root) * 1000).toISOString(),
        });
      }
      const files = new Map<string, SlackFile>();
      for (const file of [
        ...(payload.files ?? []),
        ...thread.flatMap((message) => message.files ?? []),
      ])
        if (!files.has(file.id)) files.set(file.id, file);
      for (const file of [...files.values()].slice(0, 3)) {
        const attachment = await fileAttachment(client, file).catch(
          () => undefined,
        );
        if (attachment) attachments.push(attachment);
      }
      return attachments;
    })();
    attachmentCache.set(payload, pending);
  }
  return pending;
}

/** The visible failure: one message with a retry button, posted once per attempt. */
export async function failTurn(
  runtime: Runtime,
  config: SlackConfig,
  job: Job,
  payload: TurnPayload,
) {
  const client = slackClient(config);
  // The failure answers the person whose turn it was.
  const language = await languageOfSlackUser(runtime.db, payload.user);
  const streamTs = job.state?.streamTs;
  if (typeof streamTs === "string")
    await client
      .stopStream({
        channel: payload.channel,
        ts: streamTs,
        chunks: [
          { type: "markdown_text", text: t(language, "serverSlack.cancelled") },
        ],
      })
      .catch(() => undefined);
  const attempt = payload.retry ?? 0;
  await postOnce(runtime.db, client, `fail:${job.id}:${attempt}`, {
    channel: payload.channel,
    thread_ts: payload.root,
    text: t(language, "serverSlack.failed"),
    blocks: retryBlocks(job.id, attempt, language),
  });
  await client
    .setStatus(payload.channel, payload.root, "active")
    .catch(() => undefined);
}

export type ExtractedPayload = {
  kind: "extracted";
  team: string;
  channel: string;
  root: string;
  sessionId: string;
  requesterId: string;
  sourceId: string;
  /** Retry round, bound into the retry button. */
  round?: number;
  /**
   * Set when delivery gave up: the job only posts a notice with a retry. Its
   * words come from the catalogue when posted (older jobs hold a sentence).
   */
  notice?: string;
};

/** The thread hears that late results could not be delivered, with a retry. */
export async function failExtracted(
  runtime: Runtime,
  config: SlackConfig,
  payload: ExtractedPayload,
  reason: "undelivered" | "failed",
) {
  const round = payload.round ?? 0;
  const language = await slackLanguage(runtime.db, payload.requesterId);
  const text = t(
    language,
    reason === "failed"
      ? "serverSlack.analysisFailed"
      : "serverSlack.draftsUndelivered",
  );
  await postOnce(
    runtime.db,
    slackClient(config),
    `extracted:${payload.sourceId}:${round}:failed`,
    {
      channel: payload.channel,
      thread_ts: payload.root,
      text,
      blocks: sourceRetryBlocks(text, payload.sourceId, round, language),
    },
  );
}

/** Late extraction results: the source's cards, posted once into the thread. */
export async function runExtracted(
  runtime: Runtime,
  config: SlackConfig,
  payload: ExtractedPayload,
) {
  const { db } = runtime;
  if (payload.notice) {
    await failExtracted(runtime, config, payload, "undelivered");
    return true;
  }
  // Late results answer the person who asked for them.
  const language = await slackLanguage(db, payload.requesterId);
  const [source] = await db
    .select({
      status: schema.source.status,
      // Measured from the current attempt's start: a retry starts the clock anew.
      stale: sql<boolean>`coalesce((${schema.source.meta}->>'processingStartedAt')::timestamptz, ${schema.source.createdAt}) < now() - interval '30 minutes'`,
    })
    .from(schema.source)
    .where(eq(schema.source.id, payload.sourceId));
  if (!source) return true;
  if (source.status === "processing") {
    // Extraction gives up on its own; after half an hour, say so in the thread.
    if (source.stale) {
      await postOnce(
        db,
        slackClient(config),
        `extracted:${payload.sourceId}:${payload.round ?? 0}:stale`,
        {
          channel: payload.channel,
          thread_ts: payload.root,
          text: t(language, "serverSlack.analysisStuck"),
        },
      );
      return true;
    }
    throw new RetryLater(10);
  }
  const client = slackClient(config);
  // One key for a source's cards across retry rounds: a retry first finds
  // cards an earlier round did post, instead of posting them again.
  const key = `extracted:${payload.sourceId}`;
  const target = { channel: payload.channel, thread_ts: payload.root };
  if (source.status === "failed") {
    await failExtracted(runtime, config, payload, "failed");
    return true;
  }
  const cards = await sourceCards(db, payload, language);
  const text = t(
    language,
    cards.length ? "serverSlack.analysisDone" : "serverSlack.analysisNone",
  );
  await postOnce(db, client, key, {
    ...target,
    text,
    blocks: [
      { type: "markdown", text },
      ...cardBlocks(cards, config, language),
    ],
  });
  return true;
}
