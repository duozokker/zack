import { eq } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb, enableTestAreas } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  EventBus,
  FakeExtractor,
  invokeOpWithEvents,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";

const start = new Date("2026-12-08T10:00:00Z");
let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
let agent: Actor;

function ctx(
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

function afterDays(days: number) {
  return new Date(start.getTime() + days * 86_400_000);
}

beforeAll(async () => {
  database = await createTestDb();
  const [first, second] = await database.db
    .insert(schema.user)
    .values([
      { id: "owner", name: "Toni Hartwig", email: "toni@example.test" },
      { id: "member", name: "Jonas Weber", email: "jonas@example.test" },
    ])
    .returning();
  owner = await provisionActor(database.db, first);
  await enableTestAreas(database.db);
  member = await provisionActor(database.db, second);
  await callOp(ctx(), "language.set", { language: "de", workspace: true });
  await callOp(ctx(), "agent.create", { handle: "claude-toni" });
  [agent] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "claude-toni"));
}, 30_000);

afterAll(async () => {
  await database?.close();
});

describe("Ideenbörse core operations", () => {
  it("ships all 9 built-in playbooks and supports copy, create, update, archive", async () => {
    // On a fresh DB, read-only callers see all 9 built-ins immediately without any write
    const playbooks = await callOp(
      ctx(owner, start, { readonly: true }),
      "playbook.list",
      {},
    );
    expect(playbooks.map((p) => p.slug)).toEqual([
      "grundausstattung",
      "markt-wettbewerbscheck",
      "bekannte-fragen",
      "landingpage-test",
      "anzeigen-preistest",
      "email-outreach",
      "cold-calling-b2b",
      "prototyp-48h",
      "vorverkauf-pilot",
    ]);
    const emailPb = await callOp(ctx(), "playbook.get", {
      slug: "email-outreach",
    });
    expect(emailPb.notice).toContain("UWG § 7");
    const coldPb = await callOp(ctx(), "playbook.get", {
      slug: "cold-calling-b2b",
    });
    expect(coldPb.notice).toContain("UWG § 7");

    const copy = await callOp(ctx(), "playbook.copy", {
      slug: "bekannte-fragen",
      newSlug: "atelier-interviews",
      name: "Atelier-Interviews",
    });
    expect(copy.builtIn).toBe(false);
    expect(copy.steps.length).toBeGreaterThan(0);

    const updated = await callOp(ctx(), "playbook.update", {
      slug: "atelier-interviews",
      typicalDurationDays: 14,
    });
    expect(updated.typicalDurationDays).toBe(14);

    await callOp(ctx(), "playbook.archive", { slug: "atelier-interviews" });
    const activeSlugs = (await callOp(ctx(), "playbook.list", {})).map(
      (p) => p.slug,
    );
    expect(activeSlugs).not.toContain("atelier-interviews");

    // Agents cannot create or edit playbooks
    await expect(
      callOp(ctx(agent), "playbook.create", {
        slug: "agent-pb",
        name: "Agent Playbook",
        whenToUse: "Nie",
        hypothesisTemplate: "Test",
        metric: "Zahl",
        defaultThreshold: "1",
        typicalDurationDays: 3,
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
  });

  it("enforces stages, optional decision records, reopen and archive", async () => {
    const idea = await callOp(ctx(), "idea.create", {
      title: "Automatischer Rechnungsabgleich für Handwerker",
      summary:
        "Meisterbetriebe verbringen jeden Freitag 3 Stunden mit PDF-Abgleich.",
      tags: ["b2b", "handwerk"],
    });
    expect(idea.stage).toBe("funke");
    expect(idea.num).toBeGreaterThan(0);

    // Moving to Auswahl works via idea.stage
    const moved = await callOp(ctx(), "idea.stage", {
      id: `I-${idea.num}`,
      stage: "auswahl",
    });
    expect(moved.stage).toBe("auswahl");

    // Moving to verworfen via idea.stage is rejected
    await expect(
      callOp(ctx(), "idea.stage", { id: idea.num, stage: "verworfen" }),
    ).rejects.toMatchObject({ code: "validation" });

    // A person may park an idea with nothing but the decision, and reopen it.
    await expect(
      callOp(ctx(), "idea.decide", { id: idea.num, decision: "geparkt" }),
    ).resolves.toMatchObject({ stage: "geparkt", decisionReason: null });
    await expect(
      callOp(ctx(), "idea.reopen", { id: idea.num }),
    ).resolves.toMatchObject({ stage: "auswahl" });

    // Parking with full decision record succeeds
    const parked = await callOp(ctx(), "idea.decide", {
      id: idea.num,
      decision: "geparkt",
      reason: "vertrieb_zu_schwer",
      failedAssumption: "Direktvertrieb über Suchanzeigen trägt sich.",
      learning: "Nur über Steuerberater-Netzwerk wirtschaftlich.",
      revisitTrigger:
        "Wenn wir 2 Partnerschaften mit Steuerberater-Verbänden haben",
      revisitOn: "2026-12-10",
    });
    expect(parked.stage).toBe("geparkt");
    expect(parked.decisionReason).toBe("vertrieb_zu_schwer");
    expect(parked.revisitTrigger).toContain("Steuerberater");

    // Sweep on revisit date creates an idea_revisit inbox card for the owner
    await callOp(ctx(owner, afterDays(2)), "sweep", {});
    const inbox = await callOp(ctx(owner, afterDays(2)), "inbox.list", {
      includeAllKinds: true,
    });
    expect(inbox).toContainEqual(
      expect.objectContaining({
        kind: "idea_revisit",
        idea: idea.num,
        revisitTrigger: parked.revisitTrigger,
      }),
    );

    // Reopening clears the inbox card and moves back to auswahl
    const reopened = await callOp(ctx(owner, afterDays(2)), "idea.reopen", {
      id: idea.num,
      reason: "Steuerberater-Partner gefunden",
    });
    expect(reopened.stage).toBe("auswahl");
    const inboxAfter = await callOp(ctx(owner, afterDays(2)), "inbox.list", {
      includeAllKinds: true,
    });
    expect(
      inboxAfter.some((i) => i.kind === "idea_revisit" && i.idea === idea.num),
    ).toBe(false);

    // Dropping keeps the record a person chooses to give
    const dropped = await callOp(ctx(), "idea.decide", {
      id: idea.num,
      decision: "verworfen",
      reason: "zahlt_keiner",
      learning: "Buchhaltungssoftware deckt 90 % kostenlos ab.",
    });
    expect(dropped.stage).toBe("verworfen");
  });

  it("ranks the riskiest assumption and warns before Prototyp in 48 Stunden", async () => {
    const idea = await callOp(ctx(), "idea.create", {
      title: "KI-Prüfer für Bauanträge",
    });
    const low = await callOp(ctx(), "assumption.add", {
      idea: idea.num,
      statement: "PDF-Baupläne lassen sich zuverlässig parsen.",
      kind: "bauen",
      importance: "hoch",
      uncertainty: "niedrig",
    });
    const highWollen = await callOp(ctx(), "assumption.add", {
      idea: idea.num,
      statement:
        "Architekturbüros zahlen 290 €/Monat für automatische Vorprüfung.",
      kind: "wollen",
      importance: "hoch",
      uncertainty: "hoch",
    });
    const highZahlen = await callOp(ctx(), "assumption.add", {
      idea: idea.num,
      statement: "Mindestens 40 % der Pilotkunden bleiben nach 3 Monaten.",
      kind: "zahlen",
      importance: "hoch",
      uncertainty: "hoch",
    });

    const detail = await callOp(ctx(), "idea.get", { id: idea.num });
    expect(detail.assumptions.find((a) => a.isRiskiest)?.id).toBe(
      highWollen.id,
    );
    expect(detail.prototypeWarning).toBe(true);

    // Starting prototyp-48h without overrideWarning fails with calm warning
    await expect(
      callOp(ctx(), "experiment.start", {
        id: `I-${idea.num}`,
        playbook: "prototyp-48h",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("Check whether anyone wants it first?"),
    });

    // Adding supporting evidence for a "wollen" assumption removes the warning
    await callOp(ctx(), "evidence.add", {
      idea: idea.num,
      assumption: highWollen.id,
      kind: "zusage",
      text: "Chor Rollenkorb hat Pilot-LOI unterschrieben.",
      verdict: "stuetzt",
      strength: "einsatz",
      sourceLabel: "Chor Rollenkorb",
    });
    const detailAfterEvidence = await callOp(ctx(), "idea.get", {
      id: idea.num,
    });
    expect(detailAfterEvidence.prototypeWarning).toBe(false);

    // Resolving highWollen promotes highZahlen to riskiest, then low
    await callOp(ctx(), "assumption.update", {
      id: highWollen.id,
      state: "bestaetigt",
    });
    expect(
      (await callOp(ctx(), "idea.get", { id: idea.num })).assumptions.find(
        (a) => a.isRiskiest,
      )?.id,
    ).toBe(highZahlen.id);
    await callOp(ctx(), "assumption.update", {
      id: highZahlen.id,
      state: "bestaetigt",
    });
    expect(
      (await callOp(ctx(), "idea.get", { id: idea.num })).assumptions.find(
        (a) => a.isRiskiest,
      )?.id,
    ).toBe(low.id);
  });

  it("runs the full experiment lifecycle: playbook -> tasks, threshold tracking, inbox due card, conclude", async () => {
    const idea = await callOp(ctx(), "idea.create", {
      title: "Glasurregal",
    });
    const assump = await callOp(ctx(), "assumption.add", {
      idea: idea.num,
      statement:
        "Keramikgruppen bringen beim offenen Brand beschriftete Fliesen mit.",
      kind: "wollen",
      importance: "hoch",
      uncertainty: "hoch",
    });

    // Start directly from playbook: zack experiment start I-X landingpage-test
    const started = await callOp(ctx(), "experiment.start", {
      id: `I-${idea.num}`,
      playbook: "landingpage-test",
      threshold: "Mindestens 13 % bieten eine Fliese an",
    });
    expect(started.experiment.state).toBe("laeuft");
    expect(started.experiment.initialThreshold).toBe(
      "Mindestens 13 % bieten eine Fliese an",
    );
    expect(started.experiment.dueOn).toBe("2026-12-18");
    expect(started.tasks.length).toBe(5);

    // Check task assignees (owner vs agent) and day offsets
    const tasks = await callOp(ctx(), "task.list", {
      experiment: started.experiment.id,
    });
    expect(tasks.length).toBe(5);
    expect(tasks.every((t) => t.idea === idea.num)).toBe(true);
    expect(tasks.some((t) => t.assignee === owner.handle)).toBe(true);
    expect(tasks.some((t) => t.assignee === agent.handle)).toBe(true);
    expect(tasks.map((t) => t.dueOn)).toContain("2026-12-08");
    expect(tasks.map((t) => t.dueOn)).toContain("2026-12-18");

    // Idea moved automatically to validierung and riskiest assumption to wird_geprueft
    const detail = await callOp(ctx(), "idea.get", { id: idea.num });
    expect(detail.stage).toBe("validierung");
    expect(detail.assumptions.find((a) => a.id === assump.id)?.state).toBe(
      "wird_geprueft",
    );

    // Changing threshold after start records it while preserving initialThreshold
    const changed = await callOp(ctx(), "experiment.update", {
      id: started.experiment.id,
      threshold: "Mindestens 9 % bieten eine Fliese an",
      thresholdChangeReason: "Viele Gäste kamen nur zum Zuschauen",
    });
    expect(changed.initialThreshold).toBe(
      "Mindestens 13 % bieten eine Fliese an",
    );
    expect(changed.threshold).toBe("Mindestens 9 % bieten eine Fliese an");
    expect(changed.thresholdChangedAt).toBeTruthy();
    expect(changed.thresholdChangedBy).toBe(owner.id);

    // Sweep after dueOn creates "Experiment auswerten" inbox card
    await callOp(ctx(owner, afterDays(11)), "sweep", {});
    const inbox = await callOp(ctx(owner, afterDays(11)), "inbox.list", {
      includeAllKinds: true,
    });
    expect(inbox).toContainEqual(
      expect.objectContaining({
        kind: "experiment_due",
        idea: idea.num,
        experimentId: started.experiment.id,
      }),
    );

    // Conclude experiment -> clears inbox card and updates assumption state
    const concluded = await callOp(
      ctx(owner, afterDays(11)),
      "experiment.conclude",
      {
        id: started.experiment.id,
        result: "17 Fliesenangebote von 91 Gästen",
        outcome: "bestanden",
        learning:
          "Beim offenen Brand fehlten für sieben Glasuren die Brennzettel.",
      },
    );
    expect(concluded.state).toBe("beendet");
    expect(concluded.outcome).toBe("bestanden");
    const inboxAfter = await callOp(ctx(owner, afterDays(11)), "inbox.list", {
      includeAllKinds: true,
    });
    expect(
      inboxAfter.some((i) => i.experimentId === started.experiment.id),
    ).toBe(false);
    const detailAfter = await callOp(ctx(), "idea.get", { id: idea.num });
    expect(detailAfter.assumptions.find((a) => a.id === assump.id)?.state).toBe(
      "bestaetigt",
    );
  });

  it("tracks evidence strength (Meinung vs Einsatz), votes, ratings and blind voting rounds", async () => {
    const a = await callOp(ctx(), "idea.create", { title: "Idee Alpha" });
    const b = await callOp(ctx(), "idea.create", { title: "Idee Beta" });

    // Evidence strength distinction
    await callOp(ctx(), "evidence.add", {
      idea: a.num,
      kind: "gespraech",
      text: "Fanden die Idee nett.",
      verdict: "stuetzt",
      strength: "meinung",
    });
    await callOp(ctx(), "evidence.add", {
      idea: a.num,
      kind: "zusage",
      text: "Sieben Musterfliesen für den Versuch abgegeben.",
      verdict: "stuetzt",
      strength: "einsatz",
    });
    const detailA = await callOp(ctx(), "idea.get", { id: a.num });
    expect(detailA.evidenceSummary).toMatchObject({
      total: 2,
      einsatz: 1,
      meinung: 1,
      einsatzSupports: 1,
    });

    // Normal votes and ratings
    await callOp(ctx(owner), "idea.vote", { id: a.num });
    await callOp(ctx(member), "idea.vote", { id: a.num });
    const afterUnvote = await callOp(ctx(member), "idea.unvote", { id: a.num });
    expect(afterUnvote.votes).toBe(1);

    await callOp(ctx(owner), "idea.rate", {
      id: a.num,
      wert: 5,
      aufwand: 2,
      sicherheit: 4,
    });
    const rated = await callOp(ctx(member), "idea.rate", {
      id: a.num,
      wert: 3,
      aufwand: 4,
      sicherheit: 2,
    });
    expect(rated.averages).toEqual({ wert: 4, aufwand: 3, sicherheit: 3 });

    // Blind voting round: ballots stay secret across status, history, prime and SSE until close
    const bus = new EventBus();
    const liveEvents: { entity: string; op: string }[] = [];
    const unsubscribe = bus.subscribe((e) => liveEvents.push(e));
    const beforeRound = new Date(start.getTime() - 1_000).toISOString();

    const round = await callOp(ctx(owner, start, { bus }), "idea.round.start", {
      minutes: 5,
      votesEach: 1,
    });
    await callOp(ctx(owner, start, { bus }), "idea.round.vote", {
      idea: a.num,
    });
    await expect(
      callOp(ctx(owner, start, { bus }), "idea.round.vote", { idea: b.num }),
    ).rejects.toMatchObject({ code: "validation" });
    await callOp(ctx(member, start, { bus }), "idea.round.vote", {
      idea: a.num,
    });

    // No live SSE event for ballots during the round
    expect(liveEvents.some((e) => e.entity === "idea_round_vote")).toBe(false);

    // Other voter cannot see ballots in history.list or prime while round is open
    const historyDuring = await callOp(ctx(member), "history.list", {
      limit: 50,
    });
    expect(historyDuring.some((e) => e.entity === "idea_round_vote")).toBe(
      false,
    );
    const primeDuring = await callOp(ctx(member), "prime", {
      since: beforeRound,
    });
    expect(
      primeDuring.changes?.some((c) => c.op === "idea.round.vote") ?? false,
    ).toBe(false);

    // round.status exposes only the caller's own ballots before close
    const during = await callOp(ctx(owner), "idea.round.status", {
      id: round.id,
    });
    expect(during?.results).toBeNull();
    expect(during?.myVotes).toEqual([a.num]);
    expect(during?.participants).toBeNull();
    expect(during?.totalVotesCast).toBeNull();

    const closed = await callOp(
      ctx(owner, start, { bus }),
      "idea.round.close",
      {
        id: round.id,
      },
    );
    unsubscribe();
    expect(closed.results).toEqual([
      expect.objectContaining({ num: a.num, votes: 2 }),
    ]);

    const afterClose = await callOp(ctx(member), "idea.round.status", {
      id: round.id,
    });
    expect(afterClose?.participants).toBe(2);
    expect(afterClose?.totalVotesCast).toBe(2);
    const historyAfter = await callOp(ctx(member), "history.list", {
      limit: 50,
    });
    expect(
      historyAfter.filter((e) => e.entity === "idea_round_vote").length,
    ).toBeGreaterThanOrEqual(2);

    // voting and retracting are rejected once endsAt has passed; manual reveal still works
    const timed = await callOp(ctx(owner), "idea.round.start", {
      minutes: 1,
      votesEach: 2,
    });
    await callOp(ctx(owner), "idea.round.vote", {
      roundId: timed.id,
      idea: a.num,
    });
    const afterExpiry = new Date(start.getTime() + 60_000);
    await expect(
      callOp(ctx(owner, afterExpiry), "idea.round.vote", {
        roundId: timed.id,
        idea: b.num,
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    await expect(
      callOp(ctx(owner, afterExpiry), "idea.round.vote", {
        roundId: timed.id,
        idea: a.num,
        remove: true,
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    const revealed = await callOp(ctx(owner, afterExpiry), "idea.round.close", {
      id: timed.id,
    });
    expect(revealed.results).toEqual([
      expect.objectContaining({ num: a.num, votes: 1 }),
    ]);
  });

  it("promotes ideas to projects (moving open tasks) and single tasks", async () => {
    const idea = await callOp(ctx(), "idea.create", {
      title: "Lichtplan für Gastspiele",
      summary: "Zeigt den Lichtkegel im maßstäblichen Bühnenplan.",
    });
    await callOp(ctx(), "evidence.add", {
      idea: idea.num,
      kind: "zusage",
      text: "Sieben Spielgruppen haben ihre Saalpläne mitgebracht.",
      verdict: "stuetzt",
      strength: "einsatz",
    });

    // Promote to single task first
    const taskRes = await callOp(ctx(), "idea.promote", {
      id: idea.num,
      to: "task",
      title: "Saalplan bei der Spielleitung holen",
    });
    expect(taskRes.to).toBe("task");
    if (taskRes.to !== "task") throw new Error("expected task");
    expect(taskRes.task.ideaId).toBe(idea.id);

    // Promote to project -> creates project, sets stage bauen, persists reason & note, moves open task into project
    const projRes = await callOp(ctx(), "idea.promote", {
      id: idea.num,
      to: "project",
      slug: "lichtplan",
      reason: "anderes",
      learning: "Sieben Spielgruppen haben ihre Saalpläne mitgebracht.",
    });
    expect(projRes.to).toBe("project");
    if (projRes.to !== "project") throw new Error("expected project");
    expect(projRes.project.slug).toBe("lichtplan");
    expect(projRes.movedTasks).toBe(1);
    expect(projRes.idea.stage).toBe("bauen");
    expect(projRes.idea.decisionReason).toBe("anderes");
    expect(projRes.idea.decisionLearning).toBe(
      "Sieben Spielgruppen haben ihre Saalpläne mitgebracht.",
    );

    const movedTask = await callOp(ctx(), "task.get", { id: taskRes.task.num });
    expect(movedTask.project).toBe("lichtplan");
    expect(movedTask.idea).toBe(idea.num);

    const timeline = await callOp(ctx(), "timeline.list", {
      project: "lichtplan",
    });
    expect(
      timeline.filter((t) => t.title.includes(`I-${idea.num}`)).length,
    ).toBe(1);

    // Retrying promotion (even with `name` like the web dialog sends) reuses the project and writes no duplicate timeline entry
    const projectsBefore = (await callOp(ctx(), "project.list", {})).length;
    const retryRes = await callOp(ctx(), "idea.promote", {
      id: idea.num,
      to: "project",
      name: "Lichtplan für Gastspiele",
      reason: "anderes",
      learning: "Sieben Spielgruppen haben ihre Saalpläne mitgebracht.",
    });
    expect(retryRes.to).toBe("project");
    if (retryRes.to !== "project") throw new Error("expected project");
    expect(retryRes.project.id).toBe(projRes.project.id);
    expect(retryRes.movedTasks).toBe(0);
    expect((await callOp(ctx(), "project.list", {})).length).toBe(
      projectsBefore,
    );
    const timelineAfterRetry = await callOp(ctx(), "timeline.list", {
      project: "lichtplan",
    });
    expect(
      timelineAfterRetry.filter((t) => t.title.includes(`I-${idea.num}`))
        .length,
    ).toBe(1);

    // Promoting an already-promoted idea to a different project/slug/name is refused, naming the linked project
    await expect(
      callOp(ctx(), "idea.promote", {
        id: idea.num,
        to: "project",
        name: "Anderes Neues Projekt",
        reason: "anderes",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("lichtplan"),
    });
    await expect(
      callOp(ctx(), "idea.promote", {
        id: idea.num,
        to: "project",
        slug: "anderer-slug",
        reason: "anderes",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining("lichtplan"),
    });

    // Long colliding slug gets trimmed and validated before suffixing;
    // retrying the exact requested slug reuses it, while a different slug sharing the truncated prefix is refused.
    const sharedPrefix = "a".repeat(75);
    const longSlugA = `${sharedPrefix}1111`;
    const longSlugB = `${sharedPrefix}2222`;
    await callOp(ctx(), "project.create", {
      slug: longSlugA,
      name: "Langer Slug Projekt",
      tier: "produkt",
    });
    const collidingIdea = await callOp(ctx(), "idea.create", {
      title: "Kollidierendes Projekt",
    });
    const promotedLong = await callOp(ctx(), "idea.promote", {
      id: collidingIdea.num,
      to: "project",
      slug: longSlugA,
      reason: "anderes",
    });
    if (promotedLong.to !== "project") throw new Error("expected project");
    expect(promotedLong.project.slug.length).toBeLessThanOrEqual(80);
    expect(promotedLong.project.slug).toMatch(/-i\d+$/);
    // (b) Retrying with the exact same requested long slug reuses the promoted project
    const retryLong = await callOp(ctx(), "idea.promote", {
      id: collidingIdea.num,
      to: "project",
      slug: longSlugA,
      reason: "anderes",
    });
    if (retryLong.to !== "project") throw new Error("expected project");
    expect(retryLong.project.id).toBe(promotedLong.project.id);
    // (c) Different slug sharing the exact same truncated prefix is refused, naming the promoted project
    await expect(
      callOp(ctx(), "idea.promote", {
        id: collidingIdea.num,
        to: "project",
        slug: longSlugB,
        reason: "anderes",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining(promotedLong.project.slug),
    });

    // Idea linked to an existing project and decided `bauen` via idea.decide
    // succeeds on its FIRST promotion to a new project and reuses it on retry.
    const parentProj = await callOp(ctx(), "project.create", {
      slug: "stamm-produkt",
      name: "Stamm-Produkt",
      tier: "produkt",
    });
    const linkedIdea = await callOp(ctx(), "idea.create", {
      title: "Eigenständiges Spin-off",
      project: parentProj.slug,
    });
    await callOp(ctx(), "idea.decide", {
      id: linkedIdea.num,
      decision: "bauen",
      reason: "anderes",
      learning: "Starke Nachfrage als eigenes Produkt.",
    });
    const firstPromote = await callOp(ctx(), "idea.promote", {
      id: linkedIdea.num,
      to: "project",
      slug: "spin-off-neu",
      name: "Spin-off Neu",
    });
    if (firstPromote.to !== "project") throw new Error("expected project");
    expect(firstPromote.project.slug).toBe("spin-off-neu");
    expect(firstPromote.idea.promotedProjectId).toBe(firstPromote.project.id);
    const retryPromote = await callOp(ctx(), "idea.promote", {
      id: linkedIdea.num,
      to: "project",
      slug: "spin-off-neu",
      name: "Spin-off Neu",
    });
    if (retryPromote.to !== "project") throw new Error("expected project");
    expect(retryPromote.project.id).toBe(firstPromote.project.id);

    // Promoting a parked idea does not carry over parking metadata
    const parkedIdea = await callOp(ctx(), "idea.create", {
      title: "Geparkte Idee vor Beförderung",
    });
    await callOp(ctx(), "idea.decide", {
      id: parkedIdea.num,
      decision: "geparkt",
      reason: "vertrieb_zu_schwer",
      learning: "Alte Park-Notiz.",
      revisitTrigger: "Nach Partnergespräch",
      revisitOn: "2027-01-15",
    });
    const promotedParked = await callOp(ctx(), "idea.promote", {
      id: parkedIdea.num,
      to: "project",
      slug: "geparkte-befoerderung",
      reason: "anderes",
    });
    if (promotedParked.to !== "project") throw new Error("expected project");
    expect(promotedParked.idea.decisionReason).toBe("anderes");
    expect(promotedParked.idea.decisionLearning).toBeNull();
    expect(promotedParked.idea.revisitTrigger).toBeNull();
    expect(promotedParked.idea.revisitOn).toBeNull();
  });

  it("enforces agent guards, suggestion flow, search, prime and revert", async () => {
    // Agent capture creates a draft + Inbox card for a human (hidden from Wand & search)
    const agentIdea = await callOp(ctx(agent), "idea.create", {
      title: "Agent-Idee für Log-Analyse",
    });
    expect(agentIdea.draft).toBe(true);
    const agentDetail = await callOp(ctx(), "idea.get", { id: agentIdea.num });
    expect(agentDetail.creatorKind).toBe("agent");
    expect(
      (await callOp(ctx(), "idea.list", {})).some(
        (i) => i.num === agentIdea.num,
      ),
    ).toBe(false);
    expect(
      (await callOp(ctx(), "search", { query: "Log-Analyse" })).ideas.some(
        (i) => i.num === agentIdea.num,
      ),
    ).toBe(false);
    const draftInbox = await callOp(ctx(owner), "inbox.list", {
      includeAllKinds: true,
    });
    expect(
      draftInbox.some(
        (i) => i.kind === "idea_draft" && i.idea === agentIdea.num,
      ),
    ).toBe(true);

    // While still an unapproved draft, the agent can refine its own draft directly
    const refined = await callOp(ctx(agent), "idea.update", {
      id: agentIdea.num,
      summary: "Erster Entwurf durch Agent.",
    });
    expect("suggested" in refined).toBe(false);

    // Human approves -> visible on Wand & search; subsequent edits by same agent become suggestions
    await callOp(ctx(owner), "idea.approve", { id: agentIdea.num });
    expect(
      (await callOp(ctx(), "idea.list", {})).some(
        (i) => i.num === agentIdea.num,
      ),
    ).toBe(true);
    expect(
      (await callOp(ctx(), "search", { query: "Log-Analyse" })).ideas.some(
        (i) => i.num === agentIdea.num,
      ),
    ).toBe(true);
    const postApproveEdit = await callOp(ctx(agent), "idea.update", {
      id: agentIdea.num,
      summary: "Eigenmächtiges Umschreiben nach Freigabe.",
      tags: ["ops", "logs"],
      owner: member.handle,
    });
    expect("suggested" in postApproveEdit && postApproveEdit.suggested).toBe(
      true,
    );
    if ("suggested" in postApproveEdit) {
      expect(postApproveEdit.applied).toEqual(["tags", "owner"]);
      expect(postApproveEdit.waiting).toEqual(["summary"]);
    }
    const afterMixed = await callOp(ctx(), "idea.get", { id: agentIdea.num });
    expect(afterMixed.summary).toBe("Erster Entwurf durch Agent.");
    expect(afterMixed.tags).toEqual(["ops", "logs"]);
    expect(afterMixed.owner).toBe(member.handle);
    const postApproveInbox = await callOp(ctx(member), "inbox.list", {
      includeAllKinds: true,
    });
    expect(
      postApproveInbox.some(
        (i) => i.kind === "idea_suggestion" && i.idea === agentIdea.num,
      ),
    ).toBe(true);
    // Pure non-text edit by an agent still applies directly without a suggestion
    const pureMetaEdit = await callOp(ctx(agent), "idea.update", {
      id: agentIdea.num,
      tags: ["ops", "logs", "ki"],
    });
    expect("suggested" in pureMetaEdit).toBe(false);
    expect(
      (await callOp(ctx(), "idea.get", { id: agentIdea.num })).tags,
    ).toEqual(["ops", "logs", "ki"]);

    // Agent cannot decide or promote
    await expect(
      callOp(ctx(agent), "idea.decide", {
        id: agentIdea.num,
        decision: "bauen",
        reason: "anderes",
      }),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(
      callOp(ctx(agent), "idea.promote", {
        id: agentIdea.num,
        to: "project",
      }),
    ).rejects.toMatchObject({ code: "forbidden" });

    // Human-written idea: agent edit becomes a suggestion + inbox card
    const humanIdea = await callOp(ctx(owner), "idea.create", {
      title: "Menschliche Idee",
      summary: "Ursprüngliche Beschreibung.",
    });
    const editRes = await callOp(ctx(agent), "idea.update", {
      id: humanIdea.num,
      summary: "Verbesserte Kurzfassung durch Agent.",
    });
    expect("suggested" in editRes && editRes.suggested).toBe(true);
    // Original text stays untouched until human applies
    expect(
      (await callOp(ctx(), "idea.get", { id: humanIdea.num })).summary,
    ).toBe("Ursprüngliche Beschreibung.");

    const ownerInbox = await callOp(ctx(owner), "inbox.list", {
      includeAllKinds: true,
    });
    const suggestionCard = ownerInbox.find(
      (i) => i.kind === "idea_suggestion" && i.idea === humanIdea.num,
    );
    expect(suggestionCard?.ideaCommentId).toBeTruthy();

    await callOp(ctx(owner), "idea.suggestion.apply", {
      id: suggestionCard?.ideaCommentId as string,
    });
    expect(
      (await callOp(ctx(), "idea.get", { id: humanIdea.num })).summary,
    ).toBe("Verbesserte Kurzfassung durch Agent.");

    // Search finds idea by ref and text; prime mentions Ideenbörse
    const foundByRef = await callOp(ctx(), "search", {
      query: `I-${humanIdea.num}`,
    });
    expect(foundByRef.ideas.map((i) => i.num)).toContain(humanIdea.num);
    const foundByText = await callOp(ctx(), "search", {
      query: "Menschliche Idee",
    });
    expect(foundByText.ideas.map((i) => i.num)).toContain(humanIdea.num);

    const primed = await callOp(ctx(), "prime", {});
    expect(primed.ideen?.active).toBeGreaterThan(0);

    // Revert restores previous title
    const { events } = await invokeOpWithEvents(ctx(owner), "idea.update", {
      id: humanIdea.num,
      title: "Umbenannte Idee",
    });
    expect(events?.length).toBeGreaterThan(0);
    await callOp(ctx(owner), "history.revert", { id: events?.[0] as string });
    expect((await callOp(ctx(), "idea.get", { id: humanIdea.num })).title).toBe(
      "Menschliche Idee",
    );
  });

  it("extracts product ideas from meeting transcripts as Inbox suggestions (never direct writes)", async () => {
    const jobs: Promise<void>[] = [];
    const transcript =
      "Toni: Mir ist aufgefallen, dass unsere Spielgruppe vor jeder Probe die Lampen von Hand zählt. Eine Packliste mit Bildern wäre dafür praktisch. Jonas: Ja, und vielleicht noch etwas ganz anderes.";
    const extractor = new FakeExtractor({
      tasks: [],
      timeline: [],
      ideas: [
        {
          title: "Packliste für Bühnenlampen",
          summary:
            "Spielgruppen zählen alle Bühnenlampen bei jeder Probe von Hand.",
          evidence:
            "dass unsere Spielgruppe vor jeder Probe die Lampen von Hand zählt",
          confidence: 0.9,
        },
        {
          title: "Erlogene Idee ohne Zitat",
          summary: "Sollte ignoriert werden.",
          evidence: "Dieser Satz steht nicht im Transkript",
          confidence: 0.8,
        },
      ],
    });
    await callOp(
      ctx(owner, start, {
        extractor,
        background: (job) => jobs.push(job),
      }),
      "source.ingest",
      {
        kind: "transcript",
        title: "Montagsrunde",
        text: transcript,
      },
    );
    await Promise.all(jobs);

    // Proposed idea is NOT in normal idea.list yet
    const listed = await callOp(ctx(owner), "idea.list", {
      query: "Bühnenlampen",
    });
    expect(listed.length).toBe(0);

    // Appears in uploader's Inbox as idea_draft (and unbacked idea was skipped)
    const inbox = await callOp(ctx(owner), "inbox.list", {
      includeAllKinds: true,
    });
    const draftCards = inbox.filter((i) => i.kind === "idea_draft");
    expect(draftCards.length).toBe(1);
    expect(draftCards[0].title).toBe("Packliste für Bühnenlampen");
    expect(draftCards[0].ideaQuote).toContain("Spielgruppe");

    // Approving moves it onto the Ideenbörse in stage funke and clears Inbox card
    const approved = await callOp(ctx(owner), "idea.approve", {
      id: draftCards[0].idea as number,
    });
    expect(approved.draft).toBe(false);
    expect(approved.stage).toBe("funke");
    expect(
      (await callOp(ctx(owner), "idea.list", { query: "Bühnenlampen" })).length,
    ).toBe(1);
    expect(
      (await callOp(ctx(owner), "inbox.list", { includeAllKinds: true })).some(
        (i) => i.id === draftCards[0].id,
      ),
    ).toBe(false);
  });

  it("refuses parent-creation undo with dependents and restores evidence links when undoing assumption removal", async () => {
    const createRes = await invokeOpWithEvents(ctx(owner), "idea.create", {
      title: "Audit-geschützte Idee",
    });
    const idea = createRes.data as { id: string; num: number };
    const createEventId = createRes.events?.[0] as string;
    const voteEv = await invokeOpWithEvents(ctx(owner), "idea.vote", {
      id: idea.num,
    });
    const assumption = await callOp(ctx(owner), "assumption.add", {
      idea: idea.num,
      statement: "Kunden brauchen PDF-Export.",
      kind: "wollen",
    });
    const evidence = await callOp(ctx(owner), "evidence.add", {
      idea: idea.num,
      assumption: assumption.id,
      kind: "gespraech",
      text: "Drei Kunden fragten gezielt nach PDF.",
      verdict: "stuetzt",
      strength: "meinung",
    });

    // Undoing idea creation while vote, assumption and evidence exist is refused
    await expect(
      callOp(ctx(owner), "history.revert", { id: createEventId }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringMatching(/assumptions.*evidence.*votes|votes/),
    });

    // Removing assumption audits evidence unlinking; undoing removal restores both assumption and evidence link
    const removeRes = await invokeOpWithEvents(
      ctx(owner),
      "assumption.remove",
      { id: assumption.id },
    );
    const afterRemove = await callOp(ctx(owner), "evidence.list", {
      idea: idea.num,
    });
    expect(
      afterRemove.find((e) => e.id === evidence.id)?.assumptionId,
    ).toBeNull();

    await callOp(ctx(owner), "history.revert", {
      id: removeRes.events?.[0] as string,
    });
    const afterRevert = await callOp(ctx(owner), "evidence.list", {
      idea: idea.num,
    });
    expect(afterRevert.find((e) => e.id === evidence.id)?.assumptionId).toBe(
      assumption.id,
    );

    // Once all dependents are removed, undoing idea creation succeeds cleanly
    await callOp(ctx(owner), "evidence.remove", { id: evidence.id });
    await callOp(ctx(owner), "assumption.remove", { id: assumption.id });
    await callOp(ctx(owner), "history.revert", {
      id: voteEv.events?.[0] as string,
    });
    await callOp(ctx(owner), "history.revert", { id: createEventId });
    await expect(
      callOp(ctx(owner), "idea.get", { id: idea.num }),
    ).rejects.toMatchObject({ code: "not_found" });

    // Undoing an assumption's creation is refused while an experiment references it in assumptionIds
    const idea2 = await callOp(ctx(owner), "idea.create", {
      title: "Annahme-Experiment-Guard",
    });
    const assumpEv = await invokeOpWithEvents(ctx(owner), "assumption.add", {
      idea: idea2.num,
      statement: "Kunden wollen CSV-Import.",
      kind: "wollen",
    });
    const assump2 = assumpEv.data as { id: string };
    const { experiment: exp2 } = await callOp(ctx(owner), "experiment.create", {
      idea: idea2.num,
      playbook: "bekannte-fragen",
      assumptions: [assump2.id],
    });
    await expect(
      callOp(ctx(owner), "history.revert", {
        id: assumpEv.events?.[0] as string,
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringMatching(/experiments/i),
    });
    // Once unlinked from the experiment, undoing assumption creation succeeds
    await callOp(ctx(owner), "experiment.update", {
      id: exp2.id,
      assumptions: [],
    });
    await callOp(ctx(owner), "history.revert", {
      id: assumpEv.events?.[0] as string,
    });
    expect(
      (await callOp(ctx(owner), "idea.get", { id: idea2.num })).assumptions,
    ).toEqual([]);
  });

  it("prevents undo from reopening revealed rounds or exceeding ballot budget", async () => {
    const a = await callOp(ctx(owner), "idea.create", {
      title: "Runden-Idee A",
    });
    const b = await callOp(ctx(owner), "idea.create", {
      title: "Runden-Idee B",
    });
    const round = await callOp(ctx(owner), "idea.round.start", {
      minutes: 5,
      votesEach: 1,
    });
    await callOp(ctx(owner), "idea.round.vote", {
      roundId: round.id,
      idea: a.num,
    });
    const retractEv = await invokeOpWithEvents(ctx(owner), "idea.round.vote", {
      roundId: round.id,
      idea: a.num,
      remove: true,
    });
    // Voter spends the freed slot on idea B
    await callOp(ctx(owner), "idea.round.vote", {
      roundId: round.id,
      idea: b.num,
    });

    // Undoing the retraction must fail because ballot budget (1) is already used
    await expect(
      callOp(ctx(owner), "history.revert", {
        id: retractEv.events?.[0] as string,
      }),
    ).rejects.toMatchObject({ code: "conflict" });

    // Closing reveals the round; undoing the close must be refused
    const closeEv = await invokeOpWithEvents(ctx(owner), "idea.round.close", {
      id: round.id,
    });
    await expect(
      callOp(ctx(owner), "history.revert", {
        id: closeEv.events?.[0] as string,
      }),
    ).rejects.toMatchObject({ code: "conflict" });

    // Undoing an open round's creation is refused even when all ballots were retracted,
    // and unrevealed ballot events stay hidden from history.list and prime.
    const t2 = new Date(start.getTime() + 10_000);
    const beforeR2 = new Date(t2.getTime() - 1_000).toISOString();
    const round2Ev = await invokeOpWithEvents(
      ctx(owner, t2),
      "idea.round.start",
      {
        minutes: 5,
        votesEach: 1,
      },
    );
    const round2 = round2Ev.data as { id: string };
    await callOp(ctx(owner, t2), "idea.round.vote", {
      roundId: round2.id,
      idea: a.num,
    });
    await callOp(ctx(owner, t2), "idea.round.vote", {
      roundId: round2.id,
      idea: a.num,
      remove: true,
    });
    await expect(
      callOp(ctx(owner, t2), "history.revert", {
        id: round2Ev.events?.[0] as string,
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringMatching(/Close the round instead/i),
    });
    const histHidden = await callOp(ctx(member, t2), "history.list", {
      limit: 50,
    });
    expect(
      histHidden.some(
        (e) =>
          e.entity === "idea_round_vote" &&
          (e.after?.roundId === round2.id || e.before?.roundId === round2.id),
      ),
    ).toBe(false);
    const primeHidden = await callOp(ctx(member, t2), "prime", {
      since: beforeR2,
    });
    expect(
      primeHidden.changes?.some((c) => c.op === "idea.round.vote") ?? false,
    ).toBe(false);
    await callOp(ctx(owner, t2), "idea.round.close", { id: round2.id });
  });

  it("validates assumption ownership across experiment writes and requires state laeuft to conclude", async () => {
    const ideaA = await callOp(ctx(), "idea.create", { title: "Exp-Idee A" });
    const ideaB = await callOp(ctx(), "idea.create", { title: "Exp-Idee B" });
    const foreignAssumption = await callOp(ctx(), "assumption.add", {
      idea: ideaB.num,
      statement: "Fremde Annahme von Idee B",
      kind: "wollen",
    });

    // Draft experiment cannot be concluded before starting
    const { experiment: draft } = await callOp(ctx(), "experiment.create", {
      idea: ideaA.num,
      playbook: "bekannte-fragen",
    });
    await expect(
      callOp(ctx(), "experiment.conclude", {
        id: draft.id,
        result: "0/0",
        outcome: "unklar",
        learning: "Noch gar nicht gelaufen.",
      }),
    ).rejects.toMatchObject({ code: "conflict" });

    // experiment.update rejects assumptions belonging to another idea
    await expect(
      callOp(ctx(), "experiment.update", {
        id: draft.id,
        assumptions: [foreignAssumption.id],
      }),
    ).rejects.toMatchObject({ code: "validation" });

    // experiment.start on an idea rejects foreign assumptions
    await expect(
      callOp(ctx(), "experiment.start", {
        id: ideaA.num,
        playbook: "bekannte-fragen",
        assumptions: [foreignAssumption.id],
      }),
    ).rejects.toMatchObject({ code: "validation" });

    // A task pre-linked to a draft experiment does not suppress playbook step generation at start
    await callOp(ctx(), "task.create", {
      title: "Vorab-Notiz für Experiment",
      idea: ideaA.num,
      experiment: draft.id,
    });
    const started = await callOp(ctx(), "experiment.start", { id: draft.id });
    expect(started.tasks.length).toBeGreaterThanOrEqual(3);
    // Starting an already-running experiment does not duplicate tasks
    const secondStart = await callOp(ctx(), "experiment.start", {
      id: draft.id,
    });
    expect(secondStart.tasks.length).toBe(0);
  });

  it("keeps cleared due and revisit cards acknowledged until rescheduled", async () => {
    // 1. experiment_due: clearing acknowledges current dueOn; rescheduling notifies again
    const expIdea = await callOp(ctx(owner), "idea.create", {
      title: "Sweep-Experiment-Idee",
    });
    const { experiment: exp } = await callOp(ctx(owner), "experiment.start", {
      id: expIdea.num,
      playbook: "bekannte-fragen",
      dueOn: "2026-12-10",
    });
    await callOp(ctx(owner, afterDays(2)), "sweep", {});
    const inbox1 = await callOp(ctx(owner, afterDays(2)), "inbox.list", {
      includeAllKinds: true,
    });
    const dueCard = inbox1.find(
      (i) => i.kind === "experiment_due" && i.experimentId === exp.id,
    );
    expect(dueCard).toBeDefined();

    // User clicks "Erledigt" -> inbox.clear
    await callOp(ctx(owner, afterDays(2)), "inbox.clear", {
      id: dueCard?.id as string,
      action: "cleared",
    });
    // Next sweep does NOT recreate the card for the same due date
    await callOp(ctx(owner, afterDays(3)), "sweep", {});
    const inbox2 = await callOp(ctx(owner, afterDays(3)), "inbox.list", {
      includeAllKinds: true,
    });
    expect(
      inbox2.some(
        (i) => i.kind === "experiment_due" && i.experimentId === exp.id,
      ),
    ).toBe(false);

    // Rescheduling dueOn to 2026-12-15 -> sweep on 2026-12-15 notifies again
    await callOp(ctx(owner, afterDays(3)), "experiment.update", {
      id: exp.id,
      dueOn: "2026-12-15",
    });
    await callOp(ctx(owner, afterDays(7)), "sweep", {});
    const inbox3 = await callOp(ctx(owner, afterDays(7)), "inbox.list", {
      includeAllKinds: true,
    });
    expect(
      inbox3.some(
        (i) => i.kind === "experiment_due" && i.experimentId === exp.id,
      ),
    ).toBe(true);

    // 2. idea_revisit: clearing "kept_parked" acknowledges current cycle; new revisitOn notifies again
    const parkIdea = await callOp(ctx(owner), "idea.create", {
      title: "Sweep-Park-Idee",
    });
    await callOp(ctx(owner), "idea.decide", {
      id: parkIdea.num,
      decision: "geparkt",
      reason: "vertrieb_zu_schwer",
      learning: "Erst nach Messe sinnvoll.",
      revisitTrigger: "Nach Frühjahrsmesse",
      revisitOn: "2026-12-10",
    });
    await callOp(ctx(owner, afterDays(2)), "sweep", {});
    const rev1 = (
      await callOp(ctx(owner, afterDays(2)), "inbox.list", {
        includeAllKinds: true,
      })
    ).find((i) => i.kind === "idea_revisit" && i.idea === parkIdea.num);
    expect(rev1).toBeDefined();

    await callOp(ctx(owner, afterDays(2)), "inbox.clear", {
      id: rev1?.id as string,
      action: "kept_parked",
    });
    await callOp(ctx(owner, afterDays(3)), "sweep", {});
    expect(
      (
        await callOp(ctx(owner, afterDays(3)), "inbox.list", {
          includeAllKinds: true,
        })
      ).some((i) => i.kind === "idea_revisit" && i.idea === parkIdea.num),
    ).toBe(false);

    // Rescheduling revisitOn notifies again when that new date arrives
    await callOp(ctx(owner, afterDays(3)), "idea.decide", {
      id: parkIdea.num,
      decision: "geparkt",
      reason: "vertrieb_zu_schwer",
      learning: "Neuer Termin nach Herbstmesse.",
      revisitTrigger: "Nach Herbstmesse",
      revisitOn: "2026-12-16",
    });
    await callOp(ctx(owner, afterDays(8)), "sweep", {});
    expect(
      (
        await callOp(ctx(owner, afterDays(8)), "inbox.list", {
          includeAllKinds: true,
        })
      ).some((i) => i.kind === "idea_revisit" && i.idea === parkIdea.num),
    ).toBe(true);
  });

  it("derives task.ideaId from linked experiment and rejects conflicting idea links", async () => {
    const ideaA = await callOp(ctx(), "idea.create", { title: "Task-Link A" });
    const ideaB = await callOp(ctx(), "idea.create", { title: "Task-Link B" });
    const { experiment: expB } = await callOp(ctx(), "experiment.create", {
      idea: ideaB.num,
      playbook: "bekannte-fragen",
    });

    // Creating a task with conflicting idea + experiment is rejected
    await expect(
      callOp(ctx(), "task.create", {
        title: "Konflikt bei Create",
        idea: ideaA.num,
        experiment: expB.id,
      }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(ctx(), "task.create", {
        title: "Null-Idee mit Experiment",
        idea: null,
        experiment: expB.id,
      }),
    ).rejects.toMatchObject({ code: "validation" });

    // Updating a task previously linked to ideaA to link expB derives ideaB
    const task = await callOp(ctx(), "task.create", {
      title: "Aufgabe auf Idee A",
      idea: ideaA.num,
    });
    const updated = await callOp(ctx(), "task.update", {
      id: task.num,
      experiment: expB.id,
    });
    expect(updated.ideaId).toBe(ideaB.id);
    expect(updated.experimentId).toBe(expB.id);

    // Explicitly clearing or mismatching idea while experiment stays linked is rejected
    await expect(
      callOp(ctx(), "task.update", { id: task.num, idea: null }),
    ).rejects.toMatchObject({ code: "validation" });
    await expect(
      callOp(ctx(), "task.update", { id: task.num, idea: ideaA.num }),
    ).rejects.toMatchObject({ code: "validation" });
  });

  it("orders idea.list before applying limit when sorting by votes or wert", async () => {
    const tag = "s14-rank-test";
    const popular = await callOp(ctx(owner), "idea.create", {
      title: "Ältere Top-Idee",
      tags: [tag],
    });
    await callOp(ctx(owner), "idea.vote", { id: popular.num });
    await callOp(ctx(member), "idea.vote", { id: popular.num });
    await callOp(ctx(owner), "idea.rate", {
      id: popular.num,
      wert: 5,
      aufwand: 2,
      sicherheit: 4,
    });
    // Create 3 newer ideas with 0 votes and lower ratings
    for (let i = 1; i <= 3; i++) {
      await callOp(
        ctx(owner, new Date(start.getTime() + i * 60_000)),
        "idea.create",
        { title: `Neuere Idee ${i}`, tags: [tag] },
      );
    }

    const topByVotes = await callOp(ctx(), "idea.list", {
      tag,
      sort: "votes",
      limit: 1,
    });
    expect(topByVotes.map((i) => i.num)).toEqual([popular.num]);

    const topByWert = await callOp(ctx(), "idea.list", {
      tag,
      sort: "wert",
      limit: 1,
    });
    expect(topByWert.map((i) => i.num)).toEqual([popular.num]);
  });

  it("lets a playbook step follow the task rule: a person writes any length, the task keeps it whole", async () => {
    const title =
      "Mit sieben Bühnen sprechen, die ihr Lichtpult verleihen, und festhalten, wie sie Lampen zählen, Kisten packen und die Abholung planen";
    const body = "Wer zählt die Lampen und wo lagern die Kabel? "
      .repeat(20)
      .trim();
    expect(Array.from(title).length).toBeGreaterThan(120);
    expect(Array.from(body).length).toBeGreaterThan(800);
    await callOp(ctx(), "playbook.create", {
      slug: "buehnen-gespraeche",
      name: "Bühnen-Gespräche",
      whenToUse: "Wenn wir nicht wissen, wie Bühnen heute Lichtwechsel proben.",
      hypothesisTemplate: "Bühnen verlegen Lampenkabel.",
      metric: "Bühnen, die das Problem bestätigen",
      defaultThreshold: "3 von 5",
      typicalDurationDays: 7,
      steps: [
        {
          title,
          body,
          weight: "easy",
          defaultAssignee: "agent",
          dayOffset: 0,
        },
      ],
    });
    const stored = await callOp(ctx(), "playbook.get", {
      slug: "buehnen-gespraeche",
    });
    expect(stored.steps[0]).toMatchObject({ title, body });

    // An agent starts the experiment: the task carries the person's whole step.
    const idea = await callOp(ctx(), "idea.create", {
      title: "Lichtbuch für kleine Bühnen",
    });
    const started = await callOp(ctx(agent), "experiment.start", {
      id: `I-${idea.num}`,
      playbook: "buehnen-gespraeche",
      threshold: "3 von 5",
    });
    expect(started.tasks[0]).toMatchObject({ title, body });
  });

  it("exposes docs/ideen.md through docs.list and docs.get under name ideen", async () => {
    const listed = await callOp(ctx(), "docs.list", {});
    expect(listed).toContainEqual(expect.objectContaining({ name: "ideen" }));
    const doc = await callOp(ctx(), "docs.get", { name: "ideen" });
    expect(doc.name).toBe("ideen");
    expect(doc.markdown).toContain("idea.promote");
    expect(doc.markdown).toContain("zack_idea");
  });
});
