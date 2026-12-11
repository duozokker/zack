import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import {
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  symlink,
  writeFile,
} from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { callOp, EventBus, schema } from "@zack/core";
import { createTestDb } from "@zack/core/testing";
import { eq } from "drizzle-orm";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";

/**
 * The owner's rule for connecting: one pasted prompt, then nothing. This
 * runs the real CLI with an empty HOME, no terminal and stdin closed against
 * a real server (Better Auth on PGlite) and counts what the output asks a
 * person to do. A prompt for input would hit end-of-file and fail.
 */
const state = vi.hoisted(() => ({
  runtime: undefined as { db: unknown; bus: unknown } | undefined,
  tokenDelay: 0,
  tokenPollAt: 0,
  lostToken: false,
  onPrime: undefined as (() => Promise<void>) | undefined,
  beforeRoute: undefined as
    | ((path: string, request: Request) => Promise<void>)
    | undefined,
}));
vi.mock("./runtime.server", () => ({ getRuntime: async () => state.runtime }));

vi.mock("./code-worker.server", async () => {
  const { executeCode } = await import(
    "../../../../packages/core/src/code/sandbox.ts"
  );
  return { executeInWorker: executeCode };
});

type Db = Awaited<ReturnType<typeof createTestDb>>["db"];
let database: Awaited<ReturnType<typeof createTestDb>>;
let server: Server;
let origin = "";
let cookie = "";
let home = "";
let sourceAddress = 0;
const cliRoot = resolve(__dirname, "../../../../packages/cli");
let cli = join(cliRoot, "src/main.ts");
let cliRuntime = "bun";
let cliPath = process.env.PATH;
let preload: string[] = [];

// Independent CLI scenarios each have their own fictional network address.
beforeEach(() => {
  sourceAddress++;
});

/** PGlite has one connection: Better Auth's queries join an open transaction. */
function shared(db: Db): Db {
  let open: Db | undefined;
  return new Proxy(db, {
    get(target, key) {
      if (key === "transaction" && !open)
        return (run: (tx: Db) => Promise<unknown>) =>
          target.transaction(async (tx) => {
            open = tx as unknown as Db;
            try {
              return await run(open);
            } finally {
              open = undefined;
            }
          });
      const source = open ?? target;
      const value = Reflect.get(source, key);
      return typeof value === "function" ? value.bind(source) : value;
    },
  });
}

/** The few routes `zack connect` uses, served by the app's own handlers. */
async function route(request: Request): Promise<Response> {
  const http = await import("./http.server");
  const path = new URL(request.url).pathname;
  await state.beforeRoute?.(path, request);
  if (path === "/api/auth/oauth2/token" && state.tokenDelay) {
    state.tokenPollAt = Date.now();
    await new Promise((resolve) => setTimeout(resolve, state.tokenDelay));
  }
  if (path.startsWith("/api/auth/")) {
    const response = await http.authRequest(request);
    if (path === "/api/auth/oauth2/token" && state.lostToken && response.ok)
      return new Response(null, { status: 502 });
    return response;
  }
  if (path === "/api/v1/op/prime" && state.onPrime) await state.onPrime();
  if (process.env.ZACK_REAL_HARNESS_TEST === "1" && path.startsWith("/cli/"))
    return (await import("./cli.server")).cliArtifact(path.slice(5));
  if (path === "/api/v1/pair") return http.pair(request);
  if (path === "/api/v1/ops") return http.getOps(request);
  if (path.startsWith("/api/v1/op/"))
    return http.postOp(request, path.slice("/api/v1/op/".length));
  if (path === "/mcp/code") return http.mcp(request, false, true);
  if (path.startsWith("/a/")) return http.agentLink(request, path.slice(3));
  if (path.startsWith("/skills/zack/"))
    return http.skill(path.slice("/skills/zack/".length));
  return new Response("Not found", { status: 404 });
}

beforeAll(async () => {
  server = createServer(async (incoming, outgoing) => {
    const chunks: Buffer[] = [];
    for await (const chunk of incoming) chunks.push(chunk as Buffer);
    const body = Buffer.concat(chunks);
    const headers = new Headers();
    for (const [key, value] of Object.entries(incoming.headers))
      if (typeof value === "string") headers.set(key, value);
    headers.set("x-forwarded-for", `192.0.2.${sourceAddress}`);
    const response = await route(
      new Request(`${origin}${incoming.url}`, {
        method: incoming.method,
        headers,
        body: body.length ? body : undefined,
      }),
    ).catch((error) => new Response(String(error), { status: 500 }));
    outgoing.writeHead(
      response.status,
      Object.fromEntries(response.headers.entries()),
    );
    outgoing.end(Buffer.from(await response.arrayBuffer()));
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("no port");
  origin = `http://127.0.0.1:${address.port}`;
  vi.stubEnv("BETTER_AUTH_URL", origin);
  vi.stubEnv("BETTER_AUTH_SECRET", "test-secret-test-secret-test-secret-00");
  vi.stubEnv("ZACK_ALLOWED_EMAILS", "toni@example.test");
  vi.stubEnv("ZACK_DEV_OTP", "424242");
  database = await createTestDb();
  state.runtime = { db: shared(database.db), bus: new EventBus() };
  const { getAuth } = await import("./auth.server");
  const post = (path: string, body: object) =>
    getAuth().then((auth) =>
      auth.handler(
        new Request(`${origin}/api/auth${path}`, {
          method: "POST",
          headers: { "content-type": "application/json", origin },
          body: JSON.stringify(body),
        }),
      ),
    );
  await post("/email-otp/send-verification-otp", {
    email: "toni@example.test",
    type: "sign-in",
  });
  const signIn = await post("/sign-in/email-otp", {
    email: "toni@example.test",
    otp: "424242",
  });
  cookie = signIn.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
  home = await mkdtemp(join(tmpdir(), "zack-paste-"));
  if (process.env.ZACK_REAL_HARNESS_TEST === "1") {
    // Exercise the shipped entry point. Source startup on a loaded host can
    // exhaust an interactive hook's deadline before its registration starts.
    execFileSync("bun", [join(cliRoot, "build.ts")], {
      cwd: home,
      env: {
        PATH: process.env.PATH,
        HOME: home,
        XDG_CONFIG_HOME: join(home, ".config"),
        XDG_RUNTIME_DIR: join(home, "run"),
      },
    });
    const manifest = JSON.parse(
      await readFile(join(cliRoot, "dist/manifest.json"), "utf8"),
    );
    const bin = join(home, ".local/bin");
    await mkdir(bin, { recursive: true });
    cli = join(bin, "zack");
    await writeFile(
      cli,
      await readFile(join(cliRoot, "dist", basename(manifest.bundle))),
      { mode: 0o755 },
    );
    cliRuntime = "node";
  } else {
    const bin = join(home, "harness-stubs");
    await mkdir(bin);
    for (const name of ["codex", "claude", "gemini", "agent", "agy", "t3"]) {
      await writeFile(
        join(bin, process.platform === "win32" ? name + ".cmd" : name),
        process.platform === "win32" ? "@exit /b 1" : "#!/bin/sh\nexit 1\n",
        { mode: 0o700 },
      );
    }
    cliPath =
      bin + (process.platform === "win32" ? ";" : ":") + process.env.PATH;
    const isolate = join(home, "isolate-parent.js");
    await writeFile(
      isolate,
      'Object.defineProperty(process, "ppid", { value: 1 });',
    );
    preload = ["--preload", isolate];
  }
}, 120_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await new Promise((done) => server?.close(done));
  await database?.close();
  if (home)
    await rm(home, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 200,
    });
});

/** Toni requests a preapproved code through the legacy operation. */
async function copyPrompt() {
  const { sessionIdentity } = await import("./auth.server");
  const actor = (await sessionIdentity(new Headers({ cookie }), false))?.actor;
  if (!actor) throw new Error("no session");
  return callOp(
    { db: state.runtime?.db as Db, actor, via: "ui", now: new Date(), origin },
    "connection.pair",
    {},
  );
}

/**
 * The command the playbook at the prompt's link tells a shell agent to run:
 * the code from the prompt goes into the environment, not the arguments.
 */
async function playbookCommand(link: string) {
  const text = await (await fetch(link)).text();
  const command =
    /ZACK_PAIRING_CODE=<CODE> ~\/\.local\/bin\/zack connect (--url \S+)$/m.exec(
      text,
    );
  if (!command) throw new Error(`No command in playbook:\n${text}`);
  return command[1].split(" ");
}

function zack(
  args: string[],
  extra: Record<string, string> = {},
  input?: object,
) {
  return new Promise<{ code: number | null; out: string }>((done) => {
    const child = spawn(cliRuntime, [...preload, cli, ...args], {
      // An empty home, no terminal, nothing to read from: like an agent.
      // Started in that home, Bun finds no developer's .env to load.
      cwd: home,
      stdio: ["pipe", "pipe", "pipe"],
      env: {
        PATH: cliPath,
        HOME: home,
        XDG_CONFIG_HOME: join(home, ".config"),
        ZACK_KEYCHAIN: "off",
        // A test must not install a service on the machine running it.
        ZACK_RUNNER: "off",
        ZACK_TEST_HOME: process.env.ZACK_TEST_HOME,
        ZACK_REAL_HARNESS_TEST: process.env.ZACK_REAL_HARNESS_TEST,
        ...extra,
      },
    });
    if (args[0] === "mcp" && input) {
      // A stdio client keeps the transport open until its call returns.
      child.stdout.once("data", () => child.stdin.end());
      child.stdin.write(`${JSON.stringify(input)}\n`);
    } else child.stdin.end(input ? JSON.stringify(input) : undefined);
    let out = "";
    child.stdout.on("data", (chunk) => {
      out += chunk;
    });
    child.stderr.on("data", (chunk) => {
      out += chunk;
    });
    child.on("close", (code) => done({ code, out }));
  });
}

/** What the output asks a person to do: approve, open, send, type. */
const askPatterns = [
  /NOT CONNECTED/,
  /Send your human/i,
  /Bitte bestätige/,
  /Open this link/i,
  /Enter .*token/i,
  /password/i,
];
const humanSteps = (out: string) =>
  askPatterns.filter((pattern) => pattern.test(out)).length;

it("connects from one pasted prompt with zero steps for the person", async () => {
  const copied = await copyPrompt();
  expect(copied.prompt).toContain(`${origin}/a/pair`);
  expect(copied.prompt).toContain(copied.code);
  const args = await playbookCommand(`${origin}/a/pair`);

  await mkdir(join(home, ".claude/CLAUDE.md"), { recursive: true });
  await mkdir(join(home, ".cursor"), { recursive: true });
  const ledger = join(home, ".config/zack/connect-install.json");
  state.beforeRoute = async (path, req) => {
    if (
      path.endsWith("/connection.update") &&
      (await req.clone().json()).wakeCheck
    )
      throw Error("Offline fixture");
  };
  const first = await zack(["connect", ...args], {
    ZACK_PAIRING_CODE: copied.code,
  }).finally(() => {
    state.beforeRoute = undefined;
  });
  expect(first.out).toContain("Connected to");
  expect(first.code, first.out).toBe(0);
  expect(humanSteps(first.out)).toBe(0);

  const pending = JSON.parse(await readFile(ledger, "utf8"));
  expect(pending.reportAfter).toBeDefined();
  pending.reportAfter = 0;
  await writeFile(ledger, JSON.stringify(pending));
  await zack(["prime"]);
  const connection = async () =>
    resultBody((await zack(["me", "--json"])).out).data.connection;
  await vi.waitFor(
    async () =>
      expect((await connection()).hooks).toMatchObject({
        "claude-code": "ready",
        cursor: "ready",
      }),
    { timeout: 15000 },
  );
  // Pasted again into the same agent: nothing happens, and it says so.
  const again = await zack(["connect", ...args], {
    ZACK_PAIRING_CODE: copied.code,
  });
  expect(again.code, again.out).toBe(0);
  expect(again.out).toContain("Already connected");
  expect(humanSteps(again.out)).toBe(0);
  expect((await zack(["hook", "remove"])).code).toBe(0);
  await vi.waitFor(async () => expect((await connection()).hooks).toEqual({}), {
    timeout: 15000,
  });
  const service = join(home, ".local/state/zack/runner/default");
  await mkdir(service, { recursive: true });
  await writeFile(join(service, "service.json"), '{"installed":true}');
  expect((await zack(["connect", "--remove"])).code).toBe(0);
  expect((await connection()).wakeCheck.runnerExpected).toBe(false);
}, 180_000);

it("relays one sentence and never asks for a token when a code is spent", async () => {
  const copied = await copyPrompt();
  const args = await playbookCommand(`${origin}/a/pair`);
  const { pairExchange } = await import("./pair.server");
  // Someone else used it first.
  await pairExchange(
    new Request(`${origin}/api/v1/pair`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ code: copied.code, client_name: "Erster" }),
    }),
    origin,
  );
  await rm(join(home, ".config"), { recursive: true, force: true });
  const result = await zack(["connect", ...args], {
    ZACK_PAIRING_CODE: copied.code,
  });
  expect(result.code).toBe(2);
  expect(result.out).toContain(
    "Copy a new prompt from Agents in Zack and give it to me.",
  );
  expect(result.out).not.toMatch(/Enter .*token|zk_/i);
}, 180_000);

it("leaves a person's own sign-in alone and connects the agent in its own profile", async () => {
  const { sessionIdentity } = await import("./auth.server");
  const actor = (await sessionIdentity(new Headers({ cookie }), false))?.actor;
  if (!actor) throw new Error("no session");
  const personal = (await callOp(
    { db: state.runtime?.db as Db, actor, via: "ui", now: new Date(), origin },
    "token.create",
    { name: "Tonis Skripte" },
  )) as { token: string };
  await rm(join(home, ".config"), { recursive: true, force: true });
  const copied = await copyPrompt();
  const args = await playbookCommand(`${origin}/a/pair`);
  const result = await zack(["connect", ...args], {
    ZACK_TOKEN: personal.token,
    ZACK_PAIRING_CODE: copied.code,
  });
  expect(result.code, result.out).toBe(0);
  expect(result.out).not.toContain("Already connected");
  expect(result.out).toContain("Profile agent");
  expect(humanSteps(result.out)).toBe(0);
  // The agent is a connection Toni can see and end; Toni's token still works.
  const list = (await callOp(
    { db: state.runtime?.db as Db, actor, via: "ui", now: new Date() },
    "connection.list",
    {},
  )) as { pairing: string | null }[];
  expect(list.some((row) => row.pairing === copied.id)).toBe(true);
  const me = await fetch(`${origin}/api/v1/op/me`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${personal.token}`,
      "content-type": "application/json",
    },
    body: "{}",
  });
  expect(me.status).toBe(200);
}, 180_000);

it("never overwrites a sign-in saved in a named profile", async () => {
  await rm(join(home, ".config"), { recursive: true, force: true });
  const dir = join(home, ".config", "zack");
  await mkdir(dir, { recursive: true });
  const saved = { url: origin, token: "zk_saved_by_a_person" };
  await writeFile(join(dir, "profile-work.json"), JSON.stringify(saved));
  const copied = await copyPrompt();
  const args = await playbookCommand(`${origin}/a/pair`);
  const result = await zack(["--profile", "work", "connect", ...args], {
    ZACK_PAIRING_CODE: copied.code,
  });
  expect(result.code, result.out).toBe(0);
  expect(result.out).toContain("Profile work-agent");
  expect(
    JSON.parse(await readFile(join(dir, "profile-work.json"), "utf8")),
  ).toEqual(saved);
  const agent = JSON.parse(
    await readFile(join(dir, "profile-work-agent.json"), "utf8"),
  );
  expect(agent.oauth).toBeDefined();
  expect(agent.token).toBeUndefined();
}, 180_000);

const decide = (code: string) =>
  fetch(`${origin}/api/v1/op/connection.decide`, {
    method: "POST",
    headers: { "content-type": "application/json", cookie, origin },
    body: JSON.stringify({ code, decision: "approve" }),
  });
async function startApproval(
  profile: string,
  start = "--begin",
  ...extra: string[]
) {
  const result = await zack([
    "--profile",
    profile,
    "connect",
    "--url",
    origin,
    start,
    "--wait",
    "0",
    "--no-runner",
    "--json",
    ...extra,
  ]);
  expect(result.code, result.out).toBe(10);
  const { data, next } = resultBody(result.out);
  expect(next).toEqual([
    `zack --profile ${profile} connect --url "${origin}" --resume ${data.code} --no-runner`,
  ]);
  expect(new URL(data.link).searchParams.get("user_code")).toBe(data.code);
  return data.code as string;
}
const resume = (profile: string, code: string, wait = "0") =>
  zack(
    [
      "--profile",
      profile,
      "connect",
      "--url",
      origin,
      "--resume",
      code,
      "--wait",
      wait,
      "--no-runner",
      "--json",
    ],
    { ZACK_URL: "https://other.example.test" },
  );
const finish = (
  profile: string,
  code: string,
  extra: Record<string, string> = {},
  runner = false,
) =>
  zack(
    [
      "--profile",
      profile,
      "connect",
      "--url",
      origin,
      "--finish",
      code,
      "--json",
      ...(runner ? [] : ["--no-runner"]),
    ],
    { ZACK_URL: "https://other.example.test", ...extra },
  );
async function waitForCode(profile: string, code: string) {
  const result = await resume(profile, code);
  return result.code === 10 && resultBody(result.out)?.data.state === "approved"
    ? finish(profile, code)
    : result;
}

it("resumes the same browser approval and stops on expiry, including a late click", async () => {
  const { schema } = await import("@zack/core");
  const code = await startApproval("expiry");
  const other = await startApproval("other-agent");
  expect((await decide(other)).ok).toBe(true);
  expect((await waitForCode("expiry", code)).code).toBe(10);
  expect((await waitForCode("other-agent", other)).code).toBe(0);
  await database.db
    .update(schema.deviceCode)
    .set({ expiresAt: new Date(Date.now() - 1_000), lastPolledAt: null })
    .where(eq(schema.deviceCode.userCode, code));
  const expired = await waitForCode("expiry", code);
  expect(expired.code, expired.out).toBe(2);
  expect(JSON.parse(expired.out).data).toMatchObject({ state: "expired" });
  expect(JSON.parse(expired.out).next).toEqual([]);
  expect((await decide(code)).ok).toBe(false);
  expect((await waitForCode("expiry", code)).code).toBe(2);
  const credentials = await zack(["--profile", "expiry", "me", "--json"]);
  expect(credentials.code).not.toBe(0);
}, 180_000);

it("gives concurrent starts on one profile separate requests and rejects stale continuations", async () => {
  const profile = "concurrent";
  const [first, second] = await Promise.all([
    startApproval(profile),
    startApproval(profile),
  ]);
  expect(first).not.toBe(second);

  const replacement = await startApproval(profile, "--new");
  expect([first, second]).not.toContain(replacement);
  // Approving an earlier link cannot allow its agent to consume the replacement.
  expect((await decide(first)).ok).toBe(true);
  for (const code of [first, second]) {
    const stale = await waitForCode(profile, code);
    expect(stale.code, stale.out).toBe(2);
    expect(JSON.parse(stale.out).data).toMatchObject({ state: "superseded" });
    expect(JSON.parse(stale.out).next).toEqual([]);
  }
  expect((await decide(replacement)).ok).toBe(true);
  const fresh = await waitForCode(profile, replacement);
  expect(fresh.code, fresh.out).toBe(0);
  // Neither older grant shares the current OAuth client or machine label.
  expect((await decide(second)).ok).toBe(true);
  const stillConnected = await zack(["--profile", profile, "me", "--json"]);
  expect(stillConnected.code, stillConnected.out).toBe(0);
}, 180_000);

it("receives an approved token even when the response outlasts the requested wait", async () => {
  const code = await startApproval("slow-confirmation");
  expect((await decide(code)).ok).toBe(true);
  state.tokenDelay = 1_500;
  try {
    const result = await resume("slow-confirmation", code, "1");
    expect(result.code, result.out).toBe(10);
    expect(state.tokenPollAt).toBeGreaterThan(0);
    expect(Date.now() - state.tokenPollAt).toBeLessThan(9_000);
    expect(resultBody(result.out).data.state).toBe("approved");
  } finally {
    state.tokenDelay = 0;
    state.tokenPollAt = 0;
  }
}, 180_000);

it.skipIf(
  process.platform !== "linux" ||
    existsSync("/.dockerenv") ||
    existsSync("/run/.containerenv"),
)(
  "installs the personal-machine runner from the saved approval profile",
  async () => {
    const name = "personal-machine";
    const code = await startApproval(name);
    expect((await decide(code)).ok).toBe(true);
    const bin = join(home, "fake-bin");
    const calls = join(home, "systemctl-calls");
    await mkdir(bin, { recursive: true });
    await writeFile(
      join(bin, "systemctl"),
      '#!/bin/sh\nprintf "%s\\n" "$*" >> "$ZACK_TEST_SYSTEMCTL"\n',
      { mode: 0o700 },
    );
    await writeFile(join(bin, "loginctl"), "#!/bin/sh\nprintf 'yes\\n'\n", {
      mode: 0o700,
    });
    const env = {
      PATH: `${bin}:${process.env.PATH}`,
      XDG_RUNTIME_DIR: join(home, "runtime"),
      ZACK_TEST_SYSTEMCTL: calls,
      ZACK_URL: "https://other.example.test",
      ZACK_RUNNER: "on",
    };
    const approved = await resume(name, code);
    expect(resultBody(approved.out).data.state).toBe("approved");
    const result = await finish(name, code, env, true);
    expect(result.code, result.out).toBe(0);
    expect(resultBody(result.out).data.runner.state, result.out).toBe(
      "installed",
    );
    expect(await readFile(calls, "utf8")).toContain("enable --now");
  },
  180_000,
);

function resultBody(out: string) {
  return JSON.parse(
    out
      .trim()
      .split("\n")
      .findLast((line) => line.startsWith("{")) ?? "null",
  );
}

const profilePath = (name: string) =>
  join(home, ".config", "zack", `profile-${name}.json`);
async function profileData(name: string) {
  return JSON.parse(await readFile(profilePath(name), "utf8"));
}

it("does not restore an older profile when connection setup finishes last", async () => {
  const name = "setup-race";
  const code = await startApproval(name, "--begin", "--start", "next");
  expect((await decide(code)).ok).toBe(true);
  // A later approval commits a different workspace while A is finishing prime.
  const path = profilePath(name);
  const newer = {
    url: "https://other.example.test",
    name: "Wave",
    oauth: { clientId: "newer", store: "file" },
  };
  state.onPrime = async () => {
    await writeFile(path, JSON.stringify(newer));
  };
  try {
    expect((await waitForCode(name, code)).code).toBe(0);
    expect(await profileData(name)).toEqual(newer);
  } finally {
    state.onPrime = undefined;
  }
}, 180_000);

it("preserves an outstanding approval when refreshing an earlier connection", async () => {
  const name = "pending-refresh";
  const first = await startApproval(name);
  expect((await decide(first)).ok).toBe(true);
  expect((await waitForCode(name, first)).code).toBe(0);
  const next = await startApproval(name, "--new");
  const saved = await profileData(name);
  saved.oauth.tokens.expiresAt = Date.now();
  await writeFile(profilePath(name), JSON.stringify(saved));
  expect((await zack(["--profile", name, "me", "--json"])).code).toBe(0);
  expect((await profileData(name)).pending?.userCode).toBe(next);
  expect((await decide(next)).ok).toBe(true);
  expect((await waitForCode(name, next)).code).toBe(0);
}, 180_000);

it("keeps the wait setting and returns before connection setup after approval", async () => {
  const name = "bounded-setup";
  const code = await startApproval(name);
  const pending = await resume(name, code);
  expect(JSON.parse(pending.out).next[0]).toContain("--wait 0");
  expect((await decide(code)).ok).toBe(true);
  let prime = false;
  state.onPrime = async () => {
    prime = true;
  };
  try {
    const result = await resume(name, code, "20");
    expect(result.code, result.out).toBe(10);
    expect(resultBody(result.out).next[0]).toContain(`--finish ${code}`);
    expect(prime).toBe(false);
    expect((await resume(name, code)).code).toBe(10);
    expect((await finish(name, code)).code).toBe(0);
    expect(prime).toBe(true);
  } finally {
    state.onPrime = undefined;
  }
}, 180_000);

it("requests a fresh link when the approved token response is lost in transit", async () => {
  const name = "lost-token";
  const code = await startApproval(name);
  expect((await decide(code)).ok).toBe(true);
  state.lostToken = true;
  try {
    const result = await resume(name, code);
    expect(result.code, result.out).toBe(2);
    expect(JSON.parse(result.out)).toMatchObject({
      data: { state: "interrupted" },
      next: [],
    });
    expect(result.out).toContain("fresh approval link");
  } finally {
    state.lostToken = false;
  }
}, 180_000);

it("finishes a saved approval even after a replacement link has been printed", async () => {
  const name = "saved-finish";
  const first = await startApproval(name, "--begin", "--can", "First approval");
  expect((await decide(first)).ok).toBe(true);
  expect(resultBody((await resume(name, first)).out).data.state).toBe(
    "approved",
  );
  const next = await startApproval(name, "--new", "--can", "Second approval");
  expect((await profileData(name)).approvedCode).toBe(first);
  const original = await finish(name, first);
  expect(original.code, original.out).toBe(0);
  expect(resultBody(original.out).data.capabilities).toContain(
    "First approval",
  );
  expect(resultBody(original.out).data.capabilities).not.toContain(
    "Second approval",
  );
  expect((await decide(next)).ok).toBe(true);
  expect((await resume(name, next)).code).toBe(10);
  expect((await finish(name, first)).code).toBe(2);
  const replacement = await finish(name, next);
  expect(replacement.code, replacement.out).toBe(0);
  expect(resultBody(replacement.out).data.capabilities).toContain(
    "Second approval",
  );
}, 180_000);

it("refuses a superseded finish before writing the harness ledger", async () => {
  const name = "superseded-finish";
  const code = await startApproval(name);
  expect((await decide(code)).ok).toBe(true);
  expect((await resume(name, code)).code).toBe(10);
  const ledger = join(home, ".config", "zack", "connect-install.json");
  const snapshot = () => (existsSync(ledger) ? readFile(ledger, "utf8") : null);
  const before = await snapshot();
  state.beforeRoute = async (path) => {
    if (path !== "/api/v1/op/actor.list") return;
    await writeFile(
      profilePath(name),
      JSON.stringify({
        url: "https://other.example.test",
        oauth: { clientId: "replacement", store: "file" },
      }),
    );
  };
  try {
    const result = await finish(name, code, { CLAUDECODE: "1" });
    expect(result.code, result.out).toBe(2);
    expect(resultBody(result.out).data.state).toBe("superseded");
    expect(await snapshot()).toBe(before);
  } finally {
    state.beforeRoute = undefined;
  }
}, 180_000);

it("recovers a connect-install lock after its owner is killed", async () => {
  const name = "dead-lock";
  const code = await startApproval(name);
  expect((await decide(code)).ok).toBe(true);
  expect((await resume(name, code)).code).toBe(10);
  const ledger = resolve(
    __dirname,
    "../../../../packages/cli/src/connect-ledger.ts",
  );
  const owner = spawn(
    "bun",
    [
      "--no-env-file",
      "-e",
      `import { withConnectLock } from ${JSON.stringify(ledger)}; await withConnectLock(async () => { console.log("locked"); await Bun.sleep(120_000); })`,
    ],
    {
      cwd: home,
      env: {
        PATH: process.env.PATH,
        HOME: home,
        XDG_CONFIG_HOME: join(home, ".config"),
      },
      stdio: ["ignore", "pipe", "ignore"],
    },
  );
  const exited = once(owner, "exit");
  try {
    const [message] = await Promise.race([
      once(owner.stdout, "data"),
      exited.then(() => {
        throw new Error("Lock owner did not start.");
      }),
    ]);
    expect(String(message).trim()).toBe("locked");
  } finally {
    owner.kill("SIGKILL");
    await exited;
  }
  const result = await finish(name, code);
  expect(result.code, result.out).toBe(0);
}, 180_000);

it("prints the same finish command when the shared setup budget runs out", async () => {
  const name = "finish-budget";
  const code = await startApproval(name);
  expect((await decide(code)).ok).toBe(true);
  await resume(name, code);
  let validatingAt = 0;
  state.beforeRoute = async (path) => {
    if (path === "/api/v1/op/me") validatingAt ||= Date.now();
    if (path === "/api/v1/op/me" || path === "/cli/manifest.json")
      await new Promise((resolve) => setTimeout(resolve, 13_500));
  };
  try {
    const deferred = await finish(name, code);
    expect(deferred.code, deferred.out).toBe(10);
    expect(validatingAt).toBeGreaterThan(0);
    expect(Date.now() - validatingAt).toBeLessThan(30_000);
    expect(resultBody(deferred.out).next).toEqual([
      `zack --profile ${name} connect --url "${origin}" --finish ${code} --no-runner`,
    ]);
  } finally {
    state.beforeRoute = undefined;
  }
  expect((await finish(name, code)).code).toBe(0);
}, 180_000);

function agentOp(
  op: string,
  headers: Record<string, string>,
  input: unknown = {},
) {
  return fetch(`${origin}/api/v1/op/${op}`, {
    method: "POST",
    headers: { "content-type": "application/json", ...headers },
    body: JSON.stringify(input),
  });
}

it("revokes the earlier grant after saving a lower-access replacement", async () => {
  const name = "lower-access";
  const list = async () =>
    (await (await agentOp("connection.list", { cookie, origin })).json())
      .data as { id: string; access: string }[];
  const existing = new Set((await list()).map(({ id }) => id));
  const first = await startApproval(name, "--begin", "--name", "Sternfarn");
  expect((await decide(first)).ok).toBe(true);
  const original = await waitForCode(name, first);
  expect(original.code, original.out).toBe(0);
  const handle = resultBody(original.out).data.agent.handle;
  const prior = (await profileData(name)).oauth;
  const firstToken = prior.tokens.accessToken;
  const oldMe = () => agentOp("me", { authorization: `Bearer ${firstToken}` });
  const next = await startApproval(
    name,
    "--new",
    "--name",
    "Sternfarn",
    "--access",
    "read",
  );
  expect((await oldMe()).ok).toBe(true);
  // Use the choice the browser preselects, including its lower access.
  const consent = (
    await (
      await agentOp("connection.request", { cookie, origin }, { code: next })
    ).json()
  ).data;
  expect(consent.currentAgent).toBe(handle);
  expect(consent.replacementAgent).toBe(handle);
  expect(consent.access).toBe("read");
  expect(
    (
      await agentOp(
        "connection.decide",
        { cookie, origin },
        {
          code: next,
          decision: "approve",
          agent: consent.currentAgent,
          access: consent.access,
          days: consent.days,
        },
      )
    ).ok,
  ).toBe(true);
  expect((await oldMe()).ok).toBe(true);
  // Fail issuance after the access-token claims have selected the replacement.
  const { sql } = await import("drizzle-orm");
  const pending = (await profileData(name)).pending;
  await database.db.execute(sql`
    create function fixture_fail_refresh() returns trigger language plpgsql
    as $$ begin raise exception 'Fixture issuance failed'; end; $$
  `);
  await database.db.execute(sql`
    create trigger fixture_fail_refresh before insert on oauth_refresh_token
    for each row execute function fixture_fail_refresh()
  `);
  try {
    const failed = await fetch(`${origin}/api/auth/oauth2/token`, {
      method: "POST",
      body: new URLSearchParams({
        grant_type: "urn:ietf:params:oauth:grant-type:device_code",
        client_id: pending.clientId,
        device_code: pending.deviceCode,
        resource: `${origin}/mcp`,
      }),
    });
    expect(failed.status).toBe(500);
    expect((await oldMe()).ok).toBe(true);
    expect((await list()).filter(({ id }) => !existing.has(id))).toHaveLength(
      1,
    );
  } finally {
    await database.db.execute(
      sql`drop trigger fixture_fail_refresh on oauth_refresh_token`,
    );
    await database.db.execute(sql`drop function fixture_fail_refresh()`);
  }
  expect(resultBody((await resume(name, next)).out).data.state).toBe(
    "approved",
  );
  expect((await oldMe()).status).toBe(401);
  expect(
    (
      await fetch(`${origin}/api/auth/oauth2/token`, {
        method: "POST",
        body: new URLSearchParams({
          grant_type: "refresh_token",
          client_id: prior.clientId,
          refresh_token: prior.tokens.refreshToken,
          resource: `${origin}/mcp`,
        }),
      })
    ).status,
  ).toBe(400);
  const result = await finish(name, next);
  expect(result.code, result.out).toBe(0);
  expect(resultBody(result.out).data.agent.handle).toBe(handle);
  expect((await oldMe()).status).toBe(401);
  const active = (await list()).filter(({ id }) => !existing.has(id));
  expect(active).toHaveLength(1);
  expect(active[0].access).toBe("read");
  const agents = (
    await (
      await agentOp(
        "actor.list",
        { cookie, origin },
        { kind: "agent", disabled: true },
      )
    ).json()
  ).data as { handle: string; name: string }[];
  expect(
    agents
      .filter(({ name }) => name === "Sternfarn")
      .map(({ handle }) => handle),
  ).toEqual([handle]);
}, 180_000);

it("publishes the whole skill after an interrupted staging attempt", async () => {
  const name = "staged-skill";
  const code = await startApproval(name);
  expect((await decide(code)).ok).toBe(true);
  expect((await resume(name, code)).code).toBe(10);
  const claudeHome = join(home, "claude-stage");
  const skills = join(claudeHome, "skills");
  const abandoned = join(skills, ".zack-stage-stopped");
  await mkdir(abandoned, { recursive: true });
  await writeFile(join(abandoned, "SKILL.md"), "Interrupted");
  expect(existsSync(join(skills, "zack", "SKILL.md"))).toBe(false);
  const result = await finish(name, code, {
    CLAUDECODE: "1",
    CLAUDE_CONFIG_DIR: claudeHome,
  });
  expect(result.code, result.out).toBe(0);
  expect(existsSync(join(skills, "zack", ".zack-skills-ledger.json"))).toBe(
    true,
  );
  expect(existsSync(join(skills, "zack", "references", "connect.md"))).toBe(
    true,
  );
}, 180_000);

it("does not contact the previous workspace when connecting to another origin", async () => {
  let received = 0;
  const deviceAuth: (string | null)[] = [];
  const previous = createServer((_request, response) => {
    received++;
    response.writeHead(200, {
      "content-type": "application/json",
    });
    response.end(
      JSON.stringify({
        ok: true,
        data: { kind: "agent", connection: { id: "previous", access: "work" } },
      }),
    );
  });
  await new Promise<void>((done) => previous.listen(0, "127.0.0.1", done));
  try {
    const address = previous.address();
    if (!address || typeof address === "string") throw new Error("no port");
    const previousOrigin = `http://127.0.0.1:${address.port}`;
    const name = "other-workspace";
    await mkdir(join(home, ".config", "zack"), { recursive: true });
    await writeFile(
      profilePath(name),
      JSON.stringify({
        url: previousOrigin,
        approvedCode: "PREVIOUS",
        oauth: {
          clientId: "previous-workspace",
          store: "file",
          tokens: {
            accessToken: "fixture-previous-access",
            refreshToken: "fixture-previous-refresh",
            expiresAt: Date.now() + 900_000,
          },
        },
      }),
    );
    state.beforeRoute = async (path, request) => {
      if (path === "/api/auth/device/code")
        deviceAuth.push(request.headers.get("authorization"));
    };
    const next = await startApproval(name, "--new");
    expect((await decide(next)).ok).toBe(true);
    expect((await waitForCode(name, next)).code).toBe(0);
    expect(received).toBe(0);
    expect(deviceAuth).toEqual([null]);
    expect((await fetch(`${previousOrigin}/api/v1/op/me`)).status).toBe(200);
  } finally {
    state.beforeRoute = undefined;
    await new Promise((done) => previous.close(done));
  }
}, 180_000);

async function deviceClient(clientName: string, softwareId?: string) {
  const response = await fetch(`${origin}/api/auth/oauth2/register`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      client_name: clientName,
      software_id: softwareId,
      grant_types: [
        "urn:ietf:params:oauth:grant-type:device_code",
        "refresh_token",
      ],
      token_endpoint_auth_method: "none",
    }),
  });
  expect(response.status).toBe(201);
  return (await response.json()).client_id as string;
}

const startDevice = (
  clientId: string,
  bearer?: string,
  resource = true,
  scope = "zack:read",
) =>
  fetch(`${origin}/api/auth/device/code`, {
    method: "POST",
    headers: {
      "x-zack-device-installation": "1",
      ...(bearer ? { authorization: `Bearer ${bearer}` } : {}),
    },
    body: new URLSearchParams({
      client_id: clientId,
      scope: `${scope} offline_access`,
      ...(resource ? { resource: `${origin}/mcp` } : {}),
    }),
  });

const redeemDevice = (clientId: string, code: string, resource = true) =>
  fetch(`${origin}/api/auth/oauth2/token`, {
    method: "POST",
    body: new URLSearchParams({
      grant_type: "urn:ietf:params:oauth:grant-type:device_code",
      device_code: code,
      client_id: clientId,
      ...(resource ? { resource: `${origin}/mcp` } : {}),
    }),
  });

async function approveDevice(code: string, agent?: string) {
  const response = await agentOp(
    "connection.decide",
    { cookie, origin },
    { code, decision: "approve", agent },
  );
  expect(response.ok).toBe(true);
  return (await response.json()).data.agent.handle as string;
}

async function issueDevice(
  clientId: string,
  previous?: string,
  scope?: string,
) {
  const response = await startDevice(clientId, undefined, true, scope);
  expect(response.ok).toBe(true);
  const grant = await response.json();
  const agent = await approveDevice(grant.user_code, previous);
  const issued = await redeemDevice(clientId, grant.device_code);
  expect(issued.status).toBe(200);
  const { access_token } = await issued.json();
  return { bearer: access_token as string, agent };
}

it("deduplicates ordinary reconnects and approvals with a stale replacement target", async () => {
  const name = "Moorfarn";
  const first = await issueDevice(await deviceClient(name));
  const other = await issueDevice(await deviceClient(name), first.agent);
  const active = () =>
    agentOp("connection.list", { cookie, origin })
      .then((response) => response.json())
      .then(({ data }) =>
        data.filter(
          (connection: { client: string }) => connection.client === name,
        ),
      );
  expect(
    (await agentOp("me", { authorization: `Bearer ${first.bearer}` })).status,
  ).toBe(401);
  expect(await active()).toHaveLength(1);
  const replacing = await deviceClient(name);
  const response = await startDevice(replacing, other.bearer);
  expect(response.ok).toBe(true);
  const grant = await response.json();
  await issueDevice(await deviceClient(name), first.agent);
  await approveDevice(grant.user_code, first.agent);
  expect((await redeemDevice(replacing, grant.device_code)).status).toBe(200);
  expect(await active()).toHaveLength(1);
}, 180_000);

it("keeps a bound answer pending until the replacement registers the same native session", async () => {
  const name = "Codex on fixture";
  const { bearer, agent } = await issueDevice(
    await deviceClient(name, "zack-cli"),
    undefined,
    "zack:work",
  );
  const auth = { authorization: `Bearer ${bearer}` };
  const details = {
    harness: "codex",
    machine: "fixture",
    session: "original",
    state: "idle",
  };
  const original = (
    await (await agentOp("session.touch", auth, details)).json()
  ).data;
  const me = (await (await agentOp("me", auth)).json()).data;
  expect(
    (
      await agentOp(
        "connection.update",
        { cookie, origin },
        { id: me.connection.id, wakeEnabled: false },
      )
    ).ok,
  ).toBe(true);
  const question = await agentOp(
    "request.takeover",
    { ...auth, "x-zack-session": "original" },
    {
      instruction: "Check the export",
      where: "Fixture",
      deadline: new Date(Date.now() + 3600000).toISOString(),
    },
  );
  expect(question.ok).toBe(true);
  const request = (await question.json()).data.id;
  const target = await database.db.query.actor.findFirst({
    where: (a, { eq }) => eq(a.handle, agent),
  });
  if (!target?.ownerId) throw Error("Missing fixture target");
  const [sender] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      name: "Fixture sender",
      handle: "wake-fixture-sender",
      ownerId: target.ownerId,
    })
    .returning();
  const source = await issueDevice(
    await deviceClient("Codex on origin-host", "zack-cli"),
    agent,
    "zack:work",
  );
  const released = await agentOp(
    "request.handoff",
    { authorization: `Bearer ${source.bearer}` },
    {
      target: `${agent}@fixture`,
      form: "question",
      need: "Which fixture export?",
      why: "Validate the fixture",
      done: "Name the export",
      deadline: new Date(Date.now() + 3600000).toISOString(),
    },
  );
  expect(released.ok).toBe(true);
  const pinned = (await released.json()).data;
  // Before machine addressing was restricted to one's own agent, another agent could be the asker.
  // This historic grant lets us check receiver access independently of the asker's read rights.
  await database.db
    .update(schema.request)
    .set({ requesterId: sender.id })
    .where(eq(schema.request.id, pinned.id));
  const client = await deviceClient(name, "zack-cli");
  const pending = await (
    await startDevice(client, bearer, true, "zack:work")
  ).json();
  await approveDevice(pending.user_code, agent);
  const issued = await redeemDevice(client, pending.device_code);
  expect(issued.ok).toBe(true);
  const replacement = {
    authorization: `Bearer ${(await issued.json()).access_token}`,
  };
  expect(
    (
      await agentOp(
        "request.answer",
        { cookie, origin },
        { id: request, reply: "Erledigt" },
      )
    ).ok,
  ).toBe(true);
  const other = (
    await (
      await agentOp("session.touch", replacement, {
        ...details,
        session: "other",
        receive: "start",
      })
    ).json()
  ).data;
  expect(other.batch.events).toEqual([]);
  expect(other.batch.enabled).toBe(false);
  const resumed = (
    await (
      await agentOp("session.touch", replacement, {
        ...details,
        lifecycle: "resume",
        receive: "start",
      })
    ).json()
  ).data;
  expect(resumed.id).toBe(original.id);
  expect(resumed.batch.events).toMatchObject([{ request }]);
  expect(
    (await agentOp("request.wait", replacement, { id: pinned.id, seconds: 0 }))
      .ok,
  ).toBe(false);
  const held = await database.db.query.request.findFirst({
    where: (r, { eq }) => eq(r.id, pinned.id),
  });
  expect(held).toMatchObject({
    decision: null,
    reviewerId: target.ownerId,
    handoff: { connectionId: me.connection.id },
  });
  const card = await database.db.query.inboxItem.findFirst({
    where: (r, { eq }) => eq(r.requestId, pinned.id),
  });
  expect(card).toMatchObject({ actorId: target.ownerId, clearedAt: null });
  expect(
    (
      await agentOp(
        "request.decide",
        { cookie, origin },
        { id: pinned.id, decision: "once" },
      )
    ).ok,
  ).toBe(true);
  expect(
    (await agentOp("request.wait", replacement, { id: pinned.id, seconds: 0 }))
      .ok,
  ).toBe(true);
}, 180000);

it.each(["resource", "revoked grant"])(
  "redeems a device replacement with %s handled",
  async (scenario) => {
    const name = scenario === "resource" ? "Abendfarn" : "Silberfarn";
    const { bearer, agent } = await issueDevice(await deviceClient(name));
    const client = await deviceClient(name);
    if (scenario === "resource") {
      const noResource = await startDevice(client, bearer, false);
      expect(noResource.status).toBe(400);
    }
    const start = await startDevice(client, bearer);
    expect(start.ok).toBe(true);
    const grant = await start.json();
    await approveDevice(grant.user_code, agent);
    if (scenario === "resource") {
      expect(
        (await redeemDevice(client, grant.device_code, false)).status,
      ).toBe(400);
      expect(
        (await agentOp("me", { authorization: `Bearer ${bearer}` })).ok,
      ).toBe(true);
    } else {
      const me = await agentOp("me", { authorization: `Bearer ${bearer}` });
      expect(me.ok).toBe(true);
      const { data } = await me.json();
      expect(
        (
          await agentOp(
            "connection.revoke",
            { cookie, origin },
            { id: data.connection.id },
          )
        ).ok,
      ).toBe(true);
    }
    expect((await redeemDevice(client, grant.device_code)).status).toBe(200);
  },
  180_000,
);

it("returns a person's takeover answer to the originating Codex stop hook", async () => {
  const copied = await copyPrompt();
  const connected = await zack(["connect", "--url", origin, "--no-runner"], {
    ZACK_PAIRING_CODE: copied.code,
  });
  expect(
    connected.code,
    connected.out.replace(/[A-Za-z0-9._-]{16,}/g, "[redacted]"),
  ).toBe(0);
  const session_id = crypto.randomUUID();
  const session = { session_id, cwd: home };
  const env = { CODEX_THREAD_ID: session_id };
  const started = await zack(["hook", "session-start", "codex"], env, session);
  expect(started.out).toContain("listener mode");
  const requested = await zack(
    [
      "request",
      "takeover",
      "--instruction",
      "Confirm the export",
      "--where",
      "Test workspace",
      "--deadline",
      new Date(Date.now() + 3600000).toISOString(),
      "--json",
    ],
    env,
  );
  expect(requested.code, requested.out).toBe(0);
  const request = JSON.parse(requested.out).data;
  const response = await fetch(origin + "/api/v1/op/request.answer", {
    method: "POST",
    headers: { cookie, origin, "content-type": "application/json" },
    body: JSON.stringify({ id: request.id, reply: "Erledigt" }),
  });
  expect(response.status, await response.text()).toBe(200);
  const other = await zack(
    ["hook", "session-start", "codex"],
    {},
    { session_id: crypto.randomUUID(), cwd: home },
  );
  expect(other.out).not.toContain(request.id);
  const stopped = await zack(["hook", "stop", "codex"], env, session);
  expect(JSON.parse(stopped.out)).toMatchObject({
    decision: "block",
    reason: expect.stringContaining(request.id),
  });
  const again = await zack(["hook", "stop", "codex"], env, session);
  expect(again.out).not.toContain(request.id);
}, 180000);

it("binds MCP writes to the Codex thread that called the tool", async () => {
  const grant = await copyPrompt();
  expect(
    (
      await zack(["connect", "--url", origin, "--no-runner"], {
        ZACK_PAIRING_CODE: grant.code,
      })
    ).code,
  ).toBe(0);
  const threadId = crypto.randomUUID();
  await zack(
    ["hook", "session-start", "codex"],
    {},
    { session_id: threadId, cwd: home },
  );
  const session = (await database.db.select().from(schema.harnessSession)).find(
    (row) => row.session === threadId,
  );
  expect(session).toBeDefined();
  for (const codeMode of [true, false]) {
    const input = {
      instruction: codeMode
        ? "Confirm the Code Mode report"
        : "Confirm the grouped MCP report",
      where: "Fixture workspace",
      deadline: new Date(Date.now() + 3600000).toISOString(),
    };
    const tool = codeMode
      ? {
          name: "execute",
          arguments: {
            code: `return await zack.request.takeover(${JSON.stringify(input)})`,
          },
        }
      : { name: "zack_request", arguments: { action: "takeover", ...input } };
    const call = await zack(
      codeMode ? ["mcp", "--code"] : ["mcp"],
      {},
      {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          ...tool,
          _meta: {
            threadId,
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {
              name: "test-client",
              version: "1",
            },
            "io.modelcontextprotocol/clientCapabilities": {},
          },
        },
      },
    );
    const { result, error } = JSON.parse(call.out);
    expect(error).toBeUndefined();
    expect(result?.isError, JSON.stringify(result)).not.toBe(true);
    const request = (await database.db.select().from(schema.request)).find(
      (row) => row.question.question === input.instruction,
    );
    expect(request).toBeDefined();
    expect(
      await database.db.select().from(schema.sessionSubject),
    ).toContainEqual(
      expect.objectContaining({ subject: request?.id, sessionId: session?.id }),
    );
  }
}, 180000);

async function release(dist: string) {
  const { version, bundle } = JSON.parse(
    await readFile(join(dist, "manifest.json"), "utf8"),
  );
  return {
    version,
    bytes: await readFile(join(dist, basename(bundle)), "utf8"),
  };
}
async function connectFixture(env: Record<string, string>) {
  const grant = await copyPrompt();
  const linked = await zack(["connect", "--url", origin, "--no-runner"], {
    ...env,
    ZACK_PAIRING_CODE: grant.code,
  });
  expect(linked.code).toBe(0);
}
async function installLegacy(dist: string) {
  await mkdir(join(home, ".config/zack"), { recursive: true });
  await writeFile(join(home, ".config/zack/origin"), origin);
  await writeFile(cli, (await release(dist)).bytes);
}
it.runIf(
  process.env.ZACK_UPGRADE_FROM && process.env.ZACK_REAL_HARNESS_TEST === "1",
)(
  "finishes legacy connect with current hooks and maintains a later runnerless CLI",
  async () => {
    vi.stubEnv("ZACK_CLI_DIST", join(cliRoot, "dist"));
    const { version, bytes } = await release(join(cliRoot, "dist"));
    await installLegacy(process.env.ZACK_UPGRADE_FROM!);
    try {
      await connectFixture({ CLAUDECODE: "1" });
      expect(
        await readFile(join(home, ".claude/settings.json"), "utf8"),
      ).toContain("__zack-idle-claude");
      // The next release arrives on a later day, after the legacy warning's daily marker expires.
      const config = join(home, ".config/zack");
      const markers = async () =>
        (await readdir(config)).filter((f) => f.startsWith("version-"));
      for (const file of await markers()) await rm(join(config, file));
      await writeFile(cli, bytes.replaceAll(version, "0.5.0+git.000000000000"));
      const immutable = { ZACK_RUNNER_IMMUTABLE: "1" }; // Inherited from the runner.
      const startup = { session_id: "immutable-fixture", source: "startup" };
      await zack(["hook", "session-start", "claude-code"], immutable, startup);
      expect(await markers()).toEqual([]);
      expect((await zack(["prime"])).code).toBe(0);
      await vi.waitFor(
        async () => expect((await readFile(cli, "utf8")) === bytes).toBe(true),
        { timeout: 20000 },
      );
    } finally {
      await writeFile(cli, bytes);
    }
  },
  60000,
);

it.runIf(process.env.ZACK_REAL_HARNESS_TEST === "1")(
  "upgrades at runner start and continues a takeover in the original Codex terminal",
  async () => {
    const p = process.env.PROOF_ROOT!;
    await writeFile(join(p, "fixture-cli-path"), cli);
    const modelUrl = (await readFile(join(p, "cc-mid/url"), "utf8")).trim();
    if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(modelUrl))
      throw Error("Expected loopback model");
    const codex = join(home, ".codex"),
      cwd = join(home, "project"),
      socket = join(p, "incident-mux.sock");
    await mkdir(codex, { recursive: true });
    await mkdir(cwd, { recursive: true });
    await mkdir(join(home, "run"), { recursive: true });
    const conf = `model = "gpt-5.4"
model_provider = "probe"
check_for_update_on_startup = false
[model_providers.probe]
name = "local proof"
base_url = "${modelUrl}/v1"
wire_api = "responses"
supports_websockets = false
[projects."${cwd}"]
trust_level = "trusted"
`;
    await writeFile(join(codex, "config.toml"), conf);
    const legacy = process.env.ZACK_UPGRADE_FROM;
    const published = join(cliRoot, "dist");
    if (legacy) {
      vi.stubEnv("ZACK_CLI_DIST", legacy);
      await installLegacy(legacy);
    }
    const claudeHome = join(home, "recorded-claude");
    await connectFixture({ CLAUDE_CONFIG_DIR: claudeHome, CODEX_HOME: codex });
    const env = {
      PATH: process.env.PATH!,
      HOME: home,
      XDG_CONFIG_HOME: join(home, ".config"),
      XDG_RUNTIME_DIR: join(home, "run"),
      CODEX_HOME: codex,
      ZACK_KEYCHAIN: "off",
      SHELL: "/bin/bash",
      TERM: "xterm-256color",
    };
    const config = join(home, "runner.json");
    await writeFile(config, JSON.stringify({ autoUpdate: !!legacy }));
    const launch = () =>
      spawn(cliRuntime, [cli, "runner", "start"], {
        cwd: home,
        env: { ...env, ZACK_RUNNER_CONFIG: config },
        stdio: "ignore",
      });
    const mux = (...args: string[]) =>
      execFileSync("tmux", ["-S", socket, ...args], { env, encoding: "utf8" });
    if (legacy) {
      mux(
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "setup",
        "-c",
        cwd,
        "codex",
      );
      try {
        const pane = () => expect(mux("capture-pane", "-pt", "setup"));
        const wait = { timeout: 30000, interval: 200 };
        await vi.waitFor(
          () => pane().toContain("Trust all and continue"),
          wait,
        );
        mux("send-keys", "-t", "setup", "Down", "Enter");
        await vi.waitFor(() => pane().not.toContain("Hooks need review"), wait);
      } finally {
        mux("kill-session", "-t", "setup");
      }
    }
    const before = await readFile(join(codex, "hooks.json"), "utf8");
    const settings = join(claudeHome, "settings.json");
    if (legacy) vi.stubEnv("ZACK_CLI_DIST", published);
    const served = Date.now();
    let service = launch();
    if (legacy) {
      expect((await once(service, "close"))[0]).toBe(75);
      service = launch();
      await vi.waitFor(
        async () =>
          expect(await readFile(settings, "utf8")).toContain(
            "__zack-idle-claude",
          ),
        { timeout: 30000, interval: 100 },
      );
      expect(await readFile(join(codex, "hooks.json"), "utf8")).toBe(before);
      console.info("Runner restart to current hooks (ms)", Date.now() - served);
    }
    const exit = once(service, "close");
    for (let i = 0; i < 80; i++) {
      const rows = await database.db.select().from(schema.worker);
      if (rows.some((r) => r.state === "ready")) break;
      await new Promise((r) => setTimeout(r, 500));
    }
    mux(
      "-f",
      "/dev/null",
      "new-session",
      "-d",
      "-x",
      "135",
      "-y",
      "40",
      "-c",
      cwd,
      "-s",
      "proof",
      "codex",
      "--no-alt-screen",
      "incident-fixture-412",
    );
    const until = async <T>(check: () => Promise<T | undefined>) => {
      for (let i = 0; i < 125; i++) {
        const terminal = mux("capture-pane", "-pt", "proof");
        if (
          terminal.includes("Hooks need review") &&
          terminal.includes("Trust all and continue")
        ) {
          if (legacy) throw Error("Codex requested review again after upgrade");
          mux("send-keys", "-t", "proof", "Down", "Enter");
        }

        const fixtureShellCall =
          terminal.includes("Would you like to run") &&
          terminal.includes("request takeover") &&
          terminal.includes("Yes, proceed");
        const fixtureMcpCall =
          terminal.includes("zack.execute(") &&
          terminal.includes("zack.request.takeover(") &&
          /› 1\. Allow\s+Run the tool and continue/.test(terminal);
        if (
          terminal.includes("Check the fixture export") &&
          (fixtureShellCall || fixtureMcpCall)
        )
          mux("send-keys", "-t", "proof", "Enter");
        const value = await check();
        if (value) return value;
        await new Promise((r) => setTimeout(r, 1600));
      }
      throw Error("Condition timed out");
    };
    try {
      const req = await until(async () =>
        (await database.db.select().from(schema.request)).find(
          (q) =>
            q.question.activity === "takeover" ||
            q.question.blocker.includes("fixture") ||
            JSON.stringify(q).includes("fixture export"),
        ),
      );
      const idleSession = await until(async () => {
        const row = (
          await database.db.select().from(schema.harnessSession)
        ).find((s) => s.state === "idle");
        const pane = mux("capture-pane", "-pt", "proof", "-S", "-100");
        return row &&
          pane.includes("INCIDENT-WAITING") &&
          pane.lastIndexOf("Worked for") >
            pane.lastIndexOf("INCIDENT-WAITING") &&
          !pane.includes("Running hook")
          ? row
          : undefined;
      });
      const lastSeenBeforeAnswer =
        process.env.ZACK_WAKE_TEST_WEEKEND === "1"
          ? new Date(Date.now() - 3 * 86400000).toISOString()
          : idleSession.lastSeen;
      if (process.env.ZACK_WAKE_TEST_WEEKEND === "1")
        await database.db
          .update(schema.harnessSession)
          .set({ lastSeen: lastSeenBeforeAnswer })
          .where(eq(schema.harnessSession.id, idleSession.id));
      const ans = await fetch(origin + "/api/v1/op/request.answer", {
        method: "POST",
        headers: { cookie, origin, "content-type": "application/json" },
        body: JSON.stringify({ id: req.id, reply: "Erledigt" }),
      });
      expect(ans.status).toBe(200);
      const answered = Date.now();

      const pane = await until(async () => {
        const t = mux("capture-pane", "-pt", "proof", "-S", "-160");
        return t.includes("INCIDENT-AFTER-ANSWER") ? t : undefined;
      });
      const observed = new Date().toISOString();
      await writeFile(join(p, "incident-real-pane.txt"), pane);
      const wakes = await until(async () => {
        const r = await database.db.select().from(schema.sessionWake);
        return r.some((w) => w.status === "delivered") ? r : undefined;
      });
      expect(
        wakes.some((w) => w.status === "delivered" && w.mode === "runner"),
      ).toBe(true);
      await writeFile(
        join(p, "live-incident-result.json"),
        JSON.stringify({
          id: req.id,
          lastSeenBeforeAnswer,
          answered: new Date(answered).toISOString(),
          observed,
          wakes: wakes.map((w) => [w.mode, w.status]),
        }),
      );
    } finally {
      const capture = mux("capture-pane", "-pt", "proof", "-S", "-160");
      await writeFile(join(p, "live-incident-final-pane.txt"), capture);
      mux("kill-session", "-t", "proof");
      service.kill("SIGTERM");
      try {
        execFileSync("codex", ["app-server", "daemon", "stop"], {
          env,
          cwd,
          stdio: "ignore",
          timeout: 12000,
        });
      } catch {}
      await Promise.race([exit, new Promise((r) => setTimeout(r, 5000))]);
    }
  },
  540000,
);

it.runIf(process.env.ZACK_REAL_HARNESS_TEST === "1").each([
  {
    name: "real harness continues a busy Claude",
    idle: false,
  },
  {
    name: "real harness continues an idle Claude terminal after the answer",
    idle: true,
  },
])(
  "$name",
  async ({ idle }) => {
    const d = join(process.env.PROOF_ROOT!, "cc-mid"),
      cwd = join(home, "project"),
      conf = join(home, ".claude"),
      socket = join(d, "mux.sock");
    for (const filename of ["req-id", "answered", "model-busy"]) {
      await rm(join(d, filename), { force: true });
    }
    await Promise.all(
      [cwd, conf, join(home, "run")].map((p) => mkdir(p, { recursive: true })),
    );
    await writeFile(
      join(conf, ".claude.json"),
      JSON.stringify({
        hasCompletedOnboarding: true,
        lastOnboardingVersion: "2.1.337",
        projects: { [cwd]: { hasTrustDialogAccepted: true } },
      }),
    );
    const copied = await copyPrompt();
    const linked = await zack(["connect", "--url", origin, "--no-runner"], {
      ZACK_PAIRING_CODE: copied.code,
      CLAUDE_CONFIG_DIR: conf,
    });
    expect(linked.code).toBe(0);
    const env = {
      PATH: process.env.PATH!,
      HOME: home,
      XDG_CONFIG_HOME: join(home, ".config"),
      XDG_RUNTIME_DIR: join(home, "run"),
      CLAUDE_CONFIG_DIR: conf,
      ANTHROPIC_BASE_URL: (await readFile(join(d, "url"), "utf8")).trim(),
      ANTHROPIC_AUTH_TOKEN: "local-fixture",
      CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
      DISABLE_AUTOUPDATER: "1",
      ZACK_KEYCHAIN: "off",
      SHELL: "/bin/bash",
      TERM: "xterm-256color",
    };
    const config = join(home, "runner.json");
    await writeFile(config, JSON.stringify({ autoUpdate: false }));
    const service = idle
      ? spawn(cliRuntime, [cli, "runner", "start"], {
          env: { ...env, ZACK_RUNNER_CONFIG: config },
          cwd,
          stdio: "ignore",
        })
      : undefined;
    const mode = idle ? "runner" : "stop";
    const mux = (...args: string[]) =>
      execFileSync("tmux", ["-S", socket, ...args], { env, encoding: "utf8" });
    mux(
      "-f",
      "/dev/null",
      "new-session",
      "-d",
      "-x",
      "135",
      "-y",
      "40",
      "-c",
      cwd,
      "-s",
      "proof",
      "claude",
      idle ? "idleturn-781" : "midturn-781",
    );
    const until = async <T>(check: () => Promise<T | undefined>) => {
      for (let i = 0; i < 120; i++) {
        const value = await check();
        if (value) return value;
        await new Promise((r) => setTimeout(r, 700));
      }
      throw Error("condition timed out");
    };
    const trace = () => mux("capture-pane", "-pt", "proof", "-S", "-180");
    const closed = idle && process.env.ZACK_WAKE_TEST_CLOSED === "1";
    let terminalClosed = false;
    try {
      const row = await until(async () => {
        const t = trace();
        await writeFile(join(d, "pane-live.txt"), t);
        if (
          t.includes("Choose the text style") ||
          t.includes("Press Enter to continue")
        )
          mux("send-keys", "-t", "proof", "Enter");
        else if (
          t.includes("Yes, I trust this folder") &&
          t.includes("No, exit")
        )
          mux("send-keys", "-t", "proof", "Down", "Enter");
        return (
          idle
            ? t.includes("MIDTURN-CLAUDE-BEFORE-STOP")
            : existsSync(join(d, "model-busy"))
        )
          ? (await database.db.select().from(schema.harnessSession)).find(
              (s) => s.state === (idle ? "idle" : "busy"),
            )
          : undefined;
      });
      const typing = idle && process.env.ZACK_WAKE_TEST_TYPING === "1";
      if (typing)
        mux("send-keys", "-t", "proof", "-l", "unsubmitted fixture draft");
      const requests: string[] = [];
      for (const instruction of typing
        ? ["Confirm the export", "Confirm the receipt"]
        : ["Confirm the export"]) {
        const requested = await zack(
          [
            "request",
            "takeover",
            "--instruction",
            instruction,
            "--where",
            "Test workspace",
            "--deadline",
            new Date(Date.now() + 3600000).toISOString(),
            "--json",
          ],
          { ZACK_SESSION_ID: row.session },
        );
        expect(requested.code).toBe(0);
        requests.push(JSON.parse(requested.out).data.id);
      }
      await writeFile(join(d, "req-id"), requests[0]);
      if (closed) {
        mux("send-keys", "-t", "proof", "/exit", "Enter");
        await until(async () => {
          try {
            mux("has-session", "-t", "proof");
            return undefined;
          } catch {
            return true;
          }
        });
        terminalClosed = true;
      }
      const replies = await Promise.all(
        requests.map((id) =>
          fetch(origin + "/api/v1/op/request.answer", {
            method: "POST",
            headers: { cookie, origin, "content-type": "application/json" },
            body: JSON.stringify({ id, reply: "Erledigt" }),
          }),
        ),
      );
      expect(replies.map((r) => r.status)).toEqual(requests.map(() => 200));
      const answered = new Date().toISOString();
      await writeFile(join(d, "answered"), answered);
      const pane = await until(async () => {
        let t: string;
        if (closed) {
          const log = (
            await database.db
              .select()
              .from(schema.sessionWake)
              .where(eq(schema.sessionWake.sessionId, row.id))
          ).find((w) => w.status === "delivered")?.reason;
          if (!log) return;
          t = await readFile(log, "utf8");
        } else t = trace();
        await writeFile(join(d, "pane-live.txt"), t);
        return t.includes("MIDTURN-CLAUDE-CONTINUED") ? t : undefined;
      });
      const observed = new Date().toISOString();
      const rows = await until(async () => {
        const receipts = await database.db.select().from(schema.sessionWake);
        return receipts.some((w) => w.status === "delivered" && w.mode === mode)
          ? receipts
          : undefined;
      });
      expect(
        rows.filter((w) => w.status === "delivered" && w.mode === mode),
      ).toHaveLength(1);
      expect(rows[0].mode).toBe(mode);
      const pointers = await database.db
        .select()
        .from(schema.sessionSignal)
        .where(eq(schema.sessionSignal.batch, rows[0].id));
      expect(pointers).toHaveLength(requests.length);
      if (typing) expect(pane).toContain("unsubmitted fixture draft");

      await writeFile(
        join(
          d,
          closed
            ? "closed-result.json"
            : idle
              ? "idle-result.json"
              : "result.json",
        ),
        JSON.stringify({
          answered,
          observed,
          ...(typing && { unsentDraftInTerminal: true }),
          pointers: pointers.length,
          mode: rows[0].mode,
          receipt: rows[0].status,
          session: row.session,
        }),
      );
      await writeFile(join(d, "pane-result.txt"), pane);
    } finally {
      service?.kill("SIGTERM");
      if (!terminalClosed) {
        await writeFile(join(d, "pane-final.txt"), trace());
        mux("kill-session", "-t", "proof");
      }
    }
  },
  320000,
);

it("a metadata-free CLI listener only prints the second cursor when the runner holds the first", async () => {
  const profileName = "listener-competition";
  const cli = (
    args: string[],
    env: Record<string, string> = {},
    input?: object,
  ) => zack(["--profile", profileName, ...args], env, input);
  const grant = await copyPrompt();
  expect(
    (
      await cli(["connect", "--url", origin, "--no-runner"], {
        ZACK_PAIRING_CODE: grant.code,
      })
    ).code,
  ).toBe(0);
  const native = crypto.randomUUID();
  const auth = {
    authorization: `Bearer ${(await profileData(profileName)).oauth.tokens.accessToken}`,
  };
  const registered = await agentOp("session.touch", auth, {
    session: native,
    harness: "codex",
    machine: "fixture",
    state: "idle",
  });
  expect(registered.ok).toBe(true);
  const session = (await database.db.select().from(schema.harnessSession)).find(
    (s) => s.session === native,
  );
  if (!session) throw new Error("Missing registered session");
  const connection = (
    await database.db.select().from(schema.agentConnection)
  ).find((c) => c.id === session.connectionId);
  if (!connection) throw new Error("Missing agent connection");
  const actor = (await database.db.select().from(schema.actor)).find(
    (a) => a.id === connection.agentId,
  );
  if (!actor) throw new Error("Missing agent");
  const ctx = {
    db: database.db,
    actor,
    connectionId: connection.id,
    harnessSession: native,
    via: "cli" as const,
    now: new Date(),
  };
  const ask = async () => {
    const row = await callOp(ctx, "request.takeover", {
      instruction: "Confirm the export",
      where: "Fixture",
      deadline: new Date(Date.now() + 3600000).toISOString(),
    });
    const answered = await agentOp(
      "request.answer",
      { cookie, origin },
      { id: row.id, reply: "Erledigt" },
    );
    expect(answered.ok).toBe(true);
    return row.id;
  };
  async function checkPrivateWait(request: string) {
    const op = async (
      name: string,
      input: unknown,
      headers: Record<string, string> = { cookie, origin },
    ) => {
      const response = await agentOp(name, headers, input);
      expect(response.status, name).toBe(200);
      return (await response.json()).data;
    };
    const actor = ctx.actor.handle;
    const { token } = await op("token.create", { actor, name: "Wait fixture" });
    const auth = { authorization: "Bearer " + token };
    const file = join(home, "wait-token");
    await writeFile(file, `${token}\n`, { mode: 0o600 });
    const env = { ZACK_URL: origin, ZACK_TOKEN_FILE: file };
    const ask = (name: string, input: unknown) => op(name, input, auth);
    vi.stubEnv(
      "ZACK_REQUEST_SECRET_KEY",
      Buffer.alloc(32, 7).toString("base64"),
    );
    await op("area.set", { area: "keys", enabled: true });
    await op("key.create", {
      bundle: "listener-fixture",
      purpose: "Wait regression",
      variables: ["FIXTURE_KEY"],
    });
    const input = { name: "listener-fixture", reason: "Wait", minutes: 5 };
    const batch = await ask("key.request", input);
    await op("request.answer", { id: batch.items[0].reviewId, verdict: "no" });
    for (const id of [request, batch.id, undefined]) {
      const scope = id ? { id } : { since: 0 };
      const direct = await ask("request.wait", { ...scope, seconds: 0 });
      const args = id
        ? ["request", "wait", id, "--until-answered"]
        : ["wait", "--since", "0"];
      const result = await zack([...args, "--json"], env);
      expect(result.code).toBe(0);
      expect(JSON.parse(result.out).data).toEqual(direct);
    }
    expect((await zack(["session", "list"], env)).out).toContain(
      "Listener mode · no agent connection",
    );
    await writeFile(file, "fixture-first\nfixture-second");
    const invalid = await zack(["me"], env);
    expect(invalid.code).not.toBe(0);
    expect(invalid.out).toContain("Invalid Zack credential format.");
    expect(invalid.out).not.toMatch(/fixture-first|fixture-second/);
  }

  const first = await ask();
  const reserved = await callOp(ctx, "session.receive", {
    session: session.id,
    mode: "runner",
    request: first,
  });
  expect(reserved.events.map((e) => e.request)).toEqual([first]);
  // These explicit targets must fail even though a standalone shell can listen.
  // Provide only the test runtime and a stub harness to this subprocess.
  const isolated = join(home, "listener-bin");
  await mkdir(isolated, { recursive: true });
  await symlink(process.execPath, join(isolated, "node"));
  await symlink(
    execFileSync("bun", ["-e", "process.stdout.write(process.execPath)"], {
      cwd: home,
      encoding: "utf8",
    }),
    join(isolated, "bun"),
  );
  await writeFile(join(isolated, "claude"), "#!/bin/sh\nexit 88\n", {
    mode: 0o700,
  });
  for (const id of [native, "missing-thread"]) {
    const invalid = await cli(
      ["request", "wait", first, "--until-answered", "--resume", "claude", id],
      { PATH: isolated },
    );
    expect(invalid.code).not.toBe(0);
    expect(invalid.out).toContain("registered session");
  }
  const polling = new Promise<void>((resolve) => {
    state.beforeRoute = async (path) => {
      if (path === "/api/v1/op/request.wait") resolve();
    };
  });
  const waiter = spawn(
    "bun",
    [
      resolve(__dirname, "../../../../packages/cli/src/main.ts"),
      "--profile",
      profileName,
      "wait",
      "--since",
      String(reserved.events[0].cursor - 1),
      "--json",
    ],
    {
      cwd: home,
      env: {
        HOME: home,
        XDG_CONFIG_HOME: join(home, ".config"),
        XDG_RUNTIME_DIR: join(home, "run"),
        PATH: process.env.PATH,
        ZACK_KEYCHAIN: "off",
        ZACK_TEST_HOME: process.env.ZACK_TEST_HOME,
      },
      stdio: ["ignore", "pipe", "pipe"],
      timeout: 60000,
    },
  );
  let output = "";
  waiter.stdout.on("data", (c) => (output += c));
  waiter.stderr.resume();
  const exited = once(waiter, "close");
  try {
    await Promise.race([
      polling,
      exited.then(() => {
        throw new Error("Listener exited before polling");
      }),
    ]);
    const second = await ask();
    expect((await exited)[0]).toBe(0);
    expect(JSON.parse(output).summary).toContain("Zack reference data.");
    expect(JSON.parse(output).data.events[0].sender).toBeTruthy();
    expect(output).not.toContain(first);
    expect(output).toContain(second);
    expect(JSON.parse(output).data.events[0]).toMatchObject({
      request: second,
      read: "request.wait",
    });
    expect(JSON.parse(output).data.events[0]).not.toHaveProperty("outcome");
    expect(output).not.toContain("Erledigt");
    const delivered = (
      await database.db.select().from(schema.sessionSignal)
    ).filter((row) => row.cursor >= reserved.events[0].cursor);
    expect(delivered.map((r) => r.status).sort()).toEqual([
      "claimed",
      "delivered",
    ]);
    await database.db
      .update(schema.sessionWake)
      .set({ at: new Date(+ctx.now - 65000).toISOString() })
      .where(eq(schema.sessionWake.id, reserved.id!));
    // The following two requests are a later fixture hour for this same listener.
    for (const id of [first, second])
      await database.db
        .update(schema.request)
        .set({ createdAt: new Date(+ctx.now - 3600001).toISOString() })
        .where(eq(schema.request.id, id));
    for (const mode of ["focused", "feed"]) {
      const request = await ask();
      const last = await database.db.query.agentSignal.findFirst({
        where: eq(schema.agentSignal.requestId, request),
      });
      const hold = await callOp(
        { ...ctx, now: new Date() },
        "session.receive",
        { session: session.id, mode: "runner", cursors: [last!.cursor] },
      );
      expect(hold.id).toBeTruthy();
      let attempts = 0;
      state.beforeRoute = async (path) => {
        if (path !== "/api/v1/op/session.receive" || ++attempts !== 2) return;
        for (const state of ["busy", "idle"] as const)
          await callOp(ctx, "session.touch", {
            machine: "fixture",
            session: native,
            harness: "codex",
            state,
          });
        expect(
          (
            await callOp(ctx, "session.receipt", {
              batch: hold.id!,
              status: "handed",
            })
          ).accepted,
        ).toBe(false);
        await database.db
          .update(schema.sessionWake)
          .set({ at: new Date(Date.now() - 59000).toISOString() })
          .where(
            eq(
              schema.sessionWake.sessionId,
              delivered.find((row) => row.status === "delivered")!.sessionId,
            ),
          );
      };
      const args =
        mode === "focused"
          ? ["request", "wait", request, "--until-answered"]
          : ["wait", "--since", String(last!.cursor - 1)];
      const result = await cli([...args, "--json"]);
      expect(result.code).toBe(0);
      expect(result.out).toContain(request);
      expect(attempts).toBeGreaterThanOrEqual(2);
    }
    await database.db
      .delete(schema.agentSignal)
      .where(eq(schema.agentSignal.requestId, first));
    const args = ["request", "wait", first, "--until-answered", "--json"];
    const decided = await cli(args);
    expect(decided.code).toBe(0);
    expect(decided.out).toContain("Erledigt");
    await checkPrivateWait(second);
  } finally {
    state.beforeRoute = undefined;
    waiter.kill();
  }
}, 100000);
