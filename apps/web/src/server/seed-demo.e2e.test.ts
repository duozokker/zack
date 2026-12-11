import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { callOp, EventBus, schema } from "@zack/core";
import { createTestDb } from "@zack/core/testing";
import { and, eq } from "drizzle-orm";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { pinboardFilter } from "../tasks/model";

/**
 * A fresh checkout seeds cleanly: `scripts/seed-demo.ts` runs unchanged
 * against the app's own auth and operation handlers on an empty database,
 * as the first person who signs in. Any rule the seed's people or agents
 * break (an area that starts off, a handover an agent owes) fails here.
 */
const state = vi.hoisted(() => ({
  runtime: undefined as { db: unknown; bus: unknown } | undefined,
}));
vi.mock("./runtime.server", () => ({ getRuntime: async () => state.runtime }));

type Db = Awaited<ReturnType<typeof createTestDb>>["db"];
let database: Awaited<ReturnType<typeof createTestDb>>;
let server: Server;
let origin = "";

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

/** The two routes the seed uses, served by the app's own handlers. */
async function route(request: Request): Promise<Response> {
  const http = await import("./http.server");
  const { getAuth } = await import("./auth.server");
  const path = new URL(request.url).pathname;
  if (path.startsWith("/api/auth/")) return (await getAuth()).handler(request);
  if (path.startsWith("/api/v1/op/"))
    return http.postOp(request, path.slice("/api/v1/op/".length));
  return new Response("Not found", { status: 404 });
}

let requests = 0;
beforeEach(async () => {
  vi.resetModules();
  server = createServer(async (incoming, outgoing) => {
    const chunks: Buffer[] = [];
    for await (const chunk of incoming) chunks.push(chunk as Buffer);
    const body = Buffer.concat(chunks);
    const headers = new Headers();
    for (const [key, value] of Object.entries(incoming.headers))
      if (typeof value === "string") headers.set(key, value);
    // Four people sign in from four machines, not one: without an address
    // of its own every login shares one rate limit and the run waits a minute.
    requests += 1;
    headers.set("x-forwarded-for", `10.0.${requests >> 8}.${requests & 255}`);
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
  vi.stubEnv(
    "ZACK_ALLOWED_EMAILS",
    readFileSync(resolve(__dirname, "../../../../.env.example"), "utf8").match(
      /^ZACK_ALLOWED_EMAILS=(.+)$/m,
    )?.[1],
  );
  vi.stubEnv("ZACK_DEV_OTP", "424242");
  database = await createTestDb();
  state.runtime = { db: shared(database.db), bus: new EventBus() };
}, 120_000);
afterEach(async () => {
  vi.unstubAllEnvs();
  await new Promise((done) => server?.close(done));
  await database?.close();
});

/**
 * Runs the seed as a developer would, minus the database URL. It starts
 * outside the repository: Bun reads `.env` from the working directory, and a
 * developer's would point the seed's SQL at a real database.
 */
function seed(lang = "de") {
  const script = resolve(__dirname, "../../../../scripts/seed-demo.ts");
  return new Promise<{ code: number | null; out: string }>((done) => {
    const child = spawn("bun", ["--no-env-file", script, "--lang", lang], {
      cwd: tmpdir(),
      stdio: ["ignore", "pipe", "pipe"],
      env: {
        PATH: process.env.PATH ?? "/usr/bin:/bin",
        HOME: process.env.HOME ?? "/tmp",
        ZACK_URL: origin,
        ZACK_DEV_OTP: "424242",
      },
    });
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

it.each(["de", "en"])(
  "seeds a fresh %s workspace with three claimable tasks",
  async (language) => {
    const { code, out } = await seed(language);
    // The seed prints agent tokens; they never belong in a test report.
    const report = out
      .split("\n")
      .filter((line) => !/token/i.test(line))
      .slice(-25)
      .join("\n");
    expect(code, report).toBe(0);

    const db = database.db;
    const demo = await db.select().from(schema.task);
    const [owner] = await db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, "toni"));
    const claimable = await callOp(
      { db, actor: owner, now: new Date(), via: "ui" },
      "task.list",
      pinboardFilter,
    );
    expect(claimable).toHaveLength(3);
    if (language === "en") return;
    expect(out.includes("No DATABASE_URL")).toBe(true);
    expect(demo.length).toBeGreaterThan(40);
    expect((await db.select().from(schema.timeEntry)).length).toBeGreaterThan(
      20,
    );
    const clients = await db.select().from(schema.client);
    expect(clients.map((c) => c.name).sort()).toEqual([
      "Bühne Flimmerhut",
      "Töpferei Flockentakt",
    ]);
    for (const client of clients)
      expect(client.address).toMatch(/DEMO-0[12] Demodorf$/);
    expect(
      (await db.select().from(schema.user)).map((u) => u.email).sort(),
    ).toEqual(
      ["jonas", "lea", "mara", "toni"].map((name) => `${name}@example.test`),
    );
    // The agent that finishes its routine task leaves a handover first.
    const [agent] = await db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, "claude-toni"));
    const [routine] = await db
      .select()
      .from(schema.task)
      .where(
        and(
          eq(schema.task.title, "Pilotnotiz vorbereiten"),
          eq(schema.task.status, "done"),
        ),
      );
    expect(routine?.stand).toMatchObject({ by: agent.id, current: true });
    await db.update(schema.task).set({ status: "done" });
    const switched = await seed("en");
    expect(switched.code).not.toBe(0);
    expect(switched.out).toContain("already seeded in de");
  },
  600_000,
);
