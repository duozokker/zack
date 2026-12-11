import { expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  callOp,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";
import { defaultInboxKinds } from "../src/ops/collaboration.ts";
import desktop from "./desktop-startup.fixture.json";

const guidance =
  "Keep startup readable for the published desktop build: new values are opt-in for callers, or ship the desktop first.";

function required(row: object, fields: Record<string, string>) {
  for (const [field, type] of Object.entries(fields)) {
    const value: unknown = Reflect.get(row, field);
    if (type === "uint") {
      expect(value, `${field}: ${guidance}`).toEqual(expect.any(Number));
      expect(Number.isInteger(value) && Number(value) >= 0, guidance).toBe(
        true,
      );
    } else {
      expect(typeof value, `${field}: ${guidance}`).toBe(type);
    }
  }
}

it("keeps the published desktop startup responses readable", async () => {
  const { db, close } = await createTestDb();
  try {
    const [user] = await db
      .insert(schema.user)
      .values({ id: "desktop", name: "Desktop", email: "desktop@example.test" })
      .returning();
    const actor = await provisionActor(db, user);
    const ctx: OpContext = {
      db,
      actor,
      via: "api",
      now: new Date(),
      tz: "UTC",
    };
    await db.insert(schema.inboxItem).values(
      schema.inboxKind.enumValues.map((kind) => ({
        kind,
        actorId: actor.id,
      })),
    );

    expect([...defaultInboxKinds].sort(), guidance).toEqual(
      [...desktop.inboxKinds].sort(),
    );
    const inbox = await callOp(ctx, "inbox.list", { limit: 500 });
    expect(inbox.map(({ kind }) => kind).sort(), guidance).toEqual(
      [...desktop.inboxKinds].sort(),
    );
    expect(
      await callOp(ctx, "inbox.list", { includeAllKinds: true }),
      guidance,
    ).toContainEqual(expect.objectContaining({ kind: "request" }));
    // Everyone else gets everything by default: agents and every other surface.
    expect(
      await callOp({ ...ctx, via: "mcp" }, "inbox.list", {}),
    ).toContainEqual(expect.objectContaining({ kind: "request" }));
    for (const row of inbox) required(row, desktop.inbox);

    required(await callOp(ctx, "me", {}), desktop.actor);
    const people = await callOp(ctx, "actor.list", { disabled: true });
    expect(people, guidance).toHaveLength(1);
    for (const row of people) required(row, desktop.actor);

    await callOp(ctx, "project.create", { name: "Desktop", tier: "firma" });
    const projects = await callOp(ctx, "project.list", {
      archived: false,
      limit: 500,
    });
    expect(projects, guidance).toHaveLength(1);
    for (const row of projects) {
      required(row, desktop.project);
      required(row.open, desktop.projectCounts);
    }

    expect(desktop.statuses, guidance).toEqual(
      expect.arrayContaining(schema.status.enumValues),
    );
    expect(desktop.priorities, guidance).toEqual(
      expect.arrayContaining(schema.priority.enumValues),
    );
    const task = await callOp(ctx, "task.create", {
      title: "Open",
      status: "todo",
    });
    const done = await callOp(ctx, "task.create", {
      title: "Done",
      status: "todo",
      assignee: actor.handle,
    });
    await callOp(ctx, "task.status", { id: done.num, status: "done" });
    await callOp(ctx, "task.link", {
      id: task.num,
      to: done.num,
      kind: "relates",
    });
    for (const rows of [
      await callOp(ctx, "task.list", {
        statuses: ["todo", "doing", "draft", "backlog", "review"],
        limit: 500,
      }),
      await callOp(ctx, "task.list", {
        mine: true,
        status: "done",
        limit: 200,
      }),
    ]) {
      expect(rows, guidance).toHaveLength(1);
      for (const row of rows) required(row, desktop.task);
    }
    const detail = await callOp(ctx, "task.get", { id: task.num });
    required(detail, desktop.task);
    expect(detail.links, guidance).toHaveLength(1);
    for (const link of detail.links) required(link, desktop.taskLink);
  } finally {
    await close();
  }
}, 30_000);
