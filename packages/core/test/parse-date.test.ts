import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import { type Actor, callOp, schema } from "../src/index.ts";
import {
  datesInText,
  dateVocabulary,
  parseNaturalDate,
} from "../src/time/parse-date.ts";

// Reference: Tuesday, 2026-12-08 10:00 Europe/Berlin (09:00 UTC)
const NOW = new Date("2026-12-08T09:00:00Z");

describe("parseNaturalDate", () => {
  it("parses German relative days, weekdays and clock times", () => {
    expect(
      parseNaturalDate("Angebot schicken morgen", { now: NOW }),
    ).toMatchObject({
      cleanText: "Angebot schicken",
      today: "2026-12-08",
      match: {
        raw: "morgen",
        kind: "date",
        label: "Morgen",
        date: "2026-12-09",
        time: null,
        recurrence: null,
      },
    });

    expect(
      parseNaturalDate("Demo mit Bühne morgen 14 Uhr", { now: NOW }),
    ).toMatchObject({
      cleanText: "Demo mit Bühne",
      match: {
        raw: "morgen 14 Uhr",
        kind: "date",
        label: "Morgen, 14:00",
        date: "2026-12-09",
        time: "14:00",
      },
    });

    expect(parseNaturalDate("Vertrag prüfen fr", { now: NOW })).toMatchObject({
      cleanText: "Vertrag prüfen",
      match: {
        raw: "fr",
        kind: "date",
        date: "2026-12-11",
        time: null,
      },
    });

    expect(
      parseNaturalDate("Rechnung klären am Freitag 14:00", { now: NOW }),
    ).toMatchObject({
      cleanText: "Rechnung klären",
      match: {
        raw: "am Freitag 14:00",
        kind: "date",
        date: "2026-12-11",
        time: "14:00",
      },
    });

    expect(parseNaturalDate("Rückruf 14:00", { now: NOW })).toMatchObject({
      cleanText: "Rückruf",
      match: {
        raw: "14:00",
        kind: "date",
        label: "Heute, 14:00",
        date: "2026-12-08",
        time: "14:00",
      },
    });

    expect(
      parseNaturalDate("Steuerberater in 3 Tagen", { now: NOW }),
    ).toMatchObject({
      cleanText: "Steuerberater",
      match: {
        raw: "in 3 Tagen",
        kind: "date",
        date: "2026-12-11",
      },
    });

    expect(
      parseNaturalDate("Roadmap nächste Woche", { now: NOW }),
    ).toMatchObject({
      cleanText: "Roadmap",
      match: {
        raw: "nächste Woche",
        kind: "date",
        date: "2026-12-14",
        range: { from: "2026-12-14", to: "2026-12-20" },
      },
    });
  });

  it("parses recurrence rules in German and English", () => {
    expect(
      parseNaturalDate("Wochenbericht jeden Montag", { now: NOW }),
    ).toMatchObject({
      cleanText: "Wochenbericht",
      match: {
        raw: "jeden Montag",
        kind: "recurrence",
        label: "Jeden Montag",
        date: "2026-12-14",
        recurrence: { weekdays: [1], everyWeeks: 1, time: "09:00" },
      },
    });

    expect(
      parseNaturalDate("Standup jeden Freitag 9 Uhr", { now: NOW }),
    ).toMatchObject({
      cleanText: "Standup",
      match: {
        raw: "jeden Freitag 9 Uhr",
        kind: "recurrence",
        label: "Jeden Freitag, 09:00",
        date: "2026-12-11",
        time: "09:00",
        recurrence: { weekdays: [5], everyWeeks: 1, time: "09:00" },
      },
    });

    expect(
      parseNaturalDate("Sync every Monday 2pm", { now: NOW }),
    ).toMatchObject({
      cleanText: "Sync",
      match: {
        kind: "recurrence",
        time: "14:00",
        recurrence: { weekdays: [1], everyWeeks: 1, time: "14:00" },
      },
    });
  });

  it("parses history ranges and explicit calendar dates", () => {
    expect(parseNaturalDate("letzte Woche", { now: NOW })).toMatchObject({
      cleanText: "",
      match: {
        kind: "range",
        label: "Letzte Woche",
        date: null,
        range: { from: "2026-11-30", to: "2026-12-06" },
      },
    });

    expect(parseNaturalDate("last week", { now: NOW })).toMatchObject({
      match: {
        kind: "range",
        label: "Letzte Woche",
        range: { from: "2026-11-30", to: "2026-12-06" },
      },
    });

    expect(parseNaturalDate("diesen Monat", { now: NOW })).toMatchObject({
      match: {
        kind: "range",
        label: "Dieser Monat",
        range: { from: "2026-12-01", to: "2026-12-31" },
      },
    });

    expect(parseNaturalDate("November", { now: NOW })).toMatchObject({
      match: {
        kind: "range",
        label: "November",
        range: { from: "2026-11-01", to: "2026-11-30" },
      },
    });

    expect(parseNaturalDate("Abgabe 15.12.", { now: NOW })).toMatchObject({
      cleanText: "Abgabe",
      match: {
        kind: "date",
        date: "2026-12-15",
      },
    });

    expect(
      parseNaturalDate("Call tomorrow 2:30pm", { now: NOW }),
    ).toMatchObject({
      cleanText: "Call",
      match: {
        kind: "date",
        date: "2026-12-09",
        time: "14:30",
      },
    });
  });

  it("avoids false positives on German 'so', URLs, emails and tokens", () => {
    expect(
      parseNaturalDate("Das passt so nicht wirklich", { now: NOW }).match,
    ).toBeNull();
    expect(
      parseNaturalDate("https://example.com/fr/morgen prüfen", { now: NOW })
        .match,
    ).toBeNull();
    expect(
      parseNaturalDate("Aufgabe für @morgen #fr erledigen", { now: NOW }).match,
    ).toBeNull();
    expect(
      parseNaturalDate("Version 2.12 veröffentlichen", { now: NOW }).match,
    ).toBeNull();
  });

  it("keeps offsets right after emoji and reads am/pm whole", () => {
    const text = "https://example.test/📌 morgen Anruf";
    const parsed = parseNaturalDate(text, { now: NOW });
    expect(parsed.match?.raw).toBe("morgen");
    expect(text.slice(parsed.match?.start, parsed.match?.end)).toBe("morgen");
    expect(parsed.cleanText).toBe("https://example.test/📌 Anruf");

    expect(
      parseNaturalDate("call morgen 3:30 pm", { now: NOW }).match,
    ).toMatchObject({ raw: "morgen 3:30 pm", time: "15:30" });
  });

  it("reads a day part as that day and refuses two different days", () => {
    expect(
      parseNaturalDate("Anruf heute morgen", { now: NOW }).match,
    ).toMatchObject({ raw: "heute morgen", date: "2026-12-08" });
    expect(
      parseNaturalDate("Anruf morgen abend", { now: NOW }).match,
    ).toMatchObject({ raw: "morgen abend", date: "2026-12-09" });
    expect(
      parseNaturalDate("Bericht morgen oder Freitag", { now: NOW }).match,
    ).toBeNull();
  });

  it("does not let a bare time name a day for the write verifier", () => {
    expect([...datesInText("Fix report at 14:00", "2026-12-08")]).toEqual([]);
    expect(datesInText("Fix report tomorrow at 14:00", "2026-12-08")).toContain(
      "2026-12-09",
    );
  });

  it("formats labels per locale and shares vocabulary with datesInText", () => {
    expect(Object.keys(dateVocabulary).sort()).toEqual(["de", "en"]);
    expect(
      parseNaturalDate("Call tomorrow 2:30pm", { now: NOW, locale: "en" }),
    ).toMatchObject({
      cleanText: "Call",
      match: {
        label: "Tomorrow, 14:30",
        date: "2026-12-09",
        time: "14:30",
      },
    });
    expect(
      parseNaturalDate("last week", { now: NOW, locale: "en" }),
    ).toMatchObject({
      match: {
        kind: "range",
        label: "Last week",
        range: { from: "2026-11-30", to: "2026-12-06" },
      },
    });
    expect(
      parseNaturalDate("Sync every Monday", { now: NOW, locale: "en" }),
    ).toMatchObject({
      match: {
        kind: "recurrence",
        label: "Every Monday",
      },
    });

    const foundDe = datesInText(
      "Bitte bis morgen oder Freitag und 15.12. erledigen",
      "2026-12-08",
    );
    expect(foundDe.has("2026-12-09")).toBe(true);
    expect(foundDe.has("2026-12-11")).toBe(true);
    expect(foundDe.has("2026-12-15")).toBe(true);

    const foundEn = datesInText(
      "Ship by tomorrow or next Friday",
      "2026-12-08",
    );
    expect(foundEn.has("2026-12-09")).toBe(true);
    expect(foundEn.has("2026-12-11")).toBe(true);
  });
});

describe("time.parse, history.list date range, and search actor open tasks", () => {
  let database: Awaited<ReturnType<typeof createTestDb>>;
  let owner: Actor;

  const ctx = (actor = owner, at = "2026-12-08T09:00:00Z") => ({
    db: database.db,
    actor,
    via: "api" as const,
    now: new Date(at),
    tz: "Europe/Berlin",
  });

  beforeAll(async () => {
    database = await createTestDb();
    [owner] = await database.db
      .insert(schema.actor)
      .values([
        {
          kind: "human",
          role: "owner",
          handle: "toni",
          name: "Toni Hartwig",
        },
        {
          kind: "human",
          role: "member",
          handle: "mara",
          name: "Mara Lindqvist",
        },
      ])
      .returning();
  }, 30000);

  afterAll(async () => {
    await database?.close();
  });

  it("exposes time.parse as an operation and validates timezones", async () => {
    const parsed = await callOp(ctx(), "time.parse", {
      text: "Angebot senden morgen 14 Uhr",
    });
    expect(parsed.cleanText).toBe("Angebot senden");
    expect(parsed.match?.date).toBe("2026-12-09");
    expect(parsed.match?.time).toBe("14:00");

    await expect(
      callOp(ctx(), "time.parse", { text: "morgen", tz: "Not/A_Zone" }),
    ).rejects.toMatchObject({ code: "validation" });
  });

  it("filters history.list by from and to local dates", async () => {
    await callOp(ctx(owner, "2026-12-02T10:00:00Z"), "task.create", {
      title: "Aufgabe letzte Woche",
    });
    await callOp(ctx(owner, "2026-12-08T10:00:00Z"), "task.create", {
      title: "Aufgabe heute",
    });

    const lastWeek = await callOp(ctx(), "history.list", {
      from: "2026-11-30",
      to: "2026-12-06",
    });
    expect(lastWeek.length).toBe(1);
    expect(lastWeek[0].after?.title).toBe("Aufgabe letzte Woche");

    const todayOnly = await callOp(ctx(), "history.list", {
      from: "2026-12-08",
      to: "2026-12-08",
    });
    expect(todayOnly.some((e) => e.after?.title === "Aufgabe heute")).toBe(
      true,
    );
    expect(
      todayOnly.some((e) => e.after?.title === "Aufgabe letzte Woche"),
    ).toBe(false);
  });

  it("returns matching people with open task counts and open tasks in search", async () => {
    await callOp(ctx(), "task.create", {
      title: "Onboarding prüfen",
      assignee: "mara",
    });
    await callOp(ctx(), "task.create", {
      title: "Design-System abnehmen",
      assignee: "mara",
    });
    const closed = await callOp(ctx(), "task.create", {
      title: "Schon erledigt",
      assignee: "mara",
    });
    await callOp(ctx(), "task.status", { id: closed.num, status: "done" });

    const hits = await callOp(ctx(), "search", { query: "Mara" });
    expect(hits.actors).toHaveLength(1);
    expect(hits.actors[0]).toMatchObject({
      handle: "mara",
      name: "Mara Lindqvist",
      openCount: 2,
    });
    expect(hits.actors[0].openTasks.map((t) => t.title)).toEqual([
      "Onboarding prüfen",
      "Design-System abnehmen",
    ]);
  });
});
