import {
  useMutation,
  useQueries,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { revertLatest, useUndo } from "../history/undo";
import { type Translate, useFormat, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { toDate } from "../projects/time";
import { useActors, useMe } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { isoDate, type Project, taskId } from "../tasks/model";
import { ActorName } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import { IconPlus, IconTrash } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { toast } from "../ui/Toast";
import { AddEntry, type NewEntry } from "./AddEntry";
import {
  KindIcon,
  kindLabel,
  type Level,
  levelLabel,
  levelName,
  type TimelineEntry,
} from "./kinds";
import {
  type Gap,
  layoutTimeline,
  NOW_HEIGHT,
  rowHeight,
  SILENCE_DAYS,
} from "./layout";

export const timelineQuery = (slug: string) =>
  opQuery("timeline.list", { project: slug, limit: 500 });

type Entry = TimelineEntry & { projectName?: string };

/** x positions: date column, the spine, the content. */
const DATE_W = 76;
const SPINE_X = DATE_W + 24;
const CONTENT_X = SPINE_X + 24;
const MOVE_MS = 320;
const EASE = "cubic-bezier(0.23, 1, 0.32, 1)";
const WHEEL_STEP = 60;

/** Entries of a project and its sub-projects, newest first. */
function useEntries(project: Project, subprojects: Project[]) {
  const family = useMemo(
    () => [project, ...subprojects],
    [project, subprojects],
  );
  const results = useQueries({
    queries: family.map((p) => timelineQuery(p.slug)),
  });
  const data = results.map((r) => r.data);
  const loading = results.some((r) => r.isPending);
  // biome-ignore lint/correctness/useExhaustiveDependencies: recompute only when a result changes
  const entries = useMemo(() => {
    const merged: Entry[] = family.flatMap((p, index) =>
      (data[index] ?? []).map((entry) => ({
        ...entry,
        projectName: index === 0 ? undefined : p.name,
      })),
    );
    return merged.sort(
      (a, b) => toDate(b.at).getTime() - toDate(a.at).getTime(),
    );
  }, [family, ...data]);
  return { entries, loading };
}

function EntryDetail({
  entry,
  taskNum,
  onRemove,
  onMeasure,
}: {
  entry: Entry;
  taskNum?: number;
  onRemove: (entry: Entry) => void;
  onMeasure: (id: string, height: number) => void;
}) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const openTask = useOpenTask();
  const actors = useActors();
  const actor = entry.actorId ? actors.byId.get(entry.actorId) : undefined;
  const { data: source } = useQuery({
    ...opQuery("source.get", { id: entry.sourceId ?? "" }),
    enabled: entry.sourceId !== null,
    staleTime: 5 * 60_000,
  });
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const observer = new ResizeObserver(() =>
      onMeasure(entry.id, element.offsetHeight),
    );
    observer.observe(element);
    return () => {
      observer.disconnect();
      onMeasure(entry.id, 0);
    };
  }, [entry.id, onMeasure]);
  const { date } = useFormat();
  const when = toDate(entry.at);
  return (
    <div ref={ref} className="pt-0.5 pb-4">
      {entry.body && (
        <p className="max-w-[60ch] text-body whitespace-pre-line text-text-2">
          {entry.body}
        </p>
      )}
      {source && (
        <p className="mt-2 flex max-w-[60ch] min-w-0 gap-1.5 text-meta text-text-2">
          <span className="shrink-0 text-text-3">
            {t("webTimeline.quelle")}
          </span>
          <span className="truncate">{source.title}</span>
        </p>
      )}
      <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 text-meta text-text-3">
        <span>
          {t(kindLabel[entry.kind])} · {t(levelName[entry.level as Level])} ·{" "}
          {date(when, {
            day: "numeric",
            month: "long",
            year: "numeric",
          })}
        </span>
        {actor && (
          <span className="flex items-center gap-1">
            {t("webTimeline.von")}{" "}
            <ActorName actor={actor} className="text-text-2" />
          </span>
        )}
        {taskNum !== undefined && (
          <button
            type="button"
            onClick={() => openTask(taskNum)}
            className="rounded-[4px] font-mono text-[12px] text-text-2 outline-none hover-fine:text-text hover-fine:underline focus-visible:outline-solid"
          >
            {t("webTimeline.oeffnen", { taskId: taskId(taskNum) })}
          </button>
        )}
        <Button
          variant="ghost"
          size="sm"
          className="-ml-1 text-text-3 hover-fine:text-danger"
          icon={<IconTrash size={13} />}
          onClick={() => onRemove(entry)}
        >
          {t("webTimeline.entfernen")}
        </Button>
      </div>
    </div>
  );
}

type RowProps = {
  entry: Entry;
  y: number;
  visible: boolean;
  showDate: boolean;
  expanded: boolean;
  taskNum?: number;
  onToggle: (id: string) => void;
  onRemove: (entry: Entry) => void;
  onMeasure: (id: string, height: number) => void;
};

/** One entry, one line: date, kind glyph on the spine, title. */
const Row = memo(function Row({
  entry,
  y,
  visible,
  showDate,
  expanded,
  taskNum,
  onToggle,
  onRemove,
  onMeasure,
}: RowProps) {
  const { dayMonth, dayMonthYear } = useFormat();
  const day = toDate(entry.at);
  const shortDate =
    day.getFullYear() === new Date().getFullYear()
      ? dayMonth(day)
      : dayMonthYear(day);
  const level = entry.level;
  const height = rowHeight(level);
  const pending = entry.id.startsWith("temp-");
  return (
    <div
      data-entry={entry.id}
      inert={!visible}
      aria-hidden={!visible || undefined}
      className={cx(
        "absolute top-0 right-0 left-0 transition-[transform,opacity] duration-[320ms] ease-[var(--ease-out)] motion-reduce:transition-none",
        !visible && "pointer-events-none opacity-0",
        pending && "opacity-60",
      )}
      style={{
        transform: `translateY(${y}px)${visible ? "" : " scale(0.97)"}`,
      }}
    >
      <button
        type="button"
        aria-expanded={expanded}
        onClick={() => onToggle(entry.id)}
        className="group relative flex w-full items-center text-left outline-none"
        style={{ height }}
      >
        <span
          className="shrink-0 pr-1 text-right text-meta tabular text-text-3"
          style={{ width: DATE_W }}
        >
          {showDate ? shortDate : ""}
        </span>
        <span
          className="absolute flex -translate-x-1/2 items-center justify-center rounded-full bg-deep"
          style={{
            left: SPINE_X,
            width: level === 3 ? 20 : 26,
            height: level === 3 ? 20 : 26,
          }}
        >
          <span
            className={cx(
              "absolute inset-0 rounded-full border transition-colors duration-150",
              level === 1
                ? "border-strom/70 bg-[rgb(111_157_255/0.2)] shadow-[0_0_14px_rgb(111_157_255/0.4)]"
                : "border-line-strong bg-fill-1",
              "group-hover:border-contrast/40",
            )}
          />
          <KindIcon
            kind={entry.kind}
            size={level === 3 ? 11 : 13}
            className={cx(
              "relative",
              level === 1
                ? "text-text"
                : level === 2
                  ? "text-text-2"
                  : "text-text-3",
            )}
          />
        </span>
        <span
          className="flex min-w-0 flex-1 items-baseline gap-2 rounded-control py-1.5 pr-2.5 transition-colors duration-150 group-hover:bg-fill-1 group-focus-visible:ring-2 group-focus-visible:ring-strom"
          style={{ marginLeft: CONTENT_X - DATE_W - 8, paddingLeft: 8 }}
        >
          <span
            className={cx(
              "min-w-0 truncate",
              level === 1
                ? "text-title font-semibold text-text"
                : level === 2
                  ? "text-body font-medium text-text"
                  : "text-meta text-text-2",
            )}
          >
            {entry.title}
          </span>
          {entry.projectName && (
            <span className="shrink-0 text-meta text-text-3 max-sm:hidden">
              {entry.projectName}
            </span>
          )}
          {taskNum !== undefined && (
            <span className="shrink-0 font-mono whitespace-nowrap text-[12px] text-text-3 max-sm:hidden">
              {taskId(taskNum)}
            </span>
          )}
        </span>
      </button>
      {expanded && visible && (
        <div style={{ paddingLeft: CONTENT_X }}>
          <EntryDetail
            entry={entry}
            taskNum={taskNum}
            onRemove={onRemove}
            onMeasure={onMeasure}
          />
        </div>
      )}
    </div>
  );
});

/** An empty stretch: how long nothing happened, or how much the zoom hides. */
function gapSpan(days: number, t: Translate, since = false) {
  if (days < 60)
    return t("webTimeline.gapWeeks", { count: Math.round(days / 7) });
  if (days < 365)
    return t("webTimeline.gapMonths", {
      count: Math.round(days / 30.4),
      form: since ? "since" : "other",
    });
  return t("webTimeline.gapYears", {
    count: Math.round(days / 365),
    form: since ? "since" : "other",
  });
}

function GapMark({ gap, onZoomIn }: { gap: Gap; onZoomIn: () => void }) {
  const t = useT();
  const silent = gap.silence >= SILENCE_DAYS;
  if (!silent && !gap.hidden) return null;
  return (
    <div
      className="absolute top-0 right-0 left-0 flex items-center transition-[transform,height] duration-[320ms] ease-[var(--ease-out)] motion-reduce:transition-none"
      style={{ transform: `translateY(${gap.y}px)`, height: gap.height }}
    >
      {silent && (
        <span
          aria-hidden="true"
          className="absolute inset-y-1 flex w-[5px] -translate-x-1/2 justify-center bg-deep"
          style={{ left: SPINE_X }}
        >
          <span className="h-full w-0 border-l border-dashed border-contrast/20" />
        </span>
      )}
      <span
        className="flex min-w-0 items-center gap-2 text-meta"
        style={{ paddingLeft: CONTENT_X }}
      >
        {gap.hidden > 0 ? (
          <button
            type="button"
            onClick={onZoomIn}
            className="press rounded-full bg-fill-2 px-3 py-1 font-medium text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)] outline-none transition-colors duration-150 hover-fine:bg-fill-3 hover-fine:text-text focus-visible:outline-solid"
          >
            {t("webTimeline.hiddenEntries", { count: gap.hidden })}
          </button>
        ) : null}
        {silent &&
          (gap.leading && !gap.hidden ? (
            <span className="text-text-2">
              {t("webTimeline.seitNichts", {
                sinceLabel: gapSpan(gap.silence, t, true),
              })}
            </span>
          ) : (
            <span className="text-text-3 italic">
              {gap.hidden > 0
                ? t("webTimeline.laengstePause", {
                    spanLabel: gapSpan(gap.silence, t),
                  })
                : t("webTimeline.silence", { span: gapSpan(gap.silence, t) })}
            </span>
          ))}
      </span>
    </div>
  );
}

function ZoomControl({
  zoom,
  onZoom,
}: {
  zoom: Level;
  onZoom: (level: Level) => void;
}) {
  const t = useT();
  return (
    <div className="flex items-center gap-2">
      <Kbd shortcut="timeline.zoomOut" className="max-md:hidden" />
      <fieldset className="segmented">
        <legend className="sr-only">{t("webTimeline.zoom")}</legend>
        {([1, 2, 3] as const).map((level) => (
          <button
            key={level}
            type="button"
            aria-pressed={zoom === level}
            onClick={() => onZoom(level)}
            className="segment max-sm:px-2.5"
          >
            {t(levelLabel[level])}
          </button>
        ))}
      </fieldset>
      <Kbd shortcut="timeline.zoomIn" className="max-md:hidden" />
    </div>
  );
}

/**
 * The project timeline: newest on top, elapsed time drawn as distance, long
 * silences as labelled empty stretches. Three semantic zoom levels (Ctrl +
 * wheel, + / -) filter by entry level; entries slide apart and together
 * around the point you zoom at, so it reads as one continuous zoom.
 */
export function Timeline({
  project,
  subprojects,
}: {
  project: Project;
  subprojects: Project[];
}) {
  const t = useT();
  const { entries, loading } = useEntries(project, subprojects);
  const client = useQueryClient();
  const me = useMe();
  const offerUndo = useUndo();
  const [zoom, setZoomState] = useState<Level>(2);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [extra, setExtra] = useState(() => new Map<string, number>());
  const [adding, setAdding] = useState(false);
  const addButton = useRef<HTMLButtonElement>(null);
  const [now] = useState(() => new Date());
  const canvas = useRef<HTMLDivElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const anchor = useRef<{ id: string; y: number } | null>(null);

  const layout = useMemo(
    () => layoutTimeline(entries, zoom, now, extra),
    [entries, zoom, now, extra],
  );
  const previous = useRef(layout);

  // Zooming keeps the entry under the pointer (or the screen centre) still:
  // the page scrolls by the entry's shift while the canvas animates back by
  // the same amount, in step with the rows' own transition.
  const setZoom = useCallback(
    (next: Level, clientY?: number) => {
      if (next === zoom) return;
      const main = document.getElementById("main");
      const rows = canvas.current?.querySelectorAll<HTMLElement>(
        "[data-entry]:not([inert])",
      );
      const target =
        clientY ?? (main ? main.getBoundingClientRect().height / 2 : 0);
      let best: { id: string; y: number } | null = null;
      let distance = Number.POSITIVE_INFINITY;
      for (const row of rows ?? []) {
        const rect = row.getBoundingClientRect();
        const d = Math.abs(rect.top + 20 - target);
        if (d < distance) {
          distance = d;
          best = { id: row.dataset.entry ?? "", y: rect.top };
        }
      }
      anchor.current = best;
      setZoomState(next);
    },
    [zoom],
  );
  useLayoutEffect(() => {
    const from = previous.current;
    previous.current = layout;
    const pin = anchor.current;
    anchor.current = null;
    if (!pin || from === layout) return;
    const oldY = from.y.get(pin.id);
    const newY = layout.y.get(pin.id);
    const main = document.getElementById("main");
    if (oldY === undefined || newY === undefined || !main) return;
    const before = main.scrollTop;
    main.scrollTop = before + (newY - oldY);
    const moved = main.scrollTop - before;
    if (!moved || matchMedia("(prefers-reduced-motion: reduce)").matches)
      return;
    canvas.current?.animate(
      [{ transform: `translateY(${moved}px)` }, { transform: "none" }],
      { duration: MOVE_MS, easing: EASE },
    );
  }, [layout]);

  // Ctrl/⌘ + wheel (and trackpad pinch) zooms; the browser must not.
  useEffect(() => {
    const element = root.current;
    if (!element) return;
    let sum = 0;
    let last = 0;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      if (event.timeStamp - last > 400) sum = 0;
      last = event.timeStamp;
      sum += event.deltaY;
      if (Math.abs(sum) < WHEEL_STEP) return;
      const step = sum < 0 ? 1 : -1;
      sum = 0;
      element.dispatchEvent(
        new CustomEvent("timeline-zoom", {
          detail: { step, clientY: event.clientY },
        }),
      );
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, []);
  const zoomBy = useCallback(
    (step: number, clientY?: number) =>
      setZoom(Math.max(1, Math.min(3, zoom + step)) as Level, clientY),
    [setZoom, zoom],
  );
  useEffect(() => {
    const element = root.current;
    if (!element) return;
    const onZoom = (event: Event) => {
      const { step, clientY } = (event as CustomEvent).detail;
      zoomBy(step, clientY);
    };
    element.addEventListener("timeline-zoom", onZoom);
    return () => element.removeEventListener("timeline-zoom", onZoom);
  }, [zoomBy]);
  useShortcut("timeline.zoomIn", () => zoomBy(1));
  useShortcut("timeline.zoomOut", () => zoomBy(-1));

  const onToggle = useCallback(
    (id: string) => setExpanded((current) => (current === id ? null : id)),
    [],
  );
  const onMeasure = useCallback((id: string, height: number) => {
    setExtra((current) => {
      if ((current.get(id) ?? 0) === height) return current;
      const next = new Map(current);
      if (height) next.set(id, height);
      else next.delete(id);
      return next;
    });
  }, []);

  const key = timelineQuery(project.slug).queryKey;
  const add = useMutation({
    mutationFn: (entry: NewEntry) =>
      op("timeline.add", { project: project.slug, ...entry }),
    onMutate: async (entry) => {
      await client.cancelQueries({ queryKey: key });
      const before = client.getQueryData(key);
      client.setQueryData(key, (rows = []) => [
        {
          ...entry,
          id: `temp-${Date.now()}`,
          body: null,
          project: project.slug,
          taskId: null,
          task: null,
          sourceId: null,
          actorId: me.id,
        },
        ...rows,
      ]);
      if (entry.level > zoom) setZoomState(entry.level);
      return { before };
    },
    onError: (_error, _entry, context) =>
      client.setQueryData(key, context?.before),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: opKey("timeline.list") });
      void client.invalidateQueries({ queryKey: opKey("history.list") });
    },
  });

  const onRemove = useCallback(
    async (entry: Entry) => {
      const entryKey = timelineQuery(entry.project ?? project.slug).queryKey;
      await client.cancelQueries({ queryKey: entryKey });
      const before = client.getQueryData(entryKey);
      client.setQueryData(entryKey, (rows = []) =>
        rows.filter((row) => row.id !== entry.id),
      );
      setExpanded(null);
      const refresh = () => {
        void client.invalidateQueries({ queryKey: opKey("timeline.list") });
        void client.invalidateQueries({ queryKey: opKey("history.list") });
      };
      try {
        await op("timeline.remove", { id: entry.id });
        offerUndo(
          t("webTimeline.entryRemoved", { title: entry.title }),
          async () => {
            await revertLatest(
              { entity: "timeline", entityId: entry.id },
              "timeline.remove",
            );
            refresh();
          },
        );
      } catch (error) {
        client.setQueryData(entryKey, before);
        toast.error(errorText(error));
      } finally {
        refresh();
      }
    },
    [client, offerUndo, project.slug, t],
  );

  useShortcut("close", () => setExpanded(null), { enabled: expanded !== null });

  const today = isoDate(now);
  let lastDay = today;
  const showDate = new Map<string, boolean>();
  for (const entry of entries) {
    if (!layout.visible.has(entry.id)) continue;
    const day = isoDate(toDate(entry.at));
    showDate.set(entry.id, day !== lastDay);
    lastDay = day;
  }

  return (
    <div ref={root} className="max-w-[760px]">
      <div className="mb-5 flex flex-wrap items-center gap-3">
        {!adding && (
          <Button
            ref={addButton}
            icon={<IconPlus size={14} />}
            onClick={() => setAdding(true)}
          >
            {t("webTimeline.eintrag")}
          </Button>
        )}
        {entries.length > 0 && (
          <div className="ml-auto">
            <ZoomControl zoom={zoom} onZoom={(level) => setZoom(level)} />
          </div>
        )}
      </div>
      {adding && (
        <AddEntry
          onAdd={(entry) => add.mutateAsync(entry)}
          onClose={() => {
            setAdding(false);
            requestAnimationFrame(() => addButton.current?.focus());
          }}
        />
      )}
      {loading ? (
        <div className="min-h-48" />
      ) : entries.length === 0 ? (
        <EmptyState hint={t("webTimeline.callsMeetingsMailsUnd")}>
          {t("webTimeline.nochNichtsInDer")}
        </EmptyState>
      ) : (
        <div
          ref={canvas}
          className="relative"
          style={{ height: layout.height }}
        >
          <span
            aria-hidden="true"
            className="absolute top-3 bottom-0 w-px -translate-x-1/2 bg-[linear-gradient(to_bottom,rgb(111_157_255/0.7),var(--color-line-strong)_22%,var(--color-line-strong)_85%,transparent)]"
            style={{ left: SPINE_X }}
          />
          <div
            className="absolute top-0 left-0 flex items-center"
            style={{ height: NOW_HEIGHT }}
          >
            <span
              className="pr-1 text-right text-meta font-semibold text-text"
              style={{ width: DATE_W }}
            >
              {t("dates.today")}
            </span>
            <span
              aria-hidden="true"
              className="absolute size-2.5 -translate-x-1/2 rounded-full bg-strom shadow-[0_0_12px_var(--color-strom)]"
              style={{ left: SPINE_X }}
            />
          </div>
          {layout.gaps.map((gap) => (
            <GapMark key={gap.key} gap={gap} onZoomIn={() => zoomBy(1)} />
          ))}
          {entries.map((entry) => (
            <Row
              key={entry.id}
              entry={entry}
              y={layout.y.get(entry.id) ?? 0}
              visible={layout.visible.has(entry.id)}
              showDate={showDate.get(entry.id) ?? false}
              expanded={expanded === entry.id}
              taskNum={entry.task ?? undefined}
              onToggle={onToggle}
              onRemove={onRemove}
              onMeasure={onMeasure}
            />
          ))}
        </div>
      )}
    </div>
  );
}
