import { createContext, useContext } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText } from "../lib/api";
import { useShell } from "../shell/shell-state";
import { useTimer } from "../time/Timer";
import { Button } from "../ui/Button";
import { BottomSheet } from "../ui/Dialog";
import {
  IconBacklog,
  IconBlock,
  IconCalendar,
  IconCheck,
  IconClock,
  IconMore,
  IconPause,
  IconPlay,
  IconToday,
  IconTrash,
  IconUser,
} from "../ui/icons";
import { Menu, type MenuEntry } from "../ui/Menu";
import { toast } from "../ui/Toast";
import { useTaskActions } from "./actions";
import { nextPlanDay, offersStatus, type TaskCard } from "./model";
import { requestBlocker } from "./TaskPanel";
import { useListSelection } from "./useTaskSelection";

type RowMenuMode = "menu" | "sheet" | null;
export const RowMenuContext = createContext<{
  menu: RowMenuMode;
  setMenu: (mode: RowMenuMode) => void;
} | null>(null);

/**
 * The unified row menu across Heute, Alle, Backlog and Projekte:
 * day planning (separate from deadline), status, assignee, timer and trash.
 * Touch targets stay >= 44 px on phones and touch devices.
 */
export function TaskRowMenu({
  task,
  onOpen,
  extra,
  contextAt,
  onClose,
  groupItems,
}: {
  task: TaskCard;
  onOpen: (task: TaskCard) => void;
  extra?: MenuEntry;
  contextAt?: { x: number; y: number };
  onClose?: () => void;
  groupItems?: MenuEntry[];
}) {
  const multi = useListSelection();
  const context = useContext(RowMenuContext);
  const t = useT();
  const language = useLanguage();
  const actions = useTaskActions();
  const shell = useShell();
  const timer = useTimer();
  const draft = task.status === "draft";
  const closed = task.status === "done" || task.status === "trash";
  const backlog = task.status === "backlog";
  const myTimer = timer?.entry?.task?.num === task.num;
  const canTime = !!timer && (myTimer || (!!task.project && !draft && !closed));
  const quickPlan = nextPlanDay(undefined, language);

  const items: MenuEntry[] = draft
    ? [
        {
          label: t("webTasks.approve"),
          icon: <IconCheck size={14} />,
          shortcut: "task.assign",
          onSelect: () => actions.approve(task),
        },
        {
          label: t("webTasks.discard"),
          icon: <IconTrash size={14} />,
          shortcut: "task.done",
          tone: "danger",
          onSelect: () => actions.reject(task),
        },
      ]
    : task.status === "trash"
      ? [
          {
            label: t("webTasks.openAndRestore"),
            icon: <IconMore size={14} />,
            onSelect: () => onOpen(task),
          },
        ]
      : [
          ...(backlog
            ? [
                {
                  label: t("webTasks.moveToToday"),
                  icon: <IconToday size={14} />,
                  shortcut: "task.today" as const,
                  onSelect: () =>
                    actions.setStatus(task, "todo", t("webTasks.movedToToday")),
                },
              ]
            : []),
          ...(!closed
            ? [
                {
                  label:
                    task.status === "doing"
                      ? t("webTasks.pause")
                      : t("webTasks.start"),
                  icon:
                    task.status === "doing" ? (
                      <IconPause size={14} />
                    ) : (
                      <IconPlay size={14} />
                    ),
                  disabled:
                    task.status !== "doing" &&
                    !offersStatus(task.status, "doing"),
                  shortcut: "task.start" as const,
                  onSelect: () => actions.toggleStart(task),
                },
                {
                  label: quickPlan.label,
                  icon: <IconToday size={14} />,
                  disabled: task.plannedOn === quickPlan.date,
                  onSelect: () => actions.plan(task, quickPlan.date),
                },
                {
                  label: t("webTasks.planDay"),
                  icon: <IconToday size={14} />,
                  shortcut: "task.plan" as const,
                  onSelect: () => shell.openPicker("plan", task),
                },
                {
                  label: t("webTasks.dueEllipsis"),
                  icon: <IconCalendar size={14} />,
                  onSelect: () => shell.openPicker("due", task),
                },
              ]
            : [
                {
                  label: t("webTasks.reopen"),
                  icon: <IconPlay size={14} />,
                  onSelect: () =>
                    actions.setStatus(task, "todo", t("webTasks.reopened")),
                },
              ]),
          ...(backlog && !task.dueOn
            ? [
                {
                  label: t("webTasks.keepSevenDays"),
                  icon: <IconCalendar size={14} />,
                  shortcut: "task.extend" as const,
                  onSelect: () => void actions.extend(task),
                },
              ]
            : []),
          ...(!backlog && !closed
            ? [
                {
                  label: t("webTasks.toBacklog"),
                  icon: <IconBacklog size={14} />,
                  shortcut: "task.backlog" as const,
                  onSelect: () => actions.toBacklog(task),
                },
              ]
            : []),
          "separator",
          {
            label: t("webTasks.assignEllipsis"),
            icon: <IconUser size={14} />,
            shortcut: "task.assign",
            onSelect: () => shell.openPicker("assignee", task),
          },
          ...(canTime
            ? [
                {
                  label: myTimer
                    ? t("webTasks.timerStop")
                    : t("webTasks.timerStart"),
                  icon: myTimer ? (
                    <IconPause size={14} />
                  ) : (
                    <IconClock size={14} />
                  ),
                  onSelect: () => {
                    if (myTimer) timer?.stop();
                    else
                      void timer
                        ?.start({ task: task.num, label: task.title })
                        .catch((error) =>
                          toast.error(errorText(error, language)),
                        );
                  },
                },
              ]
            : []),
          ...(!closed
            ? [
                task.blocker
                  ? {
                      label: t("webTasks.removeBlocker"),
                      icon: <IconCheck size={14} />,
                      onSelect: () => actions.unblock(task),
                    }
                  : {
                      label: t("webTasks.setBlockerEllipsis"),
                      icon: <IconBlock size={14} />,
                      onSelect: () => {
                        onOpen(task);
                        requestBlocker(task.num);
                      },
                    },
              ]
            : []),
          "separator",
          {
            label: backlog ? t("webTasks.dropTask") : t("webTasks.toTrash"),
            icon: <IconTrash size={14} />,
            shortcut: backlog ? "task.drop" : undefined,
            tone: "danger",
            onSelect: () =>
              actions.setStatus(
                task,
                "trash",
                backlog ? t("webTasks.dropTask") : t("webTasks.toTrash"),
              ),
          },
        ];

  const entries: MenuEntry[] =
    groupItems ??
    (multi && multi.selected.length > 1 && multi.ids.has(task.num)
      ? multi.entries
      : extra
        ? [extra, "separator" as const, ...items]
        : items);
  return (
    <>
      {context?.menu === "sheet" && (
        <BottomSheet
          open
          onOpenChange={(open) => {
            if (!open) context.setMenu(null);
          }}
          title={t("webTasks.actions")}
        >
          <div className="scroll-fade min-h-0 overflow-y-auto p-2">
            {entries.map((item) =>
              item === "separator" ? null : (
                <button
                  key={item.id ?? item.label}
                  type="button"
                  disabled={item.disabled}
                  className="flex min-h-11 w-full items-center gap-3 rounded-control px-4 text-left disabled:opacity-40"
                  onClick={() => {
                    context.setMenu(null);
                    item.onSelect();
                  }}
                >
                  {item.icon}
                  {item.label}
                </button>
              ),
            )}
          </div>
        </BottomSheet>
      )}
      <Menu
        open={contextAt ? true : context ? context.menu === "menu" : undefined}
        onOpenChange={
          contextAt
            ? (open) => {
                if (!open) onClose?.();
              }
            : context
              ? (open) => context.setMenu(open ? "menu" : null)
              : undefined
        }
        label={t("webTasks.actions")}
        trigger={
          contextAt ? (
            <button
              type="button"
              className="fixed size-px pointer-events-none opacity-0"
              style={{ left: contextAt.x, top: contextAt.y }}
              tabIndex={-1}
            />
          ) : (
            <Button
              variant="ghost"
              size="sm"
              square
              aria-label={t("webTasks.actionsFor", { title: task.title })}
              className="max-sm:size-11 pointer-coarse:size-11"
              icon={<IconMore size={16} />}
            />
          )
        }
        items={entries}
      />
    </>
  );
}
