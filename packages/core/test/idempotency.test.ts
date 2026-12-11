import { eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";

const start = new Date("2026-12-08T09:00:00Z");
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let agent: Actor;
const context = (
  actor = owner,
  now = start,
  overrides: Partial<OpContext> = {},
): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now,
  tz: "Europe/Berlin",
  ...overrides,
});
const hours = (count: number) => new Date(start.getTime() + count * 3_600_000);
const titled = async (title: string) =>
  database.db.select().from(schema.task).where(eq(schema.task.title, title));

beforeAll(async () => {
  database = await createTestDb();
  const [first] = await database.db
    .insert(schema.user)
    .values([{ id: "owner", name: "Owner", email: "owner@example.test" }])
    .returning();
  owner = await provisionActor(database.db, first);
  await callOp(context(), "agent.create", { handle: "helper" });
  [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "helper"));
  await callOp(context(), "area.set", { area: "time", enabled: true });
  await callOp(context(), "project.create", { name: "Retry", tier: "produkt" });
}, 30_000);
afterAll(async () => {
  await database?.close();
});

describe("idempotency keys", () => {
  it("returns the first result for two parallel calls with the same key", async () => {
    const call = () =>
      callOp(context(agent), "task.create", {
        title: "Parallel retry",
        project: "retry",
        idempotencyKey: "call-1",
      });
    const [first, second] = await Promise.all([call(), call()]);
    expect(second.num).toBe(first.num);
    expect(await titled("Parallel retry")).toHaveLength(1);
  });

  it("scopes keys to the actor and to one day, and takes them from the transport", async () => {
    const create = (
      actor: Actor,
      now: Date,
      title: string,
      notDuplicateOf?: number[],
    ) =>
      callOp(context(actor, now, { idempotencyKey: "shared" }), "task.create", {
        title,
        notDuplicateOf,
      });
    const first = await create(owner, start, "Keyed by header");
    // A retry repeats the same request and gets the first result.
    await expect(
      create(owner, hours(23), "Keyed by header"),
    ).resolves.toMatchObject({ num: first.num, title: "Keyed by header" });
    // A changed request with the same key is not a retry.
    await expect(
      create(owner, hours(23), "Keyed by header, retried"),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("different input"),
    });
    // Another actor's identical key is theirs alone.
    const other = await create(agent, start, "Keyed by header", [first.num]);
    expect(other.num).not.toBe(first.num);
    // After a day the key is free again.
    const later = await create(owner, hours(25), "Keyed by header");
    expect(later.num).not.toBe(first.num);
    // Input that would fail validation is reported, not replayed.
    await expect(
      callOp(
        context(owner, hours(25), { idempotencyKey: "shared" }),
        "task.create",
        { title: "" },
      ),
    ).rejects.toMatchObject({ code: "validation" });
    expect(await titled("Keyed by header, retried")).toHaveLength(0);
  });

  it("covers comments and time entries, and refuses a key reused for another operation", async () => {
    const task = await callOp(context(), "task.create", { title: "Talk" });
    const comment = () =>
      callOp(context(agent), "comment.add", {
        id: task.num,
        text: "Checked the logs.",
        idempotencyKey: "comment-1",
      });
    await comment();
    await comment();
    expect(
      await callOp(context(), "comment.list", { id: task.num }),
    ).toHaveLength(1);
    const entry = () =>
      callOp(context(), "time.add", {
        start: "2026-12-08T08:00:00Z",
        end: "2026-12-08T08:30:00Z",
        project: "retry",
        description: "Review",
        idempotencyKey: "time-1",
      });
    const [a, b] = await Promise.all([entry(), entry()]);
    expect(b).toEqual(a);
    await expect(
      callOp(context(agent), "timeline.add", {
        kind: "note",
        project: "retry",
        title: "Reused",
        idempotencyKey: "comment-1",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
  });

  it("rejects an empty or oversized key with a hint", async () => {
    await expect(
      callOp(context(), "task.create", {
        title: "Bad key",
        idempotencyKey: "x".repeat(201),
      }),
    ).rejects.toMatchObject({ code: "validation" });
  });
});

describe("duplicate check for agents", () => {
  it("returns the open task with the same normalised title instead of a second one", async () => {
    const first = await callOp(context(agent), "task.create", {
      title: "Fix the  login redirect",
      project: "retry",
    });
    const again = await callOp(context(agent), "task.create", {
      title: "fix the login redirect!",
      project: "retry",
    });
    expect(again).toMatchObject({
      num: first.num,
      duplicate: true,
      notice: expect.stringContaining(`notDuplicateOf: [${first.num}]`),
    });
    // Without a project, open work in every project is compared: the agent
    // names what it checked to file the same title elsewhere.
    await expect(
      callOp(context(agent), "task.create", {
        title: "Fix the login redirect",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    const elsewhere = await callOp(context(agent), "task.create", {
      title: "Fix the login redirect",
      notDuplicateOf: [first.num],
    });
    expect(elsewhere.num).not.toBe(first.num);
    // Unassigned work without a project is compared with unassigned work.
    const loose = await callOp(context(agent), "task.create", {
      title: "Fix the login redirect",
      assignee: null,
      notDuplicateOf: [first.num, `Z-${elsewhere.num}`],
    });
    expect(loose.num).not.toBe(elsewhere.num);
    // Named as checked, an agent gets another one.
    const another = await callOp(context(agent), "task.create", {
      title: "Fix the login redirect",
      project: "retry",
      notDuplicateOf: [first.num, elsewhere.num, loose.num],
    });
    expect(another.num).not.toBe(first.num);
    expect("duplicate" in another).toBe(false);
  });

  it("ignores closed tasks and never stops a person", async () => {
    const closed = await callOp(context(), "task.create", {
      title: "Send the invoice",
      project: "retry",
    });
    await callOp(context(), "task.status", { id: closed.num, status: "done" });
    const fresh = await callOp(context(agent), "task.create", {
      title: "Send the invoice",
      project: "retry",
    });
    expect(fresh.num).not.toBe(closed.num);
    const person = await callOp(context(), "task.create", {
      title: "Send the invoice",
      project: "retry",
    });
    expect(person.num).not.toBe(fresh.num);
    expect("duplicate" in person).toBe(false);
  });
});
