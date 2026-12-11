import { randomBytes, randomUUID } from "node:crypto";
import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { waitingCount } from "../src/inbox-cards.ts";
import { callOp, type OpContext, schema } from "../src/index.ts";
import { countWaitingInbox } from "../src/ops/collaboration.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
beforeAll(async () => {
  database = await createTestDb();
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
}, 30000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await database?.close();
});

const midnight = Date.parse("2026-07-07T22:00:00Z");
const ctx = (actor: OpContext["actor"], seconds: number): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  tz: "Europe/Berlin",
  now: new Date(midnight + seconds * 1000),
});
async function fixture(
  form: "text" | "credential" = "text",
  explicitTarget = true,
) {
  async function person(kind: "human" | "agent", ownerId?: string) {
    const handle = `p-${randomUUID().slice(0, 8)}`;
    const [row] = await database.db
      .insert(schema.actor)
      .values({
        kind,
        role: kind === "human" ? "owner" : "member",
        name: handle,
        handle,
        ownerId,
      })
      .returning();
    return row;
  }
  const owner = await person("human");
  const sourceOwner = await person("human");
  const sender = await person("agent", sourceOwner.id);
  const agent = await person("agent", owner.id);
  const tag = `check-${randomUUID().slice(0, 8)}`;
  const profile = {
    agent: agent.handle,
    description: "Prüfung",
    tags: [tag],
    shared: [{ ownerId: sourceOwner.id, tag }],
  };
  await callOp(ctx(owner, -10), "agent.profile", profile);
  const workerId = randomUUID();
  const pulse = {
    workerId,
    machine: "worker",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  };
  await callOp(ctx(agent, -9), "worker.pulse", pulse);
  const origin = await callOp(ctx(sourceOwner, -8), "task.create", {
    title: "Ausgangsaufgabe",
    assignee: sender.handle,
  });
  let row = await callOp(ctx(sender, -7), "request.handoff", {
    target: explicitTarget ? agent.handle : undefined,
    shared: true,
    capability: tag,
    form,
    task: origin.num,
    need: "Prüfung übernehmen",
    why: "Prüfung fehlt",
    done: "Beleg abgelegt",
    deadline: new Date(midnight + 3600000).toISOString(),
  });
  if (form === "credential")
    row = await callOp(ctx(owner, -6), "request.decide", {
      id: row.id,
      decision: "once",
    });
  const child = row.handoff?.workTaskNumber;
  if (!child) throw Error("missing handoff task");
  const start = () =>
    callOp(ctx(agent, -5), "run.start", {
      task: child,
      workerId,
      runner: workerId,
      executor: "fixture",
    });
  async function launch() {
    const run = await start();
    const turn = {
      id: run.id,
      runner: workerId,
      turnLeaseId: run.turnLeaseId ?? undefined,
    };
    expect(
      (await callOp(ctx(agent, -4), "run.heartbeat", { ...turn, launch: true }))
        .launchedAt,
    ).toBeTruthy();
    return turn;
  }
  const wait = () =>
    callOp(ctx(sender, 50), "request.wait", { id: row.id, seconds: 0 });
  return {
    owner,
    sourceOwner,
    sender,
    agent,
    profile,
    pulse,
    row,
    origin,
    child,
    start,
    launch,
    wait,
    person,
  };
}

it.each(["expired", "undated"])(
  "returns a queued %s standing grant to the receiving owner with the same task",
  async (grant) => {
    const { owner, sourceOwner, agent, profile, pulse, row, child } =
      await fixture();
    if (grant === "undated") {
      await database.db
        .update(schema.actor)
        .set({ capabilityProfile: { ...profile, allowed: [] } })
        .where(eq(schema.actor.id, agent.id));
    }
    const time = grant === "expired" ? 1 : -2;
    await callOp(ctx(agent, time), "worker.pulse", pulse);
    const listed = await callOp(ctx(owner, time), "request.list", {
      id: row.id,
    });
    expect(listed.requests[0]).toMatchObject({
      reviewerId: owner.id,
      targetId: agent.id,
      decision: null,
      handoff: { workTaskNumber: child },
    });
    const inbox = await database.db.query.inboxItem.findFirst({
      where: eq(schema.inboxItem.requestId, row.id),
    });
    expect(inbox).toMatchObject({ actorId: owner.id, clearedAt: null });
    await expect(
      callOp(ctx(sourceOwner, time), "request.decide", {
        id: row.id,
        decision: "once",
      }),
    ).rejects.toThrow("receiving");
    const renewed = await callOp(ctx(owner, time), "request.decide", {
      id: row.id,
      decision: "once",
    });
    expect(renewed.handoff?.workTaskNumber).toBe(child);
    expect(
      (
        await callOp(ctx(agent, time), "worker.queue", {
          workerId: pulse.workerId,
        })
      ).tasks.map((t) => t.num),
    ).toContain(child);
  },
);

it("keeps an undated legacy handoff without a worker task in the receiver's inbox while offline", async () => {
  const { owner, agent, sender, profile, pulse, row, child } = await fixture();
  await database.db.delete(schema.task).where(eq(schema.task.num, child));
  if (!row.handoff) throw Error("missing handoff");
  await database.db
    .update(schema.request)
    .set({
      handoff: {
        ...row.handoff,
        workTaskId: undefined,
        workTaskNumber: undefined,
      },
    })
    .where(eq(schema.request.id, row.id));
  await database.db
    .update(schema.actor)
    .set({ capabilityProfile: { ...profile, allowed: [] } })
    .where(eq(schema.actor.id, agent.id));
  await callOp(ctx(owner, 45), "sweep", {});
  expect(
    (await callOp(ctx(sender, 45), "request.list", { id: row.id })).requests[0],
  ).toMatchObject({ decision: null, targetId: agent.id, reviewerId: owner.id });
  await callOp(ctx(agent, 46), "worker.pulse", pulse);
  const approved = await callOp(ctx(owner, 47), "request.decide", {
    id: row.id,
    decision: "once",
  });
  expect(approved.handoff?.workTaskNumber).toBeTypeOf("number");
});

it.each(["finish", "deliver"] as const)(
  "keeps a launched standing grant across midnight through %s and acknowledges the sender once",
  async (path) => {
    const { owner, agent, sender, row, child, launch, wait } = await fixture();
    const turn = await launch();
    await callOp(ctx(owner, 1), "sweep", {});
    expect(
      (await callOp(ctx(agent, 2), "run.heartbeat", turn)).cancelRequestedAt,
    ).toBeNull();
    if (path === "deliver")
      await callOp(ctx(agent, 3), "request.deliver", {
        id: row.id,
        result: "Erster Beleg",
        evidence: "Geprüft",
      });
    const finish = {
      ...turn,
      outcome: "done" as const,
      bullets: ["Automatischer Beleg"],
      evidence: "Geprüft",
    };
    expect((await callOp(ctx(agent, 4), "run.finish", finish)).state).toBe(
      "succeeded",
    );
    await callOp(ctx(agent, 5), "run.finish", finish);
    expect(await wait()).toMatchObject({
      answer: path === "deliver" ? "Erster Beleg" : "Automatischer Beleg",
    });
    const task = await callOp(ctx(owner, 5), "task.get", { id: child });
    expect(task.status).toBe("review");
    const signals = await database.db.query.agentSignal.findMany({
      where: eq(schema.agentSignal.taskId, task.id),
    });
    expect(
      signals.filter((s) => s.kind === "takeover" && s.agentId === sender.id),
    ).toHaveLength(1);
  },
);

it("allows a private delivery to finish once and rejects credential-shaped heartbeat text before either write path", async () => {
  const { agent, row, origin, owner, launch, wait } =
    await fixture("credential");
  const turn = await launch();
  const secret = "token=fixture-only-value";
  for (const field of ["externalRef", "outputTail"]) {
    await expect(
      callOp(ctx(agent, 1), "run.heartbeat", { ...turn, [field]: secret }),
    ).rejects.toThrow("private credential");
  }
  expect(
    (await callOp(ctx(agent, 1), "run.output", { id: turn.id })).output,
  ).toBeNull();
  const delivered = await callOp(ctx(agent, 2), "request.deliver", {
    id: row.id,
    result: "Privat geliefert",
    evidence: "Privater Kanal",
    credential: secret,
  });
  expect(
    (
      await callOp(ctx(agent, 3), "run.finish", {
        ...turn,
        outcome: "done",
        evidence: "Zugestellt",
      })
    ).state,
  ).toBe("succeeded");
  expect(await wait()).toMatchObject({
    credentialRef: delivered.credentialRef,
    answer: "Privat geliefert",
  });
  const comments = await callOp(ctx(owner, 3), "comment.list", {
    id: origin.num,
  });
  expect(comments.filter((c) => c.body.includes(row.id))).toHaveLength(1);
  expect(JSON.stringify(comments)).not.toContain(secret);
});

it("wakes a waiting handoff run without copying a credential from a human comment into the run", async () => {
  const { owner, agent, child, launch } = await fixture();
  const turn = await launch();
  await callOp(ctx(agent, -3), "run.finish", {
    ...turn,
    outcome: "needs_input",
    externalRef: "session",
    evidence: "Warte auf Rückmeldung.",
  });
  const sensitive = "token=fixture-only-value";
  await expect(
    callOp(ctx(owner, -2), "run.resume", { id: turn.id, answer: sensitive }),
  ).rejects.toThrow("private credential");
  await callOp(ctx(owner, -1), "comment.add", { id: child, text: sensitive });
  const resumed = await database.db.query.agentRun.findFirst({
    where: eq(schema.agentRun.id, turn.id),
  });
  expect(resumed?.resumeSignalCursor).toEqual(expect.any(Number));
  expect(resumed?.resumeAnswer).toBe(String(resumed?.resumeSignalCursor));
  expect(resumed?.resumeAnswer).not.toContain(sensitive);
});

it.each(["stop", "revoke"])(
  "honours an explicit %s after launch",
  async (action) => {
    const { owner, agent, profile, row, launch } = await fixture();
    const turn = await launch();
    if (action === "stop")
      await callOp(ctx(owner, -3), "request.stop", { id: row.id });
    else
      await callOp(ctx(owner, -3), "agent.profile", { ...profile, shared: [] });
    expect(
      (await callOp(ctx(agent, 1), "run.heartbeat", turn)).cancelRequestedAt,
    ).toBeTruthy();
    await expect(
      callOp(ctx(agent, 2), "request.deliver", {
        id: row.id,
        result: "Ergebnis",
        evidence: "Beleg",
      }),
    ).rejects.toThrow();
  },
);

it.each(["same", "replacement"])(
  "restores a route to the %s agent with exactly one live worker task",
  async (route) => {
    const { owner, sender, agent, profile, pulse, row, child, person } =
      await fixture("credential", false);
    await callOp(ctx(owner, 45), "sweep", {});
    const detached = await callOp(ctx(sender, 45), "request.list", {
      id: row.id,
    });
    expect(detached.requests[0]).toMatchObject({
      targetId: null,
      handoff: { workTaskNumber: child },
    });
    const recipient =
      route === "same" ? agent : await person("agent", owner.id);
    await callOp(ctx(owner, 46), "agent.profile", {
      ...profile,
      agent: recipient.handle,
    });
    const newPulse =
      route === "same" ? pulse : { ...pulse, workerId: randomUUID() };
    await callOp(ctx(recipient, 47), "worker.pulse", newPulse);
    const restored = await callOp(ctx(owner, 48), "request.decide", {
      id: row.id,
      decision: "once",
    });
    expect(restored?.targetId).toBe(recipient.id);
    const old = await callOp(ctx(owner, 48), "task.get", { id: child });
    if (route === "same") expect(restored.handoff?.workTaskNumber).toBe(child);
    else expect(old.status).toBe("trash");
    const tasks = await database.db.query.task.findMany({
      where: eq(schema.task.creatorId, row.requesterId),
    });
    expect(tasks.filter((t) => t.status !== "trash")).toHaveLength(1);
  },
);

it.each(["answer", "deliver"])(
  "lets the receiving owner take over a lost handoff and %s the sender",
  async (path) => {
    const { owner, sourceOwner, agent, row, child, launch, wait } =
      await fixture();
    const turn = await launch();
    await callOp(ctx(owner, 42), "sweep", {});
    const card = (
      await callOp(ctx(owner, 42), "request.list", { task: child })
    ).requests.find((r) => r.recoveryRunId === turn.id);
    if (!card) throw Error("missing recovery");
    expect(card.question.recommended).toBe("Take over yourself");
    await callOp(ctx(owner, 43), "request.answer", {
      id: card.id,
      reply: card.question.recommended,
    });
    await callOp(ctx(owner, 44), "sweep", {});
    expect(
      (await callOp(ctx(owner, 44), "task.get", { id: child })).assigneeId,
    ).toBe(owner.id);
    expect(
      (await callOp(ctx(owner, 44), "request.list", { id: row.id }))
        .requests[0],
    ).toMatchObject({ targetId: owner.id, reviewerId: owner.id });
    await expect(
      callOp(ctx(sourceOwner, 45), "request.answer", {
        id: row.id,
        reply: "Fremd",
      }),
    ).rejects.toThrow();
    await expect(
      callOp(ctx(agent, 45), "request.deliver", {
        id: row.id,
        result: "Fremd",
        evidence: "Beleg",
      }),
    ).rejects.toThrow();
    if (path === "answer")
      await callOp(ctx(owner, 46), "request.answer", {
        id: row.id,
        reply: "Geprüft",
      });
    else
      await callOp(ctx(owner, 46), "request.deliver", {
        id: row.id,
        result: "Geprüft",
        evidence: "Beleg",
      });
    expect(await wait()).toMatchObject({ answer: "Geprüft" });
  },
);

it("allows a sender to withdraw queued work before launch and leaves a receipt on its source, the reason in the request", async () => {
  const { row, owner, agent, sender, origin, child, start } = await fixture();
  for (const actor of [owner, agent])
    await expect(
      callOp(ctx(actor, -6), "request.stop", {
        id: row.id,
        reason: "Schon erledigt.",
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
  expect(
    await callOp(ctx(sender, -6), "request.stop", {
      id: row.id,
      reason: "Schon erledigt.",
    }),
  ).toMatchObject({ state: "withdrawn", answeredAt: null });
  expect(
    await database.db.query.task.findFirst({
      where: eq(schema.task.num, child),
    }),
  ).toMatchObject({ status: "trash" });
  await expect(start()).rejects.toThrow();
  expect(
    (await callOp(ctx(agent, -5), "request.wait", { since: 0, seconds: 0 }))
      .events,
  ).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ kind: "withdrawn", requestId: row.id }),
    ]),
  );
  // The task is a team record: the receipt names the request, the reason
  // stays in it.
  const receipts = (
    await callOp(ctx(sender, -5), "comment.list", { id: origin.num })
  ).map((c) => c.body);
  expect(receipts.join(" ")).toContain(row.id);
  expect(receipts.join(" ")).not.toContain("Schon erledigt.");
});

it("preserves a launched handoff through delivery and explains the delivered outcome", async () => {
  const { row, sender, agent, launch } = await fixture();
  await launch();
  const withdraw = () =>
    callOp(ctx(sender, -3), "request.stop", {
      id: row.id,
      reason: "Nicht mehr nötig.",
    });
  await expect(withdraw()).rejects.toThrow("already in progress");
  await callOp(ctx(agent, -3), "request.deliver", {
    id: row.id,
    result: "Bericht fertig.",
    evidence: "Im Entwurf.",
  });
  await expect(withdraw()).rejects.toThrow("delivered. Read its outcome");
});

it("keeps a takeover past its deadline a record through the sweep, without a push", async () => {
  const { owner, sourceOwner, row, child, launch } = await fixture();
  const turn = await launch();
  await callOp(ctx(owner, 42), "sweep", {});
  const card = (
    await callOp(ctx(owner, 42), "request.list", { task: child })
  ).requests.find((r) => r.recoveryRunId === turn.id);
  if (!card) throw Error("missing recovery");
  await callOp(ctx(owner, 43), "request.answer", {
    id: card.id,
    reply: card.question.recommended,
  });
  const messages: string[] = [];
  const push = {
    origin: "https://zack.example.test",
    publicKey: "test",
    async send(_subscription: unknown, payload: string) {
      messages.push(payload);
      return 201;
    },
  };
  const people = [owner, sourceOwner];
  for (const [i, person] of people.entries()) {
    await callOp({ ...ctx(person, 44), push }, "push.subscribe", {
      endpoint: `https://fcm.googleapis.com/fcm/send/takeover-${i}-${row.id}`,
      p256dh: "A".repeat(87),
      auth: "B".repeat(22),
      device: "Takeover fixture",
    });
    // One open question each, so the SQL count has a limit to pass.
    const [asked] = await database.db
      .insert(schema.request)
      .values({
        ownerId: person.id,
        requesterId: row.requesterId,
        question: {
          activity: "Prüft",
          blocker: "Wartet",
          question: "Offen?",
          options: ["Ja", "Nein"],
          recommended: "Ja",
          reason: "Ja hält den Plan",
          fallback: "Ich nehme Ja",
        },
        deadline: new Date(midnight + 7_200_000).toISOString(),
      })
      .returning();
    await database.db
      .insert(schema.inboxItem)
      .values({ actorId: person.id, kind: "request", requestId: asked.id });
  }
  const jobs: Promise<void>[] = [];
  await callOp(
    {
      ...ctx(owner, 3700),
      push,
      background: (job: Promise<void>) => void jobs.push(job),
    },
    "sweep",
    {},
  );
  await Promise.all(jobs);
  expect(messages).toHaveLength(0);
  const swept = await database.db.query.request.findFirst({
    where: eq(schema.request.id, row.id),
  });
  expect(swept).toMatchObject({ targetId: owner.id });
  expect(swept?.fallbackAt).toBeTruthy();
  for (const person of people) {
    const all = await callOp(ctx(person, 3700), "inbox.list", {
      includeAllKinds: true,
    });
    for (const item of all.filter((r) => r.requestId === row.id))
      expect(item.role).toBe("record");
    // The SQL that picks waiting rows agrees: none waits past the limit.
    const waiting = all.filter((r) => r.role === "blocker");
    const cards = new Set(waiting.map((r) => r.card)).size;
    const page = await callOp(ctx(person, 3700), "inbox.list", {
      includeAllKinds: true,
      limit: cards,
    });
    expect(page.some((r) => r.waitingLeft)).toBe(false);
  }
});

it("tells each reader of an open hand-over whether it asks them", async () => {
  const { owner, sourceOwner, sender, row } = await fixture("credential");
  const asks = async (who: OpContext["actor"]) =>
    (await callOp(ctx(who, 1), "request.list", { id: row.id })).requests[0]
      ?.asksYou;
  const stored = await database.db.query.request.findFirst({
    where: eq(schema.request.id, row.id),
  });
  // Pending a fresh review: the receiving owner decides, nobody else.
  await database.db
    .update(schema.request)
    .set({ decision: null, decidedAt: null })
    .where(eq(schema.request.id, row.id));
  expect(await asks(owner)).toBe(true);
  expect(await asks(sourceOwner)).toBe(false);
  expect(await asks(sender)).toBe(false);
  expect(stored?.reviewerId ?? stored?.ownerId).toBe(owner.id);
});

it("asks the sending owner about a tagged hand-over only once nobody claimed it", async () => {
  const { sourceOwner, sender } = await fixture();
  const row = await callOp(ctx(sender, 0), "request.handoff", {
    capability: `none-${randomUUID().slice(0, 8)}`,
    form: "text",
    need: "Prüfung übernehmen",
    why: "Prüfung fehlt",
    done: "Beleg abgelegt",
    deadline: new Date(midnight + 3600000).toISOString(),
  });
  expect(row.targetId).toBeNull();
  const seen = async (seconds: number) => {
    const at = ctx(sourceOwner, seconds);
    const listed = await callOp(at, "request.list", { id: row.id });
    const inbox = await callOp(at, "inbox.list", { includeAllKinds: true });
    // The SQL that picks waiting rows (the badge) agrees with the role.
    expect(await countWaitingInbox(at)).toBe(waitingCount(inbox));
    const roles = inbox
      .filter((item) => item.requestId === row.id)
      .map((item) => item.role);
    return { asksYou: listed.requests[0]?.asksYou, roles };
  };
  // Offered to agents by its tag: nobody told the owner, nothing to answer.
  expect(await seen(1)).toEqual({ asksYou: false, roles: [] });
  // A row of it the owner holds anyway (an older notice) is only a note,
  // in the role and in the SQL that picks waiting rows.
  await database.db
    .insert(schema.inboxItem)
    .values({ actorId: sourceOwner.id, kind: "request", requestId: row.id });
  expect(await seen(2)).toEqual({ asksYou: false, roles: ["record"] });
  await callOp(ctx(sourceOwner, 700), "sweep", {});
  // No agent took it: the owner was told and is asked now.
  const after = await seen(701);
  expect(after.asksYou).toBe(true);
  expect(after.roles.length).toBeGreaterThan(0);
  expect(new Set(after.roles)).toEqual(new Set(["blocker"]));
});

it("keeps a lost-run recovery past its deadline a record", async () => {
  const { owner, child, launch } = await fixture();
  const turn = await launch();
  await callOp(ctx(owner, 42), "sweep", {});
  const card = (
    await callOp(ctx(owner, 42), "request.list", { task: child })
  ).requests.find((r) => r.recoveryRunId === turn.id);
  if (!card) throw Error("missing recovery");
  const role = async (seconds: number) => {
    const at = ctx(owner, seconds);
    const inbox = await callOp(at, "inbox.list", { includeAllKinds: true });
    const listed = await callOp(at, "request.list", { id: card.id });
    expect(await countWaitingInbox(at)).toBe(waitingCount(inbox));
    return {
      asksYou: listed.requests[0]?.asksYou,
      roles: inbox
        .filter((item) => item.requestId === card.id)
        .map((item) => item.role),
    };
  };
  expect(await role(43)).toEqual({ asksYou: true, roles: ["blocker"] });
  // request.answer takes no reply to it any more: nothing waits on the owner.
  const late = 8 * 86400;
  expect(await role(late)).toEqual({ asksYou: false, roles: ["record"] });
  await expect(
    callOp(ctx(owner, late), "request.answer", {
      id: card.id,
      reply: card.question.recommended,
    }),
  ).rejects.toThrow(/closed or invalid/);
});

it("leaves a hand-over a recovery card gave to another agent with that agent, asking the person nothing", async () => {
  const { owner, profile, pulse, row, child, launch, person } = await fixture();
  const turn = await launch();
  const helper = await person("agent", owner.id);
  await callOp(ctx(owner, 40), "agent.profile", {
    ...profile,
    agent: helper.handle,
  });
  await callOp(ctx(helper, 41), "worker.pulse", {
    ...pulse,
    workerId: randomUUID(),
  });
  await callOp(ctx(owner, 42), "sweep", {});
  const card = (
    await callOp(ctx(owner, 42), "request.list", { task: child })
  ).requests.find((r) => r.recoveryRunId === turn.id);
  if (!card) throw Error("missing recovery");
  expect(card.question.options).toContain(`@${helper.handle}`);
  await callOp(ctx(owner, 43), "request.answer", {
    id: card.id,
    reply: `@${helper.handle}`,
  });
  const moved = await database.db.query.request.findFirst({
    where: eq(schema.request.id, row.id),
  });
  expect(moved).toMatchObject({
    targetId: helper.id,
    reviewerId: owner.id,
    decision: "once",
  });
  expect(moved?.handoff?.recoveredRunId).toBe(turn.id);
  // The person chose who does it: no takeover of theirs, nothing to answer.
  const at = ctx(owner, 44);
  const inbox = await callOp(at, "inbox.list", { includeAllKinds: true });
  expect(
    inbox
      .filter((item) => item.requestId === row.id)
      .every((item) => item.role === "record"),
  ).toBe(true);
  expect(await countWaitingInbox(at)).toBe(waitingCount(inbox));
  const listed = await callOp(at, "request.list", { id: row.id });
  expect(listed.requests[0]?.asksYou).toBe(false);
  await expect(
    callOp(at, "request.answer", { id: row.id, reply: "Erledigt" }),
  ).rejects.toThrow();
});

it("keeps an escalated credential hand-over waiting until its deadline, then a record", async () => {
  const { owner, row } = await fixture("credential", false);
  await callOp(ctx(owner, 45), "sweep", {});
  const escalated = await database.db.query.request.findFirst({
    where: eq(schema.request.id, row.id),
  });
  if (!escalated?.handoff?.ownerNotifiedAt) throw Error("not escalated");
  expect(escalated.handoff.slot).toBeUndefined();
  const person = (await recipientOf(row.id)).recipient;
  const seen = async (seconds: number) => {
    const at = ctx(person, seconds);
    const inbox = await callOp(at, "inbox.list", { includeAllKinds: true });
    // The SQL that picks waiting rows (the badge) agrees with the role.
    expect(await countWaitingInbox(at)).toBe(waitingCount(inbox));
    return {
      asksYou: (await callOp(at, "request.list", { id: row.id })).requests[0]
        ?.asksYou,
      roles: inbox
        .filter((item) => item.requestId === row.id)
        .map((item) => item.role),
    };
  };
  // Its card's one control is the private field: delivered before the deadline.
  expect(await seen(50)).toEqual({ asksYou: true, roles: ["blocker"] });
  // Past it, request.answer refuses that field: nothing on the card is taken.
  expect(await seen(3700)).toEqual({ asksYou: false, roles: ["record"] });
  await expect(
    callOp(ctx(person, 3700), "request.answer", {
      id: row.id,
      credential: "geheim-123456", // gitleaks:allow (fake test value)
    }),
  ).rejects.toThrow(/expired/);
});

async function recipientOf(id: string) {
  const request = await database.db.query.request.findFirst({
    where: eq(schema.request.id, id),
  });
  if (!request) throw Error("missing request");
  const recipientId = request.reviewerId ?? request.ownerId;
  const recipient = await database.db.query.actor.findFirst({
    where: eq(schema.actor.id, recipientId),
  });
  if (!recipient) throw Error("missing actor");
  return { recipient };
}
