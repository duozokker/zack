import { useQuery } from "@tanstack/react-query";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { slot, useT } from "../i18n";
import { opQuery } from "../lib/api";
import { useAreaOn } from "../shell/areas";
import { TodayTime } from "../time/Timer";
import { type RingState, ringState } from "../ui/StateRing";
import { isoDate, type TaskCard } from "./model";

export const doneTodayQuery = opQuery("task.list", {
  mine: true,
  statuses: ["done"],
  limit: 100,
});
const order: RingState[] = [
  "done",
  "doing",
  "agent",
  "review",
  "blocked",
  "open",
];

/**
 * The day as blocks: one per task of today, and a finished task turns to
 * chrome. Reads today's finished tasks in addition to the open list.
 */
export function DayBar({ open }: { open: TaskCard[] }) {
  const t = useT();
  const time = useAreaOn("time") ? <TodayTime /> : null;
  const { data } = useQuery(doneTodayQuery);
  const today = isoDate(new Date());
  const done = (data ?? []).filter(
    (task) => isoDate(new Date(task.updatedAt)) === today,
  );
  const total = open.length + done.length;
  // A block that turns to chrome while you watch flashes once.
  const count = done.length;
  const seen = useRef<number | null>(null);
  const [flashFrom, setFlashFrom] = useState<number | null>(null);
  useEffect(() => {
    if (!data) return;
    if (seen.current !== null && count > seen.current)
      setFlashFrom(seen.current);
    seen.current = count;
  }, [count, data]);
  const strip = useRef<HTMLDivElement>(null);
  const summary = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const blocks = strip.current;
    const controls = summary.current;
    const header = blocks?.closest("header");
    if (!total || !blocks || !controls || !header) return;
    // The full header width is available when the date wraps onto its own line.
    const measure = () => {
      const minStrip = Number.parseFloat(getComputedStyle(blocks).minWidth);
      const gap = Number.parseFloat(getComputedStyle(controls).columnGap);
      blocks.hidden =
        minStrip + gap + controls.getBoundingClientRect().width >
        header.clientWidth;
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(header);
    observer.observe(controls);
    return () => observer.disconnect();
  }, [total]);
  if (!total) return time;
  const [before, after] = t("webTasks.dayBarProgress", {
    done: slot,
    total,
  }).split(slot);
  const states = [
    ...done.map((): RingState => "done"),
    ...open.map((task) => ringState(task)),
  ].sort((a, b) => order.indexOf(a) - order.indexOf(b));
  return (
    <div className="flex min-w-0 max-w-full items-center gap-3 text-meta text-text-2 max-md:w-full max-md:text-[14.5px]">
      <div
        ref={strip}
        className="day-blocks fit max-md:[--gap:2px]"
        style={{ "--blocks": total } as CSSProperties}
        aria-hidden="true"
      >
        {states.map((state, index) => (
          <i
            // biome-ignore lint/suspicious/noArrayIndexKey: blocks have no identity, only an order
            key={index}
            data-state={state}
            data-flash={
              flashFrom !== null && index >= flashFrom && index < count
                ? ""
                : undefined
            }
            style={
              state === "done"
                ? ({
                    "--bx": `${(index * 37 + 12) % 100}%`,
                    "--by": `${(index * 53 + 30) % 100}%`,
                  } as CSSProperties)
                : undefined
            }
          />
        ))}
      </div>
      <div ref={summary} className="flex shrink-0 items-center gap-3">
        <span className="tabular whitespace-nowrap">
          {before}
          <b className="font-semibold text-text">{count}</b>
          {after}
        </span>
        {time}
      </div>
    </div>
  );
}
