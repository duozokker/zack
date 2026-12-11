import { describe, expect, it } from "vitest";
import { fitMove, keyboardSlot, untilNow, writable } from "./Calendar";

const hour = 3_600_000;
const minute = 60_000;
const day = { date: "2026-12-09", start: 0, end: 24 * hour, blocks: [] };

describe("untilNow", () => {
  it("leaves a range in the past alone", () => {
    expect(untilNow(day, 9 * hour, 10 * hour, 18 * hour)).toEqual({
      start: 9 * hour,
      end: 10 * hour,
    });
  });

  it("cuts the end off at now and never moves the start that was chosen", () => {
    expect(untilNow(day, 17 * hour, 20 * hour, 18.5 * hour)).toEqual({
      start: 17 * hour,
      end: 18.5 * hour,
    });
    // At 14:02 a 14:00 slot is 14:00 to 14:02, not 13:47 to 14:02.
    expect(untilNow(day, 14 * hour, 15 * hour, 14 * hour + 2 * minute)).toEqual(
      { start: 14 * hour, end: 14 * hour + 2 * minute },
    );
  });

  it("works in whole minutes, like the line it fills: 30 s after 14:00 gives nothing yet", () => {
    const range = untilNow(day, 14 * hour, 15 * hour, 14 * hour + 30_000);
    expect(range.start).toBeGreaterThanOrEqual(range.end);
  });

  it("gives nothing for a start after now", () => {
    const later = untilNow(day, 14.5 * hour, 15.5 * hour, 14 * hour);
    expect(later.start).toBeGreaterThanOrEqual(later.end);
    const tomorrow = { ...day, start: 24 * hour, end: 48 * hour };
    const range = untilNow(tomorrow, 34 * hour, 35 * hour, 18 * hour);
    expect(range.start).toBeGreaterThanOrEqual(range.end);
  });
});

describe("keyboardSlot", () => {
  const nine = 9 * hour;

  it("is 09:00 to 10:00 once that hour is over", () => {
    expect(keyboardSlot(day, nine, 14 * hour + 2 * minute)).toEqual({
      start: nine,
      end: 10 * hour,
    });
  });

  it("is the last hour up to now, on quarter hours, before that", () => {
    expect(keyboardSlot(day, nine, 9 * hour + 20 * minute)).toEqual({
      start: 8 * hour + 15 * minute,
      end: 9 * hour + 15 * minute,
    });
    const midnight = keyboardSlot(day, nine, 10 * minute);
    expect(midnight.start).toBeGreaterThanOrEqual(midnight.end);
  });

  it("is nothing on a day that has not begun", () => {
    const tomorrow = { ...day, start: 24 * hour, end: 48 * hour };
    const slot = keyboardSlot(tomorrow, 33 * hour, 18 * hour);
    expect(slot.start).toBeGreaterThanOrEqual(slot.end);
  });
});

describe("fitMove", () => {
  it("leaves a move that ends by now alone", () => {
    expect(fitMove({ start: 8 * hour, end: 9 * hour }, day, 18 * hour)).toEqual(
      { start: 8 * hour, end: 9 * hour },
    );
  });

  it("slides a move that runs past now earlier, keeping its length on the day", () => {
    expect(
      fitMove({ start: 9.5 * hour, end: 11.5 * hour }, day, 10 * hour),
    ).toEqual({ start: 8 * hour, end: 10 * hour });
  });

  it("keeps a move on the day it was dropped on", () => {
    // Two hours dropped at 23:00 on a past day end at midnight, not at 01:00.
    expect(
      fitMove({ start: 23 * hour, end: 25 * hour }, day, 40 * hour),
    ).toEqual({ start: 22 * hour, end: 24 * hour });
  });

  it("refuses a drop on a day that has not begun", () => {
    const tomorrow = { ...day, start: 24 * hour, end: 48 * hour };
    expect(
      fitMove({ start: 33 * hour, end: 34 * hour }, tomorrow, 18 * hour),
    ).toBeNull();
  });

  it("refuses a move that does not fit on its day before now", () => {
    // Two hours dropped on today at 00:30 would start yesterday.
    expect(
      fitMove({ start: 0.5 * hour, end: 2.5 * hour }, day, 0.5 * hour),
    ).toBeNull();
  });
});

describe("writable", () => {
  it("takes a range that starts before it ends and ends by now", () => {
    expect(writable({ start: 9 * hour, end: 10 * hour }, 18 * hour)).toBe(true);
  });

  it("refuses an end after now, a reversed range and an unknown time", () => {
    // Resizing the start of an imported entry that ends in the future.
    expect(writable({ start: 9 * hour, end: 20 * hour }, 18 * hour)).toBe(
      false,
    );
    expect(writable({ start: 10 * hour, end: 9 * hour }, 18 * hour)).toBe(
      false,
    );
    expect(writable({ start: Number.NaN, end: 9 * hour }, 18 * hour)).toBe(
      false,
    );
  });
});
