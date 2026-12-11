import { execFile, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { access, stat } from "node:fs/promises";
import { hostname } from "node:os";
import { join } from "node:path";
import { isDeepStrictEqual, promisify } from "node:util";
import { capabilityLimit } from "@zack/core/access";
import { isPairingCode, pairingRelayFallback } from "@zack/core/pairing";
import { parseStart } from "@zack/core/start";
import { type Language, t } from "@zack/i18n";
import {
  type Credentials,
  fetchApi,
  getCredentials,
  getManifest,
  invoke,
  normalizeUrl,
  type OAuthTokens,
  type Pending,
  ProfileBusy,
  profile,
  RemoteError,
  readProfile,
  storeTokens,
  withProfileLock,
  writeProfile,
} from "./client.ts";
import { Usage } from "./commands.ts";
import { bridgeCommand } from "./connect-harnesses.ts";
import {
  installConnection,
  localMemoryInventory,
  observeWake,
} from "./connect-install.ts";
import {
  readConnectLedger,
  saveConnectLedger,
  withConnectLock,
} from "./connect-ledger.ts";
import { embeddedVersion } from "./embedded.ts";
import {
  antigravityHome,
  claudeHome,
  codexHome,
  cursorHome,
  geminiHome,
  type Harness,
} from "./hook-events.ts";
import { update } from "./local.ts";
import {
  inspectRunner,
  linuxServiceEnv,
  manageRunner,
  runnerInstalled,
} from "./runner-service.ts";

/**
 * Browser-approved sign-in for agents (OAuth device authorization grant,
 * RFC 8628). An agent harness usually shows command output only after the
 * command exits, so without a terminal `login` works in two runs: the first
 * prints the approval link and exits; the next one waits for the approval,
 * then prints the command to finish setup.
 */

const levels = { read: "zack:read", work: "zack:work", admin: "zack:admin" };
export type Level = keyof typeof levels;
export const isLevel = (value: string): value is Level =>
  Object.hasOwn(levels, value);

const harnessNames: Record<Harness, string> = {
  "claude-code": "Claude Code",
  codex: "Codex",
  cursor: "Cursor",
  gemini: "Gemini CLI",
  antigravity: "Antigravity",
};

/** The harness running this command, from the environment it sets. */
export function runningHarness(): Harness | null {
  const env = process.env;
  const agent = env.AI_AGENT?.toLowerCase() ?? "";
  if (env.CURSOR_AGENT || agent.startsWith("cursor")) return "cursor";
  if (env.ANTIGRAVITY_CLI || agent.startsWith("antigravity"))
    return "antigravity";
  if (env.GEMINI_CLI || agent.startsWith("gemini")) return "gemini";
  if (env.CLAUDECODE || agent.startsWith("claude")) return "claude-code";
  if (
    agent.startsWith("codex") ||
    Object.keys(env).some((key) => key.startsWith("CODEX_SANDBOX")) ||
    env.CODEX_THREAD_ID
  )
    return "codex";
  return null;
}

type Run = { code: number; out: string; err: string };
function run(
  command: string,
  args: string[],
  timeout = 30_000,
  signal?: AbortSignal,
) {
  return new Promise<Run | null>((resolve) => {
    let child: ReturnType<typeof spawn>;
    try {
      child = spawn(command, args, {
        stdio: ["ignore", "pipe", "pipe"],
        timeout,
        signal,
      });
    } catch {
      resolve(null);
      return;
    }
    let out = "";
    let err = "";
    child.stdout?.on("data", (chunk) => {
      out += chunk;
    });
    child.stderr?.on("data", (chunk) => {
      err += chunk;
    });
    child.on("error", () => resolve(null));
    child.on("close", (code) => resolve({ code: code ?? 1, out, err }));
  });
}
const has = async (command: string, signal?: AbortSignal) =>
  (await run(command, ["--version"], 10_000, signal))?.code === 0;
const dirExists = (path: string) =>
  stat(path).then(
    (entry) => entry.isDirectory(),
    () => false,
  );

/** Harnesses installed for this user, from their CLI or settings directory. */
export async function detectHarnesses(signal?: AbortSignal) {
  const available = {
    "claude-code": ["claude", claudeHome()],
    codex: ["codex", codexHome()],
    cursor: ["cursor-agent", cursorHome()],
    gemini: ["gemini", geminiHome()],
    antigravity: ["agy", antigravityHome()],
  } as const;
  const current = runningHarness();
  const detected = await Promise.all(
    (Object.keys(available) as Harness[]).map(async (harness) => {
      const [command, home] = available[harness];
      // Both Google harnesses share ~/.gemini. Gemini has its own settings.
      const exists =
        harness === "gemini"
          ? await stat(join(home, "settings.json")).then(
              () => true,
              () => false,
            )
          : await dirExists(home);
      return current === harness || exists || (await has(command, signal))
        ? harness
        : null;
    }),
  );
  return detected.filter((harness) => harness !== null);
}

// ---------------------------------------------------------------- login

async function oauthError(response: Response) {
  const body = await response.json().catch(() => null);
  return {
    error:
      typeof body?.error === "string" ? body.error : `http_${response.status}`,
    description:
      typeof body?.error_description === "string"
        ? body.error_description
        : undefined,
  };
}
const form = (values: Record<string, string>) => ({
  method: "POST",
  headers: { "content-type": "application/x-www-form-urlencoded" },
  body: new URLSearchParams(values),
});

/** A distinct OAuth client keeps each device approval and token family separate. */
async function registerClient(url: string, name: string) {
  const response = await fetchApi(url, "/api/auth/oauth2/register", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      client_name: name,
      grant_types: [
        "urn:ietf:params:oauth:grant-type:device_code",
        "refresh_token",
      ],
      token_endpoint_auth_method: "none",
      software_id: "zack-cli",
      software_version: embeddedVersion,
    }),
  });
  const body = await response.json().catch(() => null);
  if (!response.ok || typeof body?.client_id !== "string")
    throw new Error(
      `Zack refused to register this installation (HTTP ${response.status}).`,
    );
  return body.client_id as string;
}

async function startDevice(
  url: string,
  name: string,
  level: Level,
  profileData: Awaited<ReturnType<typeof readProfile>>,
  bound: boolean,
  options: { start?: string; can?: string[] },
  previous?: Credentials,
) {
  // A late approval can still reach the server until it expires. A new
  // client and display name keep it from replacing this request's grant.
  const replacesLiveRequest =
    (profileData.url === url && !!profileData.approvedCode) ||
    ((profileData.pending?.origin ?? profileData.url) === url &&
      !!profileData.pending &&
      profileData.pending.expiresAt > Date.now());
  const clientName = replacesLiveRequest
    ? `${name.slice(0, 68)} @ ${randomBytes(3).toString("hex")}`
    : name;
  const clientId = await registerClient(url, clientName);
  const response = await fetchApi(
    url,
    "/api/auth/device/code",
    {
      ...form({
        client_id: clientId,
        scope: `${levels[level]} offline_access`,
        resource: `${url}/mcp`,
      }),
      headers: {
        "content-type": "application/x-www-form-urlencoded",
        "x-zack-device-installation": "1",
      },
    },
    previous?.cacheKey === `${profile()}:${profileData.oauth?.clientId}` &&
      previous?.url === url
      ? previous.token
      : undefined,
  );
  if (!response.ok) {
    const { error, description } = await oauthError(response);
    throw new Error(
      `Zack did not start the approval (${description ?? error}).`,
    );
  }
  const body = await response.json();
  const pending: Pending = {
    origin: url,
    name,
    start: options.start,
    can: options.can?.length ? [...new Set(options.can)] : undefined,
    clientId,
    deviceCode: body.device_code,
    userCode: body.user_code,
    verificationUri: body.verification_uri_complete ?? body.verification_uri,
    expiresAt: Date.now() + Number(body.expires_in ?? 600) * 1000,
    interval: Number(body.interval ?? 5),
    bound,
  };
  await writeProfile({
    ...profileData,
    url: profileData.oauth ? profileData.url : url,
    pending,
  });
  return pending;
}

type Poll =
  | { state: "approved"; tokens: OAuthTokens }
  | { state: "pending" | "denied" | "expired" };
const pollTimeout = 5_000;
const saveTimeout = 1_000;
async function poll(url: string, pending: Pending): Promise<Poll> {
  const response = await fetchApi(
    url,
    "/api/auth/oauth2/token",
    form({
      grant_type: "urn:ietf:params:oauth:grant-type:device_code",
      device_code: pending.deviceCode,
      client_id: pending.clientId,
      resource: `${url}/mcp`,
    }),
    undefined,
    pollTimeout,
  );
  if (response.ok) {
    const body = await response.json();
    if (
      typeof body.access_token !== "string" ||
      typeof body.refresh_token !== "string"
    )
      throw new Error("Missing Zack approval tokens.");
    return {
      state: "approved",
      tokens: {
        accessToken: body.access_token,
        refreshToken: body.refresh_token,
        expiresAt: Date.now() + Number(body.expires_in ?? 900) * 1000,
      },
    };
  }
  const { error, description } = await oauthError(response);
  if (error === "authorization_pending" || error === "slow_down")
    return { state: "pending" };
  if (error === "access_denied") return { state: "denied" };
  if (error === "expired_token" || error === "invalid_grant")
    return { state: "expired" };
  throw new Error(`Zack approval failed (${description ?? error}).`);
}

export type LoginResult =
  | {
      state: "connected";
      credentials: Credentials;
      actor: Actor;
      /** It was connected before this run (a pairing code stayed unused). */
      already?: boolean;
    }
  | {
      state: "pending";
      link: string;
      code: string;
      expiresAt: string;
      origin: string;
    }
  | { state: "expired" }
  | { state: "approved"; origin: string; code: string }
  | { state: "interrupted" }
  | { state: "declined" }
  | { state: "superseded" };
type Actor = {
  recipientLanguage: Language;
  handle: string;
  name?: string;
  ownerId?: string;
  kind?: string;
  connection?: { id?: string; access: string; capabilities?: string[] } | null;
};

/** A pairing code that did not work; `message` is the sentence for the human. */
export class PairingRefused extends Error {}
export class SetupSuperseded extends Error {}
export type SetupBudget = { deadline: number; signal: AbortSignal };

/**
 * Exchanges a copied prompt's pairing code for this
 * installation's connection: one request, no browser, nothing to type.
 * Never retried: a second use of a code ends the first connection.
 */
async function pairWithCode(
  url: string,
  code: string,
  name: string,
  saved: Awaited<ReturnType<typeof readProfile>>,
) {
  const same = saved.url === url;
  const response = await fetchApi(url, "/api/v1/pair", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      code,
      client_name: name,
      client_id: same
        ? (saved.oauth?.clientId ?? saved.pending?.clientId)
        : undefined,
    }),
  });
  const body = await response.json().catch(() => null);
  if (!response.ok || typeof body?.access_token !== "string")
    throw new PairingRefused(
      typeof body?.tellHuman === "string"
        ? body.tellHuman
        : pairingRelayFallback,
    );
  await storeTokens(
    {
      ...(same ? saved : {}),
      url,
      name,
      pending: undefined,
      approvedCode: undefined,
    },
    body.client_id,
    {
      accessToken: body.access_token,
      refreshToken: body.refresh_token,
      expiresAt: Date.now() + Number(body.expires_in ?? 900) * 1000,
    },
  );
  const connected = await currentConnection(url);
  if (!connected)
    throw new PairingRefused(
      typeof body.verificationFailure === "string"
        ? body.verificationFailure
        : pairingRelayFallback,
    );
  return connected;
}

/** The profile an agent connects in when \`name\` holds a person's sign-in. */
export const agentProfile = (name: string) =>
  name === "default" ? "agent" : `${name.slice(0, 58)}-agent`;

/**
 * Connects this installation: uses a working credential, finishes an
 * approval in progress, or starts one. `wait` is how long to wait for the
 * human, in seconds.
 */
export async function login(options: {
  url?: string;
  name?: string;
  level?: Level;
  wait: number;
  /** Return a new approval link at once instead of waiting for it. */
  printFirst?: boolean;
  restart?: boolean;
  /** Only redeem the saved request. Never create a replacement. */
  resume?: string;
  finish?: string;
  budget?: SetupBudget;
  begin?: boolean;
  onPending?: (pending: Pending, fresh: boolean) => Promise<void>;
  /** Remembered until the approval: where to start, what it can do. */
  start?: string;
  can?: string[];
  /** A pairing code from a copied prompt: connect without any approval step. */
  code?: string;
}): Promise<LoginResult> {
  if (options.resume || options.finish) {
    // The printed continuation always names its profile and origin. An
    // environment variable cannot substitute a different installation.
    if (!options.url)
      throw new Usage("Use the printed continuation, including --url.");
    const saved = await readProfile();
    if (
      saved.url === options.url &&
      options.finish === saved.approvedCode &&
      options.finish
    ) {
      const connected = await currentConnection(
        options.url,
        true,
        options.budget,
      );
      const current = await readProfile();
      if (
        current.url !== options.url ||
        current.approvedCode !== options.finish
      )
        return { state: "superseded" };
      if (!connected)
        throw new Error("Zack approved the connection but rejected its token.");
      if (
        connected.credentials.cacheKey !==
        `${profile()}:${saved.oauth?.clientId}`
      )
        return { state: "superseded" };
      return connected;
    }
    if (
      options.resume &&
      saved.approvedCode === options.resume &&
      saved.url === options.url
    )
      return { state: "approved", origin: options.url, code: options.resume };
    if (!saved.pending && !saved.approvedCode) return { state: "expired" };
    if (
      (saved.pending?.origin ?? saved.url) !== options.url ||
      saved.pending?.userCode !== options.resume ||
      !saved.pending
    )
      return { state: "superseded" };
    return waitForApproval(
      options.url,
      saved.pending,
      options.wait,
      false,
      true,
    );
  }
  let saved = await readProfile();
  const url = normalizeUrl(
    options.url ?? process.env.ZACK_URL ?? saved.url ?? "",
  );
  // Only a live agent connection counts as connected. A person's own
  // sign-in (a token) stays untouched: the agent gets its own profile, which
  // the MCP bridge and the runner then use.
  let existing = await currentConnection(url);
  const personal =
    !!process.env.ZACK_TOKEN || !!process.env.ZACK_TOKEN_FILE || !!saved.token;
  if (personal || (existing && !existing.actor.connection?.id)) {
    // Never overwrite a person's sign-in, in a named profile either: the agent
    // gets its own profile beside it.
    process.env.ZACK_PROFILE = agentProfile(profile());
    delete process.env.ZACK_TOKEN;
    delete process.env.ZACK_TOKEN_FILE;
    saved = await readProfile();
    if (saved.token)
      throw new Error(
        `Profile ${profile()} holds a personal sign-in. Connect with --profile <another name>.`,
      );
    existing = await currentConnection(url);
    if (!existing?.actor.connection?.id) existing = null;
  }
  if (existing && !options.restart) {
    if (options.start || options.can?.length)
      await withProfileLock(async () => {
        await writeConnectOptions(await readProfile(), url, options);
      });
    return { ...existing, already: true };
  }

  const pendingRequest = await withProfileLock(async () => {
    saved = await readProfile();
    const pending =
      (saved.pending?.origin ?? saved.url) === url ? saved.pending : undefined;
    if (
      !options.code &&
      !options.restart &&
      !options.begin &&
      pending &&
      pending.expiresAt > Date.now()
    ) {
      // Preserve the two-call sequence for older prompts using bare connect.
      // A request started with --begin or --new must be named explicitly.
      const request =
        options.start || options.can?.length
          ? {
              ...pending,
              origin: url,
              start:
                options.start ?? (pending.origin ? pending.start : saved.start),
              can: [
                ...new Set([
                  ...((pending.origin ? pending.can : saved.can) ?? []),
                  ...(options.can ?? []),
                ]),
              ],
            }
          : pending;
      if (request !== pending)
        await writeProfile({ ...saved, pending: request });
      return {
        pending: request,
        fresh: false,
        pendingOnly: pending.bound === true,
      };
    }

    const installed = runningHarness()
      ? []
      : await detectHarnesses().catch(() => []);
    const harness =
      runningHarness() ?? (installed.length === 1 ? installed[0] : null);
    const profileName = profile();
    const name =
      options.name ??
      `${harness ? harnessNames[harness] : "Zack CLI"} auf ${hostname().split(".")[0]}${profileName === "default" ? "" : ` · ${profileName}`}`.slice(
        0,
        80,
      );
    if (options.code)
      return pairWithCode(
        url,
        options.code,
        name,
        await writeConnectOptions(saved, url, options),
      );
    return {
      pending: await startDevice(
        url,
        name,
        options.level ?? "work",
        saved,
        !!(options.begin || options.restart),
        options,
        existing?.credentials,
      ),
      fresh: true,
      pendingOnly: !!options.printFirst || options.wait === 0,
    };
  });

  if ("state" in pendingRequest) return pendingRequest;
  const { pending, fresh, pendingOnly } = pendingRequest;
  await options.onPending?.(pending, fresh);
  return pendingOnly
    ? waitingFor(url, pending)
    : waitForApproval(url, pending, options.wait, fresh);
}

async function writeConnectOptions(
  saved: Awaited<ReturnType<typeof readProfile>>,
  url: string,
  options: { start?: string; can?: string[] },
) {
  if (!options.start && !options.can?.length) return saved;
  const same = saved.url === url;
  // Keep the connected profile while an approval elsewhere is pending.
  const next = {
    ...(same ? saved : {}),
    url,
    start: options.start ?? (same ? saved.start : undefined),
    can: [...new Set([...((same && saved.can) || []), ...(options.can ?? [])])],
  };
  if (same) await writeProfile(next);
  return next;
}

function waitingFor(origin: string, pending: Pending): LoginResult {
  return {
    state: "pending",
    link: pending.verificationUri,
    code: pending.userCode,
    expiresAt: new Date(pending.expiresAt).toISOString(),
    origin,
  };
}

async function waitForApproval(
  url: string,
  pending: Pending,
  wait: number,
  fresh = false,
  bound = false,
): Promise<LoginResult> {
  // Reserve a complete token exchange and time to persist it. The wait
  // deadline must never cancel an exchange that may already have redeemed.
  const exchangeBudget = pollTimeout + saveTimeout;
  const singlePoll = wait * 1_000 <= exchangeBudget;
  const pollBy = Date.now() + Math.max(wait * 1_000 - exchangeBudget, 1_000);
  for (;;) {
    const now = Date.now();
    const nextPoll = Math.min(
      now + pending.interval * 1_000,
      pending.expiresAt,
    );
    if (fresh && nextPoll > pollBy) return waitingFor(url, pending);
    if (fresh) {
      await new Promise((resolve) =>
        setTimeout(resolve, Math.max(0, nextPoll - now)),
      );
    }
    const result = await withProfileLock(async () => {
      const current = await readProfile();
      if (current.url === url && current.approvedCode === pending.userCode)
        return { state: "approved" } as const;
      if (!current.pending)
        return {
          state: current.approvedCode ? "superseded" : "expired",
        } as const;
      if (
        (current.pending.origin ?? current.url) !== url ||
        current.pending.deviceCode !== pending.deviceCode
      )
        return { state: "superseded" } as const;
      if (Date.now() >= pending.expiresAt) {
        await writeProfile({ ...current, pending: undefined });
        return { state: "expired" } as const;
      }
      if (Date.now() >= pollBy) return { state: "pending" } as const;
      const polled = await poll(url, pending).catch(
        () =>
          ({
            state: "interrupted",
          }) as const,
      );
      if (polled.state === "approved")
        await storeTokens(
          {
            ...current,
            url,
            name: current.pending.name ?? current.name,
            start: current.pending.origin
              ? current.pending.start
              : current.start,
            can: current.pending.origin ? current.pending.can : current.can,
            pending: undefined,
            approvedCode: bound ? pending.userCode : undefined,
          },
          pending.clientId,
          polled.tokens,
          AbortSignal.timeout(saveTimeout),
        );
      else if (polled.state !== "pending")
        await writeProfile({ ...current, pending: undefined });
      return polled;
    }, pollBy).catch((error: unknown) => {
      if (error instanceof ProfileBusy) return { state: "pending" } as const;
      throw error;
    });
    if (result.state === "approved") {
      if (bound)
        return { state: "approved", origin: url, code: pending.userCode };
      const connected = await currentConnection(url, true);
      if (!connected)
        throw new Error("Zack approved the connection but rejected its token.");
      return connected;
    }
    if (result.state === "superseded") return { state: "superseded" };
    if (result.state === "interrupted") return { state: "interrupted" };
    if (result.state !== "pending")
      return { state: result.state === "denied" ? "declined" : "expired" };
    if (singlePoll) return waitingFor(url, pending);
    fresh = true;
  }
}

async function currentConnection(
  url: string,
  savedOnly = false,
  budget?: SetupBudget,
): Promise<Extract<LoginResult, { state: "connected" }> | null> {
  let credentials: Credentials | null;
  try {
    credentials = await getCredentials(
      budget?.signal,
      savedOnly ? null : url,
      budget?.deadline,
    );
  } catch (error) {
    if (error instanceof RemoteError && error.code === "unauthorized")
      return null;
    throw error;
  }
  if (!credentials || credentials.url !== url) return null;
  if (budget) credentials = { ...credentials, signal: budget.signal };
  try {
    const actor = (await invoke(credentials, "me", {})) as Actor;
    return { state: "connected", credentials, actor };
  } catch (error) {
    if (
      error instanceof RemoteError &&
      ["unauthorized", "forbidden"].includes(error.code)
    )
      return null;
    throw error;
  }
}

// ---------------------------------------------------------------- MCP

/** Starts the stdio bridge like a harness would and counts its tools. */
export async function checkBridge(
  timeout = 30_000,
  savedOnly = false,
  signal?: AbortSignal,
) {
  const { command, args } = await bridgeCommand();
  return new Promise<{
    ok: boolean;
    tools: number;
    detail: string;
    timedOut?: boolean;
  }>((resolve) => {
    const child = spawn(command, args, {
      stdio: ["pipe", "pipe", "pipe"],
      timeout,
      signal,
      env: savedOnly
        ? {
            ...process.env,
            ZACK_URL: undefined,
            ZACK_TOKEN: undefined,
            ZACK_TOKEN_FILE: undefined,
          }
        : process.env,
    });
    let out = "";
    let err = "";
    let done = false;
    const finish = (result: {
      ok: boolean;
      tools: number;
      detail: string;
      timedOut?: boolean;
    }) => {
      if (done) return;
      done = true;
      child.kill();
      resolve(result);
    };
    child.stderr.on("data", (chunk) => {
      err += chunk;
    });
    child.stdout.on("data", (chunk) => {
      out += chunk;
      for (const line of out.split("\n")) {
        if (!line.trim()) continue;
        let message: { id?: number; result?: { tools?: unknown[] } };
        try {
          message = JSON.parse(line);
        } catch {
          continue;
        }
        if (message.id === 2)
          finish({
            ok: true,
            tools: message.result?.tools?.length ?? 0,
            detail: "MCP bridge answers.",
          });
      }
    });
    child.on("error", (error) =>
      finish({ ok: false, tools: 0, detail: error.message }),
    );
    child.on("close", () =>
      finish({
        ok: false,
        tools: 0,
        timedOut: child.killed,
        detail: child.killed
          ? "MCP bridge verification timed out."
          : err.trim().split("\n").at(-1) || "The MCP bridge exited.",
      }),
    );
    const send = (message: unknown) =>
      child.stdin.write(`${JSON.stringify(message)}\n`);
    send({
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: "2025-11-25",
        capabilities: {},
        clientInfo: { name: "zack-connect", version: embeddedVersion },
      },
    });
    send({ jsonrpc: "2.0", method: "notifications/initialized" });
    send({ jsonrpc: "2.0", id: 2, method: "tools/list" });
  });
}

// ---------------------------------------------------------------- connect

export type ConnectReport = {
  url: string;
  cli: { version: string; note?: string };
  agent: { handle: string; name?: string; access?: string };
  skills: { client: string; state: string; path: string; error?: string }[];
  mcp: Awaited<ReturnType<typeof installConnection>>["mcp"];
  changes: string[];
  hooks: Awaited<ReturnType<typeof installConnection>>["hooks"];
  memory: Awaited<ReturnType<typeof localMemoryInventory>>;
  memoryOps: string[];
  bridge: Awaited<ReturnType<typeof checkBridge>>;
  capabilities: string[];
  wakeDelivery?: Record<string, string>;
  runner: {
    state: "installed" | "current" | "skipped" | "failed";
    detail: string;
  };
  prime: unknown;
  start?: { start: string; label: string; op: string; result: unknown };
};

/**
 * Declares what this agent can do from this machine: a shell here and the
 * harnesses found, once, plus whatever `--can` adds. The human edits the
 * list on the Agents page; later runs only add explicit `--can` values.
 */
async function declare(
  credentials: Credentials,
  actor: Actor,
  harnesses: readonly Harness[],
  can: string[] = [],
) {
  const connection = actor.connection as
    | { id?: string; capabilities?: string[] }
    | null
    | undefined;
  if (!connection?.id) return [];
  const current = connection.capabilities ?? [];
  const shell = t(actor.recipientLanguage ?? "en", "connect.shellCapability", {
    host: hostname(),
  });
  const first = current.length
    ? []
    : [
        ...(shell.length <= capabilityLimit.length ? [shell] : []),
        ...harnesses.map((harness) => harnessNames[harness]),
      ];
  const next = [...new Set([...current, ...first, ...can])].slice(0, 12);
  if (next.length === current.length) return current;
  await invoke(credentials, "connection.update", {
    id: connection.id,
    capabilities: next,
  }).catch(() => undefined);
  return next;
}

/**
 * Tells Zack whether each harness here will run Zack's hooks, so the
 * Agents row says when one still waits for the person's approval. Sends
 * only what changed and never fails the caller.
 */
export async function reportHooks(
  credentials: Credentials,
  actor?: unknown,
  installed?: Awaited<ReturnType<typeof installConnection>>["hooks"],
) {
  actor ??= await invoke(credentials, "me", {});
  const connection = (actor as import("@zack/core").OpOutput<"me">)?.connection;
  if (!connection?.id) return;
  const ledger = await readConnectLedger();
  if (
    !ledger ||
    ledger.profile !== profile() ||
    ledger.identity.url !== credentials.url
  )
    return;
  const rows = await Promise.all(
    ledger.harnesses.map((h) => observeWake(ledger, h, installed?.[h])),
  );
  const hooks = Object.fromEntries(
    rows.filter((r) => r.hooks).map((r) => [r.name, r.hooks]),
  );
  const daemon = rows.find((r) => r.name === "codex")?.daemon;
  const wakeCheck = {
    version: ledger.hooksVersion ?? "unknown",
    refreshFailed:
      ledger.refreshRetry?.version === embeddedVersion &&
      ledger.refreshRetry.attempts >= 3,
    runnerExpected:
      ledger.runnerExpected ??
      ((await runnerInstalled()) ||
        !!ledger.runnerProfiles?.includes(profile())),
    ...(daemon !== undefined && { daemon }),
  };
  const snapshot = { hooks, wakeCheck };
  const current = { hooks: connection.hooks, wakeCheck: connection.wakeCheck };
  if (isDeepStrictEqual(snapshot, current)) return true;
  return !!(await invoke(credentials, "connection.update", {
    id: connection.id,
    ...snapshot,
  }).catch(() => false));
}

/**
 * A person's own computer, where a background runner makes sense: not CI,
 * not a container or cloud workspace, and a service manager for this user.
 */
export async function ownMachine(env = process.env) {
  if (
    env.CI ||
    env.CODESPACES ||
    env.GITPOD_WORKSPACE_ID ||
    env.REMOTE_CONTAINERS ||
    env.DEVCONTAINER ||
    env.KUBERNETES_SERVICE_HOST
  )
    return false;
  const exists = (path: string) =>
    access(path).then(
      () => true,
      () => false,
    );
  if ((await exists("/.dockerenv")) || (await exists("/run/.containerenv")))
    return false;
  if (process.platform === "linux") {
    const service = await linuxServiceEnv(env);
    return !!(service.XDG_RUNTIME_DIR || service.DBUS_SESSION_BUS_ADDRESS);
  }
  return process.platform === "darwin" || process.platform === "win32";
}

/**
 * Sets up the runner so that a task assigned to this agent starts by
 * itself. Never asks: an agent cannot answer a yes/no prompt, and zero
 * steps after pasting is the rule. `--no-runner` or ZACK_RUNNER=off skip it.
 */
async function setUpRunner(
  wanted: boolean,
  origin: string,
  budget?: SetupBudget,
): Promise<ConnectReport["runner"]> {
  if (!wanted || process.env.ZACK_RUNNER === "off")
    return {
      state: "skipped",
      detail: "Skipped (--no-runner or ZACK_RUNNER=off).",
    };
  if (!(await ownMachine()))
    return {
      state: "skipped",
      detail: "Not a personal computer (CI, container or no user session).",
    };
  try {
    return await withConnectLock(async () => {
      const ledger = await readConnectLedger();
      if (
        !ledger ||
        ledger.profile !== profile() ||
        ledger.identity.url !== origin
      )
        throw new Error("Connect setup changed.");
      const status = await inspectRunner(budget?.signal);
      if (status?.installed)
        return { state: "current" as const, detail: "Already installed." };
      ledger.runnerProfiles = [
        ...new Set([...(ledger.runnerProfiles ?? []), profile()]),
      ];
      await saveConnectLedger(ledger);
      await manageRunner("install", { origin, ...budget });
      return {
        state: "installed" as const,
        detail:
          "Tasks assigned to this agent start by themselves (one at a time).",
      };
    }, budget?.deadline);
  } catch (error) {
    return {
      state: "failed",
      detail: error instanceof Error ? error.message : String(error),
    };
  }
}

/** After approval: update, skills, MCP registration, verification, prime. */
export async function finishConnect(
  connected: Extract<LoginResult, { state: "connected" }>,
  options: {
    start?: string;
    runner?: boolean;
    approval?: string;
    budget?: SetupBudget;
  } = {},
): Promise<ConnectReport> {
  const { credentials, actor } = connected;
  const url = credentials.url;
  const { signal, deadline } = options.budget ?? {};
  const saved = await readProfile();
  const ownsProfile = (current: typeof saved) =>
    current.url === url &&
    credentials.cacheKey === `${profile()}:${current.oauth?.clientId}`;
  const ownsOptions = ownsProfile(saved);
  const cli: ConnectReport["cli"] = { version: embeddedVersion };
  let replaced = false;
  const updateCli = async () => {
    signal?.throwIfAborted();
    try {
      const result = await update(url, signal);
      replaced = result.updated;
      cli.version = result.version;
      if (result.note) cli.note = result.note;
      else if (result.command) cli.note = `Update with: ${result.command}`;
      else if (result.updated) cli.note = `Updated to ${result.version}.`;
    } catch (error) {
      cli.note =
        error instanceof Usage
          ? "Not installed by the Zack installer; left as is."
          : error instanceof Error
            ? error.message
            : String(error);
    }
    signal?.throwIfAborted();
  };
  if (!options.approval) await updateCli();
  signal?.throwIfAborted();
  const harnesses = await detectHarnesses(signal);
  signal?.throwIfAborted();
  const memory = await localMemoryInventory();
  const people = actor.ownerId
    ? await invoke(credentials, "actor.list", { kind: "human" }).catch(
        () => null,
      )
    : null;
  const person = Array.isArray(people)
    ? people.find((row) => row.id === actor.ownerId)?.name
    : undefined;
  const install = async (): Promise<
    Awaited<ReturnType<typeof installConnection>>
  > => {
    if (options.approval) {
      const current = await readProfile();
      if (!ownsProfile(current) || current.approvedCode !== options.approval)
        throw new SetupSuperseded();
      await updateCli();
    }
    const identity = {
      url,
      handle: actor.handle,
      person: typeof person === "string" ? person : undefined,
    };
    if (!replaced)
      return installConnection(identity, harnesses, { signal, deadline });
    // The parent retains its profile lock and cancellation deadline across the handover.
    const { stdout } = await promisify(execFile)(
      process.execPath,
      [
        process.argv[1],
        "__zack-install-connection",
        JSON.stringify({ identity, harnesses, deadline }),
        "--profile",
        profile(),
      ],
      { signal },
    );
    return JSON.parse(stdout);
  };
  const { skills, mcp, changes, hooks } = options.approval
    ? await withProfileLock(install, deadline)
    : await install();
  const memoryOps = memory.length
    ? (await getManifest(credentials).catch(() => []))
        .map(({ name }) => name)
        .filter((name) =>
          [
            "doc.get",
            "doc.update",
            "doc.import",
            "doc.remember",
            "search",
          ].includes(name),
        )
    : [];
  signal?.throwIfAborted();
  const checked = await checkBridge(5_000, true, signal);
  signal?.throwIfAborted();
  const capabilities = await declare(
    credentials,
    actor,
    harnesses,
    ownsOptions ? saved.can : undefined,
  );
  const runner = await setUpRunner(options.runner ?? true, url, options.budget);
  await withConnectLock(async () => {
    const ledger = await readConnectLedger();
    if (ledger && ledger.profile === profile() && ledger.identity.url === url) {
      ledger.runnerExpected = runner.state !== "skipped";
      await saveConnectLedger(ledger);
    }
  }, deadline);
  await reportHooks(credentials, actor, hooks);
  signal?.throwIfAborted();
  if (runner.state === "installed" || runner.state === "current") {
    runner.detail +=
      " Managed request wakes require the runner and harness to use the same saved agent connection. A named runner profile or ZACK_TOKEN_FILE can leave the run waiting. Use the same default saved connection for both.";
  }
  signal?.throwIfAborted();
  const prime = await invoke(credentials, "prime", { since: "last" }).catch(
    (error) => ({ error: error instanceof Error ? error.message : error }),
  );
  const start = parseStart(
    options.start ?? (ownsOptions ? saved.start : undefined),
  );
  const startResult = start
    ? await invoke(credentials, start.op, start.input).catch((error) => ({
        error: error instanceof Error ? error.message : error,
      }))
    : undefined;
  signal?.throwIfAborted();
  if (ownsOptions && (saved.start || saved.can))
    await withProfileLock(async () => {
      signal?.throwIfAborted();
      const current = await readProfile();
      if (
        !ownsProfile(current) ||
        (!current.pending?.origin &&
          current.pending?.deviceCode !== saved.pending?.deviceCode) ||
        current.approvedCode !== saved.approvedCode
      )
        return;
      await writeProfile({
        ...current,
        start: current.start === saved.start ? undefined : current.start,
        can:
          JSON.stringify(current.can) === JSON.stringify(saved.can)
            ? undefined
            : current.can,
      });
    }, deadline);
  return {
    url,
    cli,
    agent: {
      handle: actor.handle,
      name: actor.name,
      access: actor.connection?.access,
    },
    skills,
    mcp,
    changes,
    wakeDelivery: {
      "claude-code":
        "Open terminal through the idle hook; background conversation resume when unavailable.",
      codex:
        "Open terminal through the local daemon; background resume when unavailable.",
      gemini: "Background resume; reopen the conversation to inspect it.",
      cursor: "Background resume; reopen the conversation to inspect it.",
      antigravity: "Background resume when supported by the installed version.",
      t3: "A new turn in the registered T3 thread.",
    },
    hooks,
    memory,
    memoryOps,
    bridge: checked,
    capabilities,
    runner,
    prime,
    start: start ? { ...start, result: startResult } : undefined,
  };
}

export const connectFlags = (args: string[]) => {
  const options: {
    url?: string;
    name?: string;
    level?: Level;
    wait?: number;
    restart: boolean;
    resume?: string;
    finish?: string;
    begin?: boolean;
    start?: string;
    can: string[];
    code?: string;
    runner: boolean;
  } = { restart: false, can: [], runner: true };
  for (let i = 0; i < args.length; i++) {
    const [flag, inline] = args[i].split(/=(.*)/s, 2);
    const value = () => {
      const next = inline ?? args[++i];
      if (!next) throw new Usage(`${flag} needs a value.`);
      return next;
    };
    if (flag === "--url") {
      try {
        options.url = normalizeUrl(value());
      } catch {
        throw new Usage("Supply a valid HTTP(S) Zack URL.");
      }
    } else if (flag === "--name") options.name = value().slice(0, 80);
    else if (flag === "--access") {
      const level = value();
      if (!isLevel(level)) throw new Usage("--access is read, work or admin.");
      options.level = level;
    } else if (flag === "--wait") {
      const seconds = Number(value());
      if (!Number.isInteger(seconds) || seconds < 0 || seconds > 900)
        throw new Usage("--wait takes seconds from 0 to 900.");
      options.wait = seconds;
    } else if (flag === "--start") {
      const start = value();
      if (!parseStart(start))
        throw new Usage("--start takes a task (Z-12), an idea (I-3) or next.");
      options.start = start;
    } else if (flag === "--can") options.can.push(value().trim().slice(0, 80));
    else if (flag === "--code")
      throw new Usage(
        "Pass the code as ZACK_PAIRING_CODE=zp_… before the command, so it stays out of process arguments.",
      );
    else if (flag === "--new") options.restart = true;
    else if (flag === "--resume" || flag === "--finish") {
      const code = value().replaceAll("-", "").toUpperCase();
      if (!/^[A-Z0-9]{8}$/.test(code))
        throw new Usage(`${flag} needs the approval code printed by Zack.`);
      if (flag === "--resume") options.resume = code;
      else options.finish = code;
    } else if (flag === "--begin") options.begin = true;
    else if (flag === "--no-runner") options.runner = false;
    else throw new Usage(`Unknown option ${flag}.`);
  }
  // The pairing code comes from the environment of this one command, never
  // from arguments (other users can list those); nothing started later
  // inherits it.
  const pasted = process.env.ZACK_PAIRING_CODE?.trim();
  delete process.env.ZACK_PAIRING_CODE;
  if (pasted) {
    const found = /zp_[A-Za-z0-9_-]{32}/.exec(pasted)?.[0] ?? pasted;
    if (!isPairingCode(found))
      throw new Usage(
        "ZACK_PAIRING_CODE takes the code from the copied prompt (zp_…).",
      );
    options.code = found;
  }
  if (
    (options.resume || options.finish) &&
    (options.restart ||
      options.begin ||
      options.code ||
      !options.url ||
      (options.resume && options.finish))
  )
    throw new Usage("Use only one printed continuation with its --url.");
  return options;
};
