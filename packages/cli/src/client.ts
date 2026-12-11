import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { readdir, readFile, realpath, stat } from "node:fs/promises";
import { homedir, hostname } from "node:os";
import { dirname, join } from "node:path";
import { operationPath } from "@zack/client/source";
import type {
  Envelope,
  ErrorCode,
  ErrorDetails,
  ManifestEntry,
} from "@zack/core/contract";
import { embeddedVersion } from "./embedded.ts";
import { mkdir, rename, rm, rmdir, unlink, writeFile } from "./home-fs.ts";
import { keychainDelete, keychainGet, keychainSet } from "./keychain.ts";
import { trustedHttp } from "./trusted-http.ts";

export const directory = join(
  process.env.XDG_CONFIG_HOME || join(homedir(), ".config"),
  "zack",
);
export function profile() {
  const name = process.env.ZACK_PROFILE || "default";
  if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/.test(name))
    throw new Error(
      "Profile names use letters, numbers, hyphens and underscores.",
    );
  return name;
}
export const configPath = () =>
  join(
    directory,
    profile() === "default" ? "config.json" : `profile-${profile()}.json`,
  );
const staleAfter = 5 * 60_000;
export type Credentials = {
  url: string;
  token: string;
  skipUpdate?: boolean;
  cacheKey?: string;
  signal?: AbortSignal;
};

/** OAuth tokens of this installation's agent connection. */
export type OAuthTokens = {
  accessToken: string;
  refreshToken: string;
  expiresAt: number;
};
/** A device approval this profile is waiting for (short-lived). */
export type Pending = {
  /** Older profiles stored the request origin and setup options at the top level. */
  origin?: string;
  start?: string;
  can?: string[];
  name?: string;
  clientId: string;
  deviceCode: string;
  userCode: string;
  verificationUri: string;
  expiresAt: number;
  interval: number;
  /** New approvals can be redeemed only by the call that names this request. */
  bound?: boolean;
};
/**
 * The profile file (mode 0600). OAuth tokens live in the OS keychain when one
 * works (`oauth.store: "keychain"`), otherwise in this file.
 */
export type Profile = {
  url?: string;
  token?: string;
  oauth?: {
    clientId: string;
    store: "keychain" | "file";
    tokens?: OAuthTokens;
  };
  pending?: Pending;
  /** Approval whose credentials were stored, so setup can run separately. */
  approvedCode?: string;
  name?: string;
  /** From `zack connect`: applied once the human approved. */
  start?: string;
  can?: string[];
};

export class RemoteError extends Error {
  readonly code: ErrorCode;
  readonly hint?: string;
  constructor(
    code: ErrorCode,
    message: string,
    hint?: string,
    readonly details?: ErrorDetails,
  ) {
    super(message);
    this.code = code;
    this.hint = hint;
  }
}

export async function readJson(path: string) {
  try {
    return JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    if (
      error instanceof SyntaxError ||
      (error as NodeJS.ErrnoException).code === "ENOENT"
    )
      return null;
    throw error;
  }
}
export async function saveJson(path: string, data: unknown) {
  await mkdir(dirname(path), { recursive: true, mode: 0o700 });
  const temp = `${path}.${randomUUID()}.tmp`;
  try {
    await writeFile(temp, JSON.stringify(data), { mode: 0o600, flag: "wx" });
    await rename(temp, path);
  } finally {
    await rm(temp, { force: true });
  }
}
export function normalizeUrl(address: string) {
  const url = new URL(address);
  if (
    !["http:", "https:"].includes(url.protocol) ||
    url.username ||
    url.password ||
    url.search ||
    url.hash
  ) {
    throw new Error(
      "Provide an HTTP(S) Zack URL without credentials, query or fragment.",
    );
  }
  return url.href.replace(/\/+$/, "");
}
export async function readProfile(): Promise<Profile> {
  return (await readJson(configPath())) ?? {};
}
export async function writeProfile(next: Profile) {
  await saveJson(configPath(), next);
}
const account = () =>
  `${profile()}:${createHash("sha256").update(directory).digest("hex").slice(0, 24)}`;
export async function oauthTokens(saved: Profile, signal?: AbortSignal) {
  if (!saved.oauth) return null;
  if (saved.oauth.store === "file") return saved.oauth.tokens ?? null;
  const current = await keychainGet(account(), signal);
  try {
    if (current) return JSON.parse(current) as OAuthTokens;
    // Older versions shared a slot across config directories. Accept it only
    // when the token names this profile's client.
    const legacy = await keychainGet(profile(), signal);
    if (!legacy) return null;
    const tokens = JSON.parse(legacy) as OAuthTokens;
    const claims = JSON.parse(
      Buffer.from(
        tokens.accessToken.split(".")[1] ?? "",
        "base64url",
      ).toString(),
    );
    return claims.azp === saved.oauth.clientId ? tokens : null;
  } catch {
    return null;
  }
}
/** Stores fresh tokens: keychain first, else the 0600 profile file. */
export async function storeTokens(
  saved: Profile,
  clientId: string,
  tokens: OAuthTokens,
  signal?: AbortSignal,
) {
  const inKeychain = await keychainSet(
    account(),
    JSON.stringify(tokens),
    signal,
  );
  const next: Profile = {
    ...saved,
    token: undefined,
    oauth: inKeychain
      ? { clientId, store: "keychain" }
      : { clientId, store: "file", tokens },
  };
  await writeProfile(next);
  return next;
}
export async function logout() {
  const saved = await readProfile();
  if (saved.oauth && saved.url) {
    // Ends the connection on the server, so Zack shows it as disconnected.
    await getCredentials()
      .then(async (credentials) => {
        if (!credentials) return;
        const me = (await invoke(credentials, "me", {})) as {
          connection?: { id: string };
        };
        if (me.connection)
          await invoke(credentials, "connection.revoke", {
            id: me.connection.id,
          });
      })
      .catch(() => undefined);
    const tokens = await oauthTokens(saved);
    if (tokens)
      await fetchApi(saved.url, "/api/auth/oauth2/revoke", {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          token: tokens.refreshToken,
          token_type_hint: "refresh_token",
          client_id: saved.oauth.clientId,
        }),
      }).catch(() => undefined);
  }
  if (saved.oauth?.store === "keychain") await keychainDelete(account());
  await rm(configPath(), { force: true });
  // Keep the host, so `zack connect` alone reconnects.
  if (saved.url) await writeProfile({ url: saved.url });
}
/** Pass null to read only the saved profile; a URL takes precedence over the environment. */
export async function getConfig(explicitUrl?: string | null) {
  const saved = await readProfile();
  const override =
    explicitUrl === null ? undefined : (explicitUrl ?? process.env.ZACK_URL);
  const url = override || saved?.url;
  const sameOrigin =
    !override ||
    (!!saved?.url && URL.parse(override)?.href === URL.parse(saved.url)?.href);
  // A named profile holding an agent connection is that agent, even where
  // a person's ZACK_TOKEN is set (a harness started with their token).
  const envToken =
    explicitUrl === null || (profile() !== "default" && saved.oauth)
      ? undefined
      : process.env.ZACK_TOKEN;
  const file = process.env.ZACK_TOKEN_FILE;
  const fileToken =
    file &&
    process.env.ZACK_URL &&
    explicitUrl !== null &&
    (!explicitUrl ||
      normalizeUrl(explicitUrl) === normalizeUrl(process.env.ZACK_URL))
      ? validToken((await readFile(file, "utf8")).trim())
      : undefined;
  const token =
    fileToken ?? (envToken || (sameOrigin ? saved?.token : undefined));
  return {
    url: typeof url === "string" && url ? url : undefined,
    token: token ? validToken(token) : undefined,
    /** A browser-approved connection is stored for this host. */
    connected:
      fileToken === undefined && !envToken && sameOrigin && !!saved.oauth,
  };
}

const refreshDeadline = 60_000;
const staleLock = 2 * refreshDeadline;

async function recoverLock(lock: string) {
  const snapshot = await stat(lock).catch(() => undefined);
  if (!snapshot) return false;
  const entries = await readdir(lock).catch(() => []);
  const [name] = entries;
  const ownerFile =
    entries.length === 1 && /^owner-[a-f0-9-]+\.json$/.test(name)
      ? join(lock, name)
      : undefined;
  const owner = ownerFile && (await readJson(ownerFile));
  let dead = false;
  if (
    owner &&
    owner.host === hostname() &&
    Number.isSafeInteger(owner.pid) &&
    owner.pid > 0
  ) {
    try {
      process.kill(owner.pid, 0);
      return false;
    } catch (error) {
      dead = (error as NodeJS.ErrnoException).code === "ESRCH";
      if (!dead) return false;
    }
  }
  if (!dead && Date.now() - snapshot.mtimeMs <= staleLock) return false;
  try {
    const current = await stat(lock);
    if (current.ino !== snapshot.ino || current.mtimeMs !== snapshot.mtimeMs)
      return false;
    if (ownerFile) await unlink(ownerFile);
    else if (entries.length) return false;
    await rmdir(lock);
    return true;
  } catch (error) {
    if (
      ["ENOENT", "ENOTEMPTY"].includes(
        (error as NodeJS.ErrnoException).code ?? "",
      )
    )
      return false;
    throw error;
  }
}

export class ProfileBusy extends Error {}

/** Serialize device approval and OAuth refresh writes to the same profile. */
export function withProfileLock<T>(
  work: () => Promise<T>,
  deadline = Date.now() + 20_000,
) {
  return withOwnedLock(`${configPath()}.lock`, work, deadline);
}

export async function withOwnedLock<T>(
  lock: string,
  work: () => Promise<T>,
  deadline: number,
): Promise<T> {
  await mkdir(dirname(lock), { recursive: true, mode: 0o700 });
  const ownerFile = join(lock, `owner-${randomUUID()}.json`);
  for (;;) {
    try {
      await mkdir(lock, { mode: 0o700 });
      break;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
      if (await recoverLock(lock)) continue;
      if (Date.now() >= deadline)
        throw new ProfileBusy(
          `Another Zack process holds ${lock}. Remove this lock only if its owner has stopped.`,
        );
      await new Promise((resolve) =>
        setTimeout(resolve, Math.max(0, Math.min(150, deadline - Date.now()))),
      );
    }
  }
  try {
    await writeFile(
      ownerFile,
      JSON.stringify({ pid: process.pid, host: hostname() }),
      { flag: "wx", mode: 0o600 },
    );
  } catch (error) {
    await rmdir(lock).catch(() => undefined);
    throw error;
  }
  try {
    return await work();
  } finally {
    // If a successor reclaimed the lock, its owner file has a different name.
    const released = await unlink(ownerFile).then(
      () => true,
      (error: NodeJS.ErrnoException) => {
        if (error.code !== "ENOENT") throw error;
        return false;
      },
    );
    if (released) await rmdir(lock);
  }
}
/** Exchanges the refresh token; one process at a time per profile. */
async function refreshed(
  url: string,
  clientId: string,
  deadline?: number,
  signal?: AbortSignal,
): Promise<OAuthTokens> {
  const timeout = deadline === undefined ? refreshDeadline : 8_000;
  const pollBy =
    deadline === undefined ? undefined : deadline - timeout - 1_000;
  return withProfileLock(async () => {
    // Another process may have refreshed while this one waited.
    const current = await readProfile();
    if (current.url !== url || current.oauth?.clientId !== clientId)
      throw disconnected();
    const tokens = await oauthTokens(current, signal);
    signal?.throwIfAborted();
    if (!tokens) throw disconnected();
    if (tokens.expiresAt - Date.now() > 60_000) return tokens;
    if (pollBy !== undefined && Date.now() >= pollBy)
      throw new ProfileBusy(
        "The setup budget is too short to refresh the sign-in.",
      );
    const response = await fetchApi(
      url,
      "/api/auth/oauth2/token",
      {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          grant_type: "refresh_token",
          refresh_token: tokens.refreshToken,
          client_id: current.oauth.clientId,
          resource: `${url}/mcp`,
        }),
      },
      undefined,
      timeout,
    );
    const body = await response.json().catch(() => null);
    if (!response.ok || typeof body?.access_token !== "string") {
      if (response.status >= 400 && response.status < 500) throw disconnected();
      throw new Error(
        `Zack could not refresh the sign-in (HTTP ${response.status}).`,
      );
    }
    const next: OAuthTokens = {
      accessToken: body.access_token,
      refreshToken: body.refresh_token ?? tokens.refreshToken,
      expiresAt: Date.now() + (Number(body.expires_in) || 900) * 1000,
    };
    await storeTokens(current, clientId, next, signal);
    return next;
  }, pollBy);
}
export const disconnected = () =>
  new RemoteError(
    "unauthorized",
    "This agent is no longer connected to Zack (disconnected or expired).",
    "Run zack connect and send your human the approval link.",
  );

/**
 * The credential every command uses: `ZACK_TOKEN`, a saved `zk_` token, or
 * this installation's OAuth connection with a fresh access token.
 */
function validToken(token: string) {
  if (typeof token !== "string" || !token || /[^!-~]/.test(token))
    throw new Error("Invalid Zack credential format.");
  return token;
}
export async function getCredentials(
  signal?: AbortSignal,
  explicitUrl?: string | null,
  deadline?: number,
): Promise<Credentials | null> {
  const { url, token, connected } = await getConfig(explicitUrl);
  if (!url) return null;
  const origin = normalizeUrl(url);
  if (token) return { url: origin, token };
  if (!connected) return null;
  const loadTokens = async () => {
    const saved = await readProfile();
    if (!saved.url || normalizeUrl(saved.url) !== origin || !saved.oauth)
      return null;
    const tokens = await oauthTokens(saved, signal);
    signal?.throwIfAborted();
    return tokens ? { tokens, clientId: saved.oauth.clientId } : null;
  };
  // The keychain account is shared by approvals on one profile. A finish must
  // read its token and client ID together, before another approval can commit.
  const loaded =
    deadline === undefined
      ? await loadTokens()
      : await withProfileLock(loadTokens, deadline);
  if (!loaded) return null;
  let { tokens } = loaded;
  if (signal && deadline === undefined && tokens.expiresAt <= Date.now())
    throw new NetworkError(
      "The access token needs a normal CLI command to refresh.",
    );
  if (
    (!signal || deadline !== undefined) &&
    tokens.expiresAt - Date.now() < 60_000
  )
    tokens = await refreshed(origin, loaded.clientId, deadline, signal);
  return {
    url: origin,
    token: validToken(tokens.accessToken),
    cacheKey: `${profile()}:${loaded.clientId}`,
  };
}
/**
 * Credentials for a long-running `zack mcp` bridge: fresh per call (access
 * tokens are short-lived), but always the server and connection it started
 * with.
 */
export function bridgeCredentials(
  start: Credentials,
  load: () => Promise<Credentials | null> = getCredentials,
) {
  const pinned = identity(start);
  return async () => {
    const current = await load();
    if (current && identity(current) === pinned) return current;
    throw new RemoteError(
      "unauthorized",
      "Zack's sign-in changed since this MCP server started (other server, connection or logout).",
      "Start a new session so the zack MCP server restarts with the current sign-in.",
    );
  };
}
/** Server plus connection: the `zcn` claim of an OAuth token, else the token. */
function identity({ url, token }: Credentials) {
  let connection = token;
  try {
    const claims = JSON.parse(
      Buffer.from(token.split(".")[1] ?? "", "base64url").toString(),
    );
    if (typeof claims?.zcn === "string") connection = `zcn:${claims.zcn}`;
  } catch {}
  return `${url} ${connection}`;
}
/** Alias for other local services (runner): read the stored credential. */
export const readCredential = getCredentials;
export async function saveCredentials(credentials: Credentials) {
  await writeProfile({ url: credentials.url, token: credentials.token });
}

export async function request<T>(
  credentials: Credentials,
  path: string,
  input?: unknown,
  via = "cli",
  idempotencyKey?: string,
  session?: string,
): Promise<T> {
  const response = await fetchApi(
    credentials.url,
    path,
    {
      method: input === undefined ? "GET" : "POST",
      signal: credentials.signal,
      body: input === undefined ? undefined : JSON.stringify(input),
      headers: {
        "content-type": "application/json",
        "x-zack-via": via,
        ...(session ? { "x-zack-session": session } : {}),
        ...(idempotencyKey ? { "idempotency-key": idempotencyKey } : {}),
      },
    },
    credentials,
  );
  return responseData<T>(response);
}

export function backgroundCli(...args: string[]) {
  const child = spawn(
    process.execPath,
    [process.argv[1], ...args, "--profile", profile()],
    { detached: true, stdio: "ignore", windowsHide: true },
  );
  child.on("error", () => undefined);
  child.unref();
}
export async function installedCli() {
  const bin = await realpath(join(homedir(), ".local", "bin")).catch(
    () => undefined,
  );
  return bin && join(bin, process.platform === "win32" ? "zack.mjs" : "zack");
}
const checkedVersions = new Map<string, number>();
async function maintainVersion(url: string, version: string | null) {
  const day = Math.floor(Date.now() / 86_400_000);
  if (
    !version ||
    version === embeddedVersion ||
    checkedVersions.get(url) === day
  )
    return;
  checkedVersions.set(url, day);
  // Only maintain an installer-owned executable from its pinned distribution.
  if (
    process.env.ZACK_RUNNER_IMMUTABLE === "1" ||
    !trustedHttp(url) ||
    (await realpath(process.argv[1])) !== (await installedCli()) ||
    (await readFile(join(directory, "origin"), "utf8")).trim() !==
      new URL(url).origin
  )
    return;
  const key = createHash("sha256").update(url).digest("hex").slice(0, 24);
  await mkdir(directory, { recursive: true, mode: 0o700 });
  await writeFile(join(directory, `version-${key}-${day}`), "", {
    flag: "wx",
    mode: 0o600,
  });
  backgroundCli("__zack-auto-update");
  await rm(join(directory, `version-${key}-${day - 1}`), { force: true });
}

export class NetworkError extends Error {}

export function localSessionId() {
  const id =
    process.env.ZACK_SESSION_ID ??
    process.env.CODEX_THREAD_ID ??
    process.env.CLAUDE_CODE_SESSION_ID ??
    process.env.GEMINI_SESSION_ID ??
    process.env.T3CODE_THREAD_ID;
  return id && /^[A-Za-z0-9][A-Za-z0-9:_-]{0,255}$/.test(id) ? id : undefined;
}

export async function fetchApi(
  url: string,
  path: string,
  init?: RequestInit,
  auth?: string | Credentials,
  timeout = 15_000,
) {
  const token = typeof auth === "object" ? auth.token : auth;
  const headers = new Headers(init?.headers);
  if (token) headers.set("authorization", `Bearer ${validToken(token)}`);
  const api = token && path.startsWith("/api/v1/");
  if (api) headers.set("x-zack-cli-version", embeddedVersion);
  const session = localSessionId();
  if (
    token &&
    path.startsWith("/api/v1/") &&
    session &&
    !headers.has("x-zack-session")
  )
    headers.set("x-zack-session", session);
  try {
    const response = await fetch(`${url}${path}`, {
      ...init,
      headers,
      redirect: "error",
      signal: init?.signal
        ? AbortSignal.any([init.signal, AbortSignal.timeout(timeout)])
        : AbortSignal.timeout(timeout),
    });
    if (api && response.ok && !(typeof auth === "object" && auth.skipUpdate))
      void maintainVersion(url, response.headers.get("x-zack-version")).catch(
        () => undefined,
      );
    return response;
  } catch {
    throw new NetworkError(
      "Cannot reach Zack. Check ZACK_URL and your network, then run zack doctor.",
    );
  }
}

export async function responseData<T>(response: Response): Promise<T> {
  // A connection that breaks while the body streams is a network failure:
  // the write may have committed, so callers may repeat it with its key.
  let text: string;
  try {
    text = await response.text();
  } catch {
    throw new NetworkError(
      "The connection to Zack broke while reading the answer. Run the command again.",
    );
  }
  let result: Envelope<T> | null = null;
  try {
    result = JSON.parse(text);
  } catch {
    result = null;
  }
  if (!result)
    throw new Error(`Invalid server response (HTTP ${response.status}).`);
  if (!result.ok)
    throw new RemoteError(
      result.error.code,
      result.error.message,
      result.error.hint,
      { blockers: result.error.blockers, next: result.error.next },
    );
  return result.data;
}

/**
 * One call, one idempotency key. When the connection fails before an answer
 * arrives, the call is sent once more with the same key if the server treats
 * it as safe to repeat (a read, or an operation that accepts idempotencyKey):
 * a create that already happened is then answered with its first result.
 */
export async function invoke(
  credentials: Credentials,
  name: string,
  input: unknown,
  via?: string,
  session?: string,
) {
  const key = randomUUID();
  const send = () =>
    request(credentials, operationPath(name), input, via, key, session);
  try {
    return await send();
  } catch (error) {
    credentials.signal?.throwIfAborted();
    if (!(error instanceof NetworkError)) throw error;
    const entry = (await getManifest(credentials).catch(() => [])).find(
      (op) => op.name === name,
    );
    const properties = (entry?.input as { properties?: object } | undefined)
      ?.properties;
    if (
      entry?.kind !== "read" &&
      !(properties && "idempotencyKey" in properties)
    )
      throw error;
    return send();
  }
}

export async function getManifest(
  credentials: Credentials,
  refresh = false,
): Promise<ManifestEntry[]> {
  const path = manifestPath(credentials);
  const cached = await readJson(path);
  if (
    !refresh &&
    Array.isArray(cached?.manifest) &&
    Date.now() - cached.at < staleAfter
  )
    return cached.manifest;
  return (await refreshManifest(credentials)).manifest;
}

function manifestPath(credentials: Credentials) {
  const key = createHash("sha256")
    .update(credentials.url)
    .update(credentials.cacheKey ?? credentials.token)
    .digest("hex")
    .slice(0, 24);
  return join(directory, `ops-${key}.json`);
}

export async function refreshManifest(credentials: Credentials) {
  const path = manifestPath(credentials);
  const cached = await readJson(path);
  const response = await fetchApi(
    credentials.url,
    "/api/v1/ops",
    { signal: credentials.signal },
    credentials,
  );
  const manifest = await responseData<ManifestEntry[]>(response);
  if (!Array.isArray(manifest))
    throw new Error("Zack returned an invalid operation catalog.");
  const version = response.headers.get("x-zack-version");
  const fresh =
    cached?.version === version &&
    Date.now() - cached.at < staleAfter &&
    JSON.stringify(cached.manifest) === JSON.stringify(manifest);
  await saveJson(path, { at: Date.now(), version, manifest });
  return { manifest, version, fresh };
}

export async function uploadFile(credentials: Credentials, file: File) {
  const body = new FormData();
  body.set("file", file);
  const response = await fetchApi(
    credentials.url,
    "/api/v1/files",
    { method: "POST", body },
    credentials,
  );
  return responseData<{ id: string }>(response);
}
