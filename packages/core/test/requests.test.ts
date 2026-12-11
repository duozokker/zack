import { randomBytes } from "node:crypto";
import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  EventBus,
  invokeOpWithEvents,
  manifest,
  type OpContext,
  provisionActor,
  registerRequestSlot,
  schema,
} from "../src/index.ts";
import { groupedTools } from "../src/tools.ts";

/** request.list with available true answers with the pending payload. */
const needs = (page: { available?: { id: string }[] }) => page.available ?? [];

const start = new Date("2026-12-08T10:00:00Z");
const at = (hours: number) => new Date(+start + hours * 3_600_000);
const bus = new EventBus();
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let outsider: Actor;
let requester: Actor;
let receiver: Actor;

function ctx(actor: Actor, hour = 0): OpContext {
  return { db: database.db, bus, via: "api", actor, now: at(hour) };
}

const question = (hour: number) => ({
  activity: "Ich prüfe den Ablauf.",
  blocker: "Zwei Wege sind möglich.",
  question: "Welchen Weg soll ich nehmen?",
  options: ["Erster Weg", "Zweiter Weg"],
  recommended: "Erster Weg",
  reason: "Dafür gibt es eine Bestätigung.",
  fallback: "Ich speichere den Entwurf.",
  deadline: at(hour + 0.1).toISOString(),
});

beforeAll(async () => {
  database = await createTestDb();
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      {
        id: "request-owner",
        name: "Request Owner",
        email: "request-owner@example.test",
      },
      { id: "outsider", name: "Outsider", email: "outsider@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  outsider = await provisionActor(database.db, second);
  await callOp(ctx(owner), "language.set", { language: "de", workspace: true });
  await callOp(ctx(owner), "area.set", { area: "runner", enabled: true });
  await callOp(ctx(owner), "agent.create", { handle: "requester" });
  await callOp(ctx(owner), "agent.create", { handle: "receiver" });
  const [a] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "requester"));
  const [b] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "receiver"));
  requester = a;
  receiver = b;
  await callOp(ctx(owner), "token.create", {
    name: "test recipient",
    actor: receiver.handle,
  });
}, 30_000);

afterAll(async () => {
  vi.unstubAllEnvs();
  await database?.close();
});

it("reports which takeover field exceeded its limit and by how much", async () => {
  const tool = groupedTools(manifest).find(
    ({ name }) => name === "zack_request",
  );
  expect(tool).toBeDefined();
  const input = {
    instruction: "Prüfe die Vorschau.",
    where: "https://portal.example.test",
    deadline: at(1).toISOString(),
  };
  for (const field of ["instruction", "where"]) {
    const invalid = { ...input, [field]: "a".repeat(161) };
    const message = `${field}: Use at most 160 characters (received 161).`;
    await expect(
      callOp(ctx(requester), "request.takeover", invalid),
    ).rejects.toMatchObject({ code: "validation", message });
    await expect(
      tool?.resolve({ action: "takeover", ...invalid }),
    ).rejects.toMatchObject({
      code: "validation",
      message: `Invalid: ${message}`,
    });
  }
});

it("validates the question and keeps fallback and override across sessions", async () => {
  const opening = ctx(requester, 1);
  await expect(
    callOp(opening, "request.ask", { ...question(1), recommended: "Missing" }),
  ).rejects.toThrow("one exact value");
  await expect(
    callOp(opening, "request.ask", { ...question(1), fallback: "  " }),
  ).rejects.toMatchObject({ code: "validation" });
  await expect(
    callOp(opening, "request.ask", {
      ...question(1),
      question: ["Bearer", randomBytes(16).toString("hex")].join(" "),
    }),
  ).rejects.toThrow("Possible credential");
  const row = await callOp(opening, "request.ask", question(1));
  expect(
    await callOp(ctx(owner, 1), "inbox.list", { includeAllKinds: true }),
  ).toContainEqual(expect.objectContaining({ requestId: row.id }));
  await expect(
    callOp(ctx(outsider, 1), "request.answer", {
      id: row.id,
      reply: "Erster Weg",
    }),
  ).rejects.toMatchObject({ code: "forbidden" });
  expect(
    await callOp(ctx(requester, 1.2), "request.wait", {
      id: row.id,
      seconds: 0,
    }),
  ).toMatchObject({ state: "fallback", fallbackAt: expect.any(String) });
  expect(
    (
      await database.db
        .select()
        .from(schema.request)
        .where(eq(schema.request.id, row.id))
    )[0].fallbackAt,
  ).not.toBeNull();
  await callOp(ctx(requester, 1.2), "request.ack", {
    id: row.id,
    outcome: "fallback",
  });
  expect(
    (await callOp(ctx(requester, 1.2), "prime", {})).requests,
  ).toBeUndefined();
  await callOp(ctx(owner, 1.3), "request.answer", {
    id: row.id,
    reply: "Bitte den zweiten Weg.",
  });
  expect(
    (await callOp(ctx(requester, 1.3), "prime", {})).requests,
  ).toContainEqual(
    expect.objectContaining({
      id: row.id,
      answer: "Bitte den zweiten Weg.",
      state: "answered",
      fallbackAt: expect.any(String),
    }),
  );
  expect(
    (
      await callOp(ctx(owner, 1.3), "inbox.list", { includeAllKinds: true })
    ).some((item) => item.requestId === row.id),
  ).toBe(false);
});

it("wakes a wait after commit and applies an atomic per-agent rate limit", async () => {
  const rows = await Promise.all(
    Array.from({ length: 6 }, () =>
      callOp(ctx(requester, 3), "request.ask", question(3)),
    ),
  );
  await expect(
    callOp(ctx(requester, 3), "request.ask", question(3)),
  ).rejects.toThrow(`The next one is possible at ${at(4).toISOString()}`);
  const id = rows[0].id;
  const waiting = callOp(ctx(requester, 3), "request.wait", { id, seconds: 3 });
  await callOp(ctx(owner, 3), "request.answer", { id, reply: "Erster Weg" });
  expect(await waiting).toMatchObject({
    state: "answered",
    answer: "Erster Weg",
  });
  const page = await callOp(ctx(owner, 3), "request.list", { limit: 1 });
  expect(page.before).toBe(page.requests[0].id);
  expect(
    (
      await callOp(ctx(owner, 3), "request.list", {
        before: page.before ?? undefined,
      })
    ).requests,
  ).not.toContainEqual(expect.objectContaining({ id: page.before }));
});

const handoff = (hour: number, form: "text" | "credential" = "credential") => ({
  capability: "browser",
  need: "Hinterlege einen Zugang.",
  why: "Der Test braucht ihn.",
  done: "Ein Zugang liegt vor.",
  form,
  deadline: at(hour + 0.5).toISOString(),
});

it("gates handoffs until owner approval and stops standing dispatch on revocation", async () => {
  const hour = 5;
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "approval" });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser am Laptop",
    tags: ["browser"],
  });
  const missing = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    capability: "missing",
  });
  expect(missing.targetId).toBeNull();
  const blocked = await callOp(
    ctx(requester, hour),
    "request.handoff",
    handoff(hour),
  );
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).handoffs,
  ).toBeUndefined();
  expect(
    (await callOp(ctx(receiver, hour), "request.list", { id: blocked.id }))
      .requests,
  ).toEqual([]);
  await expect(
    callOp(ctx(receiver, hour), "request.deliver", {
      id: blocked.id,
      result: "Da",
      evidence: "Beleg",
    }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(owner, hour), "request.decide", {
    id: blocked.id,
    decision: "deny",
  });
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      id: blocked.id,
      seconds: 0,
    }),
  ).toMatchObject({ decision: "denied", state: "answered" });
  const reviewed = await callOp(
    ctx(requester, hour),
    "request.handoff",
    handoff(hour, "text"),
  );
  await callOp(ctx(owner, hour), "request.decide", {
    id: reviewed.id,
    decision: "once",
  });
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "safe" });
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser am Laptop",
    tags: ["browser"],
    allowed: ["browser"],
  });
  const standing = await callOp(
    ctx(requester, hour),
    "request.handoff",
    handoff(hour, "text"),
  );
  expect(standing.decision).toBe("standing");
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).handoffs?.map(
      ({ id }) => id,
    ),
  ).toEqual(expect.arrayContaining([reviewed.id, standing.id]));
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser am Laptop",
    tags: ["browser"],
    allowed: [],
  });
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).handoffs?.map(
      ({ id }) => id,
    ),
  ).toEqual([reviewed.id]);
});

it("encrypts, expires and redeems an approved credential only once despite concurrent requests", async () => {
  const hour = 7;
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const row = await callOp(
    ctx(requester, hour),
    "request.handoff",
    handoff(hour),
  );

  const credential = randomBytes(24).toString("base64url");
  const result = await callOp(ctx(receiver, hour), "request.deliver", {
    id: row.id,
    result: "Bereit",
    evidence: "Im Test bestätigt",
    credential,
  });
  const ref = result.credentialRef ?? "";
  expect(
    JSON.stringify(await database.db.select().from(schema.event)),
  ).not.toContain(credential);
  expect(
    JSON.stringify(await database.db.select().from(schema.requestSecret)),
  ).not.toContain(credential);
  await expect(
    callOp(ctx(owner, hour), "secret.get", { ref }),
  ).rejects.toMatchObject({ code: "not_found" });
  expect(
    await callOp({ ...ctx(requester, hour), via: "mcp" }, "secret.get", {
      ref,
    }),
  ).not.toHaveProperty("value");
  const redeemed = await Promise.allSettled(
    Array.from({ length: 2 }, () =>
      callOp(ctx(requester, hour), "secret.get", { ref }),
    ),
  );
  expect(redeemed.filter((item) => item.status === "fulfilled")).toEqual([
    { status: "fulfilled", value: { ref, value: credential } },
  ]);
  const pending = await callOp(
    ctx(requester, hour),
    "request.ask",
    question(hour),
  );
  const answer = await callOp(ctx(owner, hour), "request.answer", {
    id: pending.id,
    credential,
  });
  await expect(
    callOp(ctx(requester, hour + 1), "secret.get", {
      ref: answer.credentialRef ?? "",
    }),
  ).rejects.toThrow("expired");
  await callOp(ctx(owner, hour + 1), "sweep", {});
  expect(
    (await database.db.select().from(schema.requestSecret)).every(
      (secret) => !secret.sealed,
    ),
  ).toBe(true);
});

it("binds an irreversible approval to the fingerprint and policy at consumption", async () => {
  const hour = 9;
  const action = {
    kind: "move-money",
    target: "Payroll portal",
    values: [
      { name: "recipient", value: "Receiver A" },
      { name: "amount-in-cents", value: "1000" },
    ],
  } as const;
  const input = {
    payload: { ...action, values: [...action.values] },
    deadline: at(hour + 0.5).toISOString(),
  };
  await expect(
    callOp(ctx(requester, hour), "request.approval", input),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(owner, hour), "agent.action-policy", {
    agent: requester.handle,
    actionKind: "move-money",
    mode: "approval",
  });
  const reviewed = await callOp(
    ctx(requester, hour),
    "request.approval",
    input,
  );
  expect(reviewed.approval).toMatchObject({
    payload: { ...action, values: [...action.values].reverse() },
    fingerprint: expect.stringMatching(/^[a-f0-9]{64}$/),
  });
  const id = reviewed.id;
  await callOp(ctx(owner, hour), "request.answer", { id, verdict: "yes" });
  for (const payload of [
    { ...input.payload, target: "Other portal" },
    {
      ...input.payload,
      values: [action.values[0], { ...action.values[1], value: "1001" }],
    },
    {
      ...input.payload,
      values: [{ ...action.values[0], value: "Receiver B" }, action.values[1]],
    },
  ]) {
    await expect(
      callOp(ctx(requester, hour), "request.consume", { id, payload }),
    ).rejects.toMatchObject({ code: "forbidden" });
  }
  const consume = { id, payload: input.payload };
  expect(
    await callOp(ctx(requester, hour), "request.consume", consume),
  ).toHaveProperty("consumedAt");
  await expect(
    callOp(ctx(requester, hour), "request.consume", consume),
  ).rejects.toMatchObject({ code: "conflict" });
});

it("puts clarification in the task and keeps earlier Stand versions while handing over", async () => {
  const hour = 11;
  const { num: id } = await callOp(ctx(owner, hour), "task.create", {
    title: "Bericht bauen",
    assignee: requester.handle,
  });
  const questions = [
    {
      question: "Welches Format?",
      options: ["PDF", "Text"],
      recommended: "PDF",
    },
  ];
  const clarify = {
    task: id,
    questions,
    deadline: at(hour + 0.5).toISOString(),
  };
  const row = await callOp(ctx(requester, hour), "request.clarify", clarify);
  await callOp(ctx(owner, hour), "request.answer", {
    id: row.id,
    selections: ["PDF"],
  });
  await expect(
    callOp(ctx(requester, hour), "request.clarify", clarify),
  ).rejects.toThrow("already has an answer");
  await expect(
    callOp(ctx(requester, hour), "task.assign", {
      id,
      assignee: receiver.handle,
    }),
  ).rejects.toThrow("task.stand");
  const stand = {
    id,
    goal: "B".repeat(300),
    done: "F".repeat(300),
    next: "Vorlage füllen",
    where: "Aufgabenverlauf",
    open: "Nichts",
  };
  await callOp(ctx(requester, hour), "task.stand", stand);
  await callOp(ctx(requester, hour), "task.stand", {
    ...stand,
    next: "PDF prüfen",
  });
  await callOp(ctx(requester, hour), "task.assign", {
    id,
    assignee: receiver.handle,
  });
  expect(await callOp(ctx(receiver, hour), "task.get", { id })).toMatchObject({
    stand: { next: "PDF prüfen", current: false },
    clarifications: [
      {
        question: "Welches Format?",
        answer: "PDF",
        askedBy: requester.id,
        answeredBy: owner.id,
        requestId: row.id,
      },
    ],
  });
  expect(
    (await callOp(ctx(owner, hour), "history.list", { task: id })).filter(
      (event) => event.op === "task.stand",
    ),
  ).toHaveLength(2);
});

it("sends a single deep-link push and a single reminder for a risky fallback", async () => {
  const hour = 13;
  const messages: { payload: string; topic: string }[] = [];
  const jobs: Promise<void>[] = [];
  const push = {
    origin: "https://zack.example.test",
    publicKey: "test",
    async send(_subscription: unknown, payload: string, topic: string) {
      messages.push({ payload, topic });
      return 201;
    },
  };
  await callOp({ ...ctx(owner, hour), push }, "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/local-request-proof",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "Local push fixture",
  });
  const background = (job: Promise<void>) => {
    jobs.push(job);
  };
  const row = await callOp(
    { ...ctx(requester, hour), push, background },
    "request.ask",
    { ...question(hour), riskyFallback: true },
  );
  const reminder = {
    ...ctx(owner, hour + 0.05),
    push,
    background,
    via: "system",
  } as const;
  await callOp(reminder, "sweep", {});
  await callOp(reminder, "sweep", {});
  await Promise.all(jobs);
  expect(messages).toHaveLength(2);
  expect(messages[0].topic).toBe(messages[1].topic);
  const links = messages.map(
    ({ payload }) => JSON.parse(payload).notification.navigate,
  );
  expect(links).toEqual(
    Array(2).fill(`https://zack.example.test/inbox?r=${row.id}`),
  );
});

it("pushes a harness prompt only when it can be answered here", async () => {
  const hour = 14;
  const messages: string[] = [];
  const push = {
    origin: "https://zack.example.test",
    publicKey: "test",
    async send(_subscription: unknown, payload: string) {
      messages.push(payload);
      return 201;
    },
  };
  await callOp({ ...ctx(owner, hour), push }, "push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/terminal-prompt",
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: "Prompt push fixture",
  });
  const jobs: Promise<void>[] = [];
  const background = (job: Promise<void>) => {
    jobs.push(job);
  };
  const prompt = (key: string, choices?: string[]) =>
    callOp({ ...ctx(requester, hour), push, background }, "request.prompt", {
      harness: "claude",
      machine: "werkstatt",
      cwd: "/repo",
      session: `s-${key}`,
      key: key.repeat(64),
      label: "Darf ich die Tests starten?",
      ...(choices ? { choices } : {}),
    });
  // Terminal-only: noted in the Inbox, nothing to answer here, no push.
  await prompt("c");
  await Promise.all(jobs);
  expect(messages).toHaveLength(0);
  // With choices it waits for the person: pushed (to every device).
  await prompt("d", ["Ja", "Nein"]);
  await Promise.all(jobs);
  expect(messages.length).toBeGreaterThan(0);
});

it("enforces owner action policy on the actual run dispatch inputs", async () => {
  const hour = 15;
  const project = "policy-run";
  await callOp(ctx(owner, hour), "project.create", {
    slug: project,
    name: "Run policy",
    tier: "firma",
  });
  const task = await callOp(ctx(owner, hour), "task.create", {
    title: "Verify runner policy",
    project,
    assignee: requester.handle,
  });
  const dispatch = {
    task: task.num,
    project,
    executor: "claude",
    runner: "fixture",
    repo: "/fixture/approved",
    baseCommit: "a".repeat(40),
    minutes: 5,
  } as const;
  const policy = { agent: requester.handle, actionKind: "run-task" } as const;
  await callOp(ctx(owner, hour), "agent.action-policy", {
    ...policy,
    mode: "never",
  });
  await expect(
    callOp(ctx(requester, hour), "run.start", dispatch),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(owner, hour), "agent.action-policy", {
    ...policy,
    mode: "approval",
  });
  await expect(
    callOp(ctx(requester, hour), "run.start", dispatch),
  ).rejects.toMatchObject({ code: "conflict" });
  const comments = Array.from(
    { length: 10 },
    (_, index) => `Kommentar ${index + 1} ${"😀".repeat(1450)}`,
  );
  for (const [index, text] of comments.entries())
    await callOp(ctx(owner, hour + (index + 1) / 3600), "comment.add", {
      id: task.num,
      text,
    });
  const payload = await callOp(ctx(requester, hour), "run.preview", dispatch);
  expect(
    payload.values
      .filter(({ name }) => name.startsWith("instruction-comment-"))
      .map(({ value }) => value),
  ).toEqual(comments);
  const approval = await callOp(ctx(requester, hour), "request.approval", {
    payload,
    task: task.num,
    deadline: at(hour + 0.1).toISOString(),
  });
  expect(approval.approval?.payload?.values).toEqual(
    expect.arrayContaining(payload.values),
  );
  await callOp(ctx(owner, hour), "request.answer", {
    id: approval.id,
    verdict: "yes",
  });
  for (const change of [
    { minutes: 6 },
    { repo: "/fixture/remapped" },
    { baseCommit: "b".repeat(40) },
  ]) {
    await expect(
      callOp(ctx(requester, hour), "run.start", { ...dispatch, ...change }),
    ).rejects.toMatchObject({ code: "conflict" });
  }
  const newComment = await callOp(ctx(owner, hour + 11 / 3600), "comment.add", {
    id: task.num,
    text: "Neue Anweisung",
  });
  await expect(
    callOp(ctx(requester, hour), "run.start", dispatch),
  ).rejects.toMatchObject({ code: "conflict" });
  await callOp(ctx(owner, hour), "comment.delete", { id: newComment.id });
  await expect(
    callOp(ctx(requester, hour), "run.start", dispatch),
  ).resolves.toMatchObject({
    state: "running",
    instructions: { comments },
    checkout: { repo: dispatch.repo, baseCommit: dispatch.baseCommit },
  });
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      id: approval.id,
      seconds: 0,
    }),
  ).toMatchObject({ consumedAt: expect.any(String) });
});

it("allows only the agent owner to reverse profile or action policy changes", async () => {
  const hour = 17;
  const agent = "other-owners-agent";
  await callOp(ctx(outsider, hour), "agent.create", { handle: agent });
  const policy = await invokeOpWithEvents(
    ctx(outsider, hour),
    "agent.action-policy",
    {
      agent,
      actionKind: "delete",
      mode: "never",
    },
  );
  const profile = await invokeOpWithEvents(
    ctx(outsider, hour),
    "agent.profile",
    {
      agent,
      description: "Test",
      tags: ["browser"],
      allowed: ["browser"],
    },
  );
  for (const id of [profile.events?.[0], policy.events?.[0]]) {
    expect(id).toBeTruthy();
    await expect(
      callOp(ctx(owner, hour), "history.revert", { id: id ?? "" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(ctx(outsider, hour), "history.revert", { id: id ?? "" }),
    ).resolves.toMatchObject({ revertsId: id });
  }
});

it("closes actionable requests when their task is trashed and retains their history", async () => {
  const hour = 19;
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser",
    tags: ["browser"],
  });
  const task = await callOp(ctx(owner, hour), "task.create", {
    title: "Discard this task",
    assignee: requester.handle,
  });
  const hand = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    task: task.num,
  });

  const payload = {
    kind: "delete",
    target: "Temporary draft",
    values: [{ name: "draft-id", value: "temporary-01" }],
  } as const;
  const input = {
    payload: { ...payload, values: [...payload.values] },
    task: task.num,
    deadline: at(hour + 0.1).toISOString(),
  };
  const reviewed = await callOp(
    ctx(requester, hour),
    "request.approval",
    input,
  );
  await callOp(ctx(owner, hour), "request.answer", {
    id: reviewed.id,
    verdict: "yes",
  });
  const trashed = await invokeOpWithEvents(ctx(owner, hour), "task.status", {
    id: task.num,
    status: "trash",
  });
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).handoffs ?? [],
  ).not.toContainEqual(expect.objectContaining({ id: hand.id }));
  await expect(
    callOp(ctx(requester, hour), "request.consume", {
      id: reviewed.id,
      payload: input.payload,
    }),
  ).rejects.toMatchObject({ code: "conflict" });
  expect(
    (await callOp(ctx(owner, hour), "request.list", { task: task.num }))
      .requests,
  ).toContainEqual(
    expect.objectContaining({
      id: reviewed.id,
      verdict: "yes",
      closedAt: expect.any(String),
    }),
  );
  await callOp(ctx(owner, hour), "history.revert", {
    id: trashed.events?.[0] ?? "",
  });
  const restored = await callOp(ctx(owner, hour), "task.get", { id: task.num });
  expect(restored.status).not.toBe("trash");
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).handoffs ?? [],
  ).not.toContainEqual(expect.objectContaining({ id: hand.id }));
  await expect(
    callOp(ctx(requester, hour), "request.consume", {
      id: reviewed.id,
      payload: input.payload,
    }),
  ).rejects.toMatchObject({ code: "conflict" });
});

it("routes only recently connected agents and returns unreachable handoffs to the owner", async () => {
  const hour = 21;
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser",
    tags: ["browser"],
  });
  const input = {
    ...handoff(hour, "text"),
    deadline: at(hour + 2).toISOString(),
  };
  const offline = await callOp(ctx(requester, hour), "request.handoff", input);
  expect(offline.targetId).toBeNull();
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const connected = {
    ...receiver,
    capabilityProfile: {
      description: "Browser",
      tags: ["browser"],
      allowed: [],
    },
  };
  expect(
    (await callOp(ctx(connected, hour), "prime", {})).availableNeeds,
  ).toEqual([
    expect.objectContaining({
      id: offline.id,
      from: "requester",
      capability: "browser",
    }),
  ]);
  const live = await callOp(ctx(requester, hour), "request.handoff", input);
  expect(live.targetId).toBe(receiver.id);

  await callOp(ctx(owner, hour + 0.1), "actor.update", {
    handle: receiver.handle,
    disabled: true,
  });
  const rerouted = (
    await callOp(ctx(owner, hour + 0.1), "request.list", { id: live.id })
  ).requests[0];
  expect(rerouted).toMatchObject({
    targetId: null,
    decision: null,
    state: "pending",
  });
  expect(
    await callOp(ctx(owner, hour + 0.1), "inbox.list", {
      includeAllKinds: true,
    }),
  ).toContainEqual(expect.objectContaining({ requestId: live.id }));
  await callOp(ctx(owner, hour + 0.1), "request.answer", {
    id: live.id,
    reply: "Ich habe die Probe abgelegt.",
  });
  expect(
    await callOp(ctx(requester, hour + 0.1), "request.wait", {
      id: live.id,
      seconds: 0,
    }),
  ).toMatchObject({ answer: "Ich habe die Probe abgelegt." });
  await callOp(ctx(owner, hour + 1), "actor.update", {
    handle: receiver.handle,
    disabled: false,
  });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour + 1).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const delayed = await callOp(
    ctx(requester, hour + 1),
    "request.handoff",
    input,
  );

  await callOp(ctx(owner, hour + 1.6), "sweep", {});
  expect(
    (await callOp(ctx(owner, hour + 1.6), "request.list", { id: delayed.id }))
      .requests[0],
  ).toMatchObject({ targetId: null, decision: null, state: "pending" });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour + 1.6).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const recovered = await callOp(ctx(connected, hour + 1.6), "prime", {});
  expect(recovered.availableNeeds?.map(({ id }) => id)).toContain(delayed.id);
  expect(
    await callOp(ctx(connected, hour + 1.6), "request.claim", {
      id: delayed.id,
    }),
  ).toMatchObject({ targetId: receiver.id, decision: "preset" });
  expect(
    await callOp(ctx(owner, hour + 1.6), "inbox.list", {
      includeAllKinds: true,
    }),
  ).not.toContainEqual(expect.objectContaining({ requestId: delayed.id }));
});

it("takes a late capability need, resumes after hands needed, and revokes an unread credential", async () => {
  const hour = 24;
  const row = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour),
    capability: "later",
  });
  expect(row.targetId).toBeNull();
  expect(
    await callOp(ctx(owner, hour), "inbox.list", { includeAllKinds: true }),
  ).not.toContainEqual(expect.objectContaining({ requestId: row.id }));
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).availableNeeds,
  ).toBeUndefined();
  const profile = await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser",
    tags: ["later"],
  });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const receiving = ctx({ ...receiver, capabilityProfile: profile }, hour);
  const available = (await callOp(receiving, "prime", {})).availableNeeds;
  expect(available).toEqual([
    expect.objectContaining({ id: row.id, from: requester.handle }),
  ]);
  expect(
    needs(await callOp(receiving, "request.list", { available: true })).map(
      ({ id }) => id,
    ),
  ).toEqual([row.id]);
  expect(
    needs(
      await callOp(ctx(outsider, hour), "request.list", { available: true }),
    ),
  ).toEqual([]);
  const claimed = await callOp(receiving, "request.claim", { id: row.id });
  expect(claimed).toMatchObject({
    decision: "preset",
    autonomy: "safe",
    targetId: receiver.id,
  });
  expect((await callOp(receiving, "prime", {})).handoffs).toContainEqual(
    expect.objectContaining({
      id: row.id,
      from: requester.handle,
      autonomy: "safe",
    }),
  );
  const hands = await callOp(receiving, "request.takeover", {
    instruction: "Melde dich bitte an.",
    where: "Lokaler Testbrowser",
    deadline: new Date(row.deadline).toISOString(),
  });
  expect(
    await callOp(ctx(owner, hour), "inbox.list", { includeAllKinds: true }),
  ).toContainEqual(expect.objectContaining({ requestId: hands.id }));
  await callOp(ctx(owner, hour), "request.answer", {
    id: hands.id,
    reply: "Erledigt",
  });
  expect(
    await callOp(receiving, "request.wait", { id: hands.id, seconds: 0 }),
  ).toMatchObject({ answer: "Erledigt" });
  const delivered = await callOp(receiving, "request.deliver", {
    id: row.id,
    result: "Bereit",
    evidence: "Test",
    credential: "fictional-test-value",
  });
  const result = await callOp(ctx(requester, hour), "request.wait", {
    id: row.id,
    seconds: 0,
  });
  expect(result).toMatchObject({
    state: "answered",
    credentialRef: delivered.credentialRef,
  });
  await expect(
    callOp(ctx(outsider, hour), "request.stop", { id: row.id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(owner, hour), "request.stop", { id: row.id });
  await expect(
    callOp(ctx(requester, hour), "secret.get", {
      ref: delivered.credentialRef ?? "",
    }),
  ).rejects.toThrow("expired");
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      id: row.id,
      seconds: 0,
    }),
  ).toMatchObject({
    stoppedAt: expect.any(String),
    credentialRef: null,
  });
});

it("requires a one-time receiving-owner decision across owners after an offline target connects", async () => {
  const hour = 26;
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "self" });
  await callOp(ctx(outsider, hour), "agent.autonomy", { preset: "self" });
  await callOp(ctx(outsider, hour), "agent.create", {
    handle: "foreign-browser",
  });
  const [foreign] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "foreign-browser"));
  await callOp(ctx(outsider, hour), "token.create", {
    name: "foreign",
    actor: foreign.handle,
  });
  const profile = await callOp(ctx(outsider, hour), "agent.profile", {
    agent: foreign.handle,
    description: "Foreign browser",
    tags: ["browser"],
  });
  const receiverCtx = ctx({ ...foreign, capabilityProfile: profile }, hour);
  const filed = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    target: foreign.handle,
  });
  expect(filed.targetId).toBeNull();
  expect(
    (await callOp(receiverCtx, "prime", {})).availableNeeds,
  ).toBeUndefined();
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, foreign.id));
  expect(
    (await callOp(receiverCtx, "prime", {})).availableNeeds,
  ).toContainEqual(
    expect.objectContaining({ id: filed.id, capability: "browser" }),
  );
  expect(
    needs(
      await callOp(ctx(receiver, hour), "request.list", {
        available: true,
        id: filed.id,
      }),
    ),
  ).toEqual([]);
  const available = await callOp(receiverCtx, "request.list", {
    available: true,
    id: filed.id,
  });
  expect(needs(available)).toHaveLength(1);
  expect(JSON.stringify(available)).not.toContain(filed.question.question);
  const claimed = await callOp(receiverCtx, "request.claim", { id: filed.id });
  // Until released, the claim answers with the pending payload only.
  expect(JSON.stringify(claimed)).not.toContain(filed.question.question);
  expect(Object.keys(claimed).sort()).toEqual(
    ["capability", "deadline", "form", "from", "id", "need"].sort(),
  );
  const [row] = (
    await callOp(ctx(outsider, hour), "request.list", { id: filed.id })
  ).requests;
  expect(row).toMatchObject({
    targetId: foreign.id,
    decision: null,
    reviewerId: outsider.id,
  });
  expect(
    await callOp(ctx(outsider, hour), "inbox.list", { includeAllKinds: true }),
  ).toContainEqual(expect.objectContaining({ requestId: row.id }));
  const input = { id: row.id, result: "Fertig", evidence: "Geprüft" };
  await expect(
    callOp(ctx(foreign, hour), "request.claim", { id: row.id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(
    callOp(ctx(foreign, hour), "request.deliver", input),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(
    callOp(ctx(owner, hour), "request.decide", {
      id: row.id,
      decision: "once",
    }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(
    callOp(ctx(outsider, hour), "request.decide", {
      id: row.id,
      decision: "always",
    }),
  ).rejects.toMatchObject({ code: "validation" });
  await callOp(ctx(outsider, hour), "request.decide", {
    id: row.id,
    decision: "once",
  });
  await expect(
    callOp(ctx(foreign, hour), "request.deliver", input),
  ).resolves.toMatchObject({ answer: "Fertig" });
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "safe" });
});

it("holds an already released handoff on a stricter preset and sends credentials to a scoped write-only slot", async () => {
  const hour = 28;
  const write = vi.fn(async () => {});
  const revoke = vi.fn(async () => {});
  registerRequestSlot("fake-field", { write, revoke });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const row = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour),
    capability: undefined,
    target: receiver.handle,
    slot: "fake-field",
  });
  expect(row.decision).toBe("preset");
  await expect(
    callOp(ctx(requester, hour), "agent.autonomy", { preset: "self" }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "approval" });
  expect(
    (await callOp(ctx(receiver, hour), "prime", {})).actionPolicy,
  ).toMatchObject({
    "run-task": "approval",
    "move-money": "approval",
    delete: "approval",
  });
  const credential = randomBytes(24).toString("base64url");
  const input = {
    id: row.id,
    result: "Hinterlegt",
    evidence: "Test",
    credential,
  };
  await expect(
    callOp(ctx(receiver, hour), "request.deliver", input),
  ).rejects.toMatchObject({ code: "forbidden" });
  expect(write).not.toHaveBeenCalled();
  await callOp(ctx(owner, hour), "request.decide", {
    id: row.id,
    decision: "once",
  });
  await expect(
    callOp({ ...ctx(receiver, hour), via: "mcp" }, "request.deliver", input),
  ).rejects.toMatchObject({ code: "forbidden" });
  const delivered = await callOp(ctx(receiver, hour), "request.deliver", input);
  expect(delivered).toMatchObject({
    credentialRef: null,
    answer: "Hinterlegt",
  });
  expect(write).toHaveBeenCalledOnce();
  const scope = expect.objectContaining({
    requestId: row.id,
    ownerId: owner.id,
  });
  expect(write).toHaveBeenCalledWith(scope, credential);
  const log = await callOp(ctx(owner, hour), "request.list", {
    handoffs: true,
  });
  expect(log.requests).toContainEqual(
    expect.objectContaining({
      id: row.id,
      handoff: expect.objectContaining({ slot: "fake-field" }),
    }),
  );
  expect(JSON.stringify(log)).not.toContain(credential);
  expect(
    JSON.stringify(await database.db.select().from(schema.event)),
  ).not.toContain(credential);
  await callOp(ctx(owner, hour), "request.stop", { id: row.id });
  await callOp(ctx(owner, hour), "request.stop", { id: row.id });
  expect(revoke).toHaveBeenCalledOnce();
  expect(revoke).toHaveBeenCalledWith(scope);
  const waiting = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    capability: undefined,
    target: receiver.handle,
  });
  await callOp(ctx(owner, hour), "request.stop", { id: waiting.id });
  await expect(
    callOp(ctx(receiver, hour), "request.deliver", {
      id: waiting.id,
      result: "Ja",
      evidence: "Test",
    }),
  ).rejects.toThrow("stopped");
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "safe" });
});

it("previews and permanently removes linked requests when a human deletes a task", async () => {
  const hour = 30;
  const task = await callOp(ctx(owner, hour), "task.create", {
    title: "Discard this task and its deliveries",
    assignee: requester.handle,
  });
  const row = await callOp(ctx(requester, hour), "request.ask", {
    ...question(hour),
    task: task.num,
  });
  const answer = await callOp(ctx(owner, hour), "request.answer", {
    id: row.id,
    credential: "fictional-retired-value",
  });
  await callOp(ctx(owner, hour), "task.status", {
    id: task.num,
    status: "trash",
  });
  const preview = await callOp(ctx(owner, hour), "task.delete", {
    id: task.num,
    dryRun: true,
  });
  expect(preview.deleted).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ kind: "request", count: 1 }),
      expect.objectContaining({ kind: "request_secret", count: 1 }),
    ]),
  );
  const result = await callOp(ctx(owner, hour), "task.delete", {
    id: task.num,
  });
  await expect(
    callOp(ctx(requester, hour), "secret.get", {
      ref: answer.credentialRef ?? "",
    }),
  ).rejects.toMatchObject({ code: "not_found" });
  await callOp(ctx(owner, hour), "history.revert", {
    id: result.eventId ?? "",
  });
  expect(
    (await callOp(ctx(owner, hour), "request.list", { task: task.num }))
      .requests,
  ).toEqual([]);
});

it("keeps cross-owner standing consent on the receiving profile, scoped to owner and text capability", async () => {
  const hour = 42;
  const [partner] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "review-partner",
      name: "Partner",
      ownerId: outsider.id,
    })
    .returning();
  const [third] = await database.db
    .insert(schema.actor)
    .values({ kind: "human", handle: "third-owner", name: "Third" })
    .returning();
  const [otherRequester] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "third-agent",
      name: "Third agent",
      ownerId: third.id,
    })
    .returning();
  await callOp(ctx(outsider, hour), "agent.autonomy", { preset: "safe" });
  const profile = {
    agent: partner.handle,
    description: "Review",
    tags: ["receipt", "second-tag"],
  };
  await callOp(ctx(outsider, hour), "agent.profile", profile);
  await callOp(ctx(outsider, hour), "token.create", {
    actor: partner.handle,
    name: "Review",
  });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, partner.id));
  const item = await callOp(ctx(owner, hour), "task.create", {
    title: "Review receipt",
  });
  const input = {
    ...handoff(hour, "text"),
    task: item.num,
    capability: "receipt",
  };
  const privateNeed = await callOp(
    ctx(requester, hour),
    "request.handoff",
    input,
  );
  expect(privateNeed.targetId).toBeNull();
  await expect(
    callOp(ctx(partner, hour), "request.claim", { id: privateNeed.id }),
  ).rejects.toThrow();
  const share = {
    ...input,
    shared: true,
    deadline: at(hour + 30).toISOString(),
  };
  const pending = await callOp(ctx(requester, hour), "request.handoff", share);
  expect(pending).toMatchObject({ reviewerId: outsider.id, decision: null });
  const payload = { result: "Review complete", evidence: "Receipt verified" };
  await expect(
    callOp(ctx(partner, hour), "request.deliver", {
      id: pending.id,
      ...payload,
    }),
  ).rejects.toThrow();
  for (const principal of [owner, requester, partner]) {
    await expect(
      callOp(ctx(principal, hour), "agent.profile", {
        ...profile,
        shared: [{ ownerId: owner.id, tag: "receipt" }],
      }),
    ).rejects.toThrow();
    await expect(
      callOp(ctx(principal, hour), "request.decide", {
        id: pending.id,
        decision: "always",
      }),
    ).rejects.toThrow();
  }
  await callOp(ctx(outsider, hour), "request.decide", {
    id: pending.id,
    decision: "always",
  });
  await callOp(ctx(partner, hour), "request.deliver", {
    id: pending.id,
    ...payload,
  });
  // The receipt names the request; result and evidence stay in it.
  const receipts = (
    await callOp(ctx(outsider, hour), "comment.list", { id: item.num })
  ).map((c) => c.body);
  expect(receipts.join(" ")).toContain(pending.id);
  expect(receipts.join(" ")).not.toContain(payload.evidence);
  expect(receipts.join(" ")).not.toContain(payload.result);
  const automatic = await callOp(
    ctx(requester, hour),
    "request.handoff",
    share,
  );
  expect(automatic.status).toBe("working");
  // Exercise an already-routed release after midnight but before its request deadline.
  const tomorrow = ctx(partner, hour + 24);
  await expect(
    callOp(tomorrow, "request.claim", { id: automatic.id }),
  ).rejects.toThrow("approval");
  await expect(
    callOp(tomorrow, "request.deliver", { id: automatic.id, ...payload }),
  ).rejects.toThrow("approval");
  expect(
    (await callOp(tomorrow, "request.list", { id: automatic.id })).requests,
  ).toEqual([]);
  expect(
    (await callOp(tomorrow, "prime", {})).handoffs ?? [],
  ).not.toContainEqual(expect.objectContaining({ id: automatic.id }));
  expect(
    (await callOp(ctx(otherRequester, hour), "request.handoff", share))
      .decision,
  ).toBeNull();
  expect(
    (
      await callOp(ctx(requester, hour), "request.handoff", {
        ...share,
        capability: "second-tag",
      })
    ).decision,
  ).toBeNull();
  const credential = await callOp(ctx(requester, hour), "request.handoff", {
    ...share,
    form: "credential",
  });
  expect(credential.decision).toBeNull();
  await expect(
    callOp(ctx(outsider, hour), "request.decide", {
      id: credential.id,
      decision: "always",
    }),
  ).rejects.toThrow();
  await expect(
    callOp(ctx(partner, hour), "request.deliver", {
      id: credential.id,
      ...payload,
      credential: "private-receipt",
    }),
  ).rejects.toThrow();
  await callOp(ctx(outsider, hour), "agent.profile", {
    ...profile,
    shared: [],
  });
  await expect(
    callOp(ctx(partner, hour), "request.deliver", {
      id: automatic.id,
      ...payload,
    }),
  ).rejects.toThrow();
});

it("escalates an unmatched need once, returns a claimed handoff with its reason and keeps the outcome on the task", async () => {
  const hour = 44;
  const item = await callOp(ctx(owner, hour), "task.create", {
    title: "Portable handover",
    assignee: requester.handle,
  });
  const open = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    capability: "missing",
    task: item.num,
  });
  for (const offset of [0.2, 0.3])
    await callOp(ctx(owner, hour + offset), "sweep", {});
  expect(
    (
      await callOp(ctx(owner, hour + 0.3), "inbox.list", {
        includeAllKinds: true,
      })
    ).filter((c) => c.requestId === open.id),
  ).toHaveLength(1);
  await callOp(ctx(owner, hour + 0.3), "request.answer", {
    id: open.id,
    reply: "Wieder verfügbar",
  });
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "safe" });
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Review",
    tags: ["browser"],
  });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const routed = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    task: item.num,
  });
  expect(
    (
      await callOp(ctx(receiver, hour), "request.return", {
        id: routed.id,
        reason: "Zugang fehlt",
      })
    ).status,
  ).toBe("rejected");
  await expect(
    callOp(ctx(receiver, hour), "request.claim", { id: routed.id }),
  ).rejects.toThrow();
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      id: routed.id,
      seconds: 0,
    }),
  ).toMatchObject({ status: "rejected", answer: "Zugang fehlt" });
  await expect(
    callOp(ctx(owner, hour), "request.answer", {
      id: routed.id,
      reply: "Neue Antwort",
    }),
  ).rejects.toThrow();
  const offered = await callOp(ctx(requester, hour), "request.handoff", {
    ...handoff(hour, "text"),
    task: item.num,
    idempotencyKey: "new-attempt",
  });
  expect(offered.id).not.toBe(routed.id);
  const retry = await callOp(ctx(requester, hour + 5), "request.handoff", {
    ...handoff(hour, "text"),
    task: item.num,
    idempotencyKey: "new-attempt",
  });
  expect(retry.id).toBe(offered.id);
  const other = await callOp(ctx(receiver, hour), "request.handoff", {
    ...handoff(hour, "text"),
    idempotencyKey: "new-attempt",
  });
  expect(other.id).not.toBe(offered.id);
  const receipt = await database.db.query.agentSignal.findMany({
    where: eq(schema.agentSignal.requestId, routed.id),
  });
  expect(
    receipt.filter((s) => s.kind === "outcome").map((s) => s.message),
  ).toEqual(["Returned: Zugang fehlt"]);
  await callOp(ctx(owner, hour), "actor.update", {
    handle: requester.handle,
    disabled: true,
  });
  const comments = await callOp(ctx(outsider, hour), "comment.list", {
    id: item.num,
  });
  // Receipts name each request; the answer and the reason stay in them.
  const bodies = comments.map((c) => c.body).join(" ");
  expect(bodies).toContain(open.id);
  expect(bodies).toContain(routed.id);
  expect(bodies).not.toMatch(/Wieder verfügbar|Zugang fehlt/);
  await callOp(ctx(owner, hour), "actor.update", {
    handle: requester.handle,
    disabled: false,
  });
});

it("replays addressed decisions, assignments, human comments and task answers by cursor", async () => {
  const hour = 48;
  const ask = await callOp(ctx(requester, hour), "request.ask", {
    ...question(hour),
    multiple: true,
  });
  await expect(
    callOp(ctx(owner, hour), "request.answer", {
      id: ask.id,
      selections: ["Unknown"],
    }),
  ).rejects.toThrow();
  await callOp(ctx(owner, hour), "request.answer", {
    id: ask.id,
    selections: question(hour).options,
  });
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      id: ask.id,
      seconds: 0,
    }),
  ).toMatchObject({ selections: question(hour).options });
  const item = await callOp(ctx(owner, hour), "task.create", {
    title: "Mehrere Ergebnisse",
    assignee: requester.handle,
    multiple: true,
    options: ["PDF", "Text", "Bild"],
  });
  await callOp(ctx(owner, hour), "comment.add", {
    id: item.num,
    text: "Bitte beide Formate prüfen.",
  });
  await callOp(ctx(requester, hour), "task.answer", {
    id: item.num,
    selections: ["Text", "PDF"],
  });
  expect(
    (await callOp(ctx(owner, hour), "task.get", { id: item.num })).selections,
  ).toEqual(["PDF", "Text"]);
  await callOp(ctx(owner, hour), "task.assign", {
    id: item.num,
    assignee: outsider.handle,
  });
  const notes = {
    id: item.num,
    goal: "Formate liefern",
    done: "Formate gewählt",
    next: "Dateien ablegen",
    where: "Aufgabe",
    open: "Nichts",
  };
  await callOp(ctx(outsider, hour), "task.stand", notes);
  await callOp(ctx(outsider, hour), "task.assign", {
    id: item.num,
    assignee: owner.handle,
  });
  const assigned = (await callOp(ctx(owner, hour), "inbox.list", {})).find(
    (i) => i.kind === "assigned" && i.task === item.num,
  );
  expect(assigned?.stand?.next).toBe(notes.next);
  expect(
    (await callOp(ctx(owner, hour), "task.stand", notes)).takenOverAt,
  ).toBeTruthy();
  expect(
    (await callOp(ctx(outsider, hour), "prime", {})).takeovers,
  ).toContainEqual(expect.objectContaining({ task: item.num }));
  let since = 0;
  const events = [];
  for (;;) {
    const page = await callOp(ctx(requester, hour), "request.wait", {
      since,
      seconds: 0,
    });
    if (!page.events.length) break;
    since = page.cursor;
    events.push(...page.events);
  }
  expect(events).toContainEqual(
    expect.objectContaining({
      kind: "outcome",
      requestId: ask.id,
      outcome: expect.objectContaining({ selections: expect.any(Array) }),
    }),
  );
  expect(events).toContainEqual(
    expect.objectContaining({ kind: "assignment", task: item.num }),
  );
  expect(events).toContainEqual(
    expect.objectContaining({
      message: expect.stringContaining("Bitte beide Formate prüfen."),
      task: item.num,
    }),
  );
  expect(events).toContainEqual(
    expect.objectContaining({
      message: expect.stringContaining("task.assign"),
      task: item.num,
    }),
  );
  expect(
    (
      await callOp(ctx(receiver, hour), "request.wait", { seconds: 0 })
    ).events.some((e) => e.requestId === ask.id),
  ).toBe(false);
});

it("wakes a live wait on a new human blocker and replays after disconnect", async () => {
  const hour = 52;
  const item = await callOp(ctx(owner, hour), "task.create", {
    title: "Blocked review",
    assignee: requester.handle,
  });
  let cursor = 0;
  for (;;) {
    const page = await callOp(ctx(requester, hour), "request.wait", {
      since: cursor,
      seconds: 0,
    });
    if (!page.events.length) break;
    cursor = page.cursor;
  }
  const pending = callOp(ctx(requester, hour), "request.wait", {
    since: cursor,
    seconds: 5,
  });
  await callOp(ctx(owner, hour), "task.block", {
    id: item.num,
    text: "Bitte den Kommentar prüfen.",
  });
  const page = await pending;
  expect(page.events).toContainEqual(
    expect.objectContaining({
      task: item.num,
      message: expect.stringContaining("task.block"),
    }),
  );
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      since: cursor,
      seconds: 0,
    }),
  ).toEqual(page);
  expect(
    (
      await callOp(ctx(requester, hour), "request.wait", {
        since: page.cursor,
        seconds: 0,
      })
    ).events,
  ).toEqual([]);
});

it("delivers a directed question only to the named active person", async () => {
  const hour = 82;
  const ask = { ...question(hour), to: outsider.handle };
  const row = await callOp(ctx(requester, hour), "request.ask", ask);
  expect(row.ownerId).toBe(outsider.id);
  expect(
    await callOp(ctx(outsider, hour), "inbox.list", { includeAllKinds: true }),
  ).toContainEqual(expect.objectContaining({ requestId: row.id }));
  await expect(
    callOp(ctx(owner, hour), "request.answer", {
      id: row.id,
      reply: ask.options[0],
    }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(outsider, hour), "request.answer", {
    id: row.id,
    reply: ask.options[0],
  });
  expect(
    await callOp(ctx(requester, hour), "request.wait", {
      id: row.id,
      seconds: 0,
    }),
  ).toMatchObject({ answer: ask.options[0] });
  await expect(
    callOp(ctx(requester, hour), "request.ask", {
      ...ask,
      to: receiver.handle,
    }),
  ).rejects.toMatchObject({ code: "validation" });
});

it("shows request and linked inbox history only to participants", async () => {
  const hour = 32;
  const signedIn = (actor: Actor) => ({
    ...ctx(actor, hour),
    via: "ui" as const,
  });
  const [historyAgent] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      handle: "history-requester",
      name: "History requester",
      ownerId: owner.id,
    })
    .returning();
  const preview = "Vertraulicher Freigabewert.";
  const approval = await callOp(ctx(historyAgent, hour), "request.approval", {
    deadline: question(hour).deadline,
    payload: {
      kind: "run-task",
      target: "Geplante Aktion",
      values: [{ name: "hinweis", value: preview }],
    },
  });
  const item = (
    await callOp(signedIn(owner), "inbox.list", { includeAllKinds: true })
  ).find((row) => row.requestId === approval.id);
  if (!item) throw new Error("Missing approval inbox item");
  await callOp(signedIn(owner), "inbox.clear", {
    id: item.id,
    action: preview,
  });

  const events = (actor: Actor) =>
    Promise.all([
      callOp(signedIn(actor), "history.list", {
        entity: "request",
        entityId: approval.id,
      }),
      callOp(signedIn(actor), "history.list", {
        entity: "inbox_item",
        entityId: item.id,
      }),
    ]);
  const owned = await events(owner);
  expect(owned[0]).toContainEqual(
    expect.objectContaining({
      after: expect.objectContaining({
        approval: expect.objectContaining({
          payload: expect.objectContaining({
            values: [{ name: "hinweis", value: preview }],
          }),
        }),
      }),
    }),
  );
  expect(owned[1]).toContainEqual(
    expect.objectContaining({
      after: expect.objectContaining({ action: preview }),
    }),
  );
  expect(await events(outsider)).toEqual([[], []]);
  await expect(
    callOp(signedIn(outsider), "history.revert", { id: owned[1][0].id }),
  ).rejects.toMatchObject({ code: "not_found" });
});

it("acknowledges the actual assigning agent once and delivers a human decline with its reason", async () => {
  const hour = 75;
  const item = await callOp(ctx(owner, hour), "task.create", {
    title: "Übernahme prüfen",
    assignee: requester.handle,
  });
  const notes = {
    id: item.num,
    goal: "Ergebnis",
    done: "Begonnen",
    next: "Übernehmen",
    where: "Aufgabe",
    open: "Prüfung",
  };
  await callOp(ctx(requester, hour), "task.stand", notes);
  await callOp(ctx(requester, hour), "task.assign", {
    id: item.num,
    assignee: outsider.handle,
  });
  await callOp(ctx(owner, hour), "task.stand", notes);
  expect(await callOp(ctx(outsider, hour), "task.stand", notes)).toMatchObject({
    takenFrom: requester.id,
  });
  await callOp(ctx(owner, hour), "task.stand", notes);
  await callOp(ctx(outsider, hour), "task.stand", notes);
  await callOp(ctx(outsider, hour), "task.decline", {
    id: item.num,
    reason: "Es fehlt ein Beleg.",
  });
  const signals = await database.db.query.agentSignal.findMany({
    where: eq(schema.agentSignal.taskId, item.id),
  });
  expect(
    signals.filter((s) => s.agentId === requester.id && s.kind === "takeover"),
  ).toHaveLength(1);
  expect(signals).toContainEqual(
    expect.objectContaining({
      agentId: requester.id,
      message: "Zurückgegeben: Es fehlt ein Beleg.",
    }),
  );
});

it("withdraws an addressed question for its asker or their owner and wakes both waits", async () => {
  const hour = 360;
  for (const by of [owner, requester]) {
    const row = await callOp(ctx(requester, hour), "request.ask", {
      ...question(hour),
      to: outsider.handle,
      riskyFallback: true,
    });
    const list = (actor: Actor) =>
      callOp(ctx(actor, hour), "request.list", { outgoing: true, id: row.id });
    expect((await list(owner)).requests.map((r) => r.id)).toEqual([row.id]);
    expect((await list(outsider)).requests).toEqual([]);
    for (const actor of [outsider, receiver]) {
      await expect(
        callOp(ctx(actor, hour), "request.stop", {
          id: row.id,
          reason: "Schon entschieden.",
        }),
      ).rejects.toMatchObject({ code: "forbidden" });
    }
    await expect(
      callOp(ctx(requester, hour), "request.stop", { id: row.id }),
    ).rejects.toThrow("reason");
    await expect(
      callOp(ctx(requester, hour), "request.stop", {
        id: row.id,
        reason: "  ",
      }),
    ).rejects.toMatchObject({ code: "validation" });
    const latest = await database.db.query.agentSignal.findFirst({
      orderBy: (s, { desc }) => desc(s.cursor),
    });
    const waiting = callOp(ctx(requester, hour), "request.wait", {
      id: row.id,
      seconds: 3,
    });
    const addressed = callOp(ctx(requester, hour), "request.wait", {
      since: latest?.cursor ?? 0,
      seconds: 3,
    });
    const reason = "Entscheidung liegt vor.";
    const { data: withdrawn, events } = await invokeOpWithEvents(
      ctx(by, hour),
      "request.stop",
      { id: row.id, reason },
    );
    if (!events?.length) throw new Error("Missing withdrawal audit event");
    if (by.id === requester.id)
      await expect(
        callOp(ctx(outsider, hour), "history.revert", { id: events[0] }),
      ).rejects.toThrow("withdrawn");
    expect(withdrawn).toMatchObject({
      state: "withdrawn",
      status: "canceled",
      answer: null,
      answeredAt: null,
      fallbackAt: null,
      question: { withdrawal: { by: by.handle, actorId: by.id, reason } },
    });
    expect(await waiting).toMatchObject({ state: "withdrawn" });
    expect(await addressed).toMatchObject({
      events: expect.arrayContaining([
        expect.objectContaining({
          requestId: row.id,
          outcome: expect.objectContaining({
            withdrawn: { by: by.handle, actorId: by.id, reason },
          }),
        }),
      ]),
    });
    expect((await list(owner)).requests).toEqual([]);
    expect(
      (
        await callOp(ctx(outsider, hour), "request.list", {
          id: row.id,
          open: true,
        })
      ).requests,
    ).toEqual([]);
    const notices = (
      await callOp(ctx(outsider, hour), "inbox.list", { includeAllKinds: true })
    ).filter((i) => i.requestId === row.id);
    expect(notices).toMatchObject([
      {
        action: "withdrawn",
        title: expect.stringContaining(`@${by.handle}: ${reason}`),
      },
    ]);
    await expect(
      callOp(ctx(outsider, hour), "request.answer", {
        id: row.id,
        reply: "Erster Weg",
      }),
    ).rejects.toThrow("withdrawn");
    await expect(
      callOp(ctx(by, hour), "request.stop", { id: row.id, reason }),
    ).rejects.toThrow("withdrawn. Read");
    const push = {
      origin: "https://zack.example.test",
      publicKey: "test",
      send: vi.fn(async () => 201),
    };
    await callOp({ ...ctx(owner, hour + 0.05), push }, "sweep", {});
    await callOp(ctx(owner, hour + 0.2), "sweep", {});
    expect(
      await callOp(ctx(requester, hour + 1), "request.wait", {
        id: row.id,
        seconds: 0,
      }),
    ).toMatchObject({
      state: "withdrawn",
      fallbackAt: null,
      remindedAt: null,
      answeredAt: null,
    });
    expect(
      (await callOp(ctx(requester, hour + 1), "prime", {})).requests?.some(
        (r) => r.id === row.id,
      ),
    ).toBeFalsy();
    await expect(
      callOp(ctx(requester, hour + 1), "request.ack", {
        id: row.id,
        outcome: "fallback",
      }),
    ).rejects.toThrow("outcome changed");
  }
});

it("lets an agent replace a withdrawn clarification without recording an answer", async () => {
  const hour = 361;
  const task = await callOp(ctx(owner, hour), "task.create", {
    title: "Entwurf prüfen",
    assignee: requester.handle,
  });
  const input = {
    task: task.num,
    questions: [
      {
        question: "Welches Format?",
        options: ["Text", "Tabelle"],
        recommended: "Text",
      },
    ],
    deadline: at(hour + 1).toISOString(),
  };
  const first = await callOp(ctx(requester, hour), "request.clarify", input);
  await callOp(ctx(requester, hour), "request.stop", {
    id: first.id,
    reason: "Fragestellung geändert.",
  });
  const next = await callOp(ctx(requester, hour), "request.clarify", input);
  expect(next.id).not.toBe(first.id);
  expect(next.state).toBe("pending");
});

it("explains answered, expired and closed requests without changing their outcomes", async () => {
  const hour = 362;
  const task = await callOp(ctx(owner, hour), "task.create", {
    title: "Frage zum Entwurf",
  });
  const closed = await callOp(ctx(requester, hour), "request.ask", {
    ...question(hour),
    task: task.num,
  });
  const answered = await callOp(
    ctx(requester, hour),
    "request.ask",
    question(hour),
  );
  const expired = await callOp(
    ctx(requester, hour),
    "request.ask",
    question(hour),
  );
  await callOp(ctx(owner, hour), "request.answer", {
    id: answered.id,
    reply: "Erster Weg",
  });
  await callOp(ctx(owner, hour), "task.status", {
    id: task.num,
    status: "trash",
  });
  for (const [row, status] of [
    [closed, "closed"],
    [answered, "answered"],
    [expired, "fallback"],
  ] as const) {
    await expect(
      callOp(ctx(requester, hour + 1), "request.stop", {
        id: row.id,
        reason: "Erledigt.",
      }),
    ).rejects.toThrow(`${status}. Read its outcome`);
  }
});

it("gives the asking agent the card's full link and how to wait for it", async () => {
  const asking = {
    ...ctx(requester, 5000),
    origin: "https://zack.example.test",
  };
  const asked = await callOp(asking, "request.ask", question(5000));
  const url = `https://zack.example.test/inbox?r=${asked.id}`;
  expect(asked.url).toBe(url);
  expect(asked.next).toContain(url);
  expect(asked.next).toContain(
    `zack request wait ${asked.id} --until-answered`,
  );
  expect(asked.next).toMatch(/never/i);
  const step = await callOp(asking, "request.takeover", {
    instruction: "Bitte melde dich im Testportal an.",
    where: "https://portal.example.test",
    deadline: at(5001).toISOString(),
  });
  expect(step.url).toBe(`https://zack.example.test/inbox?r=${step.id}`);
  // Without a known origin the link is the path, never a made-up host.
  const local = await callOp(
    ctx(requester, 5000),
    "request.ask",
    question(5000),
  );
  expect(local.url).toBe(`/inbox?r=${local.id}`);
});

it("says who answered a request, when and through which door", async () => {
  const asked = await callOp(
    ctx(requester, 5020),
    "request.ask",
    question(5020),
  );
  const before = await callOp(ctx(owner, 5020), "request.list", {
    id: asked.id,
  });
  expect(before.requests[0]).toMatchObject({
    answeredBy: null,
    answeredVia: null,
  });
  await callOp({ ...ctx(owner, 5020.01), via: "cli" }, "request.answer", {
    id: asked.id,
    reply: "Erster Weg",
  });
  for (const reader of [owner, requester]) {
    const [row] = (
      await callOp(ctx(reader, 5020.02), "request.list", { id: asked.id })
    ).requests;
    expect(row).toMatchObject({
      state: "answered",
      answeredBy: owner.handle,
      answeredVia: "cli",
      answeredAt: expect.any(String),
    });
  }
});

it("tells the desktop app's answer from a plain API call", async () => {
  const doors: string[] = [];
  for (const [index, app] of [false, true].entries()) {
    const hour = 5040 + index;
    const asked = await callOp(
      ctx(requester, hour),
      "request.ask",
      question(hour),
    );
    // The desktop app's own sign-in arrives as "api", like any token.
    await callOp(
      { ...ctx(owner, hour + 0.01), via: "api", app },
      "request.answer",
      { id: asked.id, reply: "Erster Weg" },
    );
    const [row] = (
      await callOp(ctx(owner, hour + 0.02), "request.list", { id: asked.id })
    ).requests;
    doors.push(String(row.answeredVia));
  }
  expect(doors).toEqual(["api", "desktop"]);
});

it("gives the card's link when a handoff waits on a person, also on retry", async () => {
  const hour = 5060;
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "approval" });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(hour).toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  await callOp(ctx(owner, hour), "agent.profile", {
    agent: receiver.handle,
    description: "Browser am Laptop",
    tags: ["browser"],
  });
  const input = { ...handoff(hour, "text"), idempotencyKey: "handoff-link" };
  const first = await callOp(ctx(requester, hour), "request.handoff", input);
  expect(first.decision).toBeNull();
  expect(first).toMatchObject({
    url: `/inbox?r=${first.id}`,
    next: expect.stringContaining("never answer it in their browser"),
  });
  const again = await callOp(ctx(requester, hour), "request.handoff", input);
  expect(again).toMatchObject({
    id: first.id,
    url: `/inbox?r=${first.id}`,
    next: expect.stringContaining(`/inbox?r=${first.id}`),
  });
  // Denied in the web app: the settled card says who and through which door.
  await callOp({ ...ctx(owner, hour + 0.01), via: "ui" }, "request.decide", {
    id: first.id,
    decision: "deny",
  });
  const [denied] = (
    await callOp(ctx(owner, hour + 0.02), "request.list", { id: first.id })
  ).requests;
  expect(denied).toMatchObject({ answeredBy: owner.handle, answeredVia: "ui" });
  // Waiting for an agent with the capability: nobody's card, no link.
  const waitsForAgents = {
    ...handoff(hour, "text"),
    capability: "nobody-has-this",
    idempotencyKey: "handoff-escalated",
  };
  const agents = await callOp(
    ctx(requester, hour),
    "request.handoff",
    waitsForAgents,
  );
  expect(agents).not.toHaveProperty("url");
  // No agent took it in time: it went to the owner. A retry now gets their card.
  const [row] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, agents.id));
  if (!row.handoff) throw new Error("not a handoff");
  await database.db
    .update(schema.request)
    .set({
      handoff: { ...row.handoff, ownerNotifiedAt: at(hour).toISOString() },
      targetId: null,
      decision: null,
    })
    .where(eq(schema.request.id, agents.id));
  expect(
    await callOp(ctx(requester, hour), "request.handoff", waitsForAgents),
  ).toMatchObject({ id: agents.id, url: `/inbox?r=${agents.id}` });
  await callOp(ctx(owner, hour), "agent.autonomy", { preset: "safe" });
});
