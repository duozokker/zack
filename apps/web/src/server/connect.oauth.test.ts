import { callOp, EventBus, type OpContext, schema } from "@zack/core";
import { createTestDb } from "@zack/core/testing";
import { and, eq, isNull } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";

// Real Better Auth on PGlite: tokens are minted by the provider, not faked.
const state = vi.hoisted(() => ({
  runtime: undefined as
    | { db: Awaited<ReturnType<typeof createTestDb>>["db"]; bus: unknown }
    | undefined,
}));
vi.mock("./runtime.server", () => ({ getRuntime: async () => state.runtime }));

const origin = "http://localhost:4310";
let database: Awaited<ReturnType<typeof createTestDb>>;
let cookie = "";

beforeAll(async () => {
  vi.stubEnv("BETTER_AUTH_URL", origin);
  vi.stubEnv("BETTER_AUTH_SECRET", "test-secret-test-secret-test-secret-00");
  vi.stubEnv("ZACK_ALLOWED_EMAILS", "toni@example.test");
  vi.stubEnv("ZACK_DEV_OTP", "424242");
  database = await createTestDb();
  state.runtime = { db: shared(database.db), bus: new EventBus() };
  await auth("/email-otp/send-verification-otp", {
    email: "toni@example.test",
    type: "sign-in",
  });
  const signIn = await auth("/sign-in/email-otp", {
    email: "toni@example.test",
    otp: "424242",
  });
  cookie = signIn.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
  expect(cookie).toContain("session_token");
}, 60_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await database?.close();
});

/**
 * PGlite has one connection. In production Better Auth runs its queries on
 * other pool connections while an operation holds a transaction; here they
 * join the open transaction instead of waiting for it forever.
 */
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
type Db = Awaited<ReturnType<typeof createTestDb>>["db"];

async function auth(
  path: string,
  body: Record<string, string>,
  json = true,
  headers: Record<string, string> = {},
) {
  const { getAuth } = await import("./auth.server");
  return (await getAuth()).handler(
    new Request(`${origin}/api/auth${path}`, {
      method: "POST",
      headers: {
        "content-type": json
          ? "application/json"
          : "application/x-www-form-urlencoded",
        origin,
        ...(cookie ? { cookie } : {}),
        ...headers,
      },
      body: json ? JSON.stringify(body) : new URLSearchParams(body),
    }),
  );
}
const token = (body: Record<string, string>) =>
  auth("/oauth2/token", { ...body, resource: `${origin}/mcp` }, false);

async function humanContext(): Promise<OpContext> {
  const { sessionIdentity } = await import("./auth.server");
  const { createGrants } = await import("./grants.server");
  const headers = new Headers({ cookie });
  const actor = (await sessionIdentity(headers, false))?.actor;
  if (!actor || !state.runtime) throw new Error("no session");
  return {
    db: state.runtime.db,
    actor,
    via: "ui",
    now: new Date(),
    grants: await createGrants(headers),
  };
}

type Decision = { name?: string; agent?: string; access: "read" | "admin" };

let addresses = 0;
/** Starts a device request for `client` and approves it as toni. */
async function decided(client: string, decision: Decision) {
  const response = await auth(
    "/device/code",
    {
      client_id: client,
      scope: "zack:read offline_access",
      resource: `${origin}/mcp`,
    },
    false,
    // Each request from its own address: the endpoint is rate-limited.
    { "x-forwarded-for": `192.0.2.${++addresses}` },
  );
  const started = await response.json();
  expect(started.user_code, JSON.stringify(started)).toBeTruthy();
  await callOp(await humanContext(), "connection.decide", {
    code: started.user_code,
    decision: "approve",
    days: null,
    ...decision,
  });
  return started.device_code as string;
}

/** Redeems an approved device code at the token endpoint. */
async function redeem(
  client: string,
  deviceCode: string,
  dpop?: (method: string, url: string) => Promise<string>,
) {
  const tokenUrl = `${origin}/api/auth/oauth2/token`;
  return auth(
    "/oauth2/token",
    {
      grant_type: "urn:ietf:params:oauth:grant-type:device_code",
      device_code: deviceCode,
      client_id: client,
      resource: `${origin}/mcp`,
    },
    false,
    dpop ? { dpop: await dpop("POST", tokenUrl) } : {},
  );
}

/** Approves a device request as toni and returns its tokens. */
async function approve(
  client: string,
  decision: Decision,
  dpop?: (method: string, url: string) => Promise<string>,
) {
  const issued = await (
    await redeem(client, await decided(client, decision), dpop)
  ).json();
  expect(issued.access_token, JSON.stringify(issued)).toBeTruthy();
  return issued as { access_token: string; refresh_token: string };
}

const register = async (name: string, softwareId?: string) =>
  (
    await (
      await auth(
        "/oauth2/register",
        {
          client_name: name,
          software_id: softwareId,
          grant_types: [
            "urn:ietf:params:oauth:grant-type:device_code",
            "refresh_token",
          ],
          token_endpoint_auth_method: "none",
        } as unknown as Record<string, string>,
        true,
        // Registration is rate-limited per address.
        { "x-forwarded-for": `192.0.2.${++addresses}` },
      )
    ).json()
  ).client_id as string;

const base64url = (bytes: ArrayBuffer | Uint8Array) =>
  Buffer.from(
    bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes),
  ).toString("base64url");

/** RFC 9449 proofs from one ES256 key, signed with WebCrypto. */
async function dpopKey() {
  const pair = await crypto.subtle.generateKey(
    { name: "ECDSA", namedCurve: "P-256" },
    false,
    ["sign"],
  );
  const { kty, crv, x, y } = await crypto.subtle.exportKey(
    "jwk",
    pair.publicKey,
  );
  return async (method: string, url: string, accessToken?: string) => {
    const part = (value: object) =>
      base64url(new TextEncoder().encode(JSON.stringify(value)));
    const input = `${part({ typ: "dpop+jwt", alg: "ES256", jwk: { kty, crv, x, y } })}.${part(
      {
        jti: crypto.randomUUID(),
        htm: method,
        htu: url,
        iat: Math.floor(Date.now() / 1000),
        ...(accessToken
          ? {
              ath: base64url(
                await crypto.subtle.digest(
                  "SHA-256",
                  new TextEncoder().encode(accessToken),
                ),
              ),
            }
          : {}),
      },
    )}`;
    const signature = await crypto.subtle.sign(
      { name: "ECDSA", hash: "SHA-256" },
      pair.privateKey,
      new TextEncoder().encode(input),
    );
    return `${input}.${base64url(signature)}`;
  };
}

async function whoIs(accessToken: string) {
  const { oauthActor } = await import("./oauth.server");
  const result = await oauthActor(
    new Request(`${origin}/api/v1/op/me`, {
      headers: { authorization: `Bearer ${accessToken}` },
    }),
  );
  return result && { handle: result.actor.handle, scopes: result.scopes };
}

it("binds tokens to one approval: a replacement never upgrades old credentials", async () => {
  const registered = await (
    await auth("/oauth2/register", {
      client_name: "Claude Code auf testbox",
      grant_types: [
        "urn:ietf:params:oauth:grant-type:device_code",
        "refresh_token",
      ],
      token_endpoint_auth_method: "none",
    } as unknown as Record<string, string>)
  ).json();
  const client = registered.client_id as string;

  const first = await approve(client, { name: "Erster", access: "read" });
  expect(await whoIs(first.access_token)).toMatchObject({
    handle: "erster-toni",
    scopes: ["zack:read"],
  });

  // Same installation approved again, as another agent with more access.
  const second = await approve(client, { name: "Zweiter", access: "admin" });
  expect(await whoIs(second.access_token)).toMatchObject({
    handle: "zweiter-toni",
  });
  expect(await whoIs(first.access_token)).toBeNull();
  const oldRefresh = await token({
    grant_type: "refresh_token",
    refresh_token: first.refresh_token,
    client_id: client,
  });
  expect(oldRefresh.status).toBe(400);

  // A refresh replay ends the family, including its live access tokens.
  const rotated = await (
    await token({
      grant_type: "refresh_token",
      refresh_token: second.refresh_token,
      client_id: client,
    })
  ).json();
  expect(await whoIs(rotated.access_token)).toMatchObject({
    handle: "zweiter-toni",
  });
  const replay = await token({
    grant_type: "refresh_token",
    refresh_token: second.refresh_token,
    client_id: client,
  });
  expect(replay.status).toBe(400);
  expect(await whoIs(rotated.access_token)).toBeNull();

  // Reconnecting the same client never revives a token of an ended approval.
  const third = await approve(client, {
    agent: "erster-toni",
    access: "read",
  });
  expect(await whoIs(third.access_token)).toMatchObject({
    handle: "erster-toni",
  });
  expect(await whoIs(first.access_token)).toBeNull();
  expect(await whoIs(second.access_token)).toBeNull();
}, 60_000);

it("refuses uploads from a read-only connection before reading the body", async () => {
  const registered = await (
    await auth("/oauth2/register", {
      client_name: "Codex auf testbox",
      grant_types: [
        "urn:ietf:params:oauth:grant-type:device_code",
        "refresh_token",
      ],
      token_endpoint_auth_method: "none",
    } as unknown as Record<string, string>)
  ).json();
  const reader = await approve(registered.client_id, {
    name: "Leser",
    access: "read",
  });
  const { upload } = await import("./http.server");
  const form = new FormData();
  form.set("file", new File(["hallo"], "notiz.txt", { type: "text/plain" }));
  const response = await upload(
    new Request(`${origin}/api/v1/files`, {
      method: "POST",
      headers: { authorization: `Bearer ${reader.access_token}` },
      body: form,
    }),
  );
  expect(response.status).toBe(403);
  expect(await database.db.query.file.findMany()).toEqual([]);
}, 60_000);

it("accepts DPoP-bound tokens with the DPoP scheme it advertises", async () => {
  const proof = await dpopKey();
  const bound = await approve(
    await register("DPoP-Agent auf testbox"),
    { name: "Gebunden", access: "read" },
    proof,
  );
  expect(bound).toMatchObject({ token_type: "DPoP" });
  const { postOp } = await import("./http.server");
  const url = `${origin}/api/v1/op/me`;
  const call = async (authorization: string, dpop?: string) =>
    postOp(
      new Request(url, {
        method: "POST",
        headers: {
          authorization,
          "content-type": "application/json",
          ...(dpop ? { dpop } : {}),
        },
        body: "{}",
      }),
      "me",
    );
  const ok = await call(
    `DPoP ${bound.access_token}`,
    await proof("POST", url, bound.access_token),
  );
  expect(ok.status, await ok.clone().text()).toBe(200);
  expect((await ok.json()).data.handle).toBe("gebunden-toni");
  // Without its proof the bound token is worthless.
  expect((await call(`DPoP ${bound.access_token}`)).status).toBe(401);
  expect((await call(`Bearer ${bound.access_token}`)).status).toBe(401);
}, 60_000);

it("kills an approved, unredeemed device code when its approval is replaced", async () => {
  const client = await register("Claude Code auf zweitbox");
  const first = await decided(client, { name: "Langsam", access: "read" });
  const second = await approve(client, { name: "Schnell", access: "admin" });
  expect(await whoIs(second.access_token)).toMatchObject({
    handle: "schnell-toni",
  });
  const late = await redeem(client, first);
  expect(late.status).toBe(400);
  const body = await late.json();
  expect(body.access_token).toBeUndefined();
}, 60_000);

it("ends every access token of a replayed family, also narrowed ones", async () => {
  const client = await register("Codex auf drittbox");
  const issued = await approve(client, { name: "Schmal", access: "admin" });
  const narrowed = await (
    await token({
      grant_type: "refresh_token",
      refresh_token: issued.refresh_token,
      client_id: client,
      scope: "zack:read",
    })
  ).json();
  expect(await whoIs(narrowed.access_token)).toMatchObject({
    handle: "schmal-toni",
  });
  const { postOp } = await import("./http.server");
  const release = Promise.withResolvers<void>();
  function held(name: string, input: object) {
    const authenticated = Promise.withResolvers<void>();
    const body = new ReadableStream<Uint8Array>(
      {
        async pull(controller) {
          authenticated.resolve();
          await release.promise;
          controller.enqueue(new TextEncoder().encode(JSON.stringify(input)));
          controller.close();
        },
      },
      { highWaterMark: 0 },
    );
    const response = postOp(
      new Request(`${origin}/api/v1/op/${name}`, {
        method: "POST",
        body,
        duplex: "half",
        headers: {
          authorization: `Bearer ${issued.access_token}`,
          "content-type": "application/json",
        },
      } as RequestInit),
      name,
    );
    return { ready: authenticated.promise, response };
  }
  const writes = [
    held("session.receive", { mode: "wait", cursors: [] }),
    held("session.receipt", { batch: crypto.randomUUID(), status: "handed" }),
  ];
  await Promise.all(writes.map((w) => w.ready));
  const replay = await token({
    grant_type: "refresh_token",
    refresh_token: issued.refresh_token,
    client_id: client,
  });
  expect(replay.status).toBe(400);
  release.resolve();
  expect(
    await Promise.all(writes.map(async (w) => (await w.response).status)),
  ).toEqual([401, 401]);
  expect(await whoIs(narrowed.access_token)).toBeNull();
}, 60_000);

it("applies a downgrade that lands while a write waits for its body", async () => {
  const client = await register("Claude Code auf viertbox");
  const issued = await approve(client, { name: "Wartend", access: "admin" });
  const [row] = (await callOp(await humanContext(), "connection.list", {
    agent: "wartend-toni",
  })) as { id: string }[];
  const { postOp, upload } = await import("./http.server");
  /** A request whose body arrives only when `send` is called. */
  const held = (path: string, type: string, body: BodyInit) => {
    let send = () => {};
    const ready = new Promise<void>((resolve) => {
      send = resolve;
    });
    const bytes = new Response(body);
    const stream = new ReadableStream({
      async start(controller) {
        await ready;
        controller.enqueue(new Uint8Array(await bytes.arrayBuffer()));
        controller.close();
      },
    });
    const request = new Request(`${origin}${path}`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${issued.access_token}`,
        "content-type": type,
      },
      body: stream,
      duplex: "half",
    } as RequestInit);
    return { request, send };
  };
  const form = new FormData();
  form.set("file", new File(["hallo"], "notiz.txt", { type: "text/plain" }));
  const formRequest = new Request(`${origin}/x`, {
    method: "POST",
    body: form,
  });
  const create = held(
    "/api/v1/op/task.create",
    "application/json",
    JSON.stringify({ title: "Nach dem Herabstufen" }),
  );
  const file = held(
    "/api/v1/files",
    formRequest.headers.get("content-type") ?? "",
    await formRequest.arrayBuffer(),
  );
  const pending = [postOp(create.request, "task.create"), upload(file.request)];
  // Both authenticated and now wait for their bodies.
  await new Promise((resolve) => setTimeout(resolve, 50));
  await callOp(await humanContext(), "connection.update", {
    id: row.id,
    access: "read",
  });
  create.send();
  file.send();
  const [created, uploaded] = await Promise.all(pending);
  expect(created.status, await created.clone().text()).toBe(403);
  expect(uploaded.status, await uploaded.clone().text()).toBe(403);
}, 60_000);

it("verifies a DPoP proof once per request, also in Code Mode", async () => {
  const proof = await dpopKey();
  const bound = await approve(
    await register("Code-Agent auf testbox"),
    { name: "Programm", access: "read" },
    proof,
  );
  const { mcp } = await import("./http.server");
  const url = `${origin}/mcp/code`;
  const response = await mcp(
    new Request(url, {
      method: "POST",
      headers: {
        authorization: `DPoP ${bound.access_token}`,
        dpop: await proof("POST", url, bound.access_token),
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
        "mcp-protocol-version": "2025-11-25",
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: { name: "search", arguments: { query: "prime" } },
      }),
    }),
    false,
    true,
  );
  const text = await response.text();
  expect(response.status, text).toBe(200);
  const { result } = JSON.parse(
    text.replace(/^event:.*\n/m, "").replace(/^data: /m, ""),
  );
  expect(result.isError, JSON.stringify(result)).not.toBe(true);
  expect(result.content[0].text).toContain("prime");
}, 60_000);

// ------------------------------------------------------------- pairing

/** Toni copies a prompt on the Agents page: a fresh code. */
async function copied() {
  return callOp({ ...(await humanContext()), origin }, "connection.pair", {});
}

/** The agent's one exchange, from its own address. */
async function exchange(
  code: string,
  name = "Codex auf pairbox",
  address = `198.51.100.${++addresses}`,
) {
  const { pairExchange } = await import("./pair.server");
  return pairExchange(
    new Request(`${origin}/api/v1/pair`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "x-forwarded-for": address,
      },
      body: JSON.stringify({ code, client_name: name }),
    }),
    origin,
  );
}

it("connects with a copied prompt in one request, as the copier's agent at work level", async () => {
  const made = await copied();
  expect(made.code).toMatch(/^zp_[A-Za-z0-9_-]{32}$/);
  // The code is in the prompt, never in a URL (access logs keep paths).
  expect(made.link).toBe(`${origin}/a/pair`);
  expect(made.prompt).toContain(made.link);
  expect(made.prompt).toContain(made.code);
  // Only the hash is stored.

  const rows = await database.db.select().from(schema.pairingCode);
  expect(JSON.stringify(rows)).not.toContain(made.code);

  // Reading the playbook (a link preview, the agent) does not use the code.
  const { agentLink } = await import("./http.server");
  const playbook = await (
    await agentLink(new Request(`${origin}/a/pair`), "pair")
  ).text();
  expect(playbook).not.toContain(made.code);
  expect(playbook).toContain(
    `ZACK_PAIRING_CODE=<CODE> ~/.local/bin/zack connect --url ${origin}`,
  );
  // Windows calls the launcher by its path: a fresh PATH has no zack.
  expect(playbook).toContain('& "$HOME\\.local\\bin\\zack.cmd" connect');
  expect(playbook).toContain("Do not ask your human for anything");

  const response = await exchange(made.code);
  const body = await response.json();
  expect(response.status, JSON.stringify(body)).toBe(200);
  expect(body).toMatchObject({ agent: "codex-toni", access: "work" });
  expect(body.refresh_token).toBeTruthy();
  expect(await whoIs(body.access_token)).toEqual({
    handle: "codex-toni",
    scopes: ["zack:read", "zack:work"],
  });
  // The page sees which prompt made it, and toni got the usual record.
  const list = (await callOp(await humanContext(), "connection.list", {})) as {
    id: string;
    agent: string;
    pairing: string | null;
    client: string | null;
  }[];
  expect(list.find((row) => row.pairing === made.id)).toMatchObject({
    agent: "codex-toni",
    client: "Codex auf pairbox",
  });
  // Refresh rotation works like any other connection.
  const refreshed = await (
    await token({
      grant_type: "refresh_token",
      refresh_token: body.refresh_token,
      client_id: body.client_id,
    })
  ).json();
  expect(refreshed.access_token, JSON.stringify(refreshed)).toBeTruthy();
});

it("ends the first connection and tells the owner when a code is used twice", async () => {
  await callOp(await humanContext(), "language.set", {
    language: "de",
    workspace: true,
  });
  const made = await copied();
  const first = await (
    await exchange(made.code, "Claude Code auf pairbox")
  ).json();
  expect(await whoIs(first.access_token)).toBeTruthy();

  const second = await exchange(made.code, "Fremd auf anderswo");
  expect(second.status).toBe(409);
  const refused = await second.json();
  expect(refused.error).toBe("used_code");
  expect(refused.message).toContain(
    "Kopier in Zack unter Agents einen neuen Prompt",
  );
  expect(refused.access_token).toBeUndefined();
  // The first use's tokens are dead, and toni has a record of why.
  expect(await whoIs(first.access_token)).toBeNull();

  const warnings = async () =>
    (await database.db.select().from(schema.inboxItem)).filter((item) =>
      item.title?.includes("zweimal benutzt"),
    ).length;
  const warned = await warnings();
  expect(warned).toBeGreaterThan(0);
  // A spent code replayed again keeps failing but warns only once.
  expect((await exchange(made.code, "Noch einmal")).status).toBe(409);
  expect(await warnings()).toBe(warned);
});

it("replaces the same agent's connection when the same harness on the same machine pairs again", async () => {
  type Row = {
    id: string;
    agent: string;
    client: string | null;
    access: string;
    capabilities: string[];
    hooks: Record<string, string>;
    expiresAt: string | null;
    workFrom: string;
  };
  const live = async (client: string) =>
    (
      (await callOp(await humanContext(), "connection.list", {})) as Row[]
    ).filter((row) => row.client === client);
  const first = await (
    await exchange((await copied()).code, "Gemini CLI auf twinbox")
  ).json();
  const [made] = await live("Gemini CLI auf twinbox");
  // What the person chose for it on the Agents page.
  await callOp(await humanContext(), "connection.update", {
    id: made.id,
    access: "read",
    days: 30,
    capabilities: ["Shell auf twinbox"],
    workFrom: "anyone",
    hooks: { gemini: "ready" },
  });
  // A fresh install there: no earlier client id, so a new OAuth client.
  const again = await (
    await exchange((await copied()).code, "Gemini CLI auf twinbox")
  ).json();
  expect(again.client_id).not.toBe(first.client_id);
  expect(again).toMatchObject({ agent: first.agent, access: "read" });
  expect(await whoIs(first.access_token)).toBeNull();
  expect(await whoIs(again.access_token)).toMatchObject({
    handle: first.agent,
    scopes: ["zack:read"],
  });
  const rows = await live("Gemini CLI auf twinbox");
  expect(rows).toHaveLength(1);
  expect(rows[0]).toMatchObject({
    agent: first.agent,
    access: "read",
    capabilities: ["Shell auf twinbox"],
    workFrom: "anyone",
    hooks: { gemini: "ready" },
  });
  const days = (Date.parse(rows[0].expiresAt ?? "") - Date.now()) / 86_400_000;
  expect(days).toBeGreaterThan(29);
  expect(days).toBeLessThanOrEqual(30);
  // Another machine, or another harness, is another connection.
  const elsewhere = await (
    await exchange((await copied()).code, "Gemini CLI auf otherbox")
  ).json();
  expect(await whoIs(again.access_token)).toBeTruthy();
  expect(await whoIs(elsewhere.access_token)).toBeTruthy();
  const other = await (
    await exchange((await copied()).code, "Cursor auf twinbox")
  ).json();
  expect(other.agent).not.toBe(first.agent);
  expect(await whoIs(again.access_token)).toBeTruthy();
  expect(await live("Gemini CLI auf twinbox")).toHaveLength(1);
});

it("announces a connection only once its tokens exist, and ends it otherwise", async () => {
  const made = await copied();
  const { redeemPairing } = await import("@zack/core");
  const { createGrants } = await import("./grants.server");
  const { auth } = await import("./auth.server").then(async (module) => ({
    auth: await module.getAuth(),
  }));
  const registered = await (
    await auth.handler(
      new Request(`${origin}/api/auth/oauth2/register`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          client_name: "Kaputt auf pairbox",
          grant_types: ["urn:ietf:params:oauth:grant-type:device_code"],
          token_endpoint_auth_method: "none",
        }),
      }),
    )
  ).json();
  const device = await (
    await auth.handler(
      new Request(`${origin}/api/auth/device/code`, {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({
          client_id: registered.client_id,
          scope: "zack:work offline_access",
          resource: `${origin}/mcp`,
        }),
      }),
    )
  ).json();
  const before = (await database.db.select().from(schema.inboxItem)).length;
  const result = await redeemPairing(
    {
      db: state.runtime?.db as Db,
      grants: await createGrants(new Headers()),
      origin,
    },
    made.code,
    device.user_code,
  );
  if (result.state !== "connected") throw new Error(result.state);
  // Approved, but nothing announced while the token is not issued yet.
  expect((await database.db.select().from(schema.inboxItem)).length).toBe(
    before,
  );
  await result.finish(false);
  expect((await database.db.select().from(schema.inboxItem)).length).toBe(
    before,
  );
  const [ended] = await database.db
    .select()
    .from(schema.agentConnection)
    .where(eq(schema.agentConnection.id, result.connection.id));
  expect(ended.revokedAt).not.toBeNull();
});

it("refuses expired, unknown and malformed codes with the one sentence", async () => {
  const made = await copied();

  await database.db
    .update(schema.pairingCode)
    .set({ expiresAt: new Date(Date.now() - 1000).toISOString() });
  const expired = await exchange(made.code);
  expect(expired.status).toBe(410);
  expect((await expired.json()).message).toContain("neuen Prompt");

  const unknown = await exchange(`zp_${"A".repeat(32)}`);
  expect(unknown.status).toBe(400);
  const runtime = vi
    .spyOn(await import("./runtime.server"), "getRuntime")
    .mockRejectedValue(new Error("Database unavailable"));
  try {
    expect((await exchange("invalid")).status).toBe(400);
    expect(runtime).not.toHaveBeenCalled();
  } finally {
    runtime.mockRestore();
  }
});

it("rate-limits the exchange per address the proxy saw, not per claimed one", async () => {
  const statuses: number[] = [];
  // A client prepends a new address each time; the proxy appends the real one.
  for (let i = 0; i < 11; i++)
    statuses.push(
      (await exchange(`zp_${"B".repeat(32)}`, "x", `10.9.${i}.1, 203.0.113.9`))
        .status,
    );
  expect(statuses.slice(0, 10).every((status) => status === 400)).toBe(true);
  expect(statuses[10]).toBe(429);
});

it("stops reading an oversized exchange body at the limit", async () => {
  const { pairExchange } = await import("./pair.server");
  let pulled = 0;
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      pulled += 1;
      if (pulled > 1_000) controller.close();
      else controller.enqueue(new Uint8Array(1_000).fill(32));
    },
  });
  const response = await pairExchange(
    new Request(`${origin}/api/v1/pair`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "x-forwarded-for": "198.51.100.250",
      },
      body,
      duplex: "half",
    } as RequestInit),
    origin,
  );
  expect(response.status).toBe(400);
  expect(pulled).toBeLessThan(20);
});

it("lets only a person in the browser mint a pairing code, never a token", async () => {
  const person = await humanContext();
  await expect(
    callOp({ ...person, via: "api", origin }, "connection.pair", {}),
  ).rejects.toMatchObject({ code: "forbidden" });
});

it("lets only a person mint a pairing code, never an agent", async () => {
  const made = await copied();
  const issued = await (await exchange(made.code, "Cursor auf pairbox")).json();
  const { oauthActor } = await import("./oauth.server");
  const connected = await oauthActor(
    new Request(`${origin}/api/v1/op/me`, {
      headers: { authorization: `Bearer ${issued.access_token}` },
    }),
  );
  if (!connected) throw new Error("not connected");
  await expect(
    callOp(
      {
        db: database.db,
        actor: connected.actor,
        via: "api",
        now: new Date(),
        scopes: connected.scopes,
        connectionId: connected.connectionId,
      },
      "connection.pair",
      {},
    ),
  ).rejects.toMatchObject({ code: "forbidden" });
});

/** A fresh browser asks for the sign-in mail; returns its cookie and link. */
async function mailFor(email: string, callbackURL: string) {
  const { getAuth } = await import("./auth.server");
  const logged = vi.spyOn(console, "info").mockImplementation(() => {});
  const response = await (await getAuth()).handler(
    new Request(`${origin}/api/auth/sign-in/magic-link`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        origin,
        "x-forwarded-for": `198.51.100.${++addresses}`,
      },
      body: JSON.stringify({ email, callbackURL }),
    }),
  );
  const line = String(logged.mock.calls.at(-1)?.[0] ?? "");
  logged.mockRestore();
  expect(response.status).toBe(200);
  const browser = response.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
  return { browser, link: new URL(line.slice(line.indexOf("http"))) };
}

/** Another browser or a phone: signs in with the mailed code alone. */
async function codeSignIn(email: string) {
  const { getAuth } = await import("./auth.server");
  const response = await (await getAuth()).handler(
    new Request(`${origin}/api/auth/sign-in/email-otp`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        origin,
        "x-forwarded-for": `198.51.100.${++addresses}`,
      },
      body: JSON.stringify({ email, otp: "424242" }),
    }),
  );
  expect(response.status).toBe(200);
  return response.headers
    .getSetCookie()
    .map((value) => value.split(";")[0])
    .join("; ");
}

it("continues a browser authorization kept with the mailed sign-in, not what the link's form names", async () => {
  const client = (await (
    await auth("/oauth2/register", {
      client_name: "Link test",
      redirect_uris: ["http://127.0.0.1:9/cb"],
      grant_types: ["authorization_code", "refresh_token"],
      response_types: ["code"],
      token_endpoint_auth_method: "none",
    } as unknown as Record<string, string>)
  ).json()) as { client_id: string };
  const { getAuth, linkSignIn, resumeAfterSignIn } = await import(
    "./auth.server"
  );
  const request = new URLSearchParams({
    response_type: "code",
    client_id: client.client_id,
    redirect_uri: "http://127.0.0.1:9/cb",
    scope: "zack:work",
    state: "s1",
    code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
    code_challenge_method: "S256",
    resource: `${origin}/mcp`,
  });
  // Signed out: Better Auth sends the person to /login with a signed query.
  const login = await (await getAuth()).handler(
    new Request(`${origin}/api/auth/oauth2/authorize?${request}`, {
      redirect: "manual",
    }),
  );
  const toLogin = new URL(login.headers.get("location") ?? "", origin);
  expect(toLogin.searchParams.has("sig")).toBe(true);
  const kept = `/verbinden?${toLogin.search.slice(1)}`;
  // A forged signature is not kept, and the mail never carries the request.
  const forged = await mailFor("toni@example.test", `${kept}x`);
  expect(forged.link.searchParams.has("next")).toBe(false);
  const { browser, link } = await mailFor("toni@example.test", kept);
  expect(link.search).not.toMatch(/sig=|client_id=|user_code=/);
  // The landing page's form names another request; the kept one wins.
  const clicked = await linkSignIn(
    new Request(`${origin}/login/link`, {
      method: "POST",
      headers: { origin, cookie: browser },
      body: new URLSearchParams({
        token: link.searchParams.get("token") ?? "",
        next: "/verbinden?user_code=ABCDEFGH",
      }),
    }),
  );
  expect(clicked?.status).toBe(303);
  expect(clicked?.headers.get("location")).toBe(kept);
  // The consent page accepts it as Better Auth signed it.
  const { createGrants } = await import("./grants.server");
  const signedIn = (clicked?.headers.getSetCookie() ?? [])
    .map((value) => value.split(";")[0])
    .filter((pair) => !pair.endsWith("="))
    .join("; ");
  await expect(
    (
      await createGrants(new Headers({ cookie: signedIn }))
    ).authorizationRequest(kept.slice("/verbinden?".length)),
  ).resolves.toMatchObject({ clientId: client.client_id });
  // Used once; and a request past its expiry is not restarted.
  const toni = await database.db.query.user.findFirst({
    where: (u, { eq }) => eq(u.email, "toni@example.test"),
  });
  if (!toni) throw new Error("no user");
  expect(await resumeAfterSignIn(database.db, toni)).toBeNull();
  await mailFor("toni@example.test", kept);
  vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 15 * 60_000 });
  try {
    expect(await resumeAfterSignIn(database.db, toni)).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it("holds a device link for the address that asked to sign in and binds it there, on another device's code", async () => {
  vi.stubEnv("ZACK_ALLOWED_EMAILS", "toni@example.test,mia@example.test");
  const client = await register("Phone test");
  const device = await (
    await auth(
      "/device/code",
      {
        client_id: client,
        scope: "zack:read offline_access",
        resource: `${origin}/mcp`,
      },
      false,
      { "x-forwarded-for": `203.0.113.${++addresses}` },
    )
  ).json();
  const code = device.user_code as string;
  // Mia opens the agent's link signed out and asks for the mail.
  await mailFor("mia@example.test", `/verbinden?user_code=${code}`);
  // Toni, signed in, sees the same link: neither the page nor Better Auth's
  // own endpoint lets him claim it.
  const { createGrants } = await import("./grants.server");
  await expect(
    (await createGrants(new Headers({ cookie }))).deviceRequest(code),
  ).rejects.toMatchObject({ code: "forbidden" });
  const { getAuth, resumeSignIn } = await import("./auth.server");
  const direct = await (await getAuth()).handler(
    new Request(`${origin}/api/auth/device?user_code=${code}`, {
      headers: { cookie },
    }),
  );
  expect(direct.status).toBe(404);
  // Mia signs in on her phone with the code from the mail.
  const phone = await codeSignIn("mia@example.test");
  const resumed = await resumeSignIn(
    new Request(`${origin}/login`, { headers: { cookie: phone } }),
  );
  expect(resumed).toBe(`/verbinden?user_code=${code.replace(/-/g, "")}`);
  const [row] = await database.db
    .select({ userId: schema.deviceCode.userId, email: schema.user.email })
    .from(schema.deviceCode)
    .innerJoin(schema.user, eq(schema.user.id, schema.deviceCode.userId))
    .where(eq(schema.deviceCode.deviceCode, device.device_code));
  expect(row?.email).toBe("mia@example.test");
  await expect(
    (await createGrants(new Headers({ cookie: phone }))).deviceRequest(code),
  ).resolves.toMatchObject({ clientId: client, status: "pending" });
  vi.stubEnv("ZACK_ALLOWED_EMAILS", "toni@example.test");
});

/** A copied prompt redeemed for a fresh device request, not yet finished. */
async function pendingPairing(name: string) {
  const made = await copied();
  const { redeemPairing } = await import("@zack/core");
  const { createGrants } = await import("./grants.server");
  const client = await register(name);
  const device = await (
    await auth(
      "/device/code",
      {
        client_id: client,
        scope: "zack:work offline_access",
        resource: `${origin}/mcp`,
      },
      false,
      { "x-forwarded-for": `203.0.113.${++addresses}` },
    )
  ).json();
  const runtime = {
    db: state.runtime?.db as Db,
    grants: await createGrants(new Headers()),
    origin,
  };
  const result = await redeemPairing(runtime, made.code, device.user_code);
  if (result.state !== "connected") throw new Error(result.state);
  return { made, client, device, result, runtime, redeemPairing };
}

it("keeps a paired connection pending, unlisted and unusable until its exchange finishes", async () => {
  const { client, device, result } = await pendingPairing("Wartend auf box");
  const listed = async () =>
    (
      (await callOp(await humanContext(), "connection.list", {})) as {
        id: string;
      }[]
    ).some((row) => row.id === result.connection.id);
  expect(await listed()).toBe(false);
  const issued = await (await redeem(client, device.device_code)).json();
  expect(issued.access_token, JSON.stringify(issued)).toBeTruthy();
  // Minted, but not handed out yet: the token works for nothing.
  expect(await whoIs(issued.access_token)).toBeNull();
  expect(await listed()).toBe(false);
  expect(await result.finish(true)).toBe(true);
  expect(await listed()).toBe(true);
  expect(await whoIs(issued.access_token)).toMatchObject({
    scopes: ["zack:read", "zack:work"],
  });
});

it("hands out nothing and announces nothing when a replay lands between issuance and finish", async () => {
  const { made, client, device, result, runtime, redeemPairing } =
    await pendingPairing("Dazwischen auf box");

  const announced = async () =>
    (await database.db.select().from(schema.inboxItem)).filter((item) =>
      item.title?.includes(`als @${result.agent.handle} verbunden`),
    ).length;
  const before = await announced();
  const issued = await (await redeem(client, device.device_code)).json();
  expect(issued.access_token, JSON.stringify(issued)).toBeTruthy();
  // Someone else uses the same prompt before the first exchange finishes.
  expect((await redeemPairing(runtime, made.code, "")).state).toBe("reused");
  expect(await result.finish(true)).toBe(false);
  expect(await announced()).toBe(before);
  expect(await whoIs(issued.access_token)).toBeNull();
  const refreshed = await token({
    grant_type: "refresh_token",
    refresh_token: issued.refresh_token,
    client_id: client,
  });
  expect((await refreshed.json()).access_token).toBeUndefined();
});

it("mints a consumed grant only for its own approval, never for a replacement", async () => {
  const client = await register("Wettlauf auf box");
  const deviceCode = await decided(client, { name: "Alt", access: "read" });

  // The window the review names: the provider has consumed the old grant
  // when a replacement approval for the same client and person lands.
  const [old] = await database.db
    .update(schema.agentConnection)
    .set({ revokedAt: new Date().toISOString() })
    .where(
      and(
        eq(schema.agentConnection.clientId, client),
        isNull(schema.agentConnection.revokedAt),
      ),
    )
    .returning();
  await database.db.insert(schema.agentConnection).values({
    clientId: client,
    ownerId: old.ownerId,
    agentId: old.agentId,
    scopes: ["zack:read", "zack:work", "zack:admin"],
    issuedAt: new Date().toISOString(),
  });
  const response = await redeem(client, deviceCode);
  const body = await response.json();
  expect(body.access_token, JSON.stringify(body)).toBeUndefined();
  expect(body.error).toBe("invalid_grant");
});

it("cannot select a non-CLI connection with the REST via header", async () => {
  vi.stubEnv(
    "ZACK_REQUEST_SECRET_KEY",
    Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString("base64"),
  );
  const human = await humanContext();
  await callOp(human, "area.set", { area: "keys", enabled: true });
  const bundle = "pickup-installation";
  await callOp(human, "key.create", {
    bundle,
    purpose: "Fixture",
    variables: ["KEY"],
  });
  await callOp(human, "key.set", {
    name: `${bundle}/KEY`,
    credential: "invented-pickup",
  });
  const caller = await approve(await register("Tern MCP"), {
    name: "Tern",
    access: "admin",
  });
  const agent = (await whoIs(caller.access_token))?.handle;
  expect(agent).toBeTruthy();
  const label = "Zack CLI auf cedar-box";
  const cli = await approve(await register(label, "zack-cli"), {
    agent,
    access: "admin",
  });
  const { postOp } = await import("./http.server");
  const post = (
    name: string,
    accessToken: string,
    input: unknown,
    via?: string,
  ) =>
    postOp(
      new Request(`${origin}/api/v1/op/${name}`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${accessToken}`,
          "content-type": "application/json",
          ...(via ? { "x-zack-via": via } : {}),
        },
        body: JSON.stringify(input),
      }),
      name,
    );
  const response = await post(
    "key.request",
    caller.access_token,
    {
      name: bundle,
      machine: "cedar-box",
      reason: "Fixture",
      minutes: 5,
    },
    "cli",
  );
  expect(response.status).toBe(200);
  const { reviewId } = (await response.json()).data.items[0];
  const { requests } = await callOp(human, "request.list", { id: reviewId });
  expect(requests[0]?.approval?.review?.card).toMatchObject({
    machine: label,
    installation: true,
  });
  await callOp(human, "request.answer", { id: reviewId, verdict: "yes" });
  const pickup = { names: [bundle], machine: "cedar-box" };
  expect((await post("key.fetch", caller.access_token, pickup, "cli")).ok).toBe(
    false,
  );
  expect((await post("key.fetch", cli.access_token, pickup)).ok).toBe(true);
}, 60_000);
