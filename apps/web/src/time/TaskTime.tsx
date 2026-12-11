import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useLanguage, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useActors } from "../shell/data";
import { humanDuration, type TaskDetail } from "../tasks/model";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { IconClock } from "../ui/icons";
import { Popover } from "../ui/Menu";
import { useTimeSettings } from "./actions";
import { PinTaskButton } from "./Favourites";
import { dayLabel, entryLabel, localDate } from "./model";
import { TaskTimerButton, useTimer } from "./Timer";

/**
 * Compact time pill for the task panel's metadata row. Shown only when time
 * was tracked or a timer is running (never on a 0:00 task); clicking opens
 * entries, timer and manual log.
 */
export function TaskTime({ task }: { task: TaskDetail }) {
  const language = useLanguage();
  const t = useT();
  const timer = useTimer();
  const actors = useActors();
  const { zone } = useTimeSettings();
  const [open, setOpen] = useState(false);
  const { data } = useQuery({
    ...opQuery("time.list", { actor: "*", task: task.num, limit: 25 }),
    enabled: open,
  });
  const entries = data?.entries ?? [];

  if (task.status === "draft" || task.status === "trash") return null;
  const mine = timer?.entry?.task?.num === task.num;
  const running = mine || task.time.running.length > 0;
  const tracked = task.time.seconds > 0;
  if (!tracked && !running) return null;

  const label = mine
    ? tracked
      ? `${humanDuration(task.time.seconds)} ${t("webTime.runningSuffix")}`
      : t("webTime.timerLaeuft")
    : running
      ? tracked
        ? `${humanDuration(task.time.seconds)} ${t("webTime.runningSuffix")}`
        : t("webTime.laeuft2")
      : tracked
        ? humanDuration(task.time.seconds)
        : t("nav.time");

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      align="start"
      className="w-[min(340px,calc(100vw-32px))] p-3.5"
      trigger={
        <button
          type="button"
          aria-label={
            tracked
              ? t("webTime.taskTimeTooltip", {
                  duration: humanDuration(task.time.seconds),
                })
              : t("nav.time")
          }
          className={cx(
            "press inline-flex h-[30px] max-w-full shrink-0 items-center gap-[7px] rounded-full pr-3 pl-2.5 text-meta leading-none font-medium whitespace-nowrap outline-none transition-[background-color,box-shadow,color,transform] duration-150 ease-out focus-visible:outline-solid max-sm:h-11 max-sm:pr-4 max-sm:pl-3 max-sm:text-body pointer-coarse:h-11 pointer-coarse:pr-4 pointer-coarse:pl-3 pointer-coarse:text-body",
            running
              ? "bg-strom/20 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.6)]"
              : tracked
                ? "bg-fill-1 text-text shadow-[inset_0_0_0_1px_var(--color-line),inset_0_1px_0_rgb(255_255_255/0.08)] hover-fine:bg-fill-3 data-[popup-open]:bg-strom/20 data-[popup-open]:shadow-[inset_0_0_0_1px_rgb(111_157_255/0.6)]"
                : "bg-fill-1 text-text-2 shadow-[inset_0_0_0_1px_var(--color-line),inset_0_1px_0_rgb(255_255_255/0.08)] hover-fine:bg-fill-3 data-[popup-open]:bg-strom/20 data-[popup-open]:shadow-[inset_0_0_0_1px_rgb(111_157_255/0.6)]",
          )}
        >
          {running ? (
            <span className="size-2 shrink-0 rounded-full bg-strom" />
          ) : (
            <span className="shrink-0 text-text-2">
              <IconClock size={14} />
            </span>
          )}
          <span className="tabular truncate">{label}</span>
        </button>
      }
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 className="text-body font-semibold text-text">
            {t("nav.time")}{" "}
            <span className="tabular ml-1 font-mono text-meta font-normal text-text-2">
              {humanDuration(task.time.seconds)}
            </span>
          </h3>
          <TaskTimerButton task={task} />
        </div>
        {Object.entries(task.time.byActor).length > 0 && (
          <div className="flex flex-wrap gap-1.5 text-meta text-text-2">
            {Object.entries(task.time.byActor).map(([handle, seconds]) => (
              <span
                key={handle}
                className="rounded-full bg-fill-1 px-2.5 py-1 text-[12.5px]"
              >
                {actors.byHandle.get(handle)?.name ?? handle}{" "}
                <span className="tabular font-mono text-text">
                  {humanDuration(seconds)}
                </span>
              </span>
            ))}
          </div>
        )}
        {entries.length > 0 && (
          <ul className="max-h-48 divide-y divide-line overflow-y-auto overscroll-contain">
            {entries.map((entry) => (
              <li
                key={entry.id}
                className="flex items-center justify-between gap-2 py-2 text-meta"
              >
                <div className="min-w-0">
                  <p className="truncate text-text">
                    {entryLabel(entry, language)}
                  </p>
                  <p className="text-[12px] text-text-3">
                    {dayLabel(
                      localDate(entry.startedAt, zone),
                      undefined,
                      language,
                    )}{" "}
                    · {entry.person.name}
                  </p>
                </div>
                <span className="tabular shrink-0 font-mono text-text-2">
                  {entry.endedAt
                    ? humanDuration(entry.seconds)
                    : t("webTime.laeuft2")}
                </span>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="secondary"
            className="max-sm:h-11 pointer-coarse:h-11"
            onClick={() => {
              setOpen(false);
              timer?.openLine(`Z-${task.num} `);
            }}
          >
            {t("webTime.zeitNachtragen")}
          </Button>
          <PinTaskButton task={task} />
        </div>
      </div>
    </Popover>
  );
}
