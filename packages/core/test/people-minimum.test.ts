import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it } from "vitest";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import { waitingCards } from "../src/inbox-cards.ts";
import {
  type Actor,
  callOp,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";

/**
 * A person needs nothing but a title. What they leave empty reaches agents
 * as null, never as an empty string that reads like content, and the Inbox
 * still counts the task as one waiting card.
 */

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let colleague: Actor;
let helper: Actor;
const context = (actor: Actor): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now: new Date(),
});
const pile = async (actor: Actor) =>
  waitingCards(
    await callOp(context(actor), "inbox.list", { includeAllKinds: true }),
  );

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Owner", email: "owner@example.test" },
      { id: "colleague", name: "Colleague", email: "colleague@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  colleague = await provisionActor(database.db, second);
  // The first person's sign-up sets the default areas; switch all on after.
  await enableTestAreas(database.db);
  await callOp(context(owner), "agent.create", { handle: "helper" });
  [helper] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "helper"));
}, 30_000);
afterAll(async () => {
  await database?.close();
});

it("takes a task from a title to done without asking for anything else", async () => {
  const task = await callOp(context(owner), "task.create", {
    title: "Rechnung prüfen",
    body: "",
  });
  // An agent reads what the person left empty as null.
  const read = await callOp(context(helper), "task.get", { id: task.num });
  expect(read).toMatchObject({
    title: "Rechnung prüfen",
    body: null,
    dueOn: null,
    blocker: null,
    project: null,
  });

  await callOp(context(owner), "task.assign", {
    id: task.num,
    assignee: colleague.handle,
  });
  const [card] = await pile(colleague);
  expect(card).toMatchObject({ key: `task:${task.id}`, role: "blocker" });
  expect(await pile(colleague)).toHaveLength(1);

  // Handing it over: the card moves with the task.
  await callOp(context(colleague), "task.assign", {
    id: task.num,
    assignee: owner.handle,
  });
  expect(await pile(colleague)).toHaveLength(0);
  expect((await pile(owner)).map((card) => card.key)).toEqual([
    `task:${task.id}`,
  ]);

  // Emptying the body through the API stores null, not an empty string.
  await callOp(context(owner), "task.update", { id: task.num, body: "  " });
  await callOp(context(owner), "task.status", {
    id: task.num,
    status: "done",
  });
  expect(await pile(owner)).toHaveLength(0);
  expect(
    await callOp(context(helper), "task.get", { id: task.num }),
  ).toMatchObject({ status: "done", body: null });
});

it("lets any person close a big task and restore one from the trash without a reason", async () => {
  const big = await callOp(context(owner), "task.create", {
    title: "Umzug planen",
    weight: "big",
    assignee: colleague.handle,
  });
  await expect(
    callOp(context(colleague), "task.status", { id: big.num, status: "done" }),
  ).resolves.toMatchObject({ status: "done" });

  const thrown = await callOp(context(owner), "task.create", {
    title: "Alte Notiz",
  });
  await callOp(context(owner), "task.status", {
    id: thrown.num,
    status: "trash",
  });
  await expect(
    callOp(context(owner), "task.restore", { id: thrown.num }),
  ).resolves.toMatchObject({ status: "backlog" });
  const { comments } = await callOp(context(helper), "task.get", {
    id: thrown.num,
  });
  expect(comments).toEqual([]);
});

it("stores an idea decision left without text as null", async () => {
  const idea = await callOp(context(owner), "idea.create", {
    title: "Newsletter einstellen",
  });
  const decided = await callOp(context(owner), "idea.decide", {
    id: idea.num,
    decision: "geparkt",
    learning: "  ",
    revisitTrigger: "",
  });
  expect(decided).toMatchObject({
    stage: "geparkt",
    decisionReason: null,
    decisionLearning: null,
    revisitTrigger: null,
  });
});
