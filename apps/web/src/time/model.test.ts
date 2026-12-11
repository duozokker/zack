import { parseTimePhrase } from "@zack/core/phrase";
import { describe, expect, it } from "vitest";
import { calendarLayout, calendarTicks, moveCalendar } from "./calendar";
import {
  dateTime,
  durationInput,
  type Entry,
  type Finding,
  findingText,
  gridMove,
  previewDuration,
  rangePrefill,
} from "./model";

describe("Zeit browser helpers", () => {
  it("uses decimal hours for comma input and preserves server-supported duration syntax", () => {
    expect(durationInput("1,5")).toBe("1,5h");
    expect(previewDuration("1,5")).toBe(5400);
    expect(previewDuration("90m")).toBe(5400);
    expect(previewDuration("1h 30m")).toBe(5400);
    expect(previewDuration("9000h")).toBeNull();
    expect(previewDuration("1:30")).toBe(5400);
    expect(previewDuration("1:30:15")).toBe(5415);
    expect(previewDuration("1:70")).toBeNull();
    expect(previewDuration("")).toBe(0);
  });

  it("uses the first valid instant when Cairo skips midnight", () => {
    expect(
      dateTime("2026-04-24T00:00", "Africa/Cairo", { shiftPastGap: true }),
    ).toBe("2026-04-23T22:00:00.000Z");
  });

  it("moves focus through the grid without wrapping out of a week", () => {
    expect(gridMove(0, 0, "ArrowUp", 2)).toEqual({ row: 0, col: 0 });
    expect(gridMove(0, 4, "ArrowDown", 2)).toEqual({ row: 1, col: 4 });
    expect(gridMove(1, 6, "ArrowRight", 2)).toEqual({ row: 1, col: 6 });
    expect(gridMove(1, 2, "ArrowLeft", 2)).toEqual({ row: 1, col: 1 });
    expect(gridMove(1, 2, "Tab", 2)).toBeNull();
  });

  it("lays overlapping intervals side by side and releases their lanes for later blocks", () => {
    const make = (id: string, start: string, end: string) =>
      ({
        id,
        startedAt: `2026-03-29T${start}Z`,
        endedAt: `2026-03-29T${end}Z`,
      }) as Entry;
    const entries = [
      make("a", "08:00:00", "09:00:00"),
      make("b", "08:59:59", "10:00:00"),
      make("c", "10:00:00", "11:30:00"),
    ];
    const [spring, next] = calendarLayout(
      entries,
      ["2026-03-29", "2026-03-30"],
      "Europe/Berlin",
      0,
    );
    expect((spring.end - spring.start) / 3600000).toBe(23);
    expect(
      spring.blocks.map(({ entry, lane, lanes }) => [entry.id, lane, lanes]),
    ).toEqual([
      ["a", 0, 2],
      ["b", 1, 2],
      ["c", 0, 1],
    ]);
    const { start, end } = spring.blocks[0];
    expect(
      moveCalendar(start, end, spring, next, 900000, "Europe/Berlin", true),
    ).toEqual({
      start: Date.parse("2026-03-30T10:15:00+02:00"),
      end: Date.parse("2026-03-30T11:15:00+02:00"),
    });
    expect(
      calendarTicks(spring, "Europe/Berlin")
        .slice(1, 4)
        .map(({ label }) => label),
    ).toEqual(["01:00", "03:00", "04:00"]);
    expect(() =>
      dateTime("2026-03-29T02:15", "Europe/Berlin", { language: "de" }),
    ).toThrow("Zeitumstellung");
    expect(dateTime("2026-10-25T02:15", "Europe/Berlin")).toBe(
      "2026-10-25T00:15:00.000Z",
    );
  });
});

it("keeps the original full ISO day in German audit findings", () => {
  const finding: Finding = {
    kind: "missing_day",
    severity: "warning",
    people: ["toni"],
    entries: [],
    tasks: [],
    date: "2025-12-08",
    numbers: {},
  };
  expect
    .soft(findingText(finding, "de"))
    .toBe("Keine Zeit erfasst am 2025-12-08");
  expect(findingText(finding, "en")).toBe("No time logged on 8 Dec 2025");
});

it.each([
  ["en", "09:30 to 11:15 "],
  ["de", "09:30 bis 11:15 "],
] as const)(
  "prefills a %s time range that the bilingual parser reads",
  (language, text) => {
    const prefill = rangePrefill("09:30", "11:15", language);
    expect(prefill).toBe(text);
    for (const parserLanguage of [language, undefined]) {
      expect(
        parseTimePhrase(prefill, "2026-12-09", parserLanguage),
      ).toMatchObject({
        start: "09:30",
        end: "11:15",
        text: "",
      });
    }
  },
);
