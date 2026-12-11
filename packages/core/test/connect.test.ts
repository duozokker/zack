import { and, eq, gt, isNull, sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { permits, scopesFor } from "../src/access.ts";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type DeviceRequest,
  type GrantService,
  invokeOpWithEvents,
  type OpContext,
  type OpInput,
  provisionActor,
  schema,
} from "../src/index.ts";

describe("permits", () => {
  const read = { kind: "read" as const };
  const write = { kind: "write" as const };
  const destructive = { kind: "destructive" as const };
  it("gives sessions and zk_ tokens (no scopes) full rights", () => {
    expect(permits(undefined, destructive)).toBe(true);
  });
  it("nests read < work < admin", () => {
    expect(permits(scopesFor("read"), read)).toBe(true);
    expect(permits(scopesFor("read"), write)).toBe(false);
    expect(permits(scopesFor("work"), write)).toBe(true);
    expect(permits(scopesFor("work"), destructive)).toBe(false);
    expect(permits(scopesFor("admin"), destructive)).toBe(true);
  });
  it("grants nothing for unknown or empty scope lists", () => {
    expect(permits([], read)).toBe(false);
    expect(permits(["offline_access", "hub:x:read"], read)).toBe(false);
  });
});

let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let jonas: Actor;
const calls: string[] = [];
const pending: DeviceRequest = {
  clientId: "client-1",
  clientName: "Claude Code auf toni-mbp",
  verifiedHost: null,
  requestedScopes: ["zack:admin", "offline_access"],
  requestedAt: null,
  expiresAt: null,
  ip: "127.0.0.1",
  userAgent: "zack-cli",
  status: "pending",
};
const grants: GrantService = {
  deviceRequest: async () => pending,
  decideDevice: async (code, decision) => {
    calls.push(
      `device ${code} ${decision.approve ? decision.scope : "declined"}`,
    );
    return decision.approve ? `device-code-${code}-${calls.length}` : null;
  },
  authorizationRequest: async () => pending,
  decideAuthorization: async () =>
    `http://localhost/callback?code=c${calls.length}`,
  revoke: async (clientId, userId) => {
    calls.push(`revoke ${clientId} ${userId}`);
  },
};
/** What the first token mint does on the web server (see boundConnection). */
async function issued() {
  await database.db
    .update(schema.agentConnection)
    .set({ issuedAt: new Date().toISOString() })
    .where(isNull(schema.agentConnection.issuedAt));
}
const context = (actor: Actor, extra: Partial<OpContext> = {}): OpContext => ({
  db: database.db,
  actor,
  via: "ui",
  now: new Date(),
  grants,
  ...extra,
});

beforeAll(async () => {
  database = await createTestDb();
  const users = await database.db
    .insert(schema.user)
    .values([
      { id: "toni", name: "Toni Hartwig", email: "toni@example.test" },
      { id: "jonas", name: "Jonas Weber", email: "jonas@example.test" },
    ])
    .returning();
  toni = await provisionActor(database.db, users[0]);
  jonas = await provisionActor(database.db, users[1]);
  await database.db.insert(schema.oauthClient).values({
    id: "c1",
    clientId: "client-1",
    softwareId: "zack-pair",
    name: "Claude Code auf toni-mbp",
    redirectUris: [],
  });
}, 30_000);
afterAll(async () => {
  await database?.close();
});

describe("connection ops", () => {
  it("preselects at most work and never lets an agent approve", async () => {
    const shown = await callOp(context(toni), "connection.request", {
      code: "WXYZ-EFGH",
    });
    expect(shown.access).toBe("work");
    expect(shown.suggestedName).toBe("Claude Code");
    await expect(
      callOp(context(toni, { via: "cli" }), "connection.request", {
        code: "WXYZ-EFGH",
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
  });

  it("approves with the chosen level, then reconnects without a duplicate", async () => {
    const first = await callOp(context(toni), "connection.decide", {
      code: "WXYZ-EFGH",
      decision: "approve",
      name: "Claude Code",
      access: "read",
      days: 30,
    });
    expect(calls.at(-1)).toBe("device WXYZ-EFGH zack:read offline_access");
    const shown = await callOp(context(toni), "connection.request", {
      code: "WXYZ-EFGH",
    });
    expect(shown.currentAgent).toBe(first.agent?.handle);
    expect(shown.access).toBe("read");
    const second = await callOp(context(toni), "connection.decide", {
      code: "WXYZ-EFGH",
      decision: "approve",
      agent: first.agent?.handle,
      access: "work",
      days: 90,
    });
    expect(second.agent?.handle).toBe(first.agent?.handle);
    const rows = await database.db
      .select()
      .from(schema.agentConnection)
      .where(eq(schema.agentConnection.clientId, "client-1"));
    expect(rows.filter((row) => !row.revokedAt)).toHaveLength(1);
    const inbox = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.kind, "agent_connected"));
    expect(inbox.length).toBeGreaterThan(0);
    expect(JSON.stringify(inbox)).not.toMatch(/WXYZ|token/i);
  });

  async function checkWakeModes(
    ctx: OpContext,
    connection: typeof schema.agentConnection.$inferSelect,
    sibling: typeof connection,
  ) {
    const db = database.db;
    const report = (
      hooks: OpInput<"connection.update">["hooks"],
      runnerExpected = true,
      daemon = true,
      version = "current",
      refreshFailed = false,
    ) =>
      callOp(ctx, "connection.update", {
        id: connection.id,
        hooks,
        wakeCheck: { version, runnerExpected, daemon, refreshFailed },
      });
    const status = async (id = connection.id) =>
      (await callOp(ctx, "session.list", { waiting: true })).connections.find(
        (c) => c.id === id,
      )?.wakeStatus;
    const pulse = {
      workerId: crypto.randomUUID(),
      machine: "fixture",
      platform: "linux",
      version: "current",
      harnesses: ["codex"],
      concurrency: 1,
      dailyCap: 10,
      allowedDirectories: 0,
    };
    const workerRow = eq(schema.worker.id, pulse.workerId);
    const pulseAs = (connectionId?: string) =>
      callOp({ ...ctx, connectionId }, "worker.pulse", pulse);
    const commands = async () => {
      const prime = await callOp(ctx, "prime", {});
      const line =
        "manual" in prime && prime.manual.match(/^Listener mode.*$/m)?.[0];
      return (line && line.match(/zack (?:runner install|update|wait)/g)) || [];
    };
    try {
      expect(await commands()).toEqual([]); // HTTP-only pairing
      for (const [reason, args] of [
        ["cli_outdated", [{}, true, true, "old"]],
        ["listener", [{}, false]],
        ["runner_stopped", [{ codex: "review" }]],
        ["refresh_failed", [{}, true, true, "old", true]],
      ] as const) {
        await report(args[0], args[1], args[2], args[3], args[4]);
        expect(await status()).toBe(reason);
        if (reason === "cli_outdated")
          expect(await commands()).toEqual(["zack update"]);
        if (reason === "runner_stopped")
          expect(await commands()).toEqual(["zack runner install"]);
      }
      await pulseAs(connection.id);
      for (const [reason, hooks, daemon] of [
        ["codex_daemon_stopped", { codex: "ready" }, false],
        ["active", { codex: "ready" }, true],
        ["active", { codex: "review", "claude-code": "ready" }, false],
        ["hooks_missing", {}, true],
      ] as const) {
        await report(hooks, true, daemon);
        expect(await status()).toBe(reason);
      }
      await report({ cursor: "ready" });
      expect(await status()).toBe("hooks_missing");
      expect(await commands()).toEqual(["zack wait"]);
      await callOp(ctx, "worker.pulse", { ...pulse, resume: ["cursor"] });
      expect(await status()).toBe("active");
      await Promise.all([report({}), pulseAs(sibling.id)]);
      expect(await status()).toBe("runner_stopped");
      expect(await status(sibling.id)).toBe("hooks_missing");
      await pulseAs();
      expect(await status(sibling.id)).toBe("listener");
      await pulseAs(connection.id);
      await report({}, true, true, "old");
      await db
        .update(schema.worker)
        .set({ state: "paused", version: "old" })
        .where(workerRow);
      expect(await status()).toBe("paused");
      expect(await commands()).toEqual([]);
      await db
        .update(schema.worker)
        .set({ state: "ready", lastSeen: "2020-01-01T00:00:00Z" })
        .where(workerRow);
      await report({}, false);
      expect(await status()).toBe("listener");
      expect(await commands()).toEqual(["zack wait"]);
    } finally {
      await db.delete(schema.worker).where(workerRow);
      await db
        .update(schema.agentConnection)
        .set({ hooks: connection.hooks })
        .where(eq(schema.agentConnection.id, connection.id));
    }
  }

  it("registers lifecycle updates under the authenticated connection and limits session visibility", async () => {
    await issued();
    const [connection] = await database.db
      .select()
      .from(schema.agentConnection)
      .where(isNull(schema.agentConnection.revokedAt));
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.id, connection.agentId));
    const ctx = context(agent, { connectionId: connection.id });
    const details = {
      harness: "codex" as const,
      session: "thread-1",
      machine: "workstation",
    };
    await callOp(ctx, "session.touch", { ...details, state: "busy" });
    await callOp(ctx, "session.touch", { ...details, state: "idle" });
    for (const viewer of [ctx, context(toni)]) {
      expect((await callOp(viewer, "session.list", {})).sessions).toMatchObject(
        [{ ...details, state: "idle", connectionId: connection.id }],
      );
    }
    expect((await callOp(context(jonas), "session.list", {})).sessions).toEqual(
      [],
    );
  });

  it.each(["session.touch", "session.receive", "session.receipt"] as const)(
    "requires Work for %s",
    async (name) => {
      const [connection] = await database.db
        .select()
        .from(schema.agentConnection)
        .where(isNull(schema.agentConnection.revokedAt));
      const [agent] = await database.db
        .select()
        .from(schema.actor)
        .where(eq(schema.actor.id, connection.agentId));
      const ctx = context(agent, {
        connectionId: connection.id,
        scopes: scopesFor("read"),
      });
      const input =
        name === "session.touch"
          ? {
              harness: "codex",
              session: "read-session",
              machine: "test",
              state: "idle",
            }
          : name === "session.receive"
            ? { session: connection.id, mode: "start" }
            : { batch: connection.id, status: "delivered" };
      await expect(invokeOpWithEvents(ctx, name, input)).rejects.toMatchObject({
        code: "forbidden",
      });
    },
  );

  it("coalesces unread signals for an idle session and receipts them once", async () => {
    const [connection] = await database.db
      .select()
      .from(schema.agentConnection)
      .where(isNull(schema.agentConnection.revokedAt));
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.id, connection.agentId));
    const ctx = context(agent, { connectionId: connection.id });
    const [session] = (await callOp(ctx, "session.list", {})).sessions;
    await database.db.insert(schema.agentSignal).values(
      ["first", "second"].map((message) => ({
        agentId: agent.id,
        actorId: toni.id,
        kind: "assignment",
        message,
      })),
    );
    const batch = await callOp(ctx, "session.receive", {
      session: session.id,
      mode: "start",
    });
    expect(batch.events.map((row) => row.kind)).toEqual([
      "assignment",
      "assignment",
    ]);
    expect(JSON.stringify(batch.events)).not.toContain("first");
    await callOp(ctx, "session.receipt", {
      batch: batch.id!,
      status: "handed",
    });
    await callOp(ctx, "session.receipt", {
      batch: batch.id!,
      status: "delivered",
    });
    expect(
      (
        await callOp(ctx, "session.receive", {
          session: session.id,
          mode: "start",
        })
      ).events,
    ).toEqual([]);
  });

  it.each(["answer", "managed", "trash", "withdraw"])(
    "resolves one wait without an extra continuation: %s",
    async (scenario) => {
      const connection = await database.db.query.agentConnection.findFirst({
        where: isNull(schema.agentConnection.revokedAt),
      });
      const agent = (await database.db.query.actor.findFirst({
        where: eq(schema.actor.id, connection!.agentId),
      }))!;
      const ctx = context(agent, {
        connectionId: connection!.id,
        harnessSession: "wait-" + scenario,
      });
      const session = await callOp(ctx, "session.touch", {
        machine: "weekend",
        session: ctx.harnessSession!,
        harness: "codex",
        state: "idle",
      });
      const task = await callOp(ctx, "task.create", {
        title: "Review " + scenario,
        options: ["Yes", "No"],
        assignee: toni.handle,
      });
      const later = { ...ctx, now: new Date(+ctx.now + 3 * 86400000) };
      const priors = await database.db.select().from(schema.agentSignal);
      const since = Math.max(0, ...priors.map((row) => row.cursor));
      let managed: string | undefined, worker: string | undefined;
      try {
        if (scenario === "managed") {
          const [machine] = await database.db
            .insert(schema.worker)
            .values({
              agentId: agent.id,
              machine: "fixture",
              platform: "linux",
              version: "fixture",
              harnesses: ["codex"],
              concurrency: 1,
              dailyCap: 10,
              allowedDirectories: 0,
              onlineSince: ctx.now.toISOString(),
              lastSeen: ctx.now.toISOString(),
            })
            .returning();
          worker = machine.id;
          const other = await callOp(ctx, "request.takeover", {
            instruction: "Confirm",
            where: "Fixture",
            deadline: new Date(+ctx.now + 3600000).toISOString(),
          });
          const [run] = await database.db
            .insert(schema.agentRun)
            .values({
              agentId: agent.id,
              taskId: task.id,
              state: "needs_input",
              runner: "fixture",
              executor: "codex",
              listenAfter: since,
              workerId: machine.id,
              waitingRequestId: other.id,
              leaseUntil: ctx.now.toISOString(),
              deadline: ctx.now.toISOString(),
            })
            .returning();
          managed = run.id;
        }
        if (scenario === "withdraw") {
          const ask = await callOp(ctx, "request.ask", {
            question: "Confirm?",
            activity: "Fixture",
            blocker: "Approval",
            fallback: "No",
            options: ["Yes", "No"],
            recommended: "Yes",
            reason: "Fixture",
            deadline: new Date(+ctx.now + 3600000).toISOString(),
          });
          await callOp(ctx, "request.stop", {
            id: ask.id,
            reason: "Cancelled",
          });
          const rows = await database.db
            .select()
            .from(schema.agentSignal)
            .where(eq(schema.agentSignal.requestId, ask.id));
          const result = await callOp(ctx, "session.receive", {
            session: session.id,
            mode: "runner",
            cursors: rows.map((r) => r.cursor),
          });
          expect(result.events).toEqual([]);
          const wait = await database.db.query.sessionSubject.findFirst({
            where: eq(schema.sessionSubject.subject, ask.id),
          });
          expect(wait?.satisfied).toEqual(expect.any(Number));
          const receipt = await database.db.query.sessionSignal.findFirst({
            where: eq(schema.sessionSignal.cursor, wait!.satisfied!),
          });
          expect(receipt?.status).toBe("closed");
          return;
        }
        if (scenario === "trash")
          await callOp(ctx, "task.block", {
            id: task.num,
            text: "Waiting for fixture",
          });
        await callOp(ctx, "session.touch", {
          machine: "weekend",
          session: ctx.harnessSession!,
          harness: "codex",
          state: "ended",
        });
        if (scenario === "trash")
          await callOp(context(toni), "task.status", {
            id: task.num,
            status: "trash",
          });
        else
          await callOp(context(toni), "task.answer", {
            id: task.num,
            answer: "Yes",
          });
        const rows = (
          await database.db
            .select()
            .from(schema.agentSignal)
            .where(eq(schema.agentSignal.taskId, task.id))
        ).filter((r) => r.agentId === agent.id && r.cursor > since);
        if (scenario === "trash") {
          expect(
            (
              await callOp(ctx, "session.receive", {
                session: session.id,
                mode: "runner",
                cursors: rows.map((r) => r.cursor),
              })
            ).events,
          ).toEqual([]);
          expect(
            (
              await callOp(later, "session.list", { waiting: true })
            ).sessions.map((row) => row.id),
          ).not.toContain(session.id);
        } else {
          const got = await callOp(ctx, "task.get", { id: task.num });
          const cursors = rows.map((row) => row.cursor);
          if (!managed) expect(cursors).toEqual([got.answerCursor]);
          const mode = managed ? "runner" : "wait";
          const batch = await callOp(ctx, "session.receive", {
            mode,
            session: session.id,
            cursors: [got.answerCursor!],
          });
          expect(batch.events.map((row) => row.cursor)).toEqual([
            got.answerCursor,
          ]);
          for (const status of ["handed", "delivered"] as const)
            await callOp(ctx, "session.receipt", { batch: batch.id!, status });
          expect(
            (
              await callOp(ctx, "session.receive", {
                mode: "runner",
                session: session.id,
                cursors,
              })
            ).events,
          ).toEqual([]);
          if (managed)
            expect(
              (
                await database.db.query.agentRun.findFirst({
                  where: eq(schema.agentRun.id, managed),
                })
              )?.resumeSignalCursor,
            ).toBeNull();
        }
      } finally {
        await database.db
          .delete(schema.harnessSession)
          .where(eq(schema.harnessSession.id, session.id));
        await database.db
          .delete(schema.agentSignal)
          .where(
            and(
              eq(schema.agentSignal.agentId, agent.id),
              gt(schema.agentSignal.cursor, since),
            ),
          );
        if (managed)
          await database.db
            .delete(schema.agentRun)
            .where(eq(schema.agentRun.id, managed));
        if (worker)
          await database.db
            .delete(schema.worker)
            .where(eq(schema.worker.id, worker));
      }
    },
  );
  it("binds task.approve's terminal transition to its exact addressed cursor", async () => {
    const [connection] = await database.db
      .select()
      .from(schema.agentConnection)
      .where(isNull(schema.agentConnection.revokedAt));
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.id, connection.agentId));
    const ctx = context(agent, { connectionId: connection.id });
    const [task] = await database.db
      .insert(schema.task)
      .values({
        title: "Review fixture",
        creatorId: agent.id,
        assigneeId: agent.id,
        status: "review",
      })
      .returning();
    try {
      const owners = await Promise.all(
        ["weekend-one", "weekend-two"].map(async (native) => {
          const row = await callOp(ctx, "session.touch", {
            machine: "weekend",
            session: native,
            harness: "codex",
            state: "idle",
          });
          await callOp(ctx, "session.receive", {
            mode: "bind",
            session: row.id,
            task: task.num,
          });
          return row.id;
        }),
      );
      const blockers = [];
      for (const native of ["first-blocker", "next-blocker"]) {
        const row = await callOp(ctx, "session.touch", {
          machine: "weekend",
          session: native,
          harness: "codex",
          state: "idle",
        });
        // An independent blocker wait may open before the previous signal is claimed.
        await database.db
          .update(schema.task)
          .set({ assigneeId: null })
          .where(eq(schema.task.id, task.id));
        await callOp({ ...ctx, harnessSession: native }, "task.block", {
          id: task.num,
          text: "Waiting for a fixture",
        });
        await callOp(context(toni), "task.unblock", { id: task.num });
        const wait = await database.db.query.sessionSubject.findFirst({
          where: eq(schema.sessionSubject.sessionId, row.id),
        });
        expect(wait?.satisfied).toEqual(expect.any(Number));
        blockers.push({ id: row.id, cursor: wait!.satisfied! });
      }
      for (const [index, blocker] of blockers.entries()) {
        const wrong = await callOp(ctx, "session.receive", {
          mode: "start",
          session: blocker.id,
          cursors: [blockers[1 - index].cursor],
        });
        expect(wrong.events).toEqual([]);
        const right = await callOp(ctx, "session.receive", {
          mode: "start",
          session: blocker.id,
          cursors: [blocker.cursor],
        });
        expect(right.events.map((e) => e.cursor)).toEqual([blocker.cursor]);
      }
      const monday = { ...ctx, now: new Date(+ctx.now + 3 * 86400000) };
      await callOp({ ...context(toni), now: monday.now }, "task.approve", {
        id: task.num,
      });
      const signals = await database.db
        .select()
        .from(schema.agentSignal)
        .where(eq(schema.agentSignal.taskId, task.id));
      const terminal = signals
        .filter((row) => row.kind === "task" && row.agentId === agent.id)
        .sort((a, b) => b.cursor - a.cursor)[0];
      expect(terminal).toBeDefined();
      // Display text may be translated or edited, and a later task pointer has the same subject.
      await database.db
        .update(schema.agentSignal)
        .set({ message: "fixture text" })
        .where(eq(schema.agentSignal.taskId, task.id));
      await database.db.insert(schema.agentSignal).values({
        agentId: agent.id,
        kind: "task",
        taskId: task.id,
        message: "another update",
      });
      const got = await callOp(ctx, "task.get", { id: task.num });
      expect(got.answerCursor).toBe(terminal?.cursor);
      for (const owner of owners) {
        expect(
          (
            await callOp(monday, "session.list", { waiting: true })
          ).sessions.map((s) => s.id),
        ).toContain(owner);
        const claim = await callOp(monday, "session.receive", {
          mode: "runner",
          session: owner,
          cursors: [terminal!.cursor],
        });
        expect(claim.events.map((e) => e.cursor)).toEqual([terminal!.cursor]);
        await callOp(monday, "session.receipt", {
          batch: claim.id!,
          status: "handed",
        });
        await callOp(monday, "session.receipt", {
          batch: claim.id!,
          status: "delivered",
        });
      }
      for (const id of [...owners, ...blockers.map((b) => b.id)])
        await database.db
          .delete(schema.harnessSession)
          .where(eq(schema.harnessSession.id, id));
    } finally {
      await database.db
        .delete(schema.agentSignal)
        .where(eq(schema.agentSignal.taskId, task.id));
    }
  });

  it.each([
    "agent paused after reservation",
    "installation paused after reservation",
    "interval expires",
    "reused native session",
    "sibling writes while waiting",
    "blocker establishes wait",
    "legacy failed",
    "lost reservation",
    "failed before input",
    "lost queue launcher",
    "lost headless launcher",
    "busy before dispatch",
    "late daemon hook",
    "anonymous",
    "queued",
    "uncertain",
    "expired",
    "reclaimed",
    "bounded",
    "rollout",
    "replacement",
    "task focus",
    "key batch",
    "managed",
    "managed outcome",
  ])("reserves each delivery across consumers: %s", async (scenario) => {
    const [connection] = await database.db
      .select()
      .from(schema.agentConnection)
      .where(isNull(schema.agentConnection.revokedAt));
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.id, connection.agentId));
    const ctx = context(agent, { connectionId: connection.id });
    const [session] = (await callOp(ctx, "session.list", {})).sessions;
    const [signal] = await database.db
      .insert(schema.agentSignal)
      .values({
        agentId: agent.id,
        kind: "task",
        message: "task.update · a change",
      })
      .returning();
    const claim = (mode: string, extra: Record<string, unknown> = {}) =>
      invokeOpWithEvents(ctx, "session.receive", {
        session: session.id,
        mode,
        cursors: [signal.cursor],
        ...extra,
      }).then(
        (x) =>
          x.data as {
            id: string | null;
            events: { cursor: number; possiblySeen?: boolean }[];
          },
      );
    try {
      if (
        scenario.includes("paused after reservation") ||
        scenario === "interval expires"
      ) {
        await database.db
          .update(schema.agentSignal)
          .set({ connectionId: connection.id })
          .where(eq(schema.agentSignal.cursor, signal.cursor));
        const first = await claim("runner");
        if (!first.id) throw new Error("Missing reservation");
        if (scenario === "interval expires") {
          await callOp(ctx, "session.receipt", {
            batch: first.id,
            status: "handed",
          });
          await callOp(ctx, "session.receipt", {
            batch: first.id,
            status: "delivered",
          });
          const [more] = await database.db
            .insert(schema.agentSignal)
            .values({
              agentId: agent.id,
              connectionId: connection.id,
              kind: "task",
              message: "next",
            })
            .returning();
          const poll = (ms: number) =>
            callOp(
              { ...ctx, now: new Date(+ctx.now + ms) },
              "session.receive",
              { session: session.id, mode: "runner", cursors: [more.cursor] },
            );
          expect((await poll(55_000)).events).toEqual([]);
          const listener = await callOp(
            { ...ctx, now: new Date(+ctx.now + 55000) },
            "session.receive",
            { mode: "wait", session: session.id, cursors: [more.cursor] },
          );
          expect(listener.deferred).toEqual([
            {
              cursor: more.cursor,
              until: new Date(+ctx.now + 60000).toISOString(),
            },
          ]);
          expect((await poll(60_001)).events).toMatchObject([
            { cursor: more.cursor },
          ]);
        } else {
          const table = scenario.startsWith("agent")
            ? schema.actor
            : schema.agentConnection;
          const id = scenario.startsWith("agent") ? agent.id : connection.id;
          await database.db
            .update(table)
            .set({ wakeEnabled: false })
            .where(eq(table.id, id));
          try {
            expect(
              (
                await callOp(ctx, "session.receipt", {
                  batch: first.id,
                  status: "handed",
                })
              ).accepted,
            ).toBe(false);
            expect((await claim("start")).events).toMatchObject([
              { cursor: signal.cursor },
            ]);
          } finally {
            await database.db
              .update(table)
              .set({ wakeEnabled: true })
              .where(eq(table.id, id));
          }
        }
        // Each fixture gets independent automatic-wake budget.
        await database.db
          .delete(schema.sessionWake)
          .where(eq(schema.sessionWake.id, first.id));
      } else if (
        scenario === "reused native session" ||
        scenario === "sibling writes while waiting" ||
        scenario === "blocker establishes wait"
      ) {
        const touch = (
          native: string,
          state: "idle" | "ended",
          start = false,
        ) =>
          callOp(ctx, "session.touch", {
            session: native,
            harness: "codex",
            machine: "test",
            state,
            ...(start ? { receive: "start" as const } : {}),
          });
        const owner = await touch("own-" + scenario.split(" ")[0], "idle");
        const sibling = await touch(
          "sibling-" + scenario.split(" ")[0],
          "idle",
        );
        const task = await callOp(
          { ...ctx, harnessSession: "own-" + scenario.split(" ")[0] },
          "task.create",
          { title: "Wait owner " + scenario, assignee: null },
        );
        if (scenario === "blocker establishes wait") {
          for (const native of ["own-blocker", "sibling-blocker"])
            await callOp({ ...ctx, harnessSession: native }, "task.block", {
              id: task.num,
              text: "Waiting for a reply in " + native,
            });
          const binding = await database.db.query.sessionSubject.findFirst({
            where: eq(schema.sessionSubject.subject, task.id),
          });
          expect(binding?.sessionId).toBe(owner.id);
        } else
          await callOp(ctx, "session.receive", {
            mode: "bind",
            session: owner.id,
            task: task.num,
          });
        await callOp(
          { ...ctx, harnessSession: "sibling-" + scenario.split(" ")[0] },
          "comment.add",
          { id: task.num, text: "Incidental write" },
        );
        const freshSignal =
          scenario === "blocker establishes wait"
            ? await callOp(context(toni), "task.unblock", { id: task.num })
            : await callOp(context(toni), "task.status", {
                id: task.num,
                status: "done",
              });
        expect(freshSignal.id).toBe(task.id);
        const binding = await database.db.query.sessionSubject.findFirst({
          where: eq(schema.sessionSubject.subject, task.id),
        });
        expect(binding?.satisfied).toEqual(expect.any(Number));
        const receive = (id: string) =>
          claim("start", { session: id, cursors: [binding!.satisfied] });
        expect((await receive(sibling.id)).events).toEqual([]);
        if (scenario === "reused native session") {
          await touch("own-reused", "ended");
          const fresh = await touch("own-reused", "idle", true);
          expect(fresh.id).not.toBe(owner.id);
          expect(
            fresh.batch?.events.some((e) => e.cursor === binding!.satisfied),
          ).toBe(false);
        } else
          expect((await receive(owner.id)).events).toMatchObject([
            { cursor: binding!.satisfied },
          ]);
        await database.db
          .delete(schema.harnessSession)
          .where(
            eq(
              schema.harnessSession.session,
              "sibling-" + scenario.split(" ")[0],
            ),
          );
        await database.db
          .delete(schema.harnessSession)
          .where(
            eq(schema.harnessSession.session, "own-" + scenario.split(" ")[0]),
          );
      } else if (scenario === "legacy failed") {
        const first = await claim("start");
        if (!first.id) throw new Error("Missing reservation");
        await database.db
          .update(schema.sessionSignal)
          .set({ status: "failed" })
          .where(eq(schema.sessionSignal.batch, first.id));
        await database.db
          .update(schema.sessionWake)
          .set({ status: "failed" })
          .where(eq(schema.sessionWake.id, first.id));
        const later = { ...ctx, now: new Date(+ctx.now + 3_600_001) };
        const input = { session: session.id, cursors: [signal.cursor] };
        expect(
          (await callOp(later, "session.receive", { ...input, mode: "wait" }))
            .events,
        ).toEqual([]);
        expect(
          (await callOp(later, "session.receive", { ...input, mode: "start" }))
            .events,
        ).toMatchObject([{ cursor: signal.cursor, possiblySeen: true }]);
      } else if (
        scenario === "lost reservation" ||
        scenario === "failed before input"
      ) {
        await database.db
          .update(schema.agentSignal)
          .set({ connectionId: connection.id })
          .where(eq(schema.agentSignal.cursor, signal.cursor));
        const first = await claim("runner");
        if (!first.id) throw new Error("Missing reservation");
        if (scenario === "failed before input") {
          await callOp(ctx, "session.receipt", {
            batch: first.id,
            status: "handed",
          });
          await callOp(ctx, "session.receipt", {
            batch: first.id,
            status: "failed_before_input",
          });
        }
        const later = { ...ctx, now: new Date(+ctx.now + 3_600_001) };
        const next = await callOp(later, "session.receive", {
          session: session.id,
          mode: "runner",
          cursors: [signal.cursor],
        });
        expect(next.events).toMatchObject([
          { cursor: signal.cursor, possiblySeen: false },
        ]);
        expect(
          (
            await callOp(later, "session.receipt", {
              batch: first.id,
              status: "handed",
            })
          ).accepted,
        ).toBe(false);
      } else if (scenario.startsWith("lost ")) {
        const batch = await claim("start");
        const launching = scenario.includes("queue") ? "queueing" : "handed";
        await callOp(ctx, "session.receipt", {
          batch: batch.id!,
          status: launching,
        });
        const later = { ...ctx, now: new Date(+ctx.now + 3_600_001) };
        const input = { session: session.id, cursors: [signal.cursor] };
        expect(
          (await callOp(later, "session.receive", { ...input, mode: "runner" }))
            .events,
        ).toEqual([]);
        expect(
          (await callOp(later, "session.receive", { ...input, mode: "start" }))
            .events,
        ).toMatchObject([{ cursor: signal.cursor, possiblySeen: true }]);
      } else if (
        scenario === "busy before dispatch" ||
        scenario === "late daemon hook"
      ) {
        await database.db
          .update(schema.agentSignal)
          .set({ connectionId: connection.id })
          .where(eq(schema.agentSignal.cursor, signal.cursor));
        const batch = await claim("runner");
        expect(batch.id).toBeTruthy();
        const touch = (state: "busy" | "idle") =>
          callOp(ctx, "session.touch", {
            session: session.session,
            machine: session.machine,
            harness: "codex",
            state,
          });
        if (scenario === "busy before dispatch") {
          await touch("busy");
          const pending = await callOp(ctx, "session.receive", {
            mode: "wait",
            session: session.id,
            cursors: [signal.cursor],
          });
          expect(pending.deferred).toMatchObject([
            { cursor: signal.cursor, state: "in_flight" },
          ]);
          await touch("idle");
          expect(
            (
              await callOp(ctx, "session.receipt", {
                batch: batch.id!,
                status: "handed",
              })
            ).accepted,
          ).toBe(false);
          expect((await claim("wait")).events).toMatchObject([
            { cursor: signal.cursor, possiblySeen: false },
          ]);
        } else {
          await callOp(ctx, "session.receipt", {
            batch: batch.id!,
            status: "queueing",
            expectStart: true,
          });
          await callOp(ctx, "session.receipt", {
            batch: batch.id!,
            status: "delivered",
          });
          const [next] = await database.db
            .insert(schema.agentSignal)
            .values({
              agentId: agent.id,
              connectionId: connection.id,
              kind: "task",
              message: "next",
            })
            .returning();
          const later = { ...ctx, now: new Date(+ctx.now + 90_000) };
          const start = (dispatch?: string) =>
            callOp(later, "session.touch", {
              session: session.session,
              machine: session.machine,
              harness: "codex",
              state: "idle",
              receive: "start",
              lifecycle: "resume",
              dispatch,
            });
          const received = await start(batch.id!);
          expect(received.batch?.events).toEqual([]);
          expect(received.dispatch).toBe(batch.id);
          // A manual opening does not consume an outstanding daemon dispatch.
          expect((await start()).batch?.events).toMatchObject([
            { cursor: next.cursor },
          ]);
        }
      } else if (scenario === "anonymous") {
        const batch = await claim("wait", { session: undefined });
        expect(batch.events[0]?.cursor).toBe(signal.cursor);
        expect((await claim("start")).events).toEqual([]);
        if (!batch.id) throw new Error("Missing listener reservation");
        expect(
          (
            await callOp(ctx, "session.receipt", {
              batch: batch.id,
              status: "handed",
              expectStart: true,
            })
          ).accepted,
        ).toBe(false);
      } else if (scenario === "queued" || scenario === "uncertain") {
        const batch = await claim("start");
        await invokeOpWithEvents(ctx, "session.receipt", {
          batch: batch.id,
          status: scenario === "queued" ? "queueing" : scenario,
        });
        if (scenario === "queued")
          await invokeOpWithEvents(ctx, "session.receipt", {
            batch: batch.id,
            status: "queued",
          });
        const next = await claim("start");
        if (scenario === "queued") expect(next.events).toEqual([]);
        else
          expect(next.events[0]).toMatchObject({
            cursor: signal.cursor,
            possiblySeen: true,
          });
      } else if (scenario === "expired" || scenario === "reclaimed") {
        const first = await claim("start");
        const later = { ...ctx, now: new Date(+ctx.now + 3_600_001) };
        if (scenario === "reclaimed") {
          const second = await callOp(later, "session.receive", {
            session: session.id,
            mode: "start",
            cursors: [signal.cursor],
          });
          expect(second.events).toHaveLength(1);
        }
        const stale = await callOp(later, "session.receipt", {
          batch: first.id!,
          status: "handed",
        });
        expect(stale.accepted).toBe(false);
      } else if (scenario === "bounded") {
        const rows = await database.db
          .insert(schema.agentSignal)
          .values(
            Array.from({ length: 40 }, () => ({
              agentId: agent.id,
              kind: "task",
              message: "界".repeat(900),
            })),
          )
          .returning();
        const batch = await claim("start", {
          cursors: rows.map((x) => x.cursor),
        });
        expect(batch.events.length).toBeGreaterThan(0);
        expect(
          Buffer.byteLength(JSON.stringify(batch.events)),
        ).toBeLessThanOrEqual(16384);
      } else if (scenario === "rollout") {
        await database.db.execute(
          sql`update actor set wake_after=${signal.cursor} where id=${agent.id}`,
        );
        expect((await claim("start")).events).toEqual([]);
      } else if (scenario === "key batch") {
        await database.db
          .update(schema.workspaceArea)
          .set({ enabled: true })
          .where(eq(schema.workspaceArea.area, "keys"));
        const batchId = crypto.randomUUID();
        const [review] = await database.db
          .insert(schema.request)
          .values({
            requesterId: agent.id,
            ownerId: toni.id,
            deadline: ctx.now.toISOString(),
            question: {
              question: "Review key",
              activity: "Fixture",
              blocker: "",
              fallback: "Skip",
              options: [],
              recommended: "",
              reason: "Fixture",
            },
            approval: {
              fingerprint: "fixture",
              resource: "key-review",
              review: { batch: batchId, stage: "person", keys: [] },
            },
          })
          .returning();
        await database.db
          .update(schema.agentSignal)
          .set({ kind: "outcome", requestId: review.id })
          .where(eq(schema.agentSignal.cursor, signal.cursor));
        const first = await claim("wait", {
          session: undefined,
          focus: "outcome",
          request: batchId,
        });
        expect(first.events).toMatchObject([
          { batch: batchId, request: review.id, cursor: signal.cursor },
        ]);
        expect((await claim("start")).events).toEqual([]);
      } else if (scenario === "task focus") {
        expect((await claim("start", { focus: "task-answer" })).events).toEqual(
          [],
        );
      } else if (scenario === "replacement") {
        await database.db
          .update(schema.harnessSession)
          .set({ state: "replacing" })
          .where(eq(schema.harnessSession.id, session.id));
        try {
          expect((await claim("start")).events).toEqual([]);
        } finally {
          await database.db
            .update(schema.harnessSession)
            .set({ state: "idle" })
            .where(eq(schema.harnessSession.id, session.id));
        }
      } else {
        const t = await callOp(context(toni), "task.create", {
          title: "Managed reservation",
        });
        const [task] = await database.db
          .select()
          .from(schema.task)
          .where(eq(schema.task.num, t.num));
        await database.db
          .update(schema.agentSignal)
          .set({ taskId: task.id })
          .where(eq(schema.agentSignal.cursor, signal.cursor));
        const [run] = await database.db
          .insert(schema.agentRun)
          .values({
            agentId: agent.id,
            taskId: task.id,
            state: "running",
            runner: "fixture",
            listenAfter: signal.cursor - 1,
            executor: "codex",
            deadline: ctx.now.toISOString(),
            leaseUntil: ctx.now.toISOString(),
          })
          .returning({ id: schema.agentRun.id });
        if (scenario === "managed outcome") {
          const [request] = await database.db
            .insert(schema.request)
            .values({
              requesterId: agent.id,
              ownerId: toni.id,
              taskId: task.id,
              runId: run.id,
              deadline: ctx.now.toISOString(),
              question: {
                question: "Continue the run?",
                activity: "Fixture",
                blocker: "",
                fallback: "Skip",
                options: [],
                recommended: "",
                reason: "Fixture",
              },
            })
            .returning({ id: schema.request.id });
          await database.db
            .update(schema.agentSignal)
            .set({
              kind: "outcome",
              requestId: request.id,
              connectionId: connection.id,
            })
            .where(eq(schema.agentSignal.cursor, signal.cursor));
          expect((await claim("start")).events).toEqual([]);
          return;
        }
        expect((await claim("start")).events).toEqual([]);
        // A managed run has no installation identity and cannot reserve a connection-addressed update.
        await database.db
          .update(schema.agentSignal)
          .set({ connectionId: connection.id })
          .where(eq(schema.agentSignal.cursor, signal.cursor));
        expect((await claim("start")).events).toMatchObject([
          { cursor: signal.cursor },
        ]);
      }
    } finally {
      await database.db
        .delete(schema.agentSignal)
        .where(sql`${schema.agentSignal.cursor}>=${signal.cursor}`);
    }
  });

  it("routes an answer back to its writer across machines and defers limited wakes until session start", async () => {
    const [connection] = await database.db
      .select()
      .from(schema.agentConnection)
      .where(isNull(schema.agentConnection.revokedAt));
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.id, connection.agentId));
    await database.db.insert(schema.oauthClient).values({
      id: "test-server",
      clientId: "test-server",
      softwareId: "zack-cli",
      redirectUris: [],
    });
    const [remote] = await database.db
      .insert(schema.agentConnection)
      .values({
        clientId: "test-server",
        ownerId: toni.id,
        agentId: agent.id,
        scopes: scopesFor("work"),
        issuedAt: new Date().toISOString(),
      })
      .returning();
    const localCtx = context(agent, { connectionId: connection.id });
    await checkWakeModes(
      { ...localCtx, distributionVersion: "current" },
      connection,
      remote,
    );
    const serverCtx = context(agent, {
      connectionId: remote.id,
      harnessSession: "server-thread",
    });
    const [local] = (await callOp(localCtx, "session.list", {})).sessions;
    const session = await callOp(serverCtx, "session.touch", {
      machine: "server",
      session: "server-thread",

      thread: "mcp:test-thread",
      harness: "codex",
      state: "idle",
    });
    const question = await callOp(serverCtx, "request.takeover", {
      instruction: "Confirm the export",
      where: "Test workspace",
      deadline: new Date(Date.now() + 3600000).toISOString(),
    });
    await callOp(context(toni), "request.answer", {
      id: question.id,
      reply: "Erledigt",
    });
    const competing = await callOp(localCtx, "session.receive", {
      session: local.id,
      mode: "start",
    });
    expect(
      competing.events.some((event) => event.request === question.id),
    ).toBe(false);
    const received = await callOp(serverCtx, "session.receive", {
      session: session.id,
      mode: "runner",
    });
    expect(received.events).toMatchObject([
      { request: question.id, kind: "outcome", sender: toni.handle },
    ]);
    expect(
      (
        await callOp(serverCtx, "session.receive", {
          mode: "wait",
          cursors: received.events.map((e) => e.cursor),
        })
      ).events,
    ).toEqual([]);
    await database.db.insert(schema.agentSignal).values({
      agentId: agent.id,
      requestId: question.id,
      kind: "new_kind",
      message: "Review the result.",
    });
    expect(
      (
        await callOp(serverCtx, "session.receipt", {
          batch: received.id!,
          status: "handed",
          expectStart: true,
        })
      ).accepted,
    ).toBe(true);
    expect(
      (
        await callOp(serverCtx, "session.touch", {
          machine: "server",
          session: "server-thread",
          harness: "codex",
          state: "idle",
          dispatch: received.id!,
          receive: "start",
        })
      ).batch?.events,
    ).toEqual([]);
    await callOp(serverCtx, "session.receipt", {
      batch: received.id!,
      status: "started",
    });
    await callOp(serverCtx, "session.receipt", {
      batch: received.id!,
      status: "delivered",
    });
    expect(
      (
        await callOp(serverCtx, "session.receive", {
          session: session.id,
          mode: "runner",
        })
      ).events,
    ).toEqual([]);
    expect(
      (
        await callOp(serverCtx, "session.receive", {
          session: session.id,
          mode: "start",
        })
      ).events,
    ).toMatchObject([{ kind: "new_kind" }]);
    await database.db.insert(schema.agentSignal).values({
      agentId: agent.id,
      requestId: question.id,
      kind: "outcome",
      message: "Hop eight.",
      hop: 8,
    });
    const limit = async (reason: string) => {
      expect(
        (
          await callOp(serverCtx, "session.receive", {
            session: session.id,
            mode: "runner",
          })
        ).events,
      ).toEqual([]);
      const log = (await callOp(serverCtx, "session.list", {})).sessions;
      expect(log.find((row) => row.id === session.id)?.wakes).toContainEqual(
        expect.objectContaining({ status: "deferred", reason }),
      );
      const next = await callOp(serverCtx, "session.touch", {
        machine: "server",
        session: "server-thread",

        harness: "codex",
        state: "idle",
        lifecycle: "resume",
        receive: "start",
      });
      expect(next.batch?.events).toHaveLength(1);
      await callOp(serverCtx, "session.receipt", {
        batch: next.batch!.id!,
        status: "delivered",
      });
    };
    await limit("Session wake limit");
    await callOp(context(toni), "connection.update", {
      id: remote.id,
      wakeEnabled: false,
    });
    await database.db.insert(schema.agentSignal).values({
      agentId: agent.id,
      requestId: question.id,
      kind: "outcome",
      message: "While disabled.",
    });
    await limit("Waking disabled");
    await callOp(context(toni), "connection.update", {
      id: remote.id,
      wakeEnabled: true,
    });
    const [prior] = await database.db
      .select()
      .from(schema.sessionWake)
      .where(eq(schema.sessionWake.id, received.id!));
    await database.db.insert(schema.sessionWake).values(
      Array.from({ length: 19 }, () => ({
        ...prior,
        id: crypto.randomUUID(),
      })),
    );
    await database.db.insert(schema.agentSignal).values({
      agentId: agent.id,
      requestId: question.id,
      kind: "outcome",
      message: "Over budget.",
    });
    await limit("Daily wake limit");
    await callOp(context(toni), "connection.revoke", { id: remote.id });
  });

  it("enforces the connection's scopes on every operation", async () => {
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.kind, "agent"));
    const scoped = context(agent, { via: "mcp", scopes: scopesFor("read") });
    await expect(callOp(scoped, "me", {})).resolves.toBeTruthy();
    await expect(
      callOp(scoped, "task.create", { title: "Nope", project: "x" }),
    ).rejects.toMatchObject({ code: "forbidden" });
  });

  it("needs the highest level to move a task to the trash", async () => {
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.kind, "agent"));
    const task = await callOp(context(toni), "task.create", { title: "Alt" });
    const as = (level: "work" | "admin") =>
      context(agent, { via: "mcp", scopes: scopesFor(level) });
    await expect(
      callOp(as("work"), "task.status", { id: task.num, status: "trash" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(as("work"), "task.status", {
      id: task.num,
      status: "backlog",
    });
    const trashed = await callOp(as("admin"), "task.status", {
      id: task.num,
      status: "trash",
    });
    expect(trashed.status).toBe("trash");
  });

  it("lets a read-only agent disconnect itself, and nothing else", async () => {
    await issued();
    const [row] = await callOp(context(toni), "connection.list", {});
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, row.agent));
    const scoped = context(agent, {
      via: "cli",
      scopes: scopesFor("read"),
      connectionId: row.id,
    });
    await expect(
      callOp(scoped, "connection.revoke", { all: true }),
    ).rejects.toMatchObject({ code: "forbidden" });
    const declared = await callOp(scoped, "connection.update", {
      id: row.id,
      capabilities: ["Shell auf toni-mbp", "Browser mit deinen Logins"],
    });
    expect(declared.capabilities).toHaveLength(2);
    // It reports whether its harnesses run Zack's hooks; reports merge.
    await callOp(scoped, "connection.update", {
      id: row.id,
      hooks: { codex: "review", "claude-code": "ready" },
    });
    await callOp(scoped, "connection.update", {
      id: row.id,
      hooks: { codex: "ready" },
    });
    expect(
      (await callOp(context(toni), "connection.list", {}))[0].hooks,
    ).toEqual({ codex: "ready", "claude-code": "ready" });
    expect((await callOp(scoped, "me", {})).connection?.hooks).toEqual({
      codex: "ready",
      "claude-code": "ready",
    });
    await expect(
      callOp(scoped, "connection.update", {
        id: row.id,
        // Not a harness Zack installs hooks for.
        hooks: { vim: "ready" } as never,
      }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(scoped, "connection.update", { id: row.id, access: "admin" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(scoped, "connection.revoke", { id: row.id });
    expect(await callOp(context(toni), "connection.list", {})).toHaveLength(0);
    await callOp(context(toni), "connection.decide", {
      code: "WXYZ-EFGH",
      decision: "approve",
      agent: agent.handle,
      access: "work",
      days: 1,
    });
  });

  it("lets only the approver or owner change it, and revokes at once", async () => {
    await issued();
    const [row] = await callOp(context(toni), "connection.list", {});
    await expect(
      callOp(context(jonas), "connection.update", {
        id: row.id,
        access: "admin",
      }),
    ).rejects.toMatchObject({
      code: expect.stringMatching(/forbidden|not_found/),
    });
    await callOp(context(toni, { via: "cli" }), "connection.revoke", {
      all: true,
    });
    expect(calls.at(-1)).toBe("revoke client-1 toni");
    expect(await callOp(context(toni), "connection.list", {})).toHaveLength(0);
    // The persisted audit payload, not just its labels, holds no secret.
    const events = await database.db.select().from(schema.event);
    expect(events.map(({ op }) => op)).toEqual(
      expect.arrayContaining(["connection.decide", "connection.revoke"]),
    );
    expect(
      events.flatMap(({ changes }) => changes).map(({ entity }) => entity),
    ).toEqual(expect.arrayContaining(["agent_connection", "inbox_item"]));
    expect(JSON.stringify(events)).not.toMatch(/WXYZ|EFGH|access_token|zk_/i);
  });

  it("keeps connection changes out of generic history revert", async () => {
    const approved = await callOp(context(toni), "connection.decide", {
      code: "WXYZ-EFGH",
      decision: "approve",
      name: "Revert",
      access: "admin",
    });
    const id = approved.connection?.id ?? "";
    const { events } = await invokeOpWithEvents(
      context(toni),
      "connection.update",
      { id, access: "read" },
    );
    for (const person of [jonas, toni])
      await expect(
        callOp(context(person), "history.revert", { id: events?.[0] ?? "" }),
      ).rejects.toMatchObject({ code: "forbidden" });
    await issued();
    const [row] = await callOp(context(toni), "connection.list", {});
    expect(row.access).toBe("read");
    await callOp(context(toni), "connection.revoke", { id });
  });

  it("removes a connected agent: disconnects it and keeps it as former actor", async () => {
    const approved = await callOp(context(toni), "connection.decide", {
      code: "WXYZ-EFGH",
      decision: "approve",
      name: "Weg",
      access: "work",
    });
    const handle = approved.agent?.handle ?? "";
    calls.length = 0;
    await callOp(context(toni), "agent.delete", { handle });
    expect(calls).toEqual(["revoke client-1 toni"]);
    const [row] = await database.db
      .select()
      .from(schema.agentConnection)
      .where(eq(schema.agentConnection.id, approved.connection?.id ?? ""));
    expect(row.revokedAt).not.toBeNull();
    const [agent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, handle));
    expect(agent.removedAt).not.toBeNull();
  });

  it("never preselects more than asked for or work, even after admin", async () => {
    const approved = await callOp(context(toni), "connection.decide", {
      code: "WXYZ-EFGH",
      decision: "approve",
      name: "Vorher",
      access: "admin",
    });
    const shown = async (requestedScopes: string[]) => {
      pending.requestedScopes = requestedScopes;
      return (
        await callOp(context(toni), "connection.request", {
          code: "WXYZ-EFGH",
        })
      ).access;
    };
    try {
      expect(await shown(["zack:admin", "offline_access"])).toBe("work");
      expect(await shown(["zack:read", "offline_access"])).toBe("read");
    } finally {
      pending.requestedScopes = ["zack:admin", "offline_access"];
      await callOp(context(toni), "connection.revoke", {
        id: approved.connection?.id ?? "",
      });
    }
  });
});

describe("start links and the standing block", () => {
  it("parses the three start kinds and nothing else", async () => {
    const { parseStart } = await import("../src/start.ts");
    expect(parseStart("Z-12")?.op).toBe("task.get");
    expect(parseStart("i-3")?.input).toEqual({ id: 3 });
    expect(parseStart("next")?.op).toBe("task.next");
    expect(parseStart("../etc")).toBeNull();
  });
  it("keeps the standing block under 1.5 KB, with no workspace text in it", async () => {
    const { standingBlock, zackLine } = await import("../src/rules.ts");
    const block = standingBlock("https://zack.example.com");
    expect(Buffer.byteLength(block)).toBeLessThan(1536);
    expect(block).toContain("https://zack.example.com");
    expect(block).not.toMatch(/zack_|zk_|zp_/);
    expect(zackLine.split(". ")).toHaveLength(2);
  });
});
