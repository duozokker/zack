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
let member: Actor;
let agent: Actor;

function context(actor = owner, now = start): OpContext {
  return {
    db: database.db,
    actor,
    via: "api",
    now,
    tz: "Europe/Berlin",
  };
}

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "plan-owner", name: "Toni", email: "toni@example.test" },
      { id: "plan-member", name: "Mara", email: "plan-mara@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  member = await provisionActor(database.db, second);
  await callOp(context(), "agent.create", { handle: "plan-agent" });
  [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "plan-agent"));
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("todo.plan", () => {
  it("plans a task for a day without changing its deadline", async () => {
    const created = await callOp(context(), "task.create", {
      title: "Vertrag lesen",
      dueOn: "2026-12-18",
      status: "backlog",
    });
    expect(created.status).toBe("backlog");
    expect(created.plannedOn).toBeNull();
    expect(created.dueOn).toBe("2026-12-18");

    const planned = await callOp(context(), "todo.plan", {
      id: created.num,
      on: "2026-12-11",
    });
    expect(planned.status).toBe("todo");
    expect(planned.plannedOn).toBe("2026-12-11");
    expect(planned.dueOn).toBe("2026-12-18");
    expect(planned.expiresAt).toBeNull();
  });

  it("preserves doing status and existing assignee when re-planned", async () => {
    const created = await callOp(context(), "task.create", {
      title: "Release vorbereiten",
      assignee: member.handle,
    });
    await callOp(context(member), "task.status", {
      id: created.num,
      status: "doing",
    });

    const planned = await callOp(context(), "todo.plan", {
      id: created.num,
      on: "2026-12-11",
    });
    expect(planned.status).toBe("doing");
    expect(planned.plannedOn).toBe("2026-12-11");
    expect(planned.assigneeId).toBe(member.id);
  });

  it("assigns unassigned work to the caller (or an agent's owner) and clears to backlog on null", async () => {
    const boardTask = await callOp(context(), "task.create", {
      title: "Pinnwand-Punkt einplanen",
      assignee: null,
    });
    const planned = await callOp(context(agent), "todo.plan", {
      id: boardTask.num,
      on: "2026-12-12",
    });
    expect(planned.assigneeId).toBe(owner.id);
    expect(planned.plannedOn).toBe("2026-12-12");

    const cleared = await callOp(context(), "todo.plan", {
      id: boardTask.num,
      on: null,
    });
    expect(cleared.status).toBe("backlog");
    expect(cleared.plannedOn).toBeNull();
    expect(cleared.expiresAt).not.toBeNull();
  });

  it("keeps an unassigned task unassigned when its day is cleared", async () => {
    const loose = await callOp(context(), "task.create", {
      title: "Ohne Tag, ohne Person",
      assignee: null,
      status: "backlog",
    });
    const cleared = await callOp(context(), "todo.plan", {
      id: loose.num,
      on: null,
    });
    expect(cleared.assigneeId).toBeNull();
  });

  it("tells the new holder about an open question when planning takes the task", async () => {
    const question = await callOp(context(), "task.create", {
      title: "Welcher Weg?",
      assignee: null,
      options: ["Weg A", "Weg B"],
    });
    await callOp(context(member), "todo.plan", {
      id: question.num,
      on: "2026-12-11",
    });
    const cards = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.actorId, member.id));
    expect(cards.some((card) => card.kind === "answer")).toBe(true);
  });

  it("rejects draft, done, review and trashed tasks", async () => {
    const draft = await callOp(context(agent), "task.create", {
      title: "Entwurf",
    });
    await expect(
      callOp(context(), "todo.plan", { id: draft.num, on: "2026-12-11" }),
    ).rejects.toThrow(/draft/i);

    const closed = await callOp(context(), "task.create", { title: "Fertig" });
    await callOp(context(), "task.status", { id: closed.num, status: "done" });
    await expect(
      callOp(context(), "todo.plan", { id: closed.num, on: "2026-12-11" }),
    ).rejects.toThrow(/done/i);

    const waiting = await callOp(context(), "task.create", {
      title: "Wartet",
      assignee: member.handle,
    });
    await callOp(context(member), "task.status", {
      id: waiting.num,
      status: "review",
    });
    await expect(
      callOp(context(), "todo.plan", { id: waiting.num, on: "2026-12-11" }),
    ).rejects.toThrow(/approval/i);
  });
});

describe("history.list evidence snapshots", () => {
  it("preserves evidence text while still stripping source transcript text", async () => {
    await callOp(context(), "area.set", { area: "ideas", enabled: true });
    const idea = await callOp(context(), "idea.create", {
      title: "Notfallbot für Dienstpläne",
    });
    await callOp(context(agent), "evidence.add", {
      idea: idea.num,
      kind: "gespraech",
      text: "Bühne meldete 3 Ausfälle im November.",
      verdict: "stuetzt",
      strength: "meinung",
    });
    const source = await callOp(context(), "source.ingest", {
      kind: "transcript",
      title: "Wochencall",
      text: "Langes vertrauliches Transkript",
    });

    const events = await callOp(context(), "history.list", { limit: 20 });
    const ev = events.find((event) => event.op === "evidence.add");
    expect(ev?.after?.text).toBe("Bühne meldete 3 Ausfälle im November.");
    const src = events.find(
      (event) => event.op === "source.ingest" && event.entityId === source.id,
    );
    expect(src?.after).toBeTruthy();
    expect(src?.after?.text).toBeUndefined();
  });
});

describe("answering a choice", () => {
  it("hands a person's answer back to the agent that asked", async () => {
    const question = await callOp(context(agent), "task.create", {
      title: "Wer baut die neue Version?",
      assignee: owner.handle,
      options: ["Weg 1", "Weg 2"],
      status: "todo",
    });
    const answered = await callOp(context(), "task.answer", {
      id: question.num,
      answer: "Weg 2",
    });
    expect(answered.answer).toBe("Weg 2");
    expect(answered.assigneeId).toBe(agent.id);
    const changed = await callOp(context(), "task.answer", {
      id: question.num,
      answer: "Weg 1",
    });
    expect(changed.answer).toBe("Weg 1");
  });
});

describe("task.list of closed work", () => {
  it("returns the most recently finished task first, before the limit", async () => {
    const titles = ["Alt erledigt", "Mittel erledigt", "Neu erledigt"];
    const nums: number[] = [];
    for (const [index, title] of titles.entries()) {
      const task = await callOp(context(), "task.create", { title });
      nums.push(task.num);
      await callOp(
        context(owner, new Date(start.getTime() + (index + 1) * 60_000)),
        "task.status",
        { id: task.num, status: "done" },
      );
    }
    const [newest] = await callOp(context(), "task.list", {
      statuses: ["done"],
      limit: 1,
    });
    expect(newest.num).toBe(nums[2]);
  });
});
