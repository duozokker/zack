import { z } from "zod";
import { validation } from "../errors.ts";
import type { OpContext } from "../ops/define.ts";
import { date, datetime } from "../ops/fields.ts";
import { durationSeconds } from "./duration.ts";

export const timezone = (ctx: OpContext) =>
  ctx.tz ?? process.env.ZACK_TZ ?? "Europe/Berlin";
const secondsPerDay = 86400;
const formatters = new Map<string, Intl.DateTimeFormat>();
const clockFormatters = new Map<string, Intl.DateTimeFormat>();
export function dayAt(at: string | number | Date, zone: string) {
  let formatter = formatters.get(zone);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat("en-CA", {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    });
    formatters.set(zone, formatter);
  }
  return formatter.format(new Date(at));
}
export function localDateTime(at: string | number | Date, zone: string) {
  let formatter = clockFormatters.get(zone);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat("sv-SE", {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    });
    clockFormatters.set(zone, formatter);
  }
  return formatter.format(new Date(at)).replace(" ", "T");
}
export function localInstant(day: string, hhmm: string, zone: string) {
  const target = `${day}T${hhmm.length === 5 ? `${hhmm}:00` : hhmm}`;
  const utc = Math.floor(Date.parse(`${target}Z`) / 1000);
  let lower = utc - secondsPerDay;
  let upper = utc + secondsPerDay;
  while (lower < upper) {
    const middle = Math.floor((lower + upper) / 2);
    if (localDateTime(middle * 1000, zone) < target) lower = middle + 1;
    else upper = middle;
  }
  return lower * 1000;
}
export function plusDays(day: string, days: number) {
  return new Date(Date.parse(day) + days * secondsPerDay * 1000)
    .toISOString()
    .slice(0, 10);
}
export const weekday = (day: string) => new Date(day).getUTCDay() || 7;
export const monday = (day: string) => plusDays(day, 1 - weekday(day));

export function midnight(day: string, zone: string) {
  // Find the first real instant of the local date, including zones that skip midnight.
  const utc = Date.parse(day) / 1000;
  let lower = utc - secondsPerDay;
  let upper = utc + secondsPerDay;
  while (lower < upper) {
    const middle = Math.floor((lower + upper) / 2);
    if (dayAt(middle * 1000, zone) < day) lower = middle + 1;
    else upper = middle;
  }
  return lower * 1000;
}

type Span = Pick<
  typeof import("../db/schema.ts").timeEntry["$inferSelect"],
  "startedAt" | "endedAt"
>;
export function elapsed(start: number, end: number) {
  return Math.max(0, Math.floor(end / 1000) - Math.floor(start / 1000));
}
export function segments(start: number, end: number, zone: string) {
  const result = [];
  let day = dayAt(start, zone);
  while (start < end) {
    const next = plusDays(day, 1);
    const boundary = Math.min(end, midnight(next, zone));
    if (boundary > start)
      result.push({
        day,
        start,
        end: boundary,
        seconds: elapsed(start, boundary),
      });
    start = boundary;
    day = next;
  }
  return result;
}
export function spanEnd(span: Span, now: Date) {
  return span.endedAt ? Date.parse(span.endedAt) : now.getTime();
}
export const timeBound = z
  .union([date, datetime])
  .describe("Local date or ISO timestamp with offset.");
export function range(zone: string, from?: string, to?: string) {
  const start =
    from === undefined
      ? undefined
      : date.safeParse(from).success
        ? midnight(from, zone)
        : Date.parse(from);
  const end =
    to === undefined
      ? undefined
      : date.safeParse(to).success
        ? midnight(plusDays(to, 1), zone)
        : Date.parse(to);
  if (start !== undefined && end !== undefined && start >= end)
    validation("Choose a range whose end is after its start.");
  return { start, end };
}

export const duration = z
  .union([z.number().min(0), z.string().max(40)])
  .describe("Duration in minutes or as 1h 30m, 1:30, 1,5h or 90m.");
export function parseDuration(input: z.infer<typeof duration>) {
  const seconds = durationSeconds(input);
  if (seconds === null)
    validation(
      "Use a duration up to 366 days, such as 1h 30m, 90m, 1:30 or 1,5h.",
    );
  return seconds;
}
export function iso(at: string | number) {
  return new Date(at).toISOString();
}
