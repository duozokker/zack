import { t } from "@zack/i18n";
import { desc, eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { localizePlaybook } from "../../../apps/web/src/ideas/built-in-copy.ts";
import { noticeOwners } from "../src/ai/notice.ts";
import { createTranscriber } from "../src/ai/transcribe.ts";
import { createTestDb } from "../src/db/testing.ts";
import { renderRequestCopy } from "../src/inbox-copy.ts";
import {
  type Actor,
  callOp,
  FakeExtractor,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";
import { receiveMeeting } from "../src/meetings/arrive.ts";
import { extractMeeting } from "../src/meetings/process.ts";
import { builtInPlaybookIn } from "../src/ops/playbooks-builtin.ts";
import { finishHandoffWork } from "../src/ops/requests.ts";
import { processVoice } from "../src/ops/voice.ts";
import { voiceFailureText } from "../src/voice-failure.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let agent: Actor;
let workerAgent: Actor;

const now = new Date("2026-12-09T10:00:00Z");
const ctx = (actor: Actor, extra: Partial<OpContext> = {}): OpContext => ({
  db: database.db,
  actor,
  via: "ui",
  now,
  ...extra,
});

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "rf-owner", name: "Toni Hartwig", email: "toni@example.test" },
      { id: "rf-member", name: "Alex Berger", email: "alex@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  await provisionActor(database.db, second);
  const [createdAgent] = await database.db
    .insert(schema.actor)
    .values({
      handle: "helper-bot",
      name: "Helper Bot",
      kind: "agent",
      role: "member",
      ownerId: owner.id,
    })
    .returning();
  agent = createdAgent;
  const [createdWorker] = await database.db
    .insert(schema.actor)
    .values({
      handle: "worker-bot",
      name: "Worker Bot",
      kind: "agent",
      role: "member",
      ownerId: owner.id,
    })
    .returning();
  workerAgent = createdWorker;
  await callOp(ctx(owner), "area.set", { area: "time", enabled: true });
  await callOp(ctx(owner), "area.set", { area: "meetings", enabled: true });
  await callOp(ctx(owner), "area.set", { area: "ideas", enabled: true });
  await callOp(ctx(owner), "area.set", { area: "wiki", enabled: true });
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("Workspace language and client contracts", () => {
  it("invoice handoff task and meeting deletion tombstone follow resolved workspace language, not caller language", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "de" });

    // Invoice handoff on an EN workspace by a DE owner
    await callOp(ctx(owner), "client.create", {
      name: "Zirbelbogen Studio",
      address: "Musterstraße 1\n10115 Berlin",
    });
    const project = await callOp(ctx(owner), "project.create", {
      name: "Zirbelbogen Portal",
      client: "Zirbelbogen Studio",
      hourlyRateCents: 12_000,
    });
    await callOp(ctx(owner), "time.add", {
      project: project.slug,
      description: "Kickoff workshop",
      start: "2026-12-08T09:00:00Z",
      end: "2026-12-08T11:00:00Z",
      billable: true,
    });
    const draft = await callOp(ctx(owner), "time.invoice_draft", {
      client: "Zirbelbogen Studio",
    });
    const handed = await callOp(ctx(owner), "time.invoice_handoff", {
      client: "Zirbelbogen Studio",
      agent: agent.handle,
      revision: draft.revision,
    });
    expect(handed.claim?.title).toContain("Invoice for Zirbelbogen Studio");
    expect(handed.claim?.title).not.toContain("Rechnung");

    // Meeting deletion tombstone on an EN workspace by a DE owner
    const received = await receiveMeeting(
      {
        db: database.db,
        now,
        extractor: new FakeExtractor({ tasks: [], timeline: [] }),
      },
      {
        provider: "upload",
        externalId: "s3-tombstone-en",
        title: "Product sync",
        startedAt: "2026-12-08T12:00:00Z",
        participants: [{ name: "Toni Hartwig", email: "toni@example.test" }],
        documents: [
          {
            name: "t1",
            kind: "transcript",
            text: "We agreed to ship the release notes tomorrow.",
          },
        ],
        pending: 0,
      },
    );
    if (!received?.id) throw new Error("expected meeting");
    await callOp(ctx(owner), "meeting.delete", { id: received.id });
    const [tombstone] = await database.db
      .select({ title: schema.meeting.title })
      .from(schema.meeting)
      .where(eq(schema.meeting.id, received.id));
    expect(tombstone?.title).toBe("Deleted meeting");
  });

  it("omitted experiment fields use workspace defaults and supplied values survive", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    const idea = await callOp(ctx(owner), "idea.create", {
      title: "Landing page test idea",
    });
    const de = builtInPlaybookIn("landingpage-test", "de");
    const en = builtInPlaybookIn("landingpage-test", "en");
    if (!de || !en) throw new Error("Missing Landing page test playbook");
    const started = await callOp(ctx(owner), "experiment.start", {
      id: idea.num,
      playbook: de.slug,
      metric: de.metric,
    });
    expect.soft(started.experiment.title).toBe(en.name);
    expect.soft(started.experiment.hypothesis).toBe(en.hypothesisTemplate);
    expect.soft(started.experiment.threshold).toBe(en.defaultThreshold);
    expect.soft(started.experiment.metric).toBe(de.metric);
    const created = await callOp(ctx(owner), "experiment.create", {
      idea: idea.num,
      playbook: de.slug,
      title: de.name,
      hypothesis: de.hypothesisTemplate,
      metric: de.metric,
      threshold: de.defaultThreshold,
    });
    expect(created.experiment).toMatchObject({
      title: de.name,
      hypothesis: de.hypothesisTemplate,
      metric: de.metric,
      threshold: de.defaultThreshold,
    });
  });

  it("preview, copy and activation agree after step removals and edits", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    const de = builtInPlaybookIn("landingpage-test", "de");
    const en = builtInPlaybookIn("landingpage-test", "en");
    if (!de || !en) throw new Error("Missing Landing page test playbook");
    const scenarios = [
      { indices: [1, 2, 3, 4], edited: false },
      { indices: [0, 1, 3, 4], edited: false },
      { indices: [0, 1, 2, 3, 4], edited: true },
    ];
    try {
      for (const [index, { indices, edited }] of scenarios.entries()) {
        const steps = indices.map((i) =>
          edited && i === 2
            ? { ...de.steps[i], title: "Toni’s revised step" }
            : de.steps[i],
        );
        const expected = indices.map((i) =>
          edited && i === 2
            ? { ...en.steps[i], title: "Toni’s revised step" }
            : en.steps[i],
        );
        await database.db
          .update(schema.playbook)
          .set({ steps })
          .where(eq(schema.playbook.slug, de.slug));
        const original = (await callOp(ctx(owner), "playbook.list", {})).find(
          (p) => p.slug === de.slug,
        );
        if (!original) throw new Error("Missing saved playbook");
        const preview = localizePlaybook(original, "en");
        const copy = await callOp(ctx(owner), "playbook.copy", {
          slug: de.slug,
          newSlug: `review-copy-${index}`,
        });
        const idea = await callOp(ctx(owner), "idea.create", {
          title: `Review steps ${index}`,
        });
        const started = await callOp(ctx(owner), "experiment.start", {
          id: idea.num,
          playbook: de.slug,
        });
        expect.soft(preview.steps).toEqual(expected);
        expect.soft(copy.steps).toEqual(preview.steps);
        expect
          .soft(started.tasks.map((task) => task.title))
          .toEqual(expected.map((step) => step.title));
      }
    } finally {
      await database.db
        .update(schema.playbook)
        .set({ steps: de.steps })
        .where(eq(schema.playbook.slug, de.slug));
    }
  });

  it("handoff protocol text and revoked standing approvals stay English for a German owner", async () => {
    await callOp(ctx(owner), "language.set", { language: "de" });
    await callOp(ctx(owner), "agent.profile", {
      agent: workerAgent.handle,
      description: "Reviews drafts",
      tags: ["review"],
      allowed: ["review"],
    });
    const asked = await callOp(ctx(agent), "request.handoff", {
      need: "Read the draft",
      why: "Check clarity",
      done: "Review posted",
      form: "text",
      capability: "review",
      deadline: "2026-12-10T10:00:00Z",
    });
    expect.soft(asked.question.blocker).toBe("Waiting for a matching agent.");
    expect
      .soft(asked.question.fallback)
      .toBe("I’ll continue without a handover.");
    await database.db
      .update(schema.request)
      .set({
        decision: "standing",
        targetId: workerAgent.id,
      })
      .where(eq(schema.request.id, asked.id));
    await callOp(ctx(owner), "agent.profile", {
      agent: workerAgent.handle,
      description: "Reviews drafts",
      tags: ["review"],
      allowed: [],
    });
    const {
      requests: [row],
    } = await callOp(ctx(agent), "request.list", { id: asked.id });
    expect.soft(row.answer).toBe("Standing approval was removed.");
    expect.soft(row.question.generatedCopy).toMatchObject({
      answer: "standingApprovalRemoved",
      blocker: "handoffWaitingAgent",
      fallback: "handoffFallback",
    });
    // A row written before generatedCopy keeps the then-current German template.
    await database.db
      .update(schema.request)
      .set({
        question: {
          ...row.question,
          generatedCopy: undefined,
          blocker:
            "Kein Agent hat review übernommen. Antworte selbst oder starte einen Agenten.",
        },
      })
      .where(eq(schema.request.id, asked.id));
    const legacy = await database.db.query.request.findFirst({
      where: eq(schema.request.id, asked.id),
    });
    expect(legacy).toBeDefined();
    if (!legacy) throw new Error("Missing stored handover");
    for (const lang of ["en", "de"] as const) {
      expect(renderRequestCopy(legacy, lang).question.blocker).toBe(
        t(lang, "serverInbox.handoffNoAgent", { capability: "review" }),
      );
    }
    const display = renderRequestCopy(row, "de");
    expect.soft(display.answer).toBe("Dauerhafte Freigabe wurde entfernt.");
    expect
      .soft(display.question.fallback)
      .toBe("Ich arbeite ohne Übergabe weiter.");
    const waited = await callOp(ctx(agent), "request.wait", {
      id: asked.id,
      seconds: 0,
    });
    expect(waited).toMatchObject({ answer: "Standing approval was removed." });
  });

  it("meeting.status includes structured advice when nothing has arrived", async () => {
    const [connection] = await database.db
      .insert(schema.meetingConnection)
      .values({
        provider: "slack",
        config: { connectedAt: "2026-12-06T10:00:00Z" },
        createdBy: owner.id,
      })
      .returning();
    try {
      const status = await callOp(ctx(owner), "meeting.status", {});
      expect(
        status.platforms.find((platform) => platform.provider === "slack"),
      ).toMatchObject({
        health: { kind: "none_since_connect", days: 3, provider: "slack" },
        problem:
          "No meeting with text has arrived since connecting 3 days ago. Check: in each channel with huddles: channel name → Settings → “Automatically start AI notes for every huddle” (step 4).",
      });
    } finally {
      await database.db
        .delete(schema.meetingConnection)
        .where(eq(schema.meetingConnection.id, connection.id));
    }
  });

  it("a failed German-workspace memo returns English diagnostic text through both source ops", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "de",
      workspace: true,
    });
    const [source] = await database.db
      .insert(schema.source)
      .values({
        kind: "voice",
        title: "Toni’s memo",
        text: "",
        occurredAt: now.toISOString(),
        createdBy: owner.id,
      })
      .returning();
    await processVoice(
      ctx(owner, {
        transcriber: {
          transcribe: async () => {
            throw new Error("test");
          },
        },
      }),
      source,
    );
    const expected = {
      status: "failed",
      error: t("en", "serverErrors.voiceFailed"),
      voiceFailure: "transcription_failed",
    };
    expect
      .soft(voiceFailureText("transcription_failed", "de"))
      .toBe("Transkription fehlgeschlagen. Bitte erneut versuchen.");
    expect
      .soft(voiceFailureText("transcription_failed", "en"))
      .toBe("Transcription failed. Try again.");
    expect
      .soft(await callOp(ctx(owner), "source.get", { id: source.id }))
      .toMatchObject(expected);
    const sources = await callOp(ctx(owner), "source.list", {
      status: "failed",
    });
    expect(sources.find((item) => item.id === source.id)).toMatchObject(
      expected,
    );

    await database.db
      .update(schema.source)
      .set({
        meta: null,
        error: "Transkription fehlgeschlagen. Bitte erneut versuchen.",
      })
      .where(eq(schema.source.id, source.id));
    expect(
      await callOp(ctx(owner), "source.get", { id: source.id }),
    ).toMatchObject(expected);
  });

  it("credential handoff return renders personal notice in owner language and shared task receipt in workspace language", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "de" });

    const task = await callOp(ctx(owner), "task.create", {
      title: "Deploy credential task",
    });
    const req = await callOp(ctx(agent), "request.handoff", {
      task: task.num,
      need: "Need deploy token",
      why: "Deploy release",
      done: "Token delivered",
      form: "credential",
      capability: "deploy",
      deadline: "2026-12-10T10:00:00Z",
    });
    // Route and release handoff to workerAgent
    const [row] = await database.db
      .select()
      .from(schema.request)
      .where(eq(schema.request.id, req.id));
    await database.db
      .update(schema.request)
      .set({
        targetId: workerAgent.id,
        decision: "once",
        routedAt: now.toISOString(),
        decidedAt: now.toISOString(),
        handoff: {
          ...(row.handoff ?? {
            capability: "deploy",
            evidenceNeeded: "Token delivered",
          }),
          form: "credential",
        },
      })
      .where(eq(schema.request.id, req.id));
    const [routed] = await database.db
      .select()
      .from(schema.request)
      .where(eq(schema.request.id, req.id));

    await database.db.transaction(async (tx) => {
      const { Audit } = await import("../src/events.ts");
      const audit = new Audit(tx, {
        actorId: workerAgent.id,
        via: "api",
        op: "test.finishHandoff",
        at: now.toISOString(),
      });
      await finishHandoffWork(
        {
          db: tx,
          actor: workerAgent,
          via: "api",
          now,
          audit,
          afterCommit: [],
        },
        routed,
        ["Tried via task"],
        "Tried via task",
        null,
      );
      await audit.flush("test finish handoff");
    });

    const [updated] = await database.db
      .select()
      .from(schema.request)
      .where(eq(schema.request.id, req.id));
    const comments = await database.db
      .select()
      .from(schema.comment)
      .where(eq(schema.comment.taskId, task.id));

    expect(updated?.question.blocker).toContain("protected input channel");
    expect(renderRequestCopy(updated, "de").question.blocker).toContain(
      "geschützten Eingabekanal",
    );
    // Workspace is EN -> the shared task receipt is in EN and names the
    // request; the reason stays in the request (no reason, no German text).
    const receipt = comments.at(-1)?.body ?? "";
    expect(receipt).toContain("Handed back");
    expect(receipt).toContain(req.id);
    expect(receipt).not.toContain("protected input channel");
    expect(receipt).not.toContain("geschützten Eingabekanal");
  });

  it("protocol outputs (area.list, meeting.connect, request.decide, ai.settings) stay English regardless of caller language", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "de",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "de" });

    // area.list
    const areas = await callOp(ctx(owner), "area.list", {});
    const timeArea = areas.find((a) => a.id === "time");
    expect(timeArea?.name).toBe("Time");
    expect(timeArea?.description).not.toContain("Erfasst");

    // ai.settings
    const ai = await callOp(ctx(owner), "ai.settings", {});
    const fastTier = ai.tiers.find((tier) => tier.tier === "fast");
    expect(fastTier?.label).toBe("Fast jobs");
    const extractJob = ai.jobs.find((job) => job.job === "source.extract");
    expect(extractJob?.label).toBe("Transcripts and threads to drafts");
    expect(ai.problem).not.toContain("API-Schlüssel");

    // request.decide deny stores English protocol answer even for DE owner
    const task = await callOp(ctx(owner), "task.create", {
      title: "Handoff deny check",
    });
    const req = await callOp(ctx(agent), "request.handoff", {
      task: task.num,
      need: "Need review",
      why: "Code review",
      done: "Review posted",
      form: "text",
      capability: "review",
      deadline: "2026-12-10T10:00:00Z",
    });
    await database.db
      .update(schema.request)
      .set({
        targetId: workerAgent.id,
        routedAt: now.toISOString(),
        handoff: {
          form: "text",
          capability: "review",
          evidenceNeeded: "Review posted",
        },
      })
      .where(eq(schema.request.id, req.id));
    await callOp(ctx(owner), "request.decide", {
      id: req.id,
      decision: "deny",
    });
    const [decided] = await database.db
      .select({ answer: schema.request.answer })
      .from(schema.request)
      .where(eq(schema.request.id, req.id));
    expect(decided?.answer).toBe("Handover declined.");

    // meeting.connect google failure throws English even for DE owner
    const fakeKey = JSON.stringify({
      type: "service_account",
      client_email: "svc@example.test",
      client_id: "1234567890",
      private_key:
        "-----BEGIN PRIVATE KEY-----\ninvalid\n-----END PRIVATE KEY-----",
    });
    await expect(
      callOp(ctx(owner), "meeting.connect", {
        provider: "google",
        admin: "admin@example.test",
        serviceAccountKey: fakeKey,
      }),
    ).rejects.toMatchObject({
      code: "validation",
      message: expect.stringMatching(/^Google /),
    });
  });

  it("time.export proof CSV preserves the CSV column and date formats regardless of caller language", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "en" });

    const exported = await callOp(ctx(owner), "time.export", {
      kind: "leistungsnachweis",
      format: "csv",
      from: "2026-12-01",
      to: "2026-12-31",
    });
    expect(exported.text).toContain("Leistungsnachweis");
    expect(exported.text).toContain("Datum;Mitarbeiter;Tätigkeit;");
    expect(exported.text).toContain(';"2,00";');
  });

  it("human agent-mode source.ingest writes workspace-language intake task and extractors receive workspace language", async () => {
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await callOp(ctx(owner), "language.set", { language: "de" });

    const ingested = await callOp(ctx(owner), "source.ingest", {
      kind: "manual",
      title: "Q4 Planning Notes",
      text: "We decided to focus on onboarding reliability.",
      extract: "agent",
    });
    if (!("intakeTask" in ingested) || !ingested.intakeTask)
      throw new Error("expected intakeTask");
    const intake = await callOp(ctx(owner), "task.get", {
      id: ingested.intakeTask,
    });
    expect(intake.title).toBe("File source: Q4 Planning Notes");
    expect(intake.body).toContain("Read source");
    expect(intake.body).not.toContain("Quelle einpflegen");

    // Source extraction and meeting extraction both pass workspace language (en), not actor language (de)
    const seenLangs: (string | undefined)[] = [];
    const spyExtractor = new FakeExtractor({ tasks: [], timeline: [] });
    const origExtract = spyExtractor.extract.bind(spyExtractor);
    spyExtractor.extract = async (input) => {
      seenLangs.push(input.recipientLanguage);
      return origExtract(input);
    };
    const sourceJobs: Promise<void>[] = [];
    await callOp(
      ctx(owner, {
        extractor: spyExtractor,
        background: (job) => {
          sourceJobs.push(job);
        },
      }),
      "source.ingest",
      {
        kind: "manual",
        title: "Server extract language check",
        text: "Toni will update the docs by Friday.",
      },
    );
    while (sourceJobs.length) await sourceJobs.shift();
    expect(seenLangs).toEqual(["en"]);

    const rec = await receiveMeeting(
      { db: database.db, now, extractor: spyExtractor },
      {
        provider: "upload",
        externalId: "s8-extract-lang",
        title: "Architecture review",
        startedAt: "2026-12-08T14:00:00Z",
        participants: [{ name: "Toni Hartwig", email: "toni@example.test" }],
        documents: [
          {
            name: "t1",
            kind: "transcript",
            text: "Toni: We will simplify the API next week.",
          },
        ],
        pending: 0,
      },
    );
    if (!rec?.id) throw new Error("expected meeting");
    const [meetingRow] = await database.db
      .select()
      .from(schema.meeting)
      .where(eq(schema.meeting.id, rec.id));
    if (!meetingRow?.sourceId) throw new Error("expected sourceId");
    const [sourceRow] = await database.db
      .select()
      .from(schema.source)
      .where(eq(schema.source.id, meetingRow.sourceId));
    await extractMeeting(ctx(owner, { extractor: spyExtractor }), sourceRow);
    expect(seenLangs).toEqual(["en", "en"]);
  });

  it("AI notice and voice audit summaries follow resolved workspace language with the expected German text", async () => {
    // DE workspace -> German audit summary
    await callOp(ctx(owner), "language.set", {
      language: "de",
      workspace: true,
    });
    await noticeOwners(
      database.db,
      { kind: "ai_budget_soft", spentMicros: 8_000_000, budgetCents: 1000 },
      now,
    );
    const [deEvent] = await database.db
      .select({ summary: schema.event.summary })
      .from(schema.event)
      .where(eq(schema.event.op, "ai.notice"))
      .orderBy(desc(schema.event.at))
      .limit(1);
    expect(deEvent?.summary).toBe(
      "Zack hat diesen Monat 8,00 $ von 10,00 $ KI-Budget verbraucht. Danach laufen Auswertungen ohne KI weiter.",
    );

    // EN workspace -> English audit summary for both noticeOwners and processVoice
    await callOp(ctx(owner), "language.set", {
      language: "en",
      workspace: true,
    });
    await noticeOwners(
      database.db,
      { kind: "ai_budget_hard", spentMicros: 10_000_000, budgetCents: 1000 },
      new Date("2026-12-09T10:05:00Z"),
    );
    const [enEvent] = await database.db
      .select({ summary: schema.event.summary })
      .from(schema.event)
      .where(eq(schema.event.op, "ai.notice"))
      .orderBy(desc(schema.event.at))
      .limit(1);
    expect(enEvent?.summary).toBe(
      "The AI budget for this month is used up ($10.00 of $10.00). The owner can raise it on the Agents page.",
    );

    // processVoice audit flush in EN workspace must not be hard-coded German
    const [file] = await database.db
      .insert(schema.file)
      .values({
        name: "memo.webm",
        mime: "audio/webm",
        size: 12,
        data: Buffer.from("fake-audio-1"),
        createdBy: owner.id,
      })
      .returning();
    const voiceSource = await database.db
      .insert(schema.source)
      .values({
        kind: "voice",
        title: "Voice check",
        text: "",
        status: "processing",
        voiceFileId: file.id,
        meta: {
          processingAttempt: "att-s9",
          generateTitle: false,
          generateBody: false,
        },
        occurredAt: now.toISOString(),
        createdBy: owner.id,
      })
      .returning()
      .then((r) => r[0]);
    await processVoice(
      ctx(owner, {
        transcriber: { transcribe: async () => "Hello from English workspace" },
      }),
      voiceSource,
    );
    const voiceEvents = await database.db
      .select({ summary: schema.event.summary })
      .from(schema.event)
      .where(eq(schema.event.op, "source.voice"))
      .orderBy(desc(schema.event.id))
      .limit(2);
    for (const ev of voiceEvents) {
      expect(ev.summary).not.toContain("Sprachnotiz");
    }
  });

  it("dictation transcribers preserve the default request parameters when no language hint is passed", async () => {
    const clip = {
      name: "clip.webm",
      mime: "audio/webm",
      data: Buffer.from([0x1a, 0x45, 0xdf, 0xa3, 0, 1, 2, 3]),
    };

    // Cloudflare sends language: "de"
    let cfBody: Record<string, unknown> | undefined;
    const cf = createTranscriber(
      {
        ZACK_TRANSCRIBE_PROVIDER: "cloudflare",
        CLOUDFLARE_ACCOUNT_ID: "acct",
        CLOUDFLARE_API_TOKEN: "tok",
      },
      async (_url, init) => {
        cfBody = JSON.parse(String(init?.body));
        return Response.json({ success: true, result: { text: "Hallo" } });
      },
    );
    if (!cf) throw new Error("expected cloudflare transcriber");
    await cf.transcribe(clip);
    expect(cfBody?.language).toBe("de");

    // Mistral sends language: "de"
    let mistralLang: FormDataEntryValue | null = null;
    const mistral = createTranscriber(
      {
        ZACK_TRANSCRIBE_PROVIDER: "mistral",
        MISTRAL_API_KEY: "key",
      },
      async (_url, init) => {
        const body = init?.body;
        if (!(body instanceof FormData)) throw new Error("expected FormData");
        mistralLang = body.get("language");
        return Response.json({ text: "Hallo" });
      },
    );
    if (!mistral) throw new Error("expected mistral transcriber");
    await mistral.transcribe(clip);
    expect(mistralLang).toBe("de");

    // OpenAI gpt-transcribe sends languages[] = ["de", "en"]
    let openaiLangs: FormDataEntryValue[] = [];
    const openai = createTranscriber(
      {
        ZACK_TRANSCRIBE_PROVIDER: "openai",
        OPENAI_API_KEY: "key",
      },
      async (_url, init) => {
        const body = init?.body;
        if (!(body instanceof FormData)) throw new Error("expected FormData");
        openaiLangs = body.getAll("languages[]");
        return Response.json({ text: "Hallo" });
      },
    );
    if (!openai) throw new Error("expected openai transcriber");
    await openai.transcribe(clip);
    expect(openaiLangs).toEqual(["de", "en"]);
  });
});
