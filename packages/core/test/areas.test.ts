import { eq, inArray } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { createAction, decideAction } from "../src/agent/session.ts";
import { defaultAreas } from "../src/areas.ts";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  areaIds,
  callOp,
  EventBus,
  invokeOp,
  invokeOpWithEvents,
  manifest,
  namespaceArea,
  type OpContext,
  provisionActor,
  readAreas,
  schema,
  sendWorkNotices,
  visibleManifest,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
const ctx = (actor = owner): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now: new Date("2026-12-08T12:00Z"),
});
beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Owner", email: "owner@example.test" },
      { id: "member", name: "Member", email: "member@example.test" },
    ])
    .returning();
  expect(await readAreas(database.db)).toEqual(
    Object.fromEntries(
      areaIds.map((id) => [
        id,
        !["privat", "meetings", "hub", "profile", "keys"].includes(id),
      ]),
    ),
  );
  vi.stubEnv("ZACK_DEFAULT_AREAS", "time, wiki, unrecognized");
  try {
    owner = await provisionActor(database.db, first);
  } finally {
    vi.unstubAllEnvs();
  }
  member = await provisionActor(database.db, second);
}, 30_000);
afterAll(async () => database?.close());

it("classifies every namespace", () => {
  expect(manifest.filter(({ name }) => !namespaceArea(name))).toEqual([]);
});

it("starts with Wiki and agent execution unless the host supplies a default", () => {
  expect(defaultAreas(undefined)).toEqual(["wiki", "runner"]);
  expect(defaultAreas("")).toEqual([]);
  expect(defaultAreas("time, ideas")).toEqual(["time", "ideas"]);
});

it("applies creation defaults once and keeps the core available", async () => {
  const areas = await readAreas(database.db);
  expect(areaIds.filter((area) => areas[area])).toEqual(["time", "wiki"]);
  expect(visibleManifest(manifest, areas).map(({ name }) => name)).toContain(
    "task.create",
  );
  expect(
    visibleManifest(manifest, areas).map(({ name }) => name),
  ).not.toContain("idea.create");
  await expect(
    callOp(ctx(), "task.create", { title: "Core task" }),
  ).resolves.toMatchObject({ title: "Core task" });
});

it("blocks area reads and writes, preserves data, and restricts switching and undo to owners", async () => {
  const project = await callOp(ctx(), "project.create", {
    name: "Test Project",
    tier: "firma",
  });
  const doc = await callOp(ctx(), "doc.create", {
    slug: "notes",
    title: "Workspace notes",
    bodyMd: "## Notes",
  });
  const task = await callOp(ctx(), "task.create", {
    title: "Track me",
    project: project.slug,
  });
  await callOp(ctx(), "time.add", {
    task: task.num,
    date: "2026-12-07",
    duration: 30,
    description: "Test work",
  });
  const disabled = { code: "area_disabled" };
  const bus = new EventBus();
  const listener = vi.fn();
  bus.subscribe(listener);
  await expect(
    callOp(ctx(member), "area.set", { area: "wiki", enabled: false }),
  ).rejects.toMatchObject({ code: "forbidden" });
  const wiki = await invokeOpWithEvents({ ...ctx(), bus }, "area.set", {
    area: "wiki",
    enabled: false,
  });
  await expect(
    callOp(ctx(), "doc.get", { slug: "notes" }),
  ).rejects.toMatchObject(disabled);
  await expect(
    callOp(ctx(), "doc.update", { slug: "notes", title: "Changed" }),
  ).rejects.toMatchObject(disabled);
  await expect(
    callOp(ctx(), "docs.get", { name: "skill/wiki" }),
  ).rejects.toMatchObject(disabled);
  const codeGuide = (
    await callOp(ctx(), "docs.get", { name: "skill/code-mode" })
  ).markdown;
  expect(codeGuide).not.toMatch(/zack\.doc\.(get|update)/);
  expect(codeGuide).toContain("zack.task.update");
  const baseGuide = (await callOp(ctx(), "docs.get", { name: "skill" }))
    .markdown;
  expect(baseGuide).toContain("## Stop rules");
  expect(baseGuide).not.toContain("references/wiki.md");
  expect(await callOp(ctx(), "docs.list", {})).not.toContainEqual(
    expect.objectContaining({ name: "skills/zack-idea" }),
  );
  await expect(
    callOp(ctx(), "docs.get", { name: "skills/zack-idea" }),
  ).rejects.toMatchObject(disabled);
  const search = await callOp(ctx(), "search", { query: "Workspace notes" });
  expect(search.docs).toEqual([]);
  expect(listener).toHaveBeenCalledWith(
    expect.objectContaining({ entity: "workspace_area" }),
  );
  const time = await invokeOpWithEvents(ctx(), "area.set", {
    area: "time",
    enabled: false,
  });
  expect(await callOp(ctx(), "task.get", { id: task.num })).toMatchObject({
    trackedSeconds: 0,
  });
  expect(
    (await callOp(ctx(), "docs.get", { name: "operations" })).markdown,
  ).not.toContain("## time.add");
  expect(
    await database.db.query.doc.findFirst({ where: eq(schema.doc.id, doc.id) }),
  ).toMatchObject({ bodyMd: "## Notes" });
  const wikiEvent = wiki.events?.[0];
  const timeEvent = time.events?.[0];
  if (!wikiEvent || !timeEvent) throw new Error("Missing area audit event");
  await expect(
    callOp(ctx(member), "history.revert", { id: wikiEvent }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(ctx(), "history.revert", { id: wikiEvent });
  await callOp(ctx(), "history.revert", { id: timeEvent });
  expect(await callOp(ctx(), "doc.get", { slug: "notes" })).toMatchObject({
    bodyMd: "## Notes",
  });
  expect(await callOp(ctx(), "task.get", { id: task.num })).toMatchObject({
    trackedSeconds: 1800,
  });
});

it("keeps running timers visible on a switch and on history undo", async () => {
  await callOp(ctx(), "area.set", { area: "time", enabled: false });
  const enable = await invokeOpWithEvents(ctx(), "area.set", {
    area: "time",
    enabled: true,
  });
  const event = enable.events?.[0];
  if (!event) throw new Error("Missing area event");
  const project = await callOp(ctx(), "project.create", {
    name: "Timer project",
    tier: "firma",
  });
  await callOp(ctx(), "time.start", {
    project: project.slug,
    description: "Test timer",
  });
  const blocked = {
    code: "conflict",
    message: expect.stringContaining(`@${owner.handle}`),
  };
  try {
    await expect(
      callOp(ctx(), "area.set", { area: "time", enabled: false }),
    ).rejects.toMatchObject(blocked);
    await expect(
      callOp(ctx(), "history.revert", { id: event }),
    ).rejects.toMatchObject(blocked);
  } finally {
    await callOp(
      { ...ctx(), now: new Date(+ctx().now + 60_000) },
      "time.stop",
      {},
    );
  }
  await callOp(ctx(), "history.revert", { id: event });
  expect((await readAreas(database.db)).time).toBe(false);
  await callOp(ctx(), "area.set", { area: "time", enabled: true });
});

it("keeps Slack approvals pending while their operation is unavailable", async () => {
  await callOp(ctx(), "area.set", { area: "slack", enabled: true });
  const action = await createAction(database.db, {
    kind: "propose",
    actorId: owner.id,
    op: "idea.create",
    input: { title: "Pending idea" },
    label: "Create idea",
  });
  try {
    expect(
      await decideAction({ db: database.db }, action.id, owner, false, "slack"),
    ).toMatchObject({ status: "forbidden" });
    expect(
      await decideAction({ db: database.db }, action.id, owner, true, "slack"),
    ).toMatchObject({
      status: "forbidden",
      message: expect.stringContaining(
        "Ideen ist in diesem Workspace ausgeschaltet",
      ),
    });
    expect(
      await database.db.query.agentAction.findFirst({
        where: eq(schema.agentAction.id, action.id),
      }),
    ).toMatchObject({ status: "pending", decidedAt: null });
    await callOp(ctx(), "area.set", { area: "ideas", enabled: true });
    expect(
      await decideAction({ db: database.db }, action.id, owner, true, "slack"),
    ).toMatchObject({ status: "done" });
  } finally {
    await callOp(ctx(), "area.set", { area: "slack", enabled: false });
    await callOp(ctx(), "area.set", { area: "ideas", enabled: false });
  }
});

it("hides idea nodes from Asse and preserves hidden assignments during member removal", async () => {
  await callOp(ctx(), "area.set", { area: "asse", enabled: true });
  await callOp(ctx(), "area.set", { area: "ideas", enabled: true });
  const project = await callOp(ctx(), "project.create", {
    name: "Portfolio project",
    tier: "firma",
  });
  const idea = await callOp(ctx(), "idea.create", {
    title: "Hidden idea",
    owner: member.handle,
  });
  const link = {
    from: `project:${project.slug}`,
    to: `idea:${idea.id}`,
    label: "Connected",
  };
  await callOp(ctx(), "link.add", link);
  await callOp(ctx(), "area.set", { area: "ideas", enabled: false });
  const map = await callOp(ctx(), "asset.map", {});
  expect(map.nodes.some(({ id }) => id === link.to)).toBe(false);
  expect(map.edges.some(({ to }) => to === link.to)).toBe(false);
  await expect(
    callOp(ctx(), "link.add", { ...link, label: "New" }),
  ).rejects.toMatchObject({ code: "area_disabled" });
  await callOp(ctx(), "area.set", { area: "asse", enabled: false });
  const routine = await callOp(ctx(), "routine.create", {
    title: "Core routine",
    project: project.slug,
    assignee: member.handle,
    time: "09:00",
    weekdays: [1],
  });
  await callOp(ctx(), "person.remove", {
    handle: member.handle,
    assignee: owner.handle,
  });
  expect(
    await database.db.query.actor.findFirst({
      where: eq(schema.actor.id, member.id),
    }),
  ).toMatchObject({ removedAt: expect.any(String) });
  expect(
    await database.db.query.idea.findFirst({
      where: eq(schema.idea.id, idea.id),
    }),
  ).toMatchObject({ ownerId: member.id });
  expect(
    await database.db.query.routine.findFirst({
      where: eq(schema.routine.id, routine.id),
    }),
  ).toMatchObject({ assigneeId: owner.id });
});

it("keeps time reports available without exposing runs", async () => {
  const report = {
    from: "2026-12-07",
    to: "2026-12-08",
    groupBy: "day",
  } as const;
  await expect(callOp(ctx(), "time.report", report)).resolves.toHaveProperty(
    "totals",
  );
  await expect(
    callOp(ctx(), "time.report", { ...report, includeAgentRuns: true }),
  ).rejects.toMatchObject({ code: "area_disabled" });
});

it("keeps requests, handoffs and their capabilities in core when runner tools are disabled", async () => {
  const entries = visibleManifest(manifest, await readAreas(database.db)).map(
    ({ name }) => name,
  );
  expect(entries).toEqual(
    expect.arrayContaining(["request.ask", "request.answer", "request.wait"]),
  );
  expect(entries).toEqual(
    expect.arrayContaining([
      "request.handoff",
      "request.claim",
      "request.deliver",
      "request.decide",
      "request.stop",
      "agent.profile",
      "secret.get",
    ]),
  );
  await expect(
    callOp(ctx(), "request.list", { handoffs: true }),
  ).resolves.toHaveProperty("requests");
  await callOp(ctx(), "agent.create", { handle: "request-test-agent" });
  const [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "request-test-agent"));
  const approval = {
    payload: { kind: "delete", target: "Draft", values: [] },
    deadline: "2026-12-08T12:15:00Z",
  } as const;
  const ask = (kind: "delete" | "run-task") =>
    callOp(ctx(agent), "request.approval", {
      ...approval,
      payload: {
        ...approval.payload,
        kind,
        values: [{ name: "id", value: "draft" }],
      },
    });
  await expect(ask("delete")).resolves.toMatchObject({ state: "pending" });
  await expect(ask("run-task")).rejects.toMatchObject({
    code: "area_disabled",
  });
  const brief = await callOp(ctx(agent), "prime", {});
  expect(brief.actionPolicy).toHaveProperty("delete", "approval");
  expect(brief.actionPolicy).not.toHaveProperty("run-task");
});

async function boundaryAgent(handle: string) {
  await callOp(ctx(), "agent.create", { handle });
  const [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, handle));
  return agent;
}

it("routes and delivers a core handoff with agent execution off", async () => {
  const agent = await boundaryAgent("handoff-requester");
  const receiver = await boundaryAgent("handoff-receiver");
  await callOp(ctx(), "agent.profile", {
    agent: receiver.handle,
    description: "Checks documents",
    tags: ["documents"],
  });
  await callOp(ctx(), "token.create", {
    actor: receiver.handle,
    name: "Connected handoff receiver",
  });
  await database.db
    .update(schema.apiToken)
    .set({ lastUsedAt: ctx().now.toISOString() })
    .where(eq(schema.apiToken.actorId, receiver.id));
  const row = await callOp(ctx(agent), "request.handoff", {
    need: "Check the document",
    why: "Another agent should review it",
    done: "Report the result",
    form: "text",
    capability: "documents",
    target: receiver.handle,
    deadline: "2026-12-08T12:15:00Z",
  });
  expect(row.targetId).toBe(receiver.id);
  if (!row.decision)
    await callOp(ctx(), "request.decide", { id: row.id, decision: "once" });
  const receiverBrief = await callOp(ctx(receiver), "prime", {});
  expect(receiverBrief.handoffs).toContainEqual(
    expect.objectContaining({ id: row.id }),
  );
  await callOp(ctx(receiver), "request.deliver", {
    id: row.id,
    result: "Checked",
    evidence: "Read the document",
  });
  await expect(
    callOp(ctx(agent), "request.wait", { id: row.id, seconds: 0 }),
  ).resolves.toMatchObject({ answer: "Checked" });
});

async function boundaryRoutine(label: string) {
  const agent = await boundaryAgent(`routine-${label}`);
  const project = await callOp(ctx(), "project.create", {
    name: `Routine ${label}`,
    tier: "firma",
  });
  const asset = await callOp(ctx(), "asset.create", {
    title: `Lever ${label}`,
    kind: "hebel",
  });
  const routine = await callOp(ctx(), "routine.create", {
    title: `Routine ${label}`,
    project: project.slug,
    time: "09:00",
    assignee: owner.handle,
    assetId: asset.id,
  });
  return { agent, routine, asset };
}

async function boundaryRequests(label: string) {
  const agent = await boundaryAgent(`ask-${label}`);
  const target = await boundaryAgent(`target-${label}`);
  const task = await callOp(ctx(), "task.create", {
    title: `Task ${label}`,
    assignee: agent.handle,
  });
  const deadline = "2026-12-08T12:15:00Z";
  const [handoff] = await database.db
    .insert(schema.request)
    .values({
      requesterId: agent.id,
      ownerId: owner.id,
      reviewerId: owner.id,
      targetId: target.id,
      handoff: {
        capability: null,
        form: "text",
        evidenceNeeded: "Observed result",
      },
      question: {
        activity: "",
        blocker: "",
        question: "Can you check this?",
        options: [],
        recommended: "",
        reason: "",
        fallback: "",
      },
      taskId: task.id,
      deadline,
    })
    .returning();
  const [card] = await database.db
    .insert(schema.inboxItem)
    .values({
      actorId: owner.id,
      kind: "request",
      requestId: handoff.id,
      taskId: task.id,
    })
    .returning();
  const runApproval = await callOp(ctx(agent), "request.approval", {
    payload: {
      kind: "run-task",
      target: "Run task",
      values: [{ name: "task", value: task.num }],
    },
    deadline,
    task: task.num,
  });
  const [approvalCard] = await database.db
    .select()
    .from(schema.inboxItem)
    .where(eq(schema.inboxItem.requestId, runApproval.id));
  const ids = [runApproval.id];
  const snapshot = () =>
    Promise.all([
      database.db
        .select()
        .from(schema.request)
        .where(inArray(schema.request.id, ids))
        .orderBy(schema.request.id),
      database.db
        .select()
        .from(schema.inboxItem)
        .where(inArray(schema.inboxItem.requestId, ids))
        .orderBy(schema.inboxItem.id),
    ]);
  return { target, task, card, approvalCard, handoff, snapshot };
}

async function boundaryLink() {
  const idea = await callOp(ctx(), "idea.create", {
    title: "Keep idea connections",
  });
  const asset = await callOp(ctx(), "asset.create", {
    title: "Linked contact",
    kind: "kontakt",
  });
  const project = await callOp(ctx(), "project.create", {
    name: "Linked project",
    tier: "firma",
  });
  const [link, projectLink] = await Promise.all([
    callOp(ctx(), "link.add", {
      from: `asset:${asset.id}`,
      to: `idea:${idea.id}`,
      label: "Asset idea",
    }),
    callOp(ctx(), "link.add", {
      from: `project:${project.slug}`,
      to: `idea:${idea.id}`,
      label: "Project idea",
    }),
  ]);
  const win = await callOp(ctx(), "win.add", {
    sentence: "Proof tied to the idea",
    of: `idea:${idea.id}`,
    contactId: asset.id,
  });
  const snapshot = () =>
    Promise.all([
      database.db
        .select()
        .from(schema.portfolioLink)
        .where(inArray(schema.portfolioLink.id, [link.id, projectLink.id]))
        .orderBy(schema.portfolioLink.id),
      database.db.select().from(schema.win).where(eq(schema.win.id, win.id)),
    ]);
  return { link, asset, project, win, snapshot };
}

const disabledArea = { code: "area_disabled" };

it.each([
  {
    label: "routine suggestions remain core",
    area: "asse",
    async prepare() {
      const { agent, routine, asset } = await boundaryRoutine("suggestions");
      const first = await callOp(ctx(agent), "routine.update", {
        id: routine.id,
        title: "First edit",
      });
      if (!("suggestionId" in first))
        throw new Error("Missing routine suggestion");
      const assetEdit = await callOp(ctx(agent), "asset.update", {
        id: asset.id,
        title: "Hidden edit",
      });
      if (!("suggestionId" in assetEdit))
        throw new Error("Missing asset suggestion");
      return {
        snapshot: () =>
          Promise.all([
            database.db.query.portfolioSuggestion.findFirst({
              where: eq(schema.portfolioSuggestion.id, assetEdit.suggestionId),
            }),
            database.db.query.inboxItem.findFirst({
              where: eq(
                schema.inboxItem.portfolioSuggestionId,
                assetEdit.suggestionId,
              ),
            }),
          ]),
        async call() {
          const inbox = await callOp(ctx(), "inbox.list", {});
          expect(inbox).toContainEqual(
            expect.objectContaining({
              portfolioSuggestionId: first.suggestionId,
            }),
          );
          expect(inbox).not.toContainEqual(
            expect.objectContaining({
              portfolioSuggestionId: assetEdit.suggestionId,
            }),
          );
          await expect(
            callOp(ctx(), "suggestion.dismiss", { id: assetEdit.suggestionId }),
          ).rejects.toMatchObject(disabledArea);
          await callOp(ctx(), "suggestion.apply", { id: first.suggestionId });
          const second = await callOp(ctx(agent), "routine.update", {
            id: routine.id,
            title: "Second edit",
            assetId: null,
          });
          expect(second).toHaveProperty("suggestionId");
          if ("suggestionId" in second)
            await callOp(ctx(), "suggestion.dismiss", {
              id: second.suggestionId,
            });
        },
      };
    },
  },
  {
    label: "trash refuses hidden request dependencies",
    area: "runner",
    async prepare() {
      const { task, snapshot } = await boundaryRequests("trash");
      return {
        snapshot,
        async call() {
          await expect(
            callOp(ctx(), "task.status", { id: task.num, status: "trash" }),
          ).rejects.toMatchObject({
            ...disabledArea,
            message: expect.stringContaining("Agent-Ausführung"),
          });
          expect(
            await callOp(ctx(), "task.get", { id: task.num }),
          ).toMatchObject({ status: task.status });
          // A task can already be in the trash when a workspace upgrades.
          await database.db
            .update(schema.task)
            .set({ status: "trash" })
            .where(eq(schema.task.id, task.id));
          await expect(
            callOp(ctx(), "task.delete", { id: task.num, dryRun: true }),
          ).rejects.toMatchObject(disabledArea);
        },
      };
    },
  },
  {
    label: "core autonomy and handoff rerouting remain available",
    area: "runner",
    async prepare() {
      const { target, handoff, snapshot } = await boundaryRequests("autonomy");
      return {
        snapshot,
        async call() {
          await expect(
            callOp(ctx(), "agent.autonomy", { preset: "self" }),
          ).resolves.toMatchObject({ preset: "self" });
          await callOp(ctx(), "actor.update", {
            handle: target.handle,
            disabled: true,
          });
          expect(
            await database.db.query.request.findFirst({
              where: eq(schema.request.id, handoff.id),
            }),
          ).toMatchObject({ targetId: null });
        },
      };
    },
  },
  {
    label: "clearing a hidden Inbox item is refused",
    area: "runner",
    async prepare() {
      const { card, approvalCard, snapshot } = await boundaryRequests("clear");
      return {
        snapshot,
        async call() {
          const inbox = await callOp(ctx(), "inbox.list", {
            includeAllKinds: true,
          });
          expect(inbox).toContainEqual(
            expect.objectContaining({ id: card.id }),
          );
          expect(inbox).not.toContainEqual(
            expect.objectContaining({ id: approvalCard.id }),
          );
          await expect(
            callOp(ctx(), "inbox.clear", { id: approvalCard.id }),
          ).rejects.toMatchObject(disabledArea);
          await callOp(ctx(), "inbox.clear", { id: card.id });
        },
      };
    },
  },
  {
    label: "portfolio endpoints remain hidden and protected",
    area: "ideas",
    async prepare() {
      const { link, asset, project, win, snapshot } = await boundaryLink();
      return {
        snapshot,
        async call() {
          expect(await callOp(ctx(), "link.list", {})).not.toContainEqual(
            expect.objectContaining({ id: link.id }),
          );
          expect(
            await callOp(ctx(), "asset.get", { id: asset.id }),
          ).toMatchObject({ links: [], wins: [] });
          await expect(
            callOp(ctx(), "link.remove", { id: link.id }),
          ).rejects.toMatchObject(disabledArea);
          await expect(
            callOp(ctx(), "win.update", { id: win.id, of: null }),
          ).rejects.toMatchObject(disabledArea);
          await expect(
            callOp(ctx(), "project.update", {
              slug: project.slug,
              newSlug: "rename-hidden-link",
            }),
          ).rejects.toMatchObject(disabledArea);
        },
      };
    },
  },
  {
    label: "runner worker operations and delivery respect the area switch",
    area: "runner",
    async prepare() {
      const agent = await boundaryAgent("boundary-worker");
      const workerId = crypto.randomUUID();
      await callOp(ctx(agent), "worker.pulse", {
        workerId,
        machine: "Fixture",
        platform: "linux",
        version: "fixture",
        harnesses: ["fixture"],
        dailyCap: 20,
        concurrency: 1,
        allowedDirectories: 0,
      });
      const task = await callOp(ctx(), "task.create", {
        title: "Keep worker records",
        assignee: agent.handle,
      });
      const preference = { agentId: agent.id, harness: "fixture", workerId };
      await database.db
        .update(schema.task)
        .set({ runPreference: preference })
        .where(eq(schema.task.id, task.id));
      await database.db.insert(schema.workerDelivery).values({
        scope: workerId,
        taskId: task.id,
        nextAt: ctx().now.toISOString(),
      });
      const snapshot = () =>
        Promise.all([
          database.db.query.worker.findFirst({
            where: eq(schema.worker.id, workerId),
          }),
          database.db.query.workerDelivery.findFirst({
            where: eq(schema.workerDelivery.scope, workerId),
          }),
          database.db
            .select({ runPreference: schema.task.runPreference })
            .from(schema.task)
            .where(eq(schema.task.id, task.id)),
        ]);
      return {
        snapshot,
        async call() {
          const operations = manifest.filter(
            ({ name }) => name.startsWith("worker.") || name.startsWith("run."),
          );
          const visible = visibleManifest(
            manifest,
            await readAreas(database.db),
          );
          expect(operations.length).toBeGreaterThan(10);
          for (const { name } of operations) {
            expect(namespaceArea(name)).toBe("runner");
            expect(visible.some((operation) => operation.name === name)).toBe(
              false,
            );
            await expect(invokeOp(ctx(), name, {})).rejects.toMatchObject(
              disabledArea,
            );
          }
          await expect(
            callOp(ctx(), "task.get", { id: task.num }),
          ).resolves.toMatchObject({ runPreference: null });
          await expect(
            callOp(ctx(), "task.assign", {
              id: task.num,
              assignee: owner.handle,
            }),
          ).rejects.toMatchObject(disabledArea);
          const send = vi.fn(async () => {});
          await sendWorkNotices(database.db, ctx().now, send);
          expect(send).not.toHaveBeenCalled();
        },
      };
    },
  },
  {
    label: "round-tripped routine edits preserve their hidden asset",
    area: "asse",
    async prepare() {
      const { routine } = await boundaryRoutine("masked-link");
      const snapshot = () =>
        database.db
          .select({ assetId: schema.routine.assetId })
          .from(schema.routine)
          .where(eq(schema.routine.id, routine.id));
      return {
        snapshot,
        async call() {
          const list = await callOp(ctx(), "routine.list", {});
          const row = list.find(({ id }) => id === routine.id);
          expect(row?.assetId).toBeNull();
          await expect(
            callOp(ctx(), "routine.update", {
              id: routine.id,
              body: "Edited",
              assetId: row?.assetId,
            }),
          ).resolves.toMatchObject({ assetId: null });
          await expect(
            callOp(ctx(), "routine.update", { id: routine.id }),
          ).resolves.toMatchObject({ assetId: null });
          await expect(
            callOp(ctx(), "routine.pause", { id: routine.id }),
          ).resolves.toMatchObject({ assetId: null });
          const history = await callOp(ctx(), "history.list", {
            entity: "routine",
            entityId: routine.id,
          });
          expect(history.length).toBeGreaterThan(0);
          expect(
            history.every(
              ({ before, after }) => !before?.assetId && !after?.assetId,
            ),
          ).toBe(true);
        },
      };
    },
  },
] as const)(
  "$label and preserves records across the switch",
  async ({ area, prepare }) => {
    const initial = await readAreas(database.db);
    for (const id of ["asse", "ideas", "runner"] as const)
      await callOp(ctx(), "area.set", { area: id, enabled: true });
    try {
      const { call, snapshot } = await prepare();
      const before = await snapshot();
      await callOp(ctx(), "area.set", { area, enabled: false });
      await call();
      await callOp(ctx(), "area.set", { area, enabled: true });
      expect(await snapshot()).toEqual(before);
    } finally {
      for (const id of ["asse", "ideas", "runner"] as const)
        await callOp(ctx(), "area.set", { area: id, enabled: initial[id] });
    }
  },
);
