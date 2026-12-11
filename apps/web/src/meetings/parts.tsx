import type { OpOutput } from "@zack/core";
import {
  formatClock,
  formatDayMonth,
  formatDayMonthYear,
  formatWeekday,
  type Language,
} from "@zack/i18n";
import type { ReactNode } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { toDate } from "../projects/time";
import { useProjects } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { Bead } from "../ui/Bead";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";

export type MeetingCardData = OpOutput<"meeting.get">;
export type MeetingTask = MeetingCardData["tasks"][number];

export const providerName = {
  google: "webMeetings.googleMeet",
  upload: "webMeetings.uploaded",
  slack: "webMeetings.slackHuddle",
} as const;

function shortMeetingDate(value: string | Date, language: Language) {
  const date =
    typeof value === "string" && /^\d{4}-\d{2}-\d{2}$/.test(value)
      ? new Date(`${value}T00:00:00`)
      : toDate(value);
  const format =
    date.getFullYear() === new Date().getFullYear()
      ? formatDayMonth
      : formatDayMonthYear;
  return format(language, date);
}

/** "Di., 8. Dez., 10:00" */
export function when(at: string, language: Language) {
  const date = toDate(at);
  return `${formatWeekday(language, date)}, ${shortMeetingDate(date, language)}, ${formatClock(language, date)}`;
}

export function Section({
  title,
  hint,
  children,
  id,
}: {
  title: string;
  hint?: ReactNode;
  children: ReactNode;
  id: string;
}) {
  return (
    <section aria-labelledby={id} className="flex flex-col gap-2.5">
      <div className="px-1">
        <h2 id={id} className="text-title font-semibold text-text">
          {title}
        </h2>
        {hint && <p className="mt-0.5 text-meta text-text-2">{hint}</p>}
      </div>
      {children}
    </section>
  );
}

export function Tile({
  children,
  className,
}: {
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx("glass-tile rounded-[18px] px-4 py-3", className)}>
      {children}
    </div>
  );
}

/** Points as short lines: decisions, open questions, what changed. */
export function Points({ items, empty }: { items: string[]; empty?: string }) {
  if (!items.length)
    return empty ? <p className="text-body text-text-3">{empty}</p> : null;
  return (
    <ul className="flex flex-col gap-1.5">
      {items.map((item) => (
        <li key={item} className="flex gap-2.5 text-body text-text">
          <span
            aria-hidden="true"
            className="mt-[9px] size-1.5 shrink-0 rounded-full bg-text-3"
          />
          <span className="min-w-0 break-words">{item}</span>
        </li>
      ))}
    </ul>
  );
}

const statusLabel: Partial<Record<string, PlainKey>> = {
  draft: "webMeetings.proposal",
  backlog: "labels.statusBacklog",
  todo: "labels.statusTodo",
  doing: "labels.statusDoing",
  review: "webMeetings.review",
  blocked: "webMeetings.blocked",
  done: "labels.statusDone",
  trash: "webMeetings.discarded",
};

/** A task row: opens the task panel, where everything can be changed. */
export function TaskRow({
  task,
}: {
  task: {
    num: number;
    title: string;
    status?: string;
    assignee: string | null;
    dueOn?: string | null;
    project?: string | null;
    done?: boolean;
  };
}) {
  const t = useT();
  const language = useLanguage();
  const openTask = useOpenTask();
  const { hue } = useProjects();
  const status = task.status ?? (task.done ? "done" : "todo");
  const statusKey = statusLabel[status];
  return (
    <li>
      <button
        type="button"
        onClick={() => openTask(task.num)}
        className="press flex w-full min-w-0 items-center gap-3 rounded-control px-2 py-2 text-left hover-fine:bg-fill-1"
      >
        <span
          aria-hidden="true"
          className={cx(
            "size-[18px] shrink-0 rounded-full",
            status === "done"
              ? "bg-minze/80"
              : status === "draft"
                ? "border border-dashed border-contrast/45"
                : "shadow-[inset_0_0_0_1.5px_var(--color-line-strong)]",
          )}
        />
        <span className="min-w-0 flex-1">
          <span
            className={cx(
              "block truncate text-body",
              status === "done"
                ? "text-text-2 line-through decoration-text-3"
                : "text-text",
            )}
          >
            {task.title}
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-meta text-text-2">
            {task.project && <Bead hue={hue(task.project)} size={7} />}
            <span className="truncate">
              {[
                task.assignee
                  ? `@${task.assignee}`
                  : t("webMeetings.unassigned"),
                task.dueOn
                  ? t("webMeetings.dueBy", {
                      date: shortMeetingDate(task.dueOn, language),
                    })
                  : null,
                `Z-${task.num}`,
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </span>
        </span>
        <Chip
          tone={
            status === "draft" ? "draft" : status === "done" ? "ok" : "default"
          }
        >
          {statusKey ? t(statusKey) : status}
        </Chip>
      </button>
    </li>
  );
}
