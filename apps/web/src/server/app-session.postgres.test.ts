import { randomBytes } from "node:crypto";
import { createDb, EventBus } from "@zack/core";
import { sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

/**
 * The desktop app's approval of a device code, on real Postgres with a pool:
 * the decision and the connection's grant binding commit together. An agent
 * polling from another connection in between sees the request pending, and
 * an operation that rolls back leaves it pending. PGlite has one session, so
 * the pool and the operation's transaction cannot be told apart there.
 *
 * Runs when ZACK_TEST_POSTGRES_URL names a server where this user may create
 * a database; it makes its own and drops it again.
 */
const admin = process.env.ZACK_TEST_POSTGRES_URL;

const state = vi.hoisted(() => ({
  runtime: undefined as { db: unknown; bus: unknown } | undefined,
  /** Runs right after the app's device decision, inside the operation. */
  between: undefined as (() => Promise<void>) | undefined,
}));
vi.mock("./runtime.server", () => ({ getRuntime: async () => state.runtime }));
vi.mock("@tanstack/react-start/server", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  setCookie: () => {},
  setResponseHeaders: () => {},
}));
vi.mock("./grants.server", async (importOriginal) => {
  const real = await importOriginal<typeof import("./grants.server")>();
  return {
    ...real,
    createGrants: async (...args: Parameters<typeof real.createGrants>) => {
      const grants = await real.createGrants(...args);
      return {
        ...grants,
        decideDevice: async (
          ...decide: Parameters<typeof grants.decideDevice>
        ) => {
          const decided = await grants.decideDevice(...decide);
          await state.between?.();
          return decided;
        },
      };
    },
  };
});

const origin = "http://localhost:4312";
const name = `zack_t_${randomBytes(6).toString("hex")}`;
let database: ReturnType<typeof createDb> | undefined;
/** Another pool, as the agent's poll would use. */
let other: ReturnType<typeof createDb> | undefined;
let app = "";
let addresses = 0;

async function auth(
  path: string,
  body: Record<string, unknown>,
  form = false,
  extra: Record<string, string> = {},
) {
  const { getAuth } = await import("./auth.server");
  return (await getAuth()).handler(
    new Request(`${origin}/api/auth${path}`, {
      method: "POST",
      headers: {
        "content-type": form
          ? "application/x-www-form-urlencoded"
          : "application/json",
        origin,
        "x-forwarded-for": `198.18.0.${++addresses % 250}`,
        ...extra,
      },
      body: form
        ? new URLSearchParams(body as Record<string, string>)
        : JSON.stringify(body),
    }),
  );
}

async function op(name: string, input: object) {
  const { postOp } = await import("./http.server");
  const response = await postOp(
    new Request(`${origin}/api/v1/op/${name}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${app}`,
      },
      body: JSON.stringify(input),
    }),
    name,
  );
  return { status: response.status, body: await response.json() };
}

async function deviceRequest(client: string) {
  const registered = await (
    await auth("/oauth2/register", {
      client_name: client,
      grant_types: ["urn:ietf:params:oauth:grant-type:device_code"],
      token_endpoint_auth_method: "none",
    })
  ).json();
  const device = await (
    await auth(
      "/device/code",
      {
        client_id: registered.client_id,
        scope: "zack:work offline_access",
        resource: `${origin}/mcp`,
      },
      true,
    )
  ).json();
  const shown = await op("connection.request", { code: device.user_code });
  expect(shown.status, JSON.stringify(shown.body)).toBe(200);
  return {
    client: registered.client_id as string,
    userCode: device.user_code as string,
    deviceCode: device.device_code as string,
  };
}

/** The agent's poll (RFC 8628), through Better Auth on the pool. */
async function poll(request: { client: string; deviceCode: string }) {
  return (
    await auth(
      "/oauth2/token",
      {
        grant_type: "urn:ietf:params:oauth:grant-type:device_code",
        device_code: request.deviceCode,
        client_id: request.client,
        resource: `${origin}/mcp`,
      },
      true,
    )
  ).json() as Promise<{ access_token?: string; error?: string }>;
}

/** What another connection sees of the request right now. */
async function seen(deviceCode: string) {
  if (!other) throw new Error("no second connection");
  const rows = (await other.db.execute(
    sql`select status, user_id from device_code where device_code = ${deviceCode}`,
  )) as unknown as { status: string; user_id: string | null }[];
  return rows[0];
}

const decide = (userCode: string) =>
  op("connection.decide", {
    code: userCode,
    decision: "approve",
    name: "Poolbot",
    access: "work",
    days: 1,
  });

describe.skipIf(!admin)("the app's approval on a Postgres pool", () => {
  beforeAll(async () => {
    if (!admin) return;
    vi.stubEnv("BETTER_AUTH_URL", origin);
    vi.stubEnv("BETTER_AUTH_SECRET", "test-secret-test-secret-test-secret-01");
    vi.stubEnv("ZACK_ALLOWED_EMAILS", "owner@example.test");
    vi.stubEnv("ZACK_DEV_OTP", "424242");
    const root = createDb(admin);
    await root.db.execute(sql.raw(`create database ${name}`));
    await root.close();
    const url = new URL(admin);
    url.pathname = `/${name}`;
    database = createDb(url.toString());
    await database.migrate();
    other = createDb(url.toString());
    state.runtime = { db: database.db, bus: new EventBus() };
    await auth("/email-otp/send-verification-otp", {
      email: "owner@example.test",
      type: "sign-in",
    });
    const signed = await auth(
      "/sign-in/email-otp",
      { email: "owner@example.test", otp: "424242" },
      false,
      { "x-zack-app-device": "poolbox" },
    );
    app = (await signed.json()).appSession.token;
    expect(app).toMatch(/^zk_/);
  }, 120_000);
  afterAll(async () => {
    vi.unstubAllEnvs();
    await other?.close();
    await database?.close();
    if (!admin) return;
    const root = createDb(admin);
    await root.db.execute(
      sql.raw(`drop database if exists ${name} with (force)`),
    );
    await root.close();
  });

  it("keeps the request pending for every other connection until the connection commits", async () => {
    const request = await deviceRequest("Pool-Agent");
    type Answer = { access_token?: string; error?: string };
    const first: { early?: Answer | "blocked" } = {};
    let late: Promise<{ access_token?: string; error?: string }> | undefined;
    state.between = async () => {
      expect((await seen(request.deviceCode))?.status).toBe("pending");
      // A poll now must not take the approval before its binding exists.
      late = poll(request);
      first.early = await Promise.race([
        late,
        new Promise<"blocked">((done) =>
          setTimeout(() => done("blocked"), 2000),
        ),
      ]);
    };
    try {
      const decided = await decide(request.userCode);
      expect(decided.status, JSON.stringify(decided.body)).toBe(200);
    } finally {
      state.between = undefined;
    }
    // Answered at once (pending), or held until the commit: never the grant.
    const early = first.early;
    if (early && early !== "blocked")
      expect(["authorization_pending", "slow_down"]).toContain(early.error);
    const answer = await late;
    expect(answer?.error).not.toBe("invalid_grant");
    expect((await seen(request.deviceCode))?.status ?? "issued").not.toBe(
      "pending",
    );
    // The agent's next polls get its tokens.
    let issued: { access_token?: string; error?: string } | undefined = answer;
    for (let i = 0; i < 12 && !issued?.access_token; i++) {
      expect(issued?.error).not.toBe("invalid_grant");
      await new Promise((done) => setTimeout(done, 1000));
      issued = await poll(request);
    }
    expect(issued?.access_token, JSON.stringify(issued)).toBeTruthy();
  }, 120_000);

  it("leaves the request pending when the operation rolls back", async () => {
    const request = await deviceRequest("Rollback-Agent");
    state.between = async () => {
      throw new Error("rolled back after the decision");
    };
    try {
      const decided = await decide(request.userCode);
      expect(decided.status).not.toBe(200);
    } finally {
      state.between = undefined;
    }
    const row = await seen(request.deviceCode);
    expect(row?.status).toBe("pending");
    expect(row?.user_id).toBeTruthy();
    // It can still be approved, once.
    expect((await decide(request.userCode)).status).toBe(200);
  }, 120_000);
});
