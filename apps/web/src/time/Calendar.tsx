import { useQuery, useQueryClient } from "@tanstack/react-query";
import { type PointerEvent, useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { useMe, useProjects } from "../shell/data";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage } from "../ui/Input";
import { IconClose } from "../ui/icons";
import { usePhone } from "../ui/media";
import { toast } from "../ui/Toast";
import { useDragEscape } from "../ui/useDragEscape";
import { useTimeSettings, useTimeWrite } from "./actions";
import {
  type CalendarBlock,
  type CalendarDay,
  calendarLayout,
  calendarTicks,
  moveCalendar,
  quarter,
  snapCalendar,
} from "./calendar";
import { EntryLine } from "./Day";
import {
  clockTime,
  dateTime,
  dayLabel,
  entryLabel,
  freezeReason,
  monday,
  plusDays,
  rangePrefill,
  weekNumber,
} from "./model";
import { useTimer } from "./Timer";
import { PeriodNav, TimeSection } from "./ui";

const pixelPerMinute = 0.83;
const toPixels = (milliseconds: number) =>
  (milliseconds / 60000) * pixelPerMinute;
const toMs = (pixels: number) => (pixels / pixelPerMinute) * 60000;
type Mode = "create" | "move" | "start" | "end";
const hintKey = "zeit.kalender.tipp";
type Range = { start: number; end: number };
/**
 * Time can only be logged up to now: the end is cut off there, and the start
 * a person chose stays. A range that starts at or after now comes back
 * empty (start not before end).
 */
export function untilNow(
  day: CalendarDay,
  start: number,
  end: number,
  now: number,
): Range {
  // Whole minutes, like the line it fills: 30 s after 14:00 is not a range yet.
  const minute = (at: number) => Math.floor(at / 60000) * 60000;
  return {
    start: minute(Math.max(day.start, start)),
    end: minute(Math.min(end, day.end, now)),
  };
}
/**
 * What a keyboard press on a day offers: 09:00 to 10:00 once that hour is
 * over, else the last hour up to now, on quarter hours. Empty before 00:15
 * and on a day that has not begun.
 */
export function keyboardSlot(day: CalendarDay, nine: number, now: number) {
  if (nine + 3600000 <= now) return { start: nine, end: nine + 3600000 };
  const end =
    day.start +
    Math.floor((Math.min(now, day.end) - day.start) / quarter) * quarter;
  return { start: Math.max(day.start, end - 3600000), end };
}
/**
 * A moved block stays on the day it was dropped on and ends by the end of
 * that day and by now: it slides earlier and keeps its length. Null when it
 * does not fit there.
 */
export function fitMove(range: Range, day: CalendarDay, now: number) {
  const late = Math.max(0, range.end - Math.min(day.end, now));
  return range.start - late < day.start
    ? null
    : { start: range.start - late, end: range.end - late };
}
/** A range the server takes: it starts before it ends and ends by now. */
export function writable(range: Range, now: number) {
  return range.start < range.end && range.end <= now;
}
type Drag = {
  mode: Mode;
  day: CalendarDay;
  block?: CalendarBlock;
  target: HTMLElement;
  rect: DOMRect;
  columnRect?: DOMRect;
  y: number;
  x: number;
};

export function CalendarView({
  week,
  setWeek,
  today,
  nav = true,
}: {
  week: string;
  setWeek: (week: string) => void;
  today: string;
  /** Off where the page already shows the week and its arrows. */
  nav?: boolean;
}) {
  const language = useLanguage();
  const t = useT();
  const phone = usePhone();
  const me = useMe();
  const { config, zone } = useTimeSettings();
  const { write } = useTimeWrite();
  const client = useQueryClient();
  const projects = useProjects();
  const timer = useTimer();
  const weekEnd = plusDays(week, 6);
  const [picked, setPicked] = useState(
    today >= week && today <= weekEnd ? today : week,
  );
  const day = picked >= week && picked <= weekEnd ? picked : week;
  const [edit, setEdit] = useState<string>();
  const query = opQuery("time.list", {
    actor: me.handle,
    from: week,
    to: weekEnd,
    limit: 500,
  });
  const result = useQuery(query);
  const scroll = useRef<HTMLDivElement>(null);
  const columns = useRef<HTMLDivElement>(null);
  const ghost = useRef<HTMLDivElement>(null);
  const [hint, setHint] = useState(false);
  useEffect(() => {
    try {
      setHint(!localStorage.getItem(hintKey));
    } catch {}
  }, []);
  const closeHint = () => {
    setHint(false);
    try {
      localStorage.setItem(hintKey, "1");
    } catch {}
  };
  const drag = useRef<Drag | null>(null);
  const suppressClick = useRef(0);
  const watchEscape = useDragEscape(cancel);
  const untilNowText = t("webTime.onlyUntilNow");
  const dates = phone
    ? [day]
    : Array.from({ length: 7 }, (_, index) => plusDays(week, index));
  const days = calendarLayout(
    result.data?.entries ?? [],
    dates,
    zone,
    Date.now(),
  );
  const height = toPixels(
    Math.max(...days.map((day) => day.end - day.start), 86400000),
  );
  const selected = result.data?.entries.find((entry) => entry.id === edit);
  useEffect(() => {
    if (scroll.current) scroll.current.scrollTop = 7 * 60 * pixelPerMinute - 8;
  }, []);

  // A drawn block becomes words in the line: say what it was, press Enter.
  function seed(day: CalendarDay, start: number, end: number) {
    const range = untilNow(day, start, end, Date.now());
    if (range.start >= range.end) {
      toast(untilNowText);
      return;
    }
    const at = (time: number) => clockTime(new Date(time).toISOString(), zone);
    timer?.openLine(
      rangePrefill(at(range.start), at(range.end), language),
      day.date,
    );
  }
  function blankClick(date: CalendarDay) {
    const nine = Date.parse(dateTime(`${date.date}T09:00`, zone, { language }));
    const slot = keyboardSlot(date, nine, Date.now());
    seed(date, slot.start, slot.end);
  }
  function begin(
    event: PointerEvent<HTMLElement>,
    date: CalendarDay,
    mode: Mode,
    block?: CalendarBlock,
  ) {
    const column = event.currentTarget.closest<HTMLElement>(
      "[data-calendar-day]",
    );
    if (event.button !== 0 || !column || event.pointerType !== "mouse") return;
    if (
      mode !== "create" &&
      (!block?.entry.endedAt ||
        freezeReason(block.entry, config, zone, undefined, language).frozen)
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = {
      mode,
      day: date,
      block,
      target: event.currentTarget,
      rect: column.getBoundingClientRect(),
      columnRect: columns.current?.getBoundingClientRect(),
      y: event.clientY,
      x: event.clientX,
    };
    watchEscape(event);
  }
  function moving(event: PointerEvent<HTMLElement>) {
    const state = drag.current;
    const draw = ghost.current;
    if (!state || !draw) return;
    if (
      state.mode !== "create" &&
      Math.hypot(event.clientX - state.x, event.clientY - state.y) < 4
    )
      return;
    const next = interval(state, event.clientX, event.clientY, false);
    // The preview follows the rule of the write: nothing that cannot be saved.
    if (!writable(next, Date.now())) {
      draw.hidden = true;
      return;
    }
    const column = days.indexOf(next.day);
    const width = (state.columnRect?.width ?? state.rect.width) / days.length;
    draw.style.width = `${width - 4}px`;
    draw.style.height = `${Math.max(14, toPixels(Math.min(next.end, next.day.end) - Math.max(next.start, next.day.start)))}px`;
    draw.style.transform = `translate(${column * width + 2}px,${toPixels(Math.max(next.day.start, next.start) - next.day.start)}px)`;
    draw.hidden = false;
  }
  function interval(state: Drag, x: number, y: number, snap: boolean) {
    const now = Date.now();
    const relative = (at: number) =>
      toMs(at - state.rect.top) + state.day.start;
    const convert = (at: number) => (snap ? snapCalendar(at) : at);
    if (state.mode === "create") {
      const first = Math.min(
        state.day.end - quarter,
        Math.max(state.day.start, convert(relative(Math.min(y, state.y)))),
      );
      const end =
        Math.abs(y - state.y) < 4
          ? first + 3600000
          : Math.max(first + quarter, convert(relative(Math.max(y, state.y))));
      return { day: state.day, ...untilNow(state.day, first, end, now) };
    }
    const original = state.block?.entry;
    const start = Date.parse(original?.startedAt ?? "");
    const end = Date.parse(original?.endedAt ?? "");
    const offset = toMs(y - state.y);
    if (state.mode === "move") {
      const bounds = state.columnRect;
      const column = bounds
        ? Math.min(
            days.length - 1,
            Math.max(
              0,
              Math.floor((x - bounds.left) / (bounds.width / days.length)),
            ),
          )
        : 0;
      const date = days[column] ?? state.day;
      const timeline = moveCalendar(
        start,
        end,
        state.day,
        date,
        offset,
        zone,
        snap,
      );
      const fitted = fitMove(timeline, date, now);
      return {
        start: fitted?.start ?? Number.NaN,
        end: fitted?.end ?? Number.NaN,
        day: date,
      };
    }
    return {
      day: state.day,
      start:
        state.mode === "start"
          ? Math.min(
              end - quarter,
              Math.max(state.day.start, convert(start + offset)),
            )
          : start,
      end:
        state.mode === "end"
          ? Math.min(
              now,
              Math.max(
                start + quarter,
                Math.min(state.day.end, convert(end + offset)),
              ),
            )
          : end,
    };
  }
  function cancel() {
    drag.current = null;
    if (ghost.current) ghost.current.hidden = true;
  }
  function finish(event: PointerEvent<HTMLElement>) {
    const state = drag.current;
    if (!state) return;
    cancel();
    if (state.target.hasPointerCapture(event.pointerId))
      state.target.releasePointerCapture(event.pointerId);
    if (
      state.mode !== "create" &&
      Math.hypot(event.clientX - state.x, event.clientY - state.y) < 4
    )
      return;
    suppressClick.current = performance.now() + 200;
    const next = interval(state, event.clientX, event.clientY, true);
    if (state.mode === "create") {
      seed(next.day, next.start, next.end);
      return;
    }
    const entry = state.block?.entry;
    if (!entry) return;
    if (!writable(next, Date.now())) {
      toast(untilNowText);
      return;
    }
    const start = new Date(next.start).toISOString();
    const end = new Date(next.end).toISOString();
    void write(
      "time.update",
      { id: entry.id, start, end },
      t("webTime.zeitVerschoben"),
      () => {
        const previous = client.getQueryData(query.queryKey);
        client.setQueryData(
          query.queryKey,
          (data) =>
            data && {
              ...data,
              entries: data.entries.map((row) =>
                row.id === entry.id
                  ? {
                      ...row,
                      startedAt: start,
                      endedAt: end,
                      seconds: Math.floor((next.end - next.start) / 1000),
                    }
                  : row,
              ),
            },
        );
        return () => {
          client.setQueryData(query.queryKey, previous);
        };
      },
    ).catch((error) => toast.error(errorText(error)));
  }
  const pointer = {
    onPointerMove: moving,
    onPointerUp: finish,
    onPointerCancel: cancel,
  };
  const empty = result.data && !result.data.entries.length;
  const ghostDay = dates.includes(today) ? today : dates[0];
  return (
    <div className="space-y-4">
      {hint && !phone && (
        <p className="flex items-start justify-between gap-3 rounded-card bg-fill-1 px-3.5 py-2.5 text-meta text-text-2">
          <span>{t("webTime.dieBloeckeSindDeine")}</span>
          <button
            type="button"
            aria-label={t("webTime.hinweisSchliessen")}
            className="press -my-1 -mr-1.5 flex size-7 shrink-0 items-center justify-center rounded-full text-text-3 hover-fine:bg-fill-2 hover-fine:text-text"
            onClick={closeHint}
          >
            <IconClose size={13} />
          </button>
        </p>
      )}
      <div
        className={`flex flex-wrap items-center justify-between gap-2 ${nav ? "" : "hidden"}`}
      >
        <PeriodNav
          label={
            phone
              ? dayLabel(day, true, language)
              : t("webTime.kw", {
                  weekNumber: weekNumber(week),
                  dayLabel: dayLabel(week, undefined, language),
                  dayLabel2: dayLabel(weekEnd, undefined, language),
                })
          }
          onBack={() => {
            if (!phone) setWeek(plusDays(week, -7));
            else {
              const next = plusDays(day, -1);
              setPicked(next);
              if (next < week) setWeek(monday(next));
            }
          }}
          onNext={() => {
            if (!phone) setWeek(plusDays(week, 7));
            else {
              const next = plusDays(day, 1);
              setPicked(next);
              if (next > weekEnd) setWeek(monday(next));
            }
          }}
          onToday={() => {
            setPicked(today);
            setWeek(monday(today));
          }}
        />
        <Button variant="primary" onClick={() => timer?.openLine()}>
          {t("webTime.zeitErfassen")}
        </Button>
      </div>
      {result.isError && <FieldMessage>{errorText(result.error)}</FieldMessage>}
      <TimeSection className="!p-0">
        <div
          className="grid border-b border-line pl-12"
          style={{
            gridTemplateColumns: `repeat(${days.length}, minmax(0,1fr))`,
          }}
        >
          {days.map((date) => (
            <div
              key={date.date}
              className={`border-l border-line p-2 text-center text-meta font-medium ${date.date === today ? "text-strom" : "text-text-2"}`}
            >
              {dayLabel(date.date, true, language)}
              {date.end - date.start !== 86400000 && (
                <span className="block text-[11px] text-text-3">
                  {t("webTime.stunden", {
                    value: (date.end - date.start) / 3600000,
                  })}
                </span>
              )}
            </div>
          ))}
        </div>
        <div
          ref={scroll}
          className="h-[min(60vh,570px)] overflow-y-auto overscroll-contain"
        >
          <div className="relative pl-12" style={{ height }}>
            {days.length > 0 &&
              (() => {
                const ruler =
                  days.find((day) => day.end - day.start === 86400000) ??
                  days[0];
                return calendarTicks(ruler, zone)
                  .slice(1)
                  .map(({ at, label }) => (
                    <span
                      key={at}
                      className="pointer-events-none absolute left-2 -translate-y-1/2 font-mono text-[10px] text-text-3"
                      style={{ top: toPixels(at - ruler.start) }}
                    >
                      {label}
                    </span>
                  ));
              })()}
            <div
              className="relative grid h-full"
              ref={columns}
              style={{
                gridTemplateColumns: `repeat(${days.length}, minmax(0,1fr))`,
              }}
            >
              {days.map((date) => (
                <div
                  key={date.date}
                  data-calendar-day={date.date}
                  className="relative min-w-0 border-l border-line"
                  style={{
                    height: toPixels(date.end - date.start),
                    backgroundSize: `100% ${60 * pixelPerMinute}px`,
                    backgroundImage:
                      "linear-gradient(to bottom, var(--color-line) 1px, transparent 1px)",
                  }}
                >
                  {empty && date.date === ghostDay && (
                    <div
                      aria-hidden
                      className="pointer-events-none absolute inset-x-1 z-10 rounded-control border border-dashed border-line-strong px-1.5 py-1 text-[12px] leading-tight text-text-3"
                      style={{
                        top: toPixels(
                          Date.parse(
                            dateTime(`${date.date}T10:00`, zone, { language }),
                          ) - date.start,
                        ),
                        height: toPixels(90 * 60000),
                      }}
                    >
                      {t("webTime.hierZiehenUmZeit")}
                    </div>
                  )}
                  {days.length > 1 &&
                    date.end - date.start !== 86400000 &&
                    calendarTicks(date, zone)
                      .slice(1)
                      .map(({ at, label }) => (
                        <span
                          key={at}
                          className="pointer-events-none absolute right-0.5 z-10 rounded bg-ink px-0.5 font-mono text-[10px] text-text-3"
                          style={{ top: toPixels(at - date.start) }}
                        >
                          {label}
                        </span>
                      ))}
                  <button
                    type="button"
                    className="absolute inset-0 w-full touch-pan-y"
                    aria-label={t("webTime.zeitEintragen", {
                      dayLabel: dayLabel(date.date, true, language),
                    })}
                    onPointerDown={(event) => begin(event, date, "create")}
                    {...pointer}
                    onClick={(event) => {
                      if (!event.detail) blankClick(date);
                      else if (
                        phone ||
                        !window.matchMedia("(pointer:fine)").matches
                      ) {
                        const position =
                          event.clientY -
                          event.currentTarget.getBoundingClientRect().top;
                        const start = Math.min(
                          date.end - quarter,
                          Math.max(
                            date.start,
                            snapCalendar(date.start + toMs(position)),
                          ),
                        );
                        seed(date, start, Math.min(date.end, start + 3600000));
                      }
                    }}
                  />
                  {date.blocks.map((block) => {
                    const { entry } = block;
                    const prevDay = block.start > Date.parse(entry.startedAt);
                    const nextDay =
                      entry.endedAt && block.end < Date.parse(entry.endedAt);
                    const allowed =
                      !phone &&
                      entry.endedAt &&
                      !freezeReason(entry, config, zone, undefined, language)
                        .frozen;
                    const overlap = block.lanes > 1;
                    return (
                      <div
                        key={entry.id}
                        className={`group absolute rounded-control border-l-2 bg-[color-mix(in_srgb,var(--event-hue),var(--color-ink)_78%)] ${overlap ? "border-bernstein" : "border-strom"}`}
                        style={
                          {
                            top: toPixels(block.start - date.start),
                            height: Math.max(
                              17,
                              toPixels(block.end - block.start) - 1,
                            ),
                            left: `calc(${(100 * block.lane) / block.lanes}% + 2px)`,
                            width: `calc(${100 / block.lanes}% - 4px)`,
                            "--event-hue": entry.project
                              ? (projects.hue(entry.project.slug) ??
                                "var(--color-strom)")
                              : "var(--color-strom)",
                          } as React.CSSProperties
                        }
                      >
                        <button
                          type="button"
                          className="flex h-full w-full touch-pan-y flex-col items-start justify-start overflow-hidden px-1.5 py-0.5 text-left text-[12px] leading-tight"
                          onPointerDown={(event) => {
                            if (allowed && !prevDay)
                              begin(event, date, "move", block);
                          }}
                          {...pointer}
                          title={`${entryLabel(entry, language)}${overlap ? ` · ${t("webTime.ueberschneidung")}` : ""}`}
                          onClick={(event) => {
                            if (
                              event.detail === 0 ||
                              (performance.now() > suppressClick.current &&
                                Math.abs(event.movementX) +
                                  Math.abs(event.movementY) <
                                  4)
                            )
                              setEdit(entry.id);
                          }}
                        >
                          <span className="block max-w-full truncate font-semibold">
                            {entryLabel(entry, language)}
                          </span>
                          <span className="block max-w-full truncate font-mono text-[10px] text-text-2">
                            {clockTime(entry.startedAt, zone)}–
                            {entry.endedAt
                              ? clockTime(entry.endedAt, zone)
                              : t("webTime.laeuft")}
                          </span>
                          {overlap && (
                            <span className="sr-only">
                              {t("webTime.ueberschneidung")}
                            </span>
                          )}
                        </button>
                        {allowed && !prevDay && (
                          <button
                            type="button"
                            tabIndex={-1}
                            aria-label={t("webTime.startzeitZiehen")}
                            className="absolute inset-x-1 top-0 h-1.5 cursor-ns-resize"
                            onPointerDown={(event) =>
                              begin(event, date, "start", block)
                            }
                            {...pointer}
                          />
                        )}
                        {allowed && !nextDay && (
                          <button
                            type="button"
                            tabIndex={-1}
                            aria-label={t("webTime.endzeitZiehen")}
                            className="absolute inset-x-1 bottom-0 h-1.5 cursor-ns-resize"
                            onPointerDown={(event) =>
                              begin(event, date, "end", block)
                            }
                            {...pointer}
                          />
                        )}
                      </div>
                    );
                  })}
                </div>
              ))}
              <div
                ref={ghost}
                hidden
                className="pointer-events-none absolute top-0 left-0 z-[2] rounded-control border border-strom bg-strom/25"
              />
            </div>
          </div>
        </div>
      </TimeSection>
      <Dialog
        open={Boolean(selected)}
        onOpenChange={(open) => {
          if (!open) setEdit(undefined);
        }}
        title={t("webTime.zeiteintrag")}
        className="max-h-[80vh] overflow-y-auto"
      >
        {selected && (
          <div className="p-5">
            <EntryLine
              entry={selected}
              lock={freezeReason(selected, config, zone, undefined, language)}
            />
          </div>
        )}
      </Dialog>
    </div>
  );
}
