import { and, eq } from "drizzle-orm";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { AiExtractor } from "../src/ai/index.ts";
import { assemblePrompt, systemPrompt } from "../src/ai/prompt.ts";
import { FakeAiProvider, textReply } from "../src/ai/provider.ts";
import { dataRule } from "../src/ai/run.ts";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type ExtractionInput,
  FakeExtractor,
  type OpContext,
  resumeSources,
  schema,
} from "../src/index.ts";
import { draftLimit } from "../src/ops/tasks.ts";
import { testModels } from "./ai-models.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let uploader: Actor;
let mara: Actor;
let project: typeof schema.project.$inferSelect;
const now = new Date();
const occurredAt = "2026-11-29T10:00:00Z";
const evidence = "Bitte das Angebot prüfen.";
const sourceTitle = "Vertriebsrunde";
const draftTitle = (index: number) => `Angebot zu Paket ${index} prüfen`;

beforeAll(async () => {
  database = await createTestDb();
  [uploader, mara] = await database.db
    .insert(schema.actor)
    .values([
      { kind: "human", role: "owner", name: "Toni", handle: "toni" },
      { kind: "human", name: "Mara", handle: "mara" },
      { kind: "agent", name: "Test-Agent", handle: "test-agent" },
    ])
    .returning();
  [project] = await database.db
    .insert(schema.project)
    .values({
      slug: "produkt",
      name: "Produkt",
      tier: "produkt",
      focus: "sales",
      statusText: "Alter Status.",
    })
    .returning();
  await callOp(context(), "language.set", { language: "de", workspace: true });
}, 30_000);
afterAll(async () => database?.close());

function context(overrides?: Partial<OpContext>): OpContext {
  return { db: database.db, actor: uploader, via: "api", now, ...overrides };
}

async function ingest(
  extractor: FakeExtractor,
  text: string,
  extra?: { project?: string; instruction?: string; occurredAt?: string },
) {
  const jobs: Promise<void>[] = [];
  const source = await callOp(
    context({ extractor, background: (job) => jobs.push(job) }),
    "source.ingest",
    {
      kind: "transcript",
      title: sourceTitle,
      text,
      ...extra,
    },
  );
  expect(source.status).toBe("processing");
  await Promise.all(jobs);
  return callOp(context(), "source.get", { id: source.id, text: true });
}

it("validates normalized quotes, references, confidence, and the uploader's inbox", async () => {
  const open = await callOp(context(), "task.create", {
    title: "Budget beschließen",
  });
  const done = await callOp(context(), "task.create", {
    title: "Kunde anrufen",
  });
  await callOp(context(), "task.status", { id: done.num, status: "done" });
  const extractor = new FakeExtractor({
    tasks: [
      ...Array.from({ length: 9 }, (_, index) => ({
        title: draftTitle(index),
        evidence,
        confidence: index / 10,
      })),
      {
        title: draftTitle(8),
        evidence,
        confidence: 1,
        assignee: "mara",
        project: "produkt",
        duplicateOf: open.num,
      },
      {
        title: draftTitle(7),
        evidence,
        confidence: 1,
        assignee: "unbekannt",
        project: "unbekannt",
        side: "sales",
        duplicateOf: done.num,
      },
      {
        title: draftTitle(6),
        evidence,
        confidence: 1,
        assignee: "mara",
        assigneeAmbiguous: true,
        duplicateOf: "unknown",
      },
      {
        title: draftTitle(5),
        evidence,
        confidence: 1,
        assignee: "test-agent",
        weight: "hard",
      },
      {
        title: "Erfundene Aufgabe",
        evidence: "Das stand hier nie",
        confidence: 1,
      },
      { title: "Kunde anrufen", evidence, confidence: 1 },
      { title: "Budget beschließen", evidence, confidence: 1 },
    ],
    timeline: [
      {
        title: "Angebot besprochen",
        kind: "meeting",
        project: "produkt",
        evidence,
      },
    ],
    projectStatuses: [
      { project: "produkt", text: "Angebotsprüfung läuft.", evidence },
      { project: "unbekannt", text: "Ignorieren.", evidence },
    ],
  });
  const extract = vi.spyOn(extractor, "extract");
  const source = await ingest(extractor, "BITTE DAS  ANGEBOT\nPRÜFEN.", {
    project: "produkt",
    occurredAt,
    instruction: "Mach daraus eine Aufgabe für Mara",
  });
  expect(source.status).toBe("ready");
  expect(extract).toHaveBeenCalledOnce();
  expect(extract.mock.calls[0][0]).toMatchObject({
    uploader: "toni",
    meetingDate: occurredAt,
    instruction: "Mach daraus eine Aufgabe für Mara",
    project: "produkt",
    projects: [
      {
        slug: "produkt",
        name: "Produkt",
        tier: "produkt",
        focus: "sales",
        statusText: "Alter Status.",
      },
    ],
    recentDoneTasks: [{ num: done.num, title: done.title }],
    openTasks: expect.arrayContaining([{ num: open.num, title: open.title }]),
    actors: expect.arrayContaining([
      { handle: "mara", name: "Mara", kind: "human" },
      { handle: "test-agent", name: "Test-Agent", kind: "agent" },
    ]),
  });

  const db = database.db;
  const drafts = await db
    .select()
    .from(schema.task)
    .where(eq(schema.task.sourceId, source.id));
  expect(drafts).toHaveLength(7);
  expect(
    drafts.every(
      (task) => task.creatorId === uploader.id && task.status === "draft",
    ),
  ).toBe(true);
  expect(drafts.map((task) => task.title).sort()).toEqual(
    Array.from({ length: 7 }, (_, index) => draftTitle(index + 2)),
  );
  const assigned = drafts.find((task) => task.title === draftTitle(8));
  expect(assigned).toMatchObject({
    projectId: project.id,
    assigneeId: mara.id,
  });
  expect(drafts.find((task) => task.title === draftTitle(7))).toMatchObject({
    projectId: null,
    assigneeId: null,
    side: null,
  });
  expect(
    drafts.find((task) => task.title === draftTitle(6))?.assigneeId,
  ).toBeNull();
  expect(
    drafts.find((task) => task.title === draftTitle(5))?.assigneeId,
  ).toBeNull();
  expect(source.meta).toMatchObject({
    duplicates: { [String(assigned?.num)]: open.num },
    furtherMentions: expect.stringContaining(draftTitle(0)),
    projectStatusSuggestions: [
      { project: "produkt", text: "Angebotsprüfung läuft.", evidence },
    ],
  });
  expect(Object.keys(source.meta?.duplicates ?? {})).toHaveLength(1);
  expect(
    await callOp(context(), "project.get", { slug: "produkt" }),
  ).toMatchObject({ statusText: "Alter Status." });
  const entries = await db
    .select()
    .from(schema.timelineEntry)
    .where(eq(schema.timelineEntry.sourceId, source.id));
  expect(entries).toMatchObject([
    { title: "Angebot besprochen", projectId: project.id },
  ]);
  expect(new Date(entries[0].at).toISOString()).toBe(
    new Date(occurredAt).toISOString(),
  );
  for (const draft of drafts) {
    const comments = await db
      .select({
        author: schema.actor.name,
        body: schema.comment.body,
        kind: schema.comment.kind,
      })
      .from(schema.comment)
      .innerJoin(schema.actor, eq(schema.actor.id, schema.comment.authorId))
      .where(eq(schema.comment.taskId, draft.id));
    expect(comments).toEqual([
      { author: "Zack KI", body: evidence, kind: "comment" },
    ]);
    expect(
      await db
        .select()
        .from(schema.inboxItem)
        .where(eq(schema.inboxItem.taskId, draft.id)),
    ).toMatchObject([{ actorId: uploader.id, kind: "draft" }]);
  }
});

it("adds an unlinked timeline entry when extraction finds no tasks or projects", async () => {
  const source = await ingest(
    new FakeExtractor({ tasks: [], timeline: [] }),
    "Keine Beschlüsse.",
  );
  expect(source.status).toBe("ready");
  expect(await callOp(context(), "timeline.list", {})).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        sourceId: source.id,
        project: null,
        title: sourceTitle,
      }),
    ]),
  );
});

it("overlaps long transcripts and merges repeated drafts", async () => {
  const boundary = "Überlappende Stelle für den Test.";
  const text = `${"a".repeat(59_000)}${boundary}${"b".repeat(141_000)}`;
  const extractor = new FakeExtractor({
    tasks: [{ title: "Überlappung prüfen", evidence: boundary }],
    timeline: [],
  });
  const extract = vi
    .spyOn(extractor, "extract")
    .mockImplementation(async (input) => ({
      tasks: input.source.text.includes(boundary)
        ? [{ title: "Überlappung prüfen", evidence: boundary }]
        : [],
      timeline: [],
    }));
  const source = await ingest(extractor, text);
  expect(source.status).toBe("ready");
  expect(extract).toHaveBeenCalledTimes(4);
  expect(
    extract.mock.calls.filter(([input]) =>
      input.source.text.includes(boundary),
    ),
  ).toHaveLength(2);
  expect(
    await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.sourceId, source.id)),
  ).toHaveLength(1);
});

it("keeps a failed transcript and retries with the original uploader", async () => {
  const broken = new FakeExtractor({ tasks: [], timeline: [] });
  vi.spyOn(broken, "extract").mockRejectedValueOnce(
    new Error("provider details"),
  );
  const source = await ingest(broken, evidence);
  expect(source).toMatchObject({
    status: "failed",
    error: "KI-Auswertung fehlgeschlagen. Bitte erneut versuchen.",
    text: evidence,
  });
  await expect(
    callOp(context({ actor: mara }), "source.retry", { id: source.id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  const jobs: Promise<void>[] = [];
  await expect(
    callOp(
      context({
        extractor: new FakeExtractor({ tasks: [], timeline: [] }),
        background: (job) => jobs.push(job),
      }),
      "source.retry",
      { id: source.id },
    ),
  ).resolves.toMatchObject({ status: "processing" });
  await Promise.all(jobs);
  expect(
    await callOp(context(), "source.get", { id: source.id, text: true }),
  ).toMatchObject({ status: "ready", error: null, text: evidence });
});

it("resumes only stale processing sources and finalizes each once", async () => {
  const [stale, recent] = await database.db
    .insert(schema.source)
    .values([
      {
        kind: "manual",
        createdBy: uploader.id,
        createdAt: new Date(Date.now() - 70_000).toISOString(),
        occurredAt,
        title: "Alt",
        text: evidence,
      },
      {
        kind: "manual",
        createdBy: uploader.id,
        occurredAt,
        title: "Neu",
        text: evidence,
      },
    ])
    .returning();
  const extractor = new FakeExtractor({
    tasks: [{ title: "Wiederaufnahme prüfen", evidence }],
    timeline: [],
  });
  await Promise.all([
    resumeSources({ db: database.db, extractor }),
    resumeSources({ db: database.db, extractor }),
  ]);
  expect(await callOp(context(), "source.get", { id: stale.id })).toMatchObject(
    { status: "ready" },
  );
  expect(
    await callOp(context(), "source.get", { id: recent.id }),
  ).toMatchObject({ status: "processing" });
  expect(
    await database.db
      .select()
      .from(schema.task)
      .where(eq(schema.task.sourceId, stale.id)),
  ).toHaveLength(1);
  expect(
    await database.db
      .select()
      .from(schema.timelineEntry)
      .where(eq(schema.timelineEntry.sourceId, stale.id)),
  ).toHaveLength(1);
});

function sampleInput(): ExtractionInput {
  return {
    source: {
      id: "sample",
      createdAt: occurredAt,
      occurredAt,
      kind: "slack",
      title: sourceTitle,
      voiceFileId: null,
      text: evidence,
      projectId: null,
      meta: { private: "excluded" },
      createdBy: "sample",
      status: "processing",
      error: null,
      handedOffAt: null,
    },
    instruction: "Für Mara bitte",
    uploader: "toni",
    meetingDate: occurredAt,
    actors: [],
    projects: [],
    openTasks: [{ num: 23, title: "Offen" }],
    recentDoneTasks: [{ num: 25, title: "Erledigt" }],
  };
}

it("sends fixed instructions with the data rule and the source as data", async () => {
  const input = sampleInput();
  const prompt = assemblePrompt(input, evidence);
  expect(prompt).toMatchObject({
    job: "source.extract",
    instructions: systemPrompt,
  });
  expect(systemPrompt).not.toContain(evidence);
  expect(JSON.stringify(prompt.data)).not.toContain("excluded");
  expect(prompt.data).toMatchObject({
    uploader: input.uploader,
    instruction: input.instruction,
    sourceText: evidence,
    meetingDate: occurredAt,
    openTasks: input.openTasks,
    recentDoneTasks: input.recentDoneTasks,
  });
});

it("extracts on the balanced tier with the output schema and retries a validation failure once", async () => {
  const answers = [
    { tasks: [{ title: "Unbelegt" }] },
    { tasks: [{ title: "Angebot prüfen", evidence }], timeline: [] },
  ];
  const provider = new FakeAiProvider(testModels, (params) =>
    textReply(JSON.stringify(answers.shift()), params.model),
  );
  const extractor = new AiExtractor({ db: database.db, provider });
  expect(await extractor.extract(sampleInput())).toMatchObject({
    tasks: [{ title: "Angebot prüfen", evidence }],
  });
  const [first, second] = provider.calls;
  expect(provider.calls).toHaveLength(2);
  expect(first).toMatchObject({
    model: "claude-sonnet-5-5",
    max_tokens: 8000,
    output_config: { effort: "low", format: { type: "json_schema" } },
    system: [{ cache_control: { type: "ephemeral" } }],
  });
  const system = JSON.stringify(first.system);
  expect(system).toContain(dataRule.slice(0, 60));
  expect(String(first.messages[0].content)).toMatch(/^<data>\n\{/u);
  expect(String(second.messages[0].content)).toContain("failed validation");
});

it("drops a body that breaks the length rule instead of the whole answer", async () => {
  const long = "Erster Satz. Zweiter Satz. Dritter Satz.";
  const dated = "Release am 15. Dezember. Version 2.3 geht dann live.";
  const provider = new FakeAiProvider(testModels, (params) =>
    textReply(
      JSON.stringify({
        tasks: [
          { title: "Angebot prüfen", body: long, evidence },
          { title: "Release vorbereiten", body: dated, evidence },
        ],
        timeline: [],
      }),
      params.model,
    ),
  );
  const extractor = new AiExtractor({ db: database.db, provider });
  const result = await extractor.extract(sampleInput());
  expect(provider.calls).toHaveLength(1);
  expect(result.tasks.map((task) => task.body)).toEqual([null, dated]);
});

it("blocks reverting the completion of a source after its outputs were published", async () => {
  const source = await ingest(
    new FakeExtractor({ tasks: [], timeline: [] }),
    evidence,
  );
  const history = await callOp(context(), "history.list", {
    entity: "source",
    entityId: source.id,
  });
  const completion = history.find(({ after }) => after?.status === "ready");
  await expect(
    callOp(context(), "history.revert", { id: completion?.id ?? "" }),
  ).rejects.toMatchObject({
    code: "conflict",
    message: expect.stringContaining("source.retry"),
  });
  expect(
    await callOp(context(), "source.get", { id: source.id }),
  ).toMatchObject({ status: "ready" });
});

it("requires timeline and status evidence for recognized projects and retains the source entry", async () => {
  const source = await ingest(
    new FakeExtractor({
      tasks: [],
      timeline: [
        {
          title: "Unsupported timeline entry",
          kind: "meeting",
          project: "produkt",
        },
        {
          title: "Invalid quote",
          kind: "meeting",
          project: "produkt",
          evidence: "Invented",
        },
      ],
      projectStatuses: [
        { project: "produkt", text: "Unsupported status" },
        { project: "produkt", text: "Invalid status", evidence: "Invented" },
      ],
    }),
    evidence,
    { project: "produkt" },
  );
  expect(source.meta?.projectStatusSuggestions).toBeUndefined();
  expect(
    await database.db
      .select()
      .from(schema.timelineEntry)
      .where(eq(schema.timelineEntry.sourceId, source.id)),
  ).toMatchObject([{ title: sourceTitle, projectId: project.id }]);
});

it("exposes extracted drafts in prime after a checkpoint during processing", async () => {
  let finishExtraction!: () => void;
  const wait = new Promise<void>((resolve) => {
    finishExtraction = resolve;
  });
  let clock = now;
  const jobs: Promise<void>[] = [];
  const ctx = context({
    clock: () => clock,
    background: (job) => jobs.push(job),
    extractor: {
      async extract() {
        await wait;
        return {
          tasks: [{ title: "Draft after checkpoint", evidence }],
          timeline: [],
        };
      },
    },
  });
  const source = await callOp(ctx, "source.ingest", {
    kind: "transcript",
    title: sourceTitle,
    text: evidence,
  });
  try {
    clock = new Date(now.getTime() + 1_000);
    await callOp(ctx, "prime", {});
  } finally {
    clock = new Date(now.getTime() + 2_000);
    finishExtraction();
    await Promise.all(jobs);
  }
  const [draft] = await database.db
    .select()
    .from(schema.task)
    .where(eq(schema.task.sourceId, source.id));
  expect(await callOp(ctx, "prime", { since: "last" })).toMatchObject({
    changes: expect.arrayContaining([
      expect.objectContaining({
        op: "source.ingest",
        ref: `Z-${draft.num}`,
        at: clock.toISOString(),
      }),
    ]),
  });
});

it("offers transcript proof in the uploader inbox and writes it only on approval", async () => {
  const praise = "Seit dem Start sparen wir jede Woche zwei Stunden.";
  const contract = "Wir haben den Vertrag heute unterschrieben.";
  const source = await ingest(
    new FakeExtractor({
      tasks: [],
      timeline: [],
      wins: [
        { sentence: praise, kind: "lob", evidence: praise },
        { sentence: contract, kind: "abschluss", evidence: contract },
        {
          sentence: "Ein erfundener Kunde",
          kind: "zahlender-kunde",
          evidence: "Das hat niemand gesagt.",
        },
      ],
    }),
    `${praise}\n${contract}`,
    { project: "produkt", occurredAt },
  );
  expect(source.status).toBe("ready");
  expect(
    await callOp(context(), "win.list", { of: "project:produkt" }),
  ).toEqual([]);
  const proposals = (
    await callOp(context(), "inbox.list", { includeAllKinds: true })
  ).filter(({ portfolioOp }) => portfolioOp === "win.add");
  expect(proposals.map(({ portfolioTitle }) => portfolioTitle).sort()).toEqual(
    [praise, contract].sort(),
  );
  const approved = proposals.find(
    ({ portfolioTitle }) => portfolioTitle === praise,
  );
  const dismissed = proposals.find(
    ({ portfolioTitle }) => portfolioTitle === contract,
  );
  expect(approved?.portfolioPreview).toEqual(
    "Art: lob\n\nDatum: 2026-11-29\n\nZuordnung: project:produkt",
  );
  const id = approved?.portfolioSuggestionId ?? "";
  await expect(
    callOp(context({ actor: mara }), "suggestion.apply", { id }),
  ).rejects.toMatchObject({ code: "forbidden" });
  await callOp(context(), "suggestion.apply", { id });
  await callOp(context(), "suggestion.dismiss", {
    id: dismissed?.portfolioSuggestionId ?? "",
  });
  expect(
    await callOp(context(), "win.list", { of: "project:produkt" }),
  ).toEqual([
    expect.objectContaining({
      sentence: praise,
      sourceId: source.id,
      at: "2026-11-29",
      evidence: praise,
      agentWritten: true,
    }),
  ]);
  expect(
    (await callOp(context(), "inbox.list", { includeAllKinds: true })).filter(
      ({ portfolioOp }) => portfolioOp === "win.add",
    ),
  ).toEqual([]);
});

it("holds back extracted drafts once the person's pile from this agent is full, and keeps them on the source", async () => {
  const [listener] = await database.db
    .insert(schema.actor)
    .values({
      kind: "agent",
      name: "Zuhörer",
      handle: "zuhoerer",
      ownerId: uploader.id,
    })
    .returning();
  const asListener = (extra?: Partial<OpContext>) =>
    context({ actor: listener, ...extra });
  for (let n = 1; n <= draftLimit - 2; n++)
    await callOp(asListener(), "task.create", {
      title: `Offener Punkt ${n}`,
      assignee: uploader.handle,
    });
  const titles = [
    "Lieferantenliste aktualisieren",
    "Messestand reservieren",
    "Katalogfotos auswählen",
    "Preisliste übersetzen",
  ];
  const extractor = new FakeExtractor({
    tasks: titles.map((title) => ({ title, evidence, confidence: 1 })),
    timeline: [],
  });
  const jobs: Promise<void>[] = [];
  const created = await callOp(
    asListener({ extractor, background: (job) => jobs.push(job) }),
    "source.ingest",
    { kind: "transcript", title: "Messeplanung", text: evidence },
  );
  await Promise.all(jobs);
  const source = await callOp(context(), "source.get", { id: created.id });
  const filed = await database.db
    .select({ title: schema.task.title })
    .from(schema.task)
    .where(eq(schema.task.sourceId, created.id));
  expect(filed).toHaveLength(2);
  const held = titles.filter(
    (title) => !filed.some((task) => task.title === title),
  );
  expect(source.meta?.heldBack).toBe(
    `2 not filed as drafts: @${uploader.handle} already has ${draftLimit} open drafts from this agent. Not filed: ${held.join("; ")}.`,
  );
  expect(source.meta).not.toHaveProperty("pendingTasks");
});

it("counts a draft assigned to a colleague against the pile it lands on: the agent's person's", async () => {
  // The test above left @uploader with draftLimit drafts from this agent.
  const [listener] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "zuhoerer"));
  const extractor = new FakeExtractor({
    tasks: [
      {
        title: "Standplan an die Messe schicken",
        assignee: mara.handle,
        weight: "easy",
        evidence,
        confidence: 1,
      },
    ],
    timeline: [],
  });
  const jobs: Promise<void>[] = [];
  const created = await callOp(
    context({
      actor: listener,
      extractor,
      background: (job) => jobs.push(job),
    }),
    "source.ingest",
    { kind: "transcript", title: "Messeplanung, Teil 2", text: evidence },
  );
  await Promise.all(jobs);
  const filed = await database.db
    .select({ title: schema.task.title })
    .from(schema.task)
    .where(eq(schema.task.sourceId, created.id));
  expect(filed).toEqual([]);
  const waiting = await database.db
    .select({ id: schema.inboxItem.id })
    .from(schema.inboxItem)
    .innerJoin(schema.task, eq(schema.task.id, schema.inboxItem.taskId))
    .where(
      and(
        eq(schema.inboxItem.actorId, uploader.id),
        eq(schema.inboxItem.kind, "draft"),
        eq(schema.task.creatorId, listener.id),
      ),
    );
  expect(waiting).toHaveLength(draftLimit);
});
