import { afterAll, beforeAll, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  invokeOp,
  type OpContext,
  schema,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let agent: Actor;
function context(actor = owner, at = "2026-03-27T09:00:00Z"): OpContext {
  return { db: database.db, actor, via: "api", now: new Date(at) };
}
beforeAll(async () => {
  database = await createTestDb();
  [owner] = await database.db
    .insert(schema.actor)
    .values({ handle: "team", name: "Team", kind: "human", role: "owner" })
    .returning();
  [agent] = await database.db
    .insert(schema.actor)
    .values({
      handle: "helper",
      name: "Helper",
      kind: "agent",
      ownerId: owner.id,
    })
    .returning();
  await callOp(context(), "language.set", { language: "de", workspace: true });
}, 30_000);
afterAll(async () => {
  await database?.close();
});
/** A proposal's stored preview stays as main stored it, whatever the workspace reads. */
const readIn = (language: "en" | "de") =>
  callOp(context(), "language.set", { language, workspace: true });
const storedPreview = async (id: string) =>
  (
    await database.db.query.portfolioSuggestion.findFirst({
      where: (row, { eq }) => eq(row.id, id),
    })
  )?.preview;

it("validates states and keeps human text intact until its author approves a proposal", async () => {
  const operation = (name: string, input: unknown, author = owner) =>
    invokeOp(context(author), name, input);
  await expect(
    operation("asset.create", {
      kind: "produkt",
      title: "Viadukt",
      status: "automatisiert",
    }),
  ).rejects.toMatchObject({ code: "validation" });
  const product = (await operation("asset.create", {
    kind: "produkt",
    title: "Viadukt",
  })) as { id: string };
  await readIn("en");
  const proposal = (await operation(
    "asset.update",
    { id: product.id, title: "Viadukt Plus" },
    agent,
  )) as { suggestionId: string };
  expect(await storedPreview(proposal.suggestionId)).toBe(
    "Titel: Viadukt Plus",
  );
  await readIn("de");
  expect(await operation("asset.get", { id: product.id })).toMatchObject({
    title: "Viadukt",
    kind: "produkt",
    status: "aktiv",
  });
  expect(
    await callOp(context(), "inbox.list", { includeAllKinds: true }),
  ).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ portfolioSuggestionId: proposal.suggestionId }),
    ]),
  );
  await expect(
    operation("suggestion.apply", { id: proposal.suggestionId }, agent),
  ).rejects.toMatchObject({ code: "forbidden" });
  await operation("suggestion.apply", { id: proposal.suggestionId });
  expect(await operation("asset.get", { id: product.id })).toMatchObject({
    title: "Viadukt Plus",
    agentWritten: true,
  });
});

it("connects evidence, filters the wall, and reports a same-metric trend", async () => {
  const ctx = context();
  const product = await callOp(ctx, "asset.create", {
    kind: "produkt",
    title: "Lichtspur",
    tags: ["sync"],
  });
  const contact = await callOp(context(agent), "asset.create", {
    kind: "kontakt",
    title: "Nebelwerk",
    confidence: 5,
  });
  const lever = await callOp(ctx, "asset.create", {
    kind: "hebel",
    title: "Partnerbrief",
    status: "automatisiert",
  });
  const productRef = `asset:${product.id}`;
  expect(contact.agentWritten).toBe(true);
  await expect(
    callOp(context(agent), "asset.archive", { id: product.id }),
  ).rejects.toMatchObject({ code: "conflict" });
  await expect(
    callOp(ctx, "link.add", {
      from: productRef,
      to: `idea:${crypto.randomUUID()}`,
      label: "gehört zu",
    }),
  ).rejects.toMatchObject({ code: "validation" });
  const connection = await callOp(ctx, "link.add", {
    from: `asset:${contact.id}`,
    to: productRef,
    label: "öffnet die Tür",
  });
  await callOp(ctx, "link.add", {
    from: `asset:${lever.id}`,
    to: productRef,
    label: "verbreitet",
  });
  expect(
    (await callOp(ctx, "asset.map", { focus: productRef })).nodes,
  ).toHaveLength(3);
  const win = await callOp(ctx, "win.add", {
    sentence: "Erster Kunde bezahlt",
    kind: "zahlender-kunde",
    of: productRef,
    contactId: contact.id,
    pinned: true,
  });
  await callOp(ctx, "asset.metric", {
    id: product.id,
    label: "Kunden",
    value: 2,
    at: "2026-03-20",
  });
  await callOp(ctx, "asset.metric", {
    id: product.id,
    label: "Umsatz",
    value: 40,
    at: "2026-03-22",
  });
  await callOp(ctx, "asset.metric", {
    id: product.id,
    label: "Kunden",
    value: 3,
    at: "2026-03-27",
  });
  expect(
    await callOp(ctx, "asset.list", { tag: "sync", query: "licht" }),
  ).toEqual([expect.objectContaining({ id: product.id })]);
  expect(
    await callOp(ctx, "win.list", {
      kind: "zahlender-kunde",
      from: "2026-03-26",
      to: "2026-03-27",
      pinned: true,
    }),
  ).toEqual([expect.objectContaining({ id: win.id, contact: "Nebelwerk" })]);
  expect((await callOp(ctx, "asset.overview", {})).products).toContainEqual(
    expect.objectContaining({
      id: product.id,
      latest: expect.objectContaining({ value: 3 }),
      trend: 1,
    }),
  );
  expect(await callOp(ctx, "search", { query: "bezahlt" })).toMatchObject({
    wins: [expect.objectContaining({ id: win.id })],
  });
  await callOp(ctx, "link.remove", { id: connection.id });
  const [event] = await callOp(ctx, "history.list", {
    entity: "portfolio_link",
    entityId: connection.id,
    limit: 1,
  });
  await callOp(ctx, "history.revert", { id: event.id });
  expect(
    (await callOp(ctx, "asset.get", { id: product.id })).links,
  ).toContainEqual(expect.objectContaining({ id: connection.id }));
});

it("runs at Berlin wall time across DST, skips open work and keeps agent dispatch human-authorized", async () => {
  const friday = context(owner, "2026-03-27T09:00:00Z");
  await callOp(friday, "project.create", {
    slug: "newsletter",
    name: "Newsletter",
    tier: "firma",
  });
  const routine = (await invokeOp(friday, "routine.create", {
    title: "Wochenbrief vorbereiten",
    project: "newsletter",
    assignee: agent.handle,
    time: "02:30",
    weekdays: [7, 1],
  })) as { id: string };
  const morning = (at: string) => context(owner, at);
  const runs = () => invokeOp(friday, "routine.runs", { id: routine.id });
  await callOp(morning("2026-03-29T01:15:00Z"), "sweep", {});
  expect(await runs()).toEqual([]);
  await callOp(morning("2026-03-29T01:30:00Z"), "sweep", {});
  expect(await runs()).toMatchObject([
    { scheduledOn: "2026-03-29", taskStatus: "todo" },
  ]);
  expect(
    await callOp(context(agent), "task.list", { dispatchable: true }),
  ).toContainEqual(
    expect.objectContaining({ title: "Wochenbrief vorbereiten" }),
  );
  await callOp(morning("2026-03-30T00:31:00Z"), "sweep", {});
  await callOp(morning("2026-03-30T01:10:00Z"), "sweep", {});
  expect(await runs()).toMatchObject([
    { scheduledOn: "2026-03-30", skipped: "previous-open" },
    { scheduledOn: "2026-03-29" },
  ]);
  await invokeOp(morning("2026-03-30T01:10:00Z"), "routine.pause", {
    id: routine.id,
  });
  await callOp(morning("2026-04-05T00:31:00Z"), "sweep", {});
  expect(await runs()).toHaveLength(2);
});

it("takes a person's routine text at any length, as their tasks, and keeps an agent's short", async () => {
  const ctx = context();
  await callOp(ctx, "project.create", {
    slug: "lichtbuch",
    name: "Lichtbuch",
    tier: "firma",
  });
  const title = Array(25).fill("Rückruf").join(" ");
  const body = "Ablauf".repeat(250);
  const routine = (await invokeOp(ctx, "routine.create", {
    title,
    body,
    project: "lichtbuch",
    assignee: owner.handle,
    time: "09:00",
    weekdays: [1, 2, 3, 4, 5],
  })) as { id: string };
  const run = (await invokeOp(ctx, "routine.run", { id: routine.id })) as {
    task: number;
  };
  const task = await callOp(ctx, "task.get", { id: run.task });
  expect([
    Array.from(task.title).length,
    Array.from(task.body ?? "").length,
  ]).toEqual([199, 1500]);
  await expect(
    invokeOp(context(agent), "routine.create", {
      title,
      project: "lichtbuch",
      assignee: agent.handle,
      time: "09:00",
      weekdays: [1],
    }),
  ).rejects.toThrow(/Title is too long: 199\/120/);
});

it("keeps project connections and wins attached across project renames and reverts", async () => {
  const ctx = context();
  const project = await callOp(ctx, "project.create", {
    slug: "pfeiler",
    name: "Pfeiler",
    tier: "firma",
  });
  const product = await callOp(ctx, "asset.create", {
    kind: "produkt",
    title: "Kalendersteg",
    project: project.slug,
  });
  const of = `asset:${product.id}`;
  await callOp(ctx, "link.add", {
    from: of,
    to: "project:pfeiler",
    label: "gehört zu",
  });
  await callOp(ctx, "win.add", {
    sentence: "Erste Übergabe",
    of: "project:pfeiler",
  });
  await callOp(ctx, "project.update", {
    slug: "pfeiler",
    newSlug: "pfeiler-neu",
  });
  expect((await callOp(ctx, "asset.get", { id: product.id })).links[0].to).toBe(
    "project:pfeiler-neu",
  );
  expect(
    await callOp(ctx, "win.list", { of: "project:pfeiler-neu" }),
  ).toHaveLength(1);
  const [event] = await callOp(ctx, "history.list", {
    entity: "project",
    entityId: project.id,
    limit: 1,
  });
  await callOp(ctx, "history.revert", { id: event.id });
  expect((await callOp(ctx, "asset.get", { id: product.id })).links[0].to).toBe(
    "project:pfeiler",
  );
  expect(await callOp(ctx, "win.list", { of: "project:pfeiler" })).toHaveLength(
    1,
  );
});

it("uses the first occurrence across the autumn clock change and repeats every two weeks", async () => {
  const saturday = context(owner, "2026-10-24T10:00:00Z");
  const project = await callOp(saturday, "project.create", {
    slug: "wochensteg",
    name: "Wochensteg",
    tier: "firma",
  });
  const routine = await callOp(saturday, "routine.create", {
    title: "Bericht abgleichen",
    project: project.slug,
    assignee: agent.handle,
    time: "02:30",
    weekdays: [7],
    everyWeeks: 2,
  });
  const first = context(owner, "2026-10-25T00:31:00Z");
  await Promise.all([callOp(first, "sweep", {}), callOp(first, "sweep", {})]);
  await callOp(context(owner, "2026-10-25T01:31:00Z"), "sweep", {});
  const runs = () => callOp(first, "routine.runs", { id: routine.id });
  const [run] = await runs();
  expect(await runs()).toHaveLength(1);
  expect(run).toMatchObject({ scheduledOn: "2026-10-25", taskStatus: "todo" });
  const task = run.task ?? 0;
  await callOp(context(agent, "2026-10-25T01:32:00Z"), "run.start", {
    task,
    project: project.slug,
    executor: "claude",
    runner: "test",
  });
  await callOp(context(owner, "2026-11-01T04:00:00Z"), "sweep", {});
  expect(await runs()).toHaveLength(1);
  await callOp(context(owner, "2026-11-08T01:31:00Z"), "sweep", {});
  expect((await runs())[0]).toMatchObject({
    scheduledOn: "2026-11-08",
    skipped: "previous-open",
  });
});

it("keeps an agent routine in the draft workflow and audits its manual run", async () => {
  const ctx = context(agent);
  const project = await callOp(context(), "project.create", {
    slug: "probeplan",
    name: "Probeplan",
    tier: "firma",
  });
  const routine = await callOp(ctx, "routine.create", {
    title: "Versand vorbereiten",
    body: "Die Abfolge im Projekt notieren.",
    project: project.slug,
    assignee: agent.handle,
    time: "09:00",
  });
  const run = await callOp(context(), "routine.run", { id: routine.id });
  expect(
    await callOp(context(), "routine.runs", { id: routine.id }),
  ).toMatchObject([{ taskStatus: "draft", scheduledOn: null }]);
  expect(
    await callOp(context(), "task.get", { id: "task" in run ? run.task : 0 }),
  ).toMatchObject({ routine: { id: routine.id } });
  const [event] = await callOp(context(), "history.list", {
    entity: "task",
    entityId: run.taskId ?? undefined,
    limit: 1,
  });
  await callOp(context(), "history.revert", { id: event.id });
  expect(await callOp(context(), "routine.runs", { id: routine.id })).toEqual(
    [],
  );
  const rerun = await callOp(context(), "routine.run", { id: routine.id });
  const task = "task" in rerun ? rerun.task : 0;
  await callOp(context(), "task.approve", { id: task });
  await expect(
    callOp(ctx, "run.start", {
      task,
      project: project.slug,
      executor: "claude",
      runner: "test",
    }),
  ).rejects.toThrow("A human must write instructions");
});

it("keeps an unchanged agent template field inferred when a form submits both fields", async () => {
  const before = context(owner, "2026-03-27T06:00:00Z");
  const project = await callOp(before, "project.create", {
    slug: "textquelle",
    name: "Textquelle",
    tier: "firma",
  });
  const inferred = await callOp({ ...before, actor: agent }, "routine.create", {
    title: "Bericht vorlegen",
    body: "Die Belege sammeln.",
    project: project.slug,
    assignee: agent.handle,
    time: "09:00",
  });
  await callOp(before, "routine.update", {
    id: inferred.id,
    title: "Bericht prüfen",
    body: inferred.body,
  });
  const due = context(owner, "2026-03-27T08:01:00Z");
  await callOp(due, "sweep", {});
  const [run] = await callOp(due, "routine.runs", { id: inferred.id });
  expect(run.taskStatus).toBe("draft");
  await callOp(due, "task.reject", { id: run.task ?? 0 });
  await callOp(due, "routine.update", {
    id: inferred.id,
    body: "Die Summen mit dem Kassenbuch vergleichen.",
  });
  const next = context(owner, "2026-03-28T08:01:00Z");
  await callOp(next, "sweep", {});
  const [second] = await callOp(next, "routine.runs", { id: inferred.id });
  expect(second.taskStatus).toBe("todo");
  const started = await callOp({ ...next, actor: agent }, "run.start", {
    task: second.task ?? 0,
    project: project.slug,
    executor: "claude",
    runner: "test",
  });
  expect(started.instructions).toMatchObject({
    title: "Bericht prüfen",
    body: "Die Summen mit dem Kassenbuch vergleichen.",
  });
});

it("applies only the changed fields from a routine suggestion", async () => {
  const ctx = context();
  const project = await callOp(ctx, "project.create", {
    slug: "vorschlagsprobe",
    name: "Vorschlagsprobe",
    tier: "firma",
  });
  const routine = await callOp(ctx, "routine.create", {
    title: "Notiz ablegen",
    body: "Die alte Ablage verwenden.",
    project: project.slug,
    assignee: agent.handle,
    time: "09:00",
  });
  await readIn("en");
  const proposal = await callOp(context(agent), "routine.update", {
    id: routine.id,
    title: "Notiz prüfen",
    body: routine.body,
    project: project.slug,
    assignee: agent.handle,
  });
  expect(proposal).toHaveProperty("suggestionId");
  expect(
    await storedPreview(
      "suggestionId" in proposal ? proposal.suggestionId : "",
    ),
  ).toBe("Titel: Notiz prüfen");
  await readIn("de");
  await callOp(ctx, "routine.update", {
    id: routine.id,
    body: "Die neue Ablage verwenden.",
  });
  await callOp(ctx, "suggestion.apply", {
    id: "suggestionId" in proposal ? proposal.suggestionId : "",
  });
  expect(await callOp(ctx, "routine.list", {})).toContainEqual(
    expect.objectContaining({
      id: routine.id,
      title: "Notiz prüfen",
      body: "Die neue Ablage verwenden.",
    }),
  );
});

it.each(["created", "skipped"])(
  "keeps a %s scheduled slot consumed after undo",
  async (outcome) => {
    const before = context(owner, "2026-03-26T06:00:00Z");
    const project = await callOp(before, "project.create", {
      slug: `lauf-${outcome}`,
      name: `Laufprobe ${outcome}`,
      tier: "firma",
    });
    const routine = await callOp(before, "routine.create", {
      title: "Laufbericht sammeln",
      project: project.slug,
      assignee: owner.handle,
      time: "09:00",
    });
    const manual =
      outcome === "skipped"
        ? await callOp(before, "routine.run", { id: routine.id })
        : null;
    const due = context(owner, "2026-03-26T08:01:00Z");
    await callOp(due, "sweep", {});
    const [run] = await callOp(due, "routine.runs", { id: routine.id });
    expect(run.scheduledOn).toBe("2026-03-26");
    expect(run.skipped).toBe(outcome === "skipped" ? "previous-open" : null);
    const events = await callOp(
      due,
      "history.list",
      run.task
        ? { task: run.task }
        : {
            entity: "routine_run",
            entityId: run.id,
          },
    );
    const event = events.find(({ op }) => op === "routine.run");
    expect(event).toBeDefined();
    await callOp(due, "history.revert", { id: event?.id ?? "" });
    if (manual && "task" in manual && typeof manual.task === "number")
      await callOp(due, "task.status", { id: manual.task, status: "done" });
    await callOp(due, "sweep", {});
    const occurrences = (
      await callOp(due, "routine.runs", { id: routine.id })
    ).filter(({ scheduledOn }) => scheduledOn === "2026-03-26");
    expect(occurrences).toEqual([
      expect.objectContaining({ id: run.id, task: null, skipped: "reverted" }),
    ]);
    const next = context(owner, "2026-03-27T08:01:00Z");
    await callOp(next, "sweep", {});
    expect(
      (await callOp(next, "routine.runs", { id: routine.id }))[0],
    ).toMatchObject({
      scheduledOn: "2026-03-27",
      taskStatus: "todo",
    });
  },
);

it.each(["link", "win"])(
  "moves a %s added after a project rename back on revert",
  async (kind) => {
    const ctx = context();
    const project = await callOp(ctx, "project.create", {
      slug: `original-${kind}`,
      name: `Projektprobe ${kind}`,
      tier: "firma",
    });
    const renamed = `umbenannt-${kind}`;
    const ref = `project:${renamed}`;
    await callOp(ctx, "project.update", {
      slug: project.slug,
      newSlug: renamed,
    });
    const [event] = await callOp(ctx, "history.list", {
      entity: "project",
      entityId: project.id,
      limit: 1,
    });
    if (kind === "link") {
      const asset = await callOp(ctx, "asset.create", {
        kind: "produkt",
        title: "Testbaustein",
      });
      await callOp(ctx, "link.add", {
        from: `asset:${asset.id}`,
        to: ref,
        label: "gehört zu",
      });
    } else {
      await callOp(ctx, "win.add", {
        of: ref,
        sentence: "Der Baustein wurde veröffentlicht.",
      });
    }
    await callOp(ctx, "history.revert", { id: event.id });
    const restored = `project:${project.slug}`;
    if (kind === "link") {
      expect(
        (await callOp(ctx, "asset.map", { focus: restored })).edges,
      ).toHaveLength(1);
      expect(await callOp(ctx, "link.list", { of: ref })).toHaveLength(0);
    } else {
      expect(await callOp(ctx, "win.list", { of: restored })).toHaveLength(1);
      expect(await callOp(ctx, "win.list", { of: ref })).toHaveLength(0);
    }
    const [undo] = await callOp(ctx, "history.list", {
      entity: "project",
      entityId: project.id,
      limit: 1,
    });
    await callOp(ctx, "history.revert", { id: undo.id });
    if (kind === "link")
      expect(
        (await callOp(ctx, "asset.map", { focus: ref })).edges,
      ).toHaveLength(1);
    else expect(await callOp(ctx, "win.list", { of: ref })).toHaveLength(1);
  },
);

it("shows every proposed asset value in the inbox before approval", async () => {
  const ctx = context();
  const project = await callOp(ctx, "project.create", {
    slug: "vorschauplan",
    name: "Vorschauplan",
    tier: "firma",
  });
  const asset = await callOp(ctx, "asset.create", {
    kind: "produkt",
    title: "Altname",
  });
  const proposal = await callOp(context(agent), "asset.update", {
    id: asset.id,
    title: "Neuname",
    project: project.slug,
    status: "geparkt",
    value: 5,
  });
  const id = "suggestionId" in proposal ? proposal.suggestionId : "";
  const card = (
    await callOp(ctx, "inbox.list", { includeAllKinds: true })
  ).find((item) => item.portfolioSuggestionId === id);
  for (const change of [
    "Titel: Neuname",
    "Projekt: vorschauplan",
    "Zustand: geparkt",
    "Wert: 5",
  ])
    expect(card?.portfolioPreview).toContain(change);
  await callOp(ctx, "suggestion.apply", { id });
  expect(await callOp(ctx, "asset.get", { id: asset.id })).toMatchObject({
    title: "Neuname",
    project: { slug: "vorschauplan" },
    status: "geparkt",
    value: 5,
  });
});

it("includes idea nodes and connects to them from the idea pipeline", async () => {
  const ctx = context();
  const { id } = await callOp(ctx, "idea.create", { title: "Versandfenster" });
  const contact = await callOp(ctx, "asset.create", {
    kind: "kontakt",
    title: "Lamio Blattrand",
  });
  const edge = await callOp(ctx, "link.add", {
    from: `asset:${contact.id}`,
    to: `idea:${id}`,
    label: "hilft bei",
  });
  const graph = await callOp(ctx, "asset.map", { focus: `idea:${id}` });
  expect(graph.nodes).toContainEqual(
    expect.objectContaining({
      id: `idea:${id}`,
      kind: "idea",
      title: "Versandfenster",
      status: "funke",
    }),
  );
  expect(graph.edges).toEqual([edge]);
});
