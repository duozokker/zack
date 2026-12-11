import { useVirtualizer } from "@tanstack/react-virtual";
import { compareText, type Language, t as translate } from "@zack/i18n";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { useActors, useMe, useProjects } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { priorityKey, statusShortKey } from "../tasks/labels";
import { dueLabel, type Status, type TaskCard, timeAgo } from "../tasks/model";
import { usePanelStep } from "../tasks/panel-step";
import { useTasks } from "../tasks/queries";
import { TaskRowMenu } from "../tasks/TaskRowMenu";
import { bindTaskDrag } from "../tasks/task-drag";
import { useTaskSelection } from "../tasks/useTaskSelection";
import { Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { EmptyState } from "../ui/EmptyState";
import { IconChevron } from "../ui/icons";
import { ringState, StateRing } from "../ui/StateRing";
import type { ViewProps } from "./registry";
import { useTaskKeys } from "./useTaskKeys";

const ROW = 44;
const statusOrder: Status[] = [
  "doing",
  "review",
  "todo",
  "backlog",
  "draft",
  "done",
  "trash",
];
const priorityRank = { high: 0, mid: 1, low: 2 } as const;

type Key =
  | "title"
  | "status"
  | "assignee"
  | "project"
  | "date"
  | "priority"
  | "updated";
type CompareKey = Exclude<Key, "title">;
type Sort = { key: Key; dir: 1 | -1 } | null;

/** Five spacious columns on desktop: full titles, zero right-edge clipping. */
export const desktopColumns: {
  key: Key;
  label: PlainKey;
  width: string;
  align?: "end";
}[] = [
  { key: "title", label: "webViews.colTitle", width: "" },
  { key: "status", label: "webViews.colStatus", width: "w-[152px]" },
  { key: "assignee", label: "labels.fieldAssignee", width: "w-[172px]" },
  { key: "project", label: "labels.fieldProject", width: "w-[184px]" },
  { key: "date", label: "webViews.colDate", width: "w-[144px]", align: "end" },
];

export const compareOptions: { key: CompareKey; label: PlainKey }[] = [
  { key: "status", label: "webViews.colStatus" },
  { key: "assignee", label: "labels.fieldAssignee" },
  { key: "project", label: "labels.fieldProject" },
  { key: "date", label: "webViews.colDate" },
  { key: "priority", label: "labels.fieldPriority" },
  { key: "updated", label: "webViews.colUpdated" },
];

const ariaSort = (sort: Sort, key: Key) =>
  sort?.key === key ? (sort.dir === 1 ? "ascending" : "descending") : undefined;

function dateCell(task: TaskCard, language: Language) {
  if (task.dueOn)
    return {
      text: dueLabel(task.dueOn, undefined, language),
      kind: "due" as const,
    };
  if (task.plannedOn && task.status !== "done" && task.status !== "trash")
    return {
      text: translate(language, "webViews.planned", {
        date: dueLabel(task.plannedOn, undefined, language),
      }),
      kind: "plan" as const,
    };
  return null;
}

/**
 * Five-column sortable table on desktop (virtualized for 200+ tasks);
 * card list with one user-chosen comparison column on a phone.
 */
export function TableView({ filter, empty, emptyHint }: ViewProps) {
  const t = useT();
  const language = useLanguage();
  const { tasks } = useTasks(filter);
  const actors = useActors();
  const projects = useProjects();
  const me = useMe();
  const openTask = useOpenTask();
  const [sort, setSort] = useState<Sort>(null);
  const [compare, setCompare] = useState<CompareKey>("status");
  const [selectedNum, setSelectedNum] = useState<number | null>(null);

  const value = useMemo(() => {
    const name = (task: TaskCard) =>
      task.project ? (projects.bySlug.get(task.project)?.name ?? "") : "";
    const person = (task: TaskCard) =>
      task.assignee
        ? (actors.byHandle.get(task.assignee)?.name ?? task.assignee)
        : "";
    return (task: TaskCard, key: Key): string | number | null => {
      switch (key) {
        case "title":
          return task.title;
        case "status":
          return statusOrder.indexOf(task.status);
        case "assignee":
          return person(task) || null;
        case "project":
          return name(task) || null;
        case "priority":
          return priorityRank[task.priority];
        case "date":
          return task.dueOn ?? task.plannedOn ?? null;
        case "updated":
          return task.updatedAt;
      }
    };
  }, [actors.byHandle, projects.bySlug]);

  const rows = useMemo(() => {
    if (!sort) return tasks;
    const textSort =
      sort.key === "title" || sort.key === "assignee" || sort.key === "project";
    return [...tasks].sort((a, b) => {
      const x = value(a, sort.key);
      const y = value(b, sort.key);
      if (x === null || y === null)
        return (x === null ? 1 : 0) - (y === null ? 1 : 0) || a.num - b.num;
      const cmp =
        textSort && typeof x === "string" && typeof y === "string"
          ? compareText(language, x, y)
          : x < y
            ? -1
            : x > y
              ? 1
              : 0;
      return cmp * sort.dir || a.num - b.num;
    });
  }, [language, tasks, sort, value]);

  const bodyRef = useRef<HTMLTableSectionElement>(null);
  const [margin, setMargin] = useState(0);
  useLayoutEffect(() => {
    const body = bodyRef.current;
    const main = document.getElementById("main");
    if (body && main)
      setMargin(
        body.getBoundingClientRect().top -
          main.getBoundingClientRect().top +
          main.scrollTop,
      );
  }, []);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => document.getElementById("main"),
    estimateSize: () => ROW,
    overscan: 16,
    scrollMargin: margin,
  });

  const selected = rows.find((task) => task.num === selectedNum) ?? null;
  const move = (delta: number) => {
    if (!rows.length) return;
    const index = selected
      ? rows.indexOf(selected)
      : delta > 0
        ? -1
        : rows.length;
    const next = Math.max(0, Math.min(rows.length - 1, index + delta));
    setSelectedNum(rows[next].num);
    virtualizer.scrollToIndex(next, { align: "auto" });
  };
  useShortcut("list.down", () => move(1));
  useShortcut("list.up", () => move(-1));
  useTaskKeys(selected);
  usePanelStep(
    rows.map((task) => task.num),
    {
      onStep(num) {
        setSelectedNum(num);
        virtualizer.scrollToIndex(
          rows.findIndex((task) => task.num === num),
          { align: "auto" },
        );
      },
    },
  );

  const multi = useTaskSelection(
    rows,
    selectedNum,
    (num) => {
      setSelectedNum(num);
      virtualizer.scrollToIndex(
        rows.findIndex((task) => task.num === num),
        { align: "auto" },
      );
    },
    true,
    "table",
  );
  const toggle = (key: Key) =>
    setSort((current) =>
      current?.key !== key
        ? { key, dir: 1 }
        : current.dir === 1
          ? { key, dir: -1 }
          : null,
    );

  if (!rows.length) return <EmptyState hint={emptyHint}>{empty}</EmptyState>;

  const items = virtualizer.getVirtualItems();
  const before = items.length ? items[0].start - margin : 0;
  const after = items.length
    ? virtualizer.getTotalSize() - (items[items.length - 1].end - margin)
    : 0;

  return (
    <>
      {multi.bar}
      {/* Phone: cards with ID under title and one selectable comparison column. */}
      <div className="sm:hidden">
        <div className="mb-3 flex items-center gap-2">
          <label className="flex min-w-0 flex-1 items-center gap-2 text-meta text-text-2">
            <span className="shrink-0">{t("webViews.column")}</span>
            <select
              aria-label={t("webViews.compareColumn")}
              value={compare}
              onChange={(event) => {
                const next = event.target.value as CompareKey;
                setCompare(next);
                setSort((current) =>
                  current ? { key: next, dir: current.dir } : null,
                );
              }}
              className="select-capsule h-11 min-w-0 flex-1"
            >
              {compareOptions.map((option) => (
                <option key={option.key} value={option.key}>
                  {t(option.label)}
                </option>
              ))}
            </select>
          </label>
          <Button
            variant="secondary"
            square
            aria-label={t("webViews.sortByColumn")}
            title={t("webViews.sort")}
            className="size-11"
            onClick={() => toggle(compare)}
            icon={
              <IconChevron
                size={14}
                className={cx(
                  sort?.key === compare
                    ? sort.dir === 1
                      ? "-rotate-90 text-strom"
                      : "rotate-90 text-strom"
                    : "rotate-90 opacity-60",
                )}
              />
            }
          />
        </div>
        <div className="flex flex-col gap-1.5">
          {rows.map((task) => {
            const assignee = task.assignee
              ? actors.byHandle.get(task.assignee)
              : undefined;
            const project = task.project
              ? projects.bySlug.get(task.project)
              : undefined;
            const hue = project ? projects.hue(project.slug) : null;
            const date = dateCell(task, language);
            const isSelected = multi.ids.size
              ? multi.ids.has(task.num)
              : task.num === selectedNum;
            const openButton = (
              <button
                type="button"
                onContextMenu={(event) => multi.contextMenu(event, task.num)}
                aria-current={isSelected || undefined}
                onClick={(event) => {
                  if (multi.click(event, task.num)) return;
                  setSelectedNum(task.num);
                  openTask(task.num);
                }}
                className={cx(
                  "press relative flex min-h-[60px] w-full items-center gap-3 rounded-[16px] px-3.5 py-2.5 text-left outline-none focus-visible:outline-solid",
                  isSelected ? "glass-lit" : "glass-tile",
                  task.status === "done" && "opacity-75",
                )}
              >
                {task.priority === "high" &&
                  task.status !== "done" &&
                  task.status !== "draft" && (
                    <span
                      role="img"
                      aria-label={t("webViews.highPriority")}
                      className="edge-glut absolute top-3 bottom-3 left-0 w-[3px] rounded-full"
                    />
                  )}
                <StateRing state={ringState(task)} size={18} />
                <span className="min-w-0 flex-1">
                  <span
                    className={cx(
                      "line-clamp-2 block text-[15.5px] leading-[20px] font-medium break-words",
                      task.status === "done"
                        ? "text-text-3 line-through"
                        : "text-text",
                      task.status === "draft" && "italic",
                    )}
                  >
                    {task.title}
                  </span>
                  <span className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[12.5px] text-text-3">
                    <span className="font-mono whitespace-nowrap">
                      Z-{task.num}
                    </span>
                    {compare !== "project" && project && (
                      <span className="flex min-w-0 items-center gap-1.5 text-text-2">
                        <Bead hue={hue} />
                        <span className="truncate">{project.name}</span>
                      </span>
                    )}
                    {task.blocker && (
                      <span className="truncate text-bernstein">
                        {task.blocker}
                      </span>
                    )}
                  </span>
                </span>
                <span className="max-w-[118px] shrink-0 text-right text-meta">
                  {compare === "status" && (
                    <span
                      className={cx(
                        "block truncate",
                        task.blocker
                          ? "text-bernstein"
                          : task.status === "review"
                            ? "text-gold"
                            : "text-text-2",
                      )}
                    >
                      {task.blocker
                        ? t("webViews.blocked")
                        : t(statusShortKey[task.status])}
                    </span>
                  )}
                  {compare === "assignee" &&
                    (assignee ? (
                      <span className="inline-flex max-w-full items-center gap-1.5 text-text-2">
                        <Avatar
                          actor={assignee}
                          size="xs"
                          me={assignee.handle === me.handle}
                        />
                        <span
                          className={cx(
                            "truncate",
                            assignee.kind === "agent" &&
                              "font-mono text-[12px]",
                          )}
                        >
                          {assignee.kind === "agent"
                            ? assignee.handle
                            : assignee.name.split(" ")[0]}
                        </span>
                      </span>
                    ) : (
                      <span className="text-text-3">–</span>
                    ))}
                  {compare === "project" &&
                    (project ? (
                      <span className="inline-flex max-w-full items-center gap-1.5 text-text-2">
                        <Bead hue={hue} />
                        <span className="truncate">{project.name}</span>
                      </span>
                    ) : (
                      <span className="text-text-3">–</span>
                    ))}
                  {compare === "date" &&
                    (date ? (
                      <span className="tabular block truncate text-text-2">
                        {date.text}
                      </span>
                    ) : (
                      <span className="text-text-3">–</span>
                    ))}
                  {compare === "priority" && (
                    <span
                      className={
                        task.priority === "high"
                          ? "font-medium text-gold"
                          : "text-text-2"
                      }
                    >
                      {t(priorityKey[task.priority])}
                    </span>
                  )}
                  {compare === "updated" && (
                    <span className="block truncate text-text-3">
                      {timeAgo(task.updatedAt, undefined, language)}
                    </span>
                  )}
                </span>
              </button>
            );
            return (
              <div key={task.num} className="flex items-center gap-1">
                {openButton}
                <TaskRowMenu
                  task={task}
                  onOpen={() => openTask(task.num)}
                  groupItems={
                    multi.ids.has(task.num) && multi.selected.length > 1
                      ? multi.entries
                      : undefined
                  }
                />
              </div>
            );
          })}
        </div>
      </div>

      {/* Desktop: five crisp, full-width columns with zero clipping. */}
      <div className="hidden sm:block">
        <table className="w-full table-fixed border-separate border-spacing-0 text-meta">
          <colgroup>
            {desktopColumns.map((column) => (
              <col key={column.key} className={column.width} />
            ))}
          </colgroup>
          <thead>
            <tr>
              {desktopColumns.map((column) => (
                <th
                  key={column.key}
                  scope="col"
                  aria-sort={ariaSort(sort, column.key)}
                  className="sticky top-0 z-10 bg-bg/95 p-0 text-left font-normal shadow-[inset_0_-1px_0_var(--color-line-strong)] first:rounded-l-[12px] last:rounded-r-[12px]"
                >
                  <button
                    type="button"
                    onClick={() => toggle(column.key)}
                    className={cx(
                      "flex h-10 w-full items-center gap-1 px-3 text-eyebrow font-semibold outline-none transition-colors duration-150 hover-fine:text-text focus-visible:text-text",
                      column.align === "end" && "justify-end",
                      sort?.key === column.key ? "text-text" : "text-text-2",
                    )}
                  >
                    {t(column.label)}
                    {sort?.key === column.key && (
                      <IconChevron
                        size={11}
                        className={sort.dir === 1 ? "-rotate-90" : "rotate-90"}
                      />
                    )}
                  </button>
                </th>
              ))}
            </tr>
          </thead>
          <tbody ref={bodyRef}>
            {before > 0 && (
              <tr>
                <td
                  colSpan={desktopColumns.length}
                  style={{ height: before }}
                />
              </tr>
            )}
            {items.map((item) => {
              const task = rows[item.index];
              const assignee = task.assignee
                ? actors.byHandle.get(task.assignee)
                : undefined;
              const project = task.project
                ? projects.bySlug.get(task.project)
                : undefined;
              const isSelected = multi.ids.size
                ? multi.ids.has(task.num)
                : task.num === selectedNum;
              const cell = "h-11 truncate border-b border-line px-3";
              const hue = project ? projects.hue(project.slug) : null;
              const date = dateCell(task, language);
              return (
                <tr
                  key={task.num}
                  onContextMenu={(event) => multi.contextMenu(event, task.num)}
                  aria-selected={isSelected}
                  ref={(element) =>
                    element && me.kind === "human"
                      ? bindTaskDrag(element, task, {
                          touch: false,
                          current: multi?.current,
                          members: multi.ids.has(task.num)
                            ? multi.selected
                            : undefined,
                        })
                      : undefined
                  }
                  onClick={(event) => {
                    if (multi.click(event, task.num)) return;
                    setSelectedNum(task.num);
                    openTask(task.num);
                  }}
                  className={cx(
                    "group cursor-default",
                    isSelected ? "bg-fill-2" : "hover-fine:bg-fill-1",
                    task.status === "draft" && "opacity-[0.85]",
                    task.status === "done" && "text-text-3",
                  )}
                >
                  <td className={cx(cell, "relative")}>
                    {task.priority === "high" &&
                      task.status !== "done" &&
                      task.status !== "draft" && (
                        <span
                          role="img"
                          aria-label={t("webViews.highPriority")}
                          className="edge-glut absolute top-2.5 bottom-2.5 left-0 w-[3px] rounded-full"
                        />
                      )}
                    <button
                      type="button"
                      tabIndex={isSelected ? 0 : -1}
                      className="flex w-full min-w-0 items-center gap-2.5 text-left outline-none focus-visible:underline"
                    >
                      <StateRing state={ringState(task)} size={16} />
                      <span
                        className={cx(
                          "min-w-0 truncate text-[15px] font-medium",
                          task.status === "done"
                            ? "text-text-3 line-through"
                            : "text-text",
                          task.status === "draft" && "italic",
                        )}
                      >
                        {task.title}
                      </span>
                      <span className="shrink-0 font-mono text-[12px] whitespace-nowrap text-text-3">
                        Z-{task.num}
                      </span>
                    </button>
                  </td>
                  <td
                    className={cx(
                      cell,
                      task.status === "review" ? "text-gold" : "text-text-2",
                    )}
                  >
                    {t(statusShortKey[task.status])}
                    {task.blocker && (
                      <span className="text-warn">
                        {t("webViews.blockedSuffix")}
                      </span>
                    )}
                  </td>
                  <td className={cell}>
                    {assignee ? (
                      <span className="flex min-w-0 items-center gap-2 text-text-2">
                        <Avatar
                          actor={assignee}
                          size="xs"
                          me={assignee.handle === me.handle}
                        />
                        <span
                          className={cx(
                            "truncate",
                            assignee.kind === "agent" &&
                              "font-mono text-[12px]",
                          )}
                        >
                          {assignee.kind === "agent"
                            ? assignee.handle
                            : assignee.name}
                        </span>
                      </span>
                    ) : (
                      <span className="text-text-3">–</span>
                    )}
                  </td>
                  <td className={cx(cell, "text-text-2")}>
                    {project ? (
                      <span className="flex min-w-0 items-center gap-[7px]">
                        <Bead hue={hue} />
                        <span className="truncate">{project.name}</span>
                      </span>
                    ) : (
                      <span className="text-text-3">–</span>
                    )}
                  </td>
                  <td className={cx(cell, "tabular text-right")}>
                    {date ? (
                      <span className="text-text-2">{date.text}</span>
                    ) : (
                      <span className="text-text-3">–</span>
                    )}
                  </td>
                </tr>
              );
            })}
            {after > 0 && (
              <tr>
                <td colSpan={desktopColumns.length} style={{ height: after }} />
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </>
  );
}
