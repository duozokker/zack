import { randomUUID } from "node:crypto";
import { and, eq, isNull } from "drizzle-orm";
import { afterAll, beforeEach, describe, expect, it, vi } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { waitingCards } from "../src/inbox-cards.ts";
import { type Actor, callOp, type OpContext, schema } from "../src/index.ts";

/** Who may not see any task: stands for a private one (request-access.ts). */
const hidden = vi.hoisted(() => new Set<string>());
vi.mock("../src/ops/request-access.ts", async (original) => {
  const actual =
    await original<typeof import("../src/ops/request-access.ts")>();
  return {
    ...actual,
    canSeeRequestTask: async (
      ...[ctx, task]: Parameters<typeof actual.canSeeRequestTask>
    ) => !hidden.has(ctx.actor.id) && actual.canSeeRequestTask(ctx, task),
  };
});

/**
 * Work that stops reaches the person who gave it: one card, for the one who
 * can act, gone when the work goes on.
 */

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let toni: Actor;
let jonas: Actor;
/** Toni's agent, which Jonas also gives work to. */
let helper: Actor;

const base = Date.parse("2026-07-06T08:00:00Z");
const ctx = (actor: Actor, days = 0): OpContext => ({
  actor,
  db: database.db,
  via: "api",
  now: new Date(base + days * 86_400_000),
});
const inbox = async (actor: Actor, days = 0) =>
  waitingCards(
    await callOp(ctx(actor, days), "inbox.list", { bundles: true }),
    ctx(actor, days).now,
  ).map(({ rows }) => rows[0]);
const kinds = async (actor: Actor, days = 0) =>
  (await inbox(actor, days)).map(({ kind }) => kind);
const about = async (actor: Actor, task: number, days = 0) =>
  (await inbox(actor, days)).filter((row) => row.task === task);
const stand = {
  goal: "The export runs.",
  done: "Checked the export.",
  next: "Ask for the access.",
  where: "Task history",
  open: "Nothing else.",
};

const databases: (typeof database)[] = [];
beforeEach(async () => {
  database = await createTestDb();
  databases.push(database);
  [owner, toni, jonas] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", name: "Olga", handle: "olga" },
      { kind: "human", name: "Toni", handle: "toni" },
      { kind: "human", name: "Jonas", handle: "jonas" },
    ])
    .returning();
  [helper] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      name: "Helper",
      handle: "helper",
      ownerId: toni.id,
      workFrom: "anyone",
    })
    .returning();
}, 30_000);
afterAll(async () => {
  for (const item of databases) await item.close();
});

const give = (from: Actor, to: Actor, title: string, extra = {}) =>
  callOp(ctx(from), "task.create", { title, assignee: to.handle, ...extra });

describe("a run that ends blocked", () => {
  it("is one card for whoever gave the task, and resolving it queues the task again", async () => {
    const worker = {
      workerId: randomUUID(),
      machine: "worker",
      platform: "linux",
      version: "fixture",
      harnesses: ["fixture"],
      dailyCap: 20,
      concurrency: 1,
      allowedDirectories: 0,
    };
    await callOp(ctx(helper), "worker.pulse", worker);
    const task = await give(jonas, helper, "Export prüfen");
    const queued = async () =>
      (
        await callOp(ctx(helper), "worker.queue", { workerId: worker.workerId })
      ).tasks.map(({ num }) => num);
    const run = await callOp(ctx(helper), "run.start", {
      task: task.num,
      executor: "fixture",
      runner: worker.workerId,
      workerId: worker.workerId,
    });
    const turn = {
      id: run.id,
      runner: run.runner,
      turnLeaseId: run.turnLeaseId ?? undefined,
    };
    await callOp(ctx(helper), "run.heartbeat", { ...turn, launch: true });
    const reason = "The shop refuses the password; I need a new one.";
    await callOp(ctx(helper), "run.finish", {
      ...turn,
      outcome: "blocked",
      evidence: reason,
      bullets: ["Read the export settings"],
    });
    expect(await queued()).not.toContain(task.num);

    const cards = await about(jonas, task.num);
    expect(cards).toMatchObject([
      { kind: "mention", commentKind: "blocker", comment: reason },
    ]);
    // Not the agent's person, who did not give it, nor the workspace owner.
    expect(await inbox(toni)).toEqual([]);
    expect(await inbox(owner)).toEqual([]);
    // The reason is said once on the task.
    const comments = await callOp(ctx(jonas), "comment.list", { id: task.num });
    expect(
      comments.filter(({ body }) => body.includes("refuses the password")),
    ).toHaveLength(1);

    await callOp(ctx(jonas), "task.unblock", {
      id: task.num,
      comment: cards[0].commentId ?? undefined,
    });
    expect(await about(jonas, task.num)).toEqual([]);
    expect(await queued()).toContain(task.num);
  });
});

describe("a task an agent holds and nobody does", () => {
  it("asks its giver before it lapses, not the agent", async () => {
    const task = await give(jonas, helper, "Altes Archiv sichten", {
      status: "backlog",
    });
    await callOp(ctx(owner, 8), "sweep", {});
    // Named after who holds it, not after the giver who reads the card.
    expect(await about(jonas, task.num, 8)).toMatchObject([
      { kind: "expiry", from: "helper", fromKind: "agent" },
    ]);
    expect(await kinds(helper, 8)).not.toContain("expiry");
    await callOp(ctx(owner, 9), "sweep", {});
    expect(await about(jonas, task.num, 9)).toHaveLength(1);
    await callOp(ctx(jonas, 10), "task.extend", { id: task.num });
    expect(await about(jonas, task.num, 10)).toEqual([]);
  });

  it("leaves what the agent noted for itself with the agent", async () => {
    const task = await callOp(ctx(helper), "task.create", {
      title: "Notizen ordnen",
      confirmed: true,
      status: "backlog",
    });
    await callOp(ctx(owner, 8), "sweep", {});
    expect(await about(toni, task.num, 8)).toEqual([]);
    expect(await kinds(helper, 8)).toContain("expiry");
  });

  it("gives a card that already went to the agent to the giver, with the full week", async () => {
    const task = await give(jonas, helper, "Alte Karte", { status: "backlog" });
    await database.db.insert(schema.inboxItem).values({
      actorId: helper.id,
      kind: "expiry",
      taskId: task.id,
      createdAt: ctx(owner, 8).now.toISOString(),
    });
    await callOp(ctx(owner, 15.5), "sweep", {});
    expect(
      await callOp(ctx(jonas), "task.get", { id: task.num }),
    ).toMatchObject({ status: "backlog" });
    expect(await about(jonas, task.num, 15.5)).toHaveLength(1);
    expect(await kinds(helper, 15.5)).not.toContain("expiry");
    await callOp(ctx(owner, 23), "sweep", {});
    expect(
      await callOp(ctx(jonas), "task.get", { id: task.num }),
    ).toMatchObject({ status: "trash" });
  });

  it("still asks a person about the task they hold", async () => {
    const task = await give(jonas, toni, "Tonis Aufgabe", {
      status: "backlog",
    });
    await callOp(ctx(owner, 8), "sweep", {});
    expect((await about(toni, task.num, 8)).map(({ kind }) => kind)).toContain(
      "expiry",
    );
    expect(await about(jonas, task.num, 8)).toEqual([]);
  });
});

describe("a task set to review", () => {
  it.each(["easy", "hard", "big"] as const)(
    "asks whoever gave the %s task, and nobody else",
    async (weight) => {
      const task = await give(jonas, toni, "Angebot schreiben", { weight });
      await callOp(ctx(toni), "task.status", {
        id: task.num,
        status: "review",
      });
      expect(await about(jonas, task.num)).toMatchObject([
        { kind: "approval", from: "toni" },
      ]);
      expect(await inbox(owner)).toEqual([]);
      await callOp(ctx(jonas), "task.approve", { id: task.num });
      expect(await about(jonas, task.num)).toEqual([]);
    },
  );

  it("asks nobody about work nobody else gave", async () => {
    const task = await give(toni, toni, "Eigene Notiz");
    await callOp(ctx(toni), "task.status", { id: task.num, status: "review" });
    expect(await inbox(toni)).toEqual([]);
    expect(await inbox(owner)).toEqual([]);
  });

  it("asks who put it on the board when somebody took it from there", async () => {
    const task = await callOp(ctx(jonas), "task.create", {
      title: "Vom Brett",
      assignee: null,
    });
    await callOp(ctx(toni), "task.claim", { id: task.num });
    await callOp(ctx(toni), "task.status", { id: task.num, status: "review" });
    expect(await about(jonas, task.num)).toMatchObject([{ kind: "approval" }]);
  });
});

describe("a task its giver may no longer see", () => {
  it("tells them nothing about it", async () => {
    const task = await give(jonas, toni, "Vertraulich");
    hidden.add(jonas.id);
    await callOp(ctx(toni), "task.block", {
      id: task.num,
      text: "The file is missing.",
    });
    await callOp(ctx(toni), "task.unblock", { id: task.num });
    await callOp(ctx(toni), "task.status", { id: task.num, status: "review" });
    hidden.clear();
    expect(await inbox(jonas)).toEqual([]);
    // Somebody has to decide: the workspace owner, who sees it.
    expect(await about(owner, task.num)).toMatchObject([{ kind: "approval" }]);
  });
});

describe("a blocker on somebody's task", () => {
  it("reaches the one who can act: whom it names, else its person, else the giver", async () => {
    const task = await give(jonas, toni, "Rechnung senden");
    const block = async (by: Actor, text: string) =>
      (await callOp(ctx(by), "task.block", { id: task.num, text })).mentions
        .notified;
    const blockers = async (actor: Actor) =>
      (await about(actor, task.num)).filter(
        ({ commentKind }) => commentKind === "blocker",
      );
    expect(await block(owner, "The address is missing.")).toEqual(["toni"]);
    expect(await blockers(toni)).toHaveLength(1);
    expect(await blockers(jonas)).toEqual([]);
    expect(await block(owner, "@jonas the address is missing.")).toEqual([
      "jonas",
    ]);
    expect(await blockers(jonas)).toHaveLength(1);
    expect(await blockers(toni)).toEqual([]);
    // Said anew by the assignee: only the giver hears, the old cards go.
    await block(toni, "The tax number is missing too.");
    expect(await blockers(jonas)).toMatchObject([
      { comment: "The tax number is missing too." },
    ]);
    expect(await blockers(toni)).toEqual([]);
    await callOp(ctx(jonas), "task.unblock", { id: task.num });
    expect(await blockers(jonas)).toEqual([]);
  });
});

describe("an agent's comment that names nobody", () => {
  it("says that no card came of it, and how to get an answer", async () => {
    const task = await give(jonas, helper, "Rechnung");
    const say = (who: Actor, text: string) =>
      callOp(ctx(who), "comment.add", { id: task.num, text });
    expect((await say(helper, "The tax rate is open.")).reach).toContain(
      "request.ask",
    );
    expect(await inbox(jonas)).toEqual([]);
    for (const reply of [
      await say(helper, "@jonas which tax rate?"),
      await say(toni, "Is in the folder."),
    ])
      expect(reply).not.toHaveProperty("reach");
  });
});

describe("an agent that is switched off", () => {
  const off = (actor: Actor, handle: string, disabled = true, days = 0) =>
    callOp(ctx(actor, days), "actor.update", { handle, disabled });

  it("gives its open tasks back and tells their giver in one card", async () => {
    const doing = await give(jonas, helper, "Preise abgleichen");
    await callOp(ctx(helper), "task.claim", { id: doing.num });
    const todo = await give(jonas, helper, "Lager zählen");
    const own = await give(toni, helper, "Tonis Auftrag");
    const review = await give(jonas, helper, "Fertige Arbeit");
    await callOp(ctx(helper), "task.stand", { id: review.num, ...stand });
    await callOp(ctx(helper), "task.status", {
      id: review.num,
      status: "review",
    });
    await off(toni, "helper");
    for (const { num } of [doing, todo, own])
      expect(await callOp(ctx(jonas), "task.get", { id: num })).toMatchObject({
        status: "todo",
        assignee: null,
      });
    // What is done waits for its reviewer.
    expect(
      await callOp(ctx(jonas), "task.get", { id: review.num }),
    ).toMatchObject({ status: "review", assignee: "helper" });

    const [card, ...more] = (await inbox(jonas)).filter(
      ({ action }) => action === "reassign",
    );
    expect(more).toEqual([]);
    expect(card.title).toBe(
      `@helper was switched off. Nobody is working on: Z-${doing.num} Preise abgleichen, Z-${todo.num} Lager zählen.`,
    );
    // Whoever switched it off gets no card about it.
    expect(await inbox(toni)).toEqual([]);
    // The card names tasks only their giver may see: not for the history.
    const seen = await callOp(ctx(owner), "history.list", { limit: 200 });
    expect(JSON.stringify(seen)).not.toContain("Nobody is working on");

    // The card follows the work and ends with it.
    await callOp(ctx(owner), "task.claim", { id: doing.num });
    await callOp(ctx(owner), "sweep", {});
    expect(
      JSON.stringify(await callOp(ctx(owner), "history.list", { limit: 200 })),
    ).not.toContain("Nobody is working on");
    expect((await inbox(jonas)).find(({ id }) => id === card.id)?.title).toBe(
      `@helper was switched off. Nobody is working on: Z-${todo.num} Lager zählen.`,
    );
    await callOp(ctx(owner), "task.claim", { id: todo.num });
    await callOp(ctx(owner), "sweep", {});
    expect((await inbox(jonas)).some(({ id }) => id === card.id)).toBe(false);
  });

  it("puts work sent back to it on the board", async () => {
    const task = await give(jonas, helper, "Noch einmal");
    await callOp(ctx(helper), "task.stand", { id: task.num, ...stand });
    await callOp(ctx(helper), "task.status", {
      id: task.num,
      status: "review",
    });
    await off(toni, "helper");
    await callOp(ctx(jonas), "task.reject", { id: task.num });
    expect(
      await callOp(ctx(jonas), "task.get", { id: task.num }),
    ).toMatchObject({ status: "todo", assignee: null });
  });

  it("stops a routine once in its scheduler's Inbox, until another takes it over", async () => {
    await callOp(ctx(jonas), "project.create", {
      slug: "laden",
      name: "Laden",
      tier: "firma",
    });
    const routine = await callOp(ctx(jonas), "routine.create", {
      title: "Kasse prüfen",
      project: "laden",
      assignee: "helper",
      time: "09:00",
    });
    await off(toni, "helper");
    const told = async (days: number) =>
      (await inbox(jonas, days)).filter(({ action }) => action === "reassign");
    await callOp(ctx(owner, 1), "sweep", {});
    const [card] = await told(1);
    expect(card.title).toBe(
      "@helper was switched off. These routines no longer run: Kasse prüfen.",
    );
    // Read once, it does not come back with every missed day.
    await callOp(ctx(jonas, 1), "inbox.clear", { id: card.id });
    await callOp(ctx(owner, 2), "sweep", {});
    expect(await told(2)).toEqual([]);
    expect(
      (await callOp(ctx(jonas, 2), "routine.runs", { id: routine.id })).map(
        ({ skipped }) => skipped,
      ),
    ).toEqual(["unavailable", "unavailable"]);
    // It ran again, and stops a second time: that is news, until handed on.
    await off(toni, "helper", false, 2);
    await callOp(ctx(owner, 3), "sweep", {});
    await callOp(ctx(helper, 3), "task.status", {
      id: (await callOp(ctx(jonas, 3), "routine.runs", { id: routine.id }))[0]
        .task as number,
      status: "done",
      note: "Checked.",
    });
    await off(toni, "helper", true, 3);
    await callOp(ctx(owner, 4), "sweep", {});
    expect(await told(4)).toHaveLength(1);
    await callOp(ctx(jonas, 4), "routine.update", {
      id: routine.id,
      assignee: "toni",
    });
    await callOp(ctx(owner, 4), "sweep", {});
    expect(await told(4)).toEqual([]);
  });
});

describe("a person who is switched off or removed", () => {
  it("leaves the owner one card for their tasks and the decisions that waited", async () => {
    const held = await give(toni, jonas, "Vertrag prüfen");
    const second = await give(toni, jonas, "Messe planen");
    const review = await give(jonas, toni, "Text für die Webseite");
    await callOp(ctx(toni), "task.status", {
      id: review.num,
      status: "review",
    });
    // The owner raised this one: no card comes back to them.
    const raised = await give(jonas, toni, "Messestand");
    await callOp(ctx(owner), "task.block", {
      id: raised.num,
      text: "The budget is not released.",
    });
    const stuck = await give(jonas, toni, "Druckdaten");
    await callOp(ctx(toni), "task.block", {
      id: stuck.num,
      text: "The logo is missing.",
    });
    await callOp(ctx(owner), "actor.update", {
      handle: "jonas",
      disabled: true,
    });
    const cards = await inbox(owner);
    expect(cards.map(({ kind, task }) => [kind, task]).sort()).toEqual(
      [
        ["agent_connected", null],
        ["approval", review.num],
        ["mention", stuck.num],
      ].sort(),
    );
    expect(cards.find(({ action }) => action === "reassign")?.title).toBe(
      `Jonas was switched off. Nobody is working on: Z-${held.num} Vertrag prüfen, Z-${second.num} Messe planen.`,
    );
    const open = await database.db
      .select()
      .from(schema.inboxItem)
      .where(
        and(
          eq(schema.inboxItem.actorId, jonas.id),
          eq(schema.inboxItem.kind, "approval"),
          isNull(schema.inboxItem.clearedAt),
        ),
      );
    expect(open).toEqual([]);
    // Back again: nothing stands still any more.
    await callOp(ctx(owner), "actor.update", {
      handle: "jonas",
      disabled: false,
    });
    await callOp(ctx(owner), "sweep", {});
    expect((await inbox(owner)).map(({ kind }) => kind)).not.toContain(
      "agent_connected",
    );
  });

  it("adds nobody to a blocker while another person it names can act", async () => {
    const task = await give(toni, toni, "Standplan");
    await callOp(ctx(toni), "task.block", {
      id: task.num,
      text: "@jonas or @olga, please release the plan.",
    });
    const third = await give(jonas, toni, "Katalog");
    await callOp(ctx(helper), "task.block", {
      id: third.num,
      text: "@jonas the photos are missing.",
    });
    await callOp(ctx(owner), "actor.update", {
      handle: "jonas",
      disabled: true,
    });
    expect(await about(owner, task.num)).toHaveLength(1);
    expect(await about(toni, task.num)).toEqual([]);
    // Named alone, it goes on to the person whose task it stops.
    expect(
      (await about(toni, third.num)).map(({ commentKind }) => commentKind),
    ).toContain("blocker");
  });

  it("keeps a review alive when its reviewer is removed", async () => {
    const review = await give(jonas, toni, "Bericht");
    await callOp(ctx(toni), "task.status", {
      id: review.num,
      status: "review",
    });
    await callOp(ctx(owner), "person.remove", { handle: "jonas" });
    expect(await about(owner, review.num)).toMatchObject([
      { kind: "approval" },
    ]);
  });
});
