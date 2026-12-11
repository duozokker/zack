const dayMs = 86_400_000;
const berlin = new Intl.DateTimeFormat("sv-SE", {
  timeZone: "Europe/Berlin",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

const local = (instant: number | Date) =>
  berlin.format(instant).replace(" ", "T");
export const berlinDay = (instant: Date) => local(instant).slice(0, 10);
const isoDay = (day: number) => new Date(day).toISOString().slice(0, 10);

function civilInstant(day: string, time: string) {
  const civil = Date.parse(`${day}T${time}Z`);
  const offset = (around: number) => Date.parse(`${local(around)}Z`) - around;
  const before = civil - offset(civil - dayMs);
  const after = civil - offset(civil + dayMs);
  // A repeated time uses its first occurrence. A nonexistent time moves by the gap.
  return local(Math.min(before, after)) === `${day}T${time}`
    ? Math.min(before, after)
    : Math.max(before, after);
}

export function latestSlot(
  schedule: {
    anchor: string;
    everyWeeks: number;
    weekdays: number[];
    time: string;
    scheduledAfter: string;
  },
  now: Date,
) {
  const anchor = Date.parse(schedule.anchor);
  const monday = anchor - ((new Date(anchor).getUTCDay() + 6) % 7) * dayMs;
  const today = Date.parse(berlinDay(now));
  const since = Date.parse(schedule.scheduledAfter);
  for (
    let day = today;
    day >= Math.max(anchor, today - schedule.everyWeeks * 7 * dayMs);
    day -= dayMs
  ) {
    const weekday = new Date(day).getUTCDay() || 7;
    const week = Math.floor((day - monday) / (7 * dayMs));
    if (week % schedule.everyWeeks || !schedule.weekdays.includes(weekday))
      continue;
    const slot = civilInstant(isoDay(day), schedule.time);
    if (slot < since) return null;
    if (slot <= now.getTime()) return isoDay(day);
  }
  return null;
}
