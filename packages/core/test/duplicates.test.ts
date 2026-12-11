import { and, eq, inArray, sql } from "drizzle-orm";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type OpContext,
  provisionActor,
  schema,
} from "../src/index.ts";
import { draftLimit } from "../src/ops/tasks.ts";
import { differentLabels, workThresholds } from "../src/similar.ts";

const start = new Date("2026-12-08T09:00:00Z");
let database: Awaited<ReturnType<typeof createTestDb>>;
let nela: Actor;
let jonas: Actor;
let takt: Actor;
const context = (actor: Actor, now = start): OpContext => ({
  db: database.db,
  actor,
  via: "api",
  now,
  tz: "Europe/Berlin",
});
const as = (actor: Actor) => (name: string, input: unknown) =>
  // biome-ignore lint/suspicious/noExplicitAny: the operation name picks the input type
  callOp(context(actor), name as any, input as any) as Promise<any>;

beforeAll(async () => {
  database = await createTestDb();
  const users = await database.db
    .insert(schema.user)
    .values([
      { id: "nela", name: "Nela Flock", email: "nela@example.test" },
      { id: "jonas", name: "Jonas Weber", email: "jonas@example.test" },
    ])
    .returning();
  nela = await provisionActor(database.db, users[0]);
  jonas = await provisionActor(database.db, users[1]);
  await as(nela)("agent.create", { handle: "takt", name: "Takt" });
  [takt] = await database.db
    .select()
    .from(schema.actor)
    .where(eq(schema.actor.handle, "takt"));
  for (const name of ["Flockenwinkel", "Papierstern", "Nordlicht"])
    await as(nela)("project.create", { name, tier: "firma" });
}, 30_000);
afterAll(async () => {
  await database?.close();
});

/** What the duplicate checks compare: pg_trgm on lower-cased text. */
async function similarity(a: string, b: string) {
  const { rows } = await database.db.execute<{ score: number }>(
    sql`select similarity(lower(${a}), lower(${b})) as score`,
  );
  return Number(rows[0].score);
}

describe("trigram similarity", () => {
  it("separates reworded twins from other steps at 0.6", async () => {
    expect(
      await similarity(
        "Musterkarten-Fotos in Papierstern ablegen",
        "Fotos der Musterkarten im Papierstern ablegen",
      ),
    ).toBeCloseTo(0.822, 3);
    expect(await similarity("Jour fixe", "Jour-fixe")).toBe(1);
    const twins = [
      ["Exportdatum falsch formatiert", "Datum im Export falsch formatiert"],
      [
        "Rechnungsvorlage Flockenwinkel fertig machen",
        "Rechnungsvorlage für Flockenwinkel fertigstellen",
      ],
      [
        "Nordlicht anrufen wegen Zahlungsweise",
        "Nordlicht zur Zahlungsweise anrufen",
      ],
      ["Ticket-Format prüfen", "Ticket-Exportformat prüfen"],
    ];
    for (const [a, b] of twins)
      expect(await similarity(a, b), `${a} / ${b}`).toBeGreaterThanOrEqual(
        workThresholds.title,
      );
    const different = [
      [
        "Angebot für Flockenwinkel schreiben",
        "Rechnung an Flockenwinkel schicken",
      ],
      ["Angebot Flockenwinkel schicken", "Angebot Flockenwinkel nachfassen"],
      [
        "Termin mit Flockenwinkel vereinbaren",
        "Termin mit Flockenwinkel absagen",
      ],
      [
        "Musterkarten an Flockenwinkel verschicken",
        "Musterkarten für Flockenwinkel drucken",
      ],
    ];
    for (const [a, b] of different)
      expect(await similarity(a, b), `${a} / ${b}`).toBeLessThan(
        workThresholds.title,
      );
  });
});

describe("an agent looks before it creates a task", () => {
  it("reads the same date written with and without a leading zero as the same work", async () => {
    const first = await as(nela)("task.create", {
      title: "Abnahmeprotokoll für Termin am 09.12.2026",
      project: "papierstern",
    });
    await expect(
      as(takt)("task.create", {
        title: "Abnahmeprotokoll für Termin am 9.12.2026",
        project: "papierstern",
        assignee: "nela",
        confirmed: true,
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining(`Z-${first.num} `),
    });
    expect(differentLabels("Protokoll 03", "Protokoll 3")).toBe(false);
    expect(differentLabels("Protokoll 3", "Protokoll 4")).toBe(true);
  });

  it("does not let its own record stand in for the confirmed task its person asked for", async () => {
    const note = await as(takt)("task.create", {
      title: "Druckfreigabe für Papierstern einholen",
      project: "papierstern",
    });
    expect(note.status).toBe("draft");
    const asked = await as(takt)("task.create", {
      title: "Druckfreigabe für Papierstern einholen",
      project: "papierstern",
      assignee: "nela",
      confirmed: true,
    });
    expect(asked).toMatchObject({ status: "todo" });
    expect(asked.num).not.toBe(note.num);
    // Nor is its own record refused by a person's open task.
    const work = await as(nela)("task.create", {
      title: "Farbproben für Papierstern bestellen",
      project: "papierstern",
    });
    const own = await as(takt)("task.create", {
      title: "Farbproben für den Papierstern bestellen",
      project: "papierstern",
    });
    expect(own).toMatchObject({ status: "draft" });
    expect(own.num).not.toBe(work.num);
    // A second record that reads like the first is still refused.
    await expect(
      as(takt)("task.create", {
        title: "Farbproben fürs Papierstern bestellen",
        project: "papierstern",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
  });

  it("is refused a reworded twin, with the existing task, its status and owner named", async () => {
    const existing = await as(nela)("task.create", {
      title: "Musterkarten-Fotos in Papierstern ablegen",
      project: "papierstern",
      assignee: "jonas",
    });
    const attempt = as(takt)("task.create", {
      title: "Fotos der Musterkarten im Papierstern ablegen",
      project: "papierstern",
      assignee: "nela",
      confirmed: true,
    });
    await expect(attempt).rejects.toMatchObject({
      code: "conflict",
      message: `Z-${existing.num} "Musterkarten-Fotos in Papierstern ablegen" (todo, @jonas) looks like the same work. Nothing created.`,
      hint: `Comment on Z-${existing.num} or update its Stand instead. If yours is different work, create it again with notDuplicateOf: [${existing.num}].`,
    });
    // Without a project, every project's open work is compared.
    await expect(
      as(takt)("task.create", {
        title: "Fotos der Musterkarten im Papierstern ablegen",
        assignee: "nela",
        confirmed: true,
      }),
    ).rejects.toMatchObject({ code: "conflict" });
    // Named as checked, it goes through.
    const different = await as(takt)("task.create", {
      title: "Fotos der Musterkarten im Papierstern ablegen",
      project: "papierstern",
      notDuplicateOf: [`Z-${existing.num}`],
    });
    expect(different.num).not.toBe(existing.num);
  });

  it("files distinct commitments with the same meeting citation", async () => {
    const body =
      "Zusage aus dem Jour fixe Flockenwinkel am 2026-12-09 (Notizen von Nela).";
    const create = (title: string, assignee = "nela") =>
      as(takt)("task.create", {
        title,
        body,
        assignee,
        confirmed: true,
        project: "flockenwinkel",
      });
    await expect(
      create("Angebot an Flockenwinkel schicken (bis Freitag 11.12.)"),
    ).resolves.toHaveProperty("num");
    const call = await create("Nordlicht anrufen");
    await expect(create("CSV-Export bauen", "takt")).resolves.toHaveProperty(
      "num",
    );
    await expect(create("Nordlicht nochmal anrufen")).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining(`Z-${call.num}`),
    });
  });

  it("separates commitments that cite the same meeting in different sentences", async () => {
    const create = (title: string, body: string) =>
      as(takt)("task.create", {
        title,
        body,
        assignee: "nela",
        confirmed: true,
        project: "nordlicht",
      });
    const offer = await create(
      "Angebot an Flockenwinkel schicken",
      "Zusage von Nela im Jour fixe 2026-12-09: Angebot bis Freitag an Flockenwinkel.",
    );
    const call = create(
      "Nordlicht anrufen",
      "Zusage von Nela im Jour fixe 2026-12-09 (Flockenwinkel). Anlass laut Notizen nicht festgehalten.",
    );
    await expect(call).resolves.not.toMatchObject({ num: offer.num });
    await expect(
      create(
        "CSV-Export für die Musterkarten bauen",
        "Im Jour fixe 2026-12-09 zugesagt: @takt baut den CSV-Export. Ansatz im Repo (export.ts, export.test.ts, musterkarten.json). Zusammenhang mit der DATEV-Format-Prüfung durch Jonas klären.",
      ),
    ).resolves.toHaveProperty("num");
  });

  it("separates the work from a shared multi-sentence block quote", async () => {
    const quote =
      "> We discussed the test harness. The fixture has three old sample rows. The synthetic rows are available until Friday.";
    const project = "nordlicht";
    const assignee = "nela";
    const offer = (title: string, work: string) =>
      as(takt)("task.create", {
        title,
        body: `${work}\n${quote}`,
        project,
        assignee,
        confirmed: true,
      });
    await expect(
      offer("Test CSV parsing", "Check quoting on import."),
    ).resolves.toHaveProperty("num");
    await expect(
      offer("Check PDF layout", "Verify page margins."),
    ).resolves.toHaveProperty("num");
  });

  it("is refused a twin whose body says the same in other words", async () => {
    const existing = await as(nela)("task.create", {
      title: "PDF-Musterkarten",
      body: "Warum: Flockenwinkel will ab Januar nur noch PDF-Musterkarten.\nWas fehlt: Export der Karten als PDF.\nNächster Schritt: PDF-Vorlage bauen.\n> Quelle: Jour fixe vom 9. Dezember.",
      project: "flockenwinkel",
    });
    await expect(
      as(takt)("task.create", {
        title: "Umstellung auf PDF",
        body: "Warum: Ab Januar will Flockenwinkel die Musterkarten nur als PDF.\nWas fehlt: PDF-Export der Karten.\nNächster Schritt: Vorlage für PDF bauen.\n> Quelle: Jour fixe vom 9. Dezember.",
        project: "flockenwinkel",
        assignee: "nela",
        confirmed: true,
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message: expect.stringContaining(`Z-${existing.num}`),
    });
  });

  it("files two different tasks about the same customer", async () => {
    await as(nela)("task.create", {
      title: "Angebot für Flockenwinkel schreiben",
      body: "Warum: Flockenwinkel fragt nach Preisen für 500 Karten.\nWas fehlt: Staffelpreise.\nNächster Schritt: Angebot schicken.",
      project: "flockenwinkel",
    });
    const other = await as(takt)("task.create", {
      title: "Rechnung an Flockenwinkel schicken",
      body: "Warum: Die Novemberlieferung ist raus.\nWas fehlt: die Rechnung.\nNächster Schritt: Rechnung aus der Vorlage erstellen.",
      project: "flockenwinkel",
    });
    expect(other).not.toHaveProperty("similar");
    expect(other.status).toBe("draft");
  });

  it("never stops a person, who sees what looks similar", async () => {
    const mine = await as(jonas)("task.create", {
      title: "Fotos der Musterkarten in den Papierstern legen",
      project: "papierstern",
    });
    expect(mine.status).toBe("todo");
    expect(mine.similar).toContainEqual(
      expect.objectContaining({
        title: "Musterkarten-Fotos in Papierstern ablegen",
        status: "todo",
        assignee: "jonas",
        project: "papierstern",
      }),
    );
  });

  it("is not compared with closed work", async () => {
    const done = await as(nela)("task.create", {
      title: "Logo-Dateien bei Nordlicht anfragen",
      project: "nordlicht",
    });
    await as(nela)("task.status", { id: done.num, status: "done" });
    const again = await as(takt)("task.create", {
      title: "Logo-Dateien bei Nordlicht anfragen",
      project: "nordlicht",
    });
    expect(again.num).not.toBe(done.num);
  });
});

describe("an agent looks before it records a timeline entry", () => {
  it("does not count the entry Zack writes when a task closes", async () => {
    const task = await as(nela)("task.create", {
      title: "Abnahme der Nordlicht-Website",
      project: "nordlicht",
    });
    await as(nela)("task.status", {
      id: task.num,
      status: "done",
      note: "Abgenommen im Termin.",
    });
    const meeting = await as(takt)("timeline.add", {
      project: "nordlicht",
      title: "Abnahme der Nordlicht-Website",
      kind: "meeting",
      body: "Kunde hat abgenommen; Rechnung geht am Freitag raus.",
    });
    expect(meeting).toMatchObject({ kind: "meeting" });
    expect(meeting).not.toHaveProperty("similar");
  });

  it("is refused the same event on the same project and day, not on another day", async () => {
    const first = await as(nela)("timeline.add", {
      project: "flockenwinkel",
      title: "Jour fixe",
      kind: "meeting",
      at: "2026-12-08T08:00:00Z",
    });
    await expect(
      as(takt)("timeline.add", {
        project: "flockenwinkel",
        title: "Jour-fixe",
        kind: "meeting",
        body: "Entschieden: Musterkarten ab Januar nur als PDF.",
      }),
    ).rejects.toMatchObject({
      code: "conflict",
      message:
        '"Jour fixe" (meeting, @nela) is already on the flockenwinkel timeline for 2026-12-08. Nothing added.',
      hint: `Put what is new into the task or page it concerns. If yours is a different event, add it again with notDuplicateOf: ["${first.id}"].`,
    });
    const nextWeek = await as(takt)("timeline.add", {
      project: "flockenwinkel",
      title: "Jour fixe",
      kind: "meeting",
      at: "2026-12-15T08:00:00Z",
    });
    expect(nextWeek.id).not.toBe(first.id);
    const elsewhere = await as(takt)("timeline.add", {
      project: "papierstern",
      title: "Jour fixe",
      kind: "meeting",
    });
    expect(elsewhere.id).not.toBe(first.id);
    const named = await as(takt)("timeline.add", {
      project: "flockenwinkel",
      title: "Jour fixe",
      kind: "meeting",
      notDuplicateOf: [first.id],
    });
    expect(named.id).not.toBe(first.id);
    // A person is never stopped and sees what is already there.
    const person = await as(jonas)("timeline.add", {
      project: "flockenwinkel",
      title: "Jour Fixe",
      kind: "note",
    });
    expect(person.similar.map(({ id }: { id: string }) => id)).toContain(
      first.id,
    );
  });

  it("finds timeline entries with search", async () => {
    await as(nela)("timeline.add", {
      project: "nordlicht",
      title: "Telefonat Zahlungsweise",
      body: "Nordlicht zahlt nur per Rechnung, nie per Lastschrift.",
      kind: "call",
    });
    const { timeline } = await as(takt)("search", { query: "Lastschrift" });
    expect(timeline).toEqual([
      expect.objectContaining({
        title: "Telefonat Zahlungsweise",
        kind: "call",
        project: "nordlicht",
      }),
    ]);
  });
});

describe("timeline entries in search", () => {
  it("finds an entry on no project and hides a dormant project's until asked", async () => {
    // Extraction files an entry on no project when the meeting names none.
    await database.db.insert(schema.timelineEntry).values({
      title: "Gespräch Bürogemeinschaft",
      body: "Die Bürogemeinschaft teilt sich künftig den Laminierer.",
      kind: "call",
      at: start.toISOString(),
      actorId: nela.id,
    });
    await as(nela)("project.create", { name: "Schlummerhaus", tier: "firma" });
    await as(nela)("timeline.add", {
      project: "schlummerhaus",
      title: "Notiz Laminierer",
      body: "Der Laminierer bleibt im Lager.",
      kind: "note",
    });
    await database.db
      .update(schema.project)
      .set({ dormantAt: start.toISOString() })
      .where(eq(schema.project.slug, "schlummerhaus"));
    const { timeline } = await as(takt)("search", { query: "Laminierer" });
    expect(timeline).toEqual([
      expect.objectContaining({
        title: "Gespräch Bürogemeinschaft",
        project: null,
      }),
    ]);
    const all = await as(takt)("search", {
      query: "Laminierer",
      includeArchived: true,
    });
    expect(
      all.timeline.map(({ title }: { title: string }) => title).sort(),
    ).toEqual(["Gespräch Bürogemeinschaft", "Notiz Laminierer"]);
  });
});

describe("what one agent may leave waiting for one person", () => {
  const items = [
    "Lieferantenliste aktualisieren",
    "Messestand für März reservieren",
    "Steuerberater wegen Umsatzsteuer kontaktieren",
    "Newsletter-Entwurf korrigieren",
    "Kaffeemaschine entkalken lassen",
    "Domainverlängerung bezahlen",
    "Druckerei nach Papiermustern fragen",
    "Urlaubsplanung Januar abstimmen",
    "Server-Backup testen",
    "Visitenkarten nachbestellen",
    "Praktikumsstelle ausschreiben",
    "Reisekosten November abrechnen",
    "Versandkartons bestellen",
    "Impressum prüfen",
    "Fotoshooting buchen",
    "Bankkonto Zugang erneuern",
    "Mietvertrag Lager kündigen",
    "Präsentation für Kickoff gestalten",
    "Kundenumfrage auswerten",
    "Lizenz für Schriftart kaufen",
    "Glasfaseranschluss beantragen",
    "Weihnachtsgrüße verschicken",
    "Archivordner digitalisieren",
    "Feuerlöscher warten lassen",
    "Social-Media-Kalender füllen",
  ];

  it("leaves at most 10 drafts; the rest is refused with where it belongs, and confirmed work still lands", async () => {
    const refused: { message: string; hint?: string }[] = [];
    const drafts: number[] = [];
    for (const title of items) {
      const result = await as(takt)("task.create", {
        title,
        assignee: "nela",
      }).catch((error) => {
        refused.push(error);
        return undefined;
      });
      if (result) drafts.push(result.num);
    }
    expect(drafts).toHaveLength(draftLimit);
    expect(refused).toHaveLength(items.length - draftLimit);
    for (const error of refused)
      expect(error).toMatchObject({
        code: "conflict",
        message: "@nela already has 10 open drafts from you. Nothing created.",
        hint: "Put further items where they belong instead: what was decided into the meeting entry on the project timeline, facts into the page they concern, your own work into your own task. Or wait until @nela has looked at the drafts.",
      });
    const waiting = await database.db
      .select()
      .from(schema.task)
      .where(
        and(
          eq(schema.task.creatorId, takt.id),
          eq(schema.task.assigneeId, nela.id),
          eq(schema.task.status, "draft"),
        ),
      );
    expect(waiting).toHaveLength(draftLimit);

    // Work Nela asked for is no draft: it lands open in her list.
    const confirmed = [
      "Angebot an Papierstern bis Freitag schicken",
      "Nordlicht wegen Lastschrift zurückrufen",
      "Kalender für das erste Quartal blocken",
    ];
    for (const title of confirmed)
      await as(takt)("task.create", {
        title,
        assignee: "nela",
        confirmed: true,
      });
    const list = await as(nela)("task.list", { mine: true });
    for (const title of confirmed)
      expect(list).toContainEqual(
        expect.objectContaining({ title, status: "todo" }),
      );

    // Another person's pile is counted on its own, and a person is never limited.
    const forJonas = await as(takt)("task.create", {
      title: "Bürostühle für das Team vergleichen",
      assignee: "jonas",
    });
    expect(forJonas.status).toBe("draft");

    // Once Nela answers one, there is room for one more.
    await as(nela)("task.approve", { id: drafts[0] });
    const after = await as(takt)("task.create", {
      title: items[draftLimit],
      assignee: "nela",
    });
    expect(after.status).toBe("draft");
    await expect(
      as(takt)("task.create", {
        title: items[draftLimit + 1],
        assignee: "nela",
      }),
    ).rejects.toMatchObject({ code: "conflict" });
  });

  it("files ten of a 25-item import, names the other fifteen, files no twin when sent again, and leaves nothing to revive", async () => {
    await as(jonas)("agent.create", { handle: "sammler", name: "Sammler" });
    const [sammler] = await database.db
      .select()
      .from(schema.actor)
      .where(eq(schema.actor.handle, "sammler"));
    const [source] = await database.db
      .insert(schema.source)
      .values({
        kind: "transcript",
        title: "Messeplanung lang",
        text: "Fünfundzwanzig Punkte für die Messe.",
        status: "ready",
        occurredAt: start.toISOString(),
        createdBy: sammler.id,
        meta: {},
      })
      .returning();
    const tasks = Array.from({ length: 25 }, (_, i) => ({
      title: `Messepunkt ${i + 1} klären`,
    }));
    const titles = (from: number, to: number) =>
      tasks.slice(from, to).map(({ title }) => title);
    const importAll = () =>
      as(sammler)("doc.import", {
        label: "Messeplanung lang",
        sourceId: source.id,
        tasks,
      });
    const meta = async () =>
      (
        await database.db
          .select()
          .from(schema.source)
          .where(eq(schema.source.id, source.id))
      )[0].meta;

    const first = await importAll();
    expect(first.tasks).toHaveLength(draftLimit);
    expect(first.stats.heldBackTasks).toBe(15);
    const note = `15 not filed as drafts: @jonas already has ${draftLimit} open drafts from this agent. Not filed: ${titles(10, 25).join("; ")}.`;
    expect(first.heldBack).toBe(note);
    expect(await meta()).toMatchObject({ heldBack: note });
    expect(await meta()).not.toHaveProperty("pendingTasks");

    // Jonas accepts two; the same import again finds all ten.
    for (const num of first.tasks.slice(0, 2))
      await as(jonas)("task.approve", { id: num });
    const again = await importAll();
    expect(again.alreadyThere).toHaveLength(draftLimit);
    expect(again.alreadyThere).toContain(
      `Messepunkt 1 klären: already there: Z-${first.tasks[0]}`,
    );
    expect(again.tasks).toHaveLength(2);
    expect(again.stats.heldBackTasks).toBe(13);
    const filed = await database.db
      .select({ title: schema.task.title })
      .from(schema.task)
      .where(eq(schema.task.sourceId, source.id));
    for (const title of titles(0, 10))
      expect(filed.filter((task) => task.title === title)).toHaveLength(1);
    expect(await meta()).toMatchObject({
      heldBack: expect.stringMatching(/^13 not filed/),
    });

    // Reverting it leaves no store and no door to file the rest from.
    const [event] = await database.db
      .select({ id: schema.event.id })
      .from(schema.event)
      .where(
        and(
          eq(schema.event.op, "doc.import"),
          eq(schema.event.entityId, again.importId),
        ),
      );
    await as(nela)("history.revert", { id: event.id });
    const open = await database.db
      .select({ num: schema.task.num })
      .from(schema.task)
      .where(
        and(
          eq(schema.task.importId, again.importId),
          inArray(schema.task.status, ["draft", "todo"]),
        ),
      );
    expect(open).toEqual([]);
    expect(await meta()).not.toHaveProperty("pendingTasks");
    await expect(
      as(sammler)("source.retry", { id: source.id, heldBack: true }),
    ).rejects.toMatchObject({ code: "validation" });
  });
});

describe("a workspace with many open tasks", () => {
  it("still compares a body with every open task when no project is named", async () => {
    const body =
      "Für die Hausmesse brauchen wir zwei Stehtische, eine Kabeltrommel und Namensschilder für alle Gäste.";
    const old = await as(nela)("task.create", {
      title: "Hausmesse ausstatten",
      body,
    });
    const filler = await database.db
      .insert(schema.task)
      .values(
        Array.from({ length: 600 }, (_, i) => ({
          title: `Füllaufgabe ${i}`,
          status: "todo" as const,
          creatorId: nela.id,
        })),
      )
      .returning({ id: schema.task.id });
    try {
      // An identical body under a reworded title is the same work.
      await expect(
        as(takt)("task.create", {
          title: "Ausstattung für die Gäste besorgen",
          body,
          assignee: "nela",
          confirmed: true,
        }),
      ).rejects.toMatchObject({
        code: "conflict",
        message: expect.stringContaining(`Z-${old.num} `),
      });
    } finally {
      await database.db.delete(schema.task).where(
        inArray(
          schema.task.id,
          filler.map(({ id }) => id),
        ),
      );
    }
  });
});
