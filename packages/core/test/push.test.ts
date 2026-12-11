import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  FakeExtractor,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let toni: Actor;
let jonas: Actor;
let agent: Actor;
const send = vi.fn<NonNullable<OpContext["push"]>["send"]>();
const jobs: Promise<void>[] = [];
const context = (actor: Actor): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now: new Date("2026-12-07T12:00:00Z"),
  push: { publicKey: "test-key", origin: "https://zack.example.test", send },
  background: (job) => jobs.push(job),
});

function subscription(name: string) {
  return {
    endpoint: `https://fcm.googleapis.com/fcm/send/${encodeURIComponent(name)}`,
    p256dh: "A".repeat(87),
    auth: "B".repeat(22),
    device: name,
  };
}

async function notifications() {
  await Promise.all(jobs.splice(0));
  const delivered = send.mock.calls.map(([device, payload, topic]) => ({
    actorId: device.actorId,
    device: device.device,
    topic,
    payload: JSON.parse(payload),
  }));
  send.mockClear();
  return delivered;
}

beforeAll(async () => {
  database = await createTestDb();
  const accounts = await database.db
    .insert(schema.user)
    .values([
      { id: "toni", name: "Toni", email: "toni@example.test" },
      { id: "jonas", name: "Jonas", email: "jonas@example.test" },
    ])
    .returning();
  toni = await provisionActor(database.db, accounts[0]);
  await enableTestAreas(database.db);
  jonas = await provisionActor(database.db, accounts[1]);
  await callOp(context(toni), "agent.create", { handle: "helper" });
  [agent] = (await database.db.select().from(schema.actor)).filter(
    (row) => row.handle === "helper",
  );
}, 30_000);
beforeEach(() => {
  send.mockReset();
  send.mockResolvedValue(201);
});
afterAll(async () => {
  await database?.close();
});

it("scopes devices to humans, redacts subscription credentials, and removes expired registrations", async () => {
  const local = context(toni);
  const remote = context(jonas);
  const phone = subscription("phone");
  const saved = await callOp(local, "push.subscribe", phone);
  expect(await callOp(local, "push.subscribe", phone)).toEqual(saved);
  expect(saved).not.toHaveProperty("auth");
  expect(saved).not.toHaveProperty("endpoint");
  expect(saved).not.toHaveProperty("p256dh");
  expect(await callOp(remote, "push.list", {})).toEqual({
    publicKey: "test-key",
    devices: [],
  });
  await expect(callOp(remote, "push.subscribe", phone)).rejects.toMatchObject({
    code: "conflict",
  });
  await expect(callOp(context(agent), "push.list", {})).rejects.toMatchObject({
    code: "forbidden",
  });
  await expect(
    callOp(local, "push.subscribe", {
      ...phone,
      endpoint: "https://fcm.googleapis.com.localhost/send",
    }),
  ).rejects.toMatchObject({ code: "validation" });
  expect(
    await callOp(remote, "push.unsubscribe", { id: saved.id }),
  ).toMatchObject({
    removed: false,
    eventId: null,
  });
  await expect(
    callOp(remote, "push.test", { id: saved.id }),
  ).rejects.toMatchObject({ code: "not_found" });

  const desktop = await callOp(
    local,
    "push.subscribe",
    subscription("desktop"),
  );
  send.mockResolvedValueOnce(500);
  expect(await callOp(local, "push.test", { id: saved.id })).toEqual({
    queued: true,
  });
  const test = await notifications();
  expect(test.map((message) => message.device)).toEqual(["phone"]);
  expect(test[0].payload.notification.navigate).toBe(
    "https://zack.example.test/inbox",
  );
  expect((await callOp(local, "push.list", {})).devices).toHaveLength(2);

  for (const [device, status] of [
    [saved, 404],
    [desktop, 410],
  ] as const) {
    send.mockResolvedValueOnce(status);
    await callOp(local, "push.test", { id: device.id });
    await notifications();
  }
  expect((await callOp(local, "push.list", {})).devices).toEqual([]);

  const reenabled = await callOp(local, "push.subscribe", phone);
  expect(reenabled.id).not.toBe(saved.id);
  expect(
    await callOp(local, "push.unsubscribe", { id: reenabled.id }),
  ).toMatchObject({ removed: true, irreversible: [expect.any(String)] });
  expect(
    await callOp(local, "push.unsubscribe", { id: reenabled.id }),
  ).toMatchObject({ removed: false, eventId: null });
  const history = await database.db.select().from(schema.event);
  expect(JSON.stringify(history)).not.toContain(phone.endpoint);
  expect(JSON.stringify(history)).not.toContain(phone.auth);
});

it("routes personal task events to the right recipients and suppresses self-notifications", async () => {
  const author = context(toni);
  const colleague = context(jonas);
  const helper = context(agent);
  await callOp(author, "push.subscribe", subscription("Toni"));
  await callOp(colleague, "push.subscribe", subscription("Jonas"));
  await callOp(colleague, "push.subscribe", subscription("Jonas phone"));

  const task = await callOp(author, "task.create", {
    title: "Test assignment",
    assignee: jonas.handle,
    options: ["Ja", "Nein"],
  });
  const assigned = await notifications();
  expect(assigned.map(({ device }) => device).sort()).toEqual([
    "Jonas",
    "Jonas phone",
  ]);
  const assignment = assigned[0];
  expect(assignment.payload).toEqual({
    web_push: 8030,
    notification: {
      title: "New task for you",
      body: `Z-${task.num} · Test assignment`,
      navigate: `https://zack.example.test/inbox?t=${task.num}`,
      icon: "/icons/icon-192.png",
      lang: "en",
      tag: `zack-task-${task.num}`,
      // The assigned and the answer row are one card in the pile.
      app_badge: "1",
    },
  });
  async function expectPush(
    title: string,
    recipient: Actor,
    taskNum = task.num,
  ) {
    const delivered = await notifications();
    expect(delivered).toHaveLength(recipient === jonas ? 2 : 1);
    for (const message of delivered) {
      expect(message.actorId).toBe(recipient.id);
      expect(message.payload.notification).toMatchObject({
        title,
        tag: `zack-task-${taskNum}`,
      });
      if (taskNum === task.num) expect(message.topic).toBe(assignment.topic);
    }
  }

  await callOp(colleague, "comment.add", {
    id: task.num,
    text: `@${jonas.handle} @${toni.handle}`,
  });
  await expectPush("You were mentioned", toni);
  await callOp(helper, "task.update", {
    id: task.num,
    title: "Suggested edit",
  });
  await expectPush("Suggestion awaiting approval", jonas);
  await callOp(author, "task.block", {
    id: task.num,
    text: "Waiting for a reply.",
  });
  expect(await notifications()).toEqual([]);
  await callOp(author, "task.unblock", { id: task.num });
  await expectPush("Blocker cleared", jonas);
  await callOp(author, "task.unblock", { id: task.num });
  expect(await notifications()).toEqual([]);
  await callOp(colleague, "task.answer", { id: task.num, answer: "Ja" });
  await expectPush("Your question was answered", toni);
  await callOp(colleague, "task.answer", { id: task.num, answer: "Ja" });
  expect(await notifications()).toEqual([]);
  await callOp(colleague, "task.decline", { id: task.num });
  await expectPush("Task handed back", toni);

  // A record (the agent's own work) waits for nobody and is not pushed.
  await callOp(helper, "task.create", { title: "A record" });
  expect(await notifications()).toEqual([]);
  // So is a draft Toni's own agent proposes to Toni (inbox-cards.ts
  // ownAgentDraft): it waits for nobody until Toni looks.
  await callOp(helper, "task.create", {
    title: "A proposal",
    assignee: "toni",
  });
  expect(await notifications()).toEqual([]);
  const draft = await callOp(helper, "task.create", {
    title: "A draft",
    assignee: jonas.handle,
  });
  await expectPush("Draft awaiting approval", jonas, draft.num);
  const review = await callOp(colleague, "task.create", {
    title: "A big task",
    assignee: jonas.handle,
    weight: "big",
  });
  expect(await notifications()).toEqual([]);
  // A person finishing a big task closes it; sending it to review asks the owner.
  await callOp(colleague, "task.status", {
    id: review.num,
    status: "review",
  });
  await expectPush("Task awaiting approval", toni, review.num);
});

it("never waits for delivery to finish before committing the task", async () => {
  const { promise, reject } = Promise.withResolvers<number>();
  send.mockImplementationOnce(() => promise);
  const result = await callOp(context(jonas), "task.create", {
    title: "The relay is down",
    assignee: toni.handle,
  });
  expect(jobs).toHaveLength(1);
  expect(
    (await callOp(context(toni), "inbox.list", { includeAllKinds: true })).some(
      (item) => item.task === result.num,
    ),
  ).toBe(true);
  await vi.waitFor(() => expect(send).toHaveBeenCalledOnce());
  reject(new Error("relay unreachable"));
  await notifications();
});

it("pushes an extracted draft to the uploader once the approval card commits", async () => {
  const [uploader] = await database.db
    .insert(schema.actor)
    .values({
      kind: "human",
      handle: "uploader",
      name: "Uploader",
    })
    .returning();
  const author = context(uploader);
  const device = await callOp(
    author,
    "push.subscribe",
    subscription("Uploader"),
  );
  const text = "Bitte das Angebot prüfen.";
  const source = await callOp(
    {
      ...author,
      extractor: new FakeExtractor({
        tasks: [{ title: "Angebot prüfen", evidence: text }],
        timeline: [],
      }),
    },
    "source.ingest",
    { kind: "transcript", title: "Angebotsrunde", text },
  );
  await Promise.all(jobs.splice(0));
  const delivered = await notifications();
  const inbox = await callOp(author, "inbox.list", { includeAllKinds: true });
  const draft = inbox.find((item) => item.sourceId === source.id);
  expect(draft).toMatchObject({ kind: "draft", title: "Angebot prüfen" });
  expect(delivered).toEqual([
    expect.objectContaining({
      actorId: uploader.id,
      payload: expect.objectContaining({
        notification: expect.objectContaining({
          title: "Draft awaiting approval",
          navigate: `https://zack.example.test/inbox?t=${draft?.task}`,
        }),
      }),
    }),
  ]);
  await callOp(author, "push.unsubscribe", { id: device.id });
});

it("notifies the colleague who re-asked with identical options when the creator answers", async () => {
  const creator = context(toni);
  const [questionAuthor] = await database.db
    .insert(schema.actor)
    .values({
      kind: "human",
      handle: "question-author",
      name: "Question Author",
    })
    .returning();
  const colleague = context(questionAuthor);
  await callOp(colleague, "push.subscribe", subscription("Question author"));
  const task = await callOp(creator, "task.create", {
    title: "Choose a plan",
    options: ["Alpha", "Beta"],
  });
  await callOp(creator, "task.answer", { id: task.num, answer: "Alpha" });
  await callOp(colleague, "task.update", {
    id: task.num,
    options: ["Alpha", "Beta"],
  });
  await callOp(creator, "task.update", { id: task.num, priority: "low" });
  expect(await notifications()).toEqual([]);
  await callOp(creator, "task.answer", { id: task.num, answer: "Alpha" });
  const delivered = await notifications();
  expect(delivered).toHaveLength(1);
  for (const message of delivered) {
    expect(message.actorId).toBe(questionAuthor.id);
    expect(message.payload.notification.title).toBe(
      "Your question was answered",
    );
  }
});
