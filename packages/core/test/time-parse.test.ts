import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { type Actor, callOp, schema } from "../src/index.ts";
import { localInstant } from "../src/time/parse.ts";
import { parseTimePhrase, phraseWords } from "../src/time/phrase.ts";

// Tuesday, 8 December 2026.
const today = "2026-12-08";

describe("parseTimePhrase", () => {
  it.each([
    [
      "2h gestern Angebot Kunde X",
      { day: "2026-12-07", seconds: 7200, text: "Angebot Kunde X" },
    ],
    [
      "9 bis 11 Daily und Review",
      { start: "09:00", end: "11:00", text: "Daily und Review" },
    ],
    [
      "von 9:30 bis 11.15 Uhr Workshop",
      { start: "09:30", end: "11:15", text: "Workshop" },
    ],
    ["14-16 Angebot", { start: "14:00", end: "16:00", text: "Angebot" }],
    ["seit 9:30 Review", { start: "09:30", since: true, text: "Review" }],
    ["1,5 Std Telefonat", { seconds: 5400, text: "Telefonat" }],
    ["90 min Support", { seconds: 5400, text: "Support" }],
    ["1h30 Support", { seconds: 5400, text: "Support" }],
    ["1:45 Doku", { seconds: 6300, text: "Doku" }],
    ["eine halbe Stunde Daily", { seconds: 1800, text: "Daily" }],
    ["anderthalb Stunden Planung", { seconds: 5400, text: "Planung" }],
    ["zwei Stunden Planung", { seconds: 7200, text: "Planung" }],
    [
      "Montag 3h Migration",
      { day: "2026-12-07", seconds: 10800, text: "Migration" },
    ],
    ["Dienstag 1h Mails", { day: "2026-12-08", text: "Mails" }],
    ["letzten Dienstag 1h Mails", { day: "2026-12-01" }],
    ["am Fr 2h Tests", { day: "2026-12-04", seconds: 7200, text: "Tests" }],
    ["3.12. 2h für Flockentakt", { day: "2026-12-03", text: "Flockentakt" }],
    ["vorgestern 4h Z-12", { day: "2026-12-06", task: 12, text: "" }],
    ["2h #tonregal-app Login", { project: "tonregal-app", text: "Login" }],
    [
      "2h Abstimmung nicht abrechenbar",
      { billable: false, text: "Abstimmung" },
    ],
    ["Angebot Flockentakt", { text: "Angebot Flockentakt", dayNamed: false }],
  ])("%s", (input, expected) => {
    expect(parseTimePhrase(input, today)).toMatchObject(expected);
  });

  it("keeps ordinary words that look like day abbreviations", () => {
    const phrase = parseTimePhrase("so geht das mit Mo-Daten", today);
    expect(phrase).toMatchObject({ day: today, dayNamed: false });
  });

  it.each([
    [
      "2h yesterday proposal",
      { day: "2026-12-07", seconds: 7200, text: "proposal" },
    ],
    [
      "from 9:30 to 11 workshop",
      { start: "09:30", end: "11:00", text: "workshop" },
    ],
    ["since 9 review", { start: "09:00", since: true, text: "review" }],
    ["at 14 call", { start: "14:00", since: false, text: "call" }],
    ["half an hour daily", { seconds: 1800, text: "daily" }],
    [
      "last tuesday 1h mails",
      { day: "2026-12-01", seconds: 3600, text: "mails" },
    ],
    ["day before yesterday 4h Z-12", { day: "2026-12-06", task: 12 }],
    [
      "two hours planning not billable",
      { seconds: 7200, billable: false, text: "planning" },
    ],
  ])("reads English from the same grammar: %s", (input, expected) => {
    expect(parseTimePhrase(input, today, "en")).toMatchObject(expected);
  });

  it("has the same words for every language", () => {
    const shape = (words: object) =>
      Object.entries(words).map(([key, value]) => [
        key,
        Array.isArray(value) ? "list" : typeof value,
      ]);
    expect(shape(phraseWords.en)).toEqual(shape(phraseWords.de));
    expect(phraseWords.en.weekdays).toHaveLength(7);
    expect(phraseWords.en.shortDays).toHaveLength(7);
  });

  it("places local times correctly across the October DST change", () => {
    expect(
      new Date(
        localInstant("2026-10-25", "09:00", "Europe/Berlin"),
      ).toISOString(),
    ).toBe("2026-10-25T08:00:00.000Z");
    expect(
      new Date(
        localInstant("2026-10-24", "09:00", "Europe/Berlin"),
      ).toISOString(),
    ).toBe("2026-10-24T07:00:00.000Z");
  });
});

describe("time.phrase", () => {
  let database: Awaited<ReturnType<typeof createTestDb>>;
  let person: Actor;
  const ctx = (at = "2026-12-08T15:20:30+01:00") => ({
    db: database.db,
    actor: person,
    via: "api" as const,
    now: new Date(at),
    tz: "Europe/Berlin",
  });
  let offer: number;
  beforeAll(async () => {
    database = await createTestDb();
    [person] = await database.db
      .insert(schema.actor)
      .values([{ kind: "human", role: "owner", handle: "toni", name: "Toni" }])
      .returning();
    const client = await callOp(ctx(), "client.create", {
      name: "Töpferei Flockentakt",
    });
    await callOp(ctx(), "project.create", {
      slug: "flockentakt",
      name: "Töpferei Flockentakt",
      tier: "beratung",
      client: client.id,
      billable: true,
    });
    await callOp(ctx(), "project.create", {
      slug: "flockentakt-brennplan",
      name: "Brennplan",
      tier: "beratung",
      client: client.id,
    });
    await callOp(ctx(), "project.create", {
      slug: "firma",
      name: "Firma",
      tier: "firma",
    });
    offer = (
      await callOp(ctx(), "task.create", {
        title: "Angebot Brennplan überarbeiten",
        project: "flockentakt",
        assignee: "toni",
      })
    ).num;
    await callOp(ctx(), "time.add", {
      project: "firma",
      description: "Daily",
      start: "2026-12-07T08:45:00+01:00",
      end: "2026-12-07T09:15:00+01:00",
    });
    await callOp(ctx(), "time.add", {
      task: offer,
      description: "Angebot Brennplan überarbeiten",
      start: "2026-12-07T09:15:00+01:00",
      end: "2026-12-07T11:30:00+01:00",
    });
  }, 30000);
  afterAll(async () => {
    await database?.close();
  });

  it("starts a timer on what the person did before", async () => {
    const result = await callOp(ctx(), "time.phrase", { text: "Daily" });
    expect(result.action).toBe("start");
    expect(result.timer).toEqual({ project: "firma", description: "Daily" });
    expect(result.summary).toBe("Timer starten · Firma · Daily · intern");
  });

  it("finds the task from a word of its title and keeps the client words out of the text", async () => {
    const result = await callOp(ctx(), "time.phrase", {
      text: "2h gestern Angebot Flockentakt",
    });
    expect(result.action).toBe("add");
    expect(result.task?.num).toBe(offer);
    // Yesterday's last entry ended at 11:30, so the forgotten two hours follow it.
    expect(result.entry).toMatchObject({
      task: offer,
      start: "2026-12-07T10:30:00.000Z",
      end: "2026-12-07T12:30:00.000Z",
    });
    expect(result.summary).toBe(
      `2:00 · Gestern 11:30–13:30 · Töpferei Flockentakt · Z-${offer} Angebot Brennplan überarbeiten · Beratung · abrechenbar`,
    );
  });

  it("parses either input language independently of the preview language", async () => {
    const english = await callOp(ctx(), "time.phrase", {
      text: "9 bis 11 Launch notes",
      language: "en",
    });
    const german = await callOp(ctx(), "time.phrase", {
      text: "9 to 11 Launch notes",
      language: "de",
    });
    expect(english.action).toBe("add");
    expect(english.entry).toEqual(german.entry);
    expect(english.summary).toContain("Today 09:00–11:00");
    expect(german.summary).toContain("Heute 09:00–11:00");
  });

  it("adds an interval today with the words as the description", async () => {
    const result = await callOp(ctx(), "time.phrase", {
      text: "9 bis 11 Workshop Brennplan",
    });
    expect(result.entry).toEqual({
      project: "flockentakt-brennplan",
      description: "Workshop",
      start: "2026-12-08T08:00:00.000Z",
      end: "2026-12-08T10:00:00.000Z",
    });
    const saved = await callOp(ctx(), "time.add", result.entry ?? {});
    expect(saved.seconds).toBe(7200);
  });

  it("ends a duration logged for today now and backdates a timer with seit", async () => {
    const duration = await callOp(ctx(), "time.phrase", {
      text: "30 min Telefonat",
    });
    expect(duration.entry).toMatchObject({
      start: "2026-12-08T13:50:00.000Z",
      end: "2026-12-08T14:20:00.000Z",
    });
    const since = await callOp(ctx(), "time.phrase", {
      text: "seit 14 Uhr Daily",
    });
    expect(since.timer).toEqual({
      project: "firma",
      description: "Daily",
      at: "2026-12-08T13:00:00.000Z",
    });
  });

  it("asks for what is missing instead of guessing", async () => {
    const result = await callOp(ctx(), "time.phrase", {
      text: "gestern Angebot",
    });
    expect(result.action).toBeNull();
    expect(result.missing).toEqual(["Dauer oder Uhrzeit"]);
    expect(result.summary).toBe("Es fehlt noch Dauer oder Uhrzeit.");
  });

  it("names client, area and billing in the preview and offers other matches as rows", async () => {
    const result = await callOp(ctx(), "time.phrase", {
      text: "Kundenprojekt Flockentakt",
    });
    expect(result.action).toBe("start");
    expect(result.summary).toContain("Beratung");
    expect(result.project).toMatchObject({
      area: "Beratung",
      client: { name: "Töpferei Flockentakt" },
    });
    const portal = result.choices.find(
      (choice) =>
        choice.kind === "project" &&
        choice.project?.slug === "flockentakt-brennplan",
    );
    expect(portal).toMatchObject({
      kind: "project",
      label: "Brennplan",
      input: { project: "flockentakt-brennplan" },
    });
    expect(portal?.detail).toBe(
      "Töpferei Flockentakt · Brennplan · Beratung · intern",
    );
    expect(result.choices.length).toBeLessThanOrEqual(5);
    const started = await callOp(ctx(), "time.start", portal?.input ?? {});
    expect(started.entry.project?.slug).toBe("flockentakt-brennplan");
    await callOp(ctx(), "time.delete", { id: started.entry.id });
  });

  it("keeps room for projects when much recent work matches", async () => {
    const added = [];
    for (const [i, description] of [
      "Rückfragen",
      "Vertrag",
      "Telefonat",
      "Protokoll",
      "Entwurf",
    ].entries())
      added.push(
        await callOp(ctx(), "time.add", {
          project: "flockentakt",
          description,
          start: `2026-12-04T${10 + i}:00:00+01:00`,
          end: `2026-12-04T${10 + i}:30:00+01:00`,
        }),
      );
    const result = await callOp(ctx(), "time.phrase", {
      text: "Flockentakt",
    });
    expect(result.choices.length).toBe(5);
    expect(
      result.choices.filter((choice) => choice.kind === "project").length,
    ).toBeGreaterThanOrEqual(1);
    expect(
      result.choices.filter((choice) => choice.kind !== "project").length,
    ).toBeGreaterThanOrEqual(3);
    for (const entry of added)
      await callOp(ctx(), "time.delete", { id: entry.id });
  });

  it("keeps the timing of the phrase in every row", async () => {
    const result = await callOp(ctx(), "time.phrase", {
      text: "2h gestern Flockentakt",
    });
    expect(result.action).toBe("add");
    for (const choice of result.choices)
      expect(choice.input).toMatchObject({
        start: result.entry?.start,
        end: result.entry?.end,
      });
  });

  it("uses the given day for phrases that name none", async () => {
    const result = await callOp(ctx(), "time.phrase", {
      text: "13 bis 14 Daily",
      day: "2026-12-02",
    });
    expect(result.entry?.start).toBe("2026-12-02T12:00:00.000Z");
  });

  it("reads an English phrase in the same field", async () => {
    const duration = await callOp(ctx(), "time.phrase", {
      text: "2h yesterday Daily",
    });
    expect(duration).toMatchObject({ action: "add", day: "2026-12-07" });
    const interval = await callOp(ctx(), "time.phrase", {
      text: "9 to 11 yesterday Daily",
    });
    expect(interval.entry).toMatchObject({
      start: "2026-12-07T08:00:00.000Z",
      end: "2026-12-07T10:00:00.000Z",
    });
  });

  it.each([
    ["9 bis 9 gestern Daily", "ein Ende nach dem Start"],
    ["14 bis 14:75 Daily", "eine Uhrzeit, die es gibt (14:75)"],
    ["31.2. 1h Daily", "einen Tag, den es gibt (31.2.)"],
    ["29.3.2026 2:30 bis 4 Daily", "eine Uhrzeit, die es am 29.3. gibt"],
    [
      "25.10.2026 2:30 bis 4 Daily",
      "eine eindeutige Uhrzeit (am 25.10. gibt es 2:30 zweimal)",
    ],
  ])("asks instead of guessing a time: %s", async (text, missing) => {
    const result = await callOp(ctx(), "time.phrase", { text });
    expect(result.action).toBeNull();
    expect(result.missing).toContain(missing);
  });
});
