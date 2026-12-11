import {
  authenticateTokenRecord,
  callOp,
  EventBus,
  type InvitationMail,
  schema,
} from "@zack/core";
import { createTestDb } from "@zack/core/testing";
import { t } from "@zack/i18n";
import { eq, getTableName, type Table } from "drizzle-orm";
import { afterAll, afterEach, beforeAll, expect, it, vi } from "vitest";

/**
 * Who may pair and approve an agent: the signed-in app only. That is the web
 * app on its browser session, or the desktop app on the app session that its
 * own email-code sign-in returns, and nothing else does. A token a person
 * created and handed out and every agent token stay refused. Real Better Auth
 * on PGlite, real requests through the app's own handlers.
 */
const state = vi.hoisted(() => ({
  runtime: undefined as { db: unknown; bus: unknown } | undefined,
  /** Cookies Better Auth handed to TanStack Start for the page response. */
  cookiesSet: [] as string[],
  /** Tables written while counting. */
  inserted: [] as string[],
  /** Tables written on the pool while an operation's transaction was open. */
  poolWrites: [] as string[],
}));
vi.mock("./runtime.server", () => ({ getRuntime: async () => state.runtime }));
vi.mock("@tanstack/react-start/server", async (importOriginal) => ({
  ...(await importOriginal<object>()),
  setCookie: (name: string) => void state.cookiesSet.push(name),
  setResponseHeaders: () => {},
}));

type Db = Awaited<ReturnType<typeof createTestDb>>["db"];
const origin = "http://localhost:4311";
let database: Awaited<ReturnType<typeof createTestDb>>;
let cookie = "";
let addresses = 0;

/**
 * Transactions begun on the pool while an operation held its write
 * transaction. In production each runs on another connection, and a write
 * transaction there waits for ever for the write lock the operation holds.
 */
let pooled = 0;

/** PGlite has one connection: Better Auth's queries join an open transaction. */
function shared(db: Db): Db {
  let open: Db | undefined;
  return new Proxy(db, {
    get(target, key) {
      if (key === "transaction" && open) pooled++;
      if (key === "insert")
        return (table: Table) => {
          state.inserted.push(getTableName(table));
          if (open) state.poolWrites.push(getTableName(table));
          return (open ?? target).insert(table);
        };
      if (key === "update" && open)
        return (table: Table) => {
          state.poolWrites.push(getTableName(table));
          return (open as Db).update(table);
        };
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

async function auth(
  path: string,
  body: Record<string, unknown>,
  form = false,
  extra: Record<string, string> = {},
): Promise<Response> {
  const { getAuth } = await import("./auth.server");
  return (await getAuth()).handler(
    new Request(`${origin}/api/auth${path}`, {
      method: "POST",
      headers: {
        "content-type": form
          ? "application/x-www-form-urlencoded"
          : "application/json",
        origin,
        // Each request from its own address: these endpoints are rate-limited.
        "x-forwarded-for": `192.0.2.${++addresses % 250}`,
        ...extra,
      },
      body: form
        ? new URLSearchParams(body as Record<string, string>)
        : JSON.stringify(body),
    }),
  );
}

type Credential = { cookie: string } | { bearer: string };
const headersFor = (credential: Credential): Record<string, string> =>
  "cookie" in credential
    ? { cookie: credential.cookie }
    : { authorization: `Bearer ${credential.bearer}` };

/** One operation over HTTP, as the web app, the desktop app or an agent sends it. */
async function op(
  credential: Credential,
  name: string,
  input: object = {},
  extra: Record<string, string> = {},
) {
  const { postOp } = await import("./http.server");
  const response = await postOp(
    new Request(`${origin}/api/v1/op/${name}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        ...headersFor(credential),
        ...extra,
      },
      body: JSON.stringify(input),
    }),
    name.split("?", 1)[0],
  );
  const envelope = await response.json();
  return {
    status: response.status,
    headers: response.headers,
    body: envelope.ok ? envelope.data : envelope,
  };
}

const browser = () => ({ cookie });

const sessions = async () =>
  (await database.db.select().from(schema.session)).length;
const appSessions = async () =>
  (
    await database.db
      .select()
      .from(schema.apiToken)
      .where(eq(schema.apiToken.appSession, true))
  ).length;

/** The email-code sign-in; the desktop app names its device in a header. */
async function codeSignIn(
  email: string,
  device?: string,
  otp = "424242",
): Promise<Response> {
  await auth("/email-otp/send-verification-otp", { email, type: "sign-in" });
  return auth(
    "/sign-in/email-otp",
    { email, otp },
    false,
    device === undefined
      ? {}
      : { "x-zack-app-device": encodeURIComponent(device) },
  );
}

/**
 * The desktop app's sign-in: the code's verification returns the app session
 * itself, and no browser session outlives it.
 */
async function appSession(device = "testbox") {
  const before = await sessions();
  const response = await codeSignIn("owner@example.test", device);
  const body = await response.json();
  expect(response.status, JSON.stringify(body)).toBe(200);
  expect(response.headers.getSetCookie()).toEqual([]);
  expect(await sessions()).toBe(before);
  return body.appSession as { id: string; token: string; name: string };
}

/** An agent asks to connect (`zack connect`): a device request to approve. */
async function deviceRequest(name: string) {
  const registered = await (
    await auth("/oauth2/register", {
      client_name: name,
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
  expect(device.user_code, JSON.stringify(device)).toBeTruthy();
  return {
    client: registered.client_id as string,
    userCode: device.user_code as string,
    deviceCode: device.device_code as string,
  };
}

beforeAll(async () => {
  vi.stubEnv("BETTER_AUTH_URL", origin);
  vi.stubEnv("BETTER_AUTH_SECRET", "test-secret-test-secret-test-secret-00");
  vi.stubEnv("ZACK_ALLOWED_EMAILS", "owner@example.test");
  vi.stubEnv("ZACK_DEV_OTP", "424242");
  database = await createTestDb();
  state.runtime = { db: shared(database.db), bus: new EventBus() };
  await auth("/email-otp/send-verification-otp", {
    email: "owner@example.test",
    type: "sign-in",
  });
  const signIn = await auth("/sign-in/email-otp", {
    email: "owner@example.test",
    otp: "424242",
  });
  cookie = signIn.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
  expect(cookie).toContain("session_token");
}, 60_000);
afterEach(() => {
  vi.useRealTimers();
});
afterAll(async () => {
  vi.unstubAllEnvs();
  await database?.close();
});

/** The three operations, each with an input it would accept from the app. */
const gated = async () => {
  const pending = await deviceRequest("Gate-Agent auf testbox");
  return [
    ["connection.pair", {}],
    ["connection.request", { code: pending.userCode }],
    ["connection.decide", { code: pending.userCode, decision: "decline" }],
  ] as const;
};

it("refuses a token a person created for every browser-only operation", async () => {
  const personal = await op(browser(), "token.create", { name: "Skript" });
  expect(personal.status).toBe(200);
  expect(personal.body.appSession).toBe(false);
  for (const [name, input] of await gated()) {
    const refused = await op({ bearer: personal.body.token }, name, input);
    expect(refused.status, name).toBe(403);
    expect(refused.body.error.code, name).toBe("forbidden");
  }
});

it("refuses an agent's token for every browser-only operation", async () => {
  const agent = await op(browser(), "agent.create", { handle: "gatebot" });
  expect(agent.status, JSON.stringify(agent.body)).toBe(200);
  const token = await op(browser(), "token.create", {
    name: "Agent",
    actor: "gatebot",
  });
  expect(token.status).toBe(200);
  for (const [name, input] of await gated()) {
    const refused = await op({ bearer: token.body.token }, name, input);
    expect(refused.status, name).toBe(403);
    expect(refused.body.error.code, name).toBe("forbidden");
  }
});

it("lets the app session pair, review and approve an agent like the web app", async () => {
  const app = await appSession();
  const before = await sessions();

  const paired = await op({ bearer: app.token }, "connection.pair");
  expect(paired.status, JSON.stringify(paired.body)).toBe(200);
  expect(paired.body.code).toMatch(/^zp_/);
  expect(paired.body.prompt).toContain(`${origin}/a/pair`);

  const pending = await deviceRequest("Claude Code auf appbox");
  const request = await op({ bearer: app.token }, "connection.request", {
    code: pending.userCode,
  });
  expect(request.status, JSON.stringify(request.body)).toBe(200);
  expect(request.body.clientName).toBe("Claude Code auf appbox");

  pooled = 0;
  state.cookiesSet.length = 0;
  state.inserted.length = 0;
  state.poolWrites.length = 0;
  const decided = await op({ bearer: app.token }, "connection.decide", {
    code: pending.userCode,
    decision: "approve",
    name: "Appbot",
    access: "work",
    days: 30,
  });
  expect(decided.status, JSON.stringify(decided.body)).toBe(200);
  // No second write transaction: on a pool it would wait for the
  // decision's write lock and never return.
  expect(pooled).toBe(0);
  // The decision is written in the operation's transaction, not on the
  // pool: it commits or rolls back with the connection (on real Postgres:
  // app-session.postgres.test.ts).
  expect(state.poolWrites).not.toContain("device_code");
  // The approval borrows no session: none is written, none refreshed or
  // cached into a cookie, none sent back.
  expect(state.inserted).not.toContain("session");
  expect(state.cookiesSet).toEqual([]);
  expect(decided.headers.getSetCookie()).toEqual([]);
  // Better Auth honours the approval: the agent gets its tokens.
  const issued = await (
    await auth(
      "/oauth2/token",
      {
        grant_type: "urn:ietf:params:oauth:grant-type:device_code",
        device_code: pending.deviceCode,
        client_id: pending.client,
        resource: `${origin}/mcp`,
      },
      true,
    )
  ).json();
  expect(issued.access_token, JSON.stringify(issued)).toBeTruthy();
  const listed = await op({ bearer: app.token }, "connection.list");
  expect(
    listed.body.some(
      (row: { client: string; access: string }) =>
        row.client === "Claude Code auf appbox" && row.access === "work",
    ),
  ).toBe(true);
  expect(await sessions()).toBe(before);

  const declined = await deviceRequest("Codex auf appbox");
  expect(
    (
      await op({ bearer: app.token }, "connection.request", {
        code: declined.userCode,
      })
    ).status,
  ).toBe(200);
  state.inserted.length = 0;
  const denied = await op({ bearer: app.token }, "connection.decide", {
    code: declined.userCode,
    decision: "decline",
  });
  expect(denied.status).toBe(200);
  expect(denied.headers.getSetCookie()).toEqual([]);
  expect(state.inserted).not.toContain("session");
  expect(state.cookiesSet).toEqual([]);
  expect(await sessions()).toBe(before);
});

it("leaves a browser authorization to the browser: the app session cannot decide it", async () => {
  const client = (await (
    await auth("/oauth2/register", {
      client_name: "Browser-Agent",
      redirect_uris: ["http://127.0.0.1:9/cb"],
      grant_types: ["authorization_code", "refresh_token"],
      response_types: ["code"],
      token_endpoint_auth_method: "none",
    })
  ).json()) as { client_id: string };
  const { getAuth } = await import("./auth.server");
  const login = await (await getAuth()).handler(
    new Request(
      `${origin}/api/auth/oauth2/authorize?${new URLSearchParams({
        response_type: "code",
        client_id: client.client_id,
        redirect_uri: "http://127.0.0.1:9/cb",
        scope: "zack:work",
        state: "s1",
        code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        code_challenge_method: "S256",
        resource: `${origin}/mcp`,
      })}`,
      { redirect: "manual" },
    ),
  );
  const signed = new URL(login.headers.get("location") ?? "", origin).search;
  expect(signed).toContain("sig=");
  const authorization = signed.slice(1);
  const app = await appSession("oauthbox");
  // The app may show it, so the person knows to open it in the browser.
  const shown = await op({ bearer: app.token }, "connection.request", {
    authorization,
  });
  expect(shown.status, JSON.stringify(shown.body)).toBe(200);
  expect(shown.body.clientName).toBe("Browser-Agent");
  for (const decision of ["approve", "decline"] as const) {
    const refused = await op({ bearer: app.token }, "connection.decide", {
      authorization,
      decision,
      ...(decision === "approve"
        ? { name: "Browserbot", access: "work", days: 30 }
        : {}),
    });
    expect(refused.status, decision).toBe(403);
    expect(refused.body.error.message).toBe(
      "Diese Anfrage bestätigst du im Browser: Öffne dort den Link deines Agents.",
    );
  }
  const { createGrants } = await import("./grants.server");
  await expect(
    (await createGrants(new Headers(), "someone")).decideAuthorization(
      authorization,
      { approve: true, scope: "zack:work" },
    ),
  ).rejects.toMatchObject({ code: "forbidden" });
  // Nothing was consented or issued for that client.
  expect(
    await database.db
      .select()
      .from(schema.oauthConsent)
      .where(eq(schema.oauthConsent.clientId, client.client_id)),
  ).toEqual([]);
  // The browser still can: its consent returns to the agent.
  const decided = await op(browser(), "connection.decide", {
    authorization,
    decision: "approve",
    name: "Browserbot",
    access: "work",
    days: 30,
  });
  expect(decided.status, JSON.stringify(decided.body)).toBe(200);
});

it("lists the browser-only operations to the app session and nobody else's token, and no way to mint one", async () => {
  const { getOps } = await import("./http.server");
  const catalog = async (credential: Credential) =>
    (
      (
        await (
          await getOps(
            new Request(`${origin}/api/v1/ops?prefix=connection.`, {
              headers: headersFor(credential),
            }),
          )
        ).json()
      ).data as { name: string }[]
    ).map((entry) => entry.name);
  const app = await appSession("catalogbox");
  const personal = await op(browser(), "token.create", { name: "Katalog" });
  expect(await catalog({ bearer: app.token })).toContain("connection.pair");
  expect(await catalog({ bearer: personal.body.token })).not.toContain(
    "connection.pair",
  );
  for (const credential of [{ bearer: app.token }, browser()])
    expect(
      (
        (
          await (
            await getOps(
              new Request(`${origin}/api/v1/ops?prefix=token.`, {
                headers: headersFor(credential),
              }),
            )
          ).json()
        ).data as { name: string }[]
      ).map((entry) => entry.name),
    ).not.toContain("token.app-session");
});

it("gives the app session the browser approval prompt in its requested language", async () => {
  const { onboardingPrompt } = await import("./http.server");
  const app = await appSession("promptbox");
  for (const [language, opening] of [
    ["en", "Connect to Zack"],
    ["de", "Verbinde dich mit Zack"],
  ]) {
    const response = onboardingPrompt(
      new Request(`${origin}/api/v1/onboarding.prompt`, {
        headers: {
          authorization: `Bearer ${app.token}`,
          "accept-language": language,
        },
      }),
    );
    expect(response.status).toBe(200);
    const body = (await response.json()).data;
    expect(body.link).toBe(`${origin}/a`);
    expect(body.prompt).toContain(`${opening} (${origin})`);
    expect(body.prompt).toContain("--begin --wait 0");
    expect(body.prompt).not.toContain("zp_");
  }
});

it("mints an app session from the desktop's own code sign-in, and returns no cookie", async () => {
  state.cookiesSet.length = 0;
  const app = await appSession("mint box");
  expect(app.name).toBe("Desktop-App · mint box");
  expect(app.token).toMatch(/^zk_/);
  // Better Auth handed no session cookie to the page response either.
  expect(state.cookiesSet).toEqual([]);
  expect((await op({ bearer: app.token }, "me")).status).toBe(200);
  // It shows in the token list as the desktop app on that device.
  const listed = await op(browser(), "token.list");
  expect(listed.body).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        name: "Desktop-App · mint box",
        appSession: true,
      }),
    ]),
  );
  // A wrong code mints nothing.
  const before = await appSessions();
  const wrong = await codeSignIn("owner@example.test", "wrongbox", "000000");
  expect(wrong.status).not.toBe(200);
  expect(await appSessions()).toBe(before);
});

it("mints no app session from an established web session", async () => {
  const before = await appSessions();
  // The operation that once did is gone, for a cookie and for every token.
  const app = await appSession("doorbox");
  const after = await appSessions();
  expect(after).toBe(before + 1);
  for (const credential of [browser(), { bearer: app.token }]) {
    const refused = await op(credential, "token.app-session", {
      device: "elsewhere",
    });
    expect(refused.status).toBe(404);
  }
  // Better Auth's own session endpoint on a web session, with the header.
  const { getAuth } = await import("./auth.server");
  const session = await (await getAuth()).handler(
    new Request(`${origin}/api/auth/get-session`, {
      headers: { cookie, "x-zack-app-device": "doorbox" },
    }),
  );
  expect(session.status).toBe(200);
  expect(await session.json()).not.toHaveProperty("appSession");
  expect(await appSessions()).toBe(after);
  // The plain code sign-in, as the web app does it: a cookie, no app session.
  const plain = await codeSignIn("owner@example.test");
  expect(plain.headers.getSetCookie().join(";")).toContain("session_token");
  expect(await plain.json()).not.toHaveProperty("appSession");
  expect(await appSessions()).toBe(after);
});

it("mints no app session from a sign-in link, even one the app's header rides along", async () => {
  const before = await appSessions();
  // With the fixed development code the link is logged, not mailed.
  const logged = vi.spyOn(console, "info").mockImplementation(() => {});
  const asked = await auth("/sign-in/magic-link", {
    email: "owner@example.test",
    callbackURL: "/",
  });
  expect(asked.status).toBe(200);
  const url = String(logged.mock.calls.at(-1)?.[0] ?? "").match(
    /https?:\/\/\S+/,
  )?.[0];
  logged.mockRestore();
  if (!url) throw new Error("No link was sent.");
  const asking = asked.headers
    .getSetCookie()
    .map((line) => line.split(";")[0])
    .join("; ");
  const { linkSignIn } = await import("./auth.server");
  const clicked = await linkSignIn(
    new Request(`${origin}/login/link`, {
      method: "POST",
      headers: {
        origin,
        cookie: asking,
        "x-zack-app-device": "linkbox",
      },
      body: new URLSearchParams({
        token: new URL(url).searchParams.get("token") ?? "",
        next: "/",
      }),
    }),
  );
  expect(clicked?.status).toBe(303);
  // A web sign-in it is: a session cookie, and no app session anywhere.
  expect(clicked?.headers.getSetCookie().join(";")).toContain("session_token");
  expect(await appSessions()).toBe(before);
});

it("mints no app session from an invitation", async () => {
  const before = await appSessions();
  const [owner] = await database.db
    .select({ actor: schema.actor })
    .from(schema.actor)
    .innerJoin(schema.user, eq(schema.user.id, schema.actor.userId))
    .where(eq(schema.user.email, "owner@example.test"));
  if (!owner) throw new Error("no owner");
  const invitations: InvitationMail[] = [];
  const jobs: Promise<void>[] = [];
  await callOp(
    {
      db: database.db,
      actor: owner.actor,
      now: new Date(),
      via: "api",
      mailer: {
        invitation: async (mail: InvitationMail) => void invitations.push(mail),
      },
      background: (job: Promise<void>) => void jobs.push(job),
    },
    "invite.create",
    { email: "guest@example.test" },
  );
  await Promise.all(jobs);
  const token = invitations.at(-1)?.token;
  if (!token) throw new Error("No invitation was mailed.");
  const { invitationSignIn } = await import("./auth.server");
  const welcomed = await invitationSignIn(
    new Request(`${origin}/willkommen`, {
      method: "POST",
      headers: { origin, "x-zack-app-device": "invitebox" },
      body: new URLSearchParams({ token }),
    }),
  );
  expect(welcomed.status).toBe(303);
  expect(welcomed.headers.getSetCookie().join(";")).toContain("session_token");
  expect(await appSessions()).toBe(before);
});

it("records an app session's use only forward, only while it lives, and never for a dry run", async () => {
  const app = await appSession("touchbox");
  expect((await op({ bearer: app.token }, "me")).status).toBe(200);
  const lastUse = async () =>
    (
      await database.db
        .select({ at: schema.apiToken.lastUsedAt })
        .from(schema.apiToken)
        .where(eq(schema.apiToken.id, app.id))
    )[0]?.at;
  const used = await lastUse();
  expect(used).toBeTruthy();
  // A slower request that began a minute earlier does not move it back.
  expect(
    await authenticateTokenRecord(
      database.db,
      app.token,
      new Date(Date.now() - 60_000),
    ),
  ).toBeTruthy();
  expect(await lastUse()).toBe(used);
  // A dry run is no use.
  expect(
    await authenticateTokenRecord(database.db, app.token, null),
  ).toBeTruthy();
  expect(await lastUse()).toBe(used);
  // A revoked session is refused and never touched.
  expect((await op(browser(), "token.revoke", { id: app.id })).status).toBe(
    200,
  );
  expect(
    await authenticateTokenRecord(
      database.db,
      app.token,
      new Date(Date.now() + 60_000),
    ),
  ).toBeNull();
  expect(await lastUse()).toBe(used);
});

it("ends an app session after 30 days without use; each use extends it", async () => {
  const start = Date.now();
  const app = await appSession("clockbox");
  const personal = await op(browser(), "token.create", { name: "Uhr" });
  const at = (days: number) =>
    vi.useFakeTimers({ toFake: ["Date"], now: start + days * 86_400_000 });
  at(29);
  expect((await op({ bearer: app.token }, "me")).status).toBe(200);
  at(58);
  expect((await op({ bearer: app.token }, "me")).status).toBe(200);
  at(58 + 31);
  const ended = await op({ bearer: app.token }, "connection.pair");
  expect(ended.status).toBe(401);
  expect(ended.body.error.code).toBe("unauthorized");
  expect((await op({ bearer: app.token }, "me")).status).toBe(401);
  // A token a person made has no such limit.
  expect((await op({ bearer: personal.body.token }, "me")).status).toBe(200);
});

it("never produces an app session from the token screen", async () => {
  const refused = await op(browser(), "token.create", {
    name: "Desktop-App · fake",
    appSession: true,
  });
  expect(refused.status).toBe(422);
  expect(refused.body.error.code).toBe("validation");
  const named = await op(browser(), "token.create", {
    name: "Desktop-App · fake",
  });
  expect(named.body.appSession).toBe(false);
  expect(
    (await op({ bearer: named.body.token }, "connection.pair")).status,
  ).toBe(403);
});

it("ends the app's session at once when it is revoked", async () => {
  const app = await appSession("revokebox");
  expect((await op({ bearer: app.token }, "connection.pair")).status).toBe(200);
  expect((await op(browser(), "token.revoke", { id: app.id })).status).toBe(
    200,
  );
  const refused = await op({ bearer: app.token }, "connection.pair");
  expect(refused.status).toBe(401);
  expect((await op({ bearer: app.token }, "me")).status).toBe(401);
});

it("localizes Inbox copy from the request without borrowing cookies", async () => {
  const bearer = { bearer: (await appSession("Inbox language")).token };
  const { body: person } = await op(browser(), "me");
  const {
    body: { workspace },
  } = await op(browser(), "language.get");
  const [item] = await database.db
    .insert(schema.inboxItem)
    .values({
      actorId: person.id,
      kind: "agent_connected",
      meta: { kind: "reused_pairing" },
    })
    .returning();
  try {
    await op(browser(), "language.set", { language: "auto", workspace: true });
    const cases = [
      [
        browser(),
        { cookie: `${cookie}; zack_lang_force=en` },
        "inbox.list?lang=de",
        "de",
      ],
      [bearer, {}, "inbox.list", "en"],
      [bearer, { "accept-language": "de" }, "inbox.list", "de"],
      [bearer, { cookie: "zack_lang_force=de" }, "inbox.list", "en"],
    ] as const;
    for (const [credential, headers, name, language] of cases) {
      const result = await op(credential, name, {}, headers);
      const title = t(language, "serverInbox.pairingReused");
      expect(result.status).toBe(200);
      expect(result.body).toContainEqual(
        expect.objectContaining({ id: item.id, title }),
      );
    }
  } finally {
    await database.db
      .delete(schema.inboxItem)
      .where(eq(schema.inboxItem.id, item.id));
    await op(browser(), "language.set", {
      language: workspace,
      workspace: true,
    });
  }
});
