import { createHash, randomBytes, randomUUID } from "node:crypto";
import { mkdtemp, readFile, rm, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { eq, sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { type Call, runKey } from "../../cli/src/keys.ts";
import { latestSignal } from "../src/agent-signals.ts";
import { zackProvider } from "../src/code/zack.ts";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  EventBus,
  type OpContext,
  provisionActor,
  recordRequestFollowUp,
  schema,
} from "../src/index.ts";
import { personalName } from "../src/ops/key-bundles.ts";

/** Every way a fetch without a usable grant explains itself. */
const noGrant =
  /No grant|Unknown key|still waits|was withdrawn|was ended|ended because|expired|was refused|approved for machine|no longer valid|no access/;

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor, member: Actor, agent: Actor, proofAgent: Actor;
let dir: string;
let now = new Date();
const trace: unknown[] = [];
const pushes: string[] = [];
const jobs: Promise<void>[] = [];
const bus = new EventBus();
bus.subscribe((event) => trace.push(event));
function client(
  actor: Actor,
  connectionId?: string,
  via: OpContext["via"] = connectionId ? "cli" : "api",
): Call {
  const ctx = (): OpContext => ({
    db: database.db,
    actor,
    connectionId,
    via,
    now,
    bus,
    background: (job) => jobs.push(job),
    push: {
      publicKey: "demo",
      origin: "https://broker.example.test",
      async send(_, payload) {
        pushes.push(payload);
        return 201;
      },
    },
  });
  return (name, input) => {
    trace.push(name);
    const result = callOp(ctx(), name, input);
    result.then(
      (data) => {
        if (!["key.fetch", "key.reveal"].includes(name)) trace.push(data);
      },
      (error) => trace.push(String(error)),
    );
    return result;
  };
}
beforeAll(async () => {
  database = await createTestDb();
  dir = await mkdtemp(join(tmpdir(), "keys-demo-"));
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  const [a, b] = await database.db
    .insert(schema.user)
    .values(
      ["keeper", "reader"].map((id) => ({
        id,
        name: id,
        email: `${id}@example.test`,
      })),
    )
    .returning();
  owner = await provisionActor(database.db, a);
  member = await provisionActor(database.db, b);
  await client(owner)("language.set", { language: "de", workspace: true });
  await expect(client(owner)("key.list", {})).rejects.toMatchObject({
    code: "area_disabled",
  });
  await enableTestAreas(database.db);
  await client(member)("agent.create", { handle: "reader-agent" });
  [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "reader-agent"));
  await client(member)("agent.create", { handle: "key-proof" });
  [proofAgent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "key-proof"));
  await client(owner)("push.subscribe", {
    endpoint: "https://fcm.googleapis.com/fcm/send/demo-keys",
    p256dh: "a".repeat(87),
    auth: "b".repeat(22),
    device: "demo",
  });
}, 30000);
afterAll(async () => {
  await Promise.all(jobs);
  await database?.close();
  if (dir) await rm(dir, { recursive: true, force: true });
  vi.unstubAllEnvs();
});
const digest = (value: string) =>
  createHash("sha256").update(value).digest("hex");
async function captureDatabase() {
  const tables = await database.db.execute<{ tablename: string }>(
    sql`select tablename from pg_tables where schemaname='public'`,
  );
  for (const { tablename } of tables.rows)
    trace.push(
      (
        await database.db.execute(
          sql`select * from ${sql.identifier(tablename)}`,
        )
      ).rows,
    );
}
it("withdraws a replaced public key until a workspace owner verifies the new fingerprint", async () => {
  const a = client(owner),
    m = client(member),
    b = client(agent);
  const ssh = () =>
    `ssh-ed25519 ${Buffer.concat([Buffer.from("0000000b7373682d6564323535313900000020", "hex"), randomBytes(32)]).toString("base64")}`;
  const first = ssh(),
    second = ssh();
  await expect(
    m("key.ssh-register", { publicKey: "-----BEGIN PRIVATE KEY-----" }),
  ).rejects.toThrow("Private keys");
  await expect(b("key.ssh-register", { publicKey: first })).rejects.toThrow(
    "person",
  );
  // The owner's push names the key in the owner's language.
  const pushed = async () => {
    await Promise.all(jobs);
    return pushes.filter((payload) =>
      payload.includes(`SSH @${member.handle}`),
    );
  };
  const before = (await pushed()).length;
  const pending = await m("key.ssh-register", {
    publicKey: `${first} ignored comment`,
  });
  expect((await pushed()).slice(before)).toEqual([
    expect.stringContaining(`"body":"Schlüssel: SSH @${member.handle}"`),
  ]);
  expect(await b("key.ssh-confirmed", { person: member.handle })).toEqual([]);
  await a("request.answer", { id: pending.requestId, verdict: "yes" });
  expect(await b("key.ssh-confirmed", { person: member.handle })).toEqual([
    first,
  ]);
  await a("language.set", { language: "en" });
  try {
    await m("key.ssh-register", { publicKey: second });
    expect((await pushed()).at(-1)).toContain(
      `"body":"Key: SSH @${member.handle}"`,
    );
  } finally {
    await a("language.set", { language: null });
  }
  expect(await b("key.ssh-confirmed", { person: member.handle })).toEqual([]);
});

it("waits on the batch through both reviewers and leaves one unread partial decision", async () => {
  const a = client(owner),
    m = client(member),
    b = client(proofAgent);
  const cursor = await latestSignal(database.db, proofAgent.id);
  const bundle = "wait-fixture";
  await a("key.create", {
    bundle,
    purpose: "Batch wait fixture",
    variables: ["KEEP_KEY", "OMIT_KEY"],
  });
  const asked = await b("key.request", {
    name: bundle,
    reason: "Test",
    minutes: 5,
  });
  const id = asked.id;
  expect(asked.summary).toContain(`zack request wait ${id} --until-answered`);
  expect(await b("request.wait", { id, seconds: 0 })).toEqual(asked);
  await expect(m("request.wait", { id, seconds: 0 })).rejects.toMatchObject({
    code: "not_found",
  });
  const first = asked.items[0].reviewId;
  if (!first) throw new Error("Missing first review");
  // The agent gets the card to pass on, never a request to type "done".
  expect(asked.url).toBe(`/inbox?r=${first}`);
  expect(asked.summary).toContain(`link to their card: /inbox?r=${first}`);
  // The same next step, structured and in the summary, with the full rule.
  expect(asked.next).toContain(`/inbox?r=${first}`);
  expect(asked.next).toContain("never answer it in their browser yourself");
  expect(asked.summary).toContain(asked.next);
  await m("request.answer", { id: first, verdict: "yes" });
  expect(await b("request.wait", { since: cursor, seconds: 0 })).toMatchObject({
    events: [],
  });
  expect((await b("prime", {})).requests ?? []).not.toContainEqual(
    expect.objectContaining({ id }),
  );
  const second = (await b("key.status", { id })).items[0].reviewId;
  if (!second) throw new Error("Missing second review");
  const waiting = b("request.wait", { id, seconds: 10 });
  await a("request.answer", {
    id: second,
    verdict: "yes",
    approvedKeys: ["KEEP_KEY"],
    reply: "Use the test endpoint.",
  });
  const final = await waiting;
  if (!("pending" in final)) throw new Error("Expected a key batch");
  const { outcomeCursor, ...decided } = final;
  expect(decided).toEqual(await b("key.status", { id }));
  expect(decided).toMatchObject({
    id,
    pending: [],
    approved: [`${bundle}/KEEP_KEY`],
    refused: [`${bundle}/OMIT_KEY`],
    notes: ["Use the test endpoint."],
  });
  expect(await b("request.wait", { since: cursor, seconds: 0 })).toMatchObject({
    events: [
      {
        cursor: outcomeCursor,
        kind: "outcome",
        requestId: id,
        outcome: decided,
      },
    ],
  });
  expect((await b("prime", {})).requests).toContainEqual(decided);
  await b("request.ack", { id, outcome: "answered" });
  expect((await b("prime", {})).requests ?? []).not.toContainEqual(
    expect.objectContaining({ id }),
  );
});

it("resumes a managed run on the final key decision by batch ID", async () => {
  const a = client(owner),
    m = client(member),
    b = client(proofAgent);
  const workerId = randomUUID();
  await b("worker.pulse", {
    workerId,
    machine: "wait-test",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  });
  const task = await a("task.create", {
    title: "Test resuming a key request",
    assignee: proofAgent.handle,
  });
  await a("key.create", {
    bundle: "wait-managed",
    purpose: "Key wait test",
    variables: ["WORK_KEY"],
  });
  const run = await b("run.start", {
    task: task.num,
    executor: "fixture",
    runner: workerId,
    workerId,
  });
  const turn = {
    id: run.id,
    runner: run.runner,
    turnLeaseId: run.turnLeaseId ?? undefined,
  };
  await b("run.heartbeat", { ...turn, launch: true });
  const asked = await b("key.request", {
    task: task.num,
    name: "wait-managed",
    reason: "Test",
    minutes: 5,
  });
  await b("run.finish", {
    ...turn,
    outcome: "needs_input",
    externalRef: "key-session",
    waitingRequestId: asked.id,
    evidence: "Waiting for key approval.",
  });
  const first = asked.items[0].reviewId;
  if (!first) throw new Error("Missing first review");
  const reply = "Which fixture needs this access?";
  await recordRequestFollowUp(
    { db: database.db, actor: member, via: "slack", now, bus },
    first,
    reply,
  );
  const followUp = await b("run.continue", { id: run.id, runner: run.runner });
  expect(followUp).toMatchObject({ answer: null, signal: { request: first } });
  expect(JSON.stringify(followUp)).not.toContain(reply);
  expect((await b("key.status", { id: asked.id })).pending).toHaveLength(1);
  const continuedTurn = {
    ...turn,
    turnLeaseId: followUp.turnLeaseId ?? undefined,
  };
  await b("run.heartbeat", { ...continuedTurn, launch: true });
  await b("run.finish", {
    ...continuedTurn,
    outcome: "needs_input",
    externalRef: "key-session",
    waitingRequestId: asked.id,
    evidence: "Waiting for key approval.",
  });
  await m("request.answer", { id: first, verdict: "yes" });
  await expect(
    b("run.continue", { id: run.id, runner: run.runner }),
  ).rejects.toThrow();
  const forwarding = await b("key.status", { id: asked.id });
  const second = forwarding.items[0].reviewId;
  if (!second) throw new Error("Missing second review");
  await a("request.answer", { id: second, verdict: "yes" });
  const resumed = await b("run.continue", { id: run.id, runner: run.runner });
  expect(resumed).toMatchObject({
    answer: null,
    signal: { request: second, batch: asked.id },
  });
});

it("wakes a concrete key review only for its own follow-up", async () => {
  const a = client(owner);
  const m = client(member);
  const [requester, siblingOwner] = await database.db
    .insert(schema.actor)
    .values([
      {
        kind: "agent",
        name: "Review fixture",
        handle: "review-fixture",
        ownerId: member.id,
      },
      {
        kind: "human",
        role: "member",
        name: "Bundle fixture",
        handle: "bundle-fixture",
      },
    ])
    .returning();
  const b = client(requester);
  const workerId = randomUUID();
  await b("worker.pulse", {
    workerId,
    machine: "wait-test",
    platform: "linux",
    version: "fixture",
    harnesses: ["fixture"],
    dailyCap: 20,
    concurrency: 1,
    allowedDirectories: 0,
  });
  const task = await a("task.create", {
    title: "Test resuming a key request",
    assignee: requester.handle,
  });
  await a("key.create", {
    bundle: "focused-review-a",
    purpose: "Key wait test",
    variables: ["WORK_KEY"],
  });
  const run = await b("run.start", {
    task: task.num,
    executor: "fixture",
    runner: workerId,
    workerId,
  });
  const turn = {
    id: run.id,
    runner: run.runner,
    turnLeaseId: run.turnLeaseId ?? undefined,
  };
  await b("run.heartbeat", { ...turn, launch: true });
  await client(siblingOwner)("key.create", {
    bundle: "focused-review-b",
    purpose: "Sibling review fixture",
    variables: ["SIBLING_KEY"],
  });
  const asked = await b("key.request", {
    task: task.num,
    names: ["focused-review-a", "focused-review-b"],
    reason: "Test separate reviews",
    minutes: 5,
  });
  const personal = asked.items[0].reviewId;
  if (!personal) throw new Error("Missing personal review");
  await m("request.answer", { id: personal, verdict: "yes" });
  const forwarded = await b("key.status", { id: asked.id });
  const first = forwarded.items.find(
    (item) => item.bundle === "focused-review-a",
  )?.reviewId;
  const second = forwarded.items.find(
    (item) => item.bundle === "focused-review-b",
  )?.reviewId;
  if (!first || !second || first === second)
    throw new Error("Expected distinct owner reviews");
  const waiting = {
    outcome: "needs_input",
    externalRef: "focused-key-session",
    evidence: "Waiting for a review.",
  } as const;
  await b("run.finish", { ...turn, ...waiting, waitingRequestId: first });
  const followUp = (actor: Actor, id: string, text: string) =>
    recordRequestFollowUp(
      { db: database.db, actor, via: "slack", now, bus },
      id,
      text,
    );
  await followUp(siblingOwner, second, "Sibling review question");
  const lease = { id: run.id, runner: run.runner };
  await expect(b("run.continue", lease)).rejects.toMatchObject({
    code: "conflict",
  });
  await followUp(owner, first, "Focused review question");
  const focused = await b("run.continue", lease);
  expect(focused).toMatchObject({ answer: null, signal: { request: first } });
  const next = { ...lease, turnLeaseId: focused.turnLeaseId ?? undefined };
  await b("run.heartbeat", { ...next, launch: true });
  await b("run.finish", { ...next, ...waiting, waitingRequestId: asked.id });
  expect(await b("run.continue", lease)).toMatchObject({
    answer: null,
    signal: { request: second },
  });
});

it("returns refused, withdrawn and expired batches from the focused wait", async () => {
  const a = client(owner),
    m = client(member),
    b = client(proofAgent);
  const bundle = "wait-terminal";
  await a("key.create", {
    bundle,
    purpose: "Wait fixture",
    variables: ["PENDING_KEY"],
  });
  const ask = () =>
    b("key.request", { name: bundle, reason: "Test", minutes: 5 });
  const refused = await ask();
  const review = refused.items[0].reviewId;
  if (!review) throw new Error("Missing review");
  await m("request.answer", {
    id: review,
    verdict: "no",
    reply: "Use no credentials.",
  });
  const withdrawn = await ask();
  await b("request.stop", { id: withdrawn.id, reason: "Done" });
  const expired = await ask();
  const before = now;
  try {
    now = new Date(+now + 86400001);
    for (const [result, state] of [
      [refused, "refused"],
      [withdrawn, "withdrawn"],
      [expired, "expired"],
    ] as const) {
      // The refusal is checked before its review window elapses.
      if (state === "refused" || state === "withdrawn") now = before;
      else now = new Date(+before + 86400001);
      const { id } = result;
      const final = await b("request.wait", { id, seconds: 0 });
      if (!("pending" in final)) throw new Error("Expected a key batch");
      const { outcomeCursor, ...value } = final;
      expect(
        outcomeCursor === null || Number.isSafeInteger(outcomeCursor),
      ).toBe(true);
      expect(value).toEqual(await b("key.status", { id }));
      expect(value).toMatchObject({ pending: [], items: [{ state }] });
    }
    expect((await b("prime", {})).requests).toContainEqual(
      expect.objectContaining({ id: expired.id }),
    );
    await b("request.ack", { id: expired.id, outcome: "answered" });
    expect((await b("prime", {})).requests ?? []).not.toContainEqual(
      expect.objectContaining({ id: expired.id }),
    );
  } finally {
    now = before;
  }
});

it("lets only the requesting agent end the whole decided batch and returns fetched names", async () => {
  const a = client(owner),
    m = client(member),
    b = client(proofAgent);
  await m("agent.create", { handle: "other-reader" });
  const sibling = await database.db.query.actor.findFirst({
    where: eq(schema.actor.handle, "other-reader"),
  });
  if (!sibling) throw new Error("Missing second agent");
  const names = ["return-east", "return-west"];
  for (const bundle of names) {
    await a("key.create", {
      bundle,
      purpose: "Return fixture",
      variables: ["USED_KEY", "UNUSED_KEY"],
    });
    await a("key.import", {
      bundle,
      entries: [{ name: "USED_KEY", credential: `test-${bundle}` }],
    });
    await a("key.grant", { bundle, person: member.handle });
  }
  const asked = await b("key.request", { names, reason: "Test", minutes: 5 });
  const review = asked.items[0].reviewId;
  if (!review) throw new Error("Missing review");
  await m("request.answer", { id: review, verdict: "yes" });
  for (const bundle of names)
    await b("key.fetch", { names: [`${bundle}/USED_KEY`] });
  const id = asked.id;
  await expect(
    client(sibling)("request.stop", { id, reason: "Done" }),
  ).rejects.toMatchObject({ code: "not_found" });
  await expect(m("request.stop", { id, reason: "Done" })).rejects.toThrow(
    "key.end",
  );
  const rotate = names.map((bundle) => `${bundle}/USED_KEY`);
  expect(await b("request.stop", { id, reason: "Tests finished" })).toEqual({
    id,
    rotate,
  });
  expect(await b("request.stop", { id })).toEqual({ id, rotate });
  for (const name of rotate)
    await expect(b("key.fetch", { names: [name] })).rejects.toThrow(
      "was ended",
    );
  const endedStatus = await b("key.status", { id });
  expect(endedStatus.items).toMatchObject([
    { state: "revoked" },
    { state: "revoked" },
  ]);
  expect(endedStatus.summary).toContain(
    "Next: the grant is ended; a new key.request starts a new grant.",
  );
  expect(endedStatus.summary).not.toContain("tell your person");
  const notices = await database.db
    .select()
    .from(schema.inboxItem)
    .where(eq(schema.inboxItem.kind, "key_ended"));
  for (const bundle of names)
    expect(
      notices.filter((entry) => entry.meta?.bundle === bundle),
    ).toHaveLength(2);
});

it("keeps agent consent personal, sends only necessary owner cards and injects precisely the accepted names", async () => {
  const a = client(owner),
    m = client(member),
    b = client(agent);
  const canary = `sk-demo-${randomBytes(24).toString("hex")}`;
  const names = [
    "SPEECH_KEY",
    "INDEX_KEY",
    "BUILD_KEY",
    "PAY_KEY",
    "LEDGER_KEY",
  ];
  const values = names.map((_, i) => canary + i);
  await a("key.create", {
    bundle: "staging",
    purpose: "Staging languages",
    variables: names.slice(0, 3),
    aliases: { sprache: "SPEECH_KEY" },
    lowRisk: true,
  });
  await a("key.create", {
    bundle: "finance",
    purpose: "Test payments",
    variables: names.slice(3),
    alwaysAsk: true,
  });
  await a("key.import", {
    entries: names.map((name, i) => ({ name, credential: values[i] })),
  });
  await a("key.group", { name: "Entwicklung", members: [member.handle] });
  await a("key.grant", { bundle: "staging", group: "Entwicklung" });
  await a("key.grant", { bundle: "finance", role: "member" });
  const ask = (names: string[]) =>
    b("key.request", {
      names,
      reason: "Test fake_payment_provider",
      minutes: 5,
    });
  async function cards(batch: string) {
    return (await database.db.select().from(schema.request)).filter(
      (r) => r.approval?.review?.batch === batch,
    );
  }
  const stdout = vi
    .spyOn(process.stdout, "write")
    .mockImplementation(() => true);
  const stderr = vi
    .spyOn(process.stderr, "write")
    .mockImplementation(() => true);
  const logs = [
    vi.spyOn(console, "log"),
    vi.spyOn(console, "error"),
    vi.spyOn(console, "warn"),
  ];
  try {
    const basic = await ask(["sprache"]);
    const [first] = await cards(basic.id);
    expect(first.ownerId).toBe(member.id);
    expect(
      (
        await database.db.query.inboxItem.findFirst({
          where: eq(schema.inboxItem.requestId, first.id),
        })
      )?.actorId,
    ).toBe(member.id);
    await expect(
      a("request.answer", { id: first.id, verdict: "yes" }),
    ).rejects.toThrow("addressed");
    await expect(b("key.fetch", { names: ["sprache"] })).rejects.toThrow(
      noGrant,
    );
    await m("request.answer", { id: first.id, verdict: "yes" });
    expect(await cards(basic.id)).toHaveLength(1);
    const local = join(dir, "one");
    await runKey(b, ["sprache"], [], local);
    expect((await stat(local)).mode & 0o777).toBe(0o600);
    expect(digest(await readFile(local, "utf8"))).toBe(digest(values[0]));
    const sensitive = await ask(["PAY_KEY"]);
    const [personal] = await cards(sensitive.id);
    expect(JSON.stringify(personal.approval)).toContain(
      `Geht danach an @${owner.handle}`,
    );
    expect(await cards(sensitive.id)).toHaveLength(1);
    await m("request.answer", { id: personal.id, verdict: "yes" });
    const forwarded = (await cards(sensitive.id)).find(
      (c) => c.ownerId === owner.id,
    );
    if (!forwarded) throw new Error("Missing forwarded card.");
    await a("request.answer", { id: forwarded.id, verdict: "no" });
    expect((await b("key.status", { id: sensitive.id })).refused).toEqual([
      "finance/PAY_KEY",
    ]);
    expect((await m("key.status", { id: sensitive.id })).summary).toContain(
      "Refused: finance/PAY_KEY.",
    );
    const mixed = await ask(names);
    const [all] = await cards(mixed.id);
    expect(all.approval?.review?.keys).toHaveLength(5);
    await m("request.answer", {
      id: all.id,
      verdict: "yes",
      approvedKeys: names.filter((n) => n !== "LEDGER_KEY"),
    });
    const ownerPart = (await cards(mixed.id)).find(
      (c) => c.ownerId === owner.id,
    );
    if (!ownerPart) throw new Error("Missing owner card.");
    expect(ownerPart.approval?.review?.keys).toEqual(["finance/PAY_KEY"]);
    await a("request.answer", { id: ownerPart.id, verdict: "yes" });
    const summary = await b("key.status", { id: mixed.id });
    // key.status names each key with its collection.
    const bare = (refs: string[]) => refs.map((r) => r.split("/")[1]).sort();
    expect(bare(summary.approved)).toEqual(names.slice(0, 4).sort());
    expect(bare(summary.refused)).toEqual(["LEDGER_KEY"]);
    const cmd = [
      process.execPath,
      "-e",
      "const h=require('node:crypto').createHash('sha256'); for(const n of process.argv.slice(2)) h.update(process.env[n]); console.log(process.env.SPEECH_KEY); process.exit(!process.env.LEDGER_KEY&&h.digest('hex')===process.argv[1]?0:1)",
      digest(values.slice(0, 4).join("")),
      ...names.slice(0, 4),
    ];
    expect(await runKey(b, names.slice(0, 4), cmd)).toBe(0);
    expect(
      stdout.mock.calls.map(([chunk]) => chunk.toString()).join(""),
    ).toContain("[hidden]");
    await a("key.set", { name: "SPEECH_KEY", credential: `${canary}\0` });
    await expect(runKey(b, ["sprache"], cmd)).rejects.toThrow(
      /^A value contains a NUL byte/,
    );
    await a("key.set", { name: "SPEECH_KEY", credential: values[0] });
    await expect(b("key.fetch", { names: ["LEDGER_KEY"] })).rejects.toThrow(
      noGrant,
    );
    await expect(
      b("key.reveal", { name: "SPEECH_KEY", intent: "reveal" }),
    ).rejects.toThrow("person");
    expect(
      (await m("key.reveal", { name: "SPEECH_KEY", intent: "copy" })).value,
    ).toBe(values[0]);
    const ctx: OpContext = { actor: agent, via: "mcp", db: database.db, now };
    trace.push(
      await callOp(ctx, "key.fetch", { names: ["SPEECH_KEY"] }),
      await callOp(ctx, "key.reveal", { name: "SPEECH_KEY", intent: "copy" }),
    );
    const provider = zackProvider(
      agent.id,
      async () => ({ ...ctx, via: "api" }),
      false,
    );
    const fetchMethod = provider.methods.find((i) => i.name === "key.fetch");
    if (!fetchMethod) throw new Error("Missing Code Mode method.");
    trace.push(
      await fetchMethod.invoke(
        { names: ["SPEECH_KEY"] },
        {
          signal: new AbortController().signal,
          expiresAt: performance.now() + 10000,
        },
      ),
    );
    const used = summary.items.find((i) => i.bundle === "finance");
    if (!used) throw new Error("Missing grant for finance.");
    expect((await a("key.end", { id: used.id })).rotate).toEqual([
      "finance/PAY_KEY",
    ]);
    await expect(b("key.fetch", { names: ["PAY_KEY"] })).rejects.toThrow(
      noGrant,
    );
    now = new Date(+now + 6 * 60000);
    await a("sweep", {});
    await expect(b("key.fetch", { names: ["SPEECH_KEY"] })).rejects.toThrow(
      noGrant,
    );
    await expect(
      b("key.rule", { bundle: "staging", maxMinutes: 5 }),
    ).rejects.toThrow("people");
    await m("key.rule", { bundle: "staging", maxMinutes: 5 });
    const automatic = await ask(["sprache"]);
    expect(automatic.approved).toEqual(["staging/SPEECH_KEY"]);
    expect(await cards(automatic.id)).toHaveLength(0);
    expect(
      (await a("key.leases", { bundle: "staging" })).some(
        (r) => r.lease.automatic,
      ),
    ).toBe(true);
    await b("key.fetch", { names: ["sprache"] });
    await a("key.grant", { bundle: "staging", person: member.handle });
    await a("key.grant", { bundle: "staging", role: "member" });
    const direct = await a("key.revoke", {
      bundle: "staging",
      person: member.handle,
    });
    expect(direct.remainingAccess).toEqual([
      { person: member.handle, via: ["role member", "group Entwicklung"] },
    ]);
    const role = await a("key.revoke", { bundle: "staging", role: "member" });
    expect(role.remainingAccess).toContainEqual({
      person: member.handle,
      via: ["group Entwicklung"],
    });
    expect(
      (
        await a("key.revoke", { bundle: "staging", group: "Entwicklung" })
      ).rotate.sort(),
    ).toEqual(
      names
        .slice(0, 3)
        .map((n) => `staging/${n}`)
        .sort(),
    );
    await expect(b("key.fetch", { names: ["sprache"] })).rejects.toThrow(
      noGrant,
    );
    await a("key.list", {});
    await a("key.get", { name: "sprache" });
    await a("key.versions", { name: "SPEECH_KEY" });
    await a("history.list", {});
    await a("prime", {});
    await a("search", { query: canary });
    await a("inbox.list", {});
    const exported = await a("time.export", {
      kind: "detailed",
      format: "csv",
      from: "2026-01-01",
      to: "2026-01-02",
    });
    const csv = await database.db.query.file.findFirst({
      where: eq(schema.file.id, exported.fileId),
    });
    trace.push(csv?.data?.toString("utf8"));
    await Promise.all(jobs);
    await captureDatabase();
    expect(pushes.length).toBeGreaterThan(0);
    expect(
      JSON.stringify([
        trace,
        pushes,
        stdout.mock.calls.map(([chunk]) => chunk.toString()),
        stderr.mock.calls.map(([chunk]) => chunk.toString()),
        logs.map((s) => s.mock.calls),
      ]),
    ).not.toContain(canary);
  } finally {
    stdout.mockRestore();
    stderr.mockRestore();
    for (const spy of logs) spy.mockRestore();
  }
}, 30000);

it("binds encrypted versions to their workspace and name, rewraps without rewriting data and erases retained versions", async () => {
  const a = client(owner),
    b = client(agent);
  for (const name of [
    "PERL5OPT",
    "RUBYOPT",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "GLIBC_TUNABLES",
    "GCONV_PATH",
    "PROMPT_COMMAND",
    "NPM_CONFIG_PREFIX",
  ]) {
    await expect(
      a("key.set", { name, credential: "fixture" }),
    ).rejects.toMatchObject({ code: "validation" });
  }
  const legacy = await database.db
    .insert(schema.keyBundle)
    .values({
      name: "legacy-tools",
      ownerId: owner.id,
      purpose: "Old project",
      machines: [],
      variables: ["RUBYOPT"],
    })
    .returning();
  await database.db.insert(schema.keyVersion).values({
    bundleId: legacy[0].id,
    name: "RUBYOPT",
    version: 1,
    ciphertext: "fixture",
    wrapped: "fixture",
  });
  expect(await a("key.erase", { name: "RUBYOPT" })).toEqual({
    erased: "RUBYOPT",
    versions: 1,
  });
  const k = "ROTATION_KEY";
  const value = `unit-${randomBytes(24).toString("hex")}`;
  await b("key.set", { name: "NEW_AGENT_KEY", credential: "fixture-only" });
  await expect(
    b("key.set", { name: "NEW_AGENT_KEY", credential: "different" }),
  ).rejects.toThrow("new keys");
  for (let i = 1; i <= 4; i++)
    await a("key.set", { name: k, credential: value + i });
  expect((await a("key.versions", { name: k })).map((v) => v.version)).toEqual([
    4, 3, 2,
  ]);
  await a("key.restore", { name: k, version: 2 });
  const current = await database.db.query.keyVersion.findFirst({
    where: eq(schema.keyVersion.version, 5),
  });
  if (!current) throw new Error("Missing test version");
  const old = process.env.ZACK_REQUEST_SECRET_KEY;
  if (!old) throw new Error("Missing test wrapping key.");
  vi.stubEnv("ZACK_PREVIOUS_REQUEST_SECRET_KEY", old);
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", randomBytes(32).toString("base64"));
  vi.stubEnv("ZACK_PREVIOUS_REQUEST_SECRET_KEY", "bad");
  await expect(a("key.rewrap", {})).rejects.toThrow(
    "ZACK_PREVIOUS_REQUEST_SECRET_KEY",
  );
  vi.stubEnv("ZACK_PREVIOUS_REQUEST_SECRET_KEY", old);
  expect((await a("key.rewrap", {})).rewrapped).toBeGreaterThan(2);
  vi.stubEnv("ZACK_PREVIOUS_REQUEST_SECRET_KEY", "");
  const fresh = await database.db.query.keyVersion.findFirst({
    where: eq(schema.keyVersion.id, current.id),
  });
  expect(fresh?.ciphertext).toBe(current.ciphertext);
  expect(fresh?.wrapped).not.toBe(current.wrapped);
  expect((await a("key.reveal", { name: k, intent: "reveal" })).value).toBe(
    `${value}2`,
  );
  const space = (await database.db.select().from(schema.keyWorkspace))[0];
  await database.db
    .update(schema.keyWorkspace)
    .set({ identity: crypto.randomUUID() });
  await expect(a("key.reveal", { name: k, intent: "reveal" })).rejects.toThrow(
    "authenticate",
  );
  await database.db
    .update(schema.keyWorkspace)
    .set({ identity: space.identity });
  await database.db
    .update(schema.keyVersion)
    .set({ version: 10 })
    .where(eq(schema.keyVersion.id, current.id));
  await expect(a("key.reveal", { name: k, intent: "reveal" })).rejects.toThrow(
    "authenticate",
  );
  const archived = (await a("key.get", { name: k })).bundle;
  await a("key.archive", { bundle: archived });
  expect((await a("key.erase", { name: k, bundle: archived })).versions).toBe(
    3,
  );
  expect(
    await database.db.query.keyVersion.findFirst({
      where: eq(schema.keyVersion.name, k),
    }),
  ).toBeUndefined();
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", "bad");
  await expect(a("key.list", {})).rejects.toThrow("32 random bytes");
  vi.stubEnv("ZACK_REQUEST_SECRET_KEY", old);
});

it("counts denied private attempts across calls and rolls back a partially invalid import", async () => {
  const b = client(agent),
    a = client(owner);
  now = new Date(+now + 3600000);
  await a("key.create", {
    bundle: "rollback",
    purpose: "Import verification",
    variables: ["UNSAVED_KEY"],
  });
  await expect(
    a("key.import", {
      entries: [
        { name: "UNSAVED_KEY", credential: "demo-unsaved" },
        { name: "NEW_AGENT_KEY", credential: "demo-denied" },
      ],
    }),
  ).rejects.toThrow("archived");
  expect(
    await database.db.query.keyVersion.findFirst({
      where: eq(schema.keyVersion.name, "UNSAVED_KEY"),
    }),
  ).toBeUndefined();
  for (let i = 0; i < 30; i++)
    await expect(b("key.fetch", { names: ["MISSING_KEY"] })).rejects.toThrow(
      noGrant,
    );
  await expect(b("key.fetch", { names: ["MISSING_KEY"] })).rejects.toThrow(
    "Too many",
  );
  now = new Date(+now + 61000);
  await expect(b("key.fetch", { names: ["MISSING_KEY"] })).rejects.toThrow(
    noGrant,
  );
});

it("vouches once when the agent's person owns one part and limits a second owner to their own part", async () => {
  now = new Date(+now + 3600000);
  const m = client(member),
    b = client(agent);
  const [user] = await database.db
    .insert(schema.user)
    .values({ id: "third", name: "third", email: "third@example.test" })
    .returning();
  const third = await provisionActor(database.db, user),
    t = client(third);
  await m("key.create", {
    bundle: "member-service",
    purpose: "Personal builds",
    variables: ["PERSONAL_SERVICE"],
  });
  await t("key.create", {
    bundle: "shared-service",
    purpose: "Shared builds",
    variables: ["SHARED_SERVICE"],
  });
  await m("key.set", { name: "PERSONAL_SERVICE", credential: "demo-personal" });
  await t("key.set", { name: "SHARED_SERVICE", credential: "demo-shared" });
  const order = await b("key.request", {
    names: ["PERSONAL_SERVICE", "SHARED_SERVICE"],
    reason: "Build",
    minutes: 1,
    machine: "bench",
  });
  await expect(t("key.status", { id: order.id })).rejects.toThrow(
    "unavailable",
  );
  const first = order.items[0].reviewId;
  if (!first) throw new Error("Missing first card");
  await m("request.answer", { id: first, verdict: "yes" });
  // The settled card: one key released, the other on to its owner.
  expect(
    (await m("request.list", { id: first })).requests[0].keyOutcome,
  ).toEqual({
    released: ["member-service/PERSONAL_SERVICE"],
    waiting: [
      { handle: third.handle, keys: ["shared-service/SHARED_SERVICE"] },
    ],
  });
  const part = await t("key.status", { id: order.id });
  expect(part.items.map((i) => i.requested)).toEqual([
    ["shared-service/SHARED_SERVICE"],
  ]);
  const second = part.items[0].reviewId;
  if (!second) throw new Error("Missing second card");
  await t("request.answer", { id: second, verdict: "yes" });
  await expect(
    b("key.fetch", { names: ["SHARED_SERVICE"], machine: "another" }),
  ).rejects.toThrow(noGrant);
  const received = await b("key.fetch", {
    names: ["SHARED_SERVICE", "PERSONAL_SERVICE"],
    machine: "bench",
  });
  expect(Object.keys(received.values ?? {}).sort()).toEqual([
    "PERSONAL_SERVICE",
    "SHARED_SERVICE",
  ]);
  const cards = (await database.db.select().from(schema.request)).filter(
    (r) => r.approval?.review?.batch === order.id,
  );
  expect(cards.map((r) => r.ownerId).sort()).toEqual(
    [member.id, third.id].sort(),
  );
  await t("key.update", {
    bundle: "shared-service",
    purpose: "Restricted builds",
  });
  await expect(
    b("key.fetch", { names: ["SHARED_SERVICE"], machine: "bench" }),
  ).rejects.toThrow(noGrant);
});

it("names every owner card that waits in the agent's next step", async () => {
  now = new Date(+now + 3600000);
  const m = client(member),
    b = client(agent);
  for (const id of ["owner6", "owner7"]) {
    const [user] = await database.db
      .insert(schema.user)
      .values({ id, name: id, email: `${id}@example.test` })
      .returning();
    const call = client(await provisionActor(database.db, user));
    await call("key.create", {
      bundle: `${id}-service`,
      purpose: "Builds",
      variables: [`${id.toUpperCase()}_SERVICE`],
    });
    await call("key.set", {
      name: `${id.toUpperCase()}_SERVICE`,
      credential: `demo-${id}`,
    });
  }
  const order = await b("key.request", {
    names: ["OWNER6_SERVICE", "OWNER7_SERVICE"],
    reason: "Build",
    minutes: 1,
    machine: "bench",
  });
  // The agent's person agrees first; then both owners decide, each on a card.
  await m("request.answer", {
    id: required(order.items[0].reviewId),
    verdict: "yes",
  });
  const status = await b("key.status", { id: order.id });
  const links = [...new Set(status.items.map((i) => i.reviewId))].map(
    (id) => `/inbox?r=${id}`,
  );
  expect(links).toHaveLength(2);
  for (const link of links) expect(status.next).toContain(link);
});

it("tells the settled card only the keys the answer released", async () => {
  now = new Date(+now + 3600000);
  const m = client(member),
    b = client(agent);
  await m("key.create", {
    bundle: "outcome-service",
    purpose: "Builds",
    variables: ["OUTCOME_A", "OUTCOME_B"],
  });
  await m("key.set", { name: "OUTCOME_A", credential: "demo-a" });
  await m("key.set", { name: "OUTCOME_B", credential: "demo-b" });
  const ask = async (name: string) =>
    required(
      (
        await b("key.request", {
          names: [name],
          reason: "Build",
          minutes: 1,
          machine: "bench",
        })
      ).items[0].reviewId,
    );
  const settled = async (id: string) =>
    (await m("request.list", { id })).requests[0].keyOutcome;
  const fine = await ask("OUTCOME_A");
  await m("request.answer", { id: fine, verdict: "yes" });
  expect(await settled(fine)).toEqual({
    released: ["outcome-service/OUTCOME_A"],
    waiting: [],
  });
  // The collection changed before the yes: the server refused the release.
  const stale = await ask("OUTCOME_B");
  await m("key.update", { bundle: "outcome-service", purpose: "Other builds" });
  await m("request.answer", { id: stale, verdict: "yes" });
  expect(await settled(stale)).toEqual({ released: [], waiting: [] });
});

it("shows a key screen its access and grants, keeps names unique per collection and personal bundles private", async () => {
  now = new Date(+now + 3600000);
  const [user] = await database.db
    .insert(schema.user)
    .values({ id: "fourth", name: "fourth", email: "fourth@example.test" })
    .returning();
  const fourth = await provisionActor(database.db, user);
  const a = client(fourth),
    m = client(member),
    b = client(agent);
  await m("key.create", {
    bundle: "screen-tools",
    purpose: "Screen tests",
    variables: ["SCREEN_KEY"],
  });
  await m("key.set", { name: "SCREEN_KEY", credential: "demo-screen-value" });
  await a("key.set", { name: "OWNER_ONLY_KEY", credential: "demo-owner-only" });
  // A name is unique within its collection only: a person's own collection
  // may hold a name a shared one has, and then a bare name is ambiguous.
  await a("key.set", {
    name: "personal/SCREEN_KEY",
    credential: "demo-own-screen",
  });
  await expect(a("key.versions", { name: "SCREEN_KEY" })).rejects.toThrow(
    "SCREEN_KEY is in screen-tools and personal. Name one: screen-tools/SCREEN_KEY or personal/SCREEN_KEY.",
  );
  expect(await m("key.versions", { name: "SCREEN_KEY" })).toHaveLength(1);
  // History is as private as the bundle: on every channel (feed, CLI, MCP
  // and the changes prime reports) another person's own keys stay unnamed.
  const mine = personalName(fourth.id);
  for (const view of [
    await m("history.list", { limit: 100 }),
    await m("history.list", { entity: "key_bundle", limit: 100 }),
    await m("history.list", { entity: "key_version", limit: 100 }),
  ]) {
    expect(JSON.stringify(view)).not.toContain("OWNER_ONLY_KEY");
    expect(JSON.stringify(view)).not.toContain(mine);
  }
  expect(JSON.stringify(await m("prime", { since: "last" }))).not.toContain(
    "OWNER_ONLY_KEY",
  );
  const own = await a("history.list", { limit: 100 });
  expect(
    own.find((e) => e.keys?.names.includes("personal/OWNER_ONLY_KEY")),
  ).toBeTruthy();
  const seen = await m("key.overview", {});
  const names = seen.bundles.flatMap((x) => x.keys.map((k) => k.name));
  expect(names).toContain("SCREEN_KEY");
  expect(names).not.toContain("OWNER_ONLY_KEY");
  expect(JSON.stringify(seen)).not.toContain("demo-");
  await expect(
    b("key.request", { name: "OWNER_ONLY_KEY", reason: "Peek", minutes: 1 }),
  ).rejects.toThrow("Unknown key OWNER_ONLY_KEY.");

  const refused = await b("key.request", {
    name: "SCREEN_KEY",
    reason: "Screen test",
    minutes: 5,
  });
  const card = refused.items[0].reviewId;
  if (!card) throw new Error("Missing card");
  await m("request.answer", {
    id: card,
    verdict: "no",
    reply: "Use the staging key",
  });
  expect(JSON.stringify(await b("key.status", { id: refused.id }))).toContain(
    "Use the staging key",
  );
  await expect(b("key.fetch", { names: ["SCREEN_KEY"] })).rejects.toThrow(
    "with this note: Use the staging key",
  );

  const order = await b("key.request", {
    name: "SCREEN_KEY",
    reason: "Screen test",
    minutes: 5,
  });
  const approve = order.items[0].reviewId;
  if (!approve) throw new Error("Missing card");
  await m("request.answer", { id: approve, verdict: "yes" });
  const live = (await m("key.overview", {})).bundles.find(
    (x) => x.name === "screen-tools",
  );
  expect(live?.grants.map((g) => g.names)).toEqual([["SCREEN_KEY"]]);
  expect(live?.grants[0].until).toBeTruthy();

  const history = await m("history.list", { entity: "key_lease" });
  const entry = history.find((e) => e.keys && e.undoable === false);
  expect(entry?.keys?.names).toContain("screen-tools/SCREEN_KEY");
  if (!entry) throw new Error("Missing key history");
  await expect(m("history.revert", { id: entry.id })).rejects.toThrow(
    "cannot be undone",
  );

  await m("key.create", {
    bundle: "screen-moved",
    purpose: "Moved screen tests",
    variables: ["SCREEN_SPARE"],
  });
  await m("key.move", { name: "SCREEN_KEY", to: "screen-moved" });
  await expect(b("key.fetch", { names: ["SCREEN_KEY"] })).rejects.toThrow(
    noGrant,
  );
  const moved = await m("key.overview", {});
  expect(
    moved.bundles
      .find((x) => x.name === "screen-moved")
      ?.keys.map((k) => k.name),
  ).toContain("SCREEN_KEY");
  expect(
    await m("key.reveal", { name: "SCREEN_KEY", intent: "reveal" }),
  ).toMatchObject({ value: "demo-screen-value" });
});

it("tells the approving person what was fetched and lets an agent withdraw a pending key request", async () => {
  now = new Date(+now + 3600000);
  const a = client(owner),
    m = client(member),
    b = client(agent);
  await a("key.create", {
    bundle: "role-tools",
    purpose: "Role tests",
    variables: ["ROLE_KEY", "ROLE_SPARE"],
  });
  await a("key.set", { name: "ROLE_KEY", credential: "demo-role-value" });
  await a("key.set", { name: "ROLE_SPARE", credential: "demo-role-spare" });
  // The member may use the bundle through a role, so no owner step follows.
  await a("key.grant", { bundle: "role-tools", role: "member" });
  const rows = (who: Call) =>
    who("inbox.list", { includeAllKinds: true, cleared: true });
  const inbox = async (who: Call, requestId: string | null | undefined) =>
    (await rows(who)).find((row) => row.requestId === requestId);
  const roleOf = async (who: Call, match: string) =>
    (await rows(who)).find((row) => JSON.stringify(row).includes(match))?.role;

  const used = await b("key.request", {
    name: "ROLE_KEY",
    reason: "Role test",
    minutes: 5,
  });
  const card = used.items[0].reviewId;
  if (!card) throw new Error("Missing card");
  expect((await inbox(m, card))?.role).toBe("blocker");
  await m("request.answer", { id: card, verdict: "yes" });
  expect((await inbox(m, card))?.role).toBe("record");
  await b("key.fetch", { names: ["ROLE_KEY"] });
  now = new Date(+now + 6 * 60000);
  await a("sweep", {});
  // The approver learns what the agent fetched, not only the bundle owner;
  // an ended grant is a record, not a card that waits.
  expect(await roleOf(m, "ROLE_KEY aus")).toBe("record");
  expect(await roleOf(a, "ROLE_KEY aus")).toBe("record");
  const note = (await rows(m)).find(
    (row) => row.kind === "key_ended" && row.meta?.bundle === "role-tools",
  );
  expect(note?.card).toBe(`key_ended:${note?.id}`);
  // The note says which collection the keys came from.
  expect(note?.meta).toMatchObject({
    collection: "role-tools",
    fetched: ["ROLE_KEY"],
  });
  expect(JSON.stringify(note)).not.toContain("demo-role-value");
  // Each note is its recipient's. Reading it is an event of its own: the
  // member's history shows it, the owner's does not, nor the other way round.
  if (!note) throw new Error("Missing note");
  await m("inbox.clear", { id: note.id, action: "read" });
  const history = async (who: Call) =>
    JSON.stringify(await who("history.list", { limit: 100 }));
  expect(await history(m)).toContain("deines Agenten");
  expect(await history(a)).not.toContain("deines Agenten");
  expect(await history(m)).not.toContain("(Agent von");

  const pending = await b("key.request", {
    names: ["ROLE_KEY", "ROLE_SPARE"],
    reason: "Second role test",
    minutes: 5,
  });
  const open = pending.items[0].reviewId;
  if (!open) throw new Error("Missing card");
  expect((await inbox(m, open))?.role).toBe("blocker");
  const withdrawn = await b("request.stop", {
    id: pending.id,
    reason: "The tests run without keys now",
  });
  expect(withdrawn.id).toBe(open);
  expect((await inbox(m, open))?.role).toBe("record");
  await expect(
    m("request.answer", { id: open, verdict: "yes" }),
  ).rejects.toThrow("withdrawn");
  await expect(b("key.fetch", { names: ["ROLE_KEY"] })).rejects.toThrow(
    noGrant,
  );
  const after = await b("key.status", { id: pending.id });
  expect(after.approved).toEqual([]);
  expect(after.pending).toEqual([]);
  expect(after.summary).toContain(
    "Withdrawn: role-tools/ROLE_KEY, role-tools/ROLE_SPARE.",
  );
  await expect(
    b("request.stop", { id: pending.id, reason: "Again" }),
  ).rejects.toThrow("withdrawn");
});

function required<T>(value: T | null | undefined): T {
  if (value == null) throw new Error("Missing test fixture");
  return value;
}

it("extends a manual release from an agent's new request and ends both together", async () => {
  const reviewer = client(member);
  const first = client(agent);
  const destination = await installation(proofAgent, "violet-box");
  const second = client(proofAgent, destination.id);
  const name = "extension-fixture";
  await reviewer("key.create", {
    bundle: name,
    purpose: "Fixture",
    variables: ["FIXTURE_KEY"],
  });
  await reviewer("key.set", {
    name: `${name}/FIXTURE_KEY`,
    credential: "invented-fixture",
  });
  const ask = (call: Call, machine: string, minutes: number) =>
    call("key.request", { name, machine, reason: "Fixture", minutes });
  const original = await ask(first, "amber-box", 10);
  await reviewer("request.answer", {
    id: required(original.items[0].reviewId),
    verdict: "yes",
  });
  const ready = (await first("key.status", { id: original.id })).items[0];
  const fetch = () =>
    second("key.fetch", { names: [name], machine: "violet-box" });
  await expect(fetch()).rejects.toThrow(
    /request it again from here.*pass.*card link/i,
  );
  await expect(fetch()).rejects.not.toThrow("amber-box");
  const added = await ask(second, "violet-box", 5);
  await expect(fetch()).rejects.toThrow("still waits for approval");
  const id = required(added.items[0].reviewId);
  const card = (await reviewer("request.list", {})).requests.find(
    (r) => r.id === id,
  );
  expect(card?.approval?.review?.card).toMatchObject({
    machine: "violet-box",
    items: [
      {
        prior: {
          id: ready.id,
          machine: "amber-box",
          until: ready.expiresAt,
          differences: [],
        },
      },
    ],
  });
  const requesterCard = await second("request.list", { id });
  expect(JSON.stringify(requesterCard)).not.toContain("amber-box");
  const requesterHistory = await second("history.list", {});
  expect(JSON.stringify(requesterHistory)).not.toContain("amber-box");
  await reviewer("request.answer", { id, verdict: "yes" });
  await reviewer("request.answer", { id, verdict: "yes" });
  expect((await second("key.status", { id: added.id })).items[0]).toMatchObject(
    {
      state: "ready",
      expiresAt: ready.expiresAt,
    },
  );
  await expect(fetch()).resolves.toMatchObject({
    values: { FIXTURE_KEY: "invented-fixture" },
  });
  const stop = () => first("request.stop", { id: original.id, reason: "Done" });
  expect(await stop()).toMatchObject({ rotate: [`${name}/FIXTURE_KEY`] });
  expect(await stop()).toMatchObject({ rotate: [`${name}/FIXTURE_KEY`] });
  await expect(fetch()).rejects.toThrow(noGrant);
  await expect(
    reviewer("key.extend", {
      id: ready.id,
      connection: destination.id,
    }),
  ).rejects.toThrow("ended");
});

it("keeps the original terms and requires its reviewer for every extension", async () => {
  const reviewer = client(member);
  const a = client(agent);
  const violet = await installation(proofAgent, "violet-box");
  const rose = await installation(proofAgent, "rose-box");
  const b = client(proofAgent, violet.id);
  const bundle = "extension-guard";
  const name = `${bundle}/FIXTURE_KEY`;
  await reviewer("key.create", {
    bundle,
    purpose: "Fixture",
    variables: ["FIXTURE_KEY", "OTHER_KEY"],
    lowRisk: true,
  });
  await reviewer("key.set", { name, credential: "invented-first" });
  const request = (
    call: Call,
    name: string,
    machine: string,
    minutes: number,
  ) => call("key.request", { name, machine, reason: "Fixture", minutes });
  const original = await a("key.request", {
    name,
    machine: "amber-box",
    minutes: 10,
    reason: "Private fixture reason",
  });
  await reviewer("request.answer", {
    id: required(original.items[0].reviewId),
    verdict: "yes",
    reply: "Private fixture review note",
  });
  const { id, expiresAt } = (await a("key.status", { id: original.id }))
    .items[0];
  await reviewer("key.rule", { bundle, maxMinutes: 60 });

  const wider = await request(
    client(proofAgent, rose.id),
    bundle,
    "rose-box",
    20,
  );
  expect(wider.approved).toEqual([]);
  const card = (await reviewer("request.list", {})).requests.find(
    (r) => r.id === wider.items[0].reviewId,
  );
  expect(card?.approval?.review?.card?.items[0].prior?.differences).toEqual([
    "names",
    "time",
  ]);
  const pending = await request(b, name, "violet-box", 5);
  expect(pending.approved).toEqual([]);
  expect(pending.items[0].card).toBe(`/inbox?r=${pending.items[0].reviewId}`);
  const decision = {
    id: required(pending.items[0].reviewId),
    verdict: "yes" as const,
  };
  await expect(client(owner)("request.answer", decision)).rejects.toMatchObject(
    { code: "forbidden" },
  );
  await expect(b("request.answer", decision)).rejects.toMatchObject({
    code: "forbidden",
  });

  const input = { id, connection: violet.id };
  const foreign = await client(owner)("agent.create", {
    handle: "other-fixture-agent",
  });
  const [{ agent: foreignAgent }] = await database.db
    .select({ agent: schema.actor })
    .from(schema.actor)
    .where(eq(schema.actor.handle, foreign.handle));
  const other = await installation(foreignAgent, "other-box");
  await expect(
    reviewer("key.extend", { ...input, connection: other.id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(a("key.extend", input)).rejects.toMatchObject({
    code: "forbidden",
  });
  await expect(
    callOp(
      { db: database.db, actor: member, readonly: true, via: "api", now },
      "key.extend",
      input,
    ),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(client(owner)("key.extend", input)).rejects.toMatchObject({
    code: "forbidden",
  });
  await reviewer("key.rule", { bundle, maxMinutes: 0 });
  await expect(
    reviewer("key.extend", { ...input, connection: randomUUID() }),
  ).rejects.toThrow("active installation");
  const release = await reviewer("key.extend", input);
  expect(release).toMatchObject({
    originId: id,
    expiresAt,
    names: ["FIXTURE_KEY"],
  });
  expect(await reviewer("key.extend", input)).toEqual(release);
  const extended = await b("key.leases", { bundle });
  expect(JSON.stringify(extended)).not.toContain("Private fixture");
  await reviewer("request.answer", decision);
  expect((await b("key.status", { id: pending.id })).items[0]).toMatchObject({
    id: release.id,
    state: "ready",
  });
  expect(
    (await b("key.leases", { bundle })).filter(
      ({ lease }) => lease.stage === "ready",
    ),
  ).toHaveLength(1);
  const history = (await reviewer("history.list", {})).filter(
    (event) => event.keys?.originId === id,
  );
  expect(history).toHaveLength(1);
  expect(history[0]).toMatchObject({
    actorId: member.id,
    via: "api",
    keys: {
      action: "extend",
      handle: proofAgent.handle,
      machine: "violet-box",
    },
  });

  const brief = { ...input, connection: rose.id };
  const briefRelease = await reviewer("key.extend", brief);
  await reviewer("key.end", { id: briefRelease.id });
  await expect(reviewer("key.extend", brief)).rejects.toThrow(
    "This extension ended",
  );
  const fetch = () => b("key.fetch", { names: [name], machine: "violet-box" });
  await expect(fetch()).resolves.toMatchObject({
    values: { FIXTURE_KEY: "invented-first" },
  });
  await expect(
    callOp(
      {
        db: database.db,
        actor: member,
        via: "api",
        now: new Date(Date.parse(required(expiresAt)) + 1),
      },
      "key.extend",
      input,
    ),
  ).rejects.toThrow("ended");
  await reviewer("key.update", { bundle, purpose: "Updated fixture" });
  await expect(fetch()).rejects.toThrow(noGrant);
  await expect(reviewer("key.extend", input)).rejects.toThrow("ended");
});

async function installation(
  agent: Actor,
  label: string,
  replacesConnection?: string,
  options: { softwareId?: string; scopes?: string[] } = {},
) {
  const clientId = randomUUID();
  await database.db.insert(schema.oauthClient).values({
    id: clientId,
    clientId,
    name: label,
    softwareId: options.softwareId ?? "zack-cli",
    redirectUris: [],
  });
  const [connection] = await database.db
    .insert(schema.agentConnection)
    .values({
      clientId,
      agentId: agent.id,
      ownerId: required(agent.ownerId),
      scopes: options.scopes ?? ["zack:read", "zack:work"],
      issuedAt: now.toISOString(),
      replacesConnection,
      capabilities: ["Shell auf made-up-label"],
    })
    .returning();
  return connection;
}

it("binds pickup to the authenticated installation across hostname changes and replacements", async () => {
  const reviewer = client(member);
  const name = "installation-fixture";
  await reviewer("key.create", {
    bundle: name,
    purpose: "Fixture",
    variables: ["FIXTURE_KEY"],
  });
  await reviewer("key.set", {
    name: `${name}/FIXTURE_KEY`,
    credential: "invented-installation",
  });
  const original = await installation(agent, "short-box");
  const other = await installation(agent, "other-box", original.id);
  const a = client(agent, original.id);
  const b = client(agent, other.id);
  const asked = await a("key.request", {
    name,
    machine: "short-box",
    minutes: 10,
    reason: "Fixture",
  });
  await reviewer("request.answer", {
    id: required(asked.items[0].reviewId),
    verdict: "yes",
  });
  await expect(
    b("key.fetch", { names: [name], machine: "short-box" }),
  ).rejects.toThrow(noGrant);
  await expect(
    a("key.fetch", { names: [name], machine: "short-box.example.test" }),
  ).resolves.toMatchObject({
    values: { FIXTURE_KEY: "invented-installation" },
  });
  const release = (await a("key.status", { id: asked.id })).items[0];
  await reviewer("key.extend", { id: release.id, connection: other.id });
  await expect(
    b("key.fetch", { names: [name], machine: "other-box" }),
  ).resolves.toMatchObject({
    values: { FIXTURE_KEY: "invented-installation" },
  });
  await database.db
    .update(schema.agentConnection)
    .set({ revokedAt: now.toISOString() })
    .where(eq(schema.agentConnection.id, original.id));
  await expect(
    a("key.fetch", { names: [name], machine: "short-box" }),
  ).rejects.toThrow(noGrant);
  await expect(
    b("key.fetch", { names: [name], machine: "short-box" }),
  ).rejects.toThrow(noGrant);
  const target = (await reviewer("key.overview", {})).extensionTargets.find(
    (t) => t.handle === agent.handle,
  );
  expect(JSON.stringify(target)).not.toContain("made-up-label");
  expect(JSON.stringify(target)).not.toContain(original.id);

  const legacy = client(agent);
  const request = await legacy("key.request", {
    name,
    machine: "legacy-box",
    minutes: 5,
    reason: "Fixture",
  });
  await reviewer("request.answer", {
    id: required(request.items[0].reviewId),
    verdict: "yes",
  });
  await expect(
    legacy("key.fetch", { names: [name], machine: "legacy-box" }),
  ).resolves.toMatchObject({
    values: { FIXTURE_KEY: "invented-installation" },
  });
});

it("freezes an extension card for eight matching collections", async () => {
  now = new Date(+now + 3 * 3600_000);
  const reviewer = client(member);
  const names = Array.from({ length: 8 }, (_, i) => `wide-extension-${i}`);
  for (const [index, bundle] of names.entries())
    await reviewer("key.create", {
      bundle,
      purpose: "Fixture",
      variables:
        index === 0
          ? Array.from(
              { length: 56 },
              (_, n) => `KEY_${"A".repeat(73)}${String(n).padStart(3, "0")}`,
            )
          : ["FIXTURE_KEY"],
    });
  const a = client(agent, (await installation(agent, "amber-box")).id);
  const b = client(
    proofAgent,
    (await installation(proofAgent, "violet-box")).id,
  );
  const asked = await a("key.request", {
    names,
    machine: "amber-box",
    minutes: 10,
    reason: "Fixture",
  });
  await reviewer("request.answer", {
    id: required(asked.items[0].reviewId),
    verdict: "yes",
  });
  const extended = await b("key.request", {
    names,
    machine: "violet-box",
    minutes: 5,
    reason: "Fixture",
  });
  const card = (
    await reviewer("request.list", { id: required(extended.items[0].reviewId) })
  ).requests[0];
  expect(
    card?.approval?.review?.card?.items.filter(
      (item) => item.prior?.differences.length === 0,
    ),
  ).toHaveLength(8);
  // Extended over all eight: the settled card names every released key.
  await reviewer("request.answer", { id: card.id, verdict: "yes" });
  const settled = (await reviewer("request.list", { id: card.id })).requests[0];
  const released = card.approval?.review?.card?.items.flatMap((item) =>
    item.keys.map((key) => `${item.bundle}/${key}`),
  );
  expect(released).toHaveLength(56 + 7);
  expect(settled.keyOutcome?.released.toSorted()).toEqual(released?.toSorted());
});

it("shows the registered label on a connected CLI request", async () => {
  const reviewer = client(member);
  const target = await installation(agent, "Zack CLI auf cedar-box");
  await reviewer("key.create", {
    bundle: "registered-label",
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const a = client(agent, target.id);
  const asked = await a("key.request", {
    name: "registered-label",
    machine: "CEDAR-BOX.example.test",
    minutes: 5,
    reason: "Fixture",
  });
  const id = required(asked.items[0].reviewId);
  const [row] = (await reviewer("request.list", { id })).requests;
  expect(row.approval?.review?.card).toMatchObject({
    machine: "Zack CLI auf cedar-box",
    installation: true,
  });
  await reviewer("request.answer", { id, verdict: "yes" });
  expect(
    (await a("key.leases", { bundle: "registered-label" }))[0].lease.machine,
  ).toBe("Zack CLI auf cedar-box");
});

it("hides the frozen key review from a requester even without a prior release", async () => {
  const reviewer = client(member);
  const a = client(agent);
  await reviewer("key.create", {
    bundle: "ordinary-review",
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const asked = await a("key.request", {
    name: "ordinary-review",
    reason: "Fixture",
    minutes: 5,
  });
  const id = required(asked.items[0].reviewId);
  const [personCard] = (await reviewer("request.list", { id })).requests;
  const [requesterCard] = (await a("request.list", { id })).requests;
  expect(personCard.approval?.payload).toBeDefined();
  expect(requesterCard.approval?.payload).toBeUndefined();
  expect(requesterCard.approval?.fingerprint).toBe("");
  expect(requesterCard.approval?.review?.batch).toBe(asked.id);
  expect((await a("key.status", { id: asked.id })).items[0].card).toBe(
    `/inbox?r=${id}`,
  );
});

it("redacts frozen key approvals in the requester's history", async () => {
  const a = client(agent);
  const reviewer = client(member);
  await reviewer("key.create", {
    bundle: "review-history",
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const asked = await a("key.request", {
    name: "review-history",
    reason: "Fixture",
    minutes: 5,
  });
  const id = required(asked.items[0].reviewId);
  await reviewer("request.answer", { id, verdict: "yes" });
  const history = (call: Call) =>
    call("history.list", { entity: "request", entityId: id });
  const [review] = await history(reviewer);
  const [event] = await history(a);
  expect(event?.after).toHaveProperty("approval.review.batch", asked.id);
  expect(event?.after).not.toHaveProperty("approval.payload");
  expect(review?.after).toHaveProperty("approval.payload");
});

it("lets only the collection owner see a vouched batch outside the requester's identity", async () => {
  const reviewer = client(member);
  const a = client(agent);
  await reviewer("key.create", {
    bundle: "private-status",
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const asked = await a("key.request", {
    name: "private-status",
    reason: "Fixture",
    minutes: 5,
  });
  await reviewer("request.answer", {
    id: required(asked.items[0].reviewId),
    verdict: "yes",
    reply: "Reviewer-only test note",
  });
  await expect(
    client(proofAgent)("key.status", { id: asked.id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  expect((await reviewer("key.status", { id: asked.id })).approved).toEqual([
    "private-status/KEY",
  ]);
});

it("binds a named MCP request to its only matching CLI installation", async () => {
  now = new Date(+now + 3600000);
  const reviewer = client(member);
  const mcp = await installation(agent, "Demo MCP", undefined, {
    softwareId: "demo-mcp",
  });
  const cli = await installation(agent, "Zack CLI auf copper-box");
  const other = await installation(agent, "Zack CLI auf indigo-box");
  const name = "mcp-to-cli";
  await reviewer("key.create", {
    bundle: name,
    purpose: "Fixture",
    variables: ["KEY"],
  });
  await reviewer("key.set", {
    name: `${name}/KEY`,
    credential: "invented-mcp",
  });
  const request = async (via: OpContext["via"], machine?: string) => {
    const asked = await client(
      agent,
      mcp.id,
      via,
    )("key.request", { name, machine, reason: "Fixture", minutes: 5 });
    const id = required(asked.items[0].reviewId);
    const [row] = (await reviewer("request.list", { id })).requests;
    await reviewer("request.answer", { id, verdict: "yes" });
    return required(row.approval?.review?.card);
  };
  const pickUp = (id: string, machine: string) =>
    client(agent, id)("key.fetch", { names: [name], machine });
  expect(await request("mcp", "copper-box")).toMatchObject({
    machine: "Zack CLI auf copper-box",
    installation: true,
  });
  await expect(pickUp(cli.id, "copper-box")).resolves.toMatchObject({
    values: { KEY: "invented-mcp" },
  });
  await expect(
    client(agent, cli.id, "api")("key.fetch", { names: [name] }),
  ).resolves.toMatchObject({ values: { KEY: "invented-mcp" } });
  await expect(pickUp(other.id, "copper-box")).rejects.toThrow(noGrant);
  expect(await request("api", "indigo-box")).toMatchObject({
    machine: "Zack CLI auf indigo-box",
    installation: true,
  });
  await expect(pickUp(other.id, "unrelated-box")).resolves.toMatchObject({
    values: { KEY: "invented-mcp" },
  });
});

it("labels an ambiguous MCP machine as reported and leaves an omitted machine unbound", async () => {
  const reviewer = client(member);
  const mcp = await installation(agent, "Demo MCP", undefined, {
    softwareId: "demo-mcp",
  });
  await installation(agent, "Zack CLI auf flint-box");
  const cli = await installation(agent, "Zack CLI auf flint-box · fixture");
  async function ask(name: string, machine?: string) {
    await reviewer("key.create", {
      bundle: name,
      purpose: "Fixture",
      variables: ["KEY"],
    });
    await reviewer("key.set", {
      name: `${name}/KEY`,
      credential: "invented-legacy",
    });
    const asked = await client(
      agent,
      mcp.id,
      "mcp",
    )("key.request", { name, machine, reason: "Fixture", minutes: 5 });
    const id = required(asked.items[0].reviewId);
    const [row] = (await reviewer("request.list", { id })).requests;
    await reviewer("request.answer", { id, verdict: "yes" });
    return row.approval?.review?.card;
  }
  expect(await ask("ambiguous-mcp", "flint-box")).toMatchObject({
    machine: "flint-box",
    installation: false,
  });
  await expect(
    client(agent, cli.id)("key.fetch", {
      names: ["ambiguous-mcp"],
      machine: "flint-box",
    }),
  ).resolves.toMatchObject({ values: { KEY: "invented-legacy" } });
  expect(await ask("unmatched-mcp", "unlisted-box")).toMatchObject({
    machine: "unlisted-box",
    installation: false,
  });
  expect(await ask("any-mcp")).toMatchObject({
    machine: null,
    installation: false,
  });
  await expect(
    client(agent, cli.id)("key.fetch", {
      names: ["any-mcp"],
      machine: "elsewhere",
    }),
  ).resolves.toMatchObject({ values: { KEY: "invented-legacy" } });
});

it("omits read-only installations from extension targets and rejects a direct extension", async () => {
  now = new Date(+now + 3600000);
  const reviewer = client(member);
  const a = client(agent);
  const target = await installation(proofAgent, "read-only-box", undefined, {
    scopes: ["zack:read"],
  });
  const name = "read-only-extension";
  await reviewer("key.create", {
    bundle: name,
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const asked = await a("key.request", { name, reason: "Fixture", minutes: 5 });
  await reviewer("request.answer", {
    id: required(asked.items[0].reviewId),
    verdict: "yes",
  });
  const overview = await reviewer("key.overview", {});
  expect
    .soft(overview.extensionTargets.flatMap(({ id }) => id))
    .not.toContain(target.id);
  await expect(
    reviewer("key.extend", { id: asked.items[0].id, connection: target.id }),
  ).rejects.toThrow(/write access/i);
});

it.each([
  {
    bundle: "writable-installation",
    label: "Zack CLI auf fern-box",
    machine: "fern-box",
    readOnly: true,
  },
  {
    bundle: "normalized-installation",
    label: "Zack CLI auf Pine-Box.example.test · fixture @ a1b2c3",
    machine: "  PINE-BOX.example.test  ",
    readOnly: false,
  },
])(
  "resolves $bundle to the writable registered installation",
  async ({ bundle, label, machine, readOnly }) => {
    const reviewer = client(member);
    const mcp = await installation(agent, "Demo MCP", undefined, {
      softwareId: "demo-mcp",
    });
    const cli = await installation(agent, label);
    if (readOnly)
      await installation(agent, label, undefined, { scopes: ["zack:read"] });
    await reviewer("key.create", {
      bundle,
      purpose: "Fixture",
      variables: ["KEY"],
    });
    await reviewer("key.set", {
      name: `${bundle}/KEY`,
      credential: "invented-match",
    });
    const asked = await client(
      agent,
      mcp.id,
      "mcp",
    )("key.request", {
      name: bundle,
      machine,
      reason: "Fixture",
      minutes: 5,
    });
    const id = required(asked.items[0].reviewId);
    const [row] = (await reviewer("request.list", { id })).requests;
    expect(row.approval?.review?.card).toMatchObject({
      machine: label,
      installation: true,
    });
    expect(
      (await reviewer("key.overview", {})).extensionTargets,
    ).toContainEqual({
      id: cli.id,
      handle: agent.handle,
      machine: label,
    });
    await reviewer("request.answer", { id, verdict: "yes" });
    await expect(
      client(agent, cli.id)("key.fetch", { names: [bundle] }),
    ).resolves.toMatchObject({
      values: { KEY: "invented-match" },
    });
  },
);

it("requires the exact hostname for an automatic fallback release", async () => {
  const reviewer = client(member);
  const mcp = await installation(proofAgent, "Alder MCP", undefined, {
    softwareId: "demo-mcp",
  });
  const a = client(proofAgent, mcp.id, "mcp");
  const pickup = client(proofAgent, mcp.id, "api");
  const bundle = "exact-fallback";
  await reviewer("key.create", {
    bundle,
    purpose: "Fixture",
    variables: ["KEY"],
    lowRisk: true,
  });
  await reviewer("key.set", {
    name: `${bundle}/KEY`,
    credential: "invented-exact",
  });
  await reviewer("key.rule", { bundle, maxMinutes: 5 });
  const asked = await a("key.request", {
    name: bundle,
    machine: "alder-box",
    reason: "Fixture",
    minutes: 5,
  });
  expect(asked.approved).toEqual([`${bundle}/KEY`]);
  expect(asked.items[0].reviewId).toBeNull();
  const fetch = (machine: string) =>
    pickup("key.fetch", { names: [bundle], machine });
  await expect.soft(fetch("ALDER-BOX")).rejects.toThrow(noGrant);
  await expect.soft(fetch("alder-box.example.test")).rejects.toThrow(noGrant);
  await expect(fetch("alder-box")).resolves.toMatchObject({
    values: { KEY: "invented-exact" },
  });
});

it("resolves full hostnames exactly and short aliases only when unique", async () => {
  now = new Date(+now + 3600000);
  const reviewer = client(member);
  const mcp = await installation(agent, "Runner MCP", undefined, {
    softwareId: "demo-mcp",
  });
  const a = client(agent, mcp.id, "mcp");
  const bundle = "fqdn-resolution";
  const prod = "Zack CLI auf runner.prod.example";
  const dev = "Zack CLI auf runner.dev.example";
  const legacy = await installation(agent, "Zack CLI auf runner");
  await reviewer("key.create", {
    bundle,
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const card = async (machine: string) => {
    const asked = await a("key.request", {
      name: bundle,
      machine,
      reason: "Fixture",
      minutes: 5,
    });
    const [row] = (
      await reviewer("request.list", { id: required(asked.items[0].reviewId) })
    ).requests;
    return row.approval?.review?.card;
  };
  expect.soft(await card("runner.dev.example")).toMatchObject({
    machine: "runner.dev.example",
    installation: false,
  });
  await database.db
    .update(schema.agentConnection)
    .set({ revokedAt: now.toISOString() })
    .where(eq(schema.agentConnection.id, legacy.id));
  await installation(agent, prod);
  expect.soft(await card("runner.dev.example")).toMatchObject({
    machine: "runner.dev.example",
    installation: false,
  });
  expect
    .soft(await card("runner"))
    .toMatchObject({ machine: prod, installation: true });

  expect.soft(await card("  RUNNER.PROD.EXAMPLE  ")).toMatchObject({
    machine: prod,
    installation: true,
  });

  await installation(agent, dev);
  expect
    .soft(await card("runner"))
    .toMatchObject({ machine: "runner", installation: false });
  expect(await card("  RUNNER.DEV.EXAMPLE  ")).toMatchObject({
    machine: dev,
    installation: true,
  });
});

it("offers distinct full hostname targets and refuses the release's own destination", async () => {
  const reviewer = client(member);
  const a = client(proofAgent);
  const dev = await installation(proofAgent, "Zack CLI auf Runner.Dev.Example");
  const prod = await installation(
    proofAgent,
    "Zack CLI auf runner.prod.example",
  );
  const bundle = "fqdn-extension";
  await reviewer("key.create", {
    bundle,
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const asked = await a("key.request", {
    name: bundle,
    machine: "runner.dev.example",
    reason: "Fixture",
    minutes: 5,
  });
  await reviewer("request.answer", {
    id: required(asked.items[0].reviewId),
    verdict: "yes",
  });
  const { id } = asked.items[0];
  const overview = await reviewer("key.overview", {});
  const grant = overview.bundles.find((b) => b.name === bundle)?.grants[0];
  expect
    .soft(grant)
    .toMatchObject({ extensionTargetIds: expect.arrayContaining([prod.id]) });
  expect.soft(grant?.extensionTargetIds ?? []).not.toContain(dev.id);
  await expect
    .soft(reviewer("key.extend", { id, connection: dev.id }))
    .rejects.toMatchObject({ code: "forbidden" });
  await expect(
    reviewer("key.extend", { id, connection: prod.id }),
  ).resolves.toMatchObject({
    originId: id,
    machine: "Zack CLI auf runner.prod.example",
  });
});

it("prefers named destinations and keeps only compatible CLI requests on the caller", async () => {
  const reviewer = client(member);
  const created = await reviewer("agent.create", {
    handle: "destination-fixture",
  });
  const [requester] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, created.handle));
  const bundle = "destination-precedence";
  await reviewer("key.create", {
    bundle,
    purpose: "Fixture",
    variables: ["KEY"],
  });
  const prod = "Zack CLI auf prod-box";
  const dev = "Zack CLI auf dev-box";
  const runner = "Zack CLI auf runner";
  const mcp = "Fixture MCP";
  const cases = [
    { labels: [prod, dev], machine: "dev-box", expected: 1 },
    { labels: [prod], machine: "dev-box", expected: null },
    { labels: [runner], machine: "runner.prod.example", expected: 0 },
    { labels: ["FixtureConsole @ a1b2c3"], machine: "dev-box", expected: 0 },
    { labels: [mcp, runner], machine: "runner.dev.example", expected: null },
    { labels: [mcp, runner], machine: "runner", expected: 1 },
    {
      labels: [mcp, runner, "Zack CLI auf runner · second"],
      machine: "runner",
      expected: null,
    },
  ];
  for (const { labels, machine, expected } of cases) {
    now = new Date(+now + 3600000);
    const connections = [];
    for (const label of labels)
      connections.push(
        await installation(requester, label, undefined, {
          softwareId: label === mcp ? "fixture-mcp" : "zack-cli",
        }),
      );
    const asked = await client(
      requester,
      connections[0].id,
      labels[0] === mcp ? "mcp" : "cli",
    )("key.request", { name: bundle, machine, reason: "Fixture", minutes: 5 });
    const batch = (await reviewer("key.leases", { bundle })).find(
      ({ lease }) => lease.batchId === asked.id,
    );
    expect
      .soft(batch?.lease, `${labels[0]} requested ${machine}`)
      .toMatchObject({
        machine: expected === null ? machine : labels[expected],
        connectionId: expected === null ? null : connections[expected].id,
      });
    await database.db
      .update(schema.agentConnection)
      .set({ revokedAt: now.toISOString() })
      .where(eq(schema.agentConnection.agentId, requester.id));
  }
});
