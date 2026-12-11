import type { OpOutput } from "@zack/core";
import { durationSeconds } from "@zack/core/duration";
import { phraseWords } from "@zack/core/phrase";
import {
  formatDate,
  formatMoney,
  formatNumber,
  type Language,
  translator,
} from "@zack/i18n";
import { toDate } from "../projects/time";

export type Entry = OpOutput<"time.list">["entries"][number];
export type Timesheet = OpOutput<"time.week">;
export type TimeSettings = OpOutput<"time.settings">;
export type Finding = OpOutput<"time.audit">["findings"][number];
export type Range = { from: string; to: string };

/** A range the localized quick-entry input can parse back. */
export function rangePrefill(start: string, end: string, language: Language) {
  return `${start} ${phraseWords[language].to[0]} ${end} `;
}

export const defaultZone = "Europe/Berlin";
const dateFormatter = new Map<string, Intl.DateTimeFormat>();
function parts(at: Date | string | number, zone: string) {
  let formatter = dateFormatter.get(zone);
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
    dateFormatter.set(zone, formatter);
  }
  return formatter
    .format(typeof at === "string" ? toDate(at) : new Date(at))
    .replace(" ", "T");
}
export function localDate(
  at: Date | string | number = new Date(),
  zone = defaultZone,
) {
  return parts(at, zone).slice(0, 10);
}
export function localInput(at: string, zone: string) {
  return parts(at, zone).slice(0, 16);
}
export function clockTime(at: string, zone: string) {
  return parts(at, zone).slice(11, 16);
}
export function dateTime(
  local: string,
  zone: string,
  { later = false, shiftPastGap = false, language = "de" as Language } = {},
) {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2})?$/.test(local))
    throw new Error(translator(language)("webTime.dateWithTime"));
  const clock = local.length === 16 ? `${local}:00` : local;
  const utc = Date.parse(`${clock}Z`);
  if (!Number.isFinite(utc))
    throw new Error(translator(language)("webTime.invalidDate"));
  const offsets = [utc - 86400000, utc, utc + 86400000].map(
    (at) => Date.parse(`${parts(at, zone)}Z`) - at,
  );
  const possible = offsets.map((offset) => utc - offset);
  const candidates = possible.filter((at) => parts(at, zone) === clock);
  if (!candidates.length && shiftPastGap)
    candidates.push(...possible.filter((at) => parts(at, zone) > clock));
  if (!candidates.length)
    throw new Error(translator(language)("webTime.daylightSavingGap"));
  return new Date(
    later ? Math.max(...candidates) : Math.min(...candidates),
  ).toISOString();
}
export const plusDays = (date: string, days: number) =>
  new Date(Date.parse(date) + days * 86400000).toISOString().slice(0, 10);
const shortGermanWeekdays = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
export function weekdayLabel(
  day: string | number,
  language: Language,
  style: "short" | "long" = "short",
) {
  const date = typeof day === "number" ? plusDays("2026-01-05", day) : day;
  if (language === "de" && style === "short")
    return shortGermanWeekdays[(new Date(date).getUTCDay() + 6) % 7];
  return formatDate(language, date, { weekday: style, timeZone: "UTC" });
}

export function shortDate(day: string, language: Language) {
  return formatDate(language, day, {
    day: "2-digit",
    month: "2-digit",
    timeZone: "UTC",
  });
}

export const weekday = (date: string) => new Date(date).getUTCDay() || 7;
export const monday = (date: string) => plusDays(date, 1 - weekday(date));
export function weekNumber(date: string) {
  const thursday = plusDays(monday(date), 3);
  return (
    Math.floor(
      (Date.parse(thursday) - Date.parse(`${thursday.slice(0, 4)}-01-01`)) /
        604800000,
    ) + 1
  );
}
const shortDay = {
  timeZone: "UTC",
  day: "numeric",
  month: "short",
  year: "numeric",
} as const;
const fullDay = {
  timeZone: "UTC",
  weekday: "long",
  day: "numeric",
  month: "short",
} as const;
export function dayLabel(day: string, full = false, language: Language) {
  return formatDate(language, day, full ? fullDay : shortDay);
}
const pad = (n: number) => String(n).padStart(2, "0");
export function duration(seconds = 0, live = false) {
  const value = Math.max(0, Math.floor(seconds));
  return `${Math.floor(value / 3600)}:${pad(Math.floor(value / 60) % 60)}${live ? `:${pad(value % 60)}` : ""}`;
}
export function durationInput(value: string) {
  const clean = value.trim();
  return /^\d+[,.]\d+$/.test(clean) ? `${clean}h` : clean;
}
const decimalHours = {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
};
export const decimal = (seconds: number, language: Language) =>
  formatNumber(language, seconds / 3600, decimalHours);
export const decimalInput = (value: number, language: Language) =>
  formatNumber(language, value, {
    useGrouping: false,
    maximumFractionDigits: 2,
    minimumFractionDigits: 2,
  });
export function money(cents: number, currency = "EUR", language: Language) {
  return formatMoney(language, cents, currency);
}
export const entryLabel = (entry: Entry, language: Language) =>
  entry.description ||
  entry.task?.title ||
  entry.project?.name ||
  translator(language)("webTime.ohneProjekt");
export const weekLabels = {
  open: "webTime.weekOpen",
  submitted: "webTime.weekSubmitted",
  approved: "webTime.weekApproved",
  rejected: "webTime.weekReturned",
} as const;
export function freezeReason(
  entry: Entry,
  config: TimeSettings | undefined,
  zone: string,
  approvedWeeks: string[] = [],
  language: Language,
) {
  const t = translator(language);
  const first = localDate(entry.startedAt, zone);
  const last = localDate(
    entry.endedAt ? Date.parse(entry.endedAt) - 1 : Date.now(),
    zone,
  );
  const week =
    entry.week?.state === "approved"
      ? entry.week.week
      : approvedWeeks.find(
          (week) => first <= plusDays(week, 6) && last >= week,
        );
  const label = entry.invoiceRef
    ? t("webTime.abgerechnetZumBearbeitenAbrechnung", {
        invoiceRef: entry.invoiceRef,
      })
    : config?.lockedUntil && first <= config.lockedUntil
      ? t("webTime.gesperrtBisZumBearbeiten", {
          dayLabel: dayLabel(config.lockedUntil, false, language),
        })
      : week
        ? t("webTime.freigegebenKwZumBearbeiten", {
            weekNumber: weekNumber(week),
          })
        : null;
  return { label, frozen: Boolean(label) };
}

export function previewDuration(value: string) {
  const clean = durationInput(value);
  return clean ? durationSeconds(clean) : 0;
}

export function gridMove(row: number, col: number, key: string, rows: number) {
  const step = {
    ArrowRight: [0, 1],
    ArrowLeft: [0, -1],
    ArrowDown: [1, 0],
    ArrowUp: [-1, 0],
  }[key];
  if (!step || !rows) return null;
  return {
    row: Math.min(rows - 1, Math.max(0, row + step[0])),
    col: Math.min(6, Math.max(0, col + step[1])),
  };
}

export function reviewTaskText(finding: Finding, language: Language) {
  return {
    title: translator(language)("webTime.zeiteintragPruefen"),
    body: `${findingText(finding, language)}${finding.tasks[0] ? ` · Z-${finding.tasks[0]}` : ""}`,
  };
}

export function findingText(
  { kind, numbers, date }: Finding,
  language: Language,
) {
  const t = translator(language);
  const time = duration(Number(numbers.seconds ?? 0));
  switch (kind) {
    case "overlap":
      return t("webTime.zweiEintraegeUeberschneidenSich", {
        value:
          Number(numbers.seconds) < 60
            ? t("webTime.secondsShort", { seconds: numbers.seconds })
            : t("webTime.std11", { value: time }),
      });
    case "long_entry":
      return t("webTime.einEintragDauertStd", { time });
    case "long_timer":
      return t("webTime.derTimerLaeuftSeit", { time });
    case "missing_day":
      return t("webTime.keineZeitErfasstAm", {
        value:
          date && language === "en"
            ? dayLabel(date, false, language)
            : (date ?? t("webTime.workday")),
      });
    case "long_day":
      return t("webTime.auditLongDay", { time });
    case "low_capacity":
      return t("webTime.auditLowCapacity", {
        time,
        capacity: duration(Number(numbers.capacitySeconds)),
      });
    case "billable_without_description":
      return t("webTime.abrechenbareZeitOhneBeschreibung");
    case "archived_project":
      return t("webTime.zeitAufEinemArchivierten");
    case "trashed_task":
      return t("webTime.zeitAufEinerAufgabe");
    case "late_change":
      return t("webTime.eintragSpaeterErfasstOder", {
        lateDays: Number(numbers.lateDays),
        rawCount:
          language === "de"
            ? String(numbers.lateDays)
            : formatNumber(language, Number(numbers.lateDays)),
      });
    case "changed_after_approval":
      return t("webTime.eintragNachDerWochenfreigabe");
    case "changed_after_invoice":
      return t("webTime.eintragNachRechnungGeaendert", {
        invoiceRef: numbers.invoiceRef,
      });
    case "duplicate":
      return t("webTime.auditIdenticalEntries", {
        count: Number(numbers.count),
        rawCount:
          language === "de"
            ? String(numbers.count)
            : formatNumber(language, Number(numbers.count)),
      });
    case "weekend":
      return t("webTime.auditWeekend", { time });
    case "task_over_weight":
      return t("webTime.auditTaskOverWeight", {
        time,
        threshold: duration(Number(numbers.thresholdSeconds)),
      });
    case "after_done":
      return t("webTime.auditAfterDone", { time });
    case "agent_written":
      return t("webTime.zeitVonEinemAgenten");
  }
}
