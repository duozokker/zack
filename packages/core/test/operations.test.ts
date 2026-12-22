import { eq, sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { scopesFor } from "../src/access.ts";
import { executeCode } from "../src/code/sandbox.ts";
import { zackProvider } from "../src/code/zack.ts";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import {
  type Actor,
  AiUnavailable,
  authenticateToken,
  callOp,
  EventBus,
  FakeExtractor,
  getFile,
  invokeOpWithEvents,
  type OpContext,
  provisionActor,
  schema,
  storeFile,
} from "../src/index.ts";
import { DraftCeiling, draftLimit } from "../src/ops/tasks.ts";
import { comesBy } from "./live-agent.ts";

const start = new Date("2026-12-06T23:30:00Z");
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
let agent: Actor;
function context(
  actor = owner,
  now = start,
  overrides: Partial<OpContext> = {},
): OpContext {
  return {
    db: database.db,
    actor,
    via: "api",
    now,
    tz: "Europe/Berlin",
    ...overrides,
  };
}
async function updateStand(id: number, now = start) {
  await callOp(context(agent, now), "task.stand", {
    id,
    goal: "Complete the task",
    done: "Checked the work",
    next: "Review",
    where: "Task history",
    open: "None",
  });
}
function after(days: number) {
  return new Date(start.getTime() + days * 86_400_000);
}
beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Lea", email: "lea@example.test" },
      { id: "member", name: "L.S.", email: "lea@example.org" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  await callOp(context(), "language.set", { language: "de", workspace: true });
  await enableTestAreas(database.db);
  member = await provisionActor(database.db, second);
  await callOp(context(), "agent.create", { handle: "agent" });
  [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "agent"));
}, 30_000);
afterAll(async () => {
  await database?.close();
});

describe("workspace read models", () => {
  it("filters history by literal title and previous local calendar week before paging", async () => {
    const title = "Week%boundary";
    const inside = new Date("2026-12-06T22:59:59Z");
    const outside = new Date("2026-12-06T23:00:00Z");
    const task = await callOp(context(owner, inside), "task.create", { title });
    await callOp(context(owner, outside), "task.create", { title });
    await callOp(context(owner, inside), "task.create", {
      title: "Week-boundary",
    });
    const rows = await callOp(context(), "history.list", {
      query: title,
      lastWeek: true,
      limit: 1,
    });
    expect(rows.map((row) => row.entityId)).toEqual([task.id]);
  });

  it("filters and sorts task.list by blocker, creator kind and order before the limit", async () => {
    const project = await callOp(context(), "project.create", {
      name: "List Sorting",
      tier: "firma",
    });
    const make = (actor: Actor, title: string, extra = {}, day = 0) =>
      callOp(context(actor, after(day)), "task.create", {
        title,
        project: project.slug,
        ...extra,
      });
    const late = await make(owner, "late", { dueOn: "2026-12-20" });
    const soon = await make(owner, "soon", { dueOn: "2026-12-10" });
    const undated = await make(owner, "undated");
    const noted = await make(agent, "noted by agent");
    await callOp(context(owner, after(5)), "task.block", {
      id: late.num,
      text: "Waiting for the customer",
    });
    const ask = (input: Record<string, unknown>) =>
      callOp(context(), "task.list", {
        project: project.slug,
        statuses: ["draft", "backlog", "todo", "doing", "review"],
        ...input,
      }).then((rows) => rows.map((row) => row.title));

    expect(await ask({ blocked: true })).toEqual(["late"]);
    expect(await ask({ blocked: false })).not.toContain("late");
    expect(await ask({ creatorKind: "agent" })).toEqual(["noted by agent"]);
    expect((await ask({ creatorKind: "human" })).sort()).toEqual([
      "late",
      "soon",
      "undated",
    ]);
    // Undated last; the order is applied before the limit.
    expect(await ask({ sort: "due", limit: 2 })).toEqual(["soon", "late"]);
    expect((await ask({ sort: "changed", limit: 1 }))[0]).toBe("late");
    expect([undated.num, noted.num, soon.num]).toHaveLength(3);
  });

  it("finds a project status by the text the feed shows", async () => {
    const project = await callOp(context(), "project.create", {
      name: "Feed Search",
      tier: "firma",
    });
    await callOp(context(), "project.status", {
      slug: project.slug,
      text: "Pilot läuft, Angebot raus zum Quartalsende",
    });
    const rows = await callOp(context(), "history.list", {
      query: "Quartalsende",
    });
    expect(rows.map((row) => row.op)).toEqual(["project.status"]);
  });

  it("reports a reversal on the reverted event whatever the filters hide", async () => {
    const created = await callOp(
      context(owner, new Date("2026-12-02T10:00:00Z")),
      "task.create",
      {
        title: "Undone later",
      },
    );
    const event = (
      await callOp(context(), "history.list", { entityId: created.id })
    ).find((row) => row.op === "task.create");
    await callOp(
      context(owner, new Date("2026-12-09T10:00:00Z")),
      "history.revert",
      {
        id: event?.id ?? "",
      },
    );
    const rows = await callOp(context(), "history.list", {
      entityId: created.id,
      lastWeek: true,
    });
    const row = rows.find((entry) => entry.id === event?.id);
    // The reversal itself is outside the range, the flag is not.
    expect(rows.some((entry) => entry.revertsId === event?.id)).toBe(false);
    expect(row?.reverted).toBe(true);
  });

  it("ranks exact task references, title matches, and body or comment matches", async () => {
    const target = await callOp(context(), "task.create", {
      title: "Reference target",
    });
    for (const query of [`Z-${target.num}`, String(target.num)]) {
      await callOp(context(owner, after(1)), "task.create", {
        title: `${query} title`,
      });
      const { tasks } = await callOp(context(), "search", { query, limit: 1 });
      expect(tasks.map(({ num }) => num)).toEqual([target.num]);
    }

    const create = (title: string, days: number, body?: string) =>
      callOp(context(owner, after(days)), "task.create", { title, body });
    const prefix = await create("Find%me first", 0);
    const recentPrefix = await create("FIND%ME recent", 1);
    const substring = await create("A Find%me title", 2);
    const body = await create("Body match", 3, "Find%me here");
    const comment = await create("Comment match", 4);
    for (let i = 0; i < 2; i++)
      await callOp(context(), "comment.add", {
        id: comment.num,
        text: "Find%me in a comment",
      });
    await create("FindXme false positive", 5);
    const { tasks } = await callOp(context(), "search", {
      query: "find%me",
      limit: 6,
    });
    expect(tasks.map(({ num }) => num)).toEqual(
      [recentPrefix, prefix, substring, comment, body].map(({ num }) => num),
    );
    expect(
      (await callOp(context(), "search", { query: "find%me", limit: 1 })).tasks,
    ).toEqual([tasks[0]]);
  });

  it("ranks project and document slugs and titles above their content", async () => {
    const entries = [
      { slug: "rankneedle", title: "Exact slug" },
      { slug: "rank-old", title: "Rankneedle old" },
      { slug: "rank-recent", title: "Rankneedle recent" },
      { slug: "rank-substring", title: "A Rankneedle title" },
      { slug: "rank-content", title: "Only content", content: "Rankneedle" },
    ];
    for (const [i, { slug, title, content }] of entries.entries()) {
      const ctx = context(owner, after(i));
      await callOp(ctx, "doc.create", { slug, title, bodyMd: content });
      await callOp(ctx, "project.create", { slug, name: title, tier: "firma" });
      if (content) await callOp(ctx, "project.status", { slug, text: content });
    }
    const ctx = context(owner, after(5));
    await callOp(ctx, "doc.update", {
      slug: "rank-old",
      title: "Rankneedle updated",
    });
    await callOp(ctx, "project.update", {
      slug: "rank-old",
      name: "Rankneedle updated",
    });
    const { projects, docs } = await callOp(context(), "search", {
      query: "rankneedle",
    });
    const order = entries.map(({ slug }) => slug);
    expect(projects.map(({ slug }) => slug)).toEqual(order);
    expect(docs.map(({ slug }) => slug)).toEqual(order);
  });

  it("restores archived projects and explains taken project slugs", async () => {
    const first = await callOp(context(), "project.create", {
      name: "Glutbogen",
      tier: "firma",
    });
    expect(first.slug).toBe("glutbogen");
    await callOp(context(), "project.archive", { slug: "glutbogen" });
    // The same name again points at the archived project instead of failing
    // with a bare unique violation.
    await expect(
      callOp(context(), "project.create", {
        name: "glutbogen ",
        tier: "produkt",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      hint: expect.stringContaining("project.restore glutbogen"),
    });
    const restored = await callOp(context(), "project.restore", {
      slug: "glutbogen",
    });
    expect(restored.archivedAt).toBeNull();
    expect(
      (await callOp(context(), "project.list", {})).map((p) => p.slug),
    ).toContain("glutbogen");
    // Restoring is audited and revertable like any write.
    const event = (
      await callOp(context(), "history.list", {
        entity: "project",
        entityId: restored.id,
      })
    ).find((row) => row.op === "project.restore");
    expect(event).toBeDefined();
    await callOp(context(), "history.revert", { id: event?.id ?? "" });
    expect(
      (await callOp(context(), "project.get", { slug: "glutbogen" }))
        .archivedAt,
    ).not.toBeNull();
    await expect(
      callOp(context(), "project.create", {
        slug: "glutbogen",
        name: "Anders",
        tier: "firma",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    // A different name that maps to the same slug gets the next free one.
    const similar = await callOp(context(), "project.create", {
      name: "Glutbogen!",
      tier: "firma",
    });
    expect(similar.slug).toBe("glutbogen-2");
  });

  it("finds a project by its name whatever its slug", async () => {
    const first = await callOp(context(), "project.create", {
      name: "Müller",
      tier: "beratung",
    });
    const second = await callOp(context(), "project.create", {
      name: "Müller!",
      tier: "beratung",
    });
    expect(second.slug).toBe(`${first.slug}-2`);
    // The same name again points at the suffixed project, not a third one.
    await expect(
      callOp(context(), "project.create", { name: "müller! ", tier: "firma" }),
    ).rejects.toMatchObject({
      code: "conflict",
      hint: expect.stringContaining(`project.get ${second.slug}`),
    });
    // Renamed, and archived: still found by its current name.
    await callOp(context(), "project.update", {
      slug: second.slug,
      name: "Atelier Flockentakt",
    });
    await callOp(context(), "project.archive", { slug: second.slug });
    await expect(
      callOp(context(), "project.create", {
        name: "Atelier  Flockentakt",
        tier: "beratung",
      }),
    ).rejects.toMatchObject({
      hint: expect.stringContaining(`project.restore ${second.slug}`),
    });
    // Subprojects may share a name across parents.
    const a = await callOp(context(), "project.create", {
      name: "Website",
      tier: "beratung",
      parent: first.slug,
    });
    const other = await callOp(context(), "project.create", {
      name: "Kunde Süd",
      tier: "beratung",
    });
    const b = await callOp(context(), "project.create", {
      name: "Website",
      tier: "beratung",
      parent: other.slug,
    });
    expect(a.slug).not.toBe(b.slug);
  });

  it("moves a project with its subprojects and task sides", async () => {
    const parent = await callOp(context(), "project.create", {
      name: "Familie",
      tier: "beratung",
    });
    const child = await callOp(context(), "project.create", {
      name: "Familie Kind",
      tier: "beratung",
      parent: parent.slug,
    });
    const task = await callOp(context(), "task.create", {
      title: "Aufgabe im Kind",
      project: child.slug,
    });
    expect(task.side).toBeNull();
    await expect(
      callOp(context(), "project.update", { slug: child.slug, tier: "firma" }),
    ).rejects.toMatchObject({ code: "validation" });
    await callOp(context(), "project.update", {
      slug: parent.slug,
      tier: "produkt",
    });
    expect(
      (await callOp(context(), "project.get", { slug: child.slug })).tier,
    ).toBe("produkt");
    expect((await callOp(context(), "task.get", { id: task.num })).side).toBe(
      "produkt",
    );
    await callOp(context(), "project.update", {
      slug: parent.slug,
      tier: "firma",
    });
    expect(
      (await callOp(context(), "project.get", { slug: child.slug })).tier,
    ).toBe("firma");
    expect(
      (await callOp(context(), "task.get", { id: task.num })).side,
    ).toBeNull();
  });

  it("keeps a subproject in its parent's area, checked against where it ends up", async () => {
    const parent = await callOp(context(), "project.create", {
      name: "Bereich Eltern",
      tier: "beratung",
    });
    await expect(
      callOp(context(), "project.create", {
        name: "Bereich Fremd",
        tier: "firma",
        parent: parent.slug,
      }),
    ).rejects.toMatchObject({ code: "validation" });
    const loose = await callOp(context(), "project.create", {
      name: "Bereich Lose",
      tier: "firma",
    });
    const task = await callOp(context(), "task.create", {
      title: "Aufgabe lose",
      project: loose.slug,
    });
    // Reparenting adopts the parent's area, tasks follow.
    const moved = await callOp(context(), "project.update", {
      slug: loose.slug,
      parent: parent.slug,
    });
    expect(moved.tier).toBe("beratung");
    await expect(
      callOp(context(), "project.update", {
        slug: loose.slug,
        parent: parent.slug,
        tier: "firma",
      }),
    ).rejects.toMatchObject({ code: "validation" });
    // Detaching and changing the area in one write is fine.
    const detached = await callOp(context(), "project.update", {
      slug: loose.slug,
      parent: null,
      tier: "produkt",
    });
    expect([detached.parentId, detached.tier]).toEqual([null, "produkt"]);
    expect((await callOp(context(), "task.get", { id: task.num })).side).toBe(
      "produkt",
    );
    // A child left in another area from before the rule can still be edited
    // with the area it has, and moved back to its parent's.
    const stray = await callOp(context(), "project.create", {
      name: "Bereich Altlast",
      tier: "beratung",
      parent: parent.slug,
    });
    await database.db
      .update(schema.project)
      .set({ tier: "firma" })
      .where(eq(schema.project.id, stray.id));
    const renamed = await callOp(context(), "project.update", {
      slug: stray.slug,
      name: "Bereich Altlast neu",
      tier: "firma",
    });
    expect([renamed.name, renamed.tier]).toEqual([
      "Bereich Altlast neu",
      "firma",
    ]);
    const back = await callOp(context(), "project.update", {
      slug: stray.slug,
      tier: "beratung",
    });
    expect(back.tier).toBe("beratung");
  });

  it("gives every new top-level project a bead no active one wears", async () => {
    const colors = new Set<string | null>();
    for (const name of ["Farbe A", "Farbe B", "Farbe C"]) {
      const project = await callOp(context(), "project.create", {
        name,
        tier: "beratung",
      });
      expect(project.color).toMatch(/^#[0-9a-f]{6}$/);
      colors.add(project.color);
    }
    const active = await callOp(context(), "project.list", {});
    const roots = active.filter((p) => !p.parentId && p.color);
    expect(new Set(roots.map((p) => p.color)).size).toBe(
      Math.min(roots.length, 9),
    );
    expect(colors.size).toBe(3);
    const child = await callOp(context(), "project.create", {
      name: "Farbe A Kind",
      tier: "beratung",
      parent: "farbe-a",
    });
    expect(child.color).toBeNull();
  });

  it("counts open tasks by project and side and lists an active project family", async () => {
    await callOp(context(), "project.create", {
      slug: "counts",
      name: "Counts",
      tier: "produkt",
    });
    for (const slug of ["counts-child", "counts-archived"])
      await callOp(context(), "project.create", {
        slug,
        name: slug,
        tier: "produkt",
        parent: "counts",
      });
    const sales = await callOp(context(), "task.create", {
      title: "Sales task",
      project: "counts",
      side: "sales",
    });
    const child = await callOp(context(), "task.create", {
      title: "Child task",
      project: "counts-child",
    });
    const draft = await callOp(context(agent), "task.create", {
      title: "Draft task",
      project: "counts",
    });
    const done = await callOp(context(), "task.create", {
      title: "Done task",
      project: "counts",
    });
    await callOp(context(), "task.status", { id: done.num, status: "done" });
    await callOp(context(), "task.create", {
      title: "Archived child task",
      project: "counts-archived",
    });
    await callOp(context(), "project.archive", { slug: "counts-archived" });

    const projects = await callOp(context(), "project.list", {
      tier: "produkt",
    });
    expect(projects.find((p) => p.slug === "counts")?.open).toEqual({
      total: 1,
      sales: 1,
      produkt: 0,
    });
    expect(projects.find((p) => p.slug === "counts-child")?.open).toEqual({
      total: 1,
      sales: 0,
      produkt: 1,
    });
    const own = await callOp(context(), "task.list", { project: "counts" });
    expect(own.map((t) => t.num)).toEqual([sales.num, draft.num]);
    const family = await callOp(context(), "task.list", {
      project: "counts",
      subprojects: true,
    });
    expect(family.map((t) => t.num)).toEqual([sales.num, child.num, draft.num]);
    expect(await callOp(context(), "task.list", { subprojects: true })).toEqual(
      await callOp(context(), "task.list", {}),
    );
    const entry = await callOp(context(), "timeline.add", {
      task: sales.num,
      title: "Task milestone",
      kind: "milestone",
    });
    expect(
      await callOp(context(), "timeline.list", { project: "counts" }),
    ).toContainEqual(
      expect.objectContaining({
        id: entry.id,
        task: sales.num,
        taskId: sales.id,
      }),
    );
  });

  it("paginates tied history events and filters before applying the limit", async () => {
    const project = "audit-filter";
    await callOp(context(), "project.create", {
      slug: project,
      name: "Audit filter",
      tier: "firma",
    });
    const task = await callOp(context(agent), "task.create", {
      title: "Agent activity",
      project,
    });
    await callOp(context(agent), "comment.add", {
      id: task.num,
      text: "First",
    });
    await callOp(context(agent), "comment.add", {
      id: task.num,
      text: "Second",
    });
    await callOp(context(), "comment.add", { id: task.num, text: "Human" });
    await callOp(context(agent), "task.create", { title: "Outside project" });
    const filter = { project, agentsOnly: true };
    // Force both timestamps to tie so the UUID must break the tie.
    await database.db
      .update(schema.event)
      .set({ createdAt: start.toISOString() })
      .where(eq(schema.event.actorId, agent.id));
    const events = await callOp(context(), "history.list", filter);
    expect(events).toHaveLength(3);
    expect(
      events.every(
        (event) => event.actor === agent.handle && event.at === events[0].at,
      ),
    ).toBe(true);
    const first = await callOp(context(), "history.list", {
      ...filter,
      limit: 1,
    });
    const second = await callOp(context(), "history.list", {
      ...filter,
      before: first[0].id,
      limit: 2,
    });
    expect([...first, ...second]).toEqual(events);
    expect(
      await callOp(context(), "history.list", {
        ...filter,
        before: second[1].id,
      }),
    ).toEqual([]);
  });

  it("includes the assignee and current answer on inbox list rows", async () => {
    const task = await callOp(context(owner), "task.create", {
      title: "Are you ready?",
      body: "Pick an option.",
      assignee: member.handle,
      options: ["Yes", "No"],
    });
    const assignment = {
      kind: "assigned",
      task: task.num,
      taskId: task.id,
      body: "Pick an option.",
      assignee: member.handle,
      from: owner.handle,
      sourceId: null,
    };
    expect(await callOp(context(member), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ ...assignment, answer: null }),
    );
    await callOp(context(member), "task.answer", {
      id: task.num,
      answer: "Yes",
    });
    expect(
      await callOp(context(member), "inbox.list", { cleared: true }),
    ).toContainEqual(expect.objectContaining({ ...assignment, answer: "Yes" }));
  });
});

describe("policy", () => {
  it("provisions one owner and gives colliding addresses unique handles", async () => {
    expect(owner).toMatchObject({ role: "owner", handle: "lea" });
    expect(member).toMatchObject({ role: "member", handle: "lea-2" });
    const [existing] = await database.db
      .select()
      .from(schema.user)
      .where(eq(schema.user.id, "owner"));
    expect(await provisionActor(database.db, existing)).toEqual(owner);
  });

  it("caps only agents' text, and only to stop dumps", async () => {
    // A person's text is never refused for its length.
    const pasted = await callOp(context(owner), "task.create", {
      title: "x".repeat(300),
      body: "Stack trace\n".repeat(400),
    });
    expect(pasted.title).toHaveLength(300);
    await expect(
      callOp(context(owner), "comment.add", {
        id: pasted.num,
        text: "y".repeat(5000),
      }),
    ).resolves.toMatchObject({ body: "y".repeat(5000) });
    const cases = [
      { who: agent, values: { title: "x".repeat(121) }, count: "121/120" },
      { who: agent, values: { body: "x".repeat(801) }, count: "801/800" },
    ];
    for (const { who, values, count } of cases) {
      await expect(
        callOp(context(who), "task.create", { title: "Short task", ...values }),
      ).rejects.toMatchObject({
        code: "validation",
        message: expect.stringContaining(count),
        hint: expect.any(String),
      });
    }
    // Sentences and bullets are no longer counted.
    const task = await callOp(context(agent), "task.create", {
      title: "Bullets",
      body: "One. Two. Three. Four. Five. Six. Seven.\n- a\n- b\n- c\n- d\n- e\n- f",
    });
    await expect(
      callOp(context(agent), "comment.add", {
        id: task.num,
        text: "x".repeat(1500),
      }),
    ).resolves.toMatchObject({ kind: "comment" });
    await expect(
      callOp(context(agent), "comment.add", {
        id: task.num,
        text: "x".repeat(1501),
      }),
    ).rejects.toMatchObject({
      message: expect.stringContaining("1501/1500 characters"),
      hint: expect.stringContaining("Example:"),
    });
    await callOp(context(), "task.reject", { id: task.num });
  });

  it("enforces project, timeline and document limits and keeps document versions", async () => {
    await callOp(context(), "project.create", {
      slug: "policy",
      name: "Policy",
      tier: "produkt",
      focus: "sales",
    });
    await expect(
      callOp(context(agent), "project.status", {
        slug: "policy",
        text: "x".repeat(601),
      }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(context(agent), "timeline.add", {
        kind: "note",
        project: "policy",
        title: "x".repeat(121),
      }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(context(agent), "timeline.add", {
        kind: "note",
        project: "policy",
        title: "Short",
        body: "x".repeat(801),
      }),
    ).rejects.toMatchObject({ code: "validation" });
    // An agent's decision goes on its page, not a second time on the timeline.
    await expect(
      callOp(context(agent), "timeline.add", {
        kind: "decision",
        project: "policy",
        title: "Musterkarten ab Januar nur als PDF",
      }),
    ).rejects.toMatchObject({
      code: "validation",
      message: "kind: A decision goes on its page, not the timeline.",
      hint: expect.stringContaining("doc.remember"),
    });
    // Without the wiki there is no page: the timeline takes the decision.
    await callOp(context(), "area.set", { area: "wiki", enabled: false });
    try {
      await expect(
        callOp(context(agent), "timeline.add", {
          kind: "decision",
          project: "policy",
          title: "Musterkarten ab Januar nur als PDF",
        }),
      ).resolves.toMatchObject({ kind: "decision" });
    } finally {
      await callOp(context(), "area.set", { area: "wiki", enabled: true });
    }
    // People: no length errors, a default tier, and the entry kind defaults
    // to a note.
    await expect(
      callOp(context(owner), "project.create", { name: "Long notes" }),
    ).resolves.toMatchObject({ slug: "long-notes", tier: "produkt" });
    await expect(
      callOp(context(owner), "project.status", {
        slug: "long-notes",
        text: "x".repeat(601),
      }),
    ).resolves.toMatchObject({ slug: "long-notes" });
    await expect(
      callOp(context(owner), "timeline.add", {
        project: "long-notes",
        title: "x".repeat(121),
        body: "x".repeat(401),
      }),
    ).resolves.toMatchObject({ kind: "note" });
    // Another person's page: the agent has no evidence, so it proposes.
    const doc = await callOp(context(member), "doc.create", {
      slug: "long-doc",
      title: "Long",
      bodyMd: "a".repeat(8100),
    });
    await expect(
      callOp(context(agent), "doc.update", {
        slug: doc.slug,
        bodyMd: "x".repeat(8001),
      }),
    ).rejects.toMatchObject({ code: "validation" });
    // A page that is not there is not found, not an internal error.
    await expect(
      callOp(context(agent), "doc.get", { slug: "no-such-page" }),
    ).rejects.toMatchObject({ code: "not_found" });
    // An agent's change to a published page waits for the owner.
    await expect(
      callOp(context(agent, after(1)), "doc.update", {
        slug: doc.slug,
        bodyMd: "Short",
      }),
    ).resolves.toMatchObject({
      suggested: true,
      bodyMd: doc.bodyMd,
      // …and says where a fact goes now, so it is not recorded elsewhere too.
      message: expect.stringContaining(
        `goes on the page now as a Verlauf entry: doc.remember {doc: "${doc.slug}"`,
      ),
    });
    await callOp(context(member, after(1)), "doc.update", {
      slug: doc.slug,
      bodyMd: "Short",
    });
    const versions = await callOp(context(), "doc.history", { slug: doc.slug });
    expect(versions).toHaveLength(2);
    expect(versions[0].actor).toBe(member.handle);
    await expect(
      callOp(context(), "doc.restore", {
        slug: doc.slug,
        version: versions[1].id,
      }),
    ).resolves.toMatchObject({ bodyMd: doc.bodyMd });
  });

  it("routes drafts to the owning human or the human assignee and honors confirmed", async () => {
    const draft = await callOp(context(agent), "task.create", {
      title: "Draft for Jonas",
      assignee: member.handle,
      status: "backlog",
    });
    expect(draft.status).toBe("draft");
    expect(await callOp(context(member), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ kind: "draft", task: draft.num }),
    );
    await expect(
      callOp(context(agent), "task.status", { id: draft.num, status: "todo" }),
    ).rejects.toMatchObject({ code: "conflict" });
    await expect(
      callOp(context(agent), "task.approve", { id: draft.num }),
    ).rejects.toMatchObject({ code: "forbidden" });
    const edited = await callOp(context(agent), "task.update", {
      id: draft.num,
      title: "Edited draft",
    });
    expect(edited).toMatchObject({ title: "Edited draft", suggestion: null });
    await expect(
      callOp(context(member), "task.approve", { id: draft.num }),
    ).resolves.toMatchObject({ status: "todo" });
    expect(await callOp(context(member), "inbox.list", {})).not.toContainEqual(
      expect.objectContaining({ kind: "draft", task: draft.num }),
    );
    const owned = await callOp(context(agent), "task.create", {
      title: "Owner-routed draft",
    });
    expect(await callOp(context(), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ kind: "draft", task: owned.num }),
    );
    await callOp(context(), "task.reject", { id: owned.num });
    await expect(
      callOp(context(agent), "task.create", {
        title: "Dictated",
        confirmed: true,
        status: "backlog",
      }),
    ).resolves.toMatchObject({ status: "backlog" });
  });

  it("answers a project that is not there with the open ones", async () => {
    await callOp(context(), "project.create", {
      slug: "schon-zu",
      name: "Schon zu",
      tier: "beratung",
    });
    await database.db
      .update(schema.project)
      .set({ archivedAt: start.toISOString() })
      .where(eq(schema.project.slug, "schon-zu"));
    const open = await database.db
      .select({ slug: schema.project.slug })
      .from(schema.project)
      .where(sql`${schema.project.archivedAt} is null`)
      .orderBy(schema.project.sort, schema.project.slug)
      .limit(10);
    expect(open.length).toBeGreaterThan(0);
    // A wiki page's slug is no project: the refusal names what to use.
    await expect(
      callOp(context(agent), "task.create", {
        title: "Wolke anrufen",
        project: "wolke-seite",
      }),
    ).rejects.toMatchObject({
      code: "not_found",
      message: `Project not found. Open projects: ${open.map((p) => p.slug).join(", ")}.`,
    });
  });

  it("uses the same agent review path for a task side and title", async () => {
    const project = await callOp(context(), "project.create", {
      name: "Field note review",
      tier: "produkt",
    });
    const task = await callOp(context(), "task.create", {
      title: "Field note",
      project: project.slug,
      side: "sales",
    });
    const proposed = await callOp(context(agent), "task.update", {
      id: task.num,
      title: "Revised field note",
      side: "produkt",
    });
    expect(proposed).toMatchObject({
      title: task.title,
      side: "sales",
      suggestion: { patch: { title: "Revised field note", side: "produkt" } },
    });
    // API clients read the comment as main wrote it, in a German workspace too.
    const comments = await callOp(context(), "comment.list", { id: task.num });
    expect(
      comments.find((comment) => comment.kind === "suggestion"),
    ).toMatchObject({ body: "Suggested task edit." });
    await callOp(context(), "suggestion.apply", {
      id: proposed.suggestion?.id ?? "",
    });
    await expect(
      callOp(context(), "task.get", { id: task.num }),
    ).resolves.toMatchObject({
      title: "Revised field note",
      side: "produkt",
    });
    const draft = await callOp(context(agent), "task.create", {
      title: "Draft field note",
      project: project.slug,
      side: "sales",
    });
    await expect(
      callOp(context(agent), "task.update", {
        id: draft.num,
        side: "produkt",
        title: "Revised draft",
      }),
    ).resolves.toMatchObject({
      side: "produkt",
      title: "Revised draft",
      suggestion: null,
    });
  });

  it("stores suggestions, dismisses them and reverts an applied suggestion atomically", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Original",
      body: "Old",
    });
    const proposed = await callOp(context(agent), "task.update", {
      id: task.num,
      title: "Replacement",
      body: null,
      priority: "high",
    });
    expect(proposed).toMatchObject({
      title: "Original",
      body: "Old",
      priority: "high",
      suggestion: { kind: "suggestion" },
    });
    const id = proposed.suggestion?.id ?? "";
    expect(await callOp(context(), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ kind: "suggestion", commentId: id }),
    );
    await expect(
      callOp(context(agent), "suggestion.apply", { id }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(context(owner, after(1)), "suggestion.apply", { id });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { title: "Replacement", body: null },
    );
    const [applied] = await callOp(context(), "history.list", {
      task: task.num,
    });
    expect(applied.op).toBe("suggestion.apply");
    await expect(
      callOp(context(agent), "history.revert", { id: applied.id }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(context(owner, after(2)), "history.revert", {
      id: applied.id,
    });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { title: "Original", body: "Old" },
    );
    expect(await callOp(context(), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ kind: "suggestion", commentId: id }),
    );
    await callOp(context(), "suggestion.dismiss", { id });
    expect(
      await callOp(context(), "comment.list", { id: task.num }),
    ).toContainEqual(
      expect.objectContaining({ id, resolvedAt: expect.any(String) }),
    );
    expect(await callOp(context(), "inbox.list", {})).not.toContainEqual(
      expect.objectContaining({ commentId: id }),
    );
  });

  it("lets people finish big tasks, sends an agent's to review and rejects assigning hard work to agents", async () => {
    const own = await callOp(context(member), "task.create", {
      title: "Big",
      weight: "big",
    });
    await expect(
      callOp(context(member), "task.status", { id: own.num, status: "done" }),
    ).resolves.toMatchObject({ status: "done" });
    const task = await callOp(context(member), "task.create", {
      title: "Big agent work",
      weight: "big",
      assignee: agent.handle,
    });
    await updateStand(task.num);
    await expect(
      callOp(context(agent), "task.status", {
        id: task.num,
        status: "done",
        note: "Tests pass.",
      }),
    ).resolves.toMatchObject({ status: "review", doneAt: null });
    expect(await callOp(context(member), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ kind: "approval", task: task.num }),
    );
    await expect(
      callOp(context(agent), "task.approve", { id: task.num }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(context(member), "task.approve", { id: task.num }),
    ).resolves.toMatchObject({ status: "done", approvedBy: member.id });
    expect(await callOp(context(), "task.list", {})).not.toContainEqual(
      expect.objectContaining({ num: task.num }),
    );
    expect(await callOp(context(member), "inbox.list", {})).not.toContainEqual(
      expect.objectContaining({ kind: "approval", task: task.num }),
    );
    await expect(
      callOp(context(), "task.create", {
        title: "Hard",
        weight: "hard",
        assignee: agent.handle,
      }),
    ).rejects.toMatchObject({ code: "validation" });
  });

  it("creates assignment, answer and deduplicated mention notifications", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Question",
      assignee: member.handle,
      options: ["Yes", "No"],
    });
    const items = await callOp(context(member), "inbox.list", {});
    expect(
      items
        .filter((item) => item.task === task.num)
        .map((item) => item.kind)
        .sort(),
    ).toEqual(["answer", "assigned"]);
    await expect(
      callOp(context(), "task.answer", { id: task.num, answer: "Yes" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(context(member), "task.answer", { id: task.num, answer: "Maybe" }),
    ).rejects.toMatchObject({ code: "validation" });
    await callOp(context(member), "task.answer", {
      id: task.num,
      answer: "Yes",
    });
    expect(await callOp(context(member), "inbox.list", {})).not.toContainEqual(
      expect.objectContaining({ kind: "answer", task: task.num }),
    );
    const comment = await callOp(context(), "comment.add", {
      id: task.num,
      text: "@lea-2, please ask @lea-2 about hi@lea-2.test.",
    });
    expect(
      (await callOp(context(member), "inbox.list", {})).filter(
        ({ commentId }) => commentId === comment.id,
      ),
    ).toHaveLength(1);
  });

  it("blocks agent management and keeps token secrets out of lists and history", async () => {
    await expect(
      callOp(context(agent), "token.create", { name: "No" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(context(agent), "actor.update", { handle: "agent", name: "No" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(context(agent), "agent.create", { handle: "no" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    const issued = await callOp(context(), "token.create", {
      name: "Automation",
      actor: agent.handle,
    });
    expect(issued.token).toMatch(/^zk_/);
    expect(
      await authenticateToken(database.db, issued.token, null),
    ).toMatchObject({
      id: agent.id,
    });
    const [unused] = await callOp(context(), "token.list", {
      actor: agent.handle,
    });
    expect(unused.lastUsedAt).toBeNull();
    expect(await authenticateToken(database.db, issued.token)).toMatchObject({
      id: agent.id,
    });
    const [token] = await callOp(context(), "token.list", {
      actor: agent.handle,
    });
    expect(token).not.toHaveProperty("token");
    expect(token).not.toHaveProperty("tokenHash");
    const [event] = await callOp(context(), "history.list", {
      entity: "api_token",
      entityId: issued.id,
    });
    expect(event.after).not.toHaveProperty("tokenHash");
    await callOp(context(), "token.revoke", { id: token.id });
    expect(await authenticateToken(database.db, issued.token)).toBeNull();
  });
});

describe("sweep and audit", () => {
  it("uses the local date, reschedules due work, expires and extends backlog, and keeps trash", async () => {
    const old = await callOp(context(owner, after(-2)), "task.create", {
      title: "Sweep old",
    });
    const yesterday = await callOp(context(owner, after(-1)), "task.create", {
      title: "Sweep yesterday",
    });
    const due = await callOp(context(), "task.create", {
      title: "Sweep due",
      status: "backlog",
      dueOn: "2026-12-07",
    });
    expect(due.expiresAt).toBeNull();
    const expiry = await callOp(context(owner, after(-8)), "task.create", {
      title: "Sweep expiry",
      status: "backlog",
      assignee: null,
    });
    const extended = await callOp(context(owner, after(-8)), "task.create", {
      title: "Sweep extend",
      status: "backlog",
    });
    const draft = await callOp(context(agent, after(-15)), "task.create", {
      title: "Sweep draft",
    });
    await callOp(context(), "sweep", {});
    await expect(
      callOp(context(), "task.get", { id: old.num }),
    ).resolves.toMatchObject({
      status: "backlog",
      expiresAt: expect.any(String),
    });
    await expect(
      callOp(context(), "task.get", { id: yesterday.num }),
    ).resolves.toMatchObject({ status: "todo", plannedOn: "2026-12-06" });
    await expect(
      callOp(context(), "task.get", { id: due.num }),
    ).resolves.toMatchObject({ status: "todo", plannedOn: "2026-12-07" });
    await expect(
      callOp(context(), "task.get", { id: draft.num }),
    ).resolves.toMatchObject({ status: "trash" });
    const items = await callOp(context(), "inbox.list", {});
    expect(items).toContainEqual(
      expect.objectContaining({ kind: "expiry", task: expiry.num }),
    );
    await expect(callOp(context(), "sweep", {})).resolves.toEqual({
      backlogged: 0,
      scheduled: 0,
      notified: 0,
      trashed: 0,
    });
    await callOp(context(owner, after(1)), "task.extend", { id: extended.num });
    await callOp(context(owner, after(7)), "sweep", {});
    await expect(
      callOp(context(), "task.get", { id: expiry.num }),
    ).resolves.toMatchObject({ status: "trash" });
    await expect(
      callOp(context(), "task.get", { id: extended.num }),
    ).resolves.toMatchObject({ status: "backlog" });
    // Agents cannot take tasks out of the trash; people need no reason.
    await expect(
      callOp(context(agent), "task.status", { id: expiry.num, status: "todo" }),
    ).rejects.toMatchObject({ code: "forbidden" });
    const comments = await callOp(context(), "comment.list", {
      id: expiry.num,
    });
    await expect(
      callOp(context(owner, after(8)), "task.restore", { id: expiry.num }),
    ).resolves.toMatchObject({ status: "backlog" });
    expect(
      await callOp(context(), "comment.list", { id: expiry.num }),
    ).toHaveLength(comments.length);
    await callOp(context(owner, after(8)), "task.status", {
      id: expiry.num,
      status: "trash",
    });
    // Moving a trashed task restores it in one step.
    await expect(
      callOp(context(owner, after(8)), "task.status", {
        id: expiry.num,
        status: "todo",
      }),
    ).resolves.toMatchObject({ status: "todo" });
    await callOp(context(owner, after(8)), "task.status", {
      id: expiry.num,
      status: "trash",
    });
    await callOp(context(owner, after(8)), "task.restore", {
      id: expiry.num,
      reason: "Needed again.",
    });
    expect(
      await callOp(context(), "comment.list", { id: expiry.num }),
    ).toContainEqual(expect.objectContaining({ body: "Needed again." }));
  });

  it("checks newer state before reverting and publishes only committed writes", async () => {
    const bus = new EventBus();
    const emitted: unknown[] = [];
    bus.subscribe((event) => emitted.push(event));
    const task = await callOp(context(agent, start, { bus }), "task.create", {
      title: "Audit draft",
    });
    expect(emitted).toEqual([
      { entity: "task", id: task.id, op: "task.create", actorId: agent.id },
    ]);
    const [creation] = await callOp(context(), "history.list", {
      task: task.num,
    });
    expect(creation).toMatchObject({
      before: null,
      after: { title: task.title },
      actorKind: "agent",
    });
    await callOp(context(agent, after(1)), "task.update", {
      id: task.num,
      title: "Later title",
    });
    await expect(
      callOp(context(agent), "history.revert", { id: creation.id }),
    ).rejects.toMatchObject({ code: "conflict" });
    const [update] = await callOp(context(), "history.list", {
      task: task.num,
    });
    await callOp(context(agent, after(2)), "history.revert", { id: update.id });
    await callOp(context(agent, after(3)), "history.revert", {
      id: creation.id,
    });
    await expect(
      callOp(context(), "task.get", { id: task.num }),
    ).rejects.toMatchObject({ code: "not_found" });
  });

  it("stores sources immediately and writes grounded extraction results in a background transaction", async () => {
    const jobs: Promise<void>[] = [];
    const existing = await callOp(context(), "task.create", {
      title: "Already recorded",
    });
    const extractor = new FakeExtractor({
      tasks: [
        { title: "Extracted action", evidence: "Call the customer" },
        {
          title: "Duplicate",
          evidence: "Call the customer",
          duplicateOf: existing.num,
        },
      ],
      timeline: [
        {
          title: "Planning call",
          kind: "meeting",
          evidence: "Call the customer",
        },
      ],
      projectStatuses: [
        {
          project: "policy",
          text: "Follow-up agreed.",
          evidence: "Call the customer",
        },
      ],
    });
    const source = await callOp(
      context(owner, start, { extractor, background: (job) => jobs.push(job) }),
      "source.ingest",
      {
        kind: "transcript",
        title: "Transcript",
        text: "Call the customer tomorrow.",
        project: "policy",
      },
    );
    expect(source.status).toBe("processing");
    await Promise.all(jobs);
    const metadata = await callOp(context(), "source.get", { id: source.id });
    expect(metadata).toMatchObject({
      status: "ready",
      drafts: { total: 2, pending: 2 },
    });
    expect(metadata).not.toHaveProperty("text");
    const sourceHistory = await callOp(context(), "history.list", {
      entity: "source",
      entityId: source.id,
    });
    const processed = sourceHistory.find(
      (event) => event.after?.status === "ready",
    );
    expect(processed).toBeDefined();
    await expect(
      callOp(context(), "history.revert", { id: processed?.id ?? "" }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("Source processing"),
    });
    expect(
      await callOp(context(), "source.get", { id: source.id, text: true }),
    ).toHaveProperty("text", "Call the customer tomorrow.");
    const [draft] = (
      await callOp(context(), "task.list", {
        status: "draft",
        project: "policy",
      })
    ).filter((task) => task.title === "Extracted action");
    expect(draft).toBeDefined();
    const getSourceRow = async () =>
      (
        await callOp(context(), "source.list", {
          project: "policy",
        })
      ).find((row) => row.id === source.id);
    expect(await getSourceRow()).toMatchObject({
      drafts: { total: 2, pending: 2 },
      error: null,
    });
    await callOp(context(), "task.approve", { id: draft.num });
    expect(await getSourceRow()).toMatchObject({
      drafts: { total: 2, pending: 1 },
    });
    expect(
      await callOp(context(), "comment.list", { id: draft.num }),
    ).toContainEqual(expect.objectContaining({ body: "Call the customer" }));
    expect(
      await callOp(context(), "timeline.list", { project: "policy" }),
    ).toContainEqual(
      expect.objectContaining({ title: "Planning call", sourceId: source.id }),
    );
    expect(
      await callOp(context(), "project.get", { slug: "policy" }),
    ).toMatchObject({ statusText: null });
    expect(
      await callOp(context(), "source.get", { id: source.id }),
    ).toMatchObject({
      meta: {
        projectStatusSuggestions: [
          { project: "policy", text: "Follow-up agreed." },
        ],
      },
    });
  });

  it("reverts a file upload without dropping the bytes needed for a second revert", async () => {
    const data = Buffer.from([255, 0, 10, 128, 42]);
    const file = await storeFile(context(), {
      name: "test.bin",
      mime: "application/octet-stream",
      data,
    });
    expect((await getFile(context(), file.id)).data).toEqual(data);
    const [upload] = await callOp(context(), "history.list", {
      entity: "file",
      entityId: file.id,
    });
    expect(upload.after).not.toHaveProperty("data");
    const undo = await callOp(context(), "history.revert", { id: upload.id });
    await expect(getFile(context(), file.id)).rejects.toMatchObject({
      code: "not_found",
    });
    await callOp(context(), "history.revert", { id: undo.id });
    expect((await getFile(context(), file.id)).data).toEqual(data);
  });

  it("keeps the raw source when AI is unconfigured", async () => {
    const jobs: Promise<void>[] = [];
    const source = await callOp(
      context(owner, start, { background: (job) => jobs.push(job) }),
      "source.ingest",
      {
        kind: "manual",
        title: "Unconfigured",
        text: "  This stays in Zack.\n",
      },
    );
    await Promise.all(jobs);
    expect(
      await callOp(context(), "source.get", { id: source.id, text: true }),
    ).toMatchObject({
      status: "failed",
      error: expect.stringContaining("Kein KI-Schlüssel"),
      text: "  This stays in Zack.\n",
    });
    expect(
      await callOp(context(), "source.list", { status: "failed" }),
    ).toContainEqual(
      expect.objectContaining({
        id: source.id,
        error: expect.stringContaining("Kein KI-Schlüssel"),
        // The hand-off task for a connected agent.
        drafts: { total: 1, pending: 0 },
      }),
    );
  });

  it("hands a person's notes to their agent as a task, and lets an agent file its own", async () => {
    const handed = await callOp(context(owner), "source.ingest", {
      kind: "manual",
      title: "Notizen für den Agenten",
      text: "Punkt eins.",
      extract: "agent",
    });
    expect(handed).toMatchObject({
      status: "ready",
      intakeTask: expect.any(Number),
    });
    const own = await callOp(context(agent), "source.ingest", {
      kind: "manual",
      title: "Eigene Notizen",
      text: "Punkt eins.",
      extract: "agent",
    });
    expect(own).toMatchObject({
      status: "ready",
      next: expect.stringContaining(`citing source ${own.id}`),
    });
    expect(own).not.toHaveProperty("intakeTask");
    // Without the wiki it names only calls the agent has.
    await callOp(context(), "area.set", { area: "wiki", enabled: false });
    try {
      const plain = await callOp(context(agent), "source.ingest", {
        kind: "manual",
        title: "Notizen ohne Wiki",
        text: "Punkt eins.",
        extract: "agent",
      });
      expect(plain).toMatchObject({
        next: expect.stringContaining("timeline.add"),
      });
      expect(JSON.stringify(plain)).not.toMatch(/doc\./);
    } finally {
      await callOp(context(), "area.set", { area: "wiki", enabled: true });
    }
  });
});

describe("agent sessions", () => {
  it("uses a separate prime checkpoint per actor and accepts an ISO cursor", async () => {
    const at = after(30);
    expect(
      await callOp(context(agent, at), "prime", { since: "last" }),
    ).toMatchObject({
      changes: [],
      changesSince: null,
      writingRules: expect.arrayContaining([expect.stringContaining("action")]),
    });
    const task = await callOp(context(owner, after(31)), "task.create", {
      title: "Change after briefing",
    });
    expect(
      await callOp(context(member, after(32)), "prime", { since: "last" }),
    ).toMatchObject({ changes: [], changesSince: null });
    expect(
      await callOp(context(agent, after(32)), "prime", { since: "last" }),
    ).toMatchObject({
      changesSince: expect.any(String),
      changes: [{ op: "task.create", ref: `Z-${task.num}` }],
    });
    expect(
      await callOp(context(agent, after(33)), "prime", { since: "last" }),
    ).toMatchObject({ changes: [] });
    expect(
      await callOp(context(member, after(33)), "prime", {
        since: at.toISOString(),
      }),
    ).toMatchObject({ changes: [{ op: "task.create", ref: `Z-${task.num}` }] });
    const audit = await callOp(context(), "history.list", {});
    expect(audit.some(({ op }) => op.startsWith("prime."))).toBe(false);
  });

  it("returns changes written in the same millisecond after the previous briefing once", async () => {
    const at = after(36);
    await callOp(context(agent, at), "prime", {});
    const task = await callOp(context(owner, at), "task.create", {
      title: "Same-timestamp change",
    });
    expect(
      await callOp(context(agent, at), "prime", { since: "last" }),
    ).toMatchObject({ changes: [{ op: "task.create", ref: `Z-${task.num}` }] });
    expect(
      await callOp(context(agent, at), "prime", { since: "last" }),
    ).toMatchObject({ changes: [] });
  });

  it("claims once under contention and records one evidence comment", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Claim once",
      assignee: null,
    });
    const [claimed, rejected] = await Promise.allSettled([
      callOp(context(agent), "task.claim", { id: task.num }),
      callOp(context(member), "task.claim", { id: task.num }),
    ]);
    const results = [claimed, rejected];
    const winner = claimed.status === "fulfilled" ? agent : member;
    expect(results).toContainEqual({
      status: "fulfilled",
      value: expect.objectContaining({
        status: "doing",
        assigneeId: winner.id,
      }),
    });
    expect(results).toContainEqual({
      status: "rejected",
      reason: expect.objectContaining({ code: "conflict" }),
    });
    const proofTask =
      winner === agent
        ? task
        : await callOp(context(), "task.create", {
            title: "Agent evidence",
            assignee: agent.handle,
          });
    const input = { id: proofTask.num, status: "done" } as const;
    await expect(
      callOp(context(agent), "task.status", input),
    ).rejects.toMatchObject({
      code: "validation",
      message: expect.stringContaining("note"),
    });
    await expect(
      callOp(context(agent), "task.status", { ...input, note: "one\ntwo" }),
    ).rejects.toMatchObject({ code: "validation" });
    await callOp(context(agent), "task.claim", { id: proofTask.num });
    await callOp(context(agent), "task.status", {
      ...input,
      note: "Tests passed.",
    });
    await callOp(context(agent), "task.status", input);
    expect(
      await callOp(context(), "comment.list", { id: proofTask.num }),
    ).toEqual([expect.objectContaining({ body: "Tests passed." })]);
    await expect(
      callOp(context(), "task.status", { id: task.num, status: "done" }),
    ).resolves.toMatchObject({ status: "done" });
  });

  it("patches an exact wiki match, rejecting none and overlapping multiple matches", async () => {
    const slug = "patch-test";
    // Another person's page: the agent's patch waits for that person.
    await callOp(context(member), "doc.create", {
      slug,
      title: "Patch",
      bodyMd: "aaa / unique",
    });
    await expect(
      callOp(context(agent), "doc.edit", { slug, old: "missing", new: "" }),
    ).rejects.toThrow("No exact match");
    await expect(
      callOp(context(agent), "doc.edit", { slug, old: "aa", new: "" }),
    ).rejects.toThrow("Multiple matches");
    await expect(
      callOp(context(agent), "doc.edit", { slug, old: "unique", new: "$&" }),
    ).resolves.toMatchObject({ suggested: true, bodyMd: "aaa / unique" });
    await expect(
      callOp(context(member), "doc.edit", { slug, old: "unique", new: "$&" }),
    ).resolves.toMatchObject({ bodyMd: "aaa / $&" });
    expect(await callOp(context(), "doc.history", { slug })).toHaveLength(2);
  });

  it("lets a short patch update a long existing document", async () => {
    const slug = "patch-long-doc";
    const text = "x".repeat(9000);
    await callOp(context(member), "doc.create", {
      slug,
      title: "Long Markdown",
      bodyMd: `old ${text}`,
    });
    await expect(
      callOp(context(agent), "doc.edit", { slug, old: "old", new: "new" }),
    ).resolves.toMatchObject({ suggested: true });
    await expect(
      callOp(context(member), "doc.edit", { slug, old: "old", new: "new" }),
    ).resolves.toMatchObject({ bodyMd: `new ${text}` });
    // On its own person's page the agent's exact patch applies at once.
    await callOp(context(), "doc.create", {
      slug: "patch-own",
      title: "Own",
      bodyMd: `alt ${text}`,
    });
    await expect(
      callOp(context(agent), "doc.edit", {
        slug: "patch-own",
        old: "alt",
        new: "neu",
      }),
    ).resolves.toMatchObject({ bodyMd: `neu ${text}` });
  });

  it("ignores legacy expiry dates and promotes due tasks two days early", async () => {
    const task = await callOp(context(owner, after(-8)), "task.create", {
      title: "Deadline fixture",
      dueOn: "2027-01-21",
      status: "backlog",
    });
    await database.db
      .update(schema.task)
      .set({ expiresAt: after(-1).toISOString() })
      .where(eq(schema.task.id, task.id));
    await callOp(context(owner, new Date("2027-01-18T12:00:00Z")), "sweep", {});
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { status: "backlog" },
    );
    expect(
      (await callOp(context(), "inbox.list", {})).some(
        (item) => item.task === task.num && item.kind === "expiry",
      ),
    ).toBe(false);
    await callOp(context(owner, new Date("2027-01-18T23:00:00Z")), "sweep", {});
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { status: "todo", plannedOn: "2027-01-19" },
    );
  });

  it("keeps the emoji and credential checks for agents and leaves style to the rules", async () => {
    for (const [values, message] of [
      [{ title: "Emoji 🚀" }, "Remove emoji"],
      [
        {
          title: "Writing rules",
          body: "Deploy key: ghp_abcdefghijklmnopqrstuvwxyz0123",
        },
        "Possible credential",
      ],
      [
        { title: "Writing rules", body: "password: hunter2hunter2" },
        "Possible credential",
      ],
    ] as const) {
      await expect(
        callOp(context(agent), "task.create", values),
      ).rejects.toThrow(message);
      await expect(
        callOp(context(), "task.create", values),
      ).resolves.toBeTruthy();
    }
    for (const body of [
      "Gerne, ich prüfe es.",
      "Klar, die Prüfung ist durch.",
      "- Run the checks\nHope this helps!",
    ])
      await expect(
        callOp(context(agent), "task.create", {
          title: `Style ${body.length}`,
          body,
        }),
      ).resolves.toMatchObject({ body });
  });
});

describe("write safeguards", () => {
  it.each(["body", "status"] as const)(
    "reverts an agent title edit while preserving a later %s change",
    async (field) => {
      const task = await callOp(context(agent), "task.create", {
        title: `Revert check ${field === "body" ? 1 : 2}`,
      });
      const { events = [] } = await invokeOpWithEvents(
        context(agent, after(1)),
        "task.update",
        { id: task.num, title: "Agent title" },
      );
      const ctx = context(owner, after(2));
      if (field === "body") {
        await callOp(ctx, "task.update", { id: task.num, body: "Later body" });
      } else {
        await callOp(ctx, "task.approve", { id: task.num });
      }
      const later = await callOp(ctx, "task.get", { id: task.num });
      await callOp(context(owner, after(3)), "history.revert", {
        id: events[0],
      });
      const restored = await callOp(ctx, "task.get", { id: task.num });
      expect(restored).toEqual({
        ...later,
        title: task.title,
        updatedAt: expect.any(String),
      });
      expect(new Date(restored.updatedAt)).toEqual(after(3));
    },
  );

  it("rejects reverting a status transition when newer transitions changed its planned date", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Start work",
    });
    const status = (day: number, status: "doing" | "todo") =>
      invokeOpWithEvents(context(owner, after(day)), "task.status", {
        id: task.num,
        status,
      });
    const { events = [] } = await status(1, "doing");
    await status(2, "todo");
    await status(3, "doing");
    const current = await callOp(context(), "task.get", { id: task.num });
    expect(current.plannedOn).not.toBe(task.plannedOn);
    await expect(
      callOp(context(), "history.revert", { id: events[0] }),
    ).rejects.toMatchObject({ code: "conflict" });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      {
        status: "doing",
        plannedOn: current.plannedOn,
      },
    );
  });

  it("allows only humans to restore a rejected draft", async () => {
    const draft = await callOp(context(agent), "task.create", {
      title: "Rejected draft",
    });
    await callOp(context(), "task.reject", { id: draft.num });
    const restore = {
      id: draft.num,
      reason: "Needed again",
      status: "todo",
    } as const;
    await expect(
      callOp(context(agent), "task.restore", restore),
    ).rejects.toMatchObject({
      code: "forbidden",
      hint: expect.stringContaining("owner"),
    });
    await expect(
      callOp(context(member), "task.restore", restore),
    ).resolves.toMatchObject({
      status: "todo",
    });
  });

  it("protects big tasks from agent downgrades and closes review through approval", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Owner review",
      weight: "big",
      assignee: agent.handle,
    });
    await expect(
      callOp(context(agent), "task.update", { id: task.num, weight: "easy" }),
    ).rejects.toMatchObject({
      code: "forbidden",
      hint: expect.stringContaining("human"),
    });
    const promoted = await callOp(context(member), "task.create", {
      title: "Promoted for review",
    });
    const upgrade = await invokeOpWithEvents(context(member), "task.update", {
      id: promoted.num,
      weight: "big",
    });
    // People may undo their own change without asking anyone.
    await expect(
      callOp(context(member), "history.revert", {
        id: upgrade.events?.[0] ?? "",
      }),
    ).resolves.toBeDefined();
    await updateStand(task.num);
    await expect(
      callOp(context(agent), "task.status", {
        id: task.num,
        status: "done",
        note: "Shipped.",
      }),
    ).resolves.toMatchObject({ status: "review" });
    await expect(
      callOp(context(agent), "task.status", {
        id: task.num,
        status: "done",
        note: "Shipped.",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    // A person closing work in review approves it.
    await expect(
      callOp(context(member), "task.status", { id: task.num, status: "done" }),
    ).resolves.toMatchObject({ status: "done", approvedBy: member.id });
    await expect(
      callOp(context(member), "task.update", { id: task.num, weight: "easy" }),
    ).resolves.toMatchObject({ weight: "easy" });
  });

  it("places projects among tied siblings and undoes both parent and ordering", async () => {
    const make = (name: string, parent?: string) =>
      callOp(context(), "project.create", {
        name,
        slug: name,
        parent,
        tier: "firma",
        sort: 0,
      });
    const root = await make("move-root");
    await make("move-a", root.slug);
    await make("move-b", root.slug);
    const dormant = await make("move-dormant", root.slug);
    await database.db
      .update(schema.project)
      .set({ dormantAt: start.toISOString() })
      .where(eq(schema.project.id, dormant.id));
    const child = await make("move-child");
    const children = async () =>
      (await callOp(context(), "project.list", { limit: 500 }))
        .filter((p) => p.parentId === root.id)
        .map((p) => [p.slug, p.sort]);
    const before = await children();
    const result = await invokeOpWithEvents(context(), "project.update", {
      slug: child.slug,
      parent: root.slug,
      before: "move-b",
    });
    expect((await children()).map(([slug]) => slug)).toEqual([
      "move-a",
      "move-child",
      "move-b",
    ]);
    expect(
      await callOp(context(), "project.get", { slug: dormant.slug }),
    ).toMatchObject({ dormantAt: expect.any(String), sort: 0 });
    for (const id of [...(result.events ?? [])].reverse())
      await callOp(context(), "history.revert", { id });
    expect(await children()).toEqual(before);
    expect(
      await callOp(context(), "project.get", { slug: child.slug }),
    ).toMatchObject({ parentId: null, sort: 0 });
  });

  it("rejects older wiki and project moves that would restore a cycle", async () => {
    for (const prefix of ["doc", "project"] as const) {
      const first = `${prefix}-cycle-first`;
      const second = `${prefix}-cycle-second`;
      const move = (slug: string, parent: string | null) =>
        prefix === "doc"
          ? invokeOpWithEvents(context(), "doc.move", { slug, parent })
          : invokeOpWithEvents(context(), "project.update", { slug, parent });
      if (prefix === "doc") {
        await callOp(context(), "doc.create", { slug: first, title: first });
        await callOp(context(), "doc.create", {
          slug: second,
          title: second,
          parent: first,
        });
      } else {
        await callOp(context(), "project.create", {
          slug: first,
          name: first,
          tier: "firma",
        });
        await callOp(context(), "project.create", {
          slug: second,
          name: second,
          tier: "firma",
          parent: first,
        });
      }
      const detached = await move(second, null);
      await move(first, second);
      await expect(
        callOp(context(), "history.revert", {
          id: detached.events?.[0] ?? "",
        }),
      ).rejects.toMatchObject({ code: "conflict" });
      const get = prefix === "doc" ? "doc.get" : "project.get";
      expect(await callOp(context(), get, { slug: second })).toMatchObject({
        parentId: null,
      });
    }
    const root = await callOp(context(), "doc.get", {
      slug: "doc-cycle-second",
    });
    const child = await callOp(context(), "doc.get", {
      slug: "doc-cycle-first",
    });
    // Old databases can already contain a cycle produced before the safeguard.
    await database.db
      .update(schema.doc)
      .set({ parentId: child.id })
      .where(eq(schema.doc.id, root.id));
    try {
      await expect(
        callOp(context(), "doc.create", {
          slug: "doc-cycle-unsafe-child",
          title: "Unsafe child",
          parent: root.slug,
        }),
      ).rejects.toMatchObject({ code: "validation" });
    } finally {
      await database.db
        .update(schema.doc)
        .set({ parentId: null })
        .where(eq(schema.doc.id, root.id));
    }
  });

  it("returns the audit ID for each edit and no IDs for a no-op", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Before undo",
    });
    const edit = (title: string) =>
      invokeOpWithEvents(context(), "task.update", { id: task.num, title });
    const older = await edit("First edit");
    const newer = await edit("Second edit");
    const oldId = older.events?.[0] ?? "";
    const newId = newer.events?.[0] ?? "";
    expect(oldId).not.toBe(newId);
    await expect(
      callOp(context(), "history.revert", { id: oldId }),
    ).rejects.toMatchObject({ code: "conflict" });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { title: "Second edit" },
    );
    await callOp(context(), "history.revert", { id: newId });
    await callOp(context(), "history.revert", { id: oldId });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { title: "Before undo" },
    );
    await expect(
      invokeOpWithEvents(context(), "task.update", { id: task.num }),
    ).resolves.toMatchObject({ events: [] });
  });

  it("rejects an autosave when someone else edited the same wiki revision", async () => {
    const doc = await callOp(context(), "doc.create", {
      slug: "autosave-revision",
      title: "Autosave",
      bodyMd: "First version",
    });
    const edit = await callOp(context(member), "doc.edit", {
      slug: doc.slug,
      old: "First",
      new: "Agent",
    });
    const update = {
      slug: doc.slug,
      bodyMd: "Browser version",
      expectedUpdatedAt: doc.updatedAt,
    };
    await expect(callOp(context(), "doc.update", update)).rejects.toMatchObject(
      { code: "conflict" },
    );
    expect(
      await callOp(context(), "doc.get", { slug: doc.slug }),
    ).toMatchObject({ bodyMd: "Agent version" });
    await expect(
      callOp(context(), "doc.update", {
        ...update,
        expectedUpdatedAt: edit.updatedAt,
      }),
    ).resolves.toMatchObject({
      bodyMd: "Browser version",
    });
  });

  it("reads a prime checkpoint without advancing it in readonly mode", async () => {
    const briefing = after(50);
    await callOp(context(agent, briefing), "prime", {});
    const task = await callOp(context(owner, after(51)), "task.create", {
      title: "After checkpoint",
    });
    const expected = {
      changesSince: briefing.toISOString(),
      changes: [{ op: "task.create", ref: `Z-${task.num}` }],
    };
    expect(
      await callOp(context(agent, after(52), { readonly: true }), "prime", {
        since: "last",
      }),
    ).toMatchObject(expected);
    expect(
      await callOp(context(agent, after(53)), "prime", { since: "last" }),
    ).toMatchObject(expected);
  });

  it("preserves intervening edits to a suggested field and accepts legacy suggestions", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Suggestion baseline",
      body: null,
    });
    const proposed = await callOp(context(agent), "task.update", {
      id: task.num,
      body: "Proposed body",
    });
    const id = proposed.suggestion?.id ?? "";
    await callOp(context(member), "task.update", {
      id: task.num,
      body: "Human edit",
    });
    await expect(
      callOp(context(), "suggestion.apply", { id }),
    ).rejects.toMatchObject({ code: "conflict" });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { body: "Human edit" },
    );
    await database.db
      .update(schema.comment)
      .set({ patch: { body: "Legacy suggestion" } })
      .where(eq(schema.comment.id, id));
    await callOp(context(), "suggestion.apply", { id });
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      { body: "Legacy suggestion" },
    );
  });

  it("moves an open expiry card with reassignment and preserves the deadline", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Backlog handoff",
      status: "backlog",
      assignee: member.handle,
    });
    const [card] = await database.db
      .insert(schema.inboxItem)
      .values({
        taskId: task.id,
        actorId: member.id,
        kind: "expiry",
      })
      .returning();
    await callOp(context(), "task.assign", {
      id: task.num,
      assignee: agent.handle,
    });
    // An agent does not decide whether it lapses: whoever gave it does.
    expect(await callOp(context(), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ id: card.id, kind: "expiry" }),
    );
    await callOp(context(), "task.assign", { id: task.num, assignee: null });
    const [moved] = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.id, card.id));
    expect(moved).toMatchObject({
      actorId: owner.id,
      createdAt: card.createdAt,
      clearedAt: null,
    });
  });
});

describe("history revert conflicts", () => {
  const revert = (
    event: Awaited<ReturnType<typeof invokeOpWithEvents>>,
    actor = owner,
  ) =>
    callOp(context(actor, after(3)), "history.revert", {
      id: event.events?.[0] ?? "",
    });
  const newerChanges = {
    code: "conflict",
    message: expect.stringContaining("Revert newer changes first"),
  };

  async function rewriteSnapshots(
    id: string,
    rewrite: (snapshot: schema.Snapshot) => schema.Snapshot,
  ) {
    const [event] = await database.db
      .select()
      .from(schema.event)
      .where(eq(schema.event.id, id));
    const rewriteChange = ({
      before,
      after,
    }: Pick<schema.Change, "before" | "after">) => ({
      before: before && rewrite(before),
      after: after && rewrite(after),
    });
    await database.db
      .update(schema.event)
      .set({
        ...rewriteChange(event),
        changes: event.changes.map((change) => ({
          ...change,
          ...rewriteChange(change),
        })),
      })
      .where(eq(schema.event.id, id));
  }

  it("reverts a legacy update when omitted columns hold their defaults", async () => {
    const slug = "legacy-update";
    const original = await callOp(context(), "project.create", {
      slug,
      name: "Original name",
      tier: "firma",
      color: "blue",
    });
    const edit = await invokeOpWithEvents(context(), "project.update", {
      slug,
      name: "Edited name",
    });
    await rewriteSnapshots(
      edit.events?.[0] ?? "",
      ({ sort: _sort, statusText: _statusText, ...row }) => ({
        ...row,
        droppedColumn: "historical value",
      }),
    );

    await revert(edit);
    // The revert itself is activity on the project.
    await expect(callOp(context(), "project.get", { slug })).resolves.toEqual({
      ...original,
      lastActivityAt: expect.any(String),
    });
  });

  it("reverts a legacy create only while omitted columns hold their defaults", async () => {
    const slug = "legacy-create";
    const creation = await invokeOpWithEvents(context(), "project.create", {
      slug,
      name: "Legacy project",
      tier: "firma",
    });
    await rewriteSnapshots(
      creation.events?.[0] ?? "",
      ({ sort: _sort, color: _color, ...row }) => row,
    );

    await callOp(context(), "project.update", { slug, sort: 7 });
    await expect(revert(creation)).rejects.toMatchObject(newerChanges);
    await callOp(context(), "project.update", { slug, sort: 0, color: "red" });
    await expect(revert(creation)).rejects.toMatchObject(newerChanges);
    await callOp(context(), "project.update", { slug, color: null });

    await revert(creation);
    await expect(
      callOp(context(), "project.get", { slug }),
    ).rejects.toMatchObject({ code: "not_found" });
  });

  it("restores a legacy delete with database defaults and preserved fields", async () => {
    const slug = "legacy-delete";
    await callOp(context(), "project.create", {
      slug,
      name: "Legacy timeline project",
      tier: "firma",
    });
    const entry = await callOp(context(), "timeline.add", {
      project: slug,
      title: "Removed note",
      body: "Preserve this text",
      kind: "note",
      level: 1,
    });
    const removal = await invokeOpWithEvents(context(), "timeline.remove", {
      id: entry.id,
    });
    await rewriteSnapshots(
      removal.events?.[0] ?? "",
      ({ level: _level, sourceId: _sourceId, ...row }) => ({
        ...row,
        droppedColumn: "historical value",
      }),
    );

    await revert(removal);
    await expect(
      callOp(context(), "timeline.list", { project: slug }),
    ).resolves.toEqual([
      {
        id: entry.id,
        at: entry.at,
        kind: "note",
        level: 2,
        title: "Removed note",
        body: "Preserve this text",
        project: slug,
        taskId: null,
        task: null,
        sourceId: null,
        actorId: owner.id,
      },
    ]);
  });

  it("blocks undoing a downgrade after completion", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Work requiring review",
      weight: "big",
      assignee: member.handle,
    });
    const downgrade = await invokeOpWithEvents(
      context(owner, after(1)),
      "task.update",
      {
        id,
        weight: "easy",
      },
    );
    await callOp(context(member, after(2)), "task.status", {
      id,
      status: "done",
    });
    await expect(revert(downgrade)).rejects.toMatchObject(newerChanges);
    expect(await callOp(context(), "task.get", { id })).toMatchObject({
      weight: "easy",
      status: "done",
      approvedAt: null,
    });
  });

  it("blocks an agent undoing a title edit after draft approval", async () => {
    const { num: id } = await callOp(context(agent), "task.create", {
      title: "Draft title",
    });
    const edit = await invokeOpWithEvents(
      context(agent, after(1)),
      "task.update",
      {
        id,
        title: "Approved title",
      },
    );
    await callOp(context(owner, after(2)), "task.approve", { id });
    await expect(revert(edit, agent)).rejects.toMatchObject(newerChanges);
    expect(await callOp(context(), "task.get", { id })).toMatchObject({
      title: "Approved title",
      status: "todo",
    });
  });

  it("blocks undoing a deadline after moving to backlog", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Deadline before backlog",
    });
    const dueOn = "2026-12-20";
    const edit = await invokeOpWithEvents(
      context(owner, after(1)),
      "task.update",
      { id, dueOn },
    );
    await callOp(context(owner, after(2)), "task.status", {
      id,
      status: "backlog",
    });
    await expect(revert(edit)).rejects.toMatchObject(newerChanges);
    expect(await callOp(context(), "task.get", { id })).toMatchObject({
      status: "backlog",
      dueOn,
      expiresAt: null,
    });
  });

  it("blocks undoing a decline after answer options were added", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Handoff with follow-up question",
      assignee: member.handle,
    });
    const decline = await invokeOpWithEvents(
      context(member, after(1)),
      "task.decline",
      { id },
    );
    await callOp(context(owner, after(2)), "task.update", {
      id,
      options: ["Yes", "No"],
    });
    await expect(revert(decline)).rejects.toMatchObject(newerChanges);
    expect(await callOp(context(), "task.get", { id })).toMatchObject({
      assignee: owner.handle,
      options: ["Yes", "No"],
    });
    expect(await callOp(context(), "inbox.list", {})).toContainEqual(
      expect.objectContaining({ task: id, kind: "answer" }),
    );
  });

  it.each([
    ["applying a suggestion on a now-trashed task", "suggestion.apply"],
    ["trashing a task with a now-dismissed suggestion", "task.status"],
  ] as const)("hides the suggestion card after undoing %s", async (_, undo) => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Original suggestion title",
    });
    const { suggestion } = await callOp(context(agent), "task.update", {
      id,
      title: "Suggested title",
    });
    const commentId = suggestion?.id ?? "";
    const card = (await callOp(context(), "inbox.list", {})).find(
      (item) => item.commentId === commentId,
    );
    expect(card).toBeDefined();
    const trash = (day: number) =>
      invokeOpWithEvents(context(owner, after(day)), "task.status", {
        id,
        status: "trash",
      });
    const before = (await callOp(context(), "prime", {})).inbox.suggestion ?? 0;
    if (undo === "suggestion.apply") {
      const apply = await invokeOpWithEvents(context(owner, after(1)), undo, {
        id: commentId,
      });
      await trash(2);
      await revert(apply);
      expect(await callOp(context(), "task.get", { id })).toMatchObject({
        title: "Original suggestion title",
        status: "trash",
      });
    } else {
      const trashed = await trash(1);
      await callOp(context(owner, after(2)), "suggestion.dismiss", {
        id: commentId,
      });
      await revert(trashed);
      expect(await callOp(context(), "task.get", { id })).toMatchObject({
        status: "todo",
      });
    }
    const [restoredCard] = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.commentId, commentId));
    expect(restoredCard).toMatchObject({ id: card?.id, clearedAt: null });
    for (const cleared of [false, true]) {
      expect(
        await callOp(context(), "inbox.list", { cleared }),
      ).not.toContainEqual(expect.objectContaining({ commentId }));
    }
    expect((await callOp(context(), "prime", {})).inbox.suggestion ?? 0).toBe(
      before - 1,
    );
  });

  it("blocks undoing reassignment to an agent after work becomes hard", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Work for an agent",
      assignee: agent.handle,
    });
    const reassignment = await invokeOpWithEvents(
      context(owner, after(1)),
      "task.assign",
      {
        id,
        assignee: member.handle,
      },
    );
    await callOp(context(owner, after(2)), "task.update", {
      id,
      weight: "hard",
    });
    await expect(revert(reassignment)).rejects.toMatchObject(newerChanges);
    expect(await callOp(context(), "task.get", { id })).toMatchObject({
      weight: "hard",
      assignee: member.handle,
    });
  });
});

describe("task.decline", () => {
  it("rejects a decline to a disabled creator or agent owner", async () => {
    const [user] = await database.db
      .insert(schema.user)
      .values({
        id: "decline-recipient",
        name: "Decline Recipient",
        email: "decline-recipient@example.test",
      })
      .returning();
    const recipient = await provisionActor(database.db, user);
    await callOp(context(recipient), "agent.create", {
      handle: "decline-agent",
    });
    const [ownedAgent] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, "decline-agent"));
    const tasks = await Promise.all(
      [recipient, ownedAgent].map((creator, index) =>
        callOp(context(creator), "task.create", {
          title: `Task with disabled recipient ${index + 1}`,
          assignee: member.handle,
          confirmed: true,
        }),
      ),
    );
    // An agent's task for a colleague arrives as a draft; the colleague
    // accepts it before handing it back.
    for (const task of tasks)
      if (task.status === "draft")
        await callOp(context(member), "task.approve", { id: task.num });
    await callOp(context(), "actor.update", {
      handle: recipient.handle,
      disabled: true,
    });
    for (const { id, num } of tasks) {
      const cards = () =>
        database.db
          .select()
          .from(schema.inboxItem)
          .where(eq(schema.inboxItem.taskId, id));
      const before = await cards();
      await expect(
        callOp(context(member), "task.decline", { id: num }),
      ).rejects.toMatchObject({ code: "conflict", hint: expect.any(String) });
      expect(await callOp(context(), "task.get", { id: num })).toMatchObject({
        assignee: member.handle,
      });
      expect(await cards()).toEqual(before);
      expect(await callOp(context(), "comment.list", { id: num })).toEqual([]);
    }
  });

  it("returns work in progress, clears only the decliner's cards, and reverts atomically", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Work to return",
      assignee: member.handle,
      options: ["Yes", "No"],
    });
    const id = `Z-${task.num}`;
    const started = await callOp(context(member), "task.claim", { id });
    const [otherCard] = await database.db
      .insert(schema.inboxItem)
      .values({ taskId: task.id, actorId: agent.id, kind: "assigned" })
      .returning();
    const cards = () =>
      database.db
        .select()
        .from(schema.inboxItem)
        .where(eq(schema.inboxItem.taskId, task.id));
    const before = await cards();
    const now = after(1);
    const { data, events } = await invokeOpWithEvents(
      context(member, now),
      "task.decline",
      { id, reason: "  Keine Kapazität.  " },
    );
    expect(events).toHaveLength(1);
    expect(data).toMatchObject({
      id: task.id,
      assigneeId: owner.id,
      status: "todo",
      plannedOn: "2026-12-08",
    });
    const changed = await cards();
    expect(changed).toHaveLength(before.length + 1);
    expect(changed).toContainEqual(otherCard);
    expect(changed).toContainEqual(
      expect.objectContaining({
        actorId: owner.id,
        kind: "assigned",
        clearedAt: null,
      }),
    );
    const cleared = changed.filter((card) => card.actorId === member.id);
    expect(cleared).toEqual(
      expect.arrayContaining(
        ["assigned", "answer"].map((kind) =>
          expect.objectContaining({
            kind,
            action: "declined",
            clearedAt: expect.any(String),
          }),
        ),
      ),
    );
    for (const card of cleared)
      expect(new Date(card.clearedAt ?? "")).toEqual(now);
    const comments = () => callOp(context(), "comment.list", { id });
    expect(await comments()).toEqual([
      expect.objectContaining({
        author: member.handle,
        body: "Zurückgegeben: Keine Kapazität.",
      }),
    ]);

    const received = await callOp(context(owner), "inbox.list", {});
    expect(received).toContainEqual(
      expect.objectContaining({
        kind: "assigned",
        task: task.num,
        from: member.handle,
        comment: "Zurückgegeben: Keine Kapazität.",
      }),
    );

    await callOp(context(owner, after(2)), "history.revert", {
      id: events?.[0] ?? "",
    });
    expect(await cards()).toEqual(expect.arrayContaining(before));
    expect(await cards()).toHaveLength(before.length);
    expect(await comments()).toEqual([]);
    expect(await callOp(context(), "task.get", { id })).toMatchObject({
      assignee: member.handle,
      status: started.status,
      plannedOn: started.plannedOn,
    });
  });

  it("returns an agent-created backlog task to its owner and transfers the open expiry card", async () => {
    const draft = await callOp(context(agent), "task.create", {
      title: "Expiry card follows the task",
      status: "backlog",
      confirmed: true,
      assignee: member.handle,
    });
    // For a colleague, confirmed still arrives as a draft they accept.
    expect(draft).toMatchObject({ status: "draft", hint: expect.any(String) });
    await callOp(context(member), "task.approve", { id: draft.num });
    const task = await callOp(context(member), "task.status", {
      id: draft.num,
      status: "backlog",
    });
    const [expiryCard, closedCard] = await database.db
      .insert(schema.inboxItem)
      .values([
        { taskId: task.id, actorId: member.id, kind: "expiry" },
        {
          taskId: task.id,
          actorId: member.id,
          kind: "expiry",
          clearedAt: start.toISOString(),
        },
      ])
      .returning();
    const id = task.num;
    await expect(
      callOp(context(member, after(1)), "task.decline", { id }),
    ).resolves.toMatchObject({
      status: "backlog",
      assigneeId: owner.id,
      expiresAt: task.expiresAt,
    });
    const cards = await database.db
      .select()
      .from(schema.inboxItem)
      .where(eq(schema.inboxItem.taskId, task.id));
    expect(cards).toContainEqual({ ...expiryCard, actorId: owner.id });
    expect(cards).toContainEqual(closedCard);
    expect(await callOp(context(), "comment.list", { id })).toEqual([
      expect.objectContaining({ body: "Zurückgegeben." }),
    ]);
  });

  it("rejects declines from anyone other than the current assignee", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Assigned to a member",
      assignee: member.handle,
    });
    await expect(
      callOp(context(), "task.decline", { id: task.num }),
    ).rejects.toMatchObject({
      code: "forbidden",
      hint: expect.stringContaining("assignee"),
    });
  });

  it("rejects drafts and tasks that would go back to the caller", async () => {
    const draft = await callOp(context(agent), "task.create", {
      title: "Draft for a member",
      assignee: member.handle,
    });
    await expect(
      callOp(context(member), "task.decline", { id: draft.num }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("task.approve"),
    });
    const task = await callOp(context(agent), "task.create", {
      title: "Work for my owner",
      assignee: owner.handle,
      confirmed: true,
    });
    await expect(
      callOp(context(), "task.decline", { id: task.num }),
    ).rejects.toMatchObject({
      code: "conflict",
      hint: "Delete or finish the task.",
    });
  });

  it("validates the trimmed reason and applies agent comment rules", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Work for an agent",
      assignee: agent.handle,
    });
    const id = task.num;
    for (const reason of ["x".repeat(201), "First. Second. Third. Fourth."]) {
      await expect(
        callOp(context(agent), "task.decline", { id, reason }),
      ).rejects.toMatchObject({ code: "validation" });
    }
    expect(await callOp(context(), "comment.list", { id })).toEqual([]);
    await updateStand(id);
    await expect(
      callOp(context(agent), "task.decline", {
        id,
        reason: `  ${"x".repeat(200)}  `,
      }),
    ).resolves.toMatchObject({ assigneeId: owner.id, status: "todo" });
  });
});

describe("owner task handover", () => {
  const notes = {
    goal: "Complete the import",
    done: "Checked the source files",
    next: "Run the import",
    where: "Task history",
    open: "None",
  };
  const workingAgent = () =>
    context(agent, start, { scopes: scopesFor("work") });

  it("records the agent acting for its owner and sends the recipient’s assignment card", async () => {
    const task = await callOp(context(member), "task.create", {
      title: "Delegated import handover",
      assignee: owner.handle,
    });
    const assign = { id: task.num, assignee: member.handle };
    await expect(
      callOp(workingAgent(), "task.assign", assign),
    ).rejects.toMatchObject({
      code: "validation",
      message: expect.stringContaining("task.stand"),
    });

    await callOp(workingAgent(), "task.stand", { id: task.num, ...notes });
    await callOp(workingAgent(), "task.assign", assign);

    const events = await callOp(context(), "history.list", { task: task.num });
    expect(events).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          op: "task.stand",
          actorId: agent.id,
          forOwnerId: owner.id,
          after: expect.objectContaining({
            stand: expect.objectContaining({
              ...notes,
              by: agent.id,
              current: true,
            }),
          }),
        }),
        expect.objectContaining({
          op: "task.assign",
          actorId: agent.id,
          forOwnerId: owner.id,
          after: expect.objectContaining({
            assigneeId: member.id,
            stand: expect.objectContaining({ by: agent.id, current: false }),
          }),
        }),
      ]),
    );
    const cards = await callOp(context(member), "inbox.list", {});
    expect(cards.filter((row) => row.task === task.num)).toEqual([
      expect.objectContaining({
        kind: "assigned",
        role: "blocker",
        from: owner.handle,
        fromKind: "human",
        assignee: member.handle,
        assignmentAgent: agent.handle,
        stand: expect.objectContaining(notes),
      }),
    ]);
    const ownerCards = await callOp(context(), "inbox.list", {});
    expect(ownerCards.some((row) => row.task === task.num)).toBe(false);

    const handover = events.find((event) => event.op === "task.assign");
    await callOp(context(), "history.revert", { id: handover?.id ?? "" });
    await expect(
      callOp(context(), "task.get", { id: task.num }),
    ).resolves.toMatchObject({ assigneeId: owner.id });
  });

  it("rejects a delegated Stand for status transitions that require a Stand", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Keep delegated work in progress",
      assignee: owner.handle,
      weight: "big",
    });
    await callOp(context(), "task.status", { id, status: "doing" });
    await callOp(workingAgent(), "task.stand", { id, ...notes });
    for (const status of ["backlog", "review"] as const) {
      await expect(
        callOp(workingAgent(), "task.status", { id, status }),
      ).rejects.toMatchObject({ code: "validation" });
    }
  });

  it.each(["self", "unassigned"] as const)(
    "refuses delegated assignment to %s",
    async (target) => {
      const { num: id } = await callOp(context(), "task.create", {
        title: `Keep large work with its owner: ${target}`,
        assignee: owner.handle,
        weight: "big",
      });
      await callOp(workingAgent(), "task.stand", { id, ...notes });
      await expect(
        callOp(workingAgent(), "task.assign", {
          id,
          assignee: target === "self" ? agent.handle : null,
        }),
      ).rejects.toMatchObject({ code: "forbidden" });
    },
  );

  it.each(["disabledAt", "removedAt"] as const)(
    "refuses both delegated writes with a classic token when the owner has %s",
    async (field) => {
      const [person] = await database.db
        .insert(schema.actor)
        .values({
          kind: "human",
          handle: `inactive-owner-${field.toLowerCase()}`,
          name: "Toni Hartwig",
        })
        .returning();
      const handle = `inactive-agent-${field.toLowerCase()}`;
      await callOp(context(person), "agent.create", { handle });
      const { token } = await callOp(context(person), "token.create", {
        name: "Handover regression",
        actor: handle,
      });
      const { num: id } = await callOp(context(person), "task.create", {
        title: `Handover after owner deactivation: ${field}`,
        assignee: person.handle,
      });
      const authenticated = await authenticateToken(database.db, token);
      if (!authenticated) throw new Error("Expected an active agent token");
      await callOp(context(authenticated), "task.stand", { id, ...notes });

      // Exercise stale ownership where the classic agent credential survives.
      await database.db
        .update(schema.actor)
        .set({ [field]: start.toISOString() })
        .where(eq(schema.actor.id, person.id));
      expect(await authenticateToken(database.db, token)).toMatchObject({
        id: authenticated.id,
      });
      const results = await Promise.allSettled([
        callOp(context(authenticated), "task.stand", { id, ...notes }),
        callOp(context(authenticated), "task.assign", {
          id,
          assignee: member.handle,
        }),
      ]);
      for (const result of results) {
        expect(result).toMatchObject({
          status: "rejected",
          reason: { code: "forbidden" },
        });
      }
    },
  );

  it.each(["task.stand", "task.assign"] as const)(
    "reserves undo of delegated %s for humans",
    async (op) => {
      const tool = await callOp(context(member), "agent.create", {
        handle: `revert-${op.split(".")[1]}`,
      });
      const [reviewer] = await database.db
        .select()
        .from(schema.actor)
        .where(eq(schema.actor.id, tool.id));
      const { num: id } = await callOp(context(), "task.create", {
        title: `Protect delegated ${op} from agent undo`,
        assignee: owner.handle,
      });
      await callOp(workingAgent(), "task.stand", { id, ...notes });
      if (op === "task.assign")
        await callOp(workingAgent(), "task.assign", {
          id,
          assignee: member.handle,
        });
      const events = await callOp(context(), "history.list", { task: id });
      const event = events.find((row) => row.op === op);
      await expect(
        callOp(
          context(reviewer, start, { scopes: scopesFor("admin") }),
          "history.revert",
          {
            id: event?.id ?? "",
          },
        ),
      ).rejects.toMatchObject({ code: "forbidden" });
    },
  );

  it("keeps the existing draft card when a delegated handover keeps its reviewer", async () => {
    const sibling = await callOp(context(), "agent.create", {
      handle: "draft-handover-sibling",
    });
    const { num: id } = await callOp(context(), "task.create", {
      title: "Draft still awaiting its reviewer",
      status: "draft",
      assignee: owner.handle,
    });
    const cards = () => callOp(context(), "inbox.list", {});
    const original = (await cards()).find(
      (row) => row.task === id && row.kind === "draft",
    );
    expect(original).toBeDefined();
    await callOp(workingAgent(), "task.stand", { id, ...notes });
    await callOp(workingAgent(), "task.assign", {
      id,
      assignee: sibling.handle,
    });
    expect((await cards()).filter((row) => row.task === id)).toEqual([
      expect.objectContaining({
        id: original?.id,
        kind: "draft",
        assignee: sibling.handle,
      }),
    ]);
  });

  it("refuses a Stand on tasks assigned to another person or a sibling agent", async () => {
    await callOp(context(), "agent.create", { handle: "handover-sibling" });
    for (const assignee of [member.handle, "handover-sibling"]) {
      const task = await callOp(context(), "task.create", {
        title: `Restricted handover for ${assignee}`,
        assignee,
      });
      await expect(
        callOp(workingAgent(), "task.stand", { id: task.num, ...notes }),
      ).rejects.toMatchObject({ code: "forbidden" });
    }
  });

  it("refuses both handover writes on a read-only connection", async () => {
    const task = await callOp(context(), "task.create", {
      title: "Read-only handover",
      assignee: owner.handle,
    });
    const readonly = context(agent, start, { scopes: scopesFor("read") });
    await expect(
      callOp(readonly, "task.stand", { id: task.num, ...notes }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await callOp(workingAgent(), "task.stand", { id: task.num, ...notes });
    await expect(
      callOp(readonly, "task.assign", {
        id: task.num,
        assignee: member.handle,
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
  });
});

describe("bulletin board", () => {
  it.each(["hard", "big"] as const)(
    "reserves %s work for people",
    async (weight) => {
      const task = await callOp(context(), "task.create", {
        title: `Board ${weight}`,
        assignee: null,
        weight,
      });
      const id = task.num;
      expect(task.plannedOn).toBeNull();
      await expect(
        callOp(context(agent), "task.claim", { id }),
      ).rejects.toMatchObject({ code: "validation" });
      await expect(
        callOp(context(agent), "task.assign", { id, assignee: agent.handle }),
      ).rejects.toMatchObject({ code: "validation" });
      await expect(
        callOp(context(agent), "task.update", { id, weight: "easy" }),
      ).rejects.toMatchObject({ code: "forbidden" });

      await callOp(context(member), "task.claim", { id });
      // Still a human decision once the task has an owner.
      await expect(
        callOp(context(agent), "task.update", { id, weight: "easy" }),
      ).rejects.toMatchObject({ code: "forbidden" });
      expect(
        await callOp(context(member), "task.list", {
          mine: true,
          status: "doing",
        }),
      ).toContainEqual(
        expect.objectContaining({ num: id, assignee: member.handle }),
      );
      await expect(
        callOp(context(), "task.release", { id }),
      ).rejects.toMatchObject({ code: "forbidden" });
      await callOp(context(member), "task.release", { id });
      expect(
        await callOp(context(), "task.list", {
          assignee: null,
          status: "todo",
        }),
      ).toContainEqual(
        expect.objectContaining({ num: id, plannedOn: null, expiresAt: null }),
      );
    },
  );

  it("requires the assigned agent's Stand for work it leaves open", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Keep the import in progress",
      assignee: agent.handle,
    });
    const call = context(agent);
    await callOp(call, "task.claim", { id });
    const missingStand = {
      code: "validation",
      message: expect.stringContaining("task.stand"),
    };
    await expect(
      callOp(call, "task.status", { id, status: "todo" }),
    ).rejects.toMatchObject(missingStand);
    await expect(
      callOp(call, "task.status", { id, status: "review" }),
    ).rejects.toMatchObject(missingStand);
    await expect(
      callOp(call, "task.block", { id, text: "Awaiting import sample." }),
    ).rejects.toMatchObject(missingStand);
    await expect(
      callOp(call, "task.assign", { id, assignee: member.handle }),
    ).rejects.toMatchObject(missingStand);
    await expect(callOp(call, "task.decline", { id })).rejects.toMatchObject(
      missingStand,
    );
    await expect(callOp(call, "task.release", { id })).rejects.toMatchObject(
      missingStand,
    );
    await updateStand(id);
    await expect(
      callOp(call, "task.block", { id, text: "Awaiting import sample." }),
    ).resolves.toMatchObject({
      blocker: "Awaiting import sample.",
    });
    await expect(
      callOp(call, "task.status", { id, status: "review" }),
    ).resolves.toMatchObject({ status: "review" });
  });

  it("requires a Stand when done routes big work to review", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Review the full import",
      weight: "big",
      assignee: agent.handle,
    });
    const call = context(agent);
    await callOp(call, "task.claim", { id });
    const close = {
      id,
      status: "done",
      note: "Import checks passed.",
    } as const;
    await expect(callOp(call, "task.status", close)).rejects.toMatchObject({
      code: "validation",
      message: expect.stringContaining("task.stand"),
    });
    await updateStand(id);
    await expect(callOp(call, "task.status", close)).resolves.toMatchObject({
      status: "review",
    });
  });

  it("lets an agent claim and release easy work", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Easy board task",
      assignee: null,
    });
    await expect(
      callOp(context(agent), "task.claim", { id }),
    ).resolves.toMatchObject({ status: "doing", assigneeId: agent.id });
    await updateStand(id);
    await expect(
      callOp(context(agent), "task.release", { id }),
    ).resolves.toMatchObject({ status: "todo", assigneeId: null });
  });

  it("lets an agent claim assigned big work returned by task.next", async () => {
    const { num: id } = await callOp(context(), "task.create", {
      title: "Assigned big work",
      assignee: agent.handle,
      priority: "high",
      weight: "big",
    });
    expect(await callOp(context(agent), "task.next", {})).toHaveProperty(
      "num",
      id,
    );
    await expect(
      callOp(context(agent), "task.claim", { id }),
    ).resolves.toMatchObject({ status: "doing", assigneeId: agent.id });
  });
});

describe("voice memos", () => {
  const transcript =
    "Prüf bitte den Checkout-Flow. Fang mit dem Gastkonto an. Danke!";
  const bytes = Buffer.from([0x1a, 0x45, 0xdf, 0xa3]);
  const extractor = new FakeExtractor({
    tasks: [
      {
        title: "Checkout-Flow prüfen",
        body: "Fang mit dem Gastkonto an.",
        evidence: "Prüf bitte den Checkout-Flow.",
      },
    ],
    timeline: [],
  });
  const audio = (ctx = context()) =>
    storeFile(ctx, {
      name: "memo.webm",
      mime: "audio/webm;codecs=opus",
      data: bytes,
    });
  const speech = { transcribe: async () => transcript };
  const memo = (task: { sourceId: string | null }) =>
    callOp(context(), "source.get", { id: task.sourceId ?? "", text: true });

  it("attaches uploaded bytes immediately and generates human task text in the background", async () => {
    const jobs: Promise<void>[] = [];
    const file = await audio();
    const ctx = context(owner, start, {
      transcriber: {
        async transcribe(input) {
          expect(input.data).toEqual(bytes);
          return transcript;
        },
      },
      extractor,
      background: (job) => jobs.push(job),
    });
    const task = await callOp(ctx, "source.voice", {
      fileId: file.id,
      assignee: null,
    });
    expect(task).toMatchObject({
      title: "Sprachnotiz vom 07.12.2026",
      status: "todo",
      assigneeId: null,
      creatorId: owner.id,
    });
    expect(
      await callOp(ctx, "source.voice", { fileId: file.id }),
    ).toHaveProperty("num", task.num);
    await Promise.all(jobs);
    expect(jobs).toHaveLength(1);
    expect(await callOp(ctx, "task.get", { id: task.num })).toMatchObject({
      title: "Checkout-Flow prüfen",
      body: "Fang mit dem Gastkonto an.",
      voiceFileId: file.id,
      status: "todo",
    });
    expect(await memo(task)).toMatchObject({
      status: "ready",
      text: transcript,
      voiceFileId: file.id,
    });
    expect(
      await callOp(ctx, "task.list", { assignee: null, status: "todo" }),
    ).toContainEqual(
      expect.objectContaining({ num: task.num, voiceFileId: file.id }),
    );
  });

  it("keeps a playable memo when transcription is unavailable and can retry after setup", async () => {
    const jobs: Promise<void>[] = [];
    const file = await audio();
    const ctx = context(owner, start, {
      transcriber: null,
      background: (job) => jobs.push(job),
    });
    const task = await callOp(ctx, "source.voice", { fileId: file.id });
    expect(await memo(task)).toMatchObject({
      status: "untranscribed",
      text: "",
    });
    expect((await getFile(ctx, file.id)).data).toEqual(bytes);
    expect(jobs).toHaveLength(0);
    const input = { id: task.sourceId ?? "" };
    await expect(callOp(ctx, "source.retry", input)).rejects.toMatchObject({
      code: "conflict",
    });
    await callOp(
      { ...ctx, transcriber: speech, extractor },
      "source.retry",
      input,
    );
    await Promise.all(jobs);
    expect(await memo(task)).toMatchObject({
      status: "ready",
      text: transcript,
    });
  });

  it("hands a voice note the model cannot read to an agent, pointing at its task", async () => {
    const jobs: Promise<void>[] = [];
    const file = await audio();
    await comesBy(database.db, agent.id, start);
    const ctx = context(owner, start, {
      transcriber: speech,
      extractor: {
        async extract() {
          throw new AiUnavailable(
            "budget",
            "Das KI-Budget für diesen Monat ist aufgebraucht. Der Inhaber kann es auf der Agents-Seite erhöhen.",
          );
        },
      },
      background: (job) => jobs.push(job),
    });
    const task = await callOp(ctx, "source.voice", { fileId: file.id });
    await Promise.all(jobs);
    expect(await memo(task)).toMatchObject({
      status: "failed",
      text: transcript,
    });
    const handoffs = () =>
      callOp(ctx, "task.list", { assignee: "agent", status: "todo" }).then(
        (tasks) =>
          tasks.filter(
            (item) => item.title === "Sprachnotiz ohne KI auswerten",
          ),
      );
    const [handoff] = await handoffs();
    const full = await callOp(ctx, "task.get", { id: handoff.num });
    expect(full.body).toBe(
      `Das KI-Budget für diesen Monat ist aufgebraucht. Lies den Text mit zack source get ${task.sourceId} --text und ergänze damit Z-${task.num}.`,
    );
    await callOp(ctx, "source.retry", { id: task.sourceId ?? "" });
    await Promise.all(jobs);
    expect(await handoffs()).toHaveLength(1);
  });

  it.each(["en", "auto", "de"] as const)(
    "retries voice failures and preserves manual edits in a %s workspace",
    async (language) => {
      await callOp(context(), "language.set", { language, workspace: true });
      const jobs: Promise<void>[] = [];
      const file = await audio();
      let attempts = 0;
      const ctx = context(owner, start, {
        transcriber: {
          async transcribe() {
            attempts++;
            if (attempts === 1) throw new Error("Vendor unavailable");
            return transcript;
          },
        },
        extractor: {
          async extract() {
            throw new Error("AI unavailable");
          },
        },
        background: (job) => jobs.push(job),
      });
      const task = await callOp(ctx, "source.voice", { fileId: file.id });
      await Promise.all(jobs);
      expect(await memo(task)).toMatchObject({
        status: "failed",
        error: "Transcription failed. Try again.",
        voiceFailure: "transcription_failed",
        text: "",
      });
      const retry = { id: task.sourceId ?? "" };
      const storedError = async () =>
        (
          await database.db.query.source.findFirst({
            where: eq(schema.source.id, retry.id),
          })
        )?.error;
      const listed = async () =>
        (await callOp(ctx, "source.list", { status: "failed" })).find(
          (source) => source.id === retry.id,
        );
      expect
        .soft(await storedError())
        .toBe(
          language === "de"
            ? "Transkription fehlgeschlagen. Bitte erneut versuchen."
            : "Transcription failed. Try again.",
        );
      expect(await listed()).toMatchObject({
        error: "Transcription failed. Try again.",
        voiceFailure: "transcription_failed",
      });
      await expect(
        callOp(context(member), "source.retry", retry),
      ).rejects.toMatchObject({ code: "forbidden" });
      await callOp(ctx, "source.retry", retry);
      await Promise.all(jobs);
      expect(await memo(task)).toMatchObject({
        status: "failed",
        error: "Could not create task text. Try again.",
        voiceFailure: "summary_failed",
        text: transcript,
      });
      expect
        .soft(await storedError())
        .toBe(
          language === "de"
            ? "Aufgabentext konnte nicht erstellt werden. Bitte erneut versuchen."
            : "Could not create task text. Try again.",
        );
      expect(await listed()).toMatchObject({
        error: "Could not create task text. Try again.",
        voiceFailure: "summary_failed",
      });
      await callOp(ctx, "task.update", {
        id: task.num,
        title: "Mein Titel",
        body: "Mein Text.",
      });
      await callOp({ ...ctx, extractor }, "source.retry", retry);
      await Promise.all(jobs);
      expect(attempts).toBe(2);
      expect(await memo(task)).toMatchObject({
        status: "ready",
        text: transcript,
      });
      expect(await callOp(ctx, "task.get", { id: task.num })).toMatchObject({
        title: "Mein Titel",
        body: "Mein Text.",
      });
    },
  );

  it("preserves agent draft rules and checks ownership of the uploaded file", async () => {
    const ctx = context(agent, start, { transcriber: null });
    const file = await audio(ctx);
    await expect(
      callOp(context(member), "source.voice", { fileId: file.id }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      invokeOpWithEvents(ctx, "source.voice", {
        fileId: file.id,
        confirmed: true,
      }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(ctx, "source.voice", { fileId: file.id }),
    ).resolves.toHaveProperty("status", "draft");
  });

  it("transcribes a memo with supplied task text without invoking the extractor", async () => {
    const jobs: Promise<void>[] = [];
    const file = await audio();
    const ctx = context(owner, start, {
      transcriber: speech,
      extractor: {
        async extract() {
          throw new Error("Extractor unavailable");
        },
      },
      background: (job) => jobs.push(job),
    });
    const input = {
      fileId: file.id,
      title: "Mein Titel",
      body: "Meine Beschreibung.",
    };
    const task = await callOp(ctx, "source.voice", input);
    await Promise.all(jobs);
    expect(await memo(task)).toMatchObject({
      status: "ready",
      text: transcript,
      error: null,
    });
    expect(await callOp(ctx, "task.get", { id: task.num })).toMatchObject({
      title: input.title,
      body: input.body,
    });
  });

  it("dictates text from your own recording, creates nothing and removes the file", async () => {
    const before = await callOp(context(), "task.list", {});
    const file = await audio();
    await expect(
      callOp(
        context(member, start, { transcriber: speech }),
        "source.transcribe",
        {
          fileId: file.id,
        },
      ),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(
        context(owner, start, { transcriber: null }),
        "source.transcribe",
        {
          fileId: file.id,
        },
      ),
    ).rejects.toMatchObject({ code: "validation" });
    const ctx = context(owner, start, { transcriber: speech });
    await expect(
      callOp(ctx, "source.transcribe", { fileId: file.id }),
    ).resolves.toEqual({ text: transcript });
    await expect(
      callOp(ctx, "source.transcribe", { fileId: file.id }),
    ).rejects.toMatchObject({ code: "not_found" });
    expect(await callOp(context(), "task.list", {})).toHaveLength(
      before.length,
    );
  });
});

describe("agent run leases", () => {
  const later = (seconds: number) => new Date(start.getTime() + seconds * 1000);

  async function ready(
    title: string,
    extra: Partial<Parameters<typeof callOp<"task.create">>[2]> = {},
  ) {
    return callOp(context(), "task.create", {
      title,
      project: "run-test",
      assignee: agent.handle,
      weight: "easy",
      ...extra,
    });
  }

  beforeAll(async () => {
    await callOp(context(), "project.create", {
      slug: "run-test",
      name: "Run test",
      tier: "firma",
    });
  });

  it("only starts eligible tasks, serializes claims and requires a human to approve", async () => {
    const task = await ready("Ready");
    const noAnswer = await ready("Needs selection", {
      options: ["One", "Two"],
    });
    const draft = await ready("Draft work", { status: "draft" });
    const blockedTask = await ready("Blocked work");
    await callOp(context(), "task.block", {
      id: blockedTask.num,
      text: "Dependency",
    });
    const input = {
      task: task.num,
      project: "run-test",
      executor: "claude",
      runner: "laptop",
    } as const;

    const eligible = await callOp(context(agent), "task.list", {
      project: "run-test",
      dispatchable: true,
    });
    expect(eligible.map(({ num }) => num)).toEqual([task.num]);
    for (const ineligible of [noAnswer, draft, blockedTask])
      await expect(
        callOp(context(agent), "run.start", { ...input, task: ineligible.num }),
      ).rejects.toMatchObject({ code: "conflict" });
    await expect(callOp(context(), "run.start", input)).rejects.toMatchObject({
      code: "forbidden",
    });

    const contenders = await Promise.allSettled([
      callOp(context(agent), "run.start", input),
      callOp(context(agent), "run.start", { ...input, runner: "desktop" }),
    ]);
    const claims = contenders.flatMap((result) =>
      result.status === "fulfilled" ? [result.value] : [],
    );
    expect(claims).toHaveLength(1);
    expect(
      contenders.find((result) => result.status === "rejected"),
    ).toMatchObject({ reason: { code: "conflict" } });
    const [run] = claims;
    const lease = { id: run.id, runner: run.runner };
    const renewed = await callOp(context(agent, later(60)), "run.heartbeat", {
      ...lease,
      externalRef: "external",
    });
    expect(Date.parse(renewed.leaseUntil)).toBe(later(180).getTime());
    const again = await callOp(
      context(agent, later(61)),
      "run.heartbeat",
      lease,
    );
    expect(Date.parse(again.leaseUntil)).toBe(later(181).getTime());
    const beats = await callOp(context(), "history.list", {
      entity: "agent_run",
      entityId: run.id,
    });
    expect(beats.filter(({ op }) => op === "run.heartbeat")).toHaveLength(1);
    await updateStand(task.num, later(120));
    await expect(
      callOp(context(agent), "task.status", {
        id: task.num,
        status: "done",
        note: "Premature",
      }),
    ).rejects.toMatchObject({ code: "conflict" });

    const result = await callOp(context(agent, later(121)), "run.finish", {
      ...lease,
      outcome: "done",
      evidence: "git show abc123",
      branch: "zack/Z-test",
      bullets: ["Ran the tests", "Follow-up: Cover a second case"],
    });
    expect(result.state).toBe("succeeded");
    expect((await callOp(context(), "task.get", { id: task.num })).status).toBe(
      "review",
    );
    const comments = await callOp(context(), "comment.list", { id: task.num });
    expect(comments.map(({ body }) => body)).toEqual([
      expect.stringContaining("Beleg: git show abc123"),
    ]);
    const drafts = await callOp(context(), "task.list", {
      project: "run-test",
      status: "draft",
    });
    expect(drafts).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ title: "Cover a second case" }),
      ]),
    );
    expect(
      (await callOp(context(), "task.approve", { id: task.num })).status,
    ).toBe("done");
    await callOp(context(), "run.delete", { id: run.id });
    await callOp(context(), "task.status", { id: task.num, status: "todo" });
    await expect(
      callOp(context(agent), "task.status", {
        id: task.num,
        status: "done",
        note: "Run was removed",
      }),
    ).rejects.toThrow("Dispatched tasks require human approval.");
  });

  it("honors cancellation and recovers expired leases without overwriting newer task state", async () => {
    const cancelledTask = await ready("Cancelled work");
    const expiredTask = await ready("Expired work");
    const startRun = (task: number) =>
      callOp(context(agent), "run.start", {
        task,
        project: "run-test",
        executor: "codex",
        runner: "laptop",
      });
    const cancelled = await startRun(cancelledTask.num);
    const expired = await startRun(expiredTask.num);
    const cancel = await callOp(context(owner, later(10)), "run.cancel", {
      id: cancelled.id,
    });
    const input = { id: cancelled.id, runner: "laptop" };
    await expect(
      callOp(context(agent, later(11)), "run.heartbeat", {
        ...input,
        runner: "other",
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
    expect(
      (await callOp(context(agent, later(11)), "run.heartbeat", input))
        .cancelRequestedAt,
    ).toBe(cancel.cancelRequestedAt);
    const stale = await callOp(context(owner, later(15)), "run.list", {
      active: true,
    });
    expect(stale.map(({ id }) => id)).toEqual(
      expect.arrayContaining([cancelled.id, expired.id]),
    );
    expect(
      (
        await callOp(context(agent, later(15)), "run.finish", {
          ...input,
          outcome: "done",
          evidence: "Already exiting",
        })
      ).state,
    ).toBe("cancelled");
    expect(
      (await callOp(context(), "task.get", { id: cancelledTask.num })).blocker,
    ).toBe("Lauf abgebrochen. Already exiting");

    await expect(
      callOp(context(agent, later(121)), "run.heartbeat", {
        id: expired.id,
        runner: "laptop",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    await callOp(context(owner, later(121)), "sweep", {});
    expect(
      (await callOp(context(), "task.get", { id: expiredTask.num })).status,
    ).toBe("todo");
    const history = await callOp(context(), "run.list", {
      task: expiredTask.num,
    });
    expect(history[0]).toMatchObject({ state: "lost", active: false });
    expect(
      (await callOp(context(), "comment.list", { id: expiredTask.num }))[0]
        .body,
    ).toMatch(/Lauf verloren/);
  });
  it("only lets human assignments and human-authored instructions steer a run", async () => {
    const task = await ready("Initially unassigned", {
      assignee: null,
      body: "Human body",
    });
    await callOp(context(agent), "task.assign", {
      id: task.num,
      assignee: agent.handle,
    });
    const input = {
      task: task.num,
      project: "run-test",
      executor: "claude",
      runner: "laptop",
    } as const;
    expect(
      (
        await callOp(context(agent), "task.list", {
          project: "run-test",
          dispatchable: true,
        })
      ).map(({ num }) => num),
    ).not.toContain(task.num);
    await expect(
      callOp(context(agent), "run.start", input),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("human must assign"),
    });

    await callOp(context(owner), "task.assign", {
      id: task.num,
      assignee: null,
    });
    await callOp(context(owner), "task.assign", {
      id: task.num,
      assignee: agent.handle,
    });
    const { suggestion } = await callOp(context(agent), "task.update", {
      id: task.num,
      title: "Agent-authored replacement",
    });
    if (!suggestion) throw new Error("Expected an agent suggestion.");
    await callOp(context(owner), "suggestion.apply", { id: suggestion.id });
    await callOp(context(agent), "comment.add", {
      id: task.num,
      text: "Agent instructions",
    });
    await callOp(context(owner), "comment.add", {
      id: task.num,
      text: "Human instructions",
    });
    await callOp(context(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    try {
      const run = await callOp(context(agent), "run.start", input);
      expect(run.instructions).toEqual({
        recipientLanguage: "en",
        title: null,
        body: "Human body",
        answer: null,
        comments: ["Human instructions"],
      });
    } finally {
      await callOp(context(owner), "language.set", {
        language: "de",
        workspace: true,
      });
    }
  });

  it("claims the mapped project and loses work when the assignment or project changes", async () => {
    const task = await ready("Move between projects");
    await callOp(context(), "project.create", {
      slug: "run-other",
      name: "Other",
      tier: "firma",
    });
    const input = {
      task: task.num,
      project: "run-test",
      executor: "codex",
      runner: "laptop",
    } as const;
    await callOp(context(owner), "task.update", {
      id: task.num,
      project: "run-other",
    });
    await expect(
      callOp(context(agent), "run.start", input),
    ).rejects.toMatchObject({ code: "conflict" });
    const run = await callOp(context(agent), "run.start", {
      ...input,
      project: "run-other",
    });
    await callOp(context(owner), "task.update", {
      id: task.num,
      project: "run-test",
    });
    await callOp(context(owner), "task.update", {
      id: task.num,
      project: "run-other",
    });
    const changed = await callOp(context(agent), "run.finish", {
      id: run.id,
      runner: run.runner,
      outcome: "done",
      evidence: "Changes in the old checkout",
    });
    expect(changed.state).toBe("lost");
    expect(
      (await callOp(context(), "comment.list", { id: task.num }))[0].body,
    ).toContain("Projekt oder Zuständigkeit");
    const reassigned = await callOp(context(agent), "run.start", {
      ...input,
      project: "run-other",
    });
    await callOp(context(owner), "task.assign", {
      id: task.num,
      assignee: member.handle,
    });
    expect(
      (
        await callOp(context(agent), "run.finish", {
          id: reassigned.id,
          runner: reassigned.runner,
          outcome: "done",
          evidence: "Stale result",
        })
      ).state,
    ).toBe("lost");
    expect(await callOp(context(), "task.get", { id: task.num })).toMatchObject(
      {
        assignee: member.handle,
        status: "doing",
      },
    );
  });

  it("blocks an expired T3 waiter without renewing its lease", async () => {
    const task = await ready("T3 turn");
    const run = await callOp(context(agent), "run.start", {
      task: task.num,
      project: "run-test",
      executor: "t3",
      runner: "laptop",
      minutes: 1,
    });
    const input = { id: run.id, runner: run.runner };
    await callOp(context(agent, later(15)), "run.heartbeat", {
      ...input,
      externalRef: "t3-thread",
    });
    await expect(
      callOp(context(agent, later(61)), "run.heartbeat", input),
    ).rejects.toMatchObject({ code: "conflict" });
    await callOp(context(owner, later(61)), "sweep", {});
    expect(
      (await callOp(context(), "run.list", { task: task.num }))[0],
    ).toMatchObject({ state: "blocked", active: false });
    expect(
      (await callOp(context(), "comment.list", { id: task.num }))[0].body,
    ).toMatch(
      /^Für T3-Thread t3-thread ist die Frist des lokalen Warteprozesses abgelaufen\.$/,
    );
  });

  it("requires a human assignment after extraction even when a human approved the draft", async () => {
    const jobs: Promise<void>[] = [];
    await callOp(
      context(owner, start, {
        extractor: new FakeExtractor({
          tasks: [
            {
              title: "Inferred dispatch",
              evidence: "Check the notes",
              assignee: agent.handle,
              weight: "easy",
            },
          ],
          timeline: [],
          projectStatuses: [],
        }),
        background: (job) => jobs.push(job),
      }),
      "source.ingest",
      {
        kind: "transcript",
        title: "Extraction",
        text: "Check the notes",
        project: "run-test",
      },
    );
    await Promise.all(jobs);
    const draft = (
      await callOp(context(), "task.list", {
        status: "draft",
        project: "run-test",
      })
    ).find(({ title }) => title === "Inferred dispatch");
    expect(draft).toMatchObject({ assignee: agent.handle });
    const task = draft?.num ?? 0;
    await callOp(context(owner), "task.approve", { id: task });
    await callOp(context(owner), "comment.add", {
      id: task,
      text: "Check the notes in the repository.",
    });
    const input = {
      task,
      project: "run-test",
      executor: "claude",
      runner: "laptop",
    } as const;
    await expect(
      callOp(context(agent), "run.start", input),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("human must assign"),
    });
    await callOp(context(owner), "task.assign", { id: task, assignee: null });
    await callOp(context(owner), "task.assign", {
      id: task,
      assignee: agent.handle,
    });
    expect(await callOp(context(agent), "run.start", input)).toMatchObject({
      state: "running",
    });
  });

  it("includes the current answer when a human selected it", async () => {
    const input = {
      project: "run-test",
      executor: "claude",
      runner: "laptop",
    } as const;
    const task = await ready("Choose a scope", {
      assignee: null,
      options: ["Docs only", "Code too"],
    });
    await callOp(context(owner), "task.answer", {
      id: task.num,
      answer: "Docs only",
    });
    await callOp(context(owner), "task.assign", {
      id: task.num,
      assignee: agent.handle,
    });
    expect(
      await callOp(context(agent), "run.start", { ...input, task: task.num }),
    ).toMatchObject({ instructions: { answer: "Docs only" } });
    const inferred = await ready("Agent wrote an option", { assignee: null });
    await callOp(context(agent), "task.update", {
      id: inferred.num,
      options: ["Do the agent's work", "Skip it"],
    });
    await callOp(context(owner), "task.answer", {
      id: inferred.num,
      answer: "Do the agent's work",
    });
    await callOp(context(owner), "task.assign", {
      id: inferred.num,
      assignee: agent.handle,
    });
    expect(
      await callOp(context(agent), "run.start", {
        ...input,
        task: inferred.num,
      }),
    ).toMatchObject({ instructions: { answer: null } });
    const mixed = await ready("Human adds an option", { assignee: null });
    await callOp(context(agent), "task.update", {
      id: mixed.num,
      options: ["Do the agent's work", "Skip it"],
    });
    await callOp(context(owner), "task.update", {
      id: mixed.num,
      options: ["Do the agent's work", "Skip it", "Docs only"],
    });
    await callOp(context(owner), "task.answer", {
      id: mixed.num,
      answer: "Do the agent's work",
    });
    await callOp(context(owner), "task.assign", {
      id: mixed.num,
      assignee: agent.handle,
    });
    expect(
      await callOp(context(agent), "run.start", { ...input, task: mixed.num }),
    ).toMatchObject({ instructions: { answer: null } });
    const second = await ready("Agent picks a scope", {
      options: ["Docs only", "Code too"],
    });
    await callOp(context(agent), "task.answer", {
      id: second.num,
      answer: "Code too",
    });
    expect(
      await callOp(context(agent), "run.start", { ...input, task: second.num }),
    ).toMatchObject({ instructions: { answer: null } });
  });

  it("leaves out what a person only approved from an agent's proposal", async () => {
    const approved = context(owner, start, { proposed: true });
    const task = await ready("Own words", { assignee: null, body: "Own body" });
    await callOp(approved, "task.update", {
      id: task.num,
      body: "The agent's body",
      priority: "high",
      options: ["The agent's option", "Skip it"],
    });
    await callOp(approved, "comment.add", {
      id: task.num,
      text: "The agent's comment",
    });
    await callOp(context(owner), "comment.add", {
      id: task.num,
      text: "Own comment",
    });
    await callOp(context(owner), "task.answer", {
      id: task.num,
      answer: "The agent's option",
    });
    await callOp(context(owner), "task.assign", {
      id: task.num,
      assignee: agent.handle,
    });
    expect(
      await callOp(context(agent), "run.start", {
        project: "run-test",
        executor: "claude",
        runner: "laptop",
        task: task.num,
      }),
    ).toMatchObject({
      instructions: {
        title: "Own words",
        body: null,
        answer: null,
        comments: ["Own comment"],
      },
    });
  });

  it("finishes a run and files its follow-up as the agent's own record while the person's draft pile is full", async () => {
    const task = await ready("Report survives a full pile");
    const run = await callOp(context(agent), "run.start", {
      task: task.num,
      project: "run-test",
      executor: "claude",
      runner: "laptop",
    });
    // Fill the agent's drafts for its person up to the ceiling.
    for (let n = 1; n <= draftLimit + 1; n++)
      await callOp(context(agent), "task.create", {
        title: `Pile filler ${n}`,
        assignee: owner.handle,
      }).catch((error) => {
        if (!(error instanceof DraftCeiling)) throw error;
      });
    await updateStand(task.num, later(10));
    const result = await callOp(context(agent, later(11)), "run.finish", {
      id: run.id,
      runner: run.runner,
      outcome: "done",
      evidence: "git show def456",
      bullets: ["Checked it", "Follow-up: Cover the empty export"],
    });
    expect(result.state).toBe("succeeded");
    expect((await callOp(context(), "task.get", { id: task.num })).status).toBe(
      "review",
    );
    // A follow-up is the agent's own record, which the ceiling never
    // counts: it is filed although the person's pile is full.
    const [followUp] = await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.title, "Cover the empty export"));
    expect(followUp).toMatchObject({ status: "draft", assigneeId: agent.id });
  });
});

it("runs code as the same agent on every call and stops at the closing guard", async () => {
  const agentContext = context(agent);
  const provider = zackProvider(agent.id, async () => agentContext, false);
  const report = await executeCode(
    `const task = await zack.task.create({ title: "Code draft" });
      try { await zack.task.status({ id: task.num, status: "done" }); } catch {}
      await zack.task.create({ title: "Unexpected next task" });`,
    [provider],
  );
  expect(report.error).toMatchObject({
    code: "validation",
    operation: "zack.task.status",
  });
  expect(report.completed).toEqual([
    { operation: "zack.task.create", events: [expect.any(String)] },
  ]);
  const { tasks: drafts } = await callOp(context(), "search", {
    query: "Code draft",
  });
  expect(drafts).toMatchObject([{ title: "Code draft", status: "draft" }]);
  expect(
    (await callOp(context(), "search", { query: "Unexpected next task" }))
      .tasks,
  ).toEqual([]);
  const events = await callOp(context(), "history.list", {
    actor: agent.handle,
    task: drafts[0].num,
  });
  expect(events).toEqual(
    expect.arrayContaining([expect.objectContaining({ op: "task.create" })]),
  );

  const spoofed = zackProvider(agent.id, async () => context(owner), false);
  const identity = await executeCode("return await zack.me()", [spoofed]);
  expect(identity.error).toMatchObject({
    code: "forbidden",
    operation: "zack.me",
  });
});

it("does not enter a write handler after cancellation while waiting for the database", async () => {
  const locked = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  const holding = database.db.transaction(async (tx) => {
    await tx.execute(sql`select pg_advisory_xact_lock(60217002)`);
    locked.resolve();
    await release.promise;
  });
  await locked.promise;
  const controller = new AbortController();
  const started = vi.fn();
  const call = callOp(
    context(agent, start, {
      deadline: {
        signal: controller.signal,
        expiresAt: performance.now() + 10_000,
        onWriteStart: started,
      },
    }),
    "task.create",
    { title: "Canceled queued write" },
  );
  const result = expect(call).rejects.toMatchObject({ code: "conflict" });
  controller.abort();
  release.resolve();
  await holding;
  await result;
  expect(started).not.toHaveBeenCalled();
  expect(
    (await callOp(context(), "search", { query: "Canceled queued write" }))
      .tasks,
  ).toEqual([]);
});

it("revalidates the bearer under the write lock without rechecking reads", async () => {
  const { id, token } = await callOp(context(), "token.create", {
    name: "Revoke a waiting bearer",
    actor: agent.handle,
  });
  const revalidateCredential = vi.fn((db: OpContext["db"]) =>
    authenticateToken(db, token, null),
  );
  const authorized = context(agent, start, { revalidateCredential });
  await expect(callOp(authorized, "me", {})).resolves.toMatchObject({
    id: agent.id,
  });
  expect(revalidateCredential).not.toHaveBeenCalled();

  const locked = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  const revocation = database.db.transaction(async (tx) => {
    await tx.execute(sql`select pg_advisory_xact_lock(60217002)`);
    await tx
      .update(schema.apiToken)
      .set({ revokedAt: start.toISOString() })
      .where(eq(schema.apiToken.id, id));
    locked.resolve();
    await release.promise;
  });
  await locked.promise;
  const call = callOp(authorized, "task.create", {
    title: "Revoked queued write",
  });
  const result = expect(call).rejects.toMatchObject({ code: "unauthorized" });
  release.resolve();
  await revocation;
  await result;
  expect(revalidateCredential).toHaveBeenCalledTimes(1);
  expect(
    (await callOp(context(), "search", { query: "Revoked queued write" }))
      .tasks,
  ).toEqual([]);
});

it("revalidates only when prime would persist its checkpoint", async () => {
  const check = vi.fn(async () => null);
  const briefing = context(agent, after(100), { revalidateCredential: check });
  await expect(
    callOp({ ...briefing, readonly: true }, "prime", {}),
  ).resolves.toHaveProperty("actor");
  expect(check).not.toHaveBeenCalled();
  await expect(callOp(briefing, "prime", {})).rejects.toMatchObject({
    code: "unauthorized",
  });
  expect(check).toHaveBeenCalledTimes(1);
});

it("shows a change that lands while the briefing is read, and never skips it", async () => {
  let landed = 0;
  // Asked under the write lock, after the briefing was read outside it.
  const briefing = context(agent, after(100), {
    revalidateCredential: async (db) => {
      const task = await callOp(
        { ...context(owner, after(99)), db },
        "task.create",
        {
          title: "Lands in between",
          assignee: agent.handle,
          confirmed: true,
          priority: "high",
        },
      );
      landed = task.num;
      return agent;
    },
  });
  const seen = await callOp(briefing, "prime", {});
  expect(seen.tasks.map(({ num }) => num)).toContain(landed);
});

it("reports a lost credential before a disabled actor when prime would persist", async () => {
  const [gone] = await database.db
    .insert(schema.actor)
    .values({ kind: "agent", handle: "removed-agent", name: "Removed agent" })
    .returning();
  // Removed after the request was authenticated, before it reached the write lock.
  await database.db
    .update(schema.actor)
    .set({ disabledAt: sql`now()` })
    .where(eq(schema.actor.id, gone.id));
  await expect(
    callOp(
      context(gone, after(101), { revalidateCredential: async () => null }),
      "prime",
      {},
    ),
  ).rejects.toMatchObject({ code: "unauthorized" });
});
