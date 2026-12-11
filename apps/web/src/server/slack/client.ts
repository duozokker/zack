import type { SlackConfig } from "./config";

export type SlackFile = {
  id: string;
  name?: string;
  title?: string;
  mimetype?: string;
  filetype?: string;
  size?: number;
  url_private_download?: string;
  url_private?: string;
  vtt?: string;
  huddle_transcript_file_id?: string;
  transcription?: {
    status?: string;
    preview?: { content?: string; has_more?: boolean };
  };
};
export type SlackMessage = {
  user?: string;
  type?: string;
  subtype?: string;
  bot_id?: string;
  ts: string;
  thread_ts?: string;
  text?: string;
  files?: SlackFile[];
  blocks?: Block[];
  metadata?: { event_type?: string; event_payload?: Record<string, unknown> };
};
export type SlackUser = {
  id: string;
  team_id?: string;
  deleted?: boolean;
  is_bot?: boolean;
  is_stranger?: boolean;
  real_name?: string;
  profile?: { real_name?: string; display_name?: string; email?: string };
};
export type Block = Record<string, unknown>;
export type StreamChunk =
  | { type: "markdown_text"; text: string }
  | {
      type: "task_update";
      id: string;
      title: string;
      status: "pending" | "in_progress" | "complete" | "error";
      details?: string;
      output?: string;
    };

export class SlackApiError extends Error {
  constructor(
    readonly code: string,
    readonly retryAfter = 0,
  ) {
    super(`Slack Web API request failed: ${code}.`); // i18n-ignore
  }
}

// Read methods take query parameters; everything else is a JSON POST.
const readMethods = new Set([
  "users.info",
  "users.lookupByEmail",
  "conversations.replies",
  "conversations.history",
  "conversations.info",
  "auth.test",
]);

export function slackClient(config: SlackConfig) {
  const base = `${config.baseUrl.replace(/\/$/, "")}/`;
  async function call<Result>(
    method: string,
    args: Record<string, unknown> = {},
  ) {
    const url = new URL(method, base);
    const read = readMethods.has(method);
    if (read)
      url.search = new URLSearchParams(
        Object.entries(args).map(([key, value]) => [key, String(value)]),
      ).toString();
    const response = await fetch(url, {
      method: read ? "GET" : "POST",
      headers: {
        // i18n-ignore
        Authorization: `Bearer ${config.token}`,
        ...(read ? {} : { "content-type": "application/json; charset=utf-8" }),
      },
      body: read ? undefined : JSON.stringify(args),
      signal: AbortSignal.timeout(8_000),
      redirect: "error",
    });
    if (response.status === 429)
      throw new SlackApiError(
        "ratelimited",
        Number(response.headers.get("retry-after")) || 30,
      );
    if (!response.ok) throw new SlackApiError(`http_${response.status}`);
    const result = (await response.json()) as Result & {
      ok: boolean;
      error?: string;
    };
    if (!result.ok) throw new SlackApiError(result.error ?? "unknown_error");
    return result;
  }

  let botUser: Promise<string> | undefined;
  return {
    call,
    async user(id: string) {
      return (await call<{ user: SlackUser }>("users.info", { user: id })).user;
    },
    async userByEmail(email: string) {
      return (await call<{ user: SlackUser }>("users.lookupByEmail", { email }))
        .user;
    },
    botUserId() {
      botUser ??= call<{ user_id: string }>("auth.test").then(
        (result) => result.user_id,
      );
      botUser.catch(() => {
        botUser = undefined;
      });
      return botUser;
    },
    async thread(channel: string, ts: string, metadata = false) {
      const messages: SlackMessage[] = [];
      let cursor = "";
      for (let page = 0; page < 5; page++) {
        const response = await call<{
          messages: SlackMessage[];
          response_metadata?: { next_cursor?: string };
        }>("conversations.replies", {
          channel,
          ts,
          limit: "200",
          ...(metadata ? { include_all_metadata: "true" } : {}),
          ...(cursor ? { cursor } : {}),
        });
        messages.push(...response.messages);
        cursor = response.response_metadata?.next_cursor ?? "";
        if (
          !cursor ||
          messages.reduce(
            (total, message) => total + (message.text?.length ?? 0),
            0,
          ) >= 200_000
        )
          break;
      }
      return messages;
    },
    /** The DM channel (D…) with a user; posting and recovery both use it. */
    async openDm(user: string) {
      return (
        await call<{ channel: { id: string } }>("conversations.open", {
          users: user,
        })
      ).channel.id;
    },
    async rootMessage(channel: string, ts: string) {
      const { messages } = await call<{ messages: SlackMessage[] }>(
        "conversations.history",
        { channel, oldest: ts, latest: ts, inclusive: "true", limit: "1" },
      );
      return messages.find((message) => message.ts === ts);
    },
    async history(channel: string, oldest: string) {
      return (
        await call<{ messages: SlackMessage[] }>("conversations.history", {
          channel,
          oldest,
          limit: "100",
          include_all_metadata: "true",
        })
      ).messages;
    },
    async post(args: {
      channel: string;
      thread_ts?: string;
      text: string;
      blocks?: Block[];
      metadata?: Record<string, unknown>;
    }) {
      return (
        await call<{ ts: string; channel: string }>("chat.postMessage", {
          unfurl_links: false,
          unfurl_media: false,
          ...args,
        })
      ).ts;
    },
    async update(args: {
      channel: string;
      ts: string;
      text: string;
      blocks?: Block[];
    }) {
      await call("chat.update", args);
    },
    async ephemeral(args: {
      channel: string;
      user: string;
      text: string;
      thread_ts?: string;
      blocks?: Block[];
    }) {
      await call("chat.postEphemeral", args);
    },
    async setStatus(
      channel: string,
      threadTs: string,
      status: "processing" | "active",
    ) {
      await call("agents.sessions.setStatus", {
        channel_id: channel,
        thread_ts: threadTs,
        status,
      });
    },
    async react(channel: string, ts: string, name: string) {
      await call("reactions.add", { channel, timestamp: ts, name });
    },
    async startStream(args: {
      channel: string;
      thread_ts: string;
      recipient_user_id: string;
      recipient_team_id: string;
      chunks: StreamChunk[];
    }) {
      return (
        await call<{ ts: string }>("chat.startStream", {
          ...args,
          task_display_mode: "timeline",
        })
      ).ts;
    },
    async appendStream(channel: string, ts: string, chunks: StreamChunk[]) {
      await call("chat.appendStream", { channel, ts, chunks });
    },
    async stopStream(args: {
      channel: string;
      ts: string;
      chunks?: StreamChunk[];
      markdown_text?: string;
      blocks?: Block[];
      metadata?: Record<string, unknown>;
    }) {
      await call("chat.stopStream", args);
    },
    async unfurl(
      channel: string,
      ts: string,
      unfurls: Record<string, { blocks: Block[] }>,
    ) {
      await call("chat.unfurl", { channel, ts, unfurls });
    },
    async publishHome(user: string, blocks: Block[]) {
      await call("views.publish", {
        user_id: user,
        view: { type: "home", blocks },
      });
    },
    async openView(triggerId: string, view: Record<string, unknown>) {
      await call("views.open", { trigger_id: triggerId, view });
    },
    /** Downloads a private Slack file as text. The bot token only goes to Slack's own hosts. */
    async download(url: string, maxBytes = 1_000_000) {
      const target = new URL(url);
      const local = new URL(base);
      if (
        !(
          (target.protocol === "https:" &&
            target.hostname === "files.slack.com") ||
          target.origin === local.origin
        )
      )
        throw new SlackApiError("untrusted_file_host");
      const response = await fetch(target, {
        // i18n-ignore
        headers: { Authorization: `Bearer ${config.token}` },
        signal: AbortSignal.timeout(15_000),
        redirect: "error",
      });
      if (response.status === 429)
        throw new SlackApiError(
          "ratelimited",
          Number(response.headers.get("retry-after")) || 30,
        );
      if (!response.ok) throw new SlackApiError(`http_${response.status}`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      if (bytes.length > maxBytes) throw new SlackApiError("file_too_large");
      return new TextDecoder().decode(bytes);
    },
  };
}

export type SlackClient = ReturnType<typeof slackClient>;

export function escapeSlack(text: string) {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}
