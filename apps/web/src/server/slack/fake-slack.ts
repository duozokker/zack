import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";

// An in-memory stand-in for the Slack Web API, used by tests and the local replay.
// It implements only the methods Zack calls, with Slack's response shapes.

export type FakeUser = {
  email?: string;
  name: string;
  team?: string;
  deleted?: boolean;
  bot?: boolean;
};
export type FakeMessage = {
  ts: string;
  thread_ts?: string;
  user?: string;
  bot_id?: string;
  text?: string;
  blocks?: unknown[];
  files?: unknown[];
  metadata?: { event_type?: string; event_payload?: Record<string, unknown> };
  streaming?: boolean;
  chunks?: unknown[];
};
export type FakeCall = { method: string; args: Record<string, unknown> };

export async function startFakeSlack(options: {
  token: string;
  team: string;
  users: Record<string, FakeUser>;
  port?: number;
}) {
  const calls: FakeCall[] = [];
  const channels = new Map<string, FakeMessage[]>();
  const files = new Map<
    string,
    { content: string; file: Record<string, unknown> }
  >();
  const canvases = new Map<string, string>();
  const conversations = new Map<string, Record<string, unknown>>();
  const errors: { method: string; error: string }[] = [];
  const failures: { method: string; status: number; retryAfter: number }[] = [];
  const responses: { id: string; body: Record<string, unknown> }[] = [];
  const stalls: { method: string; ms: number }[] = [];
  const lost: string[] = [];
  let clock = Math.floor(Date.now() / 1000);
  let counter = 0;
  const nextTs = () => `${clock}.${String(++counter).padStart(6, "0")}`;
  const list = (channel: string) => {
    let messages = channels.get(channel);
    if (!messages) {
      messages = [];
      channels.set(channel, messages);
    }
    return messages;
  };
  const dm = (channel: string) =>
    channel.startsWith("U") ? `D${channel.slice(1)}` : channel;
  const userObject = (id: string) => {
    const user = options.users[id];
    return user
      ? {
          id,
          team_id: user.team ?? options.team,
          deleted: !!user.deleted,
          is_bot: !!user.bot,
          real_name: user.name,
          profile: { real_name: user.name, email: user.email },
        }
      : undefined;
  };
  let server: Server;
  let base = "";

  async function handle(method: string, args: Record<string, unknown>) {
    switch (method) {
      case "auth.test":
        return { user_id: "UZACK", team_id: options.team };
      case "users.info": {
        const user = userObject(String(args.user));
        return user ? { user } : { ok: false, error: "user_not_found" };
      }
      case "users.lookupByEmail": {
        const id = Object.keys(options.users).find(
          (key) => options.users[key].email === args.email,
        );
        return id
          ? { user: userObject(id) }
          : { ok: false, error: "users_not_found" };
      }
      case "conversations.replies": {
        const root = String(args.ts);
        return {
          messages: list(String(args.channel)).filter(
            (message) => message.ts === root || message.thread_ts === root,
          ),
        };
      }
      case "conversations.open":
        return { channel: { id: dm(String(args.users)) } };
      case "conversations.history":
        // Like Slack: a user id is not a conversation.
        if (String(args.channel).startsWith("U"))
          return { ok: false, error: "channel_not_found" };
        return {
          messages: list(String(args.channel)).filter(
            (message) =>
              (!message.thread_ts || message.thread_ts === message.ts) &&
              (args.oldest !== args.latest ||
                !args.latest ||
                message.ts === args.latest),
          ),
        };
      case "chat.postMessage": {
        const channel = dm(String(args.channel));
        const message: FakeMessage = {
          ts: nextTs(),
          thread_ts: args.thread_ts as string | undefined,
          user: "UZACK",
          bot_id: "BZACK",
          text: String(args.text ?? ""),
          blocks: args.blocks as unknown[] | undefined,
          metadata: args.metadata as FakeMessage["metadata"],
        };
        list(channel).push(message);
        return { ts: message.ts, channel };
      }
      case "chat.update": {
        const message = list(String(args.channel)).find(
          (item) => item.ts === args.ts,
        );
        if (!message) return { ok: false, error: "message_not_found" };
        message.text = String(args.text ?? message.text);
        if (Array.isArray(args.blocks)) {
          message.blocks = args.blocks;
          message.chunks = undefined;
        }
        return { ts: message.ts };
      }
      case "chat.startStream": {
        const message: FakeMessage = {
          ts: nextTs(),
          thread_ts: args.thread_ts as string,
          user: "UZACK",
          bot_id: "BZACK",
          streaming: true,
          chunks: [...((args.chunks as unknown[]) ?? [])],
        };
        list(String(args.channel)).push(message);
        return { ts: message.ts };
      }
      case "chat.appendStream":
      case "chat.stopStream": {
        const message = list(String(args.channel)).find(
          (item) => item.ts === args.ts,
        );
        if (!message?.streaming)
          return { ok: false, error: "message_not_in_streaming_state" };
        message.chunks?.push(...((args.chunks as unknown[]) ?? []));
        if (method === "chat.stopStream") {
          message.streaming = false;
          message.blocks = args.blocks as unknown[] | undefined;
          message.metadata = args.metadata as FakeMessage["metadata"];
          message.text = (message.chunks ?? [])
            .flatMap((chunk) =>
              (chunk as { type: string }).type === "markdown_text"
                ? [(chunk as { text: string }).text]
                : [],
            )
            .join("");
        }
        return {};
      }
      case "files.info": {
        const file = files.get(String(args.file));
        return file
          ? { file: file.file }
          : { ok: false, error: "file_not_found" };
      }
      case "canvases.getContent": {
        const content = canvases.get(String(args.canvas_id));
        return content === undefined
          ? { ok: false, error: "canvas_not_found" }
          : { content };
      }
      case "conversations.info": {
        const channel = conversations.get(String(args.channel));
        return channel
          ? { channel: { id: args.channel, ...channel } }
          : { ok: false, error: "channel_not_found" };
      }
      case "chat.getPermalink":
        return {
          permalink: `https://slack.example.test/archives/${args.channel}/p${String(args.message_ts).replace(".", "")}`,
        };
      case "chat.postEphemeral":
      case "agents.sessions.setStatus":
      case "reactions.add":
      case "chat.unfurl":
      case "views.publish":
      case "views.open":
        return {};
      default:
        return { ok: false, error: "unknown_method" };
    }
  }

  server = createServer(async (request, response) => {
    const url = new URL(request.url ?? "/", "http://127.0.0.1");
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk as Buffer);
    const raw = Buffer.concat(chunks).toString("utf8");
    const send = (status: number, body: unknown, headers = {}) => {
      response.writeHead(status, {
        "content-type": "application/json",
        ...headers,
      });
      response.end(JSON.stringify(body));
    };
    if (url.pathname.startsWith("/response/")) {
      responses.push({
        id: url.pathname.slice(10),
        body: JSON.parse(raw || "{}"),
      });
      return send(200, { ok: true });
    }
    if (request.headers.authorization !== `Bearer ${options.token}`)
      return send(401, { ok: false, error: "invalid_auth" });
    if (url.pathname.startsWith("/files/")) {
      const file = files.get(url.pathname.slice(7));
      if (!file) return send(404, {});
      response.writeHead(200, { "content-type": "text/plain" });
      return response.end(file.content);
    }
    const method = url.pathname.replace(/^\/api\//, "");
    const args =
      request.method === "GET"
        ? Object.fromEntries(url.searchParams)
        : raw
          ? JSON.parse(raw)
          : {};
    calls.push({ method, args });
    const failure = failures.findIndex((item) => item.method === method);
    if (failure >= 0) {
      const [item] = failures.splice(failure, 1);
      return send(
        item.status,
        { ok: false, error: "ratelimited" },
        { "retry-after": String(item.retryAfter) },
      );
    }
    const errored = errors.findIndex((item) => item.method === method);
    if (errored >= 0) {
      const [item] = errors.splice(errored, 1);
      return send(200, { ok: false, error: item.error });
    }
    const stall = stalls.findIndex((item) => item.method === method);
    if (stall >= 0) {
      const [item] = stalls.splice(stall, 1);
      await new Promise((resolve) => setTimeout(resolve, item.ms));
      // The caller is gone after a stall (crash proof): do not apply the call.
      if (request.socket.destroyed) return;
    }
    const result = (await handle(method, args)) as Record<string, unknown>;
    const gone = lost.indexOf(method);
    if (gone >= 0) {
      // Applied, but the caller never hears back (crash or timeout).
      lost.splice(gone, 1);
      return send(500, { ok: false, error: "internal_error" });
    }
    send(200, { ok: true, ...result });
  });
  await new Promise<void>((resolve) =>
    server.listen(options.port ?? 0, "127.0.0.1", resolve),
  );
  const { port } = server.address() as AddressInfo;
  base = `http://127.0.0.1:${port}`;

  return {
    url: `${base}/api`,
    origin: base,
    calls,
    responses,
    channels,
    /** Adds a human message and returns its ts. */
    say(
      channel: string,
      user: string,
      text: string,
      thread_ts?: string,
      extra: Partial<FakeMessage> = {},
    ) {
      const message = { ts: nextTs(), user, text, thread_ts, ...extra };
      list(channel).push(message);
      return message.ts;
    },
    addFile(id: string, content: string, file: Record<string, unknown>) {
      const entry = {
        content,
        file: {
          id,
          url_private_download: `${base}/files/${id}`,
          ...file,
        },
      };
      files.set(id, entry);
      return entry.file;
    },
    /** A canvas Zack may read (AI huddle notes). */
    addCanvas(id: string, markdown: string) {
      canvases.set(id, markdown);
    },
    addConversation(id: string, info: Record<string, unknown>) {
      conversations.set(id, info);
    },
    /** The next call of a method answers with a Slack error (e.g. missing_scope). */
    errorOnce(method: string, error: string) {
      errors.push({ method, error });
    },
    failOnce(method: string, status = 429, retryAfter = 1) {
      failures.push({ method, status, retryAfter });
    },
    /** Holds the next call of a method, so a test can kill the caller meanwhile. */
    stallOnce(method: string, ms: number) {
      stalls.push({ method, ms });
    },
    /** Applies the next call of a method, then answers with a 500. */
    loseReplyOnce(method: string) {
      lost.push(method);
    },
    called(method: string) {
      return calls.filter((call) => call.method === method);
    },
    messages(channel: string) {
      return list(dm(channel));
    },
    /** Bot messages in a thread or DM, including streamed ones. */
    replies(channel: string, thread?: string) {
      return list(dm(channel)).filter(
        (message) =>
          message.bot_id && (!thread || message.thread_ts === thread),
      );
    },
    tick(seconds = 1) {
      clock += seconds;
    },
    close() {
      return new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}

export type FakeSlack = Awaited<ReturnType<typeof startFakeSlack>>;
