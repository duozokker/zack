import type { Language } from "./languages.ts";

/**
 * Dates, numbers, money and durations for a person's language: the one place
 * that decides how they look. English is written the way a team in Europe
 * reads it (day before month, 24-hour clock, euro after the symbol), German
 * the German way. Change a convention here, not at the call site.
 */
export const locales: Record<Language, string> = {
  en: "en-GB",
  de: "de-DE",
};

const cache = new Map<string, Intl.DateTimeFormat | Intl.NumberFormat>();
function cached<T extends Intl.DateTimeFormat | Intl.NumberFormat>(
  kind: "date" | "number",
  language: Language,
  options: object | undefined,
  make: (locale: string, options?: object) => T,
): T {
  const id = `${kind}|${language}|${JSON.stringify(options ?? {})}`;
  let formatter = cache.get(id) as T | undefined;
  if (!formatter) {
    formatter = make(locales[language], options);
    cache.set(id, formatter);
  }
  return formatter;
}

type DateInput = Date | string | number;
const toDate = (value: DateInput) =>
  value instanceof Date ? value : new Date(value);

/** Any date or time, with the same options as `Intl.DateTimeFormat`. */
export function formatDate(
  language: Language,
  value: DateInput,
  options: Intl.DateTimeFormatOptions,
) {
  return cached(
    "date",
    language,
    options,
    (locale, o) => new Intl.DateTimeFormat(locale, o),
  ).format(toDate(value));
}

/** 7 Dec · 7. Dez. */
export const formatDayMonth = (language: Language, value: DateInput) =>
  formatDate(language, value, { day: "numeric", month: "short" });

/** 7 Dec 2026 · 7. Dez. 2026 */
export const formatDayMonthYear = (language: Language, value: DateInput) =>
  formatDate(language, value, {
    day: "numeric",
    month: "short",
    year: "numeric",
  });

/** Mon · Mo. (or Monday · Montag with "long"). */
export const formatWeekday = (
  language: Language,
  value: DateInput,
  style: "short" | "long" = "short",
) => formatDate(language, value, { weekday: style });

/** 14:30 in both languages. */
export const formatClock = (language: Language, value: DateInput) =>
  formatDate(language, value, {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });

/** "yesterday", "in 3 days", "vor 2 Stunden". */
export function formatRelative(
  language: Language,
  value: number,
  unit: Intl.RelativeTimeFormatUnit,
) {
  return new Intl.RelativeTimeFormat(locales[language], {
    numeric: "auto",
  }).format(value, unit);
}

export function formatNumber(
  language: Language,
  value: number,
  options?: Intl.NumberFormatOptions,
) {
  return cached(
    "number",
    language,
    options,
    (locale, o) => new Intl.NumberFormat(locale, o),
  ).format(value);
}

/** An amount held in cents: €1,200.50 · 1.200,50 €. */
export function formatMoney(
  language: Language,
  cents: number,
  currency = "EUR",
) {
  return formatNumber(language, cents / 100, { style: "currency", currency });
}

/** A length of work held in minutes: 1 h 30 min in both languages. */
export function formatDuration(language: Language, minutes: number) {
  const rounded = Math.round(minutes);
  const sign = rounded < 0 ? "-" : "";
  const abs = Math.abs(rounded);
  const hours = Math.floor(abs / 60);
  const rest = abs % 60;
  if (!hours) return `${sign}${rest} min`;
  if (!rest) return `${sign}${formatNumber(language, hours)} h`;
  return `${sign}${formatNumber(language, hours)} h ${rest} min`;
}

/** Sorting that follows the language's alphabet. */
export const compareText = (language: Language, a: string, b: string) =>
  a.localeCompare(b, locales[language]);
