import { eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  FakeExtractor,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";
import { receiveMeeting } from "../src/meetings/arrive.ts";
import { builtInPlaybookIn } from "../src/ops/playbooks-builtin.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;

const now = new Date("2026-12-09T10:00:00Z");
const ctx = (actor: Actor): OpContext => ({
  db: database.db,
  actor,
  via: "ui",
  now,
});

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "ws-owner", name: "Toni Hartwig", email: "toni@example.test" },
      { id: "ws-member", name: "Alex Berger", email: "alex@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  member = await provisionActor(database.db, second);
  await callOp(ctx(owner), "area.set", { area: "meetings", enabled: true });
  await callOp(ctx(owner), "area.set", { area: "ideas", enabled: true });
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("shared workspace writes follow workspaceLanguage, not the actor's language", () => {
  it("writes byte-identical German in a de workspace even when both actors use English", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "de",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "en" });
    await callOp(ctx(member), "language.set", { language: "en" });

    const created = await callOp(ctx(owner), "task.create", {
      title: "Shared check",
      assignee: member.handle,
    });
    await callOp(ctx(member), "task.stand", {
      id: created.num,
      goal: "Verify language",
      done: "Started",
      next: "Hand back",
      where: "Language verification notes",
      open: "Missing detail",
    });
    await callOp(ctx(member), "task.decline", {
      id: created.num,
      reason: "Needs context",
    });

    const [comment] = await database.db
      .select()
      .from(schema.comment)
      .where(eq(schema.comment.taskId, created.id));
    expect(comment.body).toBe("Zurückgegeben: Needs context");

    // Stored text is displayed as stored to an English viewer.
    const fetched = await callOp(ctx(owner), "task.get", { id: created.num });
    expect(fetched.comments[0]?.body).toBe("Zurückgegeben: Needs context");

    // Meeting source text stored in the shared workspace stays byte for byte what arrived, in de.
    const jobs: Promise<void>[] = [];
    const arrived = await receiveMeeting(
      {
        db: database.db,
        now,
        extractor: new FakeExtractor({ tasks: [], timeline: [] }),
        background: (job) => jobs.push(job),
      },
      {
        provider: "slack",
        externalId: "ws-lang-de-1",
        title: "Weekly sync",
        startedAt: "2026-12-09T09:00:00Z",
        endedAt: "2026-12-09T09:30:00Z",
        participants: [
          { name: "Toni Hartwig", email: "toni@example.test" },
          { name: "Alex Berger", email: "alex@example.test" },
        ],
        documents: [
          { name: "n1", kind: "notes", text: "Punkt 1" },
          { name: "t1", kind: "transcript", text: "Hallo" },
        ],
        pending: 0,
      },
    );
    while (jobs.length) await jobs.shift();
    if (!arrived) throw new Error("meeting dropped");
    const [meetingRow] = await database.db
      .select()
      .from(schema.meeting)
      .where(eq(schema.meeting.id, arrived.id));
    const [sourceRow] = await database.db
      .select()
      .from(schema.source)
      .where(eq(schema.source.id, meetingRow.sourceId ?? ""));
    expect(sourceRow.text).toContain("Teilnehmende: Toni Hartwig, Alex Berger");
    expect(sourceRow.text).toContain("## Transkript\nHallo");
    expect(sourceRow.text).toContain("## Notizen\nPunkt 1");
  });

  it("writes English in an en workspace even when both actors use German", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "de" });
    await callOp(ctx(member), "language.set", { language: "de" });

    const created = await callOp(ctx(owner), "task.create", {
      title: "English workspace check",
      assignee: member.handle,
    });
    await callOp(ctx(member), "task.stand", {
      id: created.num,
      goal: "Verify language",
      done: "Started",
      next: "Hand back",
      where: "Language verification notes",
      open: "Missing detail",
    });
    await callOp(ctx(member), "task.decline", {
      id: created.num,
      reason: "Needs context",
    });

    const [comment] = await database.db
      .select()
      .from(schema.comment)
      .where(eq(schema.comment.taskId, created.id));
    expect(comment.body).toBe("Handed back: Needs context");

    const jobs: Promise<void>[] = [];
    const arrived = await receiveMeeting(
      {
        db: database.db,
        now,
        extractor: new FakeExtractor({ tasks: [], timeline: [] }),
        background: (job) => jobs.push(job),
      },
      {
        provider: "slack",
        externalId: "ws-lang-en-1",
        title: "Weekly sync EN",
        startedAt: "2026-12-09T09:00:00Z",
        endedAt: "2026-12-09T09:30:00Z",
        participants: [
          { name: "Toni Hartwig", email: "toni@example.test" },
          { name: "Alex Berger", email: "alex@example.test" },
        ],
        documents: [
          { name: "n2", kind: "notes", text: "Point 1" },
          { name: "t2", kind: "transcript", text: "Hello" },
        ],
        pending: 0,
      },
    );
    while (jobs.length) await jobs.shift();
    if (!arrived) throw new Error("meeting dropped");
    const [meetingRow] = await database.db
      .select()
      .from(schema.meeting)
      .where(eq(schema.meeting.id, arrived.id));
    const [sourceRow] = await database.db
      .select()
      .from(schema.source)
      .where(eq(schema.source.id, meetingRow.sourceId ?? ""));
    expect(sourceRow.text).toContain("Participants: Toni Hartwig, Alex Berger");
    expect(sourceRow.text).toContain("## Transcript\nHello");
    expect(sourceRow.text).toContain("## Notes\nPoint 1");
  });

  it("writes built-in playbook copies, experiments and generated step tasks in workspaceLanguage", async () => {
    const dePb = builtInPlaybookIn("markt-wettbewerbscheck", "de");
    const enPb = builtInPlaybookIn("markt-wettbewerbscheck", "en");
    if (!dePb || !enPb) throw new Error("missing built-in playbook");

    // 1. German workspace with an English-language actor -> byte-identical German stored records.
    await callOp(ctx(owner), "language.set", {
      language: "de",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "en" });

    const copiedDe = await callOp(ctx(owner), "playbook.copy", {
      slug: "markt-wettbewerbscheck",
      newSlug: "markt-check-de-kopie",
    });
    expect(copiedDe.name).toBe(`${dePb.name} (Kopie)`);
    expect(copiedDe.whenToUse).toBe(dePb.whenToUse);
    expect(copiedDe.hypothesisTemplate).toBe(dePb.hypothesisTemplate);
    expect(copiedDe.metric).toBe(dePb.metric);
    expect(copiedDe.defaultThreshold).toBe(dePb.defaultThreshold);
    expect(copiedDe.durationLabel).toBe(dePb.durationLabel);
    expect(copiedDe.steps).toEqual(dePb.steps);

    const ideaDe = await callOp(ctx(owner), "idea.create", {
      title: "German workspace idea",
      briefSolution: "Direct export",
    });
    const startedDe = await callOp(ctx(owner), "experiment.start", {
      id: ideaDe.num,
      playbook: "markt-wettbewerbscheck",
    });
    expect(startedDe.experiment.title).toBe(dePb.name);
    expect(startedDe.experiment.hypothesis).toBe(dePb.hypothesisTemplate);
    expect(startedDe.experiment.metric).toBe(dePb.metric);
    expect(startedDe.experiment.threshold).toBe(dePb.defaultThreshold);
    expect(startedDe.tasks.map((task) => task.title)).toEqual(
      dePb.steps.map((step) => step.title),
    );
    expect(startedDe.tasks.map((task) => task.body)).toEqual(
      dePb.steps.map((step) => step.body),
    );

    const promotedDe = await callOp(ctx(owner), "idea.promote", {
      id: ideaDe.num,
      to: "task",
    });
    expect(promotedDe.to).toBe("task");
    if (promotedDe.to === "task") {
      expect(promotedDe.task.body).toBe(
        `Lösung: Direct export\nAus Idee I-${ideaDe.num}`,
      );
    }

    // 2. English workspace with a German-language actor -> English stored records.
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "de" });

    const copiedEn = await callOp(ctx(owner), "playbook.copy", {
      slug: "markt-wettbewerbscheck",
      newSlug: "markt-check-en-copy",
    });
    expect(copiedEn.name).toBe(`${enPb.name} (copy)`);
    expect(copiedEn.whenToUse).toBe(enPb.whenToUse);
    expect(copiedEn.hypothesisTemplate).toBe(enPb.hypothesisTemplate);
    expect(copiedEn.metric).toBe(enPb.metric);
    expect(copiedEn.defaultThreshold).toBe(enPb.defaultThreshold);
    expect(copiedEn.durationLabel).toBe(enPb.durationLabel);
    expect(copiedEn.steps).toEqual(enPb.steps);

    const ideaEn = await callOp(ctx(owner), "idea.create", {
      title: "English workspace idea",
      briefSolution: "Direct export",
    });
    const startedEn = await callOp(ctx(owner), "experiment.start", {
      id: ideaEn.num,
      playbook: "markt-wettbewerbscheck",
    });
    expect(startedEn.experiment.title).toBe(enPb.name);
    expect(startedEn.experiment.hypothesis).toBe(enPb.hypothesisTemplate);
    expect(startedEn.experiment.metric).toBe(enPb.metric);
    expect(startedEn.experiment.threshold).toBe(enPb.defaultThreshold);
    expect(startedEn.tasks.map((task) => task.title)).toEqual(
      enPb.steps.map((step) => step.title),
    );
    expect(startedEn.tasks.map((task) => task.body)).toEqual(
      enPb.steps.map((step) => step.body),
    );

    const promotedEn = await callOp(ctx(owner), "idea.promote", {
      id: ideaEn.num,
      to: "task",
    });
    expect(promotedEn.to).toBe("task");
    if (promotedEn.to === "task") {
      expect(promotedEn.task.body).toBe(
        `Solution: Direct export\nFrom idea I-${ideaEn.num}`,
      );
    }

    // 3. Human edits on a built-in playbook are preserved verbatim.
    await callOp(ctx(owner), "playbook.update", {
      slug: "bekannte-fragen",
      name: "Our own interview script",
    });
    const copiedCustom = await callOp(ctx(owner), "playbook.copy", {
      slug: "bekannte-fragen",
      newSlug: "custom-interviews",
    });
    expect(copiedCustom.name).toBe("Our own interview script (copy)");
  });
});
