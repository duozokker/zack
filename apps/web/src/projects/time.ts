import {
  formatClock,
  formatDayMonth,
  formatDayMonthYear,
  formatRelative,
  type Language,
  t,
} from "@zack/i18n";

export const DAY = 86_400_000;

/**
 * Parses a server timestamp. Postgres sends `2026-12-07 18:10:49.75+00`,
 * which Safari does not read; this normalizes it to ISO 8601.
 */
export function toDate(at: string | Date) {
  if (at instanceof Date) return at;
  return new Date(at.replace(" ", "T").replace(/([+-]\d\d)$/, "$1:00"));
}

export function ageDays(at: string | Date, now = new Date()) {
  return (now.getTime() - toDate(at).getTime()) / DAY;
}

/**
 * How current a piece of information is. Old information must not look as
 * fresh as new information: `aging` dims, `stale` dims and says so.
 */
export type Freshness = "fresh" | "aging" | "stale";
export function freshness(at: string | Date, now = new Date()): Freshness {
  const days = ageDays(at, now);
  if (days < 7) return "fresh";
  if (days < 30) return "aging";
  return "stale";
}

/** "just now", "5 minutes ago", "yesterday", "3 days ago", "2 months ago". */
export function ago(at: string | Date, now = new Date(), language: Language) {
  const seconds = (toDate(at).getTime() - now.getTime()) / 1000;
  const minutes = seconds / 60;
  const hours = minutes / 60;
  const days = hours / 24;
  if (Math.abs(seconds) < 60) return t(language, "dates.justNow");
  if (Math.abs(minutes) < 60)
    return formatRelative(language, Math.round(minutes), "minute");
  if (Math.abs(hours) < 24)
    return formatRelative(language, Math.round(hours), "hour");
  if (Math.abs(days) < 30)
    return formatRelative(language, Math.round(days), "day");
  if (Math.abs(days) < 365)
    return formatRelative(language, Math.round(days / 30.4), "month");
  return formatRelative(language, Math.round(days / 365), "year");
}

/** A silence as words: "2 weeks", "3 months", "1 year". */
export function spanLabel(days: number, language: Language) {
  if (days < 60) {
    const weeks = Math.round(days / 7);
    return t(language, "webProjects.spanWeeks", { count: weeks });
  }
  if (days < 365)
    return t(language, "webProjects.spanMonths", {
      count: Math.round(days / 30.4),
    });
  return t(language, "webProjects.spanYears", {
    count: Math.round(days / 365),
  });
}

/** The same span after "since"/"seit". */
export function sinceLabel(days: number, language: Language) {
  if (days < 60) return spanLabel(days, language);
  if (days < 365)
    return t(language, "webProjects.sinceMonths", {
      count: Math.round(days / 30.4),
    });
  return t(language, "webProjects.sinceYears", {
    count: Math.round(days / 365),
  });
}

/** "4 Dec" / "4. Dez." this year, "14 Apr 2025" / "14. Apr. 2025" otherwise. */
export function shortDate(
  at: string | Date,
  now = new Date(),
  language: Language,
) {
  const date = toDate(at);
  return date.getFullYear() === now.getFullYear()
    ? formatDayMonth(language, date)
    : formatDayMonthYear(language, date);
}

export const clockTime = (at: string | Date, language: Language) =>
  formatClock(language, toDate(at));
