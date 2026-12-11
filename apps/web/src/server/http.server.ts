import { isIP } from "node:net";
import { oauthProviderAuthServerMetadata } from "@better-auth/oauth-provider";
import { createMcpHandler } from "@modelcontextprotocol/server";
import {
  areaDisabled,
  authenticateToken,
  authenticateTokenRecord,
  browserOnly,
  type Envelope,
  type ErrorCode,
  getFile,
  invokeOp,
  invokeOpWithEvents,
  type LiveEvent,
  languageOfActor,
  manifest,
  maxFileSize,
  normalizeOpError,
  type OpContext,
  OpError,
  permits,
  readAreas,
  readBundledDoc,
  readSetupPage,
  readSlackManifest,
  requireAccess,
  skillBundle,
  skillSetBundle,
  storeFile,
  streamedEvent,
  visibleManifest,
  workspaceLanguage,
} from "@zack/core";
import { namespaceArea } from "@zack/core/area-definitions";
import { audioFormat } from "@zack/core/audio";
import { codeInput } from "@zack/core/code";
import {
  createZackMcp,
  groupedMcpManifest,
  groupedMcpUnavailable,
  zackVersion,
} from "@zack/core/mcp";
import {
  isPairingCode,
  pairingMinutes,
  pairingRelayFallback,
} from "@zack/core/pairing";
import { standingBlock, zackLine } from "@zack/core/rules";
import { parseStart, type Start } from "@zack/core/start";
import { type Language, resolveLanguage, t } from "@zack/i18n";
import { getSessionCookie } from "better-auth/cookies";
import { requestLanguage } from "../i18n/request";
import { buildCommit } from "../lib/build-info";
import { getAuth, handleAuth, sessionIdentity } from "./auth.server";
import { distributionVersion, installer } from "./cli.server";
import { createGrants } from "./grants.server";
import {
  bearerChallenge,
  connectedAgent,
  isApiToken,
  oauthActor,
} from "./oauth.server";
import { getRuntime } from "./runtime.server";

const status: Record<ErrorCode, number> = {
  unauthorized: 401,
  forbidden: 403,
  area_disabled: 403,
  not_found: 404,
  conflict: 409,
  validation: 422,
  internal: 500,
};
function json<T>(data: T, code = 200, events?: string[]) {
  return Response.json({ ok: true, data, events } satisfies Envelope<T>, {
    status: code,
    headers: { "cache-control": "no-store" },
  });
}
function failure(error: unknown) {
  const { code, message, hint, details } = normalizeOpError(error);
  if (code === "internal")
    console.error(
      "Zack request failed.",
      error instanceof Error ? error.name : "",
    );
  return Response.json(
    {
      ok: false,
      error: { code, message, hint, ...details },
    } satisfies Envelope<never>,
    {
      status: status[code],
      headers:
        code === "unauthorized"
          ? {
              "www-authenticate": bearerChallenge(publicUrl().origin),
              "cache-control": "no-store",
            }
          : { "cache-control": "no-store" },
    },
  );
}
async function run(action: () => Promise<Response>) {
  try {
    return await action();
  } catch (error) {
    return failure(error);
  }
}

function publicUrl() {
  const configured =
    process.env.BETTER_AUTH_URL ??
    (process.env.NODE_ENV === "development"
      ? "http://localhost:4310"
      : undefined);
  const url = configured && URL.parse(configured);
  if (
    !url ||
    !/^https?:\/\/[a-z0-9.:[\]-]+$/i.test(url.origin) ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash
  )
    // i18n-ignore: stable agent or HTTP protocol text
    throw new OpError("internal", "Invalid BETTER_AUTH_URL.");
  const host = url.hostname;
  const loopback =
    host === "localhost" ||
    host === "localhost." ||
    host === "[::1]" ||
    (isIP(host) === 4 && host.startsWith("127."));
  if (url.protocol === "http:" && !loopback)
    throw new OpError(
      "internal",
      // i18n-ignore: stable agent or HTTP protocol text
      "Invalid BETTER_AUTH_URL. A public origin requires HTTPS.",
    );
  return url;
}

export function install(_request: Request, type: "sh" | "ps1") {
  return run(async () => installer(publicUrl().origin, type));
}
async function context(
  request: Request,
  { bearerOnly = false, revalidate = false, readOnlyAuth = false } = {},
): Promise<OpContext> {
  const { db, bus } = await getRuntime();
  const header = request.headers.get("authorization");
  let actor: OpContext["actor"] | null = null;
  let revalidateCredential: OpContext["revalidateCredential"];
  let scopes: string[] | undefined;
  let connectionId: string | undefined;
  let currentScopes: OpContext["currentScopes"];
  let app = false;
  // OAuth tokens come as Bearer or DPoP (RFC 9449); zk_ tokens only as Bearer.
  const [, scheme, token] = /^(Bearer|DPoP) (\S+)$/i.exec(header ?? "") ?? [];
  const bearer = scheme?.toLowerCase() === "bearer";
  if (header) {
    if (token && bearer && isApiToken(token)) {
      revalidateCredential = (tx) => authenticateToken(tx, token, null);
      const record = await authenticateTokenRecord(
        db,
        token,
        readOnlyAuth ? null : undefined,
      );
      actor = record?.actor ?? null;
      // What counts as the signed-in app: a browser session (via "ui") or
      // the desktop app's own sign-in, the app session its email-code
      // verification returns (mintAppSession), used within the last 30 days
      // (a dry run is no use). An app session carries a personal token's
      // rights plus connection.pair, connection.request and
      // connection.decide (browserOnly), never on the MCP endpoints; a
      // browser authorization stays the browser's. A token a person created
      // and handed out, and every agent token, never get the three.
      app = !!record?.appSession && !bearerOnly;
    } else if (token && !isApiToken(token)) {
      const connected = await oauthActor(request, new Date(), !readOnlyAuth);
      if (connected) {
        actor = connected.actor;
        scopes = connected.scopes;
        connectionId = connected.connectionId;
        // A disconnect that lands before the write lock wins.
        revalidateCredential = async (tx) =>
          (await oauthActor(request, new Date(), false, tx))?.actor ?? null;
        currentScopes = async (tx) =>
          (await connectedAgent(tx, connected.connectionId))?.scopes ?? null;
      }
    }
  } else if (!bearerOnly) {
    const origin = request.headers.get("origin");
    if (origin && publicUrl().origin !== origin)
      // i18n-ignore: stable agent or HTTP protocol text
      throw new OpError("forbidden", "Origin is not allowed.");
    const identity = await sessionIdentity(
      request.headers,
      revalidate,
      readOnlyAuth,
    );
    actor = identity?.actor ?? null;
    revalidateCredential = identity?.revalidateCredential;
  }
  if (!actor && token && !isApiToken(token))
    throw new OpError(
      "unauthorized",
      // i18n-ignore: stable agent or HTTP protocol text
      "This agent is not connected to Zack (disconnected, expired or not yet approved).",
      // i18n-ignore: stable agent or HTTP protocol text
      "Run zack connect, or sign in again in your MCP client, and send your human the approval link.",
    );
  if (!actor)
    // i18n-ignore: stable agent or HTTP protocol text
    throw new OpError("unauthorized", "Sign in or supply a valid Zack token.");
  if (actor.disabledAt)
    // i18n-ignore: stable agent or HTTP protocol text
    throw new OpError("forbidden", "This actor is disabled.");
  const via = request.headers.get("x-zack-via");
  return {
    db,
    bus,
    actor,
    revalidateCredential,
    origin: process.env.BETTER_AUTH_URL ? publicUrl().origin : undefined,
    now: new Date(),
    clock: () => new Date(),
    signal: request.signal,
    revalidate: async () => {
      const current = await context(request, { bearerOnly, revalidate: true });
      if (current.actor.id !== actor.id)
        // i18n-ignore: stable agent or HTTP protocol text
        throw new OpError("unauthorized", "Sign in again.");
    },
    readonly: !!header && via === "mcp-readonly",
    app,
    scopes,
    connectionId,
    currentScopes,
    distributionVersion: distributionVersion(),
    cliVersion: request.headers.get("x-zack-cli-version") ?? undefined,
    harnessSession: request.headers.get("x-zack-session") ?? undefined,
    grants: await createGrants(request.headers, app ? actor.userId : null),
    via: bearerOnly
      ? "mcp"
      : !header
        ? "ui"
        : via === "mcp-readonly"
          ? "mcp"
          : via === "cli" || via === "mcp"
            ? via
            : "api",
  };
}

export async function boundedBody(request: Request, max: number) {
  const reader = request.body?.getReader();
  if (!reader) return Buffer.alloc(0);
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return Buffer.concat(chunks, size);
      size += value.byteLength;
      if (size > max) {
        void reader.cancel();
        throw new OpError(
          "validation",
          // i18n-ignore: stable agent or HTTP protocol text
          "Request body exceeds the allowed size.",
        );
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
}
const isGroupedBridge = (request: Request) =>
  ["mcp", "mcp-readonly"].includes(request.headers.get("x-zack-via") ?? "");

export function postOp(request: Request, name: string) {
  return run(async () => {
    if (["key.fetch", "key.reveal", "key.set", "key.import"].includes(name)) {
      // TLS can terminate at the edge; publicUrl validates HTTPS or local development.
      if (
        publicUrl().protocol !== "https:" &&
        !["localhost", "127.0.0.1", "[::1]"].includes(
          new URL(request.url).hostname,
        )
      )
        // i18n-ignore: stable agent or HTTP protocol text
        throw new OpError("forbidden", "Use HTTPS for private key transfers.");
    }
    const ctx = await context(request);
    if (isGroupedBridge(request)) {
      const area = namespaceArea(name);
      const areas = await readAreas(ctx.db);
      if (area && area !== "core" && !areas[area]) throw areaDisabled(area);
      const grouped = groupedMcpManifest(visibleManifest(manifest, areas));
      if (
        manifest.some((op) => op.name === name) &&
        !grouped.some((op) => op.name === name)
      )
        throw groupedMcpUnavailable(name);
    }
    if (
      !/^application\/json(?:\s*;|$)/i.test(
        request.headers.get("content-type") ?? "",
      )
    ) {
      // i18n-ignore: stable agent or HTTP protocol text
      throw new OpError("validation", "Send an application/json body.");
    }
    const body = await boundedBody(request, 10 * 1024 * 1024);
    let input: unknown;
    try {
      input = JSON.parse(body.toString("utf8"));
    } catch {
      // i18n-ignore: stable agent or HTTP protocol text
      throw new OpError("validation", "Invalid JSON.");
    }
    // Idempotent operations replay their first result for a repeated key.
    const idempotencyKey = request.headers.get("idempotency-key") ?? undefined;
    const forced = new URL(request.url).searchParams.get("lang");
    const browser = request.headers.get("accept-language");
    const readerLanguage =
      name === "inbox.list" &&
      (forced || browser) &&
      ctx.via !== "cli" &&
      ctx.via !== "mcp"
        ? resolveLanguage({
            forced,
            browser,
            own: ctx.actor.language,
            workspace: await workspaceLanguage(ctx.db),
          })
        : undefined;
    const { data, events } = await invokeOpWithEvents(
      { ...ctx, idempotencyKey, readerLanguage },
      name,
      input,
    );
    // Already-installed CLI runners expect the original session array until their first upgrade.
    const legacy =
      name === "session.list" && ctx.via === "cli" && !ctx.cliVersion;
    const response = json(
      legacy && data && typeof data === "object" && "sessions" in data
        ? data.sessions
        : data,
      200,
      events,
    );
    response.headers.set(
      "x-zack-version",
      distributionVersion() ?? zackVersion,
    );
    return response;
  });
}
export function getOps(request: Request) {
  return run(async () => {
    const ctx = await context(request);
    const { db } = ctx;
    const params = new URL(request.url).searchParams;
    const name = params.get("name");
    const prefix = params.get("prefix");
    const catalog = visibleManifest(manifest, await readAreas(db));
    const operations = (
      isGroupedBridge(request) ? groupedMcpManifest(catalog) : catalog
    ).filter(
      (op) =>
        (!name || op.name === name) &&
        (!prefix || op.name.startsWith(prefix)) &&
        permits(ctx.scopes, op) &&
        (ctx.via === "ui" || ctx.app || !browserOnly.has(op.name)),
    );
    const response = json(operations);
    response.headers.set(
      "x-zack-version",
      distributionVersion() ?? zackVersion,
    );
    return response;
  });
}
export function authRequest(request: Request) {
  return run(() =>
    handleAuth(
      request,
      async () => new Uint8Array(await boundedBody(request, 16 * 1024)),
    ),
  );
}
export function upload(request: Request) {
  return run(async () => {
    const ctx = await context(request);
    requireAccess(ctx, "file upload", "write");
    const type = request.headers.get("content-type") ?? "";
    if (!/^multipart\/form-data\s*;/i.test(type))
      throw new OpError(
        "validation",
        // i18n-ignore: stable agent or HTTP protocol text
        "Send a multipart file field named file.",
      );
    const body = await boundedBody(request, maxFileSize + 64 * 1024);
    const form = await new Response(new Uint8Array(body), {
      headers: { "content-type": type },
    })
      .formData()
      .catch(() => null);
    const file = form?.get("file");
    if (!(file instanceof File))
      throw new OpError(
        "validation",
        // i18n-ignore: stable agent or HTTP protocol text
        "Send a multipart file field named file.",
      );
    const metadata = await storeFile(ctx, {
      name: file.name,
      mime: file.type || "application/octet-stream",
      data: Buffer.from(await file.arrayBuffer()),
    });
    return json(metadata, 201);
  });
}
export function download(request: Request, id: string) {
  return run(async () => {
    const file = await getFile(await context(request), id);
    const audio = new URL(request.url).searchParams.has("play")
      ? audioFormat(file)
      : null;
    const headers = new Headers({
      "content-type": audio?.mime ?? "application/octet-stream",
      "content-disposition": `${audio ? "inline" : "attachment"}; filename*=UTF-8''${encodeURIComponent(file.name).replace(/['()*]/g, (c) => `%${c.charCodeAt(0).toString(16)}`)}`,
      "content-length": String(file.size),
      "x-content-type-options": "nosniff",
      "cache-control": "no-store",
    });
    const range = audio ? request.headers.get("range") : null;
    if (audio) {
      headers.set("accept-ranges", "bytes");
      headers.set("content-security-policy", "default-src 'none'; sandbox");
    }
    if (!range) return new Response(new Uint8Array(file.data), { headers });
    const match = /^bytes=(\d*)-(\d*)$/.exec(range);
    const start = match?.[1]
      ? Number(match[1])
      : Math.max(0, file.size - Number(match?.[2]));
    const end =
      match?.[1] && match[2]
        ? Math.min(file.size - 1, Number(match[2]))
        : file.size - 1;
    if (!match || start > end) {
      headers.set("content-range", `bytes */${file.size}`);
      headers.delete("content-length");
      return new Response(null, { status: 416, headers });
    }
    headers.set("content-range", `bytes ${start}-${end}/${file.size}`);
    headers.set("content-length", String(end - start + 1));
    return new Response(new Uint8Array(file.data.subarray(start, end + 1)), {
      status: 206,
      headers,
    });
  });
}
export function stream(request: Request) {
  return run(async () => {
    const ctx = await context(request);
    let cleanup = () => {};
    const encoder = new TextEncoder();
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        let closed = false;
        let checking = false;
        const send = (text: string) => {
          if (closed) return;
          if (
            controller.desiredSize !== null &&
            controller.desiredSize < -100
          ) {
            abort();
            return;
          }
          controller.enqueue(encoder.encode(text));
        };
        const pending: LiveEvent[] = [];
        const viewer = ctx.actor.ownerId ?? ctx.actor.id;
        function sendEvent(event: LiveEvent) {
          if (event.audience && !event.audience.includes(viewer)) return;
          send(`data: ${JSON.stringify(streamedEvent(event))}\n\n`);
        }
        async function revalidate() {
          if (checking || closed) return;
          checking = true;
          // Events committed during this check may contain another revocation.
          // Verify that batch separately before delivering any of its events.
          const verifiedThrough = pending.length;
          try {
            const current = await context(request, { revalidate: true });
            if (current.actor.id !== ctx.actor.id) return abort();
            if (verifiedThrough) {
              for (const event of pending.splice(0, verifiedThrough))
                sendEvent(event);
            } else if (!pending.length) send(": heartbeat\n\n");
          } catch {
            abort();
          } finally {
            checking = false;
            if (pending.length && !closed) void revalidate();
          }
        }
        const unsubscribe = ctx.bus?.subscribe((event) => {
          // Pins are personal: nobody else learns who pinned what.
          if (event.entity === "doc_pin" && event.actorId !== ctx.actor.id)
            return;
          if (checking || event.accessChanged) {
            if (pending.length >= 100) return abort();
            pending.push(event);
            void revalidate();
          } else sendEvent(event);
        });
        const timer = setInterval(revalidate, 15_000);
        timer.unref();
        function abort() {
          if (closed) return;
          cleanup();
          controller.close();
        }
        cleanup = () => {
          closed = true;
          clearInterval(timer);
          unsubscribe?.();
          request.signal.removeEventListener("abort", abort);
        };
        if (request.signal.aborted) abort();
        else {
          request.signal.addEventListener("abort", abort, { once: true });
          send(": connected\n\n");
        }
      },
      cancel() {
        cleanup();
      },
    });
    return new Response(body, {
      headers: {
        "content-type": "text/event-stream",
        "cache-control": "no-cache, no-transform",
        "x-accel-buffering": "no",
      },
    });
  });
}
export function health() {
  return run(async () => {
    await getRuntime();
    return json({
      status: "ok",
      meta: { version: zackVersion, commit: buildCommit },
    });
  });
}
const maxCodeRequest = 128 * 1024;
const version = () => distributionVersion() ?? zackVersion;

export function postCode(request: Request) {
  return run(async () => {
    if (
      !/^application\/json(?:\s*;|$)/i.test(
        request.headers.get("content-type") ?? "",
      )
    )
      // i18n-ignore: stable agent or HTTP protocol text
      throw new OpError("validation", "Send an application/json body.");
    const body = await boundedBody(request, maxCodeRequest);
    let input: unknown;
    try {
      input = JSON.parse(body.toString("utf8"));
    } catch {
      // i18n-ignore: stable agent or HTTP protocol text
      throw new OpError("validation", "Invalid JSON.");
    }
    const program = codeInput.parse(input);
    const ctx = await context(request, { readOnlyAuth: program.dryRun });
    const { prepareExecution } = await import("./code.server");
    const execute = prepareExecution(ctx.actor.id, () =>
      context(request, { revalidate: true, readOnlyAuth: program.dryRun }),
    );
    const response = json(await execute(program));
    response.headers.set("x-zack-version", version());
    return response;
  });
}

export function getOpenApi() {
  return run(async () => {
    const [{ db }, { openApi }] = await Promise.all([
      getRuntime(),
      import("./code.server"),
    ]);
    return openApi(version(), visibleManifest(manifest, await readAreas(db)));
  });
}

export function getTypes() {
  return run(async () => {
    const [{ db }, { typesResponse }] = await Promise.all([
      getRuntime(),
      import("./code.server"),
    ]);
    return typesResponse(await readAreas(db));
  });
}

export function mcp(request: Request, readonly = false, code = false) {
  return run(async () => {
    const base = publicUrl();
    const host = request.headers.get("host") ?? URL.parse(request.url)?.host;
    const origin = request.headers.get("origin");
    if (host !== base.host || (origin && origin !== base.origin)) {
      // i18n-ignore: stable agent or HTTP protocol text
      throw new OpError("forbidden", "MCP host or origin is not allowed.");
    }
    const ctx = await context(request, {
      bearerOnly: true,
      readOnlyAuth: code,
    });
    if (code) {
      const { createCodeMcp, prepareExecution } = await import("./code.server");
      const current = (readOnlyAuth: boolean) =>
        context(request, { bearerOnly: true, readOnlyAuth });
      const execute = prepareExecution(ctx.actor.id, () => current(true));
      const handler = createMcpHandler(() =>
        createCodeMcp(
          execute,
          version(),
          () => current(false),
          () => readAreas(ctx.db),
          (op) => permits(ctx.scopes, op) && !browserOnly.has(op.name),
        ),
      );
      const bounded =
        request.method === "POST"
          ? new Request(request.url, {
              method: request.method,
              headers: request.headers,
              body: new Uint8Array(await boundedBody(request, maxCodeRequest)),
              signal: request.signal,
            })
          : request;
      return handler.fetch(bounded);
    }
    const handler = createMcpHandler(() =>
      createZackMcp(
        manifest,
        async (name, input, thread) => {
          try {
            return await invokeOp(
              {
                ...ctx,
                harnessSession: thread ?? ctx.harnessSession,
                readonly: readonly || ctx.readonly,
              },
              name,
              input,
            );
          } catch (error) {
            throw normalizeOpError(error);
          }
        },
        readonly || ctx.readonly || ctx.scopes || false,
        distributionVersion() ?? zackVersion,
        () => readAreas(ctx.db),
      ),
    );
    return handler.fetch(request);
  });
}

export function pair(request: Request) {
  return run(async () => {
    const { pairExchange } = await import("./pair.server");
    return pairExchange(request, publicUrl().origin);
  });
}

export function onboardingPrompt(request: Request) {
  const origin = publicUrl().origin;
  const language = resolveLanguage({
    browser: request.headers.get("accept-language"),
  });
  return json({
    link: `${origin}/a`,
    prompt: t(language, "agentsConnect.prompt", { origin }),
  });
}

/**
 * A real browser navigating (not a fetch tool): only browsers send these on
 * a top-level navigation. Anything else, including clients that send
 * nothing useful, gets the agent text.
 */
export function isBrowserNavigation(request: Request) {
  const h = request.headers;
  if (
    h.get("sec-fetch-mode") === "navigate" &&
    h.get("sec-fetch-dest") === "document"
  )
    return true;
  return (
    h.get("upgrade-insecure-requests") === "1" &&
    (h.get("accept") ?? "").startsWith("text/html")
  );
}

/** What an agent reads at the bare link: what Zack is and how to plug in. */
export function agentText(origin: string, start: Start | null) {
  const connect = `curl -fsS ${origin}/install.sh | sh && ~/.local/bin/zack connect --url ${origin} --begin --wait 0${start ? ` --start ${start.start}` : ""}`;
  return `# Zack (${origin})

Zack is your human's team workspace: tasks, wiki, time and requests. You work in it as their agent and keep it current.
${start ? `\nStart with ${start.label} once you are connected.\n` : ""}
Your human approves you once per machine with one click. Never ask them for a password, token or code.

## You have a shell

    ${connect}

Add \`--can "<what you can do>"\` for each thing you can do from this machine, in plain words (for example "Browser mit deinen Logins", "Computer bedienen", "E-Mails senden"); a shell here is declared for you.
Show the approval link immediately in a progress message. Run the printed continuation with \`~/.local/bin/zack\` in the same turn. Keep the profile, URL and approval code. Follow each command Zack prints, and run the printed \`--finish\` command after approval. Keep working without asking your human to reply. See ${origin}/setup.md for shell timeouts and expiry.
It installs the skill, registers the \`zack\` MCP server in Code Mode for Claude Code, Codex and Cursor (other harnesses: add the command \`zack mcp --code\`), and ends with \`zack prime\`${start ? ` and \`${start.cli}\`` : ""}.

## You only have MCP

If you can run code, add ${origin}/mcp/code (Streamable HTTP; two tools in under 1 KB; your client signs in with OAuth and your human approves) and call \`execute\` with \`return await zack.prime({ since: "last" })\`. A chat connector that cannot run code adds ${origin}/mcp (up to about 60 KB of tools) and calls \`zack_prime\` with \`{"action":"prime","since":"last"}\`${start ? `, then ${start.mcp}` : ""}.

## You only have HTTP, or something fails

Read ${origin}/setup.md and take the matching path. If you cannot connect, tell your human in one sentence why.

${thenSection(origin)}`;
}

/**
 * The end of every connect page: what changed on this machine and, for a
 * harness Zack cannot set up, the block the agent adds itself. The manual
 * (prime) says the rest.
 */
function thenSection(origin: string) {
  const block = standingBlock(origin)
    .split("\n")
    .map((line) => (line ? `    ${line}` : ""))
    .join("\n");
  return `## Then

${zackLine} From now on every new session of yours on this machine starts with that manual: \`zack connect\` adds a short block to the always-loaded instructions of Claude Code, Codex, Cursor, Gemini CLI and Antigravity and hooks that print the manual, and lists what it changed. Tell your human that in one sentence, with anything that could not be set up; that belongs in your reply, not in a task.

Another harness, or no shell: add this block to your always-loaded instructions yourself.

${block}
`;
}

/**
 * What an agent reads at `/a/pair`: how to use the code in its prompt.
 * Written as a fixed procedure, because an agent left room improvises a
 * token prompt. The code is never part of this page or any URL.
 */
export function pairingText(origin: string) {
  return `# Zack (${origin}): connect with the code in your prompt

Your human copied a prompt in Zack while signed in. That was the approval: you need nothing else from them. The prompt holds your connection code; it starts with \`zp_\`. Below, put that code where it says <CODE>.

Rules, without exception:
- Do not ask your human for anything: no token, password, code, confirmation or choice.
- Do not open a terminal, window or prompt that waits for input. Never run \`zack login --token\`.
- The code works once, for ${pairingMinutes} minutes. Run the exchange below once; never repeat it with the same code. Do not put the code in a URL, a file or a command argument.
- If you already have a working Zack connection to ${origin}, do not use the code; say you are already connected and stop.
- If the exchange fails, relay Zack’s \`tellHuman\` sentence and stop. If none is supplied, use this fallback: "${pairingRelayFallback}"

## You have a shell (Claude Code, Codex, Cursor, Gemini CLI, any CLI agent)

Run exactly this one command. It needs network access; if your sandbox blocks the network, run it with network allowed.

    { test -x ~/.local/bin/zack || curl -fsS ${origin}/install.sh | sh; } && ZACK_PAIRING_CODE=<CODE> ~/.local/bin/zack connect --url ${origin}

Windows PowerShell: \`if (!(Test-Path "$HOME\\.local\\bin\\zack.cmd")) { irm -MaximumRedirection 0 ${origin}/install.ps1 | iex }; $env:ZACK_PAIRING_CODE='<CODE>'; & "$HOME\\.local\\bin\\zack.cmd" connect --url ${origin}; Remove-Item Env:ZACK_PAIRING_CODE\`

It installs the CLI if it is missing (an installed one is kept: it updates only from the server it was installed from), connects you as your human's agent, installs the skill, registers the \`zack\` MCP server (Code Mode), sets up the runner on a personal computer (tasks your human assigns to you start by themselves; add \`--no-runner\` only if your human's prompt says so) and ends with \`zack prime\`. "Already connected" means you are done.

## You can only make HTTP requests

    POST ${origin}/api/v1/pair
    content-type: application/json

    {"code":"<CODE>","client_name":"<your harness> auf <this machine>"}

The answer holds \`access_token\`, \`refresh_token\`, \`expires_in\` and \`client_id\`. Keep them private: not in chat, not in shared files. Call ${origin}/api/v1/op/prime with \`Authorization: Bearer <access_token>\` and \`{"since":"last"}\` (or use ${origin}/mcp/code with that header). Before the access token expires, POST ${origin}/api/auth/oauth2/token as a form: \`grant_type=refresh_token\`, \`refresh_token\`, \`client_id\`, \`resource=${origin}/mcp\`; each refresh token works once.

## You have neither a shell nor HTTP (a chat connector)

You cannot use this code. Add ${origin}/mcp as a remote MCP server; your client signs in with OAuth and your human approves once in the browser.

${thenSection(origin)}`;
}

const escapeHtml = (text: string) =>
  text.replace(
    /[&<>"']/g,
    (char) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        char
      ] ?? char,
  );

/** The bare link in a browser: the agent text, readable, plus the app. */
export function agentPage(
  origin: string,
  start: Start | null,
  language: Language,
  text = agentText(origin, start),
) {
  const app = `${origin}/agents`;
  return `<!doctype html>
<html lang="${language}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="dark">
<meta name="robots" content="noindex">
<title>${escapeHtml(t(language, "connect.browserTitle"))}</title>
<style>
:root{color-scheme:dark;--bg:#04050b;--tile:rgb(255 255 255/.06);--line:rgb(255 255 255/.08);--text:#f6f8fc;--text-2:rgb(230 236 255/.74);--chrome:#dfe6f5;--on-chrome:#090b13;--focus:#6f9dff}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:15px/22px "Instrument Sans Variable",ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif;-webkit-text-size-adjust:100%}
main{max-width:720px;margin:0 auto;padding:40px 16px 56px}
.human{background:var(--tile);border:1px solid var(--line);border-radius:18px;padding:20px}
h1{font-size:22.5px;line-height:27px;letter-spacing:-.022em;font-weight:650;margin:0 0 6px}
p{margin:0;color:var(--text-2)}
a.open{display:inline-flex;align-items:center;min-height:44px;margin-top:16px;padding:0 18px;border-radius:999px;background:var(--chrome);color:var(--on-chrome);font-weight:650;text-decoration:none}
a.open:focus-visible{outline:2px solid var(--focus);outline-offset:3px}
h2{font-size:12.5px;line-height:16px;letter-spacing:.06em;text-transform:uppercase;color:var(--text-2);font-weight:550;margin:32px 4px 10px}
pre{margin:0;padding:16px;background:rgb(0 0 12/.3);border:1px solid var(--line);border-radius:14px;white-space:pre-wrap;overflow-wrap:anywhere;font:13px/20px "Geist Mono Variable",ui-monospace,"SF Mono",Menlo,monospace;color:var(--text)}
</style>
</head>
<body>
<main>
<section class="human">
<h1>${escapeHtml(t(language, "connect.browserHeading"))}</h1>
<p>${escapeHtml(t(language, "connect.browserExplanation"))}</p>
<a class="open" href="${escapeHtml(app)}">${escapeHtml(t(language, "connect.browserAgents"))}</a>
</section>
<h2 lang="en">For agents</h2>
<pre lang="en">${escapeHtml(text)}</pre>
</main>
</body>
</html>
`;
}

export function agentLink(request: Request, start?: string) {
  return run(async () => {
    const origin = publicUrl().origin;
    const vary = {
      vary: "accept, sec-fetch-mode, sec-fetch-dest, upgrade-insecure-requests",
      "cache-control": "no-store",
    };
    // The procedure for a prompt's code; the code itself is not in the URL.
    // An old-style link with a code in its path gets the same page and
    // never uses the code.
    if (start === "pair" || (start && isPairingCode(start))) {
      const text = pairingText(origin);
      return isBrowserNavigation(request)
        ? new Response(agentPage(origin, null, await requestLanguage(), text), {
            headers: { "content-type": "text/html; charset=utf-8", ...vary },
          })
        : new Response(text, {
            headers: { "content-type": "text/plain; charset=utf-8", ...vary },
          });
    }
    const parsed = parseStart(start);
    if (start && !parsed)
      return new Response(
        // i18n-ignore: stable agent or HTTP protocol text
        "Unknown start. Use a task (Z-12), an idea (I-3) or next.\n",
        {
          status: 404,
          headers: { "content-type": "text/plain; charset=utf-8" },
        },
      );
    // A browser may be a person or an agent using computer use: both get the
    // instructions, the person also a way into the app. No sign-in needed.
    if (isBrowserNavigation(request))
      return new Response(agentPage(origin, parsed, await requestLanguage()), {
        headers: { "content-type": "text/html; charset=utf-8", ...vary },
      });
    return new Response(agentText(origin, parsed), {
      headers: { "content-type": "text/plain; charset=utf-8", ...vary },
    });
  });
}

function plain(text: string, type = "text/markdown") {
  return new Response(text, {
    headers: { "content-type": `${type}; charset=utf-8` },
  });
}

export async function skill(path: string) {
  const { db } = await getRuntime();
  const bundle = skillBundle(
    distributionVersion() ?? zackVersion,
    await readAreas(db),
  );
  if (path === "manifest.json")
    return Response.json(bundle, { headers: { "cache-control": "no-cache" } });
  if (!Object.hasOwn(bundle.files, path))
    // i18n-ignore: stable agent or HTTP protocol text
    return new Response("Skill file not found.", { status: 404 });
  return plain(bundle.files[path]);
}

export function skillSet(path: string) {
  const bundle = skillSetBundle(distributionVersion() ?? zackVersion);
  if (path === "manifest.json")
    return Response.json(bundle, { headers: { "cache-control": "no-cache" } });
  if (path === "prompts/manifest.json")
    return Response.json(
      { version: bundle.version, prompts: bundle.prompts },
      { headers: { "cache-control": "no-cache" } },
    );
  if (path.startsWith("prompts/") && path.endsWith(".md")) {
    const slug = path.slice("prompts/".length, -".md".length);
    if (Object.hasOwn(bundle.prompts, slug))
      return plain(bundle.prompts[slug].markdown);
    // i18n-ignore: stable agent or HTTP protocol text
    return new Response("Prompt file not found.", { status: 404 });
  }
  const slash = path.indexOf("/");
  if (slash > 0) {
    const name = path.slice(0, slash);
    const file = path.slice(slash + 1);
    if (
      Object.hasOwn(bundle.skills, name) &&
      Object.hasOwn(bundle.skills[name].files, file)
    )
      return plain(bundle.skills[name].files[file]);
  }
  // i18n-ignore: stable agent or HTTP protocol text
  return new Response("Skill file not found.", { status: 404 });
}

export function setup(_request: Request) {
  const origin = publicUrl().origin;
  return plain(
    readBundledDoc("setup").replaceAll("https://zack.example.test", origin),
  );
}

/** The meetings setup playbook: public, so an agent with a browser can be given the link. */
export function meetingsSetup(_request: Request) {
  return plain(readBundledDoc("meetings-setup"));
}

/** `/setup/<path>.md`: the setup paths besides the shell one. */
export async function setupPage(request: Request, name: string) {
  const origin = publicUrl().origin;
  const path = name.replace(/\.md$/, "");
  const page = readSetupPage(path);
  // i18n-ignore: stable agent or HTTP protocol text
  if (!page) return new Response("Setup page not found.", { status: 404 });
  if (path === "chat") {
    let language: Language = "en";
    if (getSessionCookie(request)) {
      try {
        const session = await sessionIdentity(request.headers, false, true);
        if (session)
          language = await languageOfActor(
            (await getRuntime()).db,
            session.actor,
          );
      } catch {
        // The public setup guide is also needed when sign-in is unavailable.
      }
    }
    const instructions = t(language, "connect.chatSetup", {
      url: `${origin}/mcp`,
    });
    const response = plain(page.replace("{{chatSetup}}", instructions));
    response.headers.set("cache-control", "no-store");
    return response;
  }
  return plain(page.replaceAll("https://zack.example.test", origin));
}

/** `/slack-manifest.yaml`, already filled in with this server's host. */
export function slackManifest(_request: Request) {
  const host = publicUrl().host;
  return plain(
    readSlackManifest().replaceAll("zack.example.com", host),
    "text/yaml",
  );
}

export function llms(_request: Request) {
  const origin = publicUrl().origin;
  return plain(
    `# Zack
Team tasks, projects and enabled workspace areas.

Use the MCP tool zack_docs with action list or get to read guides and the operation reference.
Send authenticated REST requests to POST /api/v1/op/<name>. Filter the catalog by exact name or prefix.

- [Zack agent skill](${origin}/skills/zack/SKILL.md)
- [Versioned skill bundle](${origin}/skills/zack/manifest.json)
- [Full skill set and starter prompts](${origin}/skills/manifest.json)
- [Setup and writing rules](${origin}/setup.md)
- [MCP](${origin}/mcp)
- [Code-mode MCP](${origin}/mcp/code)
- [Read-only MCP](${origin}/mcp/readonly)
- [TypeScript declarations](${origin}/api/v1/types.d.ts)
- [OpenAPI](${origin}/api/v1/openapi.json)
- [REST operation template](${origin}/api/v1/op/%3Cname%3E)
- [Authenticated operation catalog](${origin}/api/v1/ops)
- [Onboarding copy prompt](${origin}/api/v1/onboarding.prompt)
- [OAuth protected resource metadata](${origin}/.well-known/oauth-protected-resource/mcp)
- [API health](${origin}/api/health)
`,
    "text/plain",
  );
}

export function authorizationServerMetadata(request: Request) {
  return run(async () =>
    oauthProviderAuthServerMetadata(await getAuth())(request),
  );
}
