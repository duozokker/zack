import {
  memo,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { useActors, useMe, useProjects } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { statusShortKey } from "../tasks/labels";
import { dueLabel, isoDate, type TaskCard } from "../tasks/model";
import { usePanelStep } from "../tasks/panel-step";
import { useTasks } from "../tasks/queries";
import {
  bindTaskDrag,
  dropClass,
  type RunDrop,
  type TaskDrop,
  useDragAutoScroll,
  useDropByKey,
  useRunDrop,
  useTaskDrop,
} from "../tasks/task-drag";
import {
  SelectionContext,
  useListSelection,
  useTaskSelection,
} from "../tasks/useTaskSelection";
import { Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { useMediaQuery } from "../ui/media";
import { ringState, StateRing } from "../ui/StateRing";
import type { ViewProps } from "./registry";
import { useTaskKeys } from "./useTaskKeys";

export const openBoardStatuses = [
  "draft",
  "backlog",
  "todo",
  "doing",
  "review",
] as const;

export const columns = [
  "draft",
  "backlog",
  "todo",
  "doing",
  "review",
  "done",
] as const;

type Column = (typeof columns)[number];

const columnKey: Record<Column, PlainKey> = {
  draft: "labels.statusDraft",
  backlog: "labels.statusBacklog",
  todo: "labels.statusTodo",
  doing: "labels.statusDoing",
  review: "webTasks.statusReviewShort",
  done: "labels.statusDone",
};

/** Phone tab order puts actionable work first so the thumb lands on Offen. */
const mobileOrder: Column[] = [
  "todo",
  "doing",
  "review",
  "backlog",
  "draft",
  "done",
];

const DONE_PREVIEW = 10;
const isColumn = (value: unknown): value is Column =>
  columns.includes(value as Column);

function headerRing(status: Column) {
  if (status === "done") return "done";
  if (status === "review") return "review";
  if (status === "doing") return "doing";
  if (status === "draft") return "draft";
  return "open";
}

/** Scrolls to the copy of a card on screen: each layout renders its own. */
function reveal(num: number) {
  [...document.querySelectorAll(`[data-board-card="${num}"]`)]
    .find((card) => card.getClientRects().length > 0)
    ?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function useRememberedColumn(handle: string, available: readonly Column[]) {
  const key = `zack.alle.boardCol.${handle}`;
  const [stored, setStored] = useState<Column>("todo");
  useEffect(() => {
    try {
      const value = localStorage.getItem(key);
      if (isColumn(value)) setStored(value);
    } catch {
      // Storage blocked; keep Offen as default.
    }
  }, [key]);
  const active: Column = available.includes(stored) ? stored : "todo";
  const select = (next: Column) => {
    setStored(next);
    try {
      localStorage.setItem(key, next);
    } catch {
      // Storage blocked; in-memory state still updates.
    }
  };
  return [active, select] as const;
}

/**
 * Full-width board covering every state (Entwurf when present, Backlog, Offen,
 * In Arbeit, Freigabe, Erledigt). On desktop each column scrolls independently;
 * on a phone it opens on the last used column (default Offen) with a status
 * switcher on top. Cards move between columns through the task drag layer
 * (on a phone onto the switcher's tabs), or with Shift+← →.
 */
export function BoardView({ filter }: ViewProps) {
  const t = useT();
  const me = useMe();
  const { tasks: openTasks } = useTasks({
    ...filter,
    statuses: [...openBoardStatuses],
  });
  // The server returns closed work newest first.
  const { tasks: doneTasks } = useTasks({
    ...filter,
    statuses: ["done"],
    limit: 40,
  });
  const tasks = useMemo(
    () => [...openTasks, ...doneTasks],
    [openTasks, doneTasks],
  );

  const [selectedNum, setSelectedNum] = useState<number | null>(null);
  const [showAllDone, setShowAllDone] = useState(false);

  const byColumn = useMemo(
    () =>
      Object.fromEntries(
        columns.map((column) => [
          column,
          column === "done"
            ? doneTasks
            : openTasks.filter((task) => task.status === column),
        ]),
      ) as Record<Column, TaskCard[]>,
    [openTasks, doneTasks],
  );

  const visibleColumns = useMemo<Column[]>(
    () =>
      columns.filter(
        (column) => column !== "draft" || byColumn.draft.length > 0,
      ),
    [byColumn.draft.length],
  );
  const visibleMobileColumns = useMemo<Column[]>(
    () =>
      mobileOrder.filter(
        (column) => column !== "draft" || byColumn.draft.length > 0,
      ),
    [byColumn.draft.length],
  );
  const [mobileColumn, setMobileColumn] = useRememberedColumn(
    me.handle,
    visibleMobileColumns,
  );

  const selected = tasks.find((task) => task.num === selectedNum) ?? null;

  // A drop and Shift+← → take the same rules (`dropVerdict`); the moved card stays selected.
  const runDrop = useRunDrop();
  const run: RunDrop = (task, op) => {
    setSelectedNum(task.num);
    return runDrop(task, op);
  };
  const columnDrop = (status: Column): TaskDrop | null =>
    status === "draft"
      ? null
      : { kind: "status", status, label: t(columnKey[status]) };
  const dropByKey = useDropByKey();
  const scroller = useRef<HTMLDivElement>(null);
  useDragAutoScroll(scroller);

  // Keyboard: J/K within a column, ←/→ across, Shift+←/→ moves the card.
  const position = () => {
    if (!selected || !isColumn(selected.status)) return null;
    const column = visibleColumns.indexOf(selected.status);
    if (column < 0) return null;
    const index = byColumn[selected.status].findIndex(
      (task) => task.num === selected.num,
    );
    return { column, index };
  };
  const select = (column: number, index: number) => {
    const col = visibleColumns[column];
    if (!col) return;
    const list = byColumn[col];
    const task = list[Math.max(0, Math.min(list.length - 1, index))];
    if (!task) return;
    setSelectedNum(task.num);
    reveal(task.num);
  };
  const first = () => {
    const column = visibleColumns.findIndex((c) => byColumn[c].length);
    if (column >= 0) select(column, 0);
  };
  const vertical = (delta: number) => {
    const at = position();
    if (!at) return first();
    select(at.column, at.index + delta);
  };
  const horizontal = (delta: number) => {
    const at = position();
    if (!at) return first();
    for (
      let column = at.column + delta;
      column >= 0 && column < visibleColumns.length;
      column += delta
    ) {
      if (byColumn[visibleColumns[column]].length)
        return select(column, at.index);
    }
  };
  const shift = (delta: number) => {
    const at = position();
    if (!selected || !at) return;
    const target = visibleColumns[at.column + delta];
    const drop = target && columnDrop(target);
    if (drop)
      dropByKey(
        selected,
        drop,
        run,
        multi.ids.has(selected.num) ? multi.selected : undefined,
        multi.current,
      );
  };
  useShortcut("list.down", () => vertical(1));
  useShortcut("list.up", () => vertical(-1));
  useShortcut("list.right", () => horizontal(1));
  useShortcut("list.left", () => horizontal(-1));
  useShortcut("task.moveRight", () => shift(1));
  useShortcut("task.moveLeft", () => shift(-1));
  useTaskKeys(selected);
  // With a card open, J/K go through the board column by column, in the
  // order of the layout on screen; on a phone the step opens the card's tab.
  const phone = useMediaQuery("(width < 48rem)");
  const shownColumns = phone ? visibleMobileColumns : visibleColumns;
  const shown = (column: Column) =>
    column === "done" && !showAllDone
      ? byColumn.done.slice(0, DONE_PREVIEW)
      : byColumn[column];
  usePanelStep(
    shownColumns.flatMap((column) => shown(column).map((task) => task.num)),
    {
      onStep: (num) => {
        setSelectedNum(num);
        const column = shownColumns.find((column) =>
          byColumn[column].some((task) => task.num === num),
        );
        if (phone && column) setMobileColumn(column);
        requestAnimationFrame(() => reveal(num));
      },
    },
  );

  const multi = useTaskSelection(
    shownColumns.flatMap(shown),
    selectedNum,
    (num) => {
      setSelectedNum(num);
      reveal(num);
    },
    true,
    "board",
  );
  const mobileShown = shown(mobileColumn);

  return (
    <SelectionContext.Provider value={multi}>
      {multi.bar}
      {/* Phone: single active column with status switch on top (no clipped sliver). */}
      <div className="md:hidden">
        <div
          role="tablist"
          aria-label={t("webViews.statusColumn")}
          className="no-scrollbar -mx-[22px] mb-3 flex items-center gap-1.5 overflow-x-auto px-[22px] py-0.5"
        >
          {visibleMobileColumns.map((column) => {
            const active = column === mobileColumn;
            return (
              <ColumnTab
                key={column}
                drop={columnDrop(column)}
                run={run}
                active={active}
                onClick={() => setMobileColumn(column)}
              >
                <StateRing size={14} state={headerRing(column)} />
                <span>{t(columnKey[column])}</span>
                <span className="tabular font-normal text-text-3">
                  {byColumn[column].length}
                </span>
              </ColumnTab>
            );
          })}
        </div>
        <section
          aria-label={t(columnKey[mobileColumn])}
          className="flex flex-col gap-2"
        >
          {mobileShown.length === 0 ? (
            <p className="rounded-[18px] bg-fill-1 px-4 py-8 text-center text-meta text-text-3">
              {t("webViews.emptyColumn", {
                column: t(columnKey[mobileColumn]),
              })}
            </p>
          ) : (
            mobileShown.map((task) => (
              <BoardCard
                key={task.num}
                task={task}
                selected={task.num === selected?.num}
                onSelect={setSelectedNum}
              />
            ))
          )}
          {mobileColumn === "done" &&
            !showAllDone &&
            byColumn.done.length > DONE_PREVIEW && (
              <Button
                variant="ghost"
                className="mt-1 h-11 w-full"
                onClick={() => setShowAllDone(true)}
              >
                {t("webViews.showAllDone", { count: byColumn.done.length })}
              </Button>
            )}
        </section>
      </div>

      {/* Desktop: full-width board with every state and independently scrolling columns. */}
      <div className="hidden md:block">
        <div
          ref={scroller}
          className="flex items-start gap-3 overflow-x-auto pb-4"
        >
          {visibleColumns.map((column) => (
            <BoardColumn
              key={column}
              status={column}
              drop={columnDrop(column)}
              run={run}
              tasks={byColumn[column]}
              selectedNum={selected?.num ?? null}
              onSelect={setSelectedNum}
              showAllDone={showAllDone}
              onShowAllDone={() => setShowAllDone(true)}
            />
          ))}
        </div>
      </div>
    </SelectionContext.Provider>
  );
}

/** A phone's column switch; a card dropped on it moves to that column. */
function ColumnTab({
  drop,
  run,
  active,
  onClick,
  children,
}: {
  drop: TaskDrop | null;
  run: RunDrop;
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  const target = useTaskDrop<HTMLButtonElement>(drop, { run });
  return (
    <button
      ref={target.ref}
      type="button"
      role="tab"
      aria-selected={active}
      onClick={onClick}
      className={cx(
        "press inline-flex h-11 shrink-0 items-center gap-2 rounded-full px-3.5 text-meta font-semibold whitespace-nowrap outline-none focus-visible:outline-solid",
        active
          ? "bg-strom/20 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.55),inset_0_1px_0_rgb(255_255_255/0.16)]"
          : "bg-fill-1 text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)]",
        dropClass[target.phase],
      )}
    >
      {children}
    </button>
  );
}

function BoardColumn({
  status,
  drop,
  run,
  tasks,
  selectedNum,
  onSelect,
  showAllDone,
  onShowAllDone,
}: {
  status: Column;
  drop: TaskDrop | null;
  run: RunDrop;
  tasks: TaskCard[];
  selectedNum: number | null;
  onSelect: (num: number) => void;
  showAllDone: boolean;
  onShowAllDone: () => void;
}) {
  const t = useT();
  const target = useTaskDrop(drop, { run });
  const list = useRef<HTMLDivElement>(null);
  useDragAutoScroll(list);

  const capped =
    status === "done" && !showAllDone ? tasks.slice(0, DONE_PREVIEW) : tasks;

  return (
    <section
      ref={target.ref}
      aria-label={t(columnKey[status])}
      className={cx(
        "flex min-w-[232px] flex-1 max-w-[360px] flex-col rounded-[20px] p-1.5 transition-[background-color,box-shadow] duration-150",
        target.phase === "over" || target.phase === "refused"
          ? dropClass[target.phase]
          : cx(
              "bg-lane",
              target.phase === "ready"
                ? dropClass.ready
                : "shadow-[inset_0_0_0_1px_rgb(255_255_255/0.05)]",
            ),
      )}
    >
      <h2 className="flex shrink-0 items-center gap-2 px-2.5 pt-2.5 pb-3 text-meta font-semibold text-text">
        <StateRing size={15} state={headerRing(status)} />
        <span className="truncate">{t(columnKey[status])}</span>
        <span className="tabular font-normal text-text-3">{tasks.length}</span>
      </h2>
      <div
        ref={list}
        className="flex max-h-[calc(100dvh-250px)] min-h-[240px] flex-col gap-1.5 overflow-y-auto overscroll-contain pr-0.5 pb-2"
      >
        {capped.map((task) => (
          <BoardCard
            key={task.num}
            task={task}
            selected={task.num === selectedNum}
            onSelect={onSelect}
          />
        ))}
        {status === "done" && !showAllDone && tasks.length > DONE_PREVIEW && (
          <Button
            size="sm"
            variant="ghost"
            className="mt-1 w-full"
            onClick={onShowAllDone}
          >
            {t("webViews.moreCount", { count: tasks.length - DONE_PREVIEW })}
          </Button>
        )}
      </div>
    </section>
  );
}

const BoardCard = memo(function BoardCard({
  task,
  selected,
  onSelect,
}: {
  task: TaskCard;
  selected: boolean;
  onSelect: (num: number) => void;
}) {
  const multi = useListSelection();
  const t = useT();
  const language = useLanguage();
  const ref = useRef<HTMLButtonElement>(null);
  const actors = useActors();
  const projects = useProjects();
  const me = useMe();
  const openTask = useOpenTask();
  const assignee = task.assignee ? actors.byHandle.get(task.assignee) : null;
  const project = task.project ? projects.bySlug.get(task.project) : null;
  const draft = task.status === "draft";
  const done = task.status === "done";
  const today = isoDate(new Date());
  const dateText = task.dueOn
    ? dueLabel(task.dueOn, undefined, language)
    : task.plannedOn && task.plannedOn !== today && !done
      ? t("webViews.planned", {
          date: dueLabel(task.plannedOn, undefined, language),
        })
      : null;

  const human = me.kind === "human";
  useEffect(() => {
    if (ref.current && human)
      return bindTaskDrag(ref.current, task, {
        current: multi?.current,
        members: multi?.ids.has(task.num) ? multi.selected : undefined,
      });
  }, [task, human, multi]);

  return (
    <button
      ref={ref}
      type="button"
      onContextMenu={(event) => multi?.contextMenu(event, task.num)}
      aria-pressed={multi?.ids.has(task.num)}
      data-board-card={task.num}
      aria-current={selected || undefined}
      onClick={(event) => {
        if (multi?.click(event, task.num)) return;
        onSelect(task.num);
        openTask(task.num);
      }}
      className={cx(
        "group relative flex min-h-[56px] w-full shrink-0 flex-col gap-2 rounded-[14px] px-3.5 pt-3 pb-2.5 text-left outline-none transition-[opacity,filter,transform] duration-150 ease-out focus-visible:outline-solid hover-fine:brightness-125 active:scale-[0.985]",
        human && "cursor-grab active:cursor-grabbing",
        (multi?.ids.size ? multi.ids.has(task.num) : selected)
          ? "glass-lit"
          : "glass-tile",
        draft && "border border-dashed border-contrast/40",
        done && "opacity-75",
      )}
    >
      {task.blocker && !done ? (
        <span
          aria-hidden="true"
          className="edge-bernstein absolute top-3 bottom-3 left-0 w-[3px] rounded-full"
        />
      ) : task.priority === "high" && !done && !draft ? (
        <span
          role="img"
          aria-label={t("webViews.highPriority")}
          className="edge-glut absolute top-3 bottom-3 left-0 w-[3px] rounded-full"
        />
      ) : null}
      <span
        className={cx(
          "line-clamp-3 text-[14.5px] leading-[20px] font-semibold break-words",
          done ? "text-text-3 line-through" : "text-text",
          draft && "font-medium text-contrast/90",
        )}
      >
        {task.title}
      </span>
      {task.blocker && !done && (
        <span className="line-clamp-3 break-words text-meta text-warn">
          <span className="sr-only">{t("webViews.blockedPrefix")}</span>
          {task.blocker}
        </span>
      )}
      <span className="flex min-h-[22px] min-w-0 flex-wrap items-center gap-[7px] text-[12.5px] text-text-2">
        {project && (
          <span className="inline-flex max-w-full items-center gap-[6px]">
            <Bead hue={projects.hue(project.slug)} />
            <span className="min-w-0 break-words">{project.name}</span>
          </span>
        )}
        {dateText && (
          <span className="tabular shrink-0 whitespace-nowrap text-text-3">
            {dateText}
          </span>
        )}
        <span className="shrink-0 font-mono text-[11.5px] whitespace-nowrap text-text-3">
          Z-{task.num}
        </span>
        <span className="ml-auto flex shrink-0 items-center gap-1.5">
          {assignee ? (
            <Avatar
              actor={assignee}
              size="xs"
              me={assignee.handle === me.handle}
            />
          ) : (
            <span
              className="size-5 rounded-full border border-dashed border-text-3/60"
              title={t("webViews.unassigned")}
            />
          )}
        </span>
      </span>
      <span className="sr-only">{t(statusShortKey[task.status])}</span>
      {done && (
        <span className="sr-only">
          <StateRing state={ringState(task)} size={12} />
        </span>
      )}
    </button>
  );
});
