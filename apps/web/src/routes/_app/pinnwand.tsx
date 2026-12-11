import { createFileRoute } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useState } from "react";
import { useLanguage, useT } from "../../i18n";
import { useShortcut } from "../../keyboard/registry";
import { opQuery } from "../../lib/api";
import { useActors, useMe, useProjects } from "../../shell/data";
import { NewTaskButton } from "../../shell/NewTaskButton";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { useOpenTask } from "../../shell/shell-state";
import { useTaskActions } from "../../tasks/actions";
import { weightKey } from "../../tasks/labels";
import {
  dueLabel,
  type TaskCard,
  type TaskFilter,
  taskId,
} from "../../tasks/model";
import { usePanelStep } from "../../tasks/panel-step";
import { useTasks } from "../../tasks/queries";
import { RowMenuContext, TaskRowMenu } from "../../tasks/TaskRowMenu";
import { bindTaskDrag } from "../../tasks/task-drag";
import {
  SelectionContext,
  useListSelection,
  useTaskSelection,
} from "../../tasks/useTaskSelection";
import { AudioPlayer } from "../../tasks/VoiceMemo";
import { Avatar } from "../../ui/Avatar";
import { Bead } from "../../ui/Bead";
import { Button } from "../../ui/Button";
import { EmptyState } from "../../ui/EmptyState";
import { useTaskKeys } from "../../views/useTaskKeys";

const filter: TaskFilter = {
  assignee: null,
  statuses: ["todo", "backlog", "doing"],
  limit: 500,
};

export const Route = createFileRoute("/_app/pinnwand")({
  loader: ({ context }) =>
    context.queryClient.query(opQuery("task.list", filter)),
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webRoutes.pinboardPageTitle"),
      },
    ],
  }),
  component: Pinnwand,
});

function Pinnwand() {
  const t = useT();

  const { tasks } = useTasks(filter);
  const [num, select] = useState<number | null>(null);
  const selected = tasks.find((task) => task.num === num) ?? null;
  useTaskKeys(selected);
  const focus = (id: number) => {
    select(id);
    document
      .querySelector<HTMLElement>(`[data-task="${id}"] [data-row-open]`)
      ?.focus();
  };
  const multi = useTaskSelection(tasks, num, focus);
  usePanelStep(
    tasks.map((t) => t.num),
    { onStep: select },
  );
  function move(delta: number) {
    const index = selected
      ? tasks.indexOf(selected)
      : delta > 0
        ? -1
        : tasks.length;
    const next = tasks[Math.max(0, Math.min(tasks.length - 1, index + delta))];
    if (next)
      document
        .querySelector<HTMLElement>(`[data-task="${next.num}"] [data-row-open]`)
        ?.focus();
  }
  useShortcut("list.down", () => move(1));
  useShortcut("list.up", () => move(-1));
  return (
    <PageColumn>
      <PageHeader
        title={t("nav.pinboard")}
        meta={
          tasks.length === 0
            ? t("webRoutes.pinboardEmptyMeta")
            : t("webRoutes.pinboardCountMeta", { count: tasks.length })
        }
      />
      {tasks.length === 0 && (
        <EmptyState
          hint={t("webRoutes.pinboardEmptyHint")}
          action={<NewTaskButton label={t("webRoutes.pinboardAddAction")} />}
        >
          {t("webRoutes.pinboardEmpty")}
        </EmptyState>
      )}
      <SelectionContext.Provider value={multi}>
        {multi.bar}
        <div
          role="listbox"
          aria-multiselectable="true"
          className="grid gap-3 sm:grid-cols-2"
        >
          {tasks.map((task) => (
            <Card
              key={task.id}
              task={task}
              selected={num === task.num}
              select={select}
            />
          ))}
        </div>
      </SelectionContext.Provider>
    </PageColumn>
  );
}

function Card({
  task,
  selected,
  select,
}: {
  task: TaskCard;
  selected: boolean;
  select: (num: number) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const multi = useListSelection();
  const human = useMe().kind === "human";
  const [menu, setMenu] = useState<"menu" | "sheet" | null>(null);
  const projects = useProjects();
  const actors = useActors();
  const openTask = useOpenTask();
  const actions = useTaskActions();
  const project = task.project ? projects.bySlug.get(task.project) : undefined;
  const creator = actors.byHandle.get(task.creator);
  return (
    <div
      role="option"
      tabIndex={-1}
      aria-selected={!!multi?.ids.has(task.num)}
      data-task={task.num}
      ref={(el) =>
        el && human
          ? bindTaskDrag(el, task, {
              touch: false,
              current: multi?.current,
              members: multi?.ids.has(task.num) ? multi.selected : undefined,
            })
          : undefined
      }
      onFocus={() => select(task.num)}
      onContextMenu={(event) => {
        if (
          !event.currentTarget.contains(event.target as Node) ||
          (event.target as Element).closest("button,audio")
        )
          return;
        event.preventDefault();
        setMenu(
          event.nativeEvent instanceof PointerEvent &&
            event.nativeEvent.pointerType === "touch"
            ? "sheet"
            : "menu",
        );
      }}
      data-selected={
        (multi?.ids.size ? multi.ids.has(task.num) : selected) || undefined
      }
      className="glass-tile data-[selected]:glass-lit select-none relative flex min-w-0 flex-col gap-2.5 rounded-[20px] p-[18px] pt-4"
    >
      {task.priority === "high" && (
        <span
          role="img"
          aria-label={t("webViews.highPriority")}
          className="edge-glut absolute top-5 bottom-5 left-0 w-[3px] rounded-full"
        />
      )}
      <p className="flex min-w-0 items-center gap-[7px] text-meta text-text-2">
        {project && (
          <>
            <Bead hue={projects.hue(project.slug)} />
            <span className="truncate">{project.name}</span>
          </>
        )}
        <span className="ml-auto shrink-0 font-mono text-[12px] text-text-3">
          {taskId(task.num)}
        </span>
      </p>
      <a
        href={`?t=${task.num}`}
        draggable={false}
        data-row-open
        onClick={(e) => {
          if (multi?.click(e, task.num)) return;
          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
          e.preventDefault();
          openTask(task.num);
        }}
        className="after:absolute after:inset-0 after:rounded-[inherit] min-h-11 self-start rounded-[6px] text-left text-[17.5px] leading-[23px] font-semibold tracking-[-0.01em] break-words text-balance outline-none hover-fine:underline focus-visible:outline-solid"
      >
        {task.title}
      </a>
      {task.blocker && (
        <p className="line-clamp-2 text-meta text-bernstein">
          {t("webRoutes.pinboardBlocked", { blocker: task.blocker })}
        </p>
      )}
      {task.preview && (
        <p className="line-clamp-3 break-words text-body text-text-2">
          {task.preview}
        </p>
      )}
      {task.voiceFileId && (
        <div className="relative z-10">
          <AudioPlayer fileId={task.voiceFileId} />
        </div>
      )}
      <div className="mt-auto flex items-center gap-2.5 pt-2">
        {creator && <Avatar actor={creator} size="sm" />}
        <span className="min-w-0 flex-1 truncate text-meta text-text-2">
          {creator &&
            t("webRoutes.pinboardBy", {
              name:
                creator.kind === "agent"
                  ? creator.handle
                  : creator.name.split(" ")[0],
            })}
          {t(weightKey[task.weight])}
          {task.dueOn &&
            t("webRoutes.pinboardDue", {
              date: dueLabel(task.dueOn, undefined, language),
            })}
        </span>
        <div className="relative z-10 flex items-center">
          <RowMenuContext.Provider value={{ menu, setMenu }}>
            <TaskRowMenu task={task} onOpen={(card) => openTask(card.num)} />
          </RowMenuContext.Provider>
          <Button
            variant="secondary"
            size="md"
            className="max-sm:h-11 max-sm:px-5 pointer-coarse:h-11 pointer-coarse:px-5"
            onClick={() => void actions.claim(task)}
          >
            {t("webRoutes.pinboardClaim")}
          </Button>
        </div>
      </div>
    </div>
  );
}
