import type { OpInput, OpOutput } from "@zack/core";
import {
  formatDayMonth,
  formatRelative,
  formatWeekday,
  type Language,
  type PlainKey,
  t,
} from "@zack/i18n";
import { sideKey, statusKey } from "./labels";

export type TaskCard = OpOutput<"task.list">[number];
export type TaskDetail = OpOutput<"task.get">;
export type TaskFilter = OpInput<"task.list">;
export type Status = TaskCard["status"];
export type Weight = TaskCard["weight"];
export type Priority = TaskCard["priority"];
export type Side = NonNullable<TaskCard["side"]>;
export type Actor = OpOutput<"actor.list">[number];
export type Project = OpOutput<"project.list">[number];
export type Tier = Project["tier"];

export const pinboardFilter = {
  assignee: null,
  statuses: ["todo", "backlog", "doing"],
  limit: 500,
} satisfies TaskFilter;

export const openStatuses: Status[] = [
  "draft",
  "backlog",
  "todo",
  "doing",
  "review",
];

const legacyMap = <K extends string>(keys: Record<K, PlainKey>) =>
  Object.fromEntries(
    Object.entries(keys).map(([k, key]) => [k, t("de", key as PlainKey)]),
  ) as Record<K, string>;

export const statusLabel: Record<Status, string> = legacyMap(statusKey);
export const sideLabel: Record<Side, string> = legacyMap(sideKey);
export const tiers: Tier[] = ["firma", "produkt", "beratung"];

export const taskId = (num: number) => `Z-${num}`;

/** Local calendar date as YYYY-MM-DD. */
export function isoDate(date: Date) {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}
export function addDays(date: Date, days: number) {
  const next = new Date(date);
  next.setDate(next.getDate() + days);
  return next;
}

/** "Today", "Tomorrow", "Fri", "12 Jan" for a YYYY-MM-DD date, in `language`. */
export function dueLabel(due: string, now = new Date(), language: Language) {
  const today = isoDate(now);
  if (due === today) return t(language, "dates.today");
  if (due === isoDate(addDays(now, 1))) return t(language, "dates.tomorrow");
  if (due === isoDate(addDays(now, -1))) return t(language, "dates.yesterday");
  const date = new Date(`${due}T12:00:00`);
  const days = Math.round((date.getTime() - now.getTime()) / 86_400_000);
  if (days > 0 && days < 7) return formatWeekday(language, date);
  return formatDayMonth(language, date);
}

/** Whole days until a timestamp, rounded up; 0 means today or past. */
export function daysLeft(at: string, now = new Date()) {
  return Math.max(
    0,
    Math.ceil((new Date(at).getTime() - now.getTime()) / 86_400_000),
  );
}

/** Planned for a later day: not part of today's list until that day. */
export function plannedLater(task: Pick<TaskCard, "plannedOn">, today: string) {
  return !!task.plannedOn && task.plannedOn > today;
}

/** Explicit consequence for a backlog task's expiry countdown. */
export function expiryPhrase(days: number, language: Language) {
  if (days <= 0) return t(language, "webTasks.expiryToday");
  if (days === 1) return t(language, "webTasks.expiryTomorrow");
  return t(language, "webTasks.expiryDays", { days });
}

/** Human-readable duration ("8h 15m", "45m") that never reads like a clock time. */
export function humanDuration(seconds = 0) {
  const total = Math.max(0, Math.floor(seconds));
  if (total === 0) return "0m";
  if (total < 60) return "< 1m";
  const mins = Math.floor(total / 60);
  const hours = Math.floor(mins / 60);
  const rem = mins % 60;
  if (hours === 0) return `${rem}m`;
  return rem === 0 ? `${hours}h` : `${hours}h ${rem}m`;
}

/** The next upcoming weekday planning target: Friday on Mon–Thu, Monday on Fri–Sun. */
export function nextPlanDay(now = new Date(), language: Language) {
  const day = now.getDay();
  if (day >= 1 && day <= 4) {
    const target = addDays(now, 5 - day);
    return {
      label: t(language, "webTasks.planFriday"),
      short: t(language, "webTasks.friday"),
      date: isoDate(target),
    };
  }
  const offset = (8 - day) % 7 || 7;
  const target = addDays(now, offset);
  return {
    label: t(language, "webTasks.planMonday"),
    short: t(language, "webTasks.monday"),
    date: isoDate(target),
  };
}

/** "5 minutes ago", "yesterday", "3 months ago", in `language`. */
export function timeAgo(at: string, now = new Date(), language: Language) {
  const seconds = (new Date(at).getTime() - now.getTime()) / 1000;
  const steps: [Intl.RelativeTimeFormatUnit, number][] = [
    ["second", 60],
    ["minute", 60],
    ["hour", 24],
    ["day", 30],
    ["month", 12],
    ["year", Number.POSITIVE_INFINITY],
  ];
  let value = seconds;
  for (const [unit, size] of steps) {
    if (Math.abs(value) < size) {
      if (unit === "second") return t(language, "dates.justNow");
      return formatRelative(language, Math.round(value), unit);
    }
    value /= size;
  }
  return "";
}

export function offersStatus(
  status: TaskCard["status"],
  next: TaskCard["status"],
) {
  if (status === "draft" || status === "trash") return false;
  if (status === "done") return next === "todo";
  if (next === "doing") return status === "todo" || status === "backlog";
  if (next === "todo") return status === "doing" || status === "backlog";
  return true;
}

export function agentRefusal(
  t: Partial<Pick<TaskCard, "weight" | "assignee" | "status">>,
) {
  if (t.weight === "hard") return "taskDrag.hardNeedsPerson";
  if (
    t.weight === "big" &&
    !t.assignee &&
    ["todo", "doing", "backlog"].includes(t.status ?? "")
  )
    return "taskDrag.bigNeedsPerson";
}
