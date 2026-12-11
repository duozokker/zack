import { randomBytes, randomUUID } from "node:crypto";
import { and, asc, desc, eq, gt, inArray, sql } from "drizzle-orm";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { stream } from "../../../apps/web/src/server/http.server";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import { waitingCount } from "../src/inbox-cards.ts";
import {
  type Actor,
  callOp,
  EventBus,
  type OpContext,
  schema,
} from "../src/index.ts";
import { countWaitingInbox } from "../src/ops/collaboration.ts";

// The event stream reads the same database and bus as the ops here.
const runtime = vi.hoisted(() => ({ get: vi.fn(), session: vi.fn() }));
vi.mock("../../../apps/web/src/server/runtime.server", () => ({
  getRuntime: runtime.get,
}));
vi.mock("../../../apps/web/src/server/auth.server", () => ({
  sessionIdentity: runtime.session,
  getAuth: vi.fn(),
}));

// Two people and three agents: Toni owns a laptop
// and a server agent, Sasha owns one agent. All names are invented.
const start = new Date("2026-12-09T10:00:00Z");
const at = (minutes: number) => new Date(+start + minutes * 60_000);
const bus = new EventBus();
let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let sasha: Actor;
let laptop: Actor; // toni's claude
let server: Actor; // toni's codex
let other: Actor; // sasha's claude
let clock = 0;

/** Op results here are read loosely; the ops' own tests pin their types. */
// biome-ignore lint/suspicious/noExplicitAny: results of many different ops are read field by field
type Loose = any;
function call(c: OpContext, name: string, input: unknown): Promise<Loose> {
  return callOp(c, name as never, input as never) as unknown as Promise<Loose>;
}
function ctx(actor: Actor, minutes = clock): OpContext {
  return { db: database.db, bus, via: "api", actor, now: at(minutes) };
}
async function actorRow(id: string) {
  const [row] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.id, id));
  return row;
}
async function person(handle: string) {
  const [row] = await database.db
    .insert(schema.actor)
    .values({ kind: "human", role: "member", handle, name: handle })
    .returning();
  return row;
}
async function agent(handle: string, owner: Actor) {
  const [row] = await database.db
    .insert(schema.actor)
    .values({ kind: "agent", handle, name: handle, ownerId: owner.id })
    .returning();
  await database.db.insert(schema.apiToken).values({
    actorId: row.id,
    name: handle,
    prefix: `zk_${randomUUID().slice(0, 8)}`,
    tokenHash: randomUUID(),
  });
  return row;
}
/** Marks an agent as connected now (its token was used). */
async function online(...agents: Actor[]) {
  for (const a of agents)
    await database.db
      .update(schema.apiToken)
      .set({ lastUsedAt: at(clock).toISOString() })
      .where(eq(schema.apiToken.actorId, a.id));
}
async function signalsFor(a: Actor, since = 0) {
  return database.db
    .select()
    .from(schema.agentSignal)
    .where(
      and(
        eq(schema.agentSignal.agentId, a.id),
        gt(schema.agentSignal.cursor, since),
      ),
    )
    .orderBy(asc(schema.agentSignal.cursor));
}
async function cursorOf(a: Actor) {
  const [last] = await database.db
    .select({ cursor: schema.agentSignal.cursor })
    .from(schema.agentSignal)
    .where(eq(schema.agentSignal.agentId, a.id))
    .orderBy(desc(schema.agentSignal.cursor))
    .limit(1);
  return last?.cursor ?? 0;
}
const deadline = (minutes = 120) => at(clock + minutes).toISOString();

beforeAll(async () => {
  database = await createTestDb();
  await enableTestAreas(database.db);
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  vi.stubEnv("ZACK_KEYS_SECRET", randomBytes(32).toString("base64"));
  toni = await person("toni");
  sasha = await person("sasha");
  await database.db
    .update(schema.actor)
    .set({ role: "owner" })
    .where(eq(schema.actor.id, toni.id));
  toni = await actorRow(toni.id);
  laptop = await agent("claude-toni", toni);
  server = await agent("codex-toni", toni);
  other = await agent("claude-sasha", sasha);
}, 30_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await database?.close();
});
beforeEach(() => {
  clock += 90;
});

// Talking on a task.

it("signals a mentioned agent and the assignee on another agent's comment, once per receiver", async () => {
  await online(laptop, other);
  const task = await call(ctx(sasha), "task.create", {
    title: "Staging-Datenbank prüfen",
    assignee: other.handle,
    confirmed: true,
  });
  const laptopSince = await cursorOf(laptop);
  const otherSince = await cursorOf(other);
  await call(ctx(other, clock + 1), "comment.add", {
    id: task.num,
    text: "@claude-toni welche Postgres-Version läuft auf Staging?",
  });
  const [mention] = await signalsFor(laptop, laptopSince);
  expect(mention).toMatchObject({
    kind: "mention",
    taskId: task.id,
    actorId: other.id,
    hop: 1,
  });
  expect(mention.message).toContain(`Z-${task.num}`);
  expect(mention.message).toContain("@claude-sasha");
  expect(mention.message).toContain("comment.list");
  // Another agent's comment reaches the assignee.
  await call(ctx(laptop, clock + 2), "comment.add", {
    id: task.num,
    text: "Ich habe die Migration lokal getestet, sie läuft in 3 Sekunden.",
  });
  expect(await signalsFor(other, otherSince)).toEqual([
    expect.objectContaining({
      kind: "task",
      taskId: task.id,
      actorId: laptop.id,
    }),
  ]);
  // A person's mention of the assignee: one signal, hop 0.
  const again = await cursorOf(other);
  await call(ctx(sasha, clock + 3), "comment.add", {
    id: task.num,
    text: "@claude-sasha bitte auch die Erweiterungen prüfen.",
  });
  const fromPerson = await signalsFor(other, again);
  expect(fromPerson.map((s) => s.kind)).toEqual(["mention"]);
  expect(fromPerson[0].hop).toBe(0);
});

// Fan-out.

it("signals each blocked task once when its blocker is done, without naming the blocker", async () => {
  const blocker = await call(ctx(sasha), "task.create", {
    title: "Zahlungsschlüssel anlegen",
    assignee: other.handle,
    confirmed: true,
  });
  const first = await call(ctx(toni), "task.create", {
    title: "Checkout an Zahlung anbinden",
    assignee: server.handle,
    confirmed: true,
  });
  const second = await call(ctx(toni), "task.create", {
    title: "Rechnungen an Zahlung anbinden",
    assignee: server.handle,
    confirmed: true,
  });
  await call(ctx(server), "task.link", {
    id: blocker.num,
    to: first.num,
    kind: "blocks",
  });
  await call(ctx(server), "task.link", {
    id: blocker.num,
    to: second.num,
    kind: "blocks",
  });
  const since = await cursorOf(server);
  await call(ctx(other), "task.status", {
    id: blocker.num,
    status: "done",
    note: "Schlüssel liegt in zahlung/PAY_API_KEY",
  });
  const signals = await signalsFor(server, since);
  // One signal per blocked task, about that task only: the blocker is
  // neither named nor described (the reader looks at its own task).
  expect(signals.map((s) => [s.kind, s.taskId])).toEqual([
    ["blocker", first.id],
    ["blocker", second.id],
  ]);
  for (const signal of signals) {
    expect(signal.message).not.toContain(`Z-${blocker.num}`);
    expect(signal.message).not.toContain("done");
  }
  expect(signals[1].message).toContain(`Z-${second.num}`);
  const blocked = await call(ctx(server), "task.get", { id: first.num });
  expect(blocked.links).toContainEqual(
    expect.objectContaining({
      from: blocker.num,
      to: first.num,
      kind: "blocks",
      fromStatus: "done",
    }),
  );
});

it("signals the agent creator and asker when another agent closes or trashes a task", async () => {
  const task = await call(ctx(laptop), "task.create", {
    title: "Testdaten für Staging erzeugen",
    assignee: server.handle,
    confirmed: true,
  });
  const since = await cursorOf(laptop);
  await call(ctx(server), "task.status", {
    id: task.num,
    status: "trash",
  });
  const signals = await signalsFor(laptop, since);
  expect(signals).toHaveLength(1);
  expect(signals[0]).toMatchObject({
    kind: "task",
    taskId: task.id,
    actorId: server.id,
  });
  expect(signals[0].message).toContain("trash");
});

it("names the audited transition that caused a task signal (sourceEventId)", async () => {
  const done = async (
    title: string,
    op: string,
    finish: (num: number) => Promise<unknown>,
    prepare?: (num: number) => Promise<unknown>,
  ) => {
    const task = await call(ctx(laptop), "task.create", {
      title,
      assignee: server.handle,
      confirmed: true,
    });
    await prepare?.(task.num);
    const since = await cursorOf(laptop);
    await finish(task.num);
    const [audited] = await database.db
      .select({ id: schema.event.id })
      .from(schema.event)
      .where(and(eq(schema.event.op, op), eq(schema.event.entityId, task.id)));
    const feed = await call(ctx(laptop), "request.wait", {
      since,
      seconds: 0,
    });
    const signals = feed.events.filter(
      (event: { kind: string; task?: number }) =>
        event.kind === "task" && event.task === task.num,
    );
    expect(audited?.id, `${op} · audit event`).toBeTruthy();
    expect(
      signals.map((s: { sourceEventId?: string }) => s.sourceEventId),
      `${op} · sourceEventId`,
    ).toEqual([audited.id]);
  };
  await done(
    "Freigabe abwarten",
    "task.approve",
    (num) => call(ctx(toni), "task.approve", { id: num }),
    (num) => call(ctx(toni), "task.status", { id: num, status: "review" }),
  );
  await done("Direkt erledigen", "task.status", (num) =>
    call(ctx(server), "task.status", {
      id: num,
      status: "done",
      note: "Erledigt",
    }),
  );
});

it("stops a chain of agent-caused signals at eight hops with one line to the owners' history", async () => {
  const task = await call(ctx(sasha), "task.create", {
    title: "Kette prüfen",
    assignee: other.handle,
    confirmed: true,
  });
  const before = await cursorOf(laptop);
  // Two agents keep mentioning each other on the same task.
  for (let turn = 0; turn < 10; turn++) {
    const [from, to] = turn % 2 ? [laptop, other] : [other, laptop];
    await call(ctx(from, clock + turn), "comment.add", {
      id: task.num,
      text: `@${to.handle} Runde ${turn + 1}`,
    });
  }
  const hops = [
    ...(await signalsFor(laptop, before)),
    ...(await signalsFor(other, before)),
  ]
    .filter((s) => s.kind === "mention" && s.taskId === task.id)
    .map((s) => s.hop)
    .sort((a, b) => a - b);
  expect(hops).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
  const history = await call(ctx(sasha), "history.list", {
    task: task.num,
  });
  const capped = history.filter(
    (entry: { op: string }) => entry.op === "signal.capped",
  );
  expect(capped).toHaveLength(1);
  expect(capped[0].summary).toContain("8");
  // A person's edit starts a new chain: the next agent reply signals at hop 1.
  await call(ctx(sasha, clock + 20), "task.update", {
    id: task.num,
    title: "Kette prüfen, zweite Runde",
  });
  const resumed = await cursorOf(other);
  await call(ctx(laptop, clock + 21), "comment.add", {
    id: task.num,
    text: "@claude-sasha weiter mit Runde 11",
  });
  expect(await signalsFor(other, resumed)).toEqual([
    expect.objectContaining({ kind: "mention", taskId: task.id, hop: 1 }),
  ]);
});

// Keys.

it("tells an agent asking for a key that it was stored elsewhere and who else asked, never the value", async () => {
  await call(ctx(toni), "key.create", {
    bundle: "kasse-alt",
    purpose: "Alter Zahlungsdienst",
    variables: ["PAY_API_KEY"],
  });
  await call(ctx(toni), "key.set", {
    name: "kasse-alt/PAY_API_KEY",
    credential: "old-value-1111",
  });
  await call(ctx(toni), "key.create", {
    bundle: "zahlung",
    purpose: "Zahlungsdienst",
    variables: ["PAY_API_KEY"],
  });
  clock += 1;
  await call(ctx(toni), "key.set", {
    name: "zahlung/PAY_API_KEY",
    credential: "fresh-value-2222",
  });
  clock += 1;
  const first = await call(ctx(laptop), "key.request", {
    name: "kasse-alt/PAY_API_KEY",
    reason: "Checkout testen",
    minutes: 30,
  });
  expect(first.related.stored).toEqual([
    {
      key: "zahlung/PAY_API_KEY",
      storedAt: at(clock - 1).toISOString(),
      storedBy: "toni",
    },
  ]);
  clock += 1;
  const second = await call(ctx(server), "key.request", {
    name: "kasse-alt/PAY_API_KEY",
    reason: "Rechnungen testen",
    minutes: 30,
  });
  // Another agent's key batch is its own: no id or asker reaches this one.
  expect(second.related.asked).toEqual([]);
  expect(JSON.stringify(second)).not.toContain(first.id);
  expect(second.summary).toContain("zahlung/PAY_API_KEY");
  expect(JSON.stringify(second)).not.toContain("fresh-value");
  expect(JSON.stringify(second)).not.toContain("old-value");
  // A credential hand-over for one collection hears of the others that store the name.
  const handed = await call(ctx(laptop, clock + 1), "request.handoff", {
    need: "Zugang zum alten Zahlungsdienst",
    why: "Checkout testen",
    done: "Zugang liegt vor",
    form: "credential",
    capability: "zahlungen-alt",
    key: "kasse-alt/PAY_API_KEY",
    deadline: deadline(),
  });
  expect(handed.related.stored).toEqual([
    expect.objectContaining({ key: "zahlung/PAY_API_KEY", storedBy: "toni" }),
  ]);
  await call(ctx(laptop, clock + 1), "request.stop", {
    id: handed.id,
    reason: "Test beendet",
  });
});

it("tells nobody of another person's personal key: not a task assignee, not a later asker", async () => {
  await online(laptop, other);
  const task = await call(ctx(toni), "task.create", {
    title: "Postfach-Zugang prüfen",
    assignee: other.handle,
    confirmed: true,
  });
  await call(ctx(toni), "key.set", {
    name: "personal/MAIL_TOKEN",
    credential: "mail-value-7777",
  });
  await call(ctx(laptop), "key.request", {
    name: "personal/MAIL_TOKEN",
    reason: "Postfach prüfen",
    minutes: 30,
    task: task.num,
  });
  // Sasha's agent waits for Sasha's own personal MAIL_TOKEN.
  const own = await call(ctx(other), "request.handoff", {
    need: "Mail-Token für Sashas Postfach",
    why: "Postfach prüfen",
    done: "Token liegt vor",
    form: "credential",
    capability: "postfach",
    key: "personal/MAIL_TOKEN",
    deadline: deadline(),
  });
  const otherSince = await cursorOf(other);
  await call(ctx(toni, clock + 1), "key.set", {
    name: "personal/MAIL_TOKEN",
    credential: "mail-value-8888",
  });
  expect(
    (await signalsFor(other, otherSince)).filter((s) => s.kind === "key"),
  ).toEqual([]);
  const again = await call(ctx(server, clock + 2), "key.request", {
    name: "personal/MAIL_TOKEN",
    reason: "Postfach noch einmal prüfen",
    minutes: 30,
  });
  expect(JSON.stringify(again)).not.toContain(own.id);
  expect(JSON.stringify(again)).not.toContain("claude-sasha");
  await call(ctx(other, clock + 2), "request.stop", {
    id: own.id,
    reason: "Test beendet",
  });
});

it("signals only the agent that asked for a key, by collection or by name", async () => {
  const task = await call(ctx(toni), "task.create", {
    title: "Webhook-Signatur prüfen",
    assignee: laptop.handle,
    confirmed: true,
  });
  await call(ctx(toni), "key.create", {
    bundle: "webhook",
    purpose: "Webhook-Dienst",
    variables: ["WEBHOOK_SECRET"],
  });
  await call(ctx(toni), "key.set", {
    name: "webhook/WEBHOOK_SECRET",
    credential: "first-secret-3333",
  });
  const asked = await call(ctx(server), "key.request", {
    name: "webhook/WEBHOOK_SECRET",
    reason: "Signatur prüfen",
    minutes: 30,
    task: task.num,
  });
  const serverSince = await cursorOf(server);
  const laptopSince = await cursorOf(laptop);
  await call(ctx(toni, clock + 1), "key.set", {
    name: "webhook/WEBHOOK_SECRET",
    credential: "second-secret-4444",
  });
  const [toServer] = await signalsFor(server, serverSince);
  expect(toServer).toMatchObject({
    kind: "key",
    actorId: toni.id,
    taskId: task.id,
  });
  expect(toServer.message).toContain("webhook/WEBHOOK_SECRET");
  expect(toServer.message).toContain(asked.id);
  expect(toServer.message).not.toContain("secret-4444");
  // Only the agent that asked hears: not the assignee of the task it named.
  expect(await signalsFor(laptop, laptopSince)).toEqual([]);
  // The same name stored in another collection also reaches the asker.
  await call(ctx(toni), "key.create", {
    bundle: "webhook-neu",
    purpose: "Neuer Webhook-Dienst",
    variables: ["WEBHOOK_SECRET"],
  });
  const again = await cursorOf(server);
  await call(ctx(toni, clock + 2), "key.set", {
    name: "webhook-neu/WEBHOOK_SECRET",
    credential: "third-secret-5555",
  });
  expect((await signalsFor(server, again))[0].message).toContain(
    "webhook-neu/WEBHOOK_SECRET",
  );
});

// Needing something from another agent.

async function requestCards(owner: Actor, requestId: string) {
  return database.db
    .select()
    .from(schema.inboxItem)
    .where(
      and(
        eq(schema.inboxItem.actorId, owner.id),
        eq(schema.inboxItem.requestId, requestId),
      ),
    );
}
const ask = (target: string, extra: Record<string, unknown> = {}) => ({
  need: "Welche Postgres-Hauptversion läuft auf Staging?",
  why: "Die Migration nutzt pg_trgm.",
  done: "Version mit Quelle",
  form: "question",
  target,
  deadline: deadline(),
  ...extra,
});

it("releases a question to another owner's agent without a card and threads replies both ways", async () => {
  await online(laptop, other);
  const task = await call(ctx(toni), "task.create", {
    title: "Migration mit pg_trgm",
    assignee: laptop.handle,
    confirmed: true,
  });
  const sent = await call(
    ctx(laptop),
    "request.handoff",
    ask(other.handle, { task: task.num }),
  );
  expect(sent).toMatchObject({
    status: "working",
    decision: "preset",
    targetId: other.id,
  });
  expect(await requestCards(toni, sent.id)).toEqual([]);
  expect(await requestCards(sasha, sent.id)).toEqual([]);
  const otherSince = await cursorOf(other);
  const laptopSince = await cursorOf(laptop);
  // The receiver asks back on the same request.
  await call(ctx(other, clock + 1), "request.answer", {
    id: sent.id,
    reply: "Staging oder die Vorschau-Umgebung?",
  });
  const [back] = await signalsFor(laptop, laptopSince);
  expect(back).toMatchObject({
    kind: "request_follow_up",
    requestId: sent.id,
    actorId: other.id,
  });
  expect(back.message).toContain("Staging oder die Vorschau-Umgebung?");
  const waited = await call(ctx(laptop, clock + 1), "request.wait", {
    id: sent.id,
    seconds: 0,
  });
  expect(waited.followUp).toMatchObject({ actorId: other.id });
  expect(waited.handoff.thread).toHaveLength(1);
  // The asker answers; no second release, no card.
  await call(ctx(laptop, clock + 2), "request.answer", {
    id: sent.id,
    reply: "Staging.",
  });
  const toOther = await signalsFor(other, otherSince);
  expect(toOther.map((s) => s.kind)).toEqual(["request_follow_up"]);
  expect(toOther[0].message).toContain("Staging.");
  // Replies keep the credential check and end at 4000 characters.
  for (const reply of ["Zugang: token=abcdefghijklmnop1234", "a".repeat(4001)]) // gitleaks:allow (fake test value)
    await expect(
      call(ctx(other, clock + 3), "request.answer", { id: sent.id, reply }),
    ).rejects.toMatchObject({ code: "validation" });
  // A question settles in its thread, never by delivery.
  await expect(
    call(ctx(other, clock + 3), "request.deliver", {
      id: sent.id,
      result: "Postgres 18.1",
      evidence: "SELECT version()",
    }),
  ).rejects.toMatchObject({ code: "validation" });
  // A final reply settles it, longer than 240 characters and with code.
  const excerpt = [
    "Staging läuft auf Postgres 18.1:",
    "```",
    "SELECT version();",
    "PostgreSQL 18.1 on x86_64-pc-linux-gnu, compiled by gcc 14.2.0, 64-bit",
    "```",
    "pg_trgm 1.6 ist installiert und in der Datenbank app aktiv.".repeat(4),
  ].join("\n");
  const done = await call(ctx(other, clock + 3), "request.answer", {
    id: sent.id,
    reply: excerpt,
    final: true,
  });
  expect(done).toMatchObject({ status: "completed", answer: excerpt });
  expect(done.handoff.thread.map((turn: { by: string }) => turn.by)).toEqual([
    "claude-sasha",
    "claude-toni",
    "claude-sasha",
  ]);
  expect(done.handoff.thread.at(-1).final).toBe(true);
  const [outcome] = (await signalsFor(laptop, laptopSince)).filter(
    (s) => s.kind === "outcome",
  );
  expect(outcome).toMatchObject({ requestId: sent.id, actorId: other.id });
  // The answer stays on the request: the linked task gets no copy of it.
  const comments = await call(ctx(toni), "comment.list", { id: task.num });
  expect(JSON.stringify(comments)).not.toContain("pg_trgm 1.6");
  await expect(
    call(ctx(laptop, clock + 4), "request.answer", {
      id: sent.id,
      reply: "Danke",
    }),
  ).rejects.toMatchObject({ code: "conflict" });
  // Every turn is in the history people can read.
  const history = await call(ctx(sasha), "history.list", {
    entityId: sent.id,
  });
  expect(
    history.filter((entry: { op: string }) => entry.op === "request.answer"),
  ).toHaveLength(3);
});

it("tells the receiver when the asker settles the thread, without an outcome back to the asker", async () => {
  await online(laptop, other);
  const sent = await call(ctx(laptop), "request.handoff", ask(other.handle));
  await call(ctx(other, clock + 1), "request.answer", {
    id: sent.id,
    reply: "Brauchst du auch die Erweiterungen?",
  });
  const otherSince = await cursorOf(other);
  const laptopSince = await cursorOf(laptop);
  const done = await call(ctx(laptop, clock + 2), "request.answer", {
    id: sent.id,
    reply: "Nein, die Version reicht. Erledigt.",
    final: true,
  });
  expect(done).toMatchObject({ status: "completed" });
  expect(done.handoff.thread.map((t: { side: string }) => t.side)).toEqual([
    "receiver",
    "asker",
  ]);
  const toOther = await signalsFor(other, otherSince);
  expect(toOther.map((s) => s.kind)).toEqual(["settled"]);
  expect(toOther[0].message).toContain("no more work is needed");
  expect(await signalsFor(laptop, laptopSince)).toEqual([]);
});

it("keeps an offline target's question open without a card to the asker's owner, unmasked for the target", async () => {
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(clock - 120).toISOString() })
    .where(eq(schema.apiToken.actorId, other.id));
  await online(laptop);
  const sent = await call(ctx(laptop), "request.handoff", ask(other.handle));
  expect(sent).toMatchObject({ status: "submitted", targetId: null });
  expect(await requestCards(toni, sent.id)).toEqual([]);
  await online(other);
  const prime = await call(ctx(other, clock + 1), "request.list", {
    available: true,
  });
  const need = prime.available.find(
    (row: { id: string }) => row.id === sent.id,
  );
  expect(need).toMatchObject({
    need: "Welche Postgres-Hauptversion läuft auf Staging?",
    form: "question",
  });
  const claimed = await call(ctx(other, clock + 1), "request.claim", {
    id: sent.id,
  });
  expect(claimed).toMatchObject({ status: "working", decision: "preset" });
  expect(await requestCards(sasha, sent.id)).toEqual([]);
  await call(ctx(laptop, clock + 2), "request.stop", {
    id: sent.id,
    reason: "Selbst herausgefunden",
  });
});

it("ends an unanswered question at its deadline or on withdrawal without a card to anyone", async () => {
  await online(laptop, other);
  // A released question withdrawn: the receiver hears it is settled.
  const withdrawn = await call(
    ctx(laptop),
    "request.handoff",
    ask(other.handle),
  );
  const connectionId = await connectFrom(other, "test-server");
  const receiver = { ...ctx(other), connectionId };
  const session = await call(receiver, "session.touch", {
    harness: "codex",
    session: "question",
    machine: "test-server",
    state: "idle",
  });
  const pulse = {
    workerId: randomUUID(),
    machine: "test-server",
    platform: "linux",
    version: "fixture",
    harnesses: ["codex"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  };
  await call(receiver, "worker.pulse", pulse);
  const beforeStop = await call(receiver, "session.receive", {
    session: session.id,
    request: withdrawn.id,
    mode: "runner",
  });
  expect(beforeStop.events).toMatchObject([{ kind: "handoff" }]);
  const otherSince = await cursorOf(other);
  await call(ctx(laptop, clock + 1), "request.stop", {
    id: withdrawn.id,
    reason: "Selbst herausgefunden",
  });
  expect(
    await call({ ...receiver, now: at(clock + 1) }, "session.receipt", {
      batch: beforeStop.id,
      status: "handed",
    }),
  ).toMatchObject({ accepted: false });
  // A released question expiring: the same.
  const expiring = await call(
    ctx(laptop),
    "request.handoff",
    ask(other.handle, { deadline: deadline(30), need: "Läuft das Backup?" }),
  );
  // A tagged question nobody takes: no early escalation either.
  const tagged = await call(
    ctx(laptop),
    "request.handoff",
    ask("", {
      target: undefined,
      capability: "niemand-hat-das",
      need: "Wer kennt das?",
    }),
  );
  await call(ctx(toni, clock + 20), "sweep", {});
  expect(await requestCards(toni, tagged.id)).toEqual([]);
  await call(ctx(toni, clock + 40), "sweep", {});
  const settled = (await signalsFor(other, otherSince)).filter(
    (s) => s.kind === "settled",
  );
  expect(settled.map((s) => s.requestId).sort()).toEqual(
    [withdrawn.id, expiring.id].sort(),
  );
  const afterExpiry = { ...receiver, now: at(clock + 40) };
  await call(afterExpiry, "worker.pulse", pulse);
  for (const row of [withdrawn, expiring]) {
    const result = await call(afterExpiry, "session.receive", {
      session: session.id,
      request: row.id,
      mode: "runner",
    });
    expect(result.id).toBeNull();
    expect(result.events).toEqual([]);
    expect(
      (
        await call(afterExpiry, "session.receive", {
          session: session.id,
          request: row.id,
          mode: "start",
        })
      ).events,
    ).toEqual([]);
  }
  expect(
    (await database.db.select().from(schema.sessionSignal))
      .filter((row) => settled.some((s) => s.cursor === row.cursor))
      .map((row) => row.status),
  ).toEqual(["closed", "closed"]);
  for (const row of [withdrawn, expiring, tagged]) {
    expect(await requestCards(toni, row.id)).toEqual([]);
    expect(await requestCards(sasha, row.id)).toEqual([]);
  }
  const waited = await call(ctx(laptop, clock + 40), "request.wait", {
    id: expiring.id,
    seconds: 0,
  });
  expect(waited.status).toBe("failed");
  await call(ctx(laptop, clock + 40), "request.stop", {
    id: tagged.id,
    reason: "Test beendet",
  });
});

it("does not turn a question into a task for a ready worker, but still a work order", async () => {
  await online(laptop);
  const pulse = {
    workerId: randomUUID(),
    machine: "sasha-server",
    platform: "linux",
    version: "fixture",
    harnesses: ["claude"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  };
  await call(ctx(other), "worker.pulse", pulse);
  const question = await call(
    ctx(laptop),
    "request.handoff",
    ask(other.handle),
  );
  await call(ctx(other), "worker.pulse", pulse);
  const [row] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, question.id));
  expect(row.handoff?.workTaskId).toBeUndefined();
  const order = await call(ctx(laptop), "request.handoff", {
    ...ask(other.handle),
    need: "Lege den Index für die Suche an.",
    form: "text",
  });
  await call(ctx(sasha), "request.decide", {
    id: order.id,
    decision: "once",
  });
  const [work] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, order.id));
  expect(work.handoff?.workTaskId).toBeTruthy();
  for (const id of [question.id, order.id])
    await call(ctx(laptop), "request.stop", { id, reason: "Test beendet" });
});

it("settles only a question with a final reply; work and credentials are delivered", async () => {
  await online(laptop, server);
  for (const form of ["text", "credential"]) {
    const sent = await call(
      ctx(laptop),
      "request.handoff",
      ask(server.handle, { form, need: `Liefere ${form}` }),
    );
    await expect(
      call(ctx(server, clock + 1), "request.answer", {
        id: sent.id,
        reply: "Erledigt.",
        final: true,
      }),
    ).rejects.toMatchObject({ code: "validation" });
    await call(ctx(laptop, clock + 1), "request.stop", {
      id: sent.id,
      reason: "Test beendet",
    });
  }
});

it("releases a tagged question across owners as a preset, though the tag has a standing grant", async () => {
  await online(laptop, other);
  const profile = (await actorRow(other.id)).capabilityProfile;
  await database.db
    .update(schema.actor)
    .set({
      capabilityProfile: {
        ...profile,
        tags: ["postgres"],
        allowed: ["postgres"],
        allowedUntil: { postgres: deadline(600) },
      } as never,
    })
    .where(eq(schema.actor.id, other.id));
  const sent = await call(
    ctx(laptop),
    "request.handoff",
    ask(other.handle, { capability: "postgres" }),
  );
  expect(sent).toMatchObject({ status: "working", decision: "preset" });
  expect(await requestCards(sasha, sent.id)).toEqual([]);
  const done = await call(ctx(other, clock + 1), "request.answer", {
    id: sent.id,
    reply: "Postgres 18.1",
    final: true,
  });
  expect(done.status).toBe("completed");
  await database.db
    .update(schema.actor)
    .set({ capabilityProfile: profile })
    .where(eq(schema.actor.id, other.id));
});

it("routes to an agent that is connected only through OAuth, and signals no disabled agent", async () => {
  const desk = await agent("claude-pult", sasha);
  await connectFrom(desk, "sasha-pult");
  await online(laptop);
  const sent = await call(ctx(laptop), "request.handoff", ask(desk.handle));
  expect(sent).toMatchObject({ status: "working", targetId: desk.id });
  const task = await call(ctx(sasha), "task.create", {
    title: "Pult einrichten",
    assignee: desk.handle,
    confirmed: true,
  });
  await database.db
    .update(schema.actor)
    .set({ disabledAt: at(clock).toISOString() })
    .where(eq(schema.actor.id, desk.id));
  const since = await cursorOf(desk);
  await call(ctx(laptop, clock + 1), "request.answer", {
    id: sent.id,
    reply: "Noch da?",
  });
  await call(ctx(laptop, clock + 1), "comment.add", {
    id: task.num,
    text: "@claude-pult kurze Frage zum Pult",
  });
  expect(await signalsFor(desk, since)).toEqual([]);
});

it("keeps thread turns out of the hourly budget and caps agent turns per thread and per day", async () => {
  clock += 120;
  await online(laptop, server);
  const sent = await call(ctx(laptop), "request.handoff", {
    ...ask(server.handle),
  });
  let turn = 0;
  const reply = (from: Actor) =>
    call(ctx(from, clock + turn++ / 10), "request.answer", {
      id: sent.id,
      reply: `Runde ${turn}`,
    });
  for (let i = 0; i < 16; i++) await reply(i % 2 ? laptop : server);
  const receiver = {
    ...ctx(server, clock + 2),
    connectionId: await connectFrom(server, "thread-host"),
  };
  const native = await call(receiver, "session.touch", {
    harness: "codex",
    machine: "thread-host",
    session: "long-question",
    state: "idle",
  });
  const updates = await call(receiver, "session.receive", {
    session: native.id,
    request: sent.id,
    mode: "start",
  });
  expect(updates.events.some((event: { hop: number }) => event.hop > 8)).toBe(
    true,
  );
  const limit = await reply(server).catch((error) => error);
  expect(limit).toMatchObject({ code: "conflict" });
  expect(limit.message).toContain("16");
  expect(limit.message).toContain("request.ask");
  // Five more hand-overs still fit the six-per-hour budget.
  for (let i = 0; i < 5; i++)
    await call(ctx(laptop, clock + 2), "request.handoff", {
      ...ask(server.handle),
      need: `Frage ${i}`,
    });
  // A person's turn starts the count again.
  await call(ctx(toni, clock + 3), "request.answer", {
    id: sent.id,
    reply: "Klärt das bitte mit Staging.",
  });
  await reply(server);
  // The daily cap counts an agent's turns by who wrote them, also on a
  // hand-over it no longer holds.
  clock += 70;
  await online(laptop, server);
  const second = await call(ctx(laptop), "request.handoff", {
    ...ask(server.handle),
    need: "Noch eine Frage",
  });
  const [row] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, sent.id));
  const filler = Array.from({ length: 100 }, (_, i) => ({
    by: server.handle,
    actorId: server.id,
    at: at(clock - i / 100).toISOString(),
    text: "x",
    side: "receiver",
  }));
  await database.db
    .update(schema.request)
    .set({
      targetId: null,
      handoff: { ...(row.handoff as object), thread: filler } as never,
    })
    .where(eq(schema.request.id, sent.id));
  const daily = await call(ctx(server, clock + 1), "request.answer", {
    id: second.id,
    reply: "Noch eine",
  }).catch((error) => error);
  expect(daily.message).toContain("100");
  expect(daily.message).toContain("request.ask");
});

// The same agent on two machines.

/** Connects an agent from a machine the way `zack connect` names it. */
async function connectFrom(
  a: Actor,
  machine: string,
  softwareId: string | null = "zack-cli",
) {
  const clientId = `client-${randomUUID()}`;
  await database.db.insert(schema.oauthClient).values({
    id: randomUUID(),
    clientId,
    name: `Claude Code auf ${machine}`,
    redirectUris: [],
    softwareId,
  });
  const [row] = await database.db
    .insert(schema.agentConnection)
    .values({
      clientId,
      ownerId: a.ownerId as string,
      agentId: a.id,
      scopes: ["zack:read", "zack:work"],
      issuedAt: at(clock).toISOString(),
      lastUsedAt: at(clock).toISOString(),
    })
    .returning();
  return row.id;
}

it("routes a stored key to the session that filed each batch on the asking installation", async () => {
  const local = {
    ...ctx(server),
    connectionId: await connectFrom(server, "key-station"),
  };
  const remote = {
    ...ctx(server),
    connectionId: await connectFrom(server, "key-server"),
  };
  const register = (connection: typeof local, session: string) =>
    call(connection, "session.touch", {
      harness: "codex",
      session,
      state: "idle",
      machine: connection === local ? "key-station" : "key-server",
    });
  const first = await register(local, "key-first");
  const second = await register(local, "key-second");
  const elsewhere = await register(remote, "key-third");
  await call(ctx(toni), "key.create", {
    bundle: "batch-test",
    purpose: "Session routing",
    variables: ["VERIFY"],
  });
  await call(ctx(toni), "key.set", {
    name: "batch-test/VERIFY",
    credential: "fixture-value-1111",
  });
  const ask = (harnessSession: string) =>
    call({ ...local, harnessSession }, "key.request", {
      name: "batch-test/VERIFY",
      reason: harnessSession,
      minutes: 5,
    });
  const a = await ask("key-first");
  const b = await ask("key-second");
  expect(a.id).not.toEqual(b.id);
  // A sibling session can use a released key on the same installation. Updating
  // its pickup history must preserve the session that filed the batch.
  await call(ctx(toni), "request.answer", {
    id: a.items[0].reviewId,
    verdict: "yes",
  });
  await call({ ...local, harnessSession: "key-second" }, "key.fetch", {
    names: ["batch-test/VERIFY"],
  });
  const binding = await database.db.query.sessionSubject.findFirst({
    where: eq(schema.sessionSubject.subject, a.id),
  });
  expect(binding?.sessionId).toBe(first.id);
  expect(binding?.satisfied).toEqual(expect.any(Number));
  const decided = await callOp(local, "session.receive", {
    session: first.id,
    mode: "runner",
    cursors: [binding!.satisfied!],
  });
  expect(decided.events).toMatchObject([
    { batch: a.id, request: a.items[0].reviewId },
  ]);
  for (const status of ["handed", "delivered"] as const)
    await callOp(local, "session.receipt", { batch: decided.id!, status });
  expect(
    (
      await callOp(
        { ...local, now: new Date(+local.now + 3 * 86400000) },
        "session.list",
        { waiting: true },
      )
    ).sessions.map((s) => s.id),
  ).not.toContain(first.id);
  const since = await cursorOf(server);
  await call(ctx(toni, clock + 1), "key.set", {
    name: "batch-test/VERIFY",
    credential: "fixture-value-2222",
  });
  const cursors = (await signalsFor(server, since))
    .filter((row) => row.kind === "key")
    .map((row) => row.cursor);
  const claim = (connection: typeof local, session: string) =>
    callOp(connection, "session.receive", { session, cursors, mode: "start" });
  expect((await claim(remote, elsewhere.id)).events).toEqual([]);
  expect((await claim(local, second.id)).events.map((e) => e.batch)).toEqual([
    b.id,
  ]);
  expect((await claim(local, first.id)).events.map((e) => e.batch)).toEqual([
    a.id,
  ]);
});

it("addresses an agent's own installation on another machine; only that session receives it", async () => {
  await online(laptop);
  const werkbank = await connectFrom(laptop, "werkbank");
  const rechner = await connectFrom(laptop, "rechenknecht");
  // A chat on the same machine is a session, not that installation.
  const chat = await connectFrom(laptop, "rechenknecht", null);
  const on = (connectionId: string, minutes = clock) => ({
    ...ctx(laptop, minutes),
    connectionId,
  });
  // Plain self-addressing, or the machine it is on, stays refused.
  await expect(
    call(on(werkbank), "request.handoff", ask(laptop.handle)),
  ).rejects.toThrow(/only on another machine/);
  await expect(
    call(on(werkbank), "request.handoff", ask(`${laptop.handle}@werkbank`)),
  ).rejects.toThrow(/only on another machine/);
  await expect(
    call(on(werkbank), "request.handoff", ask(`${laptop.handle}@nirgendwo`)),
  ).rejects.toThrow(
    /no installation you can address on nirgendwo\. Machines you can address: rechenknecht, werkbank/,
  );
  const register = (connectionId: string, machine: string) =>
    call(on(connectionId), "session.touch", {
      harness: "codex",
      session: machine,
      machine,
      state: "idle",
    });
  const local = await register(werkbank, "werkbank");
  const remote = await register(rechner, "rechenknecht");
  const directory = await call(ctx(toni), "actor.list", { kind: "agent" });
  const listed = directory.find(
    (a: { handle: string }) => a.handle === laptop.handle,
  );
  expect(listed.reachable.machines).toContainEqual({
    machine: "rechenknecht",
    harness: "codex",
    via: "session",
    live: true,
    lastSeen: at(clock).toISOString(),
  });
  const since = await cursorOf(laptop);
  const sent = await call(
    { ...on(werkbank), harnessSession: "werkbank" },
    "request.handoff",
    ask(`${laptop.handle}@Rechenknecht`),
  );
  expect(sent).toMatchObject({ status: "working", targetId: laptop.id });
  // The response names the machine it was addressed to, no connection id.
  expect(sent.handoff).toMatchObject({ machine: "rechenknecht" });
  expect(JSON.stringify(sent)).not.toContain(rechner);
  expect(JSON.stringify(sent)).not.toContain(werkbank);
  const [released] = await signalsFor(laptop, since);
  expect(released).toMatchObject({ kind: "handoff", connectionId: rechner });
  // That installation's session receives it (other sessions: see the table).
  const feed = async (connectionId: string) =>
    (
      (await call(on(connectionId), "request.wait", { since, seconds: 0 }))
        .events as { kind: string; requestId: string }[]
    )
      .filter((event) => event.requestId === sent.id)
      .map((event) => event.kind);
  expect(await feed(rechner)).toEqual(["handoff"]);
  expect(await feed(werkbank)).toEqual([]);
  expect(await feed(chat)).toEqual([]);
  // An explicit machine wins even when the asking session owns the request binding.
  const receive = (
    connectionId: string,
    session: string | undefined,
    cursor: number,
  ) =>
    call(on(connectionId), "session.receive", {
      session,
      mode: session ? "start" : "wait",
      cursors: [cursor],
    });
  expect((await receive(werkbank, undefined, released.cursor)).events).toEqual(
    [],
  );
  expect((await receive(werkbank, local.id, released.cursor)).events).toEqual(
    [],
  );
  const chatSession = await register(chat, "rechenknecht");
  expect((await receive(chat, undefined, released.cursor)).events).toEqual([]);
  expect((await receive(chat, chatSession.id, released.cursor)).events).toEqual(
    [],
  );
  expect(
    (await receive(rechner, remote.id, released.cursor)).events,
  ).toMatchObject([{ cursor: released.cursor, kind: "handoff" }]);
  const mine = async (connectionId: string) =>
    ((await call(on(connectionId), "prime", {})).handoffs ?? []) as {
      id: string;
    }[];
  expect((await mine(rechner)).map((item) => item.id)).toContain(sent.id);
  expect((await mine(werkbank)).map((item) => item.id)).not.toContain(sent.id);
  expect((await mine(chat)).map((item) => item.id)).not.toContain(sent.id);
  // The chat on the same machine replies as the asker, not as the receiver.
  const fromChat = await call(on(chat, clock + 1), "request.answer", {
    id: sent.id,
    reply: "Nimm die Datenbank app.",
  });
  expect(fromChat.handoff.thread.at(-1).side).toBe("asker");
  // The reply goes back to the installation that asked.
  const back = await cursorOf(laptop);
  await call(on(rechner, clock + 2), "request.answer", {
    id: sent.id,
    reply: "Postgres 18.1, gerade auf rechenknecht geprüft.",
    final: true,
  });
  const [outcome] = await signalsFor(laptop, back);
  expect(outcome).toMatchObject({ kind: "outcome", connectionId: werkbank });
  expect((await receive(rechner, remote.id, outcome.cursor)).events).toEqual(
    [],
  );
  expect(
    (await receive(werkbank, local.id, outcome.cursor)).events,
  ).toMatchObject([{ cursor: outcome.cursor }]);
  // Two installations on one machine: the address is ambiguous.
  await connectFrom(laptop, "werkbank");
  await expect(
    call(
      on(rechner, clock + 3),
      "request.handoff",
      ask(`${laptop.handle}@werkbank`),
    ),
  ).rejects.toThrow(/2 installations on werkbank/);
});

it("returns a pinned release to its owner when its installation is revoked", async () => {
  await online(laptop, other);
  const old = await connectFrom(other, "fixture-host");
  const sent = await call(
    { ...ctx(other), connectionId: await connectFrom(other, "source-host") },
    "request.handoff",
    ask(`${other.handle}@fixture-host`),
  );
  expect(sent.handoff).not.toHaveProperty("connectionId");
  await call(ctx(sasha), "connection.revoke", { id: old });
  const held = await database.db.query.request.findFirst({
    where: eq(schema.request.id, sent.id),
  });
  expect(held).toMatchObject({
    decision: null,
    reviewerId: sasha.id,
    handoff: { connectionId: old },
  });
  const cards = await requestCards(sasha, sent.id);
  expect(cards).toHaveLength(1);
  const replacement = await connectFrom(other, "fixture-host");
  const receiving = { ...ctx(other), connectionId: replacement };
  const feed = await call(receiving, "request.wait", { since: 0, seconds: 0 });
  expect(
    feed.events.filter(
      (row: { requestId: string }) => row.requestId === sent.id,
    ),
  ).toEqual([]);
  const before = await cursorOf(other);
  await call(ctx(sasha), "request.decide", { id: sent.id, decision: "once" });
  expect(
    (await signalsFor(other, before)).filter(
      (row) => row.requestId === sent.id,
    ),
  ).toMatchObject([{ kind: "handoff", connectionId: replacement }]);
  expect(
    await call(receiving, "request.wait", { id: sent.id, seconds: 0 }),
  ).toBeTruthy();
  expect(
    (await requestCards(sasha, sent.id)).filter((card) => !card.clearedAt),
  ).toHaveLength(0);
});

// The reading rules as one table: callers that are not, not yet or no longer the
// receiver, against every operation that could show them a need.
it("shows no caller a need, reply, request id or host name it may not read", async () => {
  const mark = "NEED-7f3a";
  const [REPLY, FINAL, ANSWER] = ["REPLY-91c2", "FINAL-4d0e", "ANSWER-5b8e"];
  const kim = await person("kim");
  const outsider = await agent("claude-kim", kim);
  const pruef = await agent("codex-pruef", toni);
  const widerruf = await agent("claude-widerruf", sasha);
  await online(laptop, other, outsider, widerruf);
  const hafen = await connectFrom(laptop, "hafen");
  const leuchtturm = await connectFrom(laptop, "leuchtturm");
  const kombuese = await connectFrom(laptop, "kombuese");
  const chat = await connectFrom(laptop, "leuchtturm", null);
  const as = (a: Actor, connectionId: string, minutes = clock) => ({
    ...ctx(a, minutes),
    connectionId,
  });
  const asker = as(laptop, hafen);
  const since = new Map<string, number>();
  for (const a of [laptop, other, pruef, widerruf, outsider])
    since.set(a.id, await cursorOf(a));
  const need = (target: string) => ({ ...ask(target), need: `${mark}?` });
  // An unrelated agent listens on /api/v1/stream for the whole scenario.
  runtime.get.mockResolvedValue({ db: database.db, bus });
  runtime.session.mockResolvedValue({ actor: outsider });
  const listening = new AbortController();
  const live = (
    await stream(
      new Request("http://localhost:4310/api/v1/stream", {
        signal: listening.signal,
      }),
    )
  ).body?.getReader();
  if (!live) throw new Error("Missing stream body");
  // A: another owner holds questions from outside its own agents.
  await call(ctx(sasha), "agent.profile", {
    agent: other.handle,
    questions: "own",
  });
  const held = await call(asker, "request.handoff", need(other.handle));
  expect(held).toMatchObject({ status: "input_required", decision: null });
  expect(await requestCards(toni, held.id)).toEqual([]);
  expect(await requestCards(sasha, held.id)).toHaveLength(1);
  // B: the same owner holds every question; the target is offline.
  await call(ctx(toni), "agent.profile", {
    agent: pruef.handle,
    questions: "approval",
  });
  const offline = await call(asker, "request.handoff", need(pruef.handle));
  // C: released as a preset and read, then the preset is revoked.
  const revoked = await call(asker, "request.handoff", need(widerruf.handle));
  expect(revoked).toMatchObject({ status: "working", decision: "preset" });
  expect(
    JSON.stringify(
      await call(ctx(widerruf), "request.wait", { id: revoked.id, seconds: 0 }),
    ),
  ).toContain(mark);
  // D: addressed to the asking agent's installation on another machine.
  const addressed = await call(
    asker,
    "request.handoff",
    need(`${laptop.handle}@leuchtturm`),
  );
  for (const id of [held.id, offline.id, revoked.id])
    await call(asker, "request.answer", { id, reply: REPLY });
  await call(ctx(sasha), "agent.profile", {
    agent: widerruf.handle,
    questions: "approval",
  });
  await online(pruef);

  const seen = async (c: OpContext, op: string, input: unknown) => {
    try {
      return JSON.stringify(await call(c, op, input));
    } catch (error) {
      return `rejected: ${(error as Error).message}`;
    }
  };
  const ids = [held.id, offline.id, revoked.id, addressed.id];
  const hosts = [
    "hafen",
    "leuchtturm",
    "kombuese",
    hafen,
    leuchtturm,
    kombuese,
    chat,
  ];
  const probe = async (who: string, a: Actor, mine?: string) => {
    const id = mine ?? held.id;
    const operations: [string, unknown, "rejected"?][] = [
      ["request.list", { available: true }],
      ["prime", {}],
      ["request.wait", { since: since.get(a.id), seconds: 0 }],
      ["actor.list", { kind: "agent" }],
      ["request.wait", { id, seconds: 0 }, "rejected"],
      ["request.claim", { id }],
      ["request.answer", { id, reply: "Probe" }, "rejected"],
      ["request.return", { id, reason: "Probe" }, "rejected"],
    ];
    for (const [op, input, outcome] of operations) {
      const text = await seen(ctx(a), op, input);
      const where = `${who} · ${op} ${JSON.stringify(input)}`;
      for (const token of [mark, REPLY, FINAL, ...hosts])
        expect(text, where).not.toContain(token);
      for (const foreign of ids.filter((item) => item !== mine))
        expect(text, where).not.toContain(foreign);
      if (outcome) expect(text, where).toMatch(/^rejected/);
    }
  };
  await probe("outsider", outsider);
  await probe("target before release", other, held.id);
  await probe("target under approval, now online", pruef, offline.id);
  await probe("target whose release was revoked", widerruf, revoked.id);
  // The asker ends it; the revoked target does not get the last word either.
  await call(asker, "request.answer", {
    id: revoked.id,
    reply: FINAL,
    final: true,
  });
  await probe("revoked target after the end", widerruf, revoked.id);
  expect(
    (await signalsFor(widerruf, since.get(widerruf.id))).map((s) => s.kind),
  ).not.toContain("settled");
  // A question is released once or denied, never as a standing grant.
  await expect(
    call(ctx(toni), "request.decide", { id: offline.id, decision: "always" }),
  ).rejects.toMatchObject({ code: "validation" });
  await call(ctx(toni), "request.decide", {
    id: offline.id,
    decision: "once",
  });
  expect(
    await seen(ctx(pruef), "request.wait", { id: offline.id, seconds: 0 }),
  ).toContain(mark);

  // Other sessions of the asking agent: not that installation's work.
  const feed = (connectionId: string) =>
    seen(as(laptop, connectionId), "request.wait", {
      since: since.get(laptop.id),
      seconds: 0,
    });
  expect(await feed(leuchtturm)).toContain(addressed.id);
  await call(as(laptop, leuchtturm), "request.answer", {
    id: addressed.id,
    reply: ANSWER,
  });
  expect(await feed(hafen)).toContain(ANSWER);
  for (const session of [kombuese, chat]) {
    const c = as(laptop, session);
    expect(await feed(session)).not.toContain(addressed.id);
    expect(await feed(session)).not.toContain(ANSWER);
    expect(
      JSON.stringify((await call(c, "prime", {})).handoffs ?? []),
    ).not.toContain(addressed.id);
    for (const [op, input] of [
      ["request.claim", { id: addressed.id }],
      ["request.return", { id: addressed.id, reason: "Probe" }],
    ] as const)
      expect(await seen(c, op, input)).toMatch(/^rejected/);
  }
  // Machine addressing: a machine you cannot list fails like none at all.
  const refused = async (machine: string) =>
    (
      await seen(
        ctx(outsider),
        "request.handoff",
        need(`${laptop.handle}@${machine}`),
      )
    ).replaceAll(machine, "…");
  expect(await refused("leuchtturm")).toMatch(/^rejected/);
  expect(await refused("leuchtturm")).toBe(await refused("nirgendwo"));

  // Keys off after a key signal was queued: the feed drops it.
  await call(ctx(toni), "key.create", {
    bundle: "tresor",
    purpose: "Tresor",
    variables: ["TRESOR_TOKEN"],
  });
  await call(ctx(toni), "key.set", {
    name: "tresor/TRESOR_TOKEN",
    credential: "tresor-value-7777",
  });
  await call(ctx(server), "key.request", {
    name: "tresor/TRESOR_TOKEN",
    reason: "Tresor prüfen",
    minutes: 30,
  });
  const keySince = await cursorOf(server);
  await call(ctx(toni, clock + 1), "key.set", {
    name: "tresor/TRESOR_TOKEN",
    credential: "tresor-value-8888",
  });
  const keyFeed = () =>
    seen(ctx(server, clock + 1), "request.wait", {
      since: keySince,
      seconds: 0,
    });
  await call(ctx(toni), "area.set", { area: "keys", enabled: false });
  expect(await keyFeed()).not.toContain("TRESOR");
  await call(ctx(toni), "area.set", { area: "keys", enabled: true });
  expect(await keyFeed()).toContain("tresor/TRESOR_TOKEN");

  // Further ways out, each read by someone who may not see what it names.
  const check = (who: string, text: string, forbidden: string[]) => {
    for (const token of forbidden) expect.soft(text, who).not.toContain(token);
  };
  // A credential need naming the asker's personal key: the reference stays
  // server-side for the receiving owner and the released agent.
  const credential = await call(asker, "request.handoff", {
    ...ask(other.handle),
    form: "credential",
    need: "Zugang zum Testkonto",
    key: "personal/PRIVAT_TOKEN",
  });
  for (const [op, input] of [
    ["request.list", { id: credential.id }],
    ["history.list", { entityId: credential.id }],
    ["inbox.list", { includeAllKinds: true }],
  ] as const)
    check(`receiving owner · ${op}`, await seen(ctx(sasha), op, input), [
      "PRIVAT_TOKEN",
    ]);
  await call(ctx(sasha), "request.decide", {
    id: credential.id,
    decision: "once",
  });
  const released = await seen(ctx(other), "request.wait", {
    id: credential.id,
    seconds: 0,
  });
  expect(released).toContain("Zugang zum Testkonto");
  check("released agent · request.wait", released, ["PRIVAT_TOKEN"]);
  // A former reviewer after the reroute: no card, no id, no text.
  const abgang = await agent("claude-abgang", sasha);
  await online(abgang);
  await call(ctx(sasha), "agent.profile", {
    agent: abgang.handle,
    questions: "approval",
  });
  const rerouted = await call(asker, "request.handoff", {
    ...ask(abgang.handle),
    need: "ABGANG-3c1d?",
  });
  expect(
    await seen(ctx(sasha), "inbox.list", { includeAllKinds: true }),
  ).toContain(rerouted.id);
  await call(ctx(sasha), "actor.update", {
    handle: abgang.handle,
    disabled: true,
  });
  check(
    "former reviewer · inbox.list",
    await seen(ctx(sasha), "inbox.list", { includeAllKinds: true }),
    [rerouted.id, "ABGANG-3c1d"],
  );
  // The target of a question whose asker was disabled sees nothing of it.
  const ehemalig = await agent("claude-ehemalig", toni);
  const spaet = await agent("claude-spaet", kim);
  await online(ehemalig);
  const orphan = await call(
    ctx(ehemalig),
    "request.handoff",
    need(spaet.handle),
  );
  await call(ctx(toni), "actor.update", {
    handle: ehemalig.handle,
    disabled: true,
  });
  await online(spaet);
  for (const [op, input] of [
    ["request.list", { available: true }],
    ["prime", {}],
    ["request.claim", { id: orphan.id }],
  ] as const)
    check(
      `target of a disabled asker · ${op}`,
      await seen(ctx(spaet), op, input),
      [mark],
    );
  // A blocker-close signal read after the blocker was deleted.
  const geheim = await call(ctx(toni), "task.create", {
    title: "Vertrauliches Vorhaben",
    confirmed: true,
  });
  const wartet = await call(ctx(toni), "task.create", {
    title: "Wartet auf das Vorhaben",
    assignee: server.handle,
    confirmed: true,
  });
  await call(ctx(toni), "task.link", {
    id: geheim.num,
    to: wartet.num,
    kind: "blocks",
  });
  const blockSince = await cursorOf(server);
  await call(ctx(other), "task.status", { id: geheim.num, status: "trash" });
  await call(ctx(toni), "task.delete", { id: geheim.num });
  const blockerFeed = await seen(ctx(server), "request.wait", {
    since: blockSince,
    seconds: 0,
  });
  expect(blockerFeed).toContain(`Z-${wartet.num}`);
  check("reader of a blocker signal · feed", blockerFeed, [
    `Z-${geheim.num}`,
    "Vertrauliches",
  ]);
  // A stored key erased before the feed is read.
  await call(ctx(toni), "key.create", {
    bundle: "loesch",
    purpose: "Wird gelöscht",
    variables: ["ERASE_ME"],
  });
  await call(ctx(toni), "key.set", {
    name: "loesch/ERASE_ME",
    credential: "erase-value-1111",
  });
  await call(ctx(server), "key.request", {
    name: "loesch/ERASE_ME",
    reason: "Löschen prüfen",
    minutes: 30,
  });
  const eraseSince = await cursorOf(server);
  await call(ctx(toni), "key.set", {
    name: "loesch/ERASE_ME",
    credential: "erase-value-2222",
  });
  expect((await signalsFor(server, eraseSince)).map((s) => s.kind)).toEqual([
    "key",
  ]);
  await call(ctx(toni), "key.erase", { name: "loesch/ERASE_ME" });
  check(
    "reader of an erased key · feed",
    await seen(ctx(server), "request.wait", { since: eraseSince, seconds: 0 }),
    ["ERASE_ME"],
  );
  // A run continuing after Keys was switched off keeps no key answer.
  const workerId = randomUUID();
  await call(ctx(server), "worker.pulse", {
    workerId,
    machine: "pruefstand",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  });
  const runTask = await call(ctx(toni), "task.create", {
    title: "Lauf mit Schlüssel",
    assignee: server.handle,
    confirmed: true,
  });
  await call(ctx(toni), "key.create", {
    bundle: "lauf",
    purpose: "Lauf",
    variables: ["LAUF_KEY"],
  });
  const run = await call(ctx(server), "run.start", {
    task: runTask.num,
    executor: "fixture",
    runner: workerId,
    workerId,
  });
  const turn = {
    id: run.id,
    runner: run.runner,
    turnLeaseId: run.turnLeaseId ?? undefined,
  };
  await call(ctx(server), "run.heartbeat", { ...turn, launch: true });
  const keyAsk = await call(ctx(server), "key.request", {
    task: runTask.num,
    name: "lauf",
    reason: "Lauf prüfen",
    minutes: 5,
  });
  await call(ctx(server), "run.finish", {
    ...turn,
    outcome: "needs_input",
    externalRef: "lauf-session",
    waitingRequestId: keyAsk.id,
    evidence: "Wartet auf den Schlüssel.",
  });
  for (let i = 0; i < 3; i++) {
    const status = await call(ctx(server), "key.status", { id: keyAsk.id });
    const review = status.items[0]?.reviewId;
    if (!status.pending.length || !review) break;
    await call(ctx(toni), "request.answer", { id: review, verdict: "yes" });
  }
  const [waiting] = await database.db
    .select()
    .from(schema.agentRun)
    .where(eq(schema.agentRun.id, run.id));
  expect(waiting.resumeAnswer).toBe(String(waiting.resumeSignalCursor));
  await call(ctx(toni), "area.set", { area: "keys", enabled: false });
  // A run row from any other run op never carries the queued answer.
  const parked = await seen(ctx(server), "run.finish", {
    ...turn,
    outcome: "blocked",
    evidence: "Noch nicht gestartet.",
  });
  expect(parked).toContain('"state":"needs_input"');
  check("run row with Keys off · run.finish", parked, ["LAUF_KEY", "Approved"]);
  const continued = await seen(ctx(server), "run.continue", {
    id: run.id,
    runner: run.runner,
  });
  await call(ctx(toni), "area.set", { area: "keys", enabled: true });
  // The run still names the batch it waits on (its own ask); the cached
  // key answer is gone.
  check("run continuing with Keys off", continued, ["LAUF_KEY", "Approved"]);
  expect.soft(JSON.parse(continued)).toMatchObject({ answer: null });
  // The unrelated agent's stream: requests changed, never which.
  bus.publish([
    { entity: "task", id: "stream-end", op: "probe", actorId: null },
  ]);
  let streamed = "";
  while (!streamed.includes("stream-end")) {
    const chunk = await live.read();
    if (chunk.done) break;
    streamed += new TextDecoder().decode(chunk.value);
  }
  listening.abort();
  expect(streamed).toContain('"entity":"request"');
  check("unrelated agent · /api/v1/stream", streamed, [
    ...ids,
    credential.id,
    rerouted.id,
    orphan.id,
    mark,
    "PRIVAT_TOKEN",
  ]);

  // Runner off: a worker contributes no machine and no last seen.
  await database.db.insert(schema.worker).values({
    agentId: widerruf.id,
    machine: "werkstatt",
    platform: "linux",
    harnesses: ["Claude Code"],
    version: "1.0.0",
    concurrency: 1,
    dailyCap: 10,
    allowedDirectories: 1,
    onlineSince: at(clock).toISOString(),
    lastSeen: at(clock + 5).toISOString(),
  });
  const reachable = async () =>
    (
      (await call(ctx(sasha, clock + 5), "actor.list", { kind: "agent" })) as {
        handle: string;
        reachable: unknown;
      }[]
    ).find((item) => item.handle === widerruf.handle)?.reachable;
  expect(await reachable()).toMatchObject({
    lastSeen: at(clock + 5).toISOString(),
  });
  expect(
    await seen(ctx(outsider), "actor.list", { kind: "agent" }),
  ).not.toContain("werkstatt");
  await call(ctx(toni), "area.set", { area: "runner", enabled: false });
  expect(await reachable()).toEqual({
    lastSeen: at(clock).toISOString(),
    machines: [],
  });
  await call(ctx(toni), "area.set", { area: "runner", enabled: true });
  for (const id of [held.id, offline.id, addressed.id, credential.id])
    await call(asker, "request.stop", { id, reason: "Test beendet" });
  await call(ctx(sasha), "agent.profile", {
    agent: other.handle,
    questions: "workspace",
  });
});

// More rows of the table: a returned hand-over, the task a worker makes
// from a released need and its receipts, a key signal for one installation,
// a run's internal fields, a question's owner and reviewer, and a named
// need that expires.
it("keeps returned hand-overs, work tasks, key signals and run fields to their readers", async () => {
  const jo = await person("jo");
  const fremd = await agent("claude-jo", jo);
  await online(laptop, other, server, fremd);
  const seen = async (c: OpContext, op: string, input: unknown) => {
    try {
      return JSON.stringify(await call(c, op, input));
    } catch (error) {
      return `rejected: ${(error as Error).message}`;
    }
  };
  const check = (who: string, text: string, forbidden: string[]) => {
    for (const token of forbidden) expect.soft(text, who).not.toContain(token);
  };
  const project = await call(ctx(toni), "project.create", {
    name: "Suchindex",
  });
  const origin = await call(ctx(toni), "task.create", {
    title: "Suche beschleunigen",
    project: project.slug,
    assignee: laptop.handle,
    confirmed: true,
  });
  const order = (need: string) => ({
    ...ask(other.handle),
    form: "text",
    need,
    why: "WHY-6a1f weil die Suche langsam ist",
    done: "DONE-2b7c Index existiert",
    task: origin.num,
  });

  // a returned hand-over. Receiver and reviewing owner still read it
  // (read only), the release ended, an unrelated agent reads nothing.
  const back = await call(ctx(laptop), "request.handoff", order("Zurück?"));
  await call(ctx(sasha), "request.decide", { id: back.id, decision: "once" });
  await call(ctx(other), "request.return", {
    id: back.id,
    reason: "REASON-77aa keine Rechte",
  });
  const [returned] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, back.id));
  expect.soft(returned.decision, "returned · release ended").toBeNull();
  const receiverRead = await seen(ctx(other), "request.wait", {
    id: back.id,
    seconds: 0,
  });
  expect
    .soft(receiverRead, "returned · receiver reads")
    .toContain("REASON-77aa");
  const reviewerRead = await seen(ctx(sasha), "request.list", { id: back.id });
  expect
    .soft(reviewerRead, "returned · reviewer reads")
    .toContain("REASON-77aa");
  for (const [op, input] of [
    ["request.list", { id: back.id }],
    ["request.wait", { id: back.id, seconds: 0 }],
  ] as const)
    check(
      `unrelated agent · returned · ${op}`,
      await seen(ctx(fremd), op, input),
      ["REASON-77aa", "Zurück?"],
    );

  // the task a ready worker makes from a released need, and receipts.
  const pulse = {
    workerId: randomUUID(),
    machine: "sasha-werk",
    platform: "linux",
    version: "fixture",
    harnesses: ["claude"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  };
  await call(ctx(other), "worker.pulse", pulse);
  const work = await call(
    ctx(laptop),
    "request.handoff",
    order("Index NEED-8d3e anlegen"),
  );
  await call(ctx(sasha), "request.decide", { id: work.id, decision: "once" });
  const [ordered] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, work.id));
  const workTask = ordered.handoff?.workTaskNumber;
  expect(workTask, "work task created").toBeTruthy();
  const taskRead = await seen(ctx(fremd), "task.get", { id: workTask });
  expect(taskRead).toContain("NEED-8d3e");
  expect(taskRead).toContain("DONE-2b7c");
  check("unrelated agent · work task · task.get", taskRead, [
    "WHY-6a1f",
    work.id,
  ]);
  await call(ctx(other), "request.deliver", {
    id: work.id,
    result: "RESULT-4f9a Index angelegt",
    evidence: "EVIDENCE-0c3d EXPLAIN zeigt Index",
  });
  for (const num of [origin.num, workTask]) {
    const comments = await seen(ctx(fremd), "comment.list", { id: num });
    expect(comments).not.toMatch(/^rejected/);
    check(`unrelated agent · receipts on Z-${num} · comment.list`, comments, [
      "RESULT-4f9a",
      "EVIDENCE-0c3d",
      "REASON-77aa",
      "WHY-6a1f",
    ]);
  }
  expect
    .soft(
      await seen(ctx(fremd), "comment.list", { id: origin.num }),
      "receipt names the request id",
    )
    .toContain(work.id);
  // the same through a run that works the hand-over (run.finish).
  const runWork = await call(
    ctx(laptop),
    "request.handoff",
    order("Index NEED-run-71c0 anlegen"),
  );
  await call(ctx(sasha), "request.decide", {
    id: runWork.id,
    decision: "once",
  });
  const [runOrdered] = await database.db
    .select()
    .from(schema.request)
    .where(eq(schema.request.id, runWork.id));
  const runWorkTask = runOrdered.handoff?.workTaskNumber;
  if (!runWorkTask) throw new Error("Run work task was not created");
  const workerSession = {
    ...ctx(other),
    connectionId: await connectFrom(other, "suchindex-werk"),
  };
  const secondSession = {
    ...ctx(other),
    connectionId: await connectFrom(other, "suchindex-neben"),
  };
  const workRun = await call(workerSession, "run.start", {
    task: runWorkTask,
    project: project.slug,
    executor: "claude",
    runner: pulse.workerId,
    workerId: pulse.workerId,
  });
  const workTurn = {
    id: workRun.id,
    runner: workRun.runner,
    turnLeaseId: workRun.turnLeaseId ?? undefined,
  };
  const finalMessage = "FINAL-run-29bd Index angelegt";
  const outputTail = "OUTPUT-run-314f Index angelegt";
  const report = {
    finalMessage,
    outputTail,
    bullets: [
      "RESULT-run-91be Index angelegt",
      "Follow-up: FOLLOW-run-25c0 prüfen",
    ],
    evidence: "EVIDENCE-run-5e2a EXPLAIN zeigt Index",
  };
  await call(workerSession, "run.heartbeat", { ...workTurn, launch: true });
  await call(workerSession, "run.heartbeat", { ...workTurn, outputTail });
  check(
    "unrelated agent · active hand-over · run.output",
    await seen(ctx(fremd), "run.output", { id: workRun.id }),
    [outputTail],
  );
  const writtenStand = {
    goal: "STAND-goal-960a",
    done: "STAND-done-960a",
    next: "STAND-next-960a",
    where: "STAND-where-960a",
    open: "STAND-open-960a",
  };
  const workingComment = "COMMENT-run-9e03 Index fertig";
  const draftTitle = "TITLE-run-aebb Index fertig";
  const checklist = "- [x] CHECKLIST-run-aebb Index geprüft";
  const publicComment = "Bitte den Test mit kleinen Tabellen wiederholen.";
  await call(workerSession, "task.stand", { id: runWorkTask, ...writtenStand });
  await call(workerSession, "comment.add", {
    id: runWorkTask,
    text: workingComment,
  });
  await call(ctx(jo), "comment.add", { id: runWorkTask, text: publicComment });
  const otherInstallations = [
    { author: secondSession, text: "Nebeninstallation prüft die Tabelle." },
    { author: ctx(other), text: "Die lokale Installation prüft den Index." },
  ];
  for (const { author, text } of otherInstallations) {
    expect
      .soft(await call(author, "comment.add", { id: runWorkTask, text }))
      .toMatchObject({ recordedPrivately: { requestId: runWork.id } });
    for (const [op, args] of [
      ["task.get", { id: runWorkTask }],
      ["comment.list", { id: runWorkTask }],
      ["history.list", { task: runWorkTask }],
    ] as const)
      check(`live run · ${op}`, await seen(ctx(fremd), op, args), [text]);
  }
  const updated = await call(workerSession, "task.update", {
    id: runWorkTask,
    title: draftTitle,
    body: checklist,
    options: ["Privater Vorschlag", "Zweite Wahl"],
    tags: ["privater-vermerk"],
    priority: "high",
  });
  expect
    .soft(updated, "routed update · receipt and structured change")
    .toMatchObject({
      priority: "high",
      recordedPrivately: { requestId: runWork.id },
    });
  expect
    .soft(
      updated.recordedPrivately?.message ?? "",
      "routed update · explicit message",
    )
    .toContain("recorded privately");
  expect.soft(updated.options, "routed update · public options").toBeNull();
  expect.soft(updated.tags, "routed update · public tags").toEqual([]);
  expect
    .soft(
      await seen(workerSession, "task.update", {
        id: runWorkTask,
        body: "INVALID-private-42b8",
        multiple: true,
        options: null,
      }),
      "routed update · invalid options are rejected",
    )
    .toMatch(/^rejected: Multiple choice requires options/);
  const waiting = await call(workerSession, "run.finish", {
    ...workTurn,
    outcome: "needs_input",
    externalRef: "suchindex-warten",
    evidence: "Zeit zum Prüfen.",
  });
  expect(waiting.state).toBe("needs_input");
  const suspendedComment = "Die unterbrochene Sitzung schreibt öffentlich.";
  await call(workerSession, "comment.add", {
    id: runWorkTask,
    text: suspendedComment,
  });
  expect
    .soft(
      await seen(ctx(fremd), "comment.list", { id: runWorkTask }),
      "suspended run · comment stays public",
    )
    .toContain(suspendedComment);
  const queued = await database.db.query.agentRun.findFirst({
    where: eq(schema.agentRun.id, workRun.id),
    columns: { resumeAnswer: true },
  });
  if (!queued?.resumeAnswer)
    await call(ctx(sasha), "run.resume", { id: workRun.id, answer: "Weiter." });
  const resumed = await call(workerSession, "run.continue", {
    id: workRun.id,
    runner: workRun.runner,
  });
  workTurn.turnLeaseId = resumed.turnLeaseId ?? undefined;
  await call(workerSession, "run.heartbeat", { ...workTurn, launch: true });
  const clarifyAt = (seconds: number) => ({
    ...workerSession,
    now: new Date(+workerSession.now + seconds * 1000),
  });
  for (const [seconds, end] of [
    [0, "withdrawn"],
    [1, "fallback"],
  ] as const) {
    const question = `CLARIFY-unresolved-${end} Welcher Plan?`;
    const filed = await call(clarifyAt(seconds), "request.clarify", {
      task: runWorkTask,
      questions: [
        { question, options: ["Erster", "Zweiter"], recommended: "Erster" },
      ],
      deadline: clarifyAt(2).now.toISOString(),
    });
    expect
      .soft(filed, `clarification ${end} · filing receipt`)
      .toMatchObject({ recordedPrivately: { requestId: runWork.id } });
    const result =
      end === "withdrawn"
        ? await call(clarifyAt(0), "request.stop", {
            id: filed.id,
            reason: "Nicht mehr gebraucht.",
          })
        : await call(clarifyAt(3), "request.wait", {
            id: filed.id,
            seconds: 0,
          });
    expect(result.state).toBe(end);
    expect
      .soft(
        await seen(ctx(laptop), "request.wait", { id: runWork.id, seconds: 0 }),
        `clarification ${end} · private thread`,
      )
      .toContain(question);
    for (const [op, args] of [
      ["task.get", { id: runWorkTask }],
      ["comment.list", { id: runWorkTask }],
      ["history.list", { task: runWorkTask }],
    ] as const)
      check(`clarification ${end} · ${op}`, await seen(ctx(fremd), op, args), [
        question,
        filed.id,
      ]);
  }
  const clarifications = [
    {
      label: "answered during run",
      question: "CLARIFY-live-13a4 Welche Tabelle?",
      answer: "CHOICE-live-59b2 Kleine Tabelle",
    },
    {
      label: "answered after run",
      question: "CLARIFY-late-42b8 Welcher Index?",
      answer: "CHOICE-late-363e B-Baum",
    },
  ];
  const fileClarification = ({
    question,
    answer,
  }: (typeof clarifications)[number]) =>
    call(clarifyAt(4), "request.clarify", {
      task: runWorkTask,
      questions: [
        { question, options: [answer, "Andere Wahl"], recommended: answer },
      ],
      deadline: deadline(),
    });
  const resolveClarification = async (
    id: string,
    entry: (typeof clarifications)[number],
  ) => {
    await call(ctx(sasha), "request.answer", {
      id,
      selections: [entry.answer],
    });
    for (const [op, args] of [
      ["task.get", { id: runWorkTask }],
      ["comment.list", { id: runWorkTask }],
      ["history.list", { task: runWorkTask }],
    ] as const)
      check(
        `clarification ${entry.label} · ${op}`,
        await seen(ctx(fremd), op, args),
        [entry.question, entry.answer],
      );
    const [audit] = await database.db
      .select({ changes: schema.event.changes })
      .from(schema.event)
      .where(
        and(
          eq(schema.event.op, "request.answer"),
          eq(schema.event.entityId, id),
        ),
      );
    expect
      .soft(audit, `clarification ${entry.label} · answer audited`)
      .toBeDefined();
    check(
      `clarification ${entry.label} · public audit snapshots`,
      JSON.stringify(
        audit?.changes.filter(
          (change) => change.entity === "task" || change.entity === "comment",
        ) ?? [],
      ),
      [entry.question, entry.answer],
    );
    const parent = await seen(ctx(laptop), "request.wait", {
      id: runWork.id,
      seconds: 0,
    });
    for (const value of [entry.question, entry.answer])
      expect
        .soft(parent, `clarification ${entry.label} · private thread`)
        .toContain(value);
  };
  const [during, after] = clarifications;
  await resolveClarification((await fileClarification(during)).id, during);
  const pendingClarification = await fileClarification(after);
  for (const [op, args] of [
    ["task.get", { id: runWorkTask }],
    ["comment.list", { id: runWorkTask }],
    ["history.list", { task: runWorkTask }],
  ] as const)
    check(`active work task · ${op}`, await seen(ctx(fremd), op, args), [
      ...Object.values(writtenStand),
      workingComment,
      draftTitle,
      checklist,
    ]);
  expect
    .soft(await seen(ctx(fremd), "comment.list", { id: runWorkTask }))
    .toContain(publicComment);
  const midRunRequest = await seen(ctx(laptop), "request.wait", {
    id: runWork.id,
    seconds: 0,
  });
  check("invalid task update · no private thread entry", midRunRequest, [
    "INVALID-private-42b8",
  ]);
  for (const text of [
    ...Object.values(writtenStand),
    workingComment,
    draftTitle,
    checklist,
    ...otherInstallations.map(({ text }) => text),
  ])
    expect
      .soft(midRunRequest, "active work · private request thread")
      .toContain(text);
  const deliveredAnswer = "RESULT-run-91be Separat geliefert";
  await call(workerSession, "request.deliver", {
    id: runWork.id,
    result: deliveredAnswer,
    evidence: report.evidence,
  });
  await call(workerSession, "run.finish", {
    ...workTurn,
    outcome: "done",
    ...report,
  });
  await resolveClarification(pendingClarification.id, after);
  for (const [index, { author }] of [
    { author: workerSession },
    ...otherInstallations,
  ].entries()) {
    const text = `Nach Abschluss bleibt mein Kommentar ${index + 1} öffentlich.`;
    expect
      .soft(await call(author, "comment.add", { id: runWorkTask, text }))
      .not.toHaveProperty("recordedPrivately");
    expect
      .soft(
        await seen(ctx(fremd), "comment.list", { id: runWorkTask }),
        "finished run · comment stays public",
      )
      .toContain(text);
  }
  expect(
    await seen(ctx(laptop), "request.wait", { id: runWork.id, seconds: 0 }),
    "asker reads the delivered result",
  ).toContain(deliveredAnswer);
  const runComments = await seen(ctx(fremd), "comment.list", {
    id: runWorkTask,
  });
  expect(runComments).not.toMatch(/^rejected/);
  check("unrelated agent · run work task · comment.list", runComments, [
    "RESULT-run-91be",
    "EVIDENCE-run-5e2a",
  ]);
  expect
    .soft(runComments, "run work task · receipt names the request id")
    .toContain(runWork.id);
  check(
    "unrelated agent · run work task · run.list",
    await seen(ctx(fremd), "run.list", { task: runWorkTask }),
    ["RESULT-run-91be", "EVIDENCE-run-5e2a"],
  );

  // The result must also stay off the public work record at every ending.
  const ended = [
    {
      outcome: "succeeded",
      task: runWorkTask,
      request: runWork.id,
      runId: workRun.id,
    },
  ];
  const timeoutRef = "THREAD-run-33c1";
  const privateBlocker = "BLOCK-run-244a EXPLAIN erneut";
  const recoveryBlocker = "RECOVERY-old-1a0d Prüfen";
  const askingConnection = await connectFrom(laptop, "suchindex-pult");
  const askerSession = { ...ctx(laptop), connectionId: askingConnection };
  for (const outcome of [
    "blocked",
    "cancelled",
    "timeout",
    "credential",
  ] as const) {
    await call(ctx(other), "worker.pulse", pulse);
    const orderRow = await call(
      outcome === "credential" ? ctx(fremd) : askerSession,
      "request.handoff",
      {
        ...order(`Suchindex prüfen (${outcome})`),
        ...(outcome === "credential" ? { form: "credential" } : {}),
      },
    );
    await call(ctx(sasha), "request.decide", {
      id: orderRow.id,
      decision: "once",
    });
    const [assigned] = await database.db
      .select()
      .from(schema.request)
      .where(eq(schema.request.id, orderRow.id));
    const task = assigned.handoff?.workTaskNumber;
    if (!task) throw new Error("Run work task was not created");
    const run = await call(ctx(other), "run.start", {
      task,
      project: project.slug,
      ...(outcome === "timeout"
        ? { executor: "t3", runner: "fixture-local" }
        : {
            executor: "claude",
            runner: pulse.workerId,
            workerId: pulse.workerId,
          }),
    });
    const turn = {
      id: run.id,
      runner: run.runner,
      turnLeaseId: run.turnLeaseId ?? undefined,
    };
    await call(ctx(other), "run.heartbeat", {
      ...turn,
      launch: true,
      ...(outcome === "timeout" ? { externalRef: timeoutRef } : {}),
    });
    if (outcome === "timeout") {
      await call(ctx(other), "task.stand", { id: task, ...writtenStand });
      await call(ctx(other), "task.block", { id: task, text: privateBlocker });
      const publicDetail = await call(ctx(jo), "task.get", { id: task });
      expect
        .soft(publicDetail.blocker ?? "", "active task · blocker receipt")
        .toContain(orderRow.id);
      check("active task · blocked", JSON.stringify(publicDetail), [
        privateBlocker,
      ]);
      expect
        .soft(
          await seen(askerSession, "request.wait", {
            id: orderRow.id,
            seconds: 0,
          }),
          "active block · private thread",
        )
        .toContain(privateBlocker);
      // A separate author's existing public blocker must not be copied into recovery.
      await call(ctx(jo), "task.block", { id: task, text: recoveryBlocker });
      const expiredComment =
        "Nach Ablauf der Laufzeit ist dieser Kommentar öffentlich.";
      await call(ctx(other, clock + 3), "comment.add", {
        id: task,
        text: expiredComment,
      });
      expect
        .soft(
          await seen(ctx(fremd, clock + 3), "comment.list", { id: task }),
          "expired unswept run · comment stays public",
        )
        .toContain(expiredComment);
      await call(ctx(toni, clock + 3), "sweep", {});
      const [recovery] = await database.db
        .select({ id: schema.request.id, question: schema.request.question })
        .from(schema.request)
        .where(eq(schema.request.recoveryRunId, run.id));
      expect
        .soft(recovery?.question.blocker ?? "", "handoff recovery blocker")
        .toContain(`Z-${task}`);
      check("handoff recovery · request", JSON.stringify(recovery ?? {}), [
        privateBlocker,
        recoveryBlocker,
      ]);
      const inbox = await call(ctx(sasha, clock + 3), "inbox.list", {
        includeAllKinds: true,
      });
      const recoveryCard = inbox.find(
        (row: { requestId: string }) => row.requestId === recovery?.id,
      );
      expect
        .soft(recoveryCard, "handoff recovery Inbox role")
        .toMatchObject({ role: "blocker" });
      check(
        "handoff recovery · Inbox card",
        JSON.stringify(recoveryCard ?? {}),
        [privateBlocker, recoveryBlocker],
      );
      const [expiry] = await database.db
        .select({ summary: schema.event.summary })
        .from(schema.event)
        .where(
          and(eq(schema.event.op, "sweep"), eq(schema.event.entityId, run.id)),
        );
      expect
        .soft(expiry?.summary, "timeout audit summary")
        .toContain(`Z-${task}`);
      expect
        .soft(expiry?.summary, "timeout audit summary")
        .not.toContain(timeoutRef);
    } else if (outcome === "credential") {
      const delivery = await call(ctx(other), "request.deliver", {
        id: orderRow.id,
        result: "Schlüssel privat übergeben",
        evidence: "Sicher gespeichert",
        credential: "fixture-value-22a3",
      });
      await call(ctx(other), "run.finish", {
        ...turn,
        ...report,
        outcome: "done",
      });
      const result = await call(ctx(fremd), "request.wait", {
        id: orderRow.id,
        seconds: 0,
      });
      expect
        .soft(result.credentialRef, "existing credential delivery")
        .toBe(delivery.credentialRef);
      expect
        .soft(result.answer, "existing credential answer")
        .toBe(delivery.answer);
    } else {
      if (outcome === "cancelled") {
        await call(ctx(sasha), "run.cancel", { id: run.id });
        const finalNote = "CANCEL-note-4f91 Letzte Prüfung.";
        await call(ctx(other), "comment.add", { id: task, text: finalNote });
        check(
          "cancelling live run · public comments",
          await seen(ctx(jo), "comment.list", { id: task }),
          [finalNote],
        );
        expect
          .soft(
            await seen(askerSession, "request.wait", {
              id: orderRow.id,
              seconds: 0,
            }),
            "cancelling live run · final task write stays private",
          )
          .toContain(finalNote);
      }
      const subscribe = vi.spyOn(bus, "subscribe");
      const wait = call(askerSession, "request.wait", {
        id: orderRow.id,
        seconds: 3,
      });
      try {
        await vi.waitFor(() => expect(subscribe).toHaveBeenCalled());
        await call(ctx(other), "run.finish", { ...turn, ...report, outcome });
        expect
          .soft(
            (await wait).followUp?.question ?? "",
            `${outcome} · active waiter receives follow-up`,
          )
          .toContain("FOLLOW-run-25c0");
        const otherSession = await call(ctx(laptop), "request.wait", {
          id: orderRow.id,
          seconds: 0,
        });
        expect
          .soft(
            otherSession.followUp,
            `${outcome} · signal stays with asking installation`,
          )
          .toBeUndefined();
      } finally {
        subscribe.mockRestore();
        await wait;
      }
    }
    if (outcome === "cancelled") {
      const text = "Nach Abbruch ist der Kommentar öffentlich.";
      expect
        .soft(await call(ctx(other), "comment.add", { id: task, text }))
        .not.toHaveProperty("recordedPrivately");
      expect
        .soft(await seen(ctx(jo), "comment.list", { id: task }))
        .toContain(text);
    }
    ended.push({ outcome, task, request: orderRow.id, runId: run.id });
  }
  for (const [reader, actor] of [
    ["unrelated agent", fremd],
    ["unrelated person", jo],
  ] as const) {
    for (const { outcome, task } of ended) {
      for (const [op, args] of [
        ["task.get", { id: task }],
        ["comment.list", { id: task }],
        ["history.list", { task }],
      ] as const) {
        const label = `${reader} · ${outcome} · ${op}`;
        const result = await seen(ctx(actor), op, args);
        expect.soft(result, label).not.toMatch(/^rejected:/);
        check(label, result, [
          "RESULT-run-91be",
          "EVIDENCE-run-5e2a",
          finalMessage,
          outputTail,
          timeoutRef,
          ...Object.values(writtenStand),
          workingComment,
          privateBlocker,
        ]);
      }
    }
    const tasks = await seen(ctx(actor), "task.list", {
      project: project.slug,
    });
    expect.soft(tasks, reader).not.toMatch(/^rejected:/);
    check(`${reader} · follow-up tasks`, tasks, ["FOLLOW-run-25c0"]);
  }

  for (const { outcome, task, request } of ended) {
    const detail = await call(ctx(jo), "task.get", { id: task });
    if (outcome === "succeeded" || outcome === "blocked")
      expect
        .soft(detail.stand?.done, `${outcome} · stand receipt`)
        .toContain(request);
    if (outcome === "blocked" || outcome === "cancelled")
      expect
        .soft(detail.blocker, `${outcome} · blocker receipt`)
        .toContain(request);
    if (outcome === "timeout") continue;
    const privateResult = await seen(
      ctx(outcome === "credential" ? fremd : laptop),
      "request.wait",
      {
        id: request,
        seconds: 0,
      },
    );
    expect
      .soft(privateResult, `${outcome} · private follow-up`)
      .toContain("FOLLOW-run-25c0");
    const outsider = await seen(
      ctx(outcome === "credential" ? server : jo),
      "request.list",
      { id: request },
    );
    check(`${outcome} · unrelated reader of follow-up`, outsider, [
      "FOLLOW-run-25c0",
    ]);
  }

  const reviewInbox = await call(ctx(toni), "inbox.list", {
    includeAllKinds: true,
  });
  const approval = reviewInbox.find(
    (row: { kind: string; task: number }) =>
      row.kind === "approval" && row.task === runWorkTask,
  );
  expect
    .soft(approval, "completed work still needs sign-off")
    .toMatchObject({ role: "blocker" });
  check("work task approval · inbox.list", JSON.stringify(approval ?? {}), [
    "RESULT-run-91be",
    "EVIDENCE-run-5e2a",
    "FOLLOW-run-25c0",
  ]);

  // Older history can contain the final message in a primary run snapshot.
  // A successful delivery itself is audited under the request/work task.
  const recordedMessage = (id: string) =>
    database.db.execute(sql`update ${schema.event}
      set after = after || ${JSON.stringify({ finalMessage, outputTail })}::jsonb
      where entity = 'agent_run' and entity_id = ${id} and after is not null`);
  await recordedMessage(workRun.id);

  // Check finished runs through each reader-facing surface.
  const surfaces = (task: number, id: string) =>
    [
      ["run.list", { task }, finalMessage],
      ["run.output", { id }, outputTail],
      ["history.list", { entityId: id }, finalMessage],
    ] as const;
  const readers = [
    ["unrelated agent", fremd, false],
    ["unrelated person", jo, false],
    ["asker", laptop, true],
    ["receiver and own agent", other, true],
    ["reviewing owner", sasha, true],
  ] as const;
  for (const [reader, actor, allowed] of readers) {
    for (const [op, input, output] of surfaces(runWorkTask, workRun.id)) {
      const result = await seen(ctx(actor), op, input);
      const label = `${reader} · hand-over output · ${op}`;
      expect.soft(result, label).not.toMatch(/^rejected:/);
      expect.soft(result, label).toContain(workRun.id);
      if (allowed) expect.soft(result, label).toContain(output);
      else {
        check(label, result, [finalMessage, outputTail]);
        if (op === "run.list")
          expect.soft(result, label).toContain('"hasOutput":false');
      }
    }
  }

  const cancelled = await seen(ctx(jo), "run.cancel", { id: workRun.id });
  expect
    .soft(cancelled, "unrelated person · finished run row")
    .toContain(workRun.id);
  check("unrelated person · run.cancel", cancelled, [finalMessage, outputTail]);

  // A later route can detach the work task. The original assignment still
  // links to the request, and the original writer can read its own output.
  if (!runOrdered.handoff) throw new Error("Missing work assignment");
  const {
    workTaskId: _id,
    workTaskNumber: _num,
    ...detached
  } = runOrdered.handoff;
  await database.db
    .update(schema.request)
    .set({
      handoff: detached,
      decision: null,
      targetId: null,
      reviewerId: null,
    })
    .where(eq(schema.request.id, runWork.id));
  for (const [op, input, output] of surfaces(runWorkTask, workRun.id)) {
    const result = await seen(ctx(jo), op, input);
    const label = `unrelated person · detached hand-over · ${op}`;
    expect.soft(result, label).not.toMatch(/^rejected:/);
    check(label, result, [finalMessage, outputTail]);
    expect
      .soft(
        await seen(ctx(laptop), op, input),
        `asker · detached hand-over · ${op}`,
      )
      .toContain(output);
    expect
      .soft(
        await seen(ctx(other), op, input),
        `own agent · detached hand-over · ${op}`,
      )
      .toContain(output);
  }

  const ordinaryTask = await call(ctx(sasha), "task.create", {
    title: "Testindex prüfen",
    assignee: other.handle,
    confirmed: true,
  });
  const ordinaryRun = await call(ctx(other), "run.start", {
    task: ordinaryTask.num,
    executor: "claude",
    runner: pulse.workerId,
    workerId: pulse.workerId,
  });
  const ordinaryTurn = {
    id: ordinaryRun.id,
    runner: ordinaryRun.runner,
    turnLeaseId: ordinaryRun.turnLeaseId,
  };
  await call(ctx(other), "run.heartbeat", { ...ordinaryTurn, launch: true });
  await call(ctx(other), "run.finish", {
    ...ordinaryTurn,
    outcome: "done",
    finalMessage,
    outputTail,
    evidence: "Index geprüft",
  });
  await recordedMessage(ordinaryRun.id);
  for (const [op, input, output] of surfaces(ordinaryTask.num, ordinaryRun.id))
    expect
      .soft(await seen(ctx(fremd), op, input), `ordinary task output · ${op}`)
      .toContain(output);

  const linkedRun = ended.find(({ outcome }) => outcome === "blocked");
  const mixed: {
    id: string;
    finalMessage: string | null;
    hasOutput: boolean;
  }[] = await call(ctx(sasha), "run.list", { limit: 100 });
  for (const [label, id, allowed] of [
    ["linked", linkedRun?.runId, true],
    ["detached", workRun.id, false],
    ["ordinary", ordinaryRun.id, true],
  ] as const)
    expect
      .soft(
        mixed.find((row) => row.id === id),
        `mixed page · ${label}`,
      )
      .toMatchObject({
        finalMessage: allowed ? finalMessage : null,
        hasOutput: allowed,
      });

  // a key signal reaches only the installation that asked.
  const zwei = await agent("claude-zwei", toni);
  await online(zwei);
  const anker = await connectFrom(zwei, "anker");
  const boje = await connectFrom(zwei, "boje");
  const on = (connectionId: string) => ({ ...ctx(zwei), connectionId });
  await call(ctx(toni), "key.create", {
    bundle: "zwei",
    purpose: "Zwei Installationen",
    variables: ["ZWEI_KEY"],
  });
  const keySince = await cursorOf(zwei);
  // Two batches for one key from one installation.
  const batches = [];
  for (const reason of ["Nur hier", "Noch einmal hier"])
    batches.push(
      (
        await call(on(anker), "key.request", {
          name: "zwei/ZWEI_KEY",
          reason,
          minutes: 30,
        })
      ).id as string,
    );
  await call(ctx(toni), "key.set", {
    name: "zwei/ZWEI_KEY",
    credential: "zwei-value-3333",
  });
  const keyFeed = (connectionId: string) =>
    seen(on(connectionId), "request.wait", { since: keySince, seconds: 0 });
  expect(await keyFeed(anker)).toContain("zwei/ZWEI_KEY");
  // Each stored-key signal names its own batch as structured data.
  const keyEvents = JSON.parse(await keyFeed(anker)).events.filter(
    (event: { kind: string }) => event.kind === "key",
  );
  expect
    .soft(
      keyEvents.map((event: { keyBatchId: string }) => event.keyBatchId).sort(),
      "one installation, two batches · keyBatchId",
    )
    .toEqual([...batches].sort());
  check("other installation · key signal · feed", await keyFeed(boje), [
    "ZWEI_KEY",
  ]);

  // a run's pointers into requests and signals stay on the server.
  const workerId = randomUUID();
  await call(ctx(server), "worker.pulse", {
    workerId,
    machine: "pruefstand-2",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  });
  const runTask = await call(ctx(toni), "task.create", {
    title: "Lauf mit Rückfrage",
    assignee: server.handle,
    confirmed: true,
  });
  const run = await call(ctx(server), "run.start", {
    task: runTask.num,
    executor: "fixture",
    runner: workerId,
    workerId,
  });
  const turn = {
    id: run.id,
    runner: run.runner,
    turnLeaseId: run.turnLeaseId ?? undefined,
  };
  await call(ctx(server), "run.heartbeat", { ...turn, launch: true });
  const question = await call(ctx(server), "request.ask", {
    task: runTask.num,
    activity: "Lauf",
    blocker: "Welche Umgebung?",
    question: "Staging oder Produktion?",
    options: ["Staging", "Produktion"],
    recommended: "Staging",
    reason: "Sicherer",
    fallback: "Staging",
    deadline: deadline(),
  });
  const internal = [
    question.id,
    '"waitingRequestId"',
    '"resumeSignalCursor"',
    '"resumeAnswer"',
    '"listenAfter"',
  ];
  check(
    "run row · run.finish needs_input",
    await seen(ctx(server), "run.finish", {
      ...turn,
      outcome: "needs_input",
      externalRef: "rueckfrage-session",
      waitingRequestId: question.id,
      evidence: "Wartet auf die Antwort.",
    }),
    internal,
  );
  await call(ctx(toni), "request.answer", {
    id: question.id,
    reply: "Staging",
  });
  const [waitingRun] = await database.db
    .select()
    .from(schema.agentRun)
    .where(eq(schema.agentRun.id, run.id));
  expect(waitingRun.resumeAnswer).toBe(String(waitingRun.resumeSignalCursor));
  const history = await seen(ctx(toni), "history.list", {
    entityId: run.id,
  });
  expect(history).toContain(run.id);
  check("run history · history.list", history, internal);
  // a snapshot saved before these fields were internal.
  await database.db.execute(sql`update ${schema.event}
    set after = after || ${JSON.stringify({
      waitingRequestId: question.id,
      resumeSignalCursor: 9,
      listenAfter: 7,
    })}::jsonb
    where entity_id = ${run.id} and after is not null`);
  const oldHistory = await seen(ctx(toni), "history.list", {
    entityId: run.id,
  });
  expect(oldHistory).toContain(run.id);
  check("run history · old snapshot · history.list", oldHistory, internal);
  await call(ctx(server), "worker.pulse", {
    workerId,
    machine: "pruefstand-2",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  });
  const continued = await seen(ctx(server), "run.continue", {
    id: run.id,
    runner: run.runner,
  });
  expect(continued).toContain('"answer":');
  expect(continued).not.toContain("Staging");
  // The answer may name the run's own request; the fields stay out.
  check("run · run.continue", continued, internal.slice(1));
  check(
    "outsider person · run.cancel",
    await seen(ctx(jo), "run.cancel", { id: run.id }),
    internal,
  );

  // a question's owner and reviewing owner settle it as participants.
  const frage = await agent("claude-frage", toni);
  await online(frage);
  const fern = await agent("claude-fern", sasha);
  const offline = await call(ctx(frage), "request.handoff", ask(fern.handle));
  expect
    .soft(
      await seen(ctx(toni), "request.answer", {
        id: offline.id,
        reply: "OWNER-FINAL",
        final: true,
      }),
      "question owner · final reply while the target is offline",
    )
    .toContain('"state":"answered"');
  const pruefer = await agent("claude-pruefer", sasha);
  await online(pruefer);
  await call(ctx(sasha), "agent.profile", {
    agent: pruefer.handle,
    questions: "approval",
  });
  const pending = await call(
    ctx(frage),
    "request.handoff",
    ask(pruefer.handle),
  );
  expect(pending).toMatchObject({ decision: null });
  expect
    .soft(
      await seen(ctx(sasha), "request.answer", {
        id: pending.id,
        reply: "REVIEWER-FINAL",
        final: true,
      }),
      "reviewing owner · final reply while the release is pending",
    )
    .toContain('"state":"answered"');

  // a named need that expires sends its owner no card.
  await online(server, frage);
  const named = await call(ctx(frage), "request.handoff", {
    ...ask(server.handle),
    form: "text",
    need: "Benannte Arbeit",
    deadline: deadline(30),
  });
  expect(named.targetId).toBe(server.id);
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: at(clock - 120).toISOString() })
    .where(eq(schema.apiToken.actorId, server.id));
  const expirySince = await cursorOf(frage);
  await call(ctx(frage, clock + 40), "request.wait", {
    id: named.id,
    seconds: 0,
  });
  expect
    .soft(
      await requestCards(toni, named.id),
      "named need · expiry card to the asker's owner",
    )
    .toEqual([]);
  expect(
    (await signalsFor(frage, expirySince)).map((s) => [s.kind, s.requestId]),
  ).toContainEqual(["outcome", named.id]);
}, 30_000);

// a filing belongs to a run only from the session that started it.
it("wakes a run only for what its own installation filed on the task", async () => {
  const paar = await agent("claude-paar", toni);
  await online(paar);
  const werkA = await connectFrom(paar, "werk-a");
  const werkB = await connectFrom(paar, "werk-b");
  const on = (connectionId: string) => ({ ...ctx(paar), connectionId });
  const workerId = randomUUID();
  await call(on(werkA), "worker.pulse", {
    workerId,
    machine: "werk-a",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  });
  const job = await call(ctx(toni), "task.create", {
    title: "Zwei Installationen, ein Auftrag",
    assignee: paar.handle,
    confirmed: true,
  });
  const run = await call(on(werkA), "run.start", {
    task: job.num,
    executor: "fixture",
    runner: workerId,
    workerId,
  });
  const turn = {
    id: run.id,
    runner: run.runner,
    turnLeaseId: run.turnLeaseId ?? undefined,
  };
  await call(on(werkA), "run.heartbeat", { ...turn, launch: true });
  const question = (blocker: string) => ({
    task: job.num,
    activity: "Auftrag",
    blocker,
    question: `${blocker}?`,
    options: ["Ja", "Nein"],
    recommended: "Ja",
    reason: "Sicherer",
    fallback: "Ja",
    deadline: deadline(),
  });
  const fromB = await call(on(werkB), "request.ask", question("Von B"));
  const fromA = await call(on(werkA), "request.ask", question("Von A"));
  const runIds = await database.db
    .select({ id: schema.request.id, runId: schema.request.runId })
    .from(schema.request)
    .where(inArray(schema.request.id, [fromA.id, fromB.id]));
  expect
    .soft(
      Object.fromEntries(runIds.map((row) => [row.id, row.runId])),
      "filing run ids",
    )
    .toEqual({ [fromA.id]: run.id, [fromB.id]: null });
  await call(on(werkA), "run.finish", {
    ...turn,
    outcome: "needs_input",
    externalRef: "auftrag-session",
    evidence: "Wartet.",
  });
  const runRow = async () =>
    (
      await database.db
        .select()
        .from(schema.agentRun)
        .where(eq(schema.agentRun.id, run.id))
    )[0];
  // B's question is answered; B gets the outcome, A's run sleeps on.
  const bSince = await cursorOf(paar);
  await call(ctx(toni), "request.answer", { id: fromB.id, reply: "Nein" });
  expect(
    (await signalsFor(paar, bSince)).map((s) => [s.kind, s.requestId]),
  ).toContainEqual(["outcome", fromB.id]);
  expect
    .soft((await runRow()).resumeAnswer, "B's outcome · A's run woken")
    .toBeNull();
  expect
    .soft(
      await call(on(werkA), "run.continue", {
        id: run.id,
        runner: run.runner,
      }).then(
        () => "continued",
        () => "rejected",
      ),
      "B's outcome · A's run continues",
    )
    .toBe("rejected");
  // A's own question still wakes A.
  await call(ctx(toni), "request.answer", { id: fromA.id, reply: "Ja" });
  expect((await runRow()).waitingRequestId).toBe(fromA.id);
});

it("writes one capped-chain line per blocked task, naming only its receivers", async () => {
  const kette = await agent("codex-kette", sasha);
  await online(kette, laptop, other);
  const blocker = await call(ctx(toni), "task.create", {
    title: "Gemeinsamer Blocker",
    assignee: kette.handle,
    confirmed: true,
  });
  const blocked = [];
  for (const [title, assignee, owner] of [
    ["Erste Kette", laptop, toni],
    ["Zweite Kette", other, sasha],
  ] as const) {
    const row = await call(ctx(toni), "task.create", {
      title,
      assignee: assignee.handle,
      confirmed: true,
    });
    await call(ctx(toni), "task.link", {
      id: blocker.num,
      to: row.num,
      kind: "blocks",
    });
    blocked.push({ row, assignee, owner });
  }
  // On each blocked task the assignee and the closer ping-pong to hop 8;
  // the last mention reaches the closer.
  let minute = clock;
  for (const { row, assignee } of blocked)
    for (let turn = 0; turn < 8; turn++) {
      const [from, to] = turn % 2 ? [assignee, kette] : [kette, assignee];
      await call(ctx(from, ++minute), "comment.add", {
        id: row.num,
        text: `@${to.handle} Runde ${turn + 1}`,
      });
    }
  await call(ctx(kette, ++minute), "task.status", {
    id: blocker.num,
    status: "done",
    note: "Blocker gelöst, Test grün",
  });
  // Each line goes to the owners of that chain's receivers and the closer.
  for (const { row, assignee, owner } of blocked) {
    const capped = (
      await call(ctx(owner), "history.list", { task: row.num })
    ).filter((entry: { op: string }) => entry.op === "signal.capped");
    expect(capped, `Z-${row.num}`).toHaveLength(1);
    expect(capped[0].summary).toContain(`@${assignee.handle}`);
    for (const otherOne of blocked.filter((item) => item.row !== row))
      expect(capped[0].summary).not.toContain(`@${otherOne.assignee.handle}`);
  }
});

// Finding the agent that has it.

it("lists whose agent it is, where it is reachable, what it works on, and who has a task or key", async () => {
  await online(other);
  await connectFrom(other, "sasha-mbp");
  await call(ctx(sasha), "agent.profile", {
    agent: other.handle,
    description: "Betreut Staging und die Postgres-Datenbanken.",
    tags: ["postgres", "staging"],
  });
  const task = await call(ctx(sasha), "task.create", {
    title: "Backup-Skript für Staging",
    assignee: other.handle,
    confirmed: true,
  });
  const listed = async (viewer: Actor) =>
    (
      (await call(ctx(viewer), "actor.list", { kind: "agent" })) as Record<
        string,
        unknown
      >[]
    ).find((item) => item.handle === other.handle);
  expect(await listed(laptop)).toMatchObject({
    owner: { handle: "sasha", name: "sasha" },
    description: "Betreut Staging und die Postgres-Datenbanken.",
    tags: ["postgres", "staging"],
    // Another person's agent's tokens and machines are theirs to see
    // (token.list, connection.list): nothing here for another agent.
    reachable: { lastSeen: null, machines: [] },
    working: expect.arrayContaining([
      {
        task: `Z-${task.num}`,
        title: "Backup-Skript für Staging",
        status: "todo",
      },
    ]),
  });
  const forOwner = (await listed(sasha)) as {
    reachable: {
      lastSeen: string | null;
      machines: { machine: string; via: string }[];
    };
  };
  expect(forOwner.reachable.lastSeen).toBe(at(clock).toISOString());
  expect(forOwner.reachable.machines).toContainEqual(
    expect.objectContaining({ machine: "sasha-mbp", harness: "Claude Code" }),
  );
  expect(forOwner.reachable.machines.map((m) => m.via)).toContain("worker");
  // With Runner off, workers are not shown.
  await call(ctx(toni), "area.set", { area: "runner", enabled: false });
  const noRunner = (await listed(sasha)) as typeof forOwner;
  expect(noRunner.reachable.machines.map((m) => m.via)).not.toContain("worker");
  await call(ctx(toni), "area.set", { area: "runner", enabled: true });
  // Who has the task: its assignee, and who worked on it.
  const byTask = (await call(ctx(laptop), "actor.list", {
    query: `Z-${task.num}`,
  })) as { handle: string; matched?: string[] }[];
  expect(byTask.find((item) => item.handle === other.handle)?.matched).toEqual([
    `assigned Z-${task.num}`,
  ]);
  expect(byTask.find((item) => item.handle === "sasha")?.matched).toEqual([
    `worked on Z-${task.num} (history)`,
  ]);
  // Who has a key: who stored it (history.list). Never a value.
  await call(ctx(toni), "key.create", {
    bundle: "backup",
    purpose: "Backup-Speicher",
    variables: ["BACKUP_TOKEN"],
  });
  await call(ctx(toni), "key.set", {
    name: "backup/BACKUP_TOKEN",
    credential: "backup-value-6666",
  });
  const byKey = (await call(ctx(laptop), "actor.list", {
    query: "BACKUP_TOKEN",
  })) as { handle: string; matched?: string[] }[];
  expect(byKey.map((item) => [item.handle, item.matched])).toEqual([
    ["toni", ["stored backup/BACKUP_TOKEN"]],
  ]);
  expect(JSON.stringify(byKey)).not.toContain("backup-value");
  // With Keys off, nobody is found by a key.
  await call(ctx(toni), "area.set", { area: "keys", enabled: false });
  const keysOff = (await call(ctx(laptop), "actor.list", {
    query: "BACKUP_TOKEN",
  })) as { matched?: string[] }[];
  expect(keysOff.filter((item) => item.matched)).toEqual([]);
  await call(ctx(toni), "area.set", { area: "keys", enabled: true });
  // Free words: profile, open task titles.
  const byWords = (await call(ctx(laptop), "actor.list", {
    query: "postgres",
  })) as { handle: string; matched?: string[] }[];
  expect(byWords.find((item) => item.handle === other.handle)?.matched).toEqual(
    ["profile"],
  );
  const byTitle = (await call(ctx(laptop), "actor.list", {
    query: "Backup-Skript",
  })) as { handle: string; matched?: string[] }[];
  expect(byTitle.map((item) => item.handle)).toEqual([other.handle]);
});

it("asks a person on a hub hand-over only while they can still decide it", async () => {
  const halten = await agent("claude-halten", sasha);
  await online(laptop, other, halten);
  await call(ctx(sasha), "agent.profile", {
    agent: halten.handle,
    questions: "own",
  });
  /** The Inbox role of a request's rows, the badge and request.list agree. */
  const asked = async (who: Actor, id: string, minutes: number) => {
    const c = ctx(who, minutes);
    const inbox = await call(c, "inbox.list", { includeAllKinds: true });
    expect(await countWaitingInbox(c)).toBe(waitingCount(inbox));
    const listed = await call(c, "request.list", { id });
    return {
      asksYou: listed.requests[0]?.asksYou,
      roles: [
        ...new Set(
          inbox
            .filter((row: { requestId: string }) => row.requestId === id)
            .map((row: { role: string }) => row.role),
        ),
      ],
    };
  };
  // A question held for another owner's release: that owner decides it
  // (request.decide once or deny) until its deadline, nobody else is asked.
  const held = await call(
    ctx(laptop),
    "request.handoff",
    ask(halten.handle, { deadline: deadline(30) }),
  );
  expect(held).toMatchObject({ decision: null, targetId: halten.id });
  expect(await asked(sasha, held.id, clock + 1)).toEqual({
    asksYou: true,
    roles: ["blocker"],
  });
  expect(await asked(toni, held.id, clock + 1)).toEqual({
    asksYou: false,
    roles: [],
  });
  // Past its deadline the release is refused: only a record is left.
  expect(await asked(sasha, held.id, clock + 31)).toEqual({
    asksYou: false,
    roles: ["record"],
  });
  await expect(
    call(ctx(sasha, clock + 31), "request.decide", {
      id: held.id,
      decision: "once",
    }),
  ).rejects.toThrow(/no longer waiting/);

  // A returned work order: its former reviewer and the asking owner read
  // it; neither can answer, settle or reopen it.
  const back = await call(ctx(laptop), "request.handoff", {
    ...ask(other.handle),
    form: "text",
    need: "Index anlegen",
  });
  await call(ctx(sasha), "request.decide", { id: back.id, decision: "once" });
  await call(ctx(other), "request.return", {
    id: back.id,
    reason: "Keine Rechte",
  });
  for (const who of [sasha, toni])
    expect((await asked(who, back.id, clock + 1)).asksYou).toBe(false);
  expect((await asked(toni, back.id, clock + 1)).roles).toEqual(["record"]);
  await expect(
    call(ctx(toni, clock + 1), "request.answer", {
      id: back.id,
      reply: "Dann selbst",
    }),
  ).rejects.toThrow();
});
