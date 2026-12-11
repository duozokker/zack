import { useQuery } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { opQuery } from "../lib/api";
import { useProjects } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { useTaskActions } from "../tasks/actions";
import { type TaskCard, type TaskFilter, timeAgo } from "../tasks/model";
import { usePanelStep } from "../tasks/panel-step";
import {
  SelectionContext,
  useListSelection,
  useTaskSelection,
} from "../tasks/useTaskSelection";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import { IconChevron, IconTrash, IconUndo } from "../ui/icons";

export const trashFilter: TaskFilter = { statuses: ["trash"], limit: 200 };

/** Full, directly visible trash list for /backlog?tab=papierkorb. */
export function TrashList({ tasks: raw }: { tasks?: TaskCard[] }) {
  const t = useT();
  const { data = [] } = useQuery({
    ...opQuery("task.list", trashFilter),
    enabled: raw === undefined,
  });
  const source = raw ?? data;
  const tasks = [...source].sort((a, b) =>
    (b.trashedAt ?? "").localeCompare(a.trashedAt ?? ""),
  );
  const [cursor, setCursor] = useState<number | null>(null);
  const current =
    tasks.find((task) => task.num === cursor)?.num ?? tasks[0]?.num;
  const focus = (num: number) => {
    setCursor(num);
    document.getElementById(`trash-task-${num}`)?.focus();
  };
  const order = tasks.map((task) => task.num);
  const move = (delta: number) => {
    const next =
      current === undefined ? undefined : order[order.indexOf(current) + delta];
    if (next !== undefined) focus(next);
  };
  useShortcut("list.down", () => move(1));
  useShortcut("list.up", () => move(-1));
  usePanelStep(order, { onStep: setCursor });
  const multi = useTaskSelection(tasks, current ?? null, focus, true, "trash");
  if (!tasks.length)
    return (
      <EmptyState hint={t("webViews.trashEmptyHint")}>
        {t("webViews.trashEmpty")}
      </EmptyState>
    );
  const content = (
    <div className="-mx-3.5 flex flex-col gap-0.5">
      {tasks.map((task) => (
        <TrashRow key={task.num} task={task} />
      ))}
    </div>
  );
  return (
    <SelectionContext.Provider value={multi}>
      {content}
      {multi.bar}
    </SelectionContext.Provider>
  );
}

/**
 * Collapsible trash disclosure kept for any caller that embeds trash inline.
 */
export function Trash({ defaultOpen = false }: { defaultOpen?: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(defaultOpen);
  const sectionRef = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!defaultOpen) return;
    setOpen(true);
    sectionRef.current?.scrollIntoView({ behavior: "instant", block: "start" });
  }, [defaultOpen]);
  const { data = [] } = useQuery(opQuery("task.list", trashFilter));
  const listId = useId();
  const count =
    data.length >= (trashFilter.limit ?? 0) ? `${data.length}+` : data.length;
  return (
    <section ref={sectionRef} id="papierkorb" className="mt-14">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={listId}
        onClick={() => setOpen(!open)}
        className="press flex h-9 items-center gap-2 rounded-control px-3.5 text-meta text-text-3 outline-none transition-colors duration-150 hover-fine:text-text-2 focus-visible:outline-solid max-sm:h-11 pointer-coarse:h-11"
      >
        <IconChevron
          size={14}
          className={cx(
            "transition-transform duration-150",
            open ? "rotate-90" : "rotate-0",
          )}
        />
        {t("labels.statusTrash")}
        {data.length > 0 && <span className="tabular">{count}</span>}
      </button>
      {open && (
        <div id={listId} className="mt-1">
          <TrashList tasks={data} />
        </div>
      )}
    </section>
  );
}

/** One click restores a task, undoable like any other action. */
function TrashRow({ task }: { task: TaskCard }) {
  const t = useT();
  const language = useLanguage();
  const multi = useListSelection();
  const projects = useProjects();
  const actions = useTaskActions();
  const openTask = useOpenTask();
  const project = task.project ? projects.bySlug.get(task.project) : undefined;
  // Errors are shown as a toast by the action runner.
  const restore = (status: "backlog" | "todo") =>
    void actions.restore(task, "", status).catch(() => undefined);
  const buttons = (
    <>
      <Button
        size="sm"
        variant="secondary"
        icon={<IconUndo size={14} />}
        className="max-sm:h-11 pointer-coarse:h-11"
        onClick={() => restore("backlog")}
      >
        {t("webViews.restore")}
      </Button>
      <Button
        size="sm"
        variant="ghost"
        className="max-sm:h-11 pointer-coarse:h-11"
        onClick={() => restore("todo")}
      >
        {t("webViews.toToday")}
      </Button>
    </>
  );

  return (
    <div
      className={cx(
        "rounded-card px-3.5 py-2.5 hover-fine:bg-fill-1",
        multi?.ids.has(task.num) && "bg-fill-2",
      )}
    >
      <div className="flex min-h-10 items-start gap-3 sm:items-center">
        <span className="mt-1 flex size-[18px] shrink-0 items-center justify-center text-text-3 sm:mt-0">
          <IconTrash size={14} />
        </span>
        <div className="min-w-0 flex-1">
          <button
            type="button"
            id={`trash-task-${task.num}`}
            onContextMenu={(event) => multi?.contextMenu(event, task.num)}
            aria-pressed={multi?.ids.has(task.num)}
            onClick={(event) => {
              if (!multi?.click(event, task.num)) openTask(task.num);
            }}
            className="block w-full text-left outline-none focus-visible:underline"
          >
            <span className="block truncate text-body font-medium text-text-2 max-sm:line-clamp-2 max-sm:whitespace-normal">
              {task.title}
            </span>
            <span className="mt-0.5 block truncate text-meta text-text-3">
              {project ? `${project.name} · ` : ""}
              {task.trashedAt
                ? t("webViews.trashedAgo", {
                    ago: timeAgo(task.trashedAt, undefined, language),
                  })
                : t("webViews.trashed")}
            </span>
          </button>
          <div className="mt-2 hidden gap-2 max-sm:flex">{buttons}</div>
        </div>
        <div className="flex shrink-0 gap-2 max-sm:hidden">{buttons}</div>
      </div>
    </div>
  );
}
