import { defaultRangeExtractor, useVirtualizer } from "@tanstack/react-virtual";
import {
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { useActors, useMe, useProjects } from "../shell/data";
import { useOpenTask, useShell } from "../shell/shell-state";
import { EmptyState } from "../ui/EmptyState";
import type { MenuEntry } from "../ui/Menu";
import { useMediaQuery } from "../ui/media";
import { useTaskActions } from "./actions";
import type { Side, TaskCard } from "./model";
import { usePanelStep } from "./panel-step";
import { TaskRow } from "./TaskRow";
import { TaskRowMenu } from "./TaskRowMenu";
import { bindTaskDrag, useDraggingTask } from "./task-drag";
import { SelectionContext, useTaskSelection } from "./useTaskSelection";

export type TaskSection = { id: string; label?: string; tasks: TaskCard[] };

type Item =
  | { type: "header"; key: string; label: string; count: number }
  | { type: "task"; key: string; task: TaskCard; leaving: boolean };

/** Lists longer than this render only the visible rows. */
const VIRTUAL_FROM = 150;
const LEAVE_MS = 820;

function flatten(sections: TaskSection[], ghosts: Map<number, Ghost>) {
  const items: Item[] = [];
  for (const section of sections) {
    const rows: Item[] = section.tasks.map((task) => ({
      type: "task",
      key: String(task.num),
      task,
      leaving: false,
    }));
    for (const ghost of ghosts.values()) {
      if (ghost.section !== section.id) continue;
      if (
        rows.some(
          (row) => row.type === "task" && row.task.num === ghost.task.num,
        )
      )
        continue;
      rows.splice(Math.min(ghost.index, rows.length), 0, {
        type: "task",
        key: String(ghost.task.num),
        task: ghost.task,
        leaving: true,
      });
    }
    if (!rows.length) continue;
    if (section.label)
      items.push({
        type: "header",
        key: `h-${section.id}`,
        label: section.label,
        count: section.tasks.length,
      });
    items.push(...rows);
  }
  return items;
}
type Ghost = { task: TaskCard; section: string; index: number };

/**
 * A keyboard-driven task list: J/K or arrows select, Enter opens, and the
 * single-key actions (X S B A P #) act on the selected row with optimistic
 * updates. Long lists are virtualized. Only one list per page should own the
 * keyboard (`keyboard`, default true); with the task panel open, J/K step to
 * the next task in the panel. Every row is a drag source (`task-drag`): onto
 * Heute, Backlog, Pinnwand or a project in the rail, or a target on the page.
 */
export function TaskList({
  sections,
  selectionKey,
  empty,
  emptyHint,
  hideAssignee = false,
  hideProject = false,
  keyboard = true,
  footer,
  rowActions,
  rowMenuItem,
  drag = {},
  placeholder,
  selectNum,
  onSelectionFocused,
  onMoveSide,
}: {
  sections: TaskSection[];
  selectionKey?: string;
  empty?: ReactNode;
  /** A quieter line under `empty`: what belongs here, how it gets here. */
  emptyHint?: ReactNode;
  hideAssignee?: boolean;
  hideProject?: boolean;
  keyboard?: boolean;
  footer?: ReactNode;
  /** Extra controls per row (see `TaskRow` `actions`). */
  rowActions?: (task: TaskCard) => ReactNode;
  rowMenuItem?: (task: TaskCard) => MenuEntry | undefined;
  /**
   * Rows are mouse drag sources unless `false`; touch on a row is swipe and
   * the long-press menu. `hideSource` leaves a gap where the page shows a
   * placeholder; a phone-width window drags only when the page has targets
   * of its own (`phone`), since the rail is not on screen there.
   */
  drag?: false | { hideSource?: boolean; phone?: boolean };
  placeholder?: { num: number; height: number };
  /** Focus this task, or the remembered selection when null. */
  selectNum?: number | null;
  onSelectionFocused?: (num?: number) => void;
  onMoveSide?: (
    task: TaskCard,
    side: Side,
    members?: TaskCard[],
    current?: (num: number) => TaskCard | undefined,
  ) => void;
}) {
  const t = useT();
  const me = useMe();
  const actors = useActors();
  const projects = useProjects();
  const actions = useTaskActions();
  const openTask = useOpenTask();
  const shell = useShell();
  const [ghosts, setGhosts] = useState(() => new Map<number, Ghost>());
  const [selectedNum, setSelectedNum] = useState<number | null>(null);
  const navigationFocus = useRef<number | undefined>(undefined);
  const lastIndex = useRef(0);
  const held = useDraggingTask();
  const phone = useMediaQuery("(width < 48rem)");
  const rowDrag =
    drag && me.kind === "human" && (!phone || drag.phone) ? drag : undefined;

  const items = useMemo(() => flatten(sections, ghosts), [sections, ghosts]);
  const taskItems = useMemo(
    () =>
      items.filter(
        (item) =>
          item.type === "task" &&
          !item.leaving &&
          item.task.num !== placeholder?.num,
      ),
    [items, placeholder?.num],
  );

  // Keep a valid selection when rows disappear (done, moved, filtered).
  const selectedIndex = taskItems.findIndex(
    (item) => item.type === "task" && item.task.num === selectedNum,
  );
  const selected =
    selectedIndex >= 0
      ? taskItems[selectedIndex]
      : selectedNum !== null
        ? taskItems[Math.min(lastIndex.current, taskItems.length - 1)]
        : undefined;
  const selectedTask = selected?.type === "task" ? selected.task : null;
  // Remembers where the selection was, so it stays in place when its row leaves.
  useEffect(() => {
    if (selectedIndex >= 0) lastIndex.current = selectedIndex;
  });

  const { setSelected } = shell;
  useEffect(() => {
    if (keyboard) setSelected(selectedTask);
  }, [keyboard, selectedTask, setSelected]);
  useEffect(() => () => setSelected(null), [setSelected]);

  const listRef = useRef<HTMLDivElement>(null);
  const [scrollMargin, setScrollMargin] = useState(0);
  const virtual = items.length > VIRTUAL_FROM;
  useLayoutEffect(() => {
    const list = listRef.current;
    if (virtual && list && (keyboard || list.getClientRects().length))
      setScrollMargin(list.offsetTop);
  }, [keyboard, virtual]);
  const first = taskItems[0];
  const requestedNum =
    selectNum === null
      ? (selectedTask?.num ??
        (first?.type === "task" ? first.task.num : undefined))
      : selectNum;
  const focusNum =
    requestedNum ?? (keyboard && onMoveSide ? selectedNum : null);
  const pinned = [held?.task.num, focusNum]
    .filter((num) => num != null)
    .map((num) =>
      items.findIndex((item) => item.type === "task" && item.task.num === num),
    );
  const virtualizer = useVirtualizer({
    count: virtual ? items.length : 0,
    getScrollElement: () => document.getElementById("main"),
    estimateSize: (index) => (items[index]?.type === "header" ? 40 : 56),
    getItemKey: (index) => items[index]?.key ?? index,
    overscan: 12,
    rangeExtractor: (range) => {
      const indices = defaultRangeExtractor(range);
      // Keep the drag source and the row receiving keyboard focus mounted.
      if (!pinned.length) return indices;
      const mounted = new Set(indices);
      for (const index of pinned) {
        if (index >= 0) mounted.add(index);
      }
      return [...mounted].sort((a, b) => a - b);
    },
    scrollMargin,
  });

  const reveal = useCallback(
    (num: number) => {
      if (virtual) {
        const index = items.findIndex(
          (item) => item.type === "task" && item.task.num === num,
        );
        if (index >= 0) virtualizer.scrollToIndex(index, { align: "auto" });
        return;
      }
      listRef.current
        ?.querySelector(`[data-task="${num}"]`)
        ?.scrollIntoView({ block: "nearest" });
    },
    [items, virtual, virtualizer],
  );

  const focusRow = (num: number) => {
    const button = listRef.current?.querySelector<HTMLButtonElement>(
      `[data-task="${num}"] [data-row-open]`,
    );
    if (!button) return false;
    button.scrollIntoView({ block: "nearest" });
    button.focus({ preventScroll: true });
    return button === document.activeElement;
  };

  // The target may arrive on a refetch or be outside the virtual range.
  useLayoutEffect(() => {
    if (!keyboard) return;
    const num =
      selectNum === undefined ? navigationFocus.current : requestedNum;
    if (num === undefined) {
      if (selectNum === null) onSelectionFocused?.();
      return;
    }
    if (!focusRow(num)) return;
    setSelectedNum(num);
    navigationFocus.current = undefined;
    if (selectNum !== undefined) onSelectionFocused?.(num);
  });

  const move = (delta: number) => {
    if (!taskItems.length) return;
    const from = selectedTask
      ? taskItems.findIndex(
          (item) => item.type === "task" && item.task.num === selectedTask.num,
        )
      : delta > 0
        ? -1
        : taskItems.length;
    const next =
      taskItems[Math.max(0, Math.min(taskItems.length - 1, from + delta))];
    if (next?.type !== "task") return;
    setSelectedNum(next.task.num);
    navigationFocus.current = focusRow(next.task.num)
      ? undefined
      : next.task.num;
    if (navigationFocus.current !== undefined) reveal(next.task.num);
  };
  const order = useMemo(
    () =>
      taskItems.flatMap((item) => (item.type === "task" ? item.task.num : [])),
    [taskItems],
  );
  usePanelStep(order, {
    enabled: keyboard,
    onStep: (num) => {
      setSelectedNum(num);
      reveal(num);
    },
  });

  const onOpen = useCallback(
    (task: TaskCard) => {
      setSelectedNum(task.num);
      openTask(task.num);
    },
    [openTask],
  );
  const onCheck = useCallback(
    (task: TaskCard) => {
      const section = sections.find((s) =>
        s.tasks.some((t) => t.num === task.num),
      );
      if (!section) return;
      const index = section.tasks.findIndex((t) => t.num === task.num);
      setGhosts((current) =>
        new Map(current).set(task.num, { task, section: section.id, index }),
      );
      setTimeout(() => {
        setGhosts((current) => {
          const next = new Map(current);
          next.delete(task.num);
          return next;
        });
      }, LEAVE_MS);
      void actions.complete(task);
    },
    [actions, sections],
  );

  const on = { enabled: keyboard };
  useShortcut("list.down", () => move(1), on);
  useShortcut("list.up", () => move(-1), on);
  useShortcut("list.open", () => selectedTask && onOpen(selectedTask), on);
  const act = (run: (task: TaskCard) => void) => () => {
    if (selectedTask) run(selectedTask);
  };
  useShortcut(
    "task.moveLeft",
    act((task) =>
      onMoveSide?.(
        task,
        "sales",
        multi.ids.has(task.num) ? multi.selected : undefined,
        multi.current,
      ),
    ),
    {
      enabled: keyboard && !!onMoveSide,
    },
  );
  useShortcut(
    "task.moveRight",
    act((task) =>
      onMoveSide?.(
        task,
        "produkt",
        multi.ids.has(task.num) ? multi.selected : undefined,
        multi.current,
      ),
    ),
    {
      enabled: keyboard && !!onMoveSide,
    },
  );
  // Keyboard actions do not animate: the row leaves at once, the toast offers undo.
  useShortcut(
    "task.done",
    act((task) =>
      task.status === "draft" ? actions.reject(task) : actions.complete(task),
    ),
    on,
  );
  useShortcut("task.start", act(actions.toggleStart), on);
  useShortcut("task.backlog", act(actions.toBacklog), on);
  useShortcut(
    "task.assign",
    act((task) =>
      task.status === "draft"
        ? actions.approve(task)
        : shell.openPicker("assignee", task),
    ),
    on,
  );
  useShortcut(
    "task.priority",
    act((task) => shell.openPicker("priority", task)),
    on,
  );
  useShortcut(
    "task.project",
    act((task) => shell.openPicker("project", task)),
    on,
  );
  useShortcut(
    "task.plan",
    act((task) => {
      if (!["draft", "done", "trash"].includes(task.status))
        shell.openPicker("plan", task);
    }),
    on,
  );

  const multi = useTaskSelection(
    taskItems.flatMap((item) => (item.type === "task" ? [item.task] : [])),
    selectedTask?.num ?? null,
    (num) => {
      setSelectedNum(num);
      reveal(num);
    },
    keyboard,
    selectionKey,
  );
  if (!items.length)
    return (
      <>
        <EmptyState hint={emptyHint}>
          {empty ?? t("webTasks.nothingOpen")}
        </EmptyState>
        {footer}
      </>
    );

  const dragRef = (item: Item) =>
    rowDrag &&
    item.type === "task" &&
    !item.leaving &&
    item.task.num !== placeholder?.num
      ? (element: HTMLDivElement | null) =>
          element
            ? bindTaskDrag(element, item.task, {
                current: multi?.current,
                members: multi.ids.has(item.task.num)
                  ? multi.selected
                  : undefined,
                hideSource: rowDrag.hideSource,
                touch: false,
              })
            : undefined
      : undefined;

  const render = (item: Item) =>
    item.type === "header" ? (
      <h2 className="flex items-center gap-2 px-4 pt-5 pb-1.5 text-meta font-medium text-text-2 max-sm:px-3.5">
        {item.label}
        <span className="tabular font-normal text-text-3">{item.count}</span>
      </h2>
    ) : item.task.num === placeholder?.num ? (
      <div
        aria-hidden="true"
        className="rounded-card bg-strom/10 ring-1 ring-inset ring-strom/35"
        style={{ height: placeholder.height }}
      />
    ) : (
      <TaskRow
        task={item.task}
        leaving={item.leaving}
        selected={!item.leaving && item.task.num === selectedTask?.num}
        hideAssignee={hideAssignee}
        hideProject={hideProject}
        assignee={
          item.task.assignee
            ? actors.byHandle.get(item.task.assignee)
            : undefined
        }
        creator={actors.byHandle.get(item.task.creator)}
        project={
          item.task.project ? projects.bySlug.get(item.task.project) : undefined
        }
        hue={item.task.project ? projects.hue(item.task.project) : undefined}
        meHandle={me.handle}
        timingActors={item.task.timing.flatMap(
          (handle) => actors.byHandle.get(handle) ?? [],
        )}
        onOpen={onOpen}
        onCheck={onCheck}
        onBacklog={actions.toBacklog}
        onExtend={
          item.task.status === "backlog" && !item.task.dueOn
            ? (task) => void actions.extend(task)
            : undefined
        }
        actions={
          item.leaving ? undefined : rowActions ? (
            rowActions(item.task)
          ) : (
            <TaskRowMenu
              task={item.task}
              onOpen={onOpen}
              extra={rowMenuItem?.(item.task)}
            />
          )
        }
      />
    );

  const content = (
    <div
      role="listbox"
      aria-multiselectable="true"
      ref={listRef}
      className="-mx-4 flex flex-col gap-0.5 max-sm:-mx-3.5"
      onFocus={
        onMoveSide
          ? (event) => {
              const row = event.target.closest<HTMLElement>("[data-task]");
              if (row && event.currentTarget.contains(row))
                setSelectedNum(Number(row.dataset.task));
            }
          : undefined
      }
    >
      {virtual ? (
        <div
          className="relative w-full"
          style={{ height: virtualizer.getTotalSize() }}
        >
          {virtualizer.getVirtualItems().map((row) => {
            const item = items[row.index];
            if (!item) return null;
            return (
              <div
                key={row.key}
                data-index={row.index}
                ref={(element) => {
                  virtualizer.measureElement(element);
                  return dragRef(item)?.(element);
                }}
                className="absolute top-0 left-0 w-full pb-0.5"
                style={{
                  transform: `translateY(${row.start - scrollMargin}px)`,
                }}
              >
                {render(item)}
              </div>
            );
          })}
        </div>
      ) : (
        items.map((item) => (
          <div key={item.key} ref={dragRef(item)}>
            {render(item)}
          </div>
        ))
      )}
      {footer}
    </div>
  );
  return (
    <SelectionContext.Provider value={multi}>
      {content}
      {keyboard && multi.bar}
    </SelectionContext.Provider>
  );
}
