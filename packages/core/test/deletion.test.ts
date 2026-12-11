import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  authenticateToken,
  callOp,
  invokeOpWithEvents,
  loginRemoved,
  type OpInput,
  type OpName,
  provisionActor,
  schema as s,
  storeFile,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
const now = new Date("2026-12-09T15:00:00Z");
const ctx = (actor = owner) => ({
  db: database.db,
  actor,
  now,
  via: "api" as const,
});
const op = <N extends OpName>(name: N, input: OpInput<N>) =>
  callOp(ctx(), name, input);
const undo = (id: string | null) => op("history.revert", { id: id ?? "" });

beforeAll(async () => {
  database = await createTestDb();
  [owner] = await database.db
    .insert(s.actor)
    .values({
      kind: "human",
      role: "owner",
      name: "Owner",
      handle: "owner",
    })
    .returning();
}, 30_000);
afterAll(async () => database.close());

it("deletes an empty project without consuming its slug and restores it from history", async () => {
  const project = await op("project.create", {
    slug: "empty",
    name: "Empty",
    tier: "firma",
  });
  expect(
    await op("project.delete", { slug: "empty", dryRun: true }),
  ).toMatchObject({
    id: project.id,
    eventId: null,
    deleted: [{ kind: "project", count: 1 }],
  });
  const result = await op("project.delete", { slug: "empty" });
  await expect(op("project.get", { slug: "empty" })).rejects.toMatchObject({
    code: "not_found",
  });
  await undo(result.eventId);
  expect(await op("project.get", { slug: "empty" })).toMatchObject({
    id: project.id,
  });
});

it("refuses an ambiguous delete and moves a task, wiki tree, time and subproject, then undoes the move", async () => {
  const parent = await op("project.create", {
    slug: "parent",
    name: "Parent",
    tier: "firma",
  });
  await op("project.create", {
    slug: "child",
    name: "Child",
    tier: "firma",
    parent: "parent",
  });
  const target = await op("project.create", {
    slug: "move-to",
    name: "Move to",
    tier: "produkt",
  });
  const task = await op("task.create", { project: "parent", title: "Move me" });
  await op("doc.create", {
    slug: "move-doc",
    title: "Root",
    project: "parent",
  });
  await op("doc.create", {
    slug: "move-child",
    title: "Child",
    parent: "move-doc",
  });
  const entry = await op("time.add", {
    task: task.num,
    start: "2026-12-08T10:00:00Z",
    duration: "1h",
  });
  await op("time.submit", { week: "2026-12-07" });
  await op("time.approve", { actor: owner.handle, week: "2026-12-07" });
  await expect(op("project.delete", { slug: "parent" })).rejects.toMatchObject({
    code: "conflict",
    details: {
      blockers: expect.arrayContaining([
        expect.objectContaining({ kind: "subprojects", count: 1 }),
      ]),
    },
  });
  await expect(
    op("project.delete", { slug: "parent", content: "delete", dryRun: true }),
  ).rejects.toMatchObject({
    code: "conflict",
    details: {
      next: expect.arrayContaining([
        {
          op: "time.reopen",
          input: { actor: owner.handle, week: "2026-12-07" },
        },
      ]),
    },
  });
  const moved = await op("project.delete", {
    slug: "parent",
    content: "move",
    target: "move-to",
  });
  expect(await op("task.get", { id: task.num })).toMatchObject({
    project: "move-to",
    side: "produkt",
  });
  expect(
    await database.db.query.timeEntry.findFirst({
      where: eq(s.timeEntry.id, entry.id),
    }),
  ).toMatchObject({ projectId: target.id, taskId: task.id });
  expect(await op("project.get", { slug: "child" })).toMatchObject({
    parentId: target.id,
  });
  await undo(moved.eventId);
  expect(await op("doc.get", { slug: "move-child" })).toMatchObject({
    projectId: parent.id,
  });
  expect(await op("task.get", { id: task.num })).toMatchObject({
    project: "parent",
    side: null,
  });
});

it("protects invoiced time, cascades dependencies, leaves other projects alone, and undoes in one event", async () => {
  await op("project.create", {
    slug: "cascade",
    name: "Cascade",
    tier: "firma",
  });
  await op("project.create", {
    slug: "cascade-child",
    name: "Child",
    tier: "firma",
    parent: "cascade",
  });
  const task = await op("task.create", {
    project: "cascade-child",
    title: "Delete me",
  });
  const kept = await op("task.create", { title: "Keep me" });
  await op("task.link", { id: task.num, to: kept.num, kind: "relates" });
  await op("comment.add", { id: task.num, text: "Restore me" });
  await op("doc.create", {
    project: "cascade-child",
    slug: "cascade-doc",
    title: "Cascade doc",
  });
  const entry = await op("time.add", {
    task: task.num,
    start: "2026-11-24T11:00:00Z",
    duration: "1h",
    billable: true,
    description: "Billed",
  });
  const { revision } = await op("time.invoice_draft", { ids: [entry.id] });
  await op("time.invoice", {
    ids: [entry.id],
    ref: "INVOICE-DELETE",
    revision,
  });
  const input = { slug: "cascade", content: "delete" as const };
  await expect(op("project.delete", input)).rejects.toMatchObject({
    code: "conflict",
    details: {
      next: expect.arrayContaining([
        { op: "time.uninvoice", input: { ids: [entry.id] } },
      ]),
    },
  });
  await op("time.uninvoice", { ids: [entry.id] });
  const preview = await op("project.delete", { ...input, dryRun: true });
  const deleted = await op("project.delete", input);
  expect(deleted.deleted).toEqual(preview.deleted);
  await expect(op("task.get", { id: task.num })).rejects.toMatchObject({
    code: "not_found",
  });
  expect(await op("task.get", { id: kept.num })).toMatchObject({ id: kept.id });
  await undo(deleted.eventId);
  expect(await op("comment.list", { id: task.num })).toMatchObject([
    { body: "Restore me" },
  ]);
  expect(await op("time.list", { project: "cascade-child" })).toMatchObject({
    entries: [{ id: entry.id }],
  });
});

it("hard-deletes an unused invite and restores it, while revoking a former member's sessions and tokens", async () => {
  const [invite] = await database.db
    .insert(s.actor)
    .values({
      kind: "human",
      name: "Unused invite",
      handle: "invite",
      inviteEmail: "invite@example.test",
    })
    .returning();
  const removedInvite = await op("person.remove", { handle: invite.handle });
  expect(removedInvite.deleted).toEqual([
    { kind: "actor", count: 1, examples: ["invite"] },
  ]);
  expect(await loginRemoved(database.db, "INVITE@example.test")).toBe(true);
  await undo(removedInvite.eventId);
  expect(await loginRemoved(database.db, "invite@example.test")).toBe(false);

  const [user] = await database.db
    .insert(s.user)
    .values({
      id: "removed-user",
      email: "former@example.test",
      name: "Former Name",
      emailVerified: true,
    })
    .returning();
  const person = await provisionActor(database.db, user);
  await database.db.insert(s.session).values({
    id: "test-session",
    token: "test-session",
    userId: user.id,
    expiresAt: new Date("2027-01-01"),
  });
  const agent = await op("agent.create", {
    handle: "former-agent",
    owner: person.handle,
  });
  const personal = await op("token.create", {
    actor: person.handle,
    name: "Personal",
  });
  const automation = await op("token.create", {
    actor: agent.handle,
    name: "Automation",
  });
  const task = await op("task.create", {
    assignee: person.handle,
    title: "Reassign this",
  });
  const finished = await op("task.create", {
    assignee: person.handle,
    title: "Keep the former assignee",
  });
  await op("task.status", { id: finished.num, status: "done" });
  await callOp(ctx(person), "comment.add", {
    id: finished.num,
    text: "An old comment",
  });
  await op("time.add", {
    actor: person.handle,
    project: "parent",
    description: "Historical time",
    start: "2026-11-21T11:00:00Z",
    duration: "1h",
  });
  const review = await op("task.create", {
    assignee: person.handle,
    weight: "big",
    title: "Pending approval",
  });
  await op("task.status", { id: review.num, status: "review" });
  expect(await op("inbox.list", { includeAllKinds: true })).toContainEqual(
    expect.objectContaining({ kind: "approval", task: review.num }),
  );
  const trash = await op("task.create", {
    assignee: person.handle,
    title: "From the trash",
  });
  await op("task.status", { id: trash.num, status: "trash" });
  const input = { handle: person.handle, transferAgentsTo: owner.handle };
  const report = () =>
    op("time.report", {
      from: "2026-11-21",
      to: "2026-11-21",
      groupBy: ["person"],
    });
  const before = await report();
  expect(before.rows).toMatchObject([{ label: "Former Name" }]);
  const preview = await op("person.remove", { ...input, dryRun: true });
  expect(preview.irreversible).toHaveLength(2);
  expect(await authenticateToken(database.db, personal.token)).toMatchObject({
    id: person.id,
  });
  const removal = await op("person.remove", input);
  expect(removal.irreversible).toEqual(preview.irreversible);
  expect(await op("actor.list", { disabled: true })).not.toEqual(
    expect.arrayContaining([expect.objectContaining({ id: person.id })]),
  );
  expect(await op("task.get", { id: task.num })).toMatchObject({
    assignee: null,
  });
  expect(await op("task.get", { id: finished.num })).toMatchObject({
    assignee: person.handle,
    assigneeName: "Former Name",
    assigneeRemovedAt: expect.any(String),
  });
  expect(await op("comment.list", { id: finished.num })).toMatchObject([
    { authorName: "Former Name", authorRemovedAt: expect.any(String) },
  ]);
  expect(await op("inbox.list", { includeAllKinds: true })).not.toContainEqual(
    expect.objectContaining({ kind: "approval", task: review.num }),
  );
  expect(await op("task.get", { id: review.num })).toMatchObject({
    status: "todo",
    assignee: null,
  });
  expect(await op("task.get", { id: trash.num })).toMatchObject({
    assignee: person.handle,
  });
  await op("task.restore", { id: trash.num, reason: "Needed again." });
  expect(await op("task.get", { id: trash.num })).toMatchObject({
    assignee: null,
  });
  expect(await report()).toEqual(before);
  expect(await authenticateToken(database.db, personal.token)).toBeNull();
  expect(await authenticateToken(database.db, automation.token)).toBeNull();
  expect(
    await database.db.query.session.findFirst({
      where: eq(s.session.userId, user.id),
    }),
  ).toBeUndefined();
  await expect(provisionActor(database.db, user)).rejects.toMatchObject({
    code: "forbidden",
  });
  expect(await op("actor.list", { kind: "agent" })).toMatchObject([
    { id: agent.id, ownerId: owner.id },
  ]);
  await undo(removal.eventId);
  expect(await loginRemoved(database.db, user.email)).toBe(false);
  expect(await authenticateToken(database.db, personal.token)).toBeNull();
  expect(await op("task.get", { id: task.num })).toMatchObject({
    assignee: person.handle,
  });
  await expect(
    op("person.remove", { handle: owner.handle }),
  ).rejects.toMatchObject({ code: "conflict" });
  await expect(
    callOp(ctx(person), "person.remove", { handle: owner.handle }),
  ).rejects.toMatchObject({ code: "forbidden" });
});

it("protects client detachment, supports undo, and forbids project and client deletion for agents", async () => {
  const client = await op("client.create", { name: "Delete Client" });
  await op("project.create", {
    slug: "client-project",
    name: "Client project",
    tier: "beratung",
    client: client.id,
  });
  await expect(
    op("client.delete", { client: client.id }),
  ).rejects.toMatchObject({
    code: "conflict",
    details: {
      blockers: [{ kind: "projects", count: 1, examples: ["client-project"] }],
    },
  });
  const agentResult = await op("agent.create", { handle: "test-deleter" });
  const agent = await database.db.query.actor.findFirst({
    where: eq(s.actor.id, agentResult.id),
  });
  await expect(
    callOp(ctx(agent), "project.delete", {
      slug: "client-project",
      dryRun: true,
    }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await expect(
    callOp(ctx(agent), "client.delete", { client: client.id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  const draft = await callOp(ctx(agent), "task.create", {
    title: "My own draft",
  });
  await expect(
    callOp(ctx(agent), "task.delete", { id: draft.num }),
  ).rejects.toMatchObject({ code: "conflict" });
  await op("agent.autonomy", { preset: "approval" });
  const preview = await callOp(ctx(agent), "task.delete", {
    id: draft.num,
    dryRun: true,
  });
  const payload = preview.approvalPayload;
  expect(payload).toMatchObject({ kind: "delete", target: "task.delete" });
  if (!payload) throw new Error("Missing deletion approval preview.");
  const approval = await callOp(ctx(agent), "request.approval", {
    payload,
    deadline: new Date(+ctx(agent).now + 60_000).toISOString(),
  });
  await op("request.answer", { id: approval.id, verdict: "yes" });
  const otherDraft = await callOp(ctx(agent), "task.create", {
    title: draft.title,
    notDuplicateOf: [draft.num],
  });
  for (const input of [
    { id: otherDraft.num },
    { id: draft.num, time: "detach" as const },
  ])
    await expect(
      callOp(ctx(agent), "task.delete", input),
    ).rejects.toMatchObject({ code: "conflict" });
  await op("agent.action-policy", {
    agent: agentResult.handle,
    actionKind: "delete",
    mode: "never",
  });
  await expect(
    callOp(ctx(agent), "task.delete", { id: draft.num }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await op("agent.action-policy", {
    agent: agentResult.handle,
    actionKind: "delete",
    mode: "approval",
  });
  const gone = await callOp(ctx(agent), "task.delete", { id: draft.num });
  await callOp(ctx(agent), "history.revert", { id: gone.eventId ?? "" });
  await expect(
    callOp(ctx(agent), "task.delete", { id: draft.num }),
  ).rejects.toMatchObject({ code: "conflict" });
  await op("agent.autonomy", { preset: "self" });
  await op("agent.action-policy", {
    agent: agentResult.handle,
    actionKind: "delete",
    mode: "self",
  });
  await expect(
    callOp(ctx(agent), "task.delete", { id: otherDraft.num }),
  ).resolves.toMatchObject({ deleted: expect.any(Array) });
  const deleted = await op("client.delete", {
    client: client.id,
    detachProjects: true,
  });
  expect(await op("project.get", { slug: "client-project" })).toMatchObject({
    client: null,
  });
  await undo(deleted.eventId);
  expect(await op("project.get", { slug: "client-project" })).toMatchObject({
    client: { id: client.id },
  });
  await undo((await op("agent.delete", { handle: "test-deleter" })).eventId);
});

it("removes comments, task tags, files, archived collections, timeline items and trashed tasks with undo", async () => {
  const task = await op("task.create", {
    title: "Trash later",
    tags: ["remove-tag"],
  });
  const comment = await op("comment.add", { id: task.num, text: "Remove" });
  const other = await op("task.create", { title: "Other task" });
  const link = { id: task.num, to: other.num, kind: "relates" as const };
  await op("task.link", link);
  const event = await op("task.unlink", link);
  await undo(event.eventId);
  await undo((await op("comment.delete", { id: comment.id })).eventId);
  expect(await op("task.get", { id: task.num })).toMatchObject({
    tags: ["remove-tag"],
  });
  const tag = await op("tag.delete", { tag: "remove-tag" });
  expect(await op("task.get", { id: task.num })).toMatchObject({ tags: [] });
  await undo(tag.eventId);
  await op("doc.create", { title: "Root", slug: "del-doc" });
  const file = await storeFile(ctx(), {
    data: Buffer.from("ok"),
    mime: "text/plain",
    name: "text.txt",
  });
  const leaf = await op("doc.create", {
    title: "Leaf",
    slug: "del-leaf",
    parent: "del-doc",
    bodyMd: `[File](/api/v1/files/${file.id})`,
  });
  await expect(op("file.delete", { id: file.id })).rejects.toMatchObject({
    code: "conflict",
  });
  await op("doc.archive", { slug: "del-doc" });
  await expect(op("doc.delete", { slug: "del-doc" })).rejects.toMatchObject({
    code: "conflict",
  });
  const docs = await op("doc.delete", { slug: "del-doc", children: true });
  await undo((await op("file.delete", { id: file.id })).eventId);
  await undo(docs.eventId);
  expect(await op("doc.get", { slug: "del-leaf" })).toMatchObject({
    id: leaf.id,
  });
  const timeline = await op("timeline.add", {
    title: "Timeline",
    project: "parent",
    kind: "meeting",
  });
  await undo((await op("timeline.remove", { id: timeline.id })).eventId);
  await op("task.status", { id: task.num, status: "trash" });
  await undo((await op("task.delete", { id: task.num })).eventId);
  expect(await op("task.get", { id: task.num })).toMatchObject({
    status: "trash",
  });
  const entry = await op("time.add", {
    project: "parent",
    description: "Editable time",
    start: "2026-11-05T12:00:00Z",
    duration: "1h",
  });
  await undo((await op("time.delete", { id: entry.id })).eventId);
  const token = await op("token.create", { name: "Revoked" });
  expect(
    (await op("token.revoke", { id: token.id, dryRun: true })).eventId,
  ).toBeNull();
  const revoked = await op("token.revoke", { id: token.id });
  await expect(undo(revoked.eventId)).rejects.toMatchObject({
    code: "conflict",
  });
});

it("previews import revert, retains touched masters and removes unused people, clients and projects", async () => {
  const batch = {
    clients: [
      { id: "delc", name: "Clockify delete client" },
      { id: "keepc", name: "Clockify keep client" },
    ],
    projects: [
      {
        id: "delp",
        name: "Clockify delete project",
        billable: false,
      },
      {
        id: "delp-alias",
        clientId: "delc",
        name: "Clockify delete project",
        billable: false,
      },
      {
        id: "keepp",
        clientId: "keepc",
        name: "Clockify keep project",
        billable: false,
      },
    ],
    people: [
      {
        id: "delu",
        name: "Imported Team",
        email: "imported-team@example.test",
      },
    ],
    entries: [
      {
        id: "delt",
        projectId: "delp",
        actorId: "delu",
        start: "2026-11-23T12:00:00Z",
        end: "2026-11-23T13:00:00Z",
        description: "Import revert",
        billable: false,
        tags: [],
      },
    ],
  } satisfies OpInput<"time.import">;
  const imported = await op("time.import", batch);
  expect((await op("time.import", batch)).eventId).toBeNull();
  await op("task.create", {
    project: "clockify-keep-project",
    title: "Created after the import",
  });
  const events = [imported.eventId ?? ""];
  const preview = await op("time.import_revert", { events, dryRun: true });
  expect(preview.moved).toEqual([]);
  expect(preview.deleted).toContainEqual(
    expect.objectContaining({ kind: "project", count: 1 }),
  );
  expect(preview.kept).toMatchObject([
    { kind: "project", count: 1 },
    { kind: "client", count: 1 },
  ]);
  expect(
    await op("project.get", { slug: "clockify-delete-project" }),
  ).toMatchObject({ slug: "clockify-delete-project" });
  const reverted = await invokeOpWithEvents(ctx(), "time.import_revert", {
    events,
  });
  expect(reverted.events).toHaveLength(1);
  await expect(
    op("project.get", { slug: "clockify-delete-project" }),
  ).rejects.toMatchObject({ code: "not_found" });
  expect(await op("client.list", { archived: true })).not.toEqual(
    expect.arrayContaining([
      expect.objectContaining({ name: "Clockify delete client" }),
    ]),
  );
  expect(await op("actor.list", { disabled: true })).not.toEqual(
    expect.arrayContaining([
      expect.objectContaining({ handle: "imported-team" }),
    ]),
  );
});

it("counts an import revert that kept everything as done", async () => {
  const imported = await op("time.import", {
    clients: [],
    projects: [
      { id: "allkept", name: "Clockify all kept project", billable: false },
    ],
    people: [],
    entries: [],
  });
  await op("task.create", {
    project: "clockify-all-kept-project",
    title: "Uses the imported project",
  });
  const events = [imported.eventId ?? ""];
  expect((await op("time.import_revert", { events })).kept).toMatchObject([
    { kind: "project", count: 1 },
  ]);
  await expect(op("time.import_revert", { events })).rejects.toMatchObject({
    code: "conflict",
  });
});

it("undoes source and finished run deletion and keeps hours when removing week metadata", async () => {
  const task = await op("task.create", {
    title: "Keep detached task",
    project: "parent",
  });
  const [source] = await database.db
    .insert(s.source)
    .values({
      kind: "transcript",
      status: "failed",
      text: "Stored source",
      title: "Failed source",
      createdBy: owner.id,
      occurredAt: now.toISOString(),
    })
    .returning();
  await database.db
    .update(s.task)
    .set({ sourceId: source.id })
    .where(eq(s.task.id, task.id));
  await expect(op("source.delete", { id: source.id })).rejects.toMatchObject({
    code: "conflict",
  });
  const removed = await op("source.delete", {
    id: source.id,
    detachTasks: true,
  });
  expect(await op("task.get", { id: task.num })).toMatchObject({
    sourceId: null,
  });
  await undo(removed.eventId);
  expect(await op("task.get", { id: task.num })).toMatchObject({
    sourceId: source.id,
  });

  const agent = await op("agent.create", { handle: "finished-run-agent" });
  const [run] = await database.db
    .insert(s.agentRun)
    .values({
      taskId: task.id,
      agentId: agent.id,
      runner: "test-runner",
      executor: "claude",
      state: "cancelled",
      leaseUntil: now.toISOString(),
      deadline: now.toISOString(),
      endedAt: now.toISOString(),
    })
    .returning();
  await undo((await op("run.delete", { id: run.id })).eventId);
  expect(
    await database.db.query.agentRun.findFirst({
      where: eq(s.agentRun.id, run.id),
    }),
  ).toMatchObject({ state: "cancelled" });

  const week = "2026-10-12";
  await op("time.submit", { week });
  await expect(
    op("time.week_delete", { actor: owner.handle, week }),
  ).rejects.toMatchObject({ code: "conflict" });
  const reopened = await op("time.reopen", { actor: owner.handle, week });
  const entry = await op("time.add", {
    project: "parent",
    start: "2026-10-13T10:00:00Z",
    duration: "1h",
    description: "Week metadata test",
  });
  const deletion = await op("time.week_delete", { actor: owner.handle, week });
  expect(
    await database.db.query.timeEntry.findFirst({
      where: eq(s.timeEntry.id, entry.id),
    }),
  ).toMatchObject({ weekId: null });
  await undo(deletion.eventId);
  expect(
    await database.db.query.timeEntry.findFirst({
      where: eq(s.timeEntry.id, entry.id),
    }),
  ).toMatchObject({ weekId: reopened.id });
});

it("counts template-only projects as dependencies and requires the owner for preview, deletion and undo", async () => {
  const [member] = await database.db
    .insert(s.actor)
    .values({
      kind: "human",
      role: "member",
      name: "Template member",
      handle: "template-member",
    })
    .returning();
  const project = await op("project.create", {
    slug: "template-only",
    name: "Template only",
    tier: "firma",
  });
  const entry = await callOp(ctx(member), "time.add", {
    project: project.slug,
    date: "2026-10-19",
    duration: "30m",
    description: "Copy the project row",
  });
  await callOp(ctx(member), "time.copy_week", {
    from: "2026-10-19",
    to: "2026-10-26",
  });
  await callOp(ctx(member), "time.delete", { id: entry.id });
  await expect(
    op("project.delete", { slug: project.slug, dryRun: true }),
  ).rejects.toMatchObject({
    code: "conflict",
    details: {
      blockers: [
        expect.objectContaining({ kind: "timesheet template rows", count: 1 }),
      ],
    },
  });
  const input = { slug: project.slug, content: "delete" as const };
  for (const dryRun of [true, false])
    await expect(
      callOp(ctx(member), "project.delete", { ...input, dryRun }),
    ).rejects.toMatchObject({ code: "forbidden" });
  const preview = await op("project.delete", { ...input, dryRun: true });
  expect(preview.deleted).toContainEqual(
    expect.objectContaining({ kind: "timesheet template rows", count: 1 }),
  );
  expect(preview.moved).toEqual([]);
  const deleted = await op("project.delete", input);
  await expect(
    callOp(ctx(member), "history.revert", { id: deleted.eventId ?? "" }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await undo(deleted.eventId);
  expect(
    await callOp(ctx(member), "time.week", { week: "2026-10-26" }),
  ).toMatchObject({
    rows: [{ projectId: project.id }],
  });
});

it("previews, moves and restores Ideen, Asse and routine dependencies with a project", async () => {
  const [member] = await database.db
    .insert(s.actor)
    .values({
      kind: "human",
      role: "member",
      name: "Portfolio member",
      handle: "portfolio-member",
    })
    .returning();
  const client = await op("client.create", { name: "Portfolio client" });
  const project = await op("project.create", {
    slug: "portfolio-delete",
    name: "Portfolio project",
    tier: "produkt",
    client: client.id,
  });
  const target = await op("project.create", {
    slug: "portfolio-target",
    name: "Portfolio target",
    tier: "produkt",
  });
  const idea = await op("idea.create", {
    title: "Keep the idea",
    project: project.slug,
    owner: member.handle,
  });
  const asset = await op("asset.create", {
    kind: "produkt",
    title: "Keep the asset",
    project: project.slug,
  });
  const metric = await op("asset.metric", {
    id: asset.id,
    label: "Contacts",
    value: 7,
  });
  const link = await op("link.add", {
    from: `project:${project.slug}`,
    to: `asset:${asset.id}`,
    label: "Uses",
  });
  const routine = await op("routine.create", {
    title: "Keep the routine",
    assignee: member.handle,
    project: project.slug,
    time: "09:00",
  });
  const run = await op("routine.run", { id: routine.id });
  expect(run.taskId).toBeTruthy();
  const clientPlan = await op("client.delete", {
    client: client.id,
    detachProjects: true,
    dryRun: true,
  });
  for (const kind of ["assets", "routines", "ideas"])
    expect(clientPlan.kept).toContainEqual(
      expect.objectContaining({ kind, count: 1 }),
    );

  const memberPlan = await op("person.remove", {
    handle: member.handle,
    dryRun: true,
  });
  expect(memberPlan.deleted).toContainEqual(
    expect.objectContaining({ kind: "routine", count: 1 }),
  );
  const retirement = await op("person.remove", { handle: member.handle });
  expect(
    await database.db.query.idea.findFirst({ where: eq(s.idea.id, idea.id) }),
  ).toMatchObject({ ownerId: null });
  expect(await op("routine.list", {})).not.toContainEqual(
    expect.objectContaining({ id: routine.id }),
  );
  await undo(retirement.eventId);

  await expect(
    op("project.delete", { slug: project.slug, dryRun: true }),
  ).rejects.toMatchObject({
    code: "conflict",
    details: {
      blockers: expect.arrayContaining(
        ["ideas", "assets", "routines", "portfolio connections"].map((kind) =>
          expect.objectContaining({ kind, count: 1 }),
        ),
      ),
    },
  });
  const moved = await op("project.delete", {
    slug: project.slug,
    content: "move",
    target: target.slug,
  });
  expect(
    await database.db.query.routine.findFirst({
      where: eq(s.routine.id, routine.id),
    }),
  ).toMatchObject({ projectId: target.id });
  expect(
    await database.db.query.portfolioLink.findFirst({
      where: eq(s.portfolioLink.id, link.id),
    }),
  ).toMatchObject({ from: `project:${target.slug}` });
  await undo(moved.eventId);
  const cascade = await op("project.delete", {
    slug: project.slug,
    content: "delete",
  });
  expect(
    await database.db.query.idea.findFirst({ where: eq(s.idea.id, idea.id) }),
  ).toMatchObject({ projectId: null });
  expect(
    await database.db.query.asset.findFirst({
      where: eq(s.asset.id, asset.id),
    }),
  ).toMatchObject({ projectId: null });
  expect(
    await database.db.query.routine.findFirst({
      where: eq(s.routine.id, routine.id),
    }),
  ).toBeUndefined();
  await undo(cascade.eventId);
  expect(
    await database.db.query.routineRun.findFirst({
      where: eq(s.routineRun.id, run.id),
    }),
  ).toMatchObject({ taskId: run.taskId });

  await op("idea.archive", { id: idea.num });
  await undo((await op("idea.delete", { id: idea.num })).eventId);
  await op("asset.archive", { id: asset.id });
  await undo((await op("asset.delete", { id: asset.id })).eventId);
  expect(
    await database.db.query.assetMetric.findFirst({
      where: eq(s.assetMetric.id, metric.id),
    }),
  ).toMatchObject({ label: "Contacts" });
  const routineRemoved = await op("routine.remove", { id: routine.id });
  expect(routineRemoved.kept).toContainEqual(
    expect.objectContaining({ kind: "routine_run", count: 1 }),
  );
  await undo(routineRemoved.eventId);
});

it("indexes an approved removal by the deleted link and keeps approval spent after undo", async () => {
  const created = await op("agent.create", { handle: "link-deleter" });
  const agent = await database.db.query.actor.findFirst({
    where: eq(s.actor.id, created.id),
  });
  if (!agent) throw new Error("Missing agent.");
  await op("agent.action-policy", {
    agent: agent.handle,
    actionKind: "delete",
    mode: "approval",
  });
  const a = await op("project.create", {
    slug: "link-a",
    name: "Link A",
    tier: "firma",
  });
  const b = await op("project.create", {
    slug: "link-b",
    name: "Link B",
    tier: "firma",
  });
  const link = await callOp(ctx(agent), "link.add", {
    from: `project:${a.slug}`,
    to: `project:${b.slug}`,
    label: "Uses",
  });
  const id = link.id;
  const preview = await callOp(ctx(agent), "link.remove", { id, dryRun: true });
  if (!preview.approvalPayload) throw new Error("Missing deletion preview.");
  const approval = await callOp(ctx(agent), "request.approval", {
    payload: preview.approvalPayload,
    deadline: new Date(+now + 60_000).toISOString(),
  });
  await op("request.answer", { id: approval.id, verdict: "yes" });
  const removed = await callOp(ctx(agent), "link.remove", { id });
  const events = await op("history.list", {
    entity: "portfolio_link",
    entityId: id,
  });
  expect(events).toContainEqual(
    expect.objectContaining({ id: removed.eventId, op: "link.remove" }),
  );
  await callOp(ctx(agent), "history.revert", { id: removed.eventId ?? "" });
  expect(
    await database.db.query.portfolioLink.findFirst({
      where: eq(s.portfolioLink.id, id),
    }),
  ).toBeDefined();
  await expect(callOp(ctx(agent), "link.remove", { id })).rejects.toMatchObject(
    { code: "conflict" },
  );
});
