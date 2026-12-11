import { eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  getFile,
  invokeOpWithEvents,
  provisionActor,
  schema,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
let memberAgent: Actor;
let ownerAgent: Actor;
const ctx = (actor = owner, at = "2026-04-20T12:00:00Z") => ({
  db: database.db,
  actor,
  via: "api" as const,
  now: new Date(at),
  tz: "Europe/Berlin",
});
/** What an invoice for these entries bills, as the owner sees it before marking. */
const revisionOf = async (ids: string[], at = ctx()) =>
  (await callOp(at, "time.invoice_draft", { ids })).revision;
beforeAll(async () => {
  database = await createTestDb();
  [owner, member] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", handle: "owner", name: "Owner" },
      { kind: "human", role: "member", handle: "member", name: "Member" },
    ])
    .returning();
  [memberAgent, ownerAgent] = await database.db
    .insert(schema.actor)
    .values([
      {
        kind: "agent",
        ownerId: member.id,
        handle: "member-agent",
        name: "Member Agent",
      },
      {
        kind: "agent",
        ownerId: owner.id,
        handle: "owner-agent",
        name: "Owner Agent",
      },
    ])
    .returning();
  await callOp(ctx(), "language.set", { language: "de", workspace: true });
  await callOp(ctx(), "project.create", {
    slug: "time-test",
    name: "Time Test",
    tier: "firma",
    hourlyRateCents: 12000,
    billable: true,
  });
}, 30000);
afterAll(async () => {
  await database?.close();
});

it("switches timers atomically and reverts the timer and task transition together", async () => {
  const task = await callOp(ctx(), "task.create", {
    title: "Test a timer",
    project: "time-test",
    assignee: member.handle,
  });
  const first = await callOp(ctx(member), "time.start", {
    project: "time-test",
    at: "2026-04-20T09:30:00+02:00",
  });
  expect(first.entry).not.toHaveProperty("amountCents");
  const next = await invokeOpWithEvents(ctx(member), "time.start", {
    task: task.num,
    at: "2026-04-20T08:30:00Z",
  });
  expect(next.data).toMatchObject({
    stopped: { id: first.entry.id, seconds: 3600 },
    entry: { taskId: task.id, endedAt: null, billable: true },
  });
  expect(await callOp(ctx(), "task.get", { id: task.num })).toMatchObject({
    status: "doing",
    timing: ["member"],
  });
  await callOp(ctx(member), "history.revert", {
    id: next.events?.[0] as string,
  });
  expect(await callOp(ctx(member), "time.status", {})).toMatchObject({
    entry: { id: first.entry.id },
  });
  expect(await callOp(ctx(), "task.get", { id: task.num })).toMatchObject({
    status: "todo",
    timing: [],
  });
  await expect(
    callOp(ctx(member), "time.start", {
      task: task.num,
      at: "2026-04-20T06:00:00Z",
    }),
  ).rejects.toThrow("after the start");
  await callOp(ctx(member), "time.start", {
    task: task.num,
    at: "2026-04-20T10:00:00Z",
  });
  await callOp(ctx(member), "task.status", { id: task.num, status: "done" });
  expect(await callOp(ctx(), "task.get", { id: task.num })).toMatchObject({
    time: { seconds: 7200, running: [], byActor: { member: 7200 } },
  });
});
it("restricts money and acting on behalf, including agent tokens and history", async () => {
  await expect(
    callOp(ctx(memberAgent), "time.add", {
      actor: owner.handle,
      date: "2026-04-13",
      duration: 60,
      project: "time-test",
    }),
  ).rejects.toThrow("another person's");
  const entry = await callOp(ctx(memberAgent), "time.add", {
    date: "2026-04-13",
    duration: "1,5h",
    project: "time-test",
  });
  expect(entry).toMatchObject({
    source: "agent",
    createdBy: memberAgent.id,
    actorId: member.id,
    seconds: 5400,
  });
  expect(entry).not.toHaveProperty("rateCents");
  for (const actor of [member, memberAgent]) {
    expect(
      await callOp(ctx(actor), "project.get", { slug: "time-test" }),
    ).not.toHaveProperty("hourlyRateCents");
    const history = await callOp(ctx(actor), "history.list", {
      entity: "time_entry",
      entityId: entry.id,
    });
    expect(history[0].after).not.toHaveProperty("rateCents");
  }
  expect(
    (
      await callOp(ctx(ownerAgent), "time.list", { actor: member.handle })
    ).entries.find((row) => row.id === entry.id),
  ).toMatchObject({ rateCents: 12000, amountCents: 18000 });
  const [event] = await callOp(ctx(), "history.list", { entityId: entry.id });
  await callOp(ctx(member), "history.revert", { id: event.id });
  expect(
    await database.db.query.timeEntry.findFirst({
      where: eq(schema.timeEntry.id, entry.id),
    }),
  ).toBeUndefined();
});
it("sets a cell without moving timers and reverts a split", async () => {
  await callOp(ctx(member), "time.start", {
    project: "time-test",
    at: "2026-04-14T07:00:00Z",
  });
  const timer = await callOp(ctx(member), "time.stop", {
    at: "2026-04-14T08:00:00Z",
  });
  const cell = { date: "2026-04-14", project: "time-test" };
  expect(
    await callOp(ctx(member), "time.set", { ...cell, duration: "1:30" }),
  ).toMatchObject({ seconds: 5400 });
  expect(
    await callOp(ctx(member), "time.week", { week: "2026-04-13" }),
  ).toMatchObject({ dayTotals: [0, 5400, 0, 0, 0, 0, 0] });
  expect(
    await callOp(ctx(member), "time.set", { ...cell, duration: 0 }),
  ).toMatchObject({ seconds: 3600 });
  const split = await invokeOpWithEvents(ctx(member), "time.split", {
    id: timer.id,
    at: "2026-04-14T07:30:00Z",
  });
  expect(split.data).toMatchObject({
    first: { seconds: 1800 },
    second: { seconds: 1800 },
  });
  await callOp(ctx(member), "history.revert", {
    id: split.events?.[0] as string,
  });
  const [saved] = (
    await callOp(ctx(member), "time.list", {
      actor: member.handle,
      from: cell.date,
      to: cell.date,
    })
  ).entries;
  expect(saved).toMatchObject({
    id: timer.id,
    startedAt: "2026-04-14T07:00:00.000Z",
    seconds: 3600,
  });
});

it("rejects a stale stop, then targets the displayed timer and its undo", async () => {
  const prior = await callOp(ctx(), "time.start", {
    project: "time-test",
    at: "2026-04-20T08:00:00Z",
  });
  const next = await callOp(ctx(), "time.start", {
    project: "time-test",
    at: "2026-04-20T09:00:00Z",
  });
  await expect(
    callOp(ctx(), "time.stop", { id: prior.entry.id }),
  ).rejects.toThrow("timer changed");
  expect(await callOp(ctx(), "time.status", {})).toMatchObject({
    entry: { id: next.entry.id },
    serverNow: ctx().now.toISOString(),
  });
  const saved = await invokeOpWithEvents(ctx(), "time.stop", {
    id: next.entry.id,
  });
  expect(saved.data).toMatchObject({ id: next.entry.id });
  await callOp(ctx(), "history.revert", { id: saved.events?.[0] as string });
  await callOp(ctx(), "time.stop", { id: next.entry.id });
});

it("freezes lock dates, approved weeks and invoiced entries and restores decisions", async () => {
  const values = { project: "time-test", date: "2026-04-06", duration: 60 };
  const created = await invokeOpWithEvents(ctx(member), "time.add", values);
  const entry = created.data as { id: string };
  await callOp(ctx(ownerAgent), "time.settings_update", {
    lockedUntil: values.date,
  });
  for (const editor of [owner, ownerAgent, memberAgent]) {
    await expect(
      callOp(ctx(editor), "time.delete", { id: entry.id }),
    ).rejects.toThrow(/locked through 2026-04-06.*lock date/);
  }
  await callOp(ctx(), "time.settings_update", { lockedUntil: null });
  await callOp(ctx(member), "time.submit", { week: values.date });
  expect(
    await callOp(ctx(), "inbox.list", { includeAllKinds: true }),
  ).toContainEqual(
    expect.objectContaining({
      title: "Woche von Member freigeben",
      week: values.date,
    }),
  );
  const approved = await invokeOpWithEvents(ctx(ownerAgent), "time.approve", {
    actor: member.handle,
    week: values.date,
  });
  await expect(
    callOp(ctx(member), "time.update", {
      id: entry.id,
      description: "Updated",
    }),
  ).rejects.toThrow("week of 2026-04-06 is approved");
  await expect(
    callOp(ctx(ownerAgent), "time.update", {
      id: entry.id,
      start: "2026-04-07T04:00:00Z",
      end: "2026-04-07T05:00:00Z",
    }),
  ).rejects.toThrow("time.reopen");
  await callOp(ctx(), "history.revert", { id: approved.events?.[0] as string });
  await callOp(ctx(), "time.reject", {
    actor: member.handle,
    week: values.date,
    note: "Check billing",
  });
  expect(
    await callOp(ctx(member), "inbox.list", { includeAllKinds: true }),
  ).toContainEqual(expect.objectContaining({ weekNote: "Check billing" }));
  const invoiced = await invokeOpWithEvents(ctx(), "time.invoice", {
    ref: "INV-001",
    ids: [entry.id],
    revision: await revisionOf([entry.id]),
  });
  await expect(
    callOp(ctx(member), "time.split", {
      id: entry.id,
      at: "2026-04-05T22:30:00Z",
    }),
  ).rejects.toThrow("invoice INV-001");
  for (const editor of [owner, ownerAgent]) {
    await expect(
      callOp(ctx(editor), "time.delete", { id: entry.id }),
    ).rejects.toThrow("time.uninvoice");
  }
  await expect(
    callOp(ctx(), "history.revert", {
      id: created.events?.[0] as string,
    }),
  ).rejects.toThrow("time.uninvoice");
  await callOp(ctx(), "history.revert", { id: invoiced.events?.[0] as string });
  await callOp(ctx(member), "time.delete", { id: entry.id });
});

it("conserves rounded cents across midnight, DST and multiple tags", async () => {
  await callOp(ctx(), "time.settings_update", { roundingMinutes: 6 });
  const a = await callOp(ctx(), "time.add", {
    project: "time-test",
    start: "2026-03-28T23:59:00+01:00",
    end: "2026-03-29T04:00:00+02:00",
    tags: ["a", "b"],
  });
  expect(a).toMatchObject({
    seconds: 10860,
    roundedSeconds: 11160,
    amountCents: 37200,
  });
  const input = {
    from: "2026-03-28",
    to: "2026-03-29",
    groupBy: ["day", "tag"] as const,
  };
  const report = await callOp(ctx(), "time.report", {
    ...input,
    groupBy: [...input.groupBy],
  });
  expect(report.totals).toMatchObject({
    seconds: 10860,
    amountCents: 37200,
    entryCount: 1,
  });
  expect(report.rows.map((row) => row.seconds)).toEqual([60, 10800]);
  for (const row of report.rows) {
    expect(
      row.rows.reduce((sum, tag) => sum + Number(tag.amountCents), 0),
    ).toBe(row.amountCents);
  }
  expect(
    (
      await callOp(ctx(memberAgent), "time.report", {
        ...input,
        groupBy: [...input.groupBy],
      })
    ).totals,
  ).not.toHaveProperty("costCents");
  await callOp(ctx(), "time.settings_update", { roundingMinutes: 0 });
});

it("ignores overlaps under two minutes and flags duplicates, long days and a DST weekend without phantom gaps", async () => {
  const common = { project: "time-test", actor: owner.handle };
  await callOp(ctx(), "time.add", {
    ...common,
    start: "2026-03-29T04:00:00+02:00",
    end: "2026-03-29T04:01:00+02:00",
  });
  await callOp(ctx(), "time.add", {
    ...common,
    start: "2026-03-29T04:00:59+02:00",
    end: "2026-03-29T04:02:59+02:00",
  });
  await callOp(ctx(), "time.add", {
    ...common,
    start: "2026-03-29T04:00:59+02:00",
    end: "2026-03-29T04:02:59+02:00",
  });
  await callOp(ctx(), "time.add", {
    ...common,
    start: "2026-03-30T06:00:00+02:00",
    duration: "11h",
  });
  const input = { from: "2026-03-27", to: "2026-04-01", actor: owner.handle };
  await expect(callOp(ctx(member), "time.audit", input)).rejects.toThrow(
    "Only the workspace owner",
  );
  const { findings } = await callOp(ctx(ownerAgent), "time.audit", input);
  expect(findings).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ kind: "overlap", numbers: { seconds: 120 } }),
      expect.objectContaining({ kind: "duplicate" }),
      expect.objectContaining({ kind: "long_entry" }),
      expect.objectContaining({ kind: "long_day" }),
      expect.objectContaining({ kind: "weekend", date: "2026-03-29" }),
      expect.objectContaining({ kind: "late_change" }),
      expect.objectContaining({ kind: "missing_day", date: "2026-03-31" }),
      expect.objectContaining({ kind: "billable_without_description" }),
    ]),
  );
  expect(findings.filter(({ kind }) => kind === "overlap")).toEqual([
    expect.objectContaining({ numbers: { seconds: 120 } }),
  ]);
  expect(findings).not.toContainEqual(
    expect.objectContaining({ kind: "missing_day", date: "2026-03-27" }),
  );
});

it("exports Clockify columns and protects files containing rates", async () => {
  const values = {
    from: "2026-03-28",
    to: "2026-03-29",
    projects: ["time-test"],
  };
  const csv = await callOp(ctx(ownerAgent), "time.export", {
    ...values,
    kind: "detailed",
    format: "csv",
  });
  expect(csv.text?.split("\r\n")[0]).toBe(
    "Project,Client,Description,Task,User,Email,Tags,Billable,Start Date,Start Time,End Date,End Time,Duration (h),Duration (decimal),Billable Rate (EUR),Billable Amount (EUR),Task number,Invoice,Week state",
  );
  await expect(getFile(ctx(memberAgent), csv.fileId)).rejects.toThrow(
    "File not found",
  );
  await database.db
    .update(schema.actor)
    .set({ inviteEmail: "private-invite@example.test" })
    .where(eq(schema.actor.id, owner.id));
  const ownerCsv = await callOp(ctx(owner), "time.export", {
    ...values,
    kind: "detailed",
    format: "csv",
    showAmounts: false,
  });
  expect(ownerCsv.text).toContain("private-invite@example.test");
  const memberCsv = await callOp(ctx(member), "time.export", {
    ...values,
    kind: "detailed",
    format: "csv",
  });
  expect(memberCsv.text).not.toContain("Billable Rate");
  expect(memberCsv.text).not.toContain(",Email,");
  expect(memberCsv.text).not.toContain("private-invite@example.test");
  for (const [format, header] of [
    ["xlsx", "PK"],
    ["pdf", "%PDF"],
  ] as const) {
    const file = await callOp(ctx(), "time.export", {
      ...values,
      kind: "leistungsnachweis",
      format,
      ref: "RE-001",
    });
    expect(
      (await getFile(ctx(ownerAgent), file.fileId)).data
        .subarray(0, header.length)
        .toString(),
    ).toBe(header);
  }
  expect(
    (
      await callOp(ctx(), "time.export", {
        ...values,
        kind: "summary",
        format: "csv",
      })
    ).text,
  ).toContain("Gesamtsumme");
});

it("previews, imports, updates and atomically reverses Clockify batches", async () => {
  const people = [
    { id: "c-user", name: "Future User", email: "future@example.test" },
  ];
  const projects = [
    { id: "c-project", name: "Imported project", billable: true },
  ];
  const entries = [
    {
      id: "c-entry",
      actorId: "c-user",
      projectId: "c-project",
      description: "Testing",
      start: "2026-04-04T10:00:00Z",
      end: "2026-04-04T11:00:00Z",
      billable: true,
      rate: { amount: 15000, currency: "EUR" },
      tags: ["External milestone"],
    },
    {
      id: "c-stale",
      actorId: "c-user",
      projectId: "c-project",
      description: "",
      start: "2026-04-04T10:00:00Z",
      end: null,
      billable: true,
      tags: [],
    },
  ];
  const batch = {
    projects,
    people,
    entries,
    map: { projects: { "c-project": "time-test" } },
  };
  await expect(callOp(ctx(memberAgent), "time.import", batch)).rejects.toThrow(
    "workspace owner",
  );
  const plan = await callOp(ctx(ownerAgent), "time.import", {
    ...batch,
    dryRun: true,
  });
  expect(plan).toMatchObject({
    counts: { created: 1, staleRunning: 1 },
    eventId: null,
    plan: {
      people: [{ target: "future", action: "create" }],
      projects: [{ target: "time-test", action: "match" }],
    },
  });
  expect(
    (await callOp(ctx(), "actor.list", {})).some(
      (actor) => actor.handle === "future",
    ),
  ).toBe(false);
  const added = await callOp(ctx(), "time.import", batch);
  expect(added.counts.created).toBe(1);
  expect(await callOp(ctx(), "time.import", batch)).toMatchObject({
    eventId: null,
    counts: { unchanged: 1 },
  });
  const changed = await callOp(ctx(), "time.import", {
    ...batch,
    entries: [{ ...entries[0], description: "Testing again" }],
  });
  expect(changed.counts.updated).toBe(1);
  expect(
    (await callOp(ctx(), "time.list", { actor: "future" })).entries[0],
  ).toMatchObject({
    description: "Testing again",
    source: "import",
    rateCents: 15000,
    tags: ["External milestone"],
  });
  await callOp(ctx(), "time.import_revert", {
    events: [added.eventId as string, changed.eventId as string],
  });
  expect(
    (await callOp(ctx(), "actor.list", {})).some(
      (actor) => actor.handle === "future",
    ),
  ).toBe(false);

  await callOp(ctx(), "time.import", batch);
  const [signup] = await database.db
    .insert(schema.user)
    .values({
      id: "future-signup",
      name: "Future User",
      email: "Future@Example.test",
    })
    .returning();
  const invited = (await callOp(ctx(), "actor.list", {})).find(
    (actor) => actor.handle === "future",
  );
  expect(invited).toMatchObject({ signedIn: false });
  await expect(provisionActor(database.db, signup)).rejects.toThrow(
    "Verify your email",
  );
  expect(
    (await callOp(ctx(), "actor.list", {})).find(
      ({ handle }) => handle === "future",
    )?.signedIn,
  ).toBe(false);
  const [verified] = await database.db
    .update(schema.user)
    .set({ emailVerified: true })
    .where(eq(schema.user.id, signup.id))
    .returning();
  expect(await provisionActor(database.db, verified)).toMatchObject({
    id: invited?.id,
    userId: signup.id,
  });
});

it("audits owner exceptions, agent authorship, long running time and task state", async () => {
  const project = "audit-project";
  await callOp(ctx(), "project.create", {
    slug: project,
    name: "Audit project",
    tier: "firma",
    billable: true,
  });
  const task = await callOp(ctx(), "task.create", {
    title: "Short task audit",
    project,
    weight: "easy",
    assignee: member.handle,
  });
  const recorded = await callOp(
    ctx(memberAgent, "2026-03-16T19:00:00Z"),
    "time.add",
    {
      task: task.num,
      start: "2026-03-16T09:00:00+01:00",
      duration: "5h",
      description: "Agent-recorded review",
    },
  );
  await callOp(ctx(member, "2026-03-16T20:00:00Z"), "task.status", {
    id: task.num,
    status: "done",
  });
  await callOp(ctx(member, "2026-03-18T18:00:00Z"), "time.add", {
    task: task.num,
    start: "2026-03-17T09:00:00+01:00",
    duration: "90m",
    description: "Follow-up work",
  });
  await callOp(ctx(member, "2026-03-21T18:00:00Z"), "time.submit", {
    week: "2026-03-16",
  });
  await callOp(ctx(owner, "2026-03-22T18:00:00Z"), "time.approve", {
    actor: member.handle,
    week: "2026-03-16",
  });
  await callOp(ctx(owner, "2026-03-23T18:00:00Z"), "time.invoice", {
    ref: "AUDIT-42",
    ids: [recorded.id],
    revision: await revisionOf(
      [recorded.id],
      ctx(owner, "2026-03-23T18:00:00Z"),
    ),
  });
  // Simulate a historical edit made before all editors respected freezes.
  await database.db
    .update(schema.timeEntry)
    .set({
      description: "Corrected billing description",
      updatedAt: "2026-03-24T18:00:00Z",
    })
    .where(eq(schema.timeEntry.id, recorded.id));
  const whileDone = await callOp(ctx(), "time.audit", {
    from: "2026-03-16",
    to: "2026-03-18",
    actor: member.handle,
  });
  expect(whileDone.findings).toContainEqual(
    expect.objectContaining({
      kind: "after_done",
      tasks: [task.num],
      numbers: expect.objectContaining({ seconds: 5400 }),
    }),
  );
  await callOp(ctx(), "task.status", { id: task.num, status: "trash" });
  await callOp(ctx(), "project.archive", { slug: project });
  const timer = await callOp(ctx(member), "time.start", {
    project: "time-test",
    at: "2026-04-15T17:00:00Z",
  });
  const { findings } = await callOp(ctx(ownerAgent), "time.audit", {
    from: "2026-03-16",
    to: "2026-04-20",
    actor: member.handle,
  });
  expect(findings).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        kind: "changed_after_approval",
        entries: [recorded.id],
      }),
      expect.objectContaining({
        kind: "changed_after_invoice",
        entries: [recorded.id],
      }),
      expect.objectContaining({
        kind: "agent_written",
        entries: [recorded.id],
      }),
      expect.objectContaining({ kind: "trashed_task", tasks: [task.num] }),
      expect.objectContaining({ kind: "archived_project", tasks: [task.num] }),
      expect.objectContaining({
        kind: "task_over_weight",
        tasks: [task.num],
        numbers: { seconds: 23400, thresholdSeconds: 14400 },
      }),
      expect.objectContaining({ kind: "low_capacity", date: "2026-03-17" }),
      expect.objectContaining({
        kind: "long_timer",
        entries: [timer.entry.id],
      }),
    ]),
  );
  await callOp(ctx(), "time.delete", { id: timer.entry.id });
});

it("preserves descriptive manual entries when increasing a grid cell", async () => {
  const input = { actor: member.handle, project: "time-test" };
  const entry = await callOp(ctx(), "time.add", {
    ...input,
    start: "2026-04-09T08:00:00Z",
    duration: 60,
    description: "Original work",
    tags: ["keep"],
  });
  expect(
    await callOp(ctx(member), "time.set", {
      date: "2026-04-09",
      project: input.project,
      duration: 90,
    }),
  ).toMatchObject({ seconds: 5400 });
  const { entries } = await callOp(ctx(), "time.list", {
    ...input,
    from: "2026-04-09",
    to: "2026-04-09",
  });
  expect(entries).toHaveLength(1);
  expect(entries).toContainEqual(
    expect.objectContaining({
      id: entry.id,
      seconds: 5400,
      description: "Original work",
      tags: ["keep"],
    }),
  );
});

it("reports agent run wall time separately and keeps the billing currency attached to rates", async () => {
  const task = await callOp(ctx(), "task.create", {
    title: "Agent report",
    project: "time-test",
  });
  await database.db.insert(schema.agentRun).values({
    taskId: task.id,
    agentId: ownerAgent.id,
    executor: "claude",
    runner: "test",
    createdAt: "2026-03-20T08:00:00Z",
    endedAt: "2026-03-20T10:00:00Z",
    state: "succeeded",
    leaseUntil: "2026-03-20T10:00:00Z",
    deadline: "2026-03-20T10:00:00Z",
  });
  const result = await callOp(ctx(), "time.report", {
    from: "2026-03-20",
    to: "2026-03-20",
    groupBy: ["project", "task"],
    includeAgentRuns: true,
  });
  expect(result).toMatchObject({
    totals: { agentSeconds: 7200, seconds: 0, amountCents: 0, entryCount: 0 },
    agentRuns: {
      byTask: [{ task: { num: task.num }, agentSeconds: 7200 }],
      byProject: [{ project: { slug: "time-test" }, agentSeconds: 7200 }],
    },
  });
  await expect(
    callOp(ctx(), "time.settings_update", { currency: "USD" }),
  ).rejects.toThrow("frozen rate or invoice");
});

it("keep invoice totals, select exact lines, and undo submission across an invoice", async () => {
  const values = {
    project: "time-test",
    actor: member.handle,
    date: "2026-02-02",
    duration: 7,
  };
  await callOp(ctx(), "time.settings_update", {
    roundingMinutes: 6,
    companyName: "=SUM(1,2)",
  });
  const billed = await callOp(ctx(), "time.add", {
    ...values,
    description: "Exact selection test",
  });
  const extra = await callOp(ctx(), "time.add", {
    ...values,
    description: "Other invoice line",
  });
  await callOp(ctx(), "time.invoice", {
    ref: "FROZEN-01",
    ids: [billed.id],
    revision: await revisionOf([billed.id]),
  });
  await callOp(ctx(), "time.invoice", {
    ref: "FROZEN-02",
    ids: [extra.id],
    revision: await revisionOf([extra.id]),
  });
  const submitted = await invokeOpWithEvents(ctx(member), "time.submit", {
    week: values.date,
  });
  await callOp(ctx(member), "history.revert", {
    id: submitted.events?.[0] as string,
  });
  await callOp(ctx(), "time.settings_update", { roundingMinutes: 15 });
  const report = await callOp(ctx(), "time.report", {
    from: values.date,
    to: values.date,
    groupBy: ["project"],
    invoiced: true,
  });
  expect(report.totals).toMatchObject({
    seconds: 840,
    roundedSeconds: 1440,
    amountCents: 4800,
  });
  for (const filter of [{ invoiceRef: "FROZEN-01" }, { ids: [billed.id] }]) {
    const attachment = await callOp(ctx(), "time.export", {
      kind: "leistungsnachweis",
      format: "csv",
      ...filter,
    });
    expect(attachment.text).toContain("Exact selection test");
    expect(attachment.text).not.toContain("Other invoice line");
    expect(attachment.text).toContain("'=SUM(1,2)");
  }
  expect(
    (await callOp(ctx(member), "time.list", { invoiceRef: "FROZEN-01" }))
      .entries[0],
  ).not.toHaveProperty("invoiceAmountCents");
  await callOp(ctx(), "time.settings_update", {
    roundingMinutes: 0,
    companyName: null,
  });
});

it("extend and clear agent-entered manual time", async () => {
  await callOp(ctx(), "time.settings_update", { roundingMinutes: 6 });
  const cell = { date: "2026-02-10", project: "time-test" };
  const entry = await callOp(ctx(memberAgent), "time.add", {
    ...cell,
    duration: 7,
  });
  await callOp(ctx(member), "time.set", { ...cell, duration: 8 });
  const { entries } = await callOp(ctx(member), "time.list", {
    from: cell.date,
    to: cell.date,
  });
  expect(entries).toMatchObject([
    { id: entry.id, seconds: 480, roundedSeconds: 720 },
  ]);
  await callOp(ctx(member), "time.set", { ...cell, duration: 0 });
  expect(
    (await callOp(ctx(member), "time.list", { from: cell.date, to: cell.date }))
      .entries,
  ).toHaveLength(0);
  await callOp(ctx(), "time.settings_update", { roundingMinutes: 0 });
});

it("defaults time listing to the agent owner and requires permission to list everyone", async () => {
  const date = "2026-02-11";
  const placement = { date, project: "time-test", duration: 7 };
  await callOp(ctx(), "time.add", placement);
  const own = await callOp(ctx(memberAgent), "time.add", placement);
  const range = { from: date, to: date };
  const result = await callOp(ctx(memberAgent), "time.list", range);
  expect(result.entries.map(({ id }) => id)).toEqual([own.id]);
  await expect(
    callOp(ctx(memberAgent), "time.list", { ...range, actor: "*" }),
  ).rejects.toMatchObject({ code: "forbidden" });
  expect(
    (await callOp(ctx(ownerAgent), "time.list", { ...range, actor: "*" }))
      .entries,
  ).toHaveLength(2);
});

it("previews Clockify curation and retains Zack project billing settings", async () => {
  const batch = {
    people: [{ id: "shared", name: "Team" }],
    clients: [{ id: "unused", name: "Internal" }],
    projects: [
      {
        id: "office-planning-test",
        name: "Büroplanung",
        clientId: "unused",
        rate: { amount: 8000, currency: "USD" },
        billable: true,
      },
      {
        id: "matched-test",
        name: "Matched",
        billable: false,
        color: "#123456",
      },
    ],
    map: {
      clients: { unused: { skip: true as const } },
      projects: {
        "office-planning-test": { tier: "beratung" as const, client: null },
        "matched-test": "time-test",
      },
      people: { shared: { skip: true as const } },
      currencies: { USD: "EUR" },
    },
  };
  const result = await callOp(ctx(), "time.import", { ...batch, dryRun: true });
  expect(result.plan).toMatchObject({
    currencies: { USD: "EUR" },
    clients: [{ action: "skip" }],
    people: [
      {
        action: "skip",
        warnings: expect.arrayContaining(["Missing or invalid sign-in email."]),
      },
    ],
    projects: [
      { target: "bueroplanung", tier: "beratung", clientId: null },
      {
        target: "time-test",
        warnings: expect.arrayContaining([
          expect.stringContaining("keeps its Zack billable flag"),
        ]),
      },
    ],
  });
  expect(result.eventId).toBeNull();
});

it("rejects competing Clockify client rules and applies compatible rules once", async () => {
  const { id } = await callOp(ctx(), "client.create", {
    name: "Shared import owner",
  });
  await callOp(ctx(), "project.create", {
    slug: "clockify-shared-client",
    name: "Shared import target",
    tier: "beratung",
    client: id,
  });
  const a = {
    id: "shared-a",
    name: "First source",
    billable: false,
    clientId: "shared-client",
  };
  const b = {
    id: "shared-b",
    name: "Second source",
    billable: false,
    clientId: "shared-client",
  };
  const batch = {
    clients: [{ id: "shared-client", name: "Shared import owner" }],
    projects: [a, b],
    map: {
      projects: {
        "shared-a": { target: "clockify-shared-client", client: null },
        "shared-b": "clockify-shared-client",
      },
    },
  };
  for (const dryRun of [true, false]) {
    await expect(
      callOp(ctx(), "time.import", { ...batch, dryRun }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringMatching(
        /shared-a.*shared-b.*clockify-shared-client/,
      ),
    });
  }
  expect(
    await callOp(ctx(), "project.get", { slug: "clockify-shared-client" }),
  ).toMatchObject({
    clientId: id,
    externalRef: null,
  });
  const compatible = {
    ...batch,
    projects: [a, { ...b, clientId: null }],
    map: {
      projects: {
        "shared-a": "clockify-shared-client",
        "shared-b": "clockify-shared-client",
      },
    },
  };
  const run = await callOp(ctx(), "time.import", compatible);
  expect(run.plan.projects.map(({ clientId }) => clientId)).toEqual([id, id]);
  expect(run.eventId).toBeTruthy();
  expect((await callOp(ctx(), "time.import", compatible)).eventId).toBeNull();
  await callOp(ctx(), "time.import_revert", { events: [run.eventId ?? ""] });
  expect(
    await callOp(ctx(), "project.get", { slug: "clockify-shared-client" }),
  ).toMatchObject({ clientId: id, externalRef: null });
});

it("preserve frozen Clockify records and imported rates", async () => {
  const date = "2026-02-16";
  const project = "import-rates";
  await callOp(ctx(), "project.create", {
    slug: project,
    name: "Import rates",
    tier: "firma",
    hourlyRateCents: 8100,
  });
  const base = {
    people: [
      {
        id: "rate-person",
        name: "Rates Test",
        email: "rates-test@example.test",
      },
    ],
    projects: [{ id: "rate-project", name: "Import rates", billable: true }],
    map: { people: { "rate-person": member.handle } },
  };
  const work = {
    actorId: "rate-person",
    projectId: "rate-project",
    billable: true,
    description: "Before",
    tags: [],
  };
  const fallback = {
    ...work,
    id: "rate-fallback",
    start: `${date}T08:00:00Z`,
    end: `${date}T09:00:00Z`,
  };
  const approved = {
    ...work,
    id: "rate-approved",
    start: `${date}T09:00:00Z`,
    end: `${date}T10:00:00Z`,
  };
  const running = {
    ...work,
    id: "rate-running",
    start: "2026-04-20T08:00:00Z",
    end: null,
    rate: { amount: 5000, currency: "EUR" },
    cost: { amount: 2000, currency: "EUR" },
  };
  await callOp(ctx(), "time.import", {
    ...base,
    entries: [
      fallback,
      approved,
      running,
      {
        ...approved,
        id: "rate-moved",
        start: "2026-02-13T09:00:00Z",
        end: "2026-02-13T10:00:00Z",
      },
    ],
  });
  await callOp(ctx(), "project.update", {
    slug: project,
    hourlyRateCents: 9900,
  });
  expect(
    await callOp(ctx(), "time.stop", { actor: member.handle }),
  ).toMatchObject({ rateCents: 5000, costRateCents: 2000 });
  await callOp(ctx(), "time.import", {
    ...base,
    entries: [{ ...fallback, description: "Changed upstream" }],
  });
  const { entries } = await callOp(ctx(), "time.list", {
    actor: "*",
    project,
    from: date,
    to: date,
  });
  const invoiced = entries.find(
    (entry) => entry.description === "Changed upstream",
  );
  expect(invoiced?.rateCents).toBe(8100);
  await callOp(ctx(), "time.invoice", {
    ref: "LOCK-IMPORT",
    ids: [invoiced?.id as string],
    revision: await revisionOf([invoiced?.id as string]),
  });
  await callOp(ctx(member), "time.submit", { week: date });
  await callOp(ctx(), "time.approve", { actor: member.handle, week: date });
  for (const dryRun of [true, false]) {
    const result = await callOp(ctx(), "time.import", {
      ...base,
      dryRun,
      entries: [
        { ...fallback, description: "Do not replace" },
        { ...approved, description: "Also locked" },
        { ...approved, id: "rate-moved", description: "Destination locked" },
      ],
    });
    expect(result).toMatchObject({
      counts: { frozenConflict: 3, updated: 0 },
      eventId: null,
    });
    expect(result.conflicts.map(({ reason }) => reason)).toEqual(
      expect.arrayContaining([
        expect.stringContaining("LOCK-IMPORT"),
        expect.stringContaining("approved"),
      ]),
    );
  }
});

it("completes a task when its timer still needs a description", async () => {
  const task = await callOp(ctx(), "task.create", {
    title: "Complete with a timer",
    project: "time-test",
    assignee: member.handle,
  });
  await callOp(ctx(), "time.settings_update", { requireDescription: true });
  await callOp(ctx(member), "time.start", {
    task: task.num,
    at: "2026-04-20T09:00:00Z",
  });
  expect(
    await callOp(ctx(member), "task.status", { id: task.num, status: "done" }),
  ).toMatchObject({ status: "done" });
  expect(
    (await callOp(ctx(member), "time.list", { task: task.num })).entries[0],
  ).toMatchObject({ description: task.title, seconds: 10800 });
  await callOp(ctx(), "time.settings_update", { requireDescription: false });
});

it("totals every entry of an invoice independently of the entry cursor", async () => {
  const values = {
    project: "time-test",
    date: "2026-04-04",
    duration: "1h",
    description: "Billing pagination",
    billable: true,
  };
  const entry = await callOp(ctx(), "time.add", values);
  const [stored] = await database.db
    .select()
    .from(schema.timeEntry)
    .where(eq(schema.timeEntry.id, entry.id));
  const { id: _, ...fields } = stored;
  const copies = await database.db
    .insert(schema.timeEntry)
    .values(Array.from({ length: 201 }, () => fields))
    .returning({ id: schema.timeEntry.id });
  const ids = [entry.id, ...copies.map(({ id }) => id)];
  await callOp(ctx(), "time.invoice", {
    ref: "PAGED-INVOICE",
    ids,
    revision: await revisionOf(ids),
  });
  const first = await callOp(ctx(), "time.list", {
    invoiceRef: "PAGED-INVOICE",
    finishedOnly: true,
    limit: 200,
  });
  const rest = await callOp(ctx(), "time.list", {
    invoiceRef: "PAGED-INVOICE",
    finishedOnly: true,
    before: first.before ?? undefined,
  });
  expect(first.entries).toHaveLength(200);
  expect(rest.entries).toHaveLength(2);
  expect(await callOp(ctx(), "time.invoices", {})).toContainEqual(
    expect.objectContaining({ ref: "PAGED-INVOICE", amountCents: 202 * 12000 }),
  );
  await expect(callOp(ctx(member), "time.invoices", {})).rejects.toThrow(
    "workspace owner",
  );
});

it("copies week totals with required descriptions", async () => {
  const task = await callOp(ctx(), "task.create", {
    title: "Copy this task's time",
    project: "time-test",
  });
  const rows = [
    { date: "2026-01-05", task: task.num, duration: 30, expected: task.title },
    {
      date: "2026-01-06",
      project: "time-test",
      duration: 45,
      expected: "Time Test",
    },
    { date: "2026-01-07", duration: 60, expected: "Stundenzettel" },
  ];
  await callOp(ctx(), "time.settings_update", {
    requireDescription: true,
    requireProject: false,
  });
  try {
    for (const { expected: _, ...row } of rows)
      await callOp(ctx(), "time.add", { ...row, description: "Original work" });
    await callOp(ctx(), "time.copy_week", {
      from: "2026-01-05",
      to: "2026-01-12",
      withTime: true,
    });
    const { entries } = await callOp(ctx(), "time.list", {
      actor: owner.handle,
      from: "2026-01-12",
      to: "2026-01-18",
    });
    expect(
      entries.map(({ description, seconds }) => ({ description, seconds })),
    ).toEqual(
      rows.toReversed().map(({ expected, duration }) => ({
        description: expected,
        seconds: duration * 60,
      })),
    );
  } finally {
    await callOp(ctx(), "time.settings_update", {
      requireDescription: false,
      requireProject: true,
    });
  }
});

it("words week cards for whoever reads them, cards stored before too", async () => {
  // Submitted while everyone reads the German workspace: stored in German.
  await callOp(ctx(member), "time.add", {
    project: "time-test",
    date: "2026-03-30",
    duration: 30,
  });
  await callOp(ctx(member), "time.submit", { week: "2026-03-30" });
  const title = async (as: Parameters<typeof ctx>[0], kind: string) =>
    (await callOp(ctx(as), "inbox.list", { includeAllKinds: true })).find(
      (item) => item.kind === kind && item.week === "2026-03-30",
    )?.title;
  expect(await title(undefined, "time_submitted")).toBe(
    "Woche von Member freigeben",
  );
  // The owner chooses English afterwards: the same card reads English.
  await callOp(ctx(), "language.set", { language: "en" });
  try {
    expect(await title(undefined, "time_submitted")).toBe(
      "Approve Member’s week",
    );
  } finally {
    await callOp(ctx(), "language.set", { language: null });
  }
  await callOp(ctx(), "time.reject", {
    actor: member.handle,
    week: "2026-03-30",
    note: "Check billing",
  });
  expect(await title(member, "time_rejected")).toBe(
    "Woche vom 30. März 2026 abgelehnt",
  );
  await callOp(ctx(member), "language.set", { language: "en" });
  try {
    expect(await title(member, "time_rejected")).toBe(
      "Week of 30 Mar 2026 rejected",
    );
  } finally {
    await callOp(ctx(member), "language.set", { language: null });
  }
});
