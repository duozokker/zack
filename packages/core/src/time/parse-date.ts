import { z } from "zod";
import { validation } from "../errors.ts";
import { defineOp } from "../ops/define.ts";
import { datetime } from "../ops/fields.ts";
import { dayAt, monday, plusDays, timezone, weekday } from "./calendar.ts";

export type DateLocale = "de" | "en";
export type ParsedDateKind = "date" | "range" | "recurrence";

export type ParsedRecurrence = {
  weekdays: number[];
  everyWeeks: number;
  time: string;
};

export type ParsedDateMatch = {
  raw: string;
  start: number;
  end: number;
  kind: ParsedDateKind;
  label: string;
  date: string | null;
  time: string | null;
  range: { from: string; to: string } | null;
  recurrence: ParsedRecurrence | null;
};

export type ParseDateResult = {
  cleanText: string;
  today: string;
  tz: string;
  match: ParsedDateMatch | null;
};

type LocaleVocabulary = {
  shortWeekdays: readonly [
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
  ];
  fullWeekdays: readonly [
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
  ];
  shortMonths: readonly [
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
  ];
  fullMonths: readonly [
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
    string,
  ];
  weekdays: Readonly<Record<string, number>>;
  months: Readonly<Record<string, number>>;
  numbers: Readonly<Record<string, number>>;
  relativeDays: Readonly<Record<string, number>>;
  /** Parts of a day after a relative day: "heute morgen" is this morning, not tomorrow. */
  dayParts: readonly string[];
  labels: {
    today: string;
    tomorrow: string;
    dayAfterTomorrow: string;
    yesterday: string;
    dayBeforeYesterday: string;
    thisWeek: string;
    lastWeek: string;
    nextWeek: string;
    thisMonth: string;
    lastMonth: string;
    nextMonth: string;
    everyDay: string;
    weekdays: string;
    every: (weekdayName: string) => string;
    everyNWeeks: (n: number, days: string) => string;
    everyWeek: (days: string) => string;
    lastNDays: (n: number) => string;
    lastNWeeks: (n: number) => string;
    since: (dateLabel: string) => string;
  };
};

/**
 * Per-language word tables for natural date, time, range and recurrence parsing.
 * Input accepts every registered language; output labels use the requested locale.
 */
export const dateVocabulary: Record<DateLocale, LocaleVocabulary> = {
  de: {
    shortWeekdays: ["", "Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"],
    fullWeekdays: [
      "",
      "Montag",
      "Dienstag",
      "Mittwoch",
      "Donnerstag",
      "Freitag",
      "Samstag",
      "Sonntag",
    ],
    shortMonths: [
      "",
      "Jan.",
      "Feb.",
      "Mär.",
      "Apr.",
      "Mai",
      "Jun.",
      "Jul.",
      "Aug.",
      "Sep.",
      "Okt.",
      "Nov.",
      "Dez.",
    ],
    fullMonths: [
      "",
      "Januar",
      "Februar",
      "März",
      "April",
      "Mai",
      "Juni",
      "Juli",
      "August",
      "September",
      "Oktober",
      "November",
      "Dezember",
    ],
    weekdays: {
      mo: 1,
      montag: 1,
      montags: 1,
      di: 2,
      dienstag: 2,
      dienstags: 2,
      mi: 3,
      mittwoch: 3,
      mittwochs: 3,
      do: 4,
      donnerstag: 4,
      donnerstags: 4,
      fr: 5,
      freitag: 5,
      freitags: 5,
      sa: 6,
      samstag: 6,
      samstags: 6,
      sonnabend: 6,
      so: 7,
      sonntag: 7,
      sonntags: 7,
    },
    months: {
      jan: 1,
      januar: 1,
      feb: 2,
      februar: 2,
      mär: 3,
      maer: 3,
      märz: 3,
      maerz: 3,
      apr: 4,
      april: 4,
      mai: 5,
      jun: 6,
      juni: 6,
      jul: 7,
      juli: 7,
      aug: 8,
      august: 8,
      sep: 9,
      sept: 9,
      september: 9,
      okt: 10,
      oktober: 10,
      nov: 11,
      november: 11,
      dez: 12,
      dezember: 12,
    },
    numbers: {
      ein: 1,
      eine: 1,
      einem: 1,
      einer: 1,
      einen: 1,
      zwei: 2,
      drei: 3,
      vier: 4,
      fünf: 5,
      fuenf: 5,
      sechs: 6,
      sieben: 7,
      acht: 8,
      neun: 9,
      zehn: 10,
      vierzehn: 14,
    },
    relativeDays: {
      vorgestern: -2,
      gestern: -1,
      heute: 0,
      morgen: 1,
      übermorgen: 2,
      uebermorgen: 2,
    },
    dayParts: [
      "morgen",
      "früh",
      "frueh",
      "vormittag",
      "mittag",
      "nachmittag",
      "abend",
      "nacht",
    ],
    labels: {
      today: "Heute",
      tomorrow: "Morgen",
      dayAfterTomorrow: "Übermorgen",
      yesterday: "Gestern",
      dayBeforeYesterday: "Vorgestern",
      thisWeek: "Diese Woche",
      lastWeek: "Letzte Woche",
      nextWeek: "Nächste Woche",
      thisMonth: "Dieser Monat",
      lastMonth: "Letzter Monat",
      nextMonth: "Nächster Monat",
      everyDay: "Jeden Tag",
      weekdays: "Werktags",
      every: (name) => `Jeden ${name}`,
      everyNWeeks: (n, days) => `Alle ${n} Wochen (${days})`,
      everyWeek: (days) => `Jede Woche (${days})`,
      lastNDays: (n) => `Letzte ${n} ${n === 1 ? "Tag" : "Tage"}`,
      lastNWeeks: (n) => `Letzte ${n} ${n === 1 ? "Woche" : "Wochen"}`,
      since: (label) => `Seit ${label}`,
    },
  },
  en: {
    shortWeekdays: ["", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    fullWeekdays: [
      "",
      "Monday",
      "Tuesday",
      "Wednesday",
      "Thursday",
      "Friday",
      "Saturday",
      "Sunday",
    ],
    shortMonths: [
      "",
      "Jan",
      "Feb",
      "Mar",
      "Apr",
      "May",
      "Jun",
      "Jul",
      "Aug",
      "Sep",
      "Oct",
      "Nov",
      "Dec",
    ],
    fullMonths: [
      "",
      "January",
      "February",
      "March",
      "April",
      "May",
      "June",
      "July",
      "August",
      "September",
      "October",
      "November",
      "December",
    ],
    weekdays: {
      mon: 1,
      monday: 1,
      tue: 2,
      tues: 2,
      tuesday: 2,
      wed: 3,
      wednesday: 3,
      thu: 4,
      thurs: 4,
      thursday: 4,
      fri: 5,
      friday: 5,
      sat: 6,
      saturday: 6,
      sun: 7,
      sunday: 7,
    },
    months: {
      jan: 1,
      january: 1,
      feb: 2,
      february: 2,
      mar: 3,
      march: 3,
      apr: 4,
      april: 4,
      may: 5,
      jun: 6,
      june: 6,
      jul: 7,
      july: 7,
      aug: 8,
      august: 8,
      sep: 9,
      sept: 9,
      september: 9,
      oct: 10,
      october: 10,
      nov: 11,
      november: 11,
      dec: 12,
      december: 12,
    },
    numbers: {
      a: 1,
      an: 1,
      one: 1,
      two: 2,
      other: 2,
      three: 3,
      four: 4,
      five: 5,
      six: 6,
      seven: 7,
      eight: 8,
      nine: 9,
      ten: 10,
      fourteen: 14,
    },
    relativeDays: {
      yesterday: -1,
      today: 0,
      tomorrow: 1,
    },
    dayParts: ["morning", "afternoon", "evening", "night"],
    labels: {
      today: "Today",
      tomorrow: "Tomorrow",
      dayAfterTomorrow: "In 2 days",
      yesterday: "Yesterday",
      dayBeforeYesterday: "2 days ago",
      thisWeek: "This week",
      lastWeek: "Last week",
      nextWeek: "Next week",
      thisMonth: "This month",
      lastMonth: "Last month",
      nextMonth: "Next month",
      everyDay: "Every day",
      weekdays: "Weekdays",
      every: (name) => `Every ${name}`,
      everyNWeeks: (n, days) => `Every ${n} weeks (${days})`,
      everyWeek: (days) => `Weekly (${days})`,
      lastNDays: (n) => `Last ${n} ${n === 1 ? "day" : "days"}`,
      lastNWeeks: (n) => `Last ${n} ${n === 1 ? "week" : "weeks"}`,
      since: (label) => `Since ${label}`,
    },
  },
};

const locales = Object.values(dateVocabulary);
const weekdayMap: Record<string, number> = Object.assign(
  {},
  ...locales.map((v) => v.weekdays),
);
const monthMap: Record<string, number> = Object.assign(
  {},
  ...locales.map((v) => v.months),
);
const numberWords: Record<string, number> = Object.assign(
  {},
  ...locales.map((v) => v.numbers),
);
const relativeDayMap: Record<string, number> = Object.assign(
  {},
  ...locales.map((v) => v.relativeDays),
);

const escapeRe = (word: string) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const byLengthDesc = (words: string[]) =>
  [...new Set(words)].sort((a, b) => b.length - a.length).map(escapeRe);

const wdToken = byLengthDesc(
  Object.keys(weekdayMap).filter((k) => !k.endsWith("tags")),
).join("|");
const adverbialWdToken = byLengthDesc(
  Object.keys(weekdayMap).filter((k) => k.endsWith("tags")),
).join("|");
const monthToken = byLengthDesc(Object.keys(monthMap))
  .map((m) => (m.length <= 4 ? `${m}\\.?` : m))
  .join("|");
const numberToken = `\\d+|${byLengthDesc(Object.keys(numberWords)).join("|")}`;
const relativeDayToken = byLengthDesc(Object.keys(relativeDayMap)).join("|");
const dayPartToken = byLengthDesc(locales.flatMap((v) => v.dayParts)).join("|");

const pad2 = (n: number) => String(n).padStart(2, "0");

function parseCount(token: string): number | null {
  const lower = token.toLowerCase();
  if (lower in numberWords) return numberWords[lower];
  const n = Number.parseInt(lower, 10);
  if (!Number.isFinite(n) || n < 1 || n > 366) return null;
  return n;
}

function validCalendarDate(
  year: number,
  month: number,
  day: number,
): string | null {
  if (
    year < 1970 ||
    year > 2199 ||
    month < 1 ||
    month > 12 ||
    day < 1 ||
    day > 31
  )
    return null;
  const candidate = `${year}-${pad2(month)}-${pad2(day)}`;
  const parsed = new Date(`${candidate}T12:00:00Z`);
  if (
    parsed.getUTCFullYear() !== year ||
    parsed.getUTCMonth() + 1 !== month ||
    parsed.getUTCDate() !== day
  )
    return null;
  return candidate;
}

function daysInMonth(year: number, month: number) {
  return new Date(Date.UTC(year, month, 0)).getUTCDate();
}

function monthRange(year: number, month: number) {
  const from = `${year}-${pad2(month)}-01`;
  const to = `${year}-${pad2(month)}-${pad2(daysInMonth(year, month))}`;
  return { from, to };
}

function addMonths(day: string, months: number): string {
  const [y, m, d] = day.split("-").map(Number);
  const totalMonths = y * 12 + (m - 1) + months;
  const year = Math.floor(totalMonths / 12);
  const month = (totalMonths % 12) + 1;
  const clampedDay = Math.min(d, daysInMonth(year, month));
  return `${year}-${pad2(month)}-${pad2(clampedDay)}`;
}

function resolveYearlessDate(
  today: string,
  month: number,
  day: number,
  explicitYear?: number,
): string | null {
  const todayYear = Number(today.slice(0, 4));
  if (explicitYear !== undefined) {
    const year = explicitYear < 100 ? 2000 + explicitYear : explicitYear;
    return validCalendarDate(year, month, day);
  }
  const sameYear = validCalendarDate(todayYear, month, day);
  if (!sameYear) return null;
  const diffDays = Math.round(
    (Date.parse(sameYear) - Date.parse(today)) / 86_400_000,
  );
  if (diffDays < -60) {
    return validCalendarDate(todayYear + 1, month, day) ?? sameYear;
  }
  return sameYear;
}

function nextWeekday(today: string, target: number): string {
  const current = weekday(today);
  const delta = (target - current + 7) % 7 || 7;
  return plusDays(today, delta);
}

function nextRecurrenceDate(today: string, weekdays: number[]): string {
  const current = weekday(today);
  let best = 7;
  for (const wd of weekdays) {
    const delta = (wd - current + 7) % 7;
    if (delta < best) best = delta;
  }
  return plusDays(today, best);
}

function formatDateLabel(
  day: string,
  today: string,
  time: string | null,
  locale: DateLocale,
): string {
  const vocab = dateVocabulary[locale];
  const suffix = time ? `, ${time}` : "";
  if (day === today) return `${vocab.labels.today}${suffix}`;
  if (day === plusDays(today, 1)) return `${vocab.labels.tomorrow}${suffix}`;
  if (day === plusDays(today, 2) && locale === "de")
    return `${vocab.labels.dayAfterTomorrow}${suffix}`;
  if (day === plusDays(today, -1)) return `${vocab.labels.yesterday}${suffix}`;
  if (day === plusDays(today, -2) && locale === "de")
    return `${vocab.labels.dayBeforeYesterday}${suffix}`;
  const [y, m, d] = day.split("-").map(Number);
  const todayYear = Number(today.slice(0, 4));
  const diff = Math.round((Date.parse(day) - Date.parse(today)) / 86_400_000);
  const datePart =
    locale === "en"
      ? `${vocab.shortMonths[m]} ${d}`
      : `${d}. ${vocab.shortMonths[m]}`;
  if (diff > 0 && diff < 7) {
    return `${vocab.shortWeekdays[weekday(day)]}, ${datePart}${suffix}`;
  }
  if (y === todayYear) return `${datePart}${suffix}`;
  return `${datePart} ${y}${suffix}`;
}

function formatRecurrenceLabel(
  weekdays: number[],
  everyWeeks: number,
  explicitTime: string | null,
  locale: DateLocale,
): string {
  const vocab = dateVocabulary[locale];
  const suffix = explicitTime ? `, ${explicitTime}` : "";
  const sorted = [...new Set(weekdays)].sort((a, b) => a - b);
  if (sorted.length === 7 && everyWeeks === 1)
    return `${vocab.labels.everyDay}${suffix}`;
  if (
    sorted.length === 5 &&
    sorted.every((d, i) => d === i + 1) &&
    everyWeeks === 1
  )
    return `${vocab.labels.weekdays}${suffix}`;
  if (sorted.length === 1 && everyWeeks === 1)
    return `${vocab.labels.every(vocab.fullWeekdays[sorted[0]])}${suffix}`;
  const days = sorted.map((d) => vocab.shortWeekdays[d]).join(", ");
  if (everyWeeks > 1)
    return `${vocab.labels.everyNWeeks(everyWeeks, days)}${suffix}`;
  return `${vocab.labels.everyWeek(days)}${suffix}`;
}

/** Mask URLs, emails and composer tokens (@/#///!) with spaces to keep UTF-16 indices intact. */
function maskIgnored(text: string): string {
  // Code units, not code points: offsets must match String#slice (emoji are two units).
  const chars = text.split("");
  const blank = (start: number, end: number) => {
    for (let i = start; i < end; i++) chars[i] = " ";
  };
  const patterns = [
    /https?:\/\/\S+/gi,
    /[\w.+-]+@[\w.-]+\.[a-z]{2,}/gi,
    /(?:^|\s)[@#!/][\p{L}\d-]+/gu,
  ];
  for (const pattern of patterns) {
    for (const match of text.matchAll(pattern)) {
      if (match.index === undefined) continue;
      blank(match.index, match.index + match[0].length);
    }
  }
  return chars.join("");
}

type TimeHit = {
  start: number;
  end: number;
  time: string;
};

function findTimes(masked: string): TimeHit[] {
  const hits: TimeHit[] = [];
  const patterns: [RegExp, (m: RegExpExecArray) => string | null][] = [
    // AM/PM first, so "3:30 pm" is not claimed as 03:30 by the 24-hour form.
    [
      /(?:^|\s)((?:(?:at|um)\s+)?(1[0-2]|0?[1-9])(?::([0-5]\d))?\s*(am|pm))(?=$|[\s.,;!?)\]])/gi,
      (m) => {
        let h = Number(m[2]);
        const min = m[3] ? Number(m[3]) : 0;
        const ap = m[4].toLowerCase();
        if (ap === "pm" && h < 12) h += 12;
        if (ap === "am" && h === 12) h = 0;
        return `${pad2(h)}:${pad2(min)}`;
      },
    ],
    [
      /(?:^|\s)((?:(?:um|at)\s+)?([01]?\d|2[0-3]):([0-5]\d)(?:\s*uhr)?)(?=$|[\s.,;!?)\]])/gi,
      (m) => `${pad2(Number(m[2]))}:${pad2(Number(m[3]))}`,
    ],
    [
      /(?:^|\s)((?:(?:um|at)\s+)?([01]?\d|2[0-3])(?:\.([0-5]\d))?\s*uhr)(?=$|[\s.,;!?)\]])/gi,
      (m) => `${pad2(Number(m[2]))}:${pad2(m[3] ? Number(m[3]) : 0)}`,
    ],
  ];
  for (const [regex, format] of patterns) {
    for (const match of masked.matchAll(regex)) {
      if (match.index === undefined) continue;
      const body = match[1];
      const offset = match[0].indexOf(body);
      const start = match.index + offset;
      const end = start + body.length;
      if (hits.some((h) => start < h.end && end > h.start)) continue;
      const time = format(match);
      if (time) hits.push({ start, end, time });
    }
  }
  return hits;
}

type Candidate = {
  start: number;
  end: number;
  priority: number;
  kind: ParsedDateKind;
  label: string;
  date: string | null;
  range: { from: string; to: string } | null;
  recurrence: ParsedRecurrence | null;
  allowTime: boolean;
  labelWithTime?: (time: string) => string;
};

function cleanSpan(text: string, start: number, end: number): string {
  const before = text.slice(0, start).replace(/\s+$/, "");
  const after = text.slice(end).replace(/^\s+/, "");
  if (!before) return after;
  if (!after) return before;
  return `${before} ${after}`.replace(/\s+/g, " ").trim();
}

function addCandidate(
  list: Candidate[],
  masked: string,
  regex: RegExp,
  build: (
    match: RegExpExecArray,
    start: number,
    end: number,
  ) => Omit<Candidate, "start" | "end"> | null,
) {
  for (const match of masked.matchAll(regex)) {
    if (match.index === undefined) continue;
    const raw = match[1];
    const start = match.index + match[0].indexOf(raw);
    const end = start + raw.length;
    const built = build(match, start, end);
    if (built) list.push({ ...built, start, end });
  }
}

export function parseNaturalDate(
  text: string,
  options: {
    now?: Date;
    tz?: string;
    locale?: DateLocale;
    /** No match from a bare time ("um 14:00" alone does not name a day). */
    dateOnly?: boolean;
  } = {},
): ParseDateResult {
  const tz = options.tz ?? "Europe/Berlin";
  const locale: DateLocale = options.locale ?? "de";
  const vocab = dateVocabulary[locale];
  const now = options.now ?? new Date();
  const today = dayAt(now, tz);
  const todayYear = Number(today.slice(0, 4));
  const todayMonth = Number(today.slice(5, 7));
  const todayWd = weekday(today);

  const trimmed = text.trim();
  if (!trimmed) return { cleanText: "", today, tz, match: null };

  const masked = maskIgnored(text);
  const times = findTimes(masked);
  const candidates: Candidate[] = [];

  // 1. Recurrence expressions (priority 48-52)
  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:jeden?\s+(?:tag|morgen)|täglich|taeglich|every\s+day|daily))(?=$|[\s.,;!?)\]])/gi,
    () => ({
      priority: 50,
      kind: "recurrence",
      date: today,
      range: { from: today, to: today },
      recurrence: {
        weekdays: [1, 2, 3, 4, 5, 6, 7],
        everyWeeks: 1,
        time: "09:00",
      },
      label: formatRecurrenceLabel([1, 2, 3, 4, 5, 6, 7], 1, null, locale),
      labelWithTime: (t) =>
        formatRecurrenceLabel([1, 2, 3, 4, 5, 6, 7], 1, t, locale),
      allowTime: true,
    }),
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:werktags|wochentags|unter\s+der\s+woche|every\s+weekday|weekdays))(?=$|[\s.,;!?)\]])/gi,
    () => {
      const weekdays = [1, 2, 3, 4, 5];
      const next = nextRecurrenceDate(today, weekdays);
      return {
        priority: 50,
        kind: "recurrence",
        date: next,
        range: { from: next, to: next },
        recurrence: { weekdays, everyWeeks: 1, time: "09:00" },
        label: formatRecurrenceLabel(weekdays, 1, null, locale),
        labelWithTime: (t) => formatRecurrenceLabel(weekdays, 1, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:alle|every)\\s+(${numberToken})\\s+wochen?(?:\\s+(?:am\\s+)?(${wdToken})s?\\.?)?|(?:every)\\s+(${numberToken})\\s+weeks?(?:\\s+(?:on\\s+)?(${wdToken})\\.?)?)(?=$|[\\s.,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const nRaw = m[2] ?? m[4];
      const wdRaw = (m[3] ?? m[5])?.replace(/\.$/, "").toLowerCase();
      const everyWeeks = parseCount(nRaw);
      if (!everyWeeks || everyWeeks > 52) return null;
      const wd = wdRaw ? weekdayMap[wdRaw] : todayWd;
      if (!wd) return null;
      const next = nextRecurrenceDate(today, [wd]);
      return {
        priority: 52,
        kind: "recurrence",
        date: next,
        range: { from: next, to: next },
        recurrence: { weekdays: [wd], everyWeeks, time: "09:00" },
        label: formatRecurrenceLabel([wd], everyWeeks, null, locale),
        labelWithTime: (t) =>
          formatRecurrenceLabel([wd], everyWeeks, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:jeden|jede[sn]?|every)\\s+(${wdToken})\\.?)(?=$|[\\s,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const wd = weekdayMap[m[2].replace(/\.$/, "").toLowerCase()];
      if (!wd) return null;
      const next = nextRecurrenceDate(today, [wd]);
      return {
        priority: 52,
        kind: "recurrence",
        date: next,
        range: { from: next, to: next },
        recurrence: { weekdays: [wd], everyWeeks: 1, time: "09:00" },
        label: formatRecurrenceLabel([wd], 1, null, locale),
        labelWithTime: (t) => formatRecurrenceLabel([wd], 1, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:${adverbialWdToken}))(?=$|[\\s.,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const wd = weekdayMap[m[1].toLowerCase()];
      if (!wd) return null;
      const next = nextRecurrenceDate(today, [wd]);
      return {
        priority: 50,
        kind: "recurrence",
        date: next,
        range: { from: next, to: next },
        recurrence: { weekdays: [wd], everyWeeks: 1, time: "09:00" },
        label: formatRecurrenceLabel([wd], 1, null, locale),
        labelWithTime: (t) => formatRecurrenceLabel([wd], 1, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:wöchentlich|woechentlich|jede\s+woche|every\s+week|weekly))(?=$|[\s.,;!?)\]])/gi,
    () => ({
      priority: 48,
      kind: "recurrence",
      date: today,
      range: { from: today, to: today },
      recurrence: { weekdays: [todayWd], everyWeeks: 1, time: "09:00" },
      label: formatRecurrenceLabel([todayWd], 1, null, locale),
      labelWithTime: (t) => formatRecurrenceLabel([todayWd], 1, t, locale),
      allowTime: true,
    }),
  );

  // 2. Range expressions (priority 45-46)
  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:letzte|vergangene|vorige)\s+woche|last\s+week)(?=$|[\s.,;!?)\]])/gi,
    () => {
      const lastMon = plusDays(monday(today), -7);
      const lastSun = plusDays(lastMon, 6);
      return {
        priority: 46,
        kind: "range",
        date: null,
        range: { from: lastMon, to: lastSun },
        recurrence: null,
        label: vocab.labels.lastWeek,
        allowTime: false,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)(diese\s+woche|this\s+week)(?=$|[\s.,;!?)\]])/gi,
    () => {
      const thisMon = monday(today);
      const thisSun = plusDays(thisMon, 6);
      const thisFri = plusDays(thisMon, 4);
      return {
        priority: 45,
        kind: "range",
        date: todayWd <= 5 ? thisFri : today,
        range: { from: thisMon, to: thisSun },
        recurrence: null,
        label: vocab.labels.thisWeek,
        allowTime: false,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:(?:die\s+)?letzten?|last)\s+(\d+)\s+(tag(?:en|e)?|wochen?|days?|weeks?))(?=$|[\s.,;!?)\]])/gi,
    (m) => {
      const n = parseCount(m[2]);
      if (!n) return null;
      const isWeek = m[3].toLowerCase().startsWith("w");
      const days = isWeek ? n * 7 : n;
      const from = plusDays(today, -(days - 1));
      return {
        priority: 46,
        kind: "range",
        date: null,
        range: { from, to: today },
        recurrence: null,
        label: isWeek ? vocab.labels.lastNWeeks(n) : vocab.labels.lastNDays(n),
        allowTime: false,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:letzten|letzter|vergangenen|vorigen)\s+monat|last\s+month)(?=$|[\s.,;!?)\]])/gi,
    () => {
      const prevYear = todayMonth === 1 ? todayYear - 1 : todayYear;
      const prevMonth = todayMonth === 1 ? 12 : todayMonth - 1;
      return {
        priority: 46,
        kind: "range",
        date: null,
        range: monthRange(prevYear, prevMonth),
        recurrence: null,
        label: vocab.labels.lastMonth,
        allowTime: false,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:diesen|dieser)\s+monat|this\s+month)(?=$|[\s.,;!?)\]])/gi,
    () => ({
      priority: 45,
      kind: "range",
      date: null,
      range: monthRange(todayYear, todayMonth),
      recurrence: null,
      label: vocab.labels.thisMonth,
      allowTime: false,
    }),
  );

  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)(vor\\s+(${numberToken})\\s+(tag(?:en)?|wochen?))(?=$|[\\s.,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const n = parseCount(m[2]);
      if (!n) return null;
      const isWeek = m[3].toLowerCase().startsWith("w");
      const target = plusDays(today, -(isWeek ? n * 7 : n));
      return {
        priority: 45,
        kind: "range",
        date: target,
        range: { from: target, to: today },
        recurrence: null,
        label: vocab.labels.since(formatDateLabel(target, today, null, locale)),
        allowTime: false,
      };
    },
  );

  // 3. Multi-word relative dates & explicit dates (priority 35-44)
  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:(?:ab|am|bis)\\s+)?(?:nächste|naechste|kommende|next)\\s+(?:woche|week)\\s+(${wdToken})\\.?)(?=$|[\\s,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const wd = weekdayMap[m[2].replace(/\.$/, "").toLowerCase()];
      if (!wd) return null;
      const nextMon = plusDays(monday(today), 7);
      const day = plusDays(nextMon, wd - 1);
      return {
        priority: 44,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:(?:ab|bis)\s+)?(?:nächste|naechste|kommende)\s+woche|next\s+week)(?=$|[\s.,;!?)\]])/gi,
    () => {
      const nextMon = plusDays(monday(today), 7);
      const nextSun = plusDays(nextMon, 6);
      return {
        priority: 42,
        kind: "date",
        date: nextMon,
        range: { from: nextMon, to: nextSun },
        recurrence: null,
        label: `${vocab.labels.nextWeek} (${formatDateLabel(nextMon, today, null, locale)})`,
        labelWithTime: (t) => formatDateLabel(nextMon, today, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:(?:ab|bis)\s+)?(?:nächsten|naechsten|kommenden)\s+monat|next\s+month)(?=$|[\s.,;!?)\]])/gi,
    () => {
      const nextYear = todayMonth === 12 ? todayYear + 1 : todayYear;
      const nextMonth = todayMonth === 12 ? 1 : todayMonth + 1;
      const bounds = monthRange(nextYear, nextMonth);
      return {
        priority: 42,
        kind: "date",
        date: bounds.from,
        range: bounds,
        recurrence: null,
        label: `${vocab.labels.nextMonth} (${formatDateLabel(bounds.from, today, null, locale)})`,
        labelWithTime: (t) => formatDateLabel(bounds.from, today, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:bis\s+)?(?:ende\s+der\s+woche|end\s+of\s+week|eow))(?=$|[\s.,;!?)\]])/gi,
    () => {
      const thisMon = monday(today);
      const fri = plusDays(thisMon, 4);
      const day = todayWd <= 5 ? fri : plusDays(fri, 7);
      return {
        priority: 42,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:(?:am|bis)\s+)?(?:wochenende|weekend))(?=$|[\s.,;!?)\]])/gi,
    () => {
      const day = nextWeekday(today, 6);
      return {
        priority: 40,
        kind: "date",
        date: day,
        range: { from: day, to: plusDays(day, 1) },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:bis\s+)?(?:ende\s+des\s+monats|monatsende|end\s+of\s+month|eom))(?=$|[\s.,;!?)\]])/gi,
    () => {
      const day = monthRange(todayYear, todayMonth).to;
      return {
        priority: 42,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)(in\\s+(${numberToken})\\s+(tag(?:en|e)?|wochen?|monat(?:en|e)?|days?|weeks?|months?))(?=$|[\\s.,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const n = parseCount(m[2]);
      if (!n) return null;
      const unit = m[3].toLowerCase();
      const day = unit.startsWith("m")
        ? addMonths(today, n)
        : unit.startsWith("w")
          ? plusDays(today, n * 7)
          : plusDays(today, n);
      return {
        priority: 43,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  // Explicit ISO date: 2026-12-15
  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:(?:am|bis|on|by)\s+)?(20\d{2})-(0[1-9]|1[0-2])-(0[1-9]|[12]\d|3[01]))(?=$|[\s.,;!?)\]])/gi,
    (m) => {
      const day = validCalendarDate(Number(m[2]), Number(m[3]), Number(m[4]));
      if (!day) return null;
      return {
        priority: 44,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  // Explicit German numeric date: 15.12. or 15.12.2026
  addCandidate(
    candidates,
    masked,
    /(?:^|\s)((?:(?:am|bis)\s+)?([0-3]?\d)\.([01]?\d)\.(?:(\d{2,4}))?)(?=$|[\s,;!?)\]])/gi,
    (m) => {
      const day = resolveYearlessDate(
        today,
        Number(m[3]),
        Number(m[2]),
        m[4] ? Number(m[4]) : undefined,
      );
      if (!day) return null;
      return {
        priority: 43,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  // Explicit named date: "15. Dez", "2. Dezember 2026", "15 Dec"
  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:(?:am|bis|on|by)\\s+)?([0-3]?\\d)(?:\\.|st|nd|rd|th)?\\s+(${monthToken})(?:\\s+(20\\d{2}))?)(?=$|[\\s,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const mon = monthMap[m[3].replace(/\.$/, "").toLowerCase()];
      if (!mon) return null;
      const day = resolveYearlessDate(
        today,
        mon,
        Number(m[2]),
        m[4] ? Number(m[4]) : undefined,
      );
      if (!day) return null;
      return {
        priority: 44,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  // English Month Day: "Dec 15", "December 15 2026"
  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:(?:on|by)\\s+)?(${monthToken})\\s+([0-3]?\\d)(?:st|nd|rd|th)?(?:,?\\s+(20\\d{2}))?)(?=$|[\\s,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const mon = monthMap[m[2].replace(/\.$/, "").toLowerCase()];
      if (!mon) return null;
      const day = resolveYearlessDate(
        today,
        mon,
        Number(m[3]),
        m[4] ? Number(m[4]) : undefined,
      );
      if (!day) return null;
      return {
        priority: 44,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  // Relative single-day words (from per-language table)
  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:(?:am|bis|on|by)\\s+)?(${relativeDayToken})(?:\\s+(?:${dayPartToken}))?)(?=$|[\\s.,;!?\\)\\]])`,
      "gi",
    ),
    (m) => {
      const offset = relativeDayMap[m[2].toLowerCase()];
      if (offset === undefined) return null;
      const day = plusDays(today, offset);
      const isPast = offset < 0;
      return {
        priority: 38,
        kind: isPast ? "range" : "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: !isPast,
      };
    },
  );

  // Weekdays: "Freitag", "fr", "am Freitag", "nächsten Montag", "next Fri"
  addCandidate(
    candidates,
    masked,
    new RegExp(
      `(?:^|\\s)((?:(?:am|bis|diesen|kommenden|nächsten|naechsten|on|by|this|next)\\s+)?(${wdToken})(\\.)?)(?=$|[\\s,;!?\\)\\]])`,
      "gi",
    ),
    (m, start, end) => {
      const fullRaw = m[1];
      const wordRaw = m[2];
      const hasDot = Boolean(m[3]);
      const lower = wordRaw.toLowerCase();
      const hasPrefix = fullRaw.length > wordRaw.length + (hasDot ? 1 : 0);
      if (lower === "so" && !hasPrefix && !hasDot) {
        const isCapitalized = wordRaw === "So";
        const isWhole = trimmed.toLowerCase() === "so";
        const followedByTime = times.some(
          (t) => t.start >= end && masked.slice(end, t.start).trim() === "",
        );
        if (!isCapitalized && !isWhole && !followedByTime) return null;
      }
      if (lower === "do" && !hasPrefix && !hasDot) {
        const before = masked.slice(0, start).trimEnd().toLowerCase();
        if (/(?:^|\s)to$/.test(before)) return null;
      }
      const wd = weekdayMap[lower];
      if (!wd) return null;
      const day = nextWeekday(today, wd);
      return {
        priority: lower.length <= 2 && !hasPrefix ? 32 : 36,
        kind: "date",
        date: day,
        range: { from: day, to: day },
        recurrence: null,
        label: formatDateLabel(day, today, null, locale),
        labelWithTime: (t) => formatDateLabel(day, today, t, locale),
        allowTime: true,
      };
    },
  );

  // Standalone month name (for history search: "November", "im Dezember")
  addCandidate(
    candidates,
    masked,
    new RegExp(
      `^\\s*((?:im\\s+|in\\s+)?(${monthToken})(?:\\s+(20\\d{2}))?)\\s*$`,
      "gi",
    ),
    (m) => {
      const mon = monthMap[m[2].replace(/\.$/, "").toLowerCase()];
      if (!mon) return null;
      const explicitYear = m[3] ? Number(m[3]) : undefined;
      const year =
        explicitYear ?? (mon > todayMonth ? todayYear - 1 : todayYear);
      return {
        priority: 30,
        kind: "range",
        date: null,
        range: monthRange(year, mon),
        recurrence: null,
        label: explicitYear
          ? `${vocab.fullMonths[mon]} ${year}`
          : vocab.fullMonths[mon],
        allowTime: false,
      };
    },
  );

  candidates.sort(
    (a, b) =>
      b.priority - a.priority ||
      b.end - b.start - (a.end - a.start) ||
      b.start - a.start,
  );

  const kept: Candidate[] = [];
  for (const candidate of candidates) {
    if (kept.some((k) => candidate.start < k.end && candidate.end > k.start))
      continue;
    kept.push(candidate);
  }
  kept.sort((a, b) => b.start - a.start);
  // "morgen oder Freitag": two different days, so suggest neither.
  const days = new Set(
    kept.filter((k) => k.kind === "date" && k.date).map((k) => k.date),
  );
  if (days.size > 1) return { cleanText: trimmed, today, tz, match: null };
  const chosen = kept[0] ?? null;

  if (chosen) {
    let start = chosen.start;
    let end = chosen.end;
    let time: string | null = null;
    if (chosen.allowTime) {
      const after = times.find(
        (t) => t.start >= end && /^[\s,]*$/.test(masked.slice(end, t.start)),
      );
      const before = !after
        ? times.find(
            (t) =>
              t.end <= start && /^[\s,]*$/.test(masked.slice(t.end, start)),
          )
        : undefined;
      if (after) {
        end = after.end;
        time = after.time;
      } else if (before) {
        start = before.start;
        time = before.time;
      }
    }
    const recurrence = chosen.recurrence
      ? { ...chosen.recurrence, time: time ?? chosen.recurrence.time }
      : null;
    const label =
      time && chosen.labelWithTime ? chosen.labelWithTime(time) : chosen.label;
    return {
      cleanText: cleanSpan(text, start, end),
      today,
      tz,
      match: {
        raw: text.slice(start, end),
        start,
        end,
        kind: chosen.kind,
        label,
        date: chosen.date,
        time,
        range: chosen.range,
        recurrence,
      },
    };
  }

  const timeHit = options.dateOnly ? undefined : times.at(-1);
  if (timeHit) {
    return {
      cleanText: cleanSpan(text, timeHit.start, timeHit.end),
      today,
      tz,
      match: {
        raw: text.slice(timeHit.start, timeHit.end),
        start: timeHit.start,
        end: timeHit.end,
        kind: "date",
        label: formatDateLabel(today, today, timeHit.time, locale),
        date: today,
        time: timeHit.time,
        range: { from: today, to: today },
        recurrence: null,
      },
    };
  }

  return { cleanText: trimmed, today, tz, match: null };
}

/**
 * Collects every calendar date a free-text message can refer to (used by the
 * Slack/chat policy verifier so agent authorization and `time.parse` share one
 * vocabulary).
 */
export function datesInText(request: string, today: string): Set<string> {
  const dates = new Set<string>();
  const ref = new Date(`${today}T12:00:00Z`);
  // Only a named day counts: a bare time or a week must not authorize a deadline.
  const parsed = parseNaturalDate(request, {
    now: ref,
    tz: "UTC",
    dateOnly: true,
  });
  if (parsed.match?.kind === "date" && parsed.match.date)
    dates.add(parsed.match.date);
  for (const [, y, m, d] of request.matchAll(/\b(\d{4})-(\d{2})-(\d{2})\b/g))
    dates.add(`${y}-${m}-${d}`);
  for (const [, d, m, y] of request.matchAll(
    /(?<!\d)(\d{1,2})\.(\d{1,2})\.(\d{4}|\d{2})?(?!\d)/g,
  )) {
    const year = y
      ? y.length === 2
        ? 2000 + Number(y)
        : Number(y)
      : Number(today.slice(0, 4));
    let date = validCalendarDate(year, Number(m), Number(d));
    if (date && !y && date < today)
      date = validCalendarDate(year + 1, Number(m), Number(d));
    if (date) dates.add(date);
  }
  const hasWord = (w: string) =>
    new RegExp(`(?<![\\p{L}\\d])${escapeRe(w)}(?![\\p{L}\\d])`, "iu").test(
      request,
    );
  for (const [word, offset] of Object.entries(relativeDayMap)) {
    if (hasWord(word)) dates.add(plusDays(today, offset));
  }
  const todayWd = weekday(today);
  for (const [word, wd] of Object.entries(weekdayMap)) {
    if (word.length <= 2) continue;
    if (hasWord(word)) {
      const ahead = (wd - todayWd + 7) % 7;
      dates.add(plusDays(today, ahead));
      if (ahead === 0) dates.add(plusDays(today, 7));
    }
  }
  return dates;
}

function resolveTimeZone(tz: string) {
  try {
    new Intl.DateTimeFormat("en-CA", { timeZone: tz }).format(new Date(0));
    return tz;
  } catch {
    validation("Choose a valid IANA time zone, e.g. Europe/Berlin.");
  }
}

export const timeParse = defineOp({
  name: "time.parse",
  kind: "read",
  // A web field helper; agents pass ISO dates.
  mcp: "code-only",
  summary:
    "Parse German or English natural dates, times, ranges and recurrence from text.",
  positional: ["text"],
  input: z.strictObject({
    text: z
      .string()
      .max(400)
      .describe("Free text or date expression in German or English."),
    now: datetime
      .optional()
      .describe("Reference timestamp (ISO 8601). Defaults to server now."),
    tz: z
      .string()
      .min(1)
      .max(80)
      .optional()
      .describe("IANA time zone. Defaults to the workspace timezone."),
    locale: z
      .enum(["de", "en"])
      .optional()
      .describe("Output label language (default de). Input accepts both."),
  }),
  async handler(ctx, { text, now, tz, locale }) {
    const zone = resolveTimeZone(tz ?? timezone(ctx));
    const reference = now ? new Date(now) : ctx.now;
    return parseNaturalDate(text, {
      now: reference,
      tz: zone,
      locale: locale ?? "de",
    });
  },
});
