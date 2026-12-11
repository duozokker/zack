import { clockTime, dateTime, type Entry, localInput, plusDays } from "./model";

export type CalendarBlock = {
  entry: Entry;
  start: number;
  end: number;
  lane: number;
  lanes: number;
};
export type CalendarDay = {
  date: string;
  start: number;
  end: number;
  blocks: CalendarBlock[];
};

export function calendarLayout(
  entries: Entry[],
  dates: string[],
  zone: string,
  now: number,
): CalendarDay[] {
  return dates.map((date) => {
    const start = Date.parse(dateTime(`${date}T00:00`, zone));
    const end = Date.parse(dateTime(`${plusDays(date, 1)}T00:00`, zone));
    const blocks = entries
      .flatMap((entry) => {
        const first = Math.max(start, Date.parse(entry.startedAt));
        const last = Math.min(
          end,
          entry.endedAt ? Date.parse(entry.endedAt) : now,
        );
        return first < last
          ? [{ entry, start: first, end: last, lane: 0, lanes: 1 }]
          : [];
      })
      .sort(
        (a, b) =>
          a.start - b.start ||
          b.end - a.end ||
          a.entry.id.localeCompare(b.entry.id),
      );
    let cluster: CalendarBlock[] = [];
    let ends: number[] = [];
    let furthest = -Infinity;
    const finish = () => {
      for (const block of cluster) block.lanes = ends.length;
    };
    for (const block of blocks) {
      if (block.start >= furthest) {
        finish();
        cluster = [];
        ends = [];
        furthest = -Infinity;
      }
      const free = ends.findIndex((end) => end <= block.start);
      block.lane = free < 0 ? ends.length : free;
      ends[block.lane] = block.end;
      cluster.push(block);
      furthest = Math.max(furthest, block.end);
    }
    finish();
    return { date, start, end, blocks };
  });
}
export const quarter = 15 * 60_000;
export function snapCalendar(at: number) {
  return Math.round(at / quarter) * quarter;
}
export function moveCalendar(
  start: number,
  end: number,
  from: CalendarDay,
  to: CalendarDay,
  shift: number,
  zone: string,
  snap: boolean,
) {
  const length = end - start;
  let anchor = start;
  if (from.date !== to.date) {
    const local = localInput(new Date(start).toISOString(), zone);
    const later = start - Date.parse(dateTime(local, zone)) >= 60_000;
    anchor =
      Date.parse(
        dateTime(`${to.date}${local.slice(10)}`, zone, {
          later,
          shiftPastGap: true,
        }),
      ) +
      (start % 60_000);
  }
  const next = snap ? snapCalendar(anchor + shift) : anchor + shift;
  // A moved multi-day entry keeps its original elapsed length.
  const at = Math.max(
    to.start,
    Math.min(to.end - Math.min(quarter, length), next),
  );
  return { start: at, end: at + length };
}

export function calendarTicks(day: CalendarDay, zone: string) {
  return Array.from(
    { length: Math.ceil((day.end - day.start) / 3600000) },
    (_, hour) => {
      const at = day.start + hour * 3600000;
      return { at, label: clockTime(new Date(at).toISOString(), zone) };
    },
  );
}
