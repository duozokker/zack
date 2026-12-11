import { useLocation } from "@tanstack/react-router";
import { memo, type ReactNode, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { useAreaOn } from "../shell/areas";
import { ActorName, Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";
import { IconMic } from "../ui/icons";
import { type RingState, ringState, StateRing } from "../ui/StateRing";
import { useSwipe } from "../ui/useSwipe";
import { TaskRunStatus } from "./AgentRuns";
import { sideKey } from "./labels";
import {
  type Actor,
  daysLeft,
  dueLabel,
  expiryPhrase,
  isoDate,
  type Project,
  type TaskCard,
} from "./model";
import { RowMenuContext } from "./TaskRowMenu";
import { useListSelection } from "./useTaskSelection";

/**
 * The ring: it carries the state and is the button that completes the task.
 * `state` overrides what the status alone would say (blocked, agent at work).
 */
export function TaskCheck({
  status,
  done = false,
  state,
  onClick,
  label,
}: {
  status: TaskCard["status"];
  done?: boolean;
  state?: RingState;
  onClick?: () => void;
  label: string;
}) {
  return (
    <button
      type="button"
      tabIndex={-1}
      aria-label={label}
      onClick={(event) => {
        event.stopPropagation();
        if (event.detail <= 1) onClick?.();
      }}
      className="relative z-10 -m-2 grid size-[38px] shrink-0 place-items-center rounded-full outline-none focus-visible:outline-solid max-sm:-m-2 max-sm:size-11 max-sm:[--ring:26px] pointer-coarse:-m-2 pointer-coarse:size-11"
    >
      <StateRing state={done ? "done" : (state ?? ringState({ status }))} />
    </button>
  );
}

export type TaskRowProps = {
  task: TaskCard;
  selected?: boolean;
  /** The row was just completed and is animating out. */
  leaving?: boolean;
  /** Hide the assignee avatar (e.g. on "my" lists). */
  hideAssignee?: boolean;
  /** Hide the project name (e.g. on a project page). */
  hideProject?: boolean;
  assignee?: Actor;
  creator?: Actor;
  project?: Project;
  /** The project's bead hue (see ui/hue.ts). */
  hue?: string;
  meHandle?: string;
  timingActors?: Actor[];
  onOpen: (task: TaskCard) => void;
  onCheck: (task: TaskCard) => void;
  onBacklog?: (task: TaskCard) => void;
  /** One-click keep for expiring backlog rows. */
  onExtend?: (task: TaskCard) => void;
  onHover?: (task: TaskCard) => void;
  /** Extra controls at the far right, shown on hover, selection and touch. */
  actions?: ReactNode;
};

/**
 * One task, one row: a headline and a ring. On desktop, metadata sits calmly on
 * the second line and date/assignee/menu on the right; on a phone, person, dates
 * and backlog expiry move under the title so the title keeps full width and
 * every tap target is at least 44 px.
 */
export const TaskRow = memo(function TaskRow({
  task,
  selected = false,
  leaving = false,
  hideAssignee = false,
  hideProject = false,
  assignee,
  creator,
  project,
  hue,
  meHandle,
  timingActors,
  onOpen,
  onCheck,
  onBacklog,
  onExtend,
  onHover,
  actions,
}: TaskRowProps) {
  const multi = useListSelection();
  const marked = multi?.ids.has(task.num);
  const t = useT();
  const language = useLanguage();
  const time = useAreaOn("time");
  const draft = task.status === "draft";
  const high = task.priority === "high" && !draft;
  const agentMade = creator?.kind === "agent";
  const showProject = !hideProject && project;
  const done = leaving || task.status === "done";
  const ring = ringState(task);
  const working = ring === "agent" && assignee;
  const today = isoDate(new Date());
  const expiring =
    task.status === "backlog" && task.expiresAt && !task.dueOn
      ? daysLeft(task.expiresAt)
      : null;
  const overdue =
    !!task.dueOn && task.dueOn < today && !done && task.status !== "trash";
  const dueIsToday = task.dueOn === today;
  const showDue =
    !!task.dueOn &&
    expiring === null &&
    (overdue || dueIsToday || task.status === "backlog");
  const due =
    showDue && task.dueOn ? dueLabel(task.dueOn, undefined, language) : null;
  const planned =
    task.plannedOn &&
    task.plannedOn !== today &&
    task.status !== "done" &&
    task.status !== "trash"
      ? dueLabel(task.plannedOn, undefined, language)
      : null;
  const showDesktopSecond =
    showProject ||
    (draft && agentMade) ||
    task.blocker ||
    working ||
    planned ||
    (time && (timingActors?.length ?? 0) > 0);
  const showMobileSecond =
    showDesktopSecond ||
    !hideAssignee ||
    draft ||
    task.status === "review" ||
    due !== null;

  const search = useLocation({ select: (location) => location.searchStr });
  const params = new URLSearchParams(search);
  params.set("t", String(task.num));
  const [menu, setMenu] = useState<"menu" | "sheet" | null>(null);
  const canSwipe = !draft && !done && task.status !== "trash";
  const swipe = useSwipe(
    (direction) => {
      if (!canSwipe) return;
      if (direction === "right") onCheck(task);
      else if (task.status !== "backlog") onBacklog?.(task);
    },
    () => setMenu("sheet"),
  );
  const reveal =
    canSwipe &&
    (swipe.offset > 0 || (swipe.offset < 0 && task.status !== "backlog"));

  return (
    <div
      className={cx(
        "@container relative",
        leaving && "row-leaving",
        swipe.offset !== 0 && "overflow-hidden",
      )}
    >
      {reveal && (
        <div
          aria-hidden="true"
          className={cx(
            "absolute inset-0 flex items-center rounded-card px-4 font-medium",
            swipe.offset > 0
              ? "bg-minze/25 justify-start"
              : "bg-fill-3 justify-end",
          )}
        >
          {swipe.offset > 0 ? t("labels.statusDone") : t("webTasks.toBacklog")}
        </div>
      )}
      <div
        {...(onBacklog && swipe.handlers)}
        style={
          swipe.offset
            ? {
                transform: `translateX(${swipe.offset * (reveal ? 1 : 0.18)}px)`,
                backgroundColor: "var(--color-bg)",
              }
            : undefined
        }
        onContextMenu={(event) => {
          if (
            !actions ||
            !event.currentTarget.contains(event.target as Node) ||
            window.getSelection()?.toString()
          )
            return;
          const target = event.target as Element;
          if (
            "pointerType" in event.nativeEvent &&
            event.nativeEvent.pointerType === "touch" &&
            target.closest("[data-row-open]")
          ) {
            event.preventDefault();
            return;
          }
          if (
            target.closest(
              "[data-task-title], a:not([data-row-open]), input, textarea",
            )
          )
            return;
          event.preventDefault();
          setMenu("menu");
        }}
        tabIndex={-1}
        role="option"
        aria-selected={!!marked}
        data-task={task.num}
        onPointerEnter={onHover ? () => onHover(task) : undefined}
        className={cx(
          "group relative grid min-h-[52px] grid-cols-[22px_minmax(0,1fr)_auto] items-center gap-x-3.5 rounded-card py-1.5 pr-3 pl-4 transition-[background-color] duration-150 ease-out select-none max-sm:min-h-[64px] max-sm:grid-cols-[28px_minmax(0,1fr)_auto] max-sm:items-start max-sm:gap-x-3 max-sm:rounded-[18px] max-sm:py-2.5 max-sm:pr-1.5 max-sm:pl-3.5",
          onBacklog && "[touch-action:pan-y_pinch-zoom]",
          // Urgency lights the row from its edge.
          high &&
            !selected &&
            "bg-[linear-gradient(90deg,rgb(255_111_74/0.13),transparent_34%)]",
          (multi?.ids.size ? marked : selected)
            ? "glass-lit"
            : "hover-fine:bg-fill-1 active:bg-fill-1",
          // A draft is not real yet: dashed and a little quieter.
          draft &&
            "before:pointer-events-none before:absolute before:inset-x-0 before:inset-y-0.5 before:rounded-[inherit] before:border before:border-dashed before:border-contrast/40",
        )}
      >
        {high && (
          <span
            role="img"
            aria-label={t("webViews.highPriority")}
            className="edge-glut absolute top-1/2 left-0 h-[26px] w-[3px] -translate-y-1/2 rounded-full max-sm:top-4 max-sm:h-[30px] max-sm:translate-y-0"
          />
        )}
        <div className="max-sm:pt-0.5">
          <TaskCheck
            status={task.status}
            state={ring}
            done={done}
            label={draft ? t("webTasks.openDraft") : t("webTasks.markDone")}
            onClick={() => (draft ? onOpen(task) : onCheck(task))}
          />
        </div>

        <div className="min-w-0">
          <a
            href={`?${params}`}
            draggable={false}
            tabIndex={selected ? 0 : -1}
            aria-current={selected || undefined}
            data-row-open
            onClick={(event) => {
              if (multi?.click(event, task.num)) return;
              if (
                event.ctrlKey ||
                event.metaKey ||
                event.shiftKey ||
                event.altKey ||
                event.button !== 0
              )
                return;
              event.preventDefault();
              if (
                event.detail <= 1 &&
                (!event.detail || !window.getSelection()?.toString())
              )
                onOpen(task);
            }}
            className={cx(
              "block max-w-full truncate text-left text-title outline-none after:absolute after:inset-0 after:rounded-[inherit] focus-visible:after:outline-2 focus-visible:after:outline-strom max-sm:line-clamp-3 max-sm:text-[17px] max-sm:leading-[22px] max-sm:break-words max-sm:whitespace-normal max-sm:text-pretty",
              done
                ? "strike w-fit text-text-3"
                : draft
                  ? "w-full font-normal text-contrast/85"
                  : "w-full font-medium text-text",
            )}
          >
            {task.voiceFileId && (
              <span
                className="mr-1.5 inline-flex align-[-1px] text-text-2"
                title={t("webTasks.voiceMemo")}
              >
                <IconMic size={14} />
                <span className="sr-only">{t("webTasks.voiceMemoPrefix")}</span>
              </span>
            )}
            <span
              data-task-title
              className="relative z-[1] [-webkit-touch-callout:none] pointer-fine:select-text"
            >
              {task.title}
            </span>
          </a>

          {showMobileSecond ? (
            <div
              className={cx(
                "mt-[3px] flex min-w-0 items-center gap-x-[8px] text-[13px] leading-[17px] text-text-2 max-sm:mt-1.5 max-sm:flex-wrap max-sm:gap-y-1 max-sm:text-[13.5px] max-sm:leading-[18px]",
                !showDesktopSecond && "sm:hidden",
              )}
            >
              {showProject && (
                <span className="flex min-w-0 shrink items-center gap-[7px]">
                  <Bead hue={hue} />
                  <span className="truncate">{project.name}</span>
                </span>
              )}
              {showProject && task.side && (
                <span className="shrink-0 text-[11.5px] font-semibold text-text-2">
                  {t(sideKey[task.side])}
                </span>
              )}
              {/* Phone only: person moves under the title so the title keeps full width; a working agent is already named by its live line. */}
              {!hideAssignee && !working && (
                <span className="hidden shrink-0 items-center gap-1.5 max-sm:inline-flex">
                  {assignee ? (
                    <>
                      <Avatar
                        actor={assignee}
                        size="xs"
                        me={assignee.handle === meHandle}
                      />
                      <span
                        className={cx(
                          "max-w-32 truncate text-text-2",
                          assignee.kind === "agent" && "font-mono text-[12px]",
                        )}
                      >
                        {assignee.kind === "agent"
                          ? assignee.handle
                          : assignee.name.split(" ")[0]}
                      </span>
                    </>
                  ) : (
                    <span className="text-text-3">{t("nav.pinboard")}</span>
                  )}
                </span>
              )}
              {draft && (
                <span className="hidden max-sm:inline-flex">
                  <Chip tone="draft">{t("labels.statusDraft")}</Chip>
                </span>
              )}
              {task.status === "review" && (
                <span className="hidden max-sm:inline-flex">
                  <Chip tone="gold">{t("webTasks.statusReviewShort")}</Chip>
                </span>
              )}
              {planned && (
                <span className="shrink-0 text-text-2">
                  {t("webViews.planned", { date: planned })}
                </span>
              )}
              {due && (
                <span
                  className={cx(
                    "tabular hidden shrink-0 whitespace-nowrap max-sm:inline",
                    overdue
                      ? "font-medium text-glut"
                      : dueIsToday
                        ? "font-semibold text-text"
                        : "text-text-2",
                  )}
                >
                  {dueIsToday
                    ? t("webTasks.dueToday")
                    : t("webTasks.dueOnShort", { date: due })}
                </span>
              )}
              {time &&
                timingActors?.map((actor) => (
                  <span
                    key={actor.id}
                    title={t("webTasks.timerRunningBy", { name: actor.name })}
                    className="inline-flex shrink-0 items-center gap-1 text-strom"
                  >
                    <span className="size-1.5 rounded-full bg-strom" />
                    <Avatar actor={actor} size="xs" />
                  </span>
                ))}
              {task.blocker && (
                <span className="min-w-0 truncate text-bernstein max-sm:whitespace-normal">
                  <span className="sr-only">{t("webViews.blockedPrefix")}</span>
                  {task.blocker}
                </span>
              )}
              {working && !task.blocker && (
                <span className="flex shrink-0 items-center gap-[7px] text-strom-ink">
                  <span className="font-mono text-[0.9em]">
                    {assignee.handle}
                  </span>
                  {t("webTasks.agentWorking")}
                  <span className="livebar" aria-hidden="true" />
                </span>
              )}
              {draft && agentMade && !working && !task.blocker && (
                <ActorName actor={creator} className="shrink-0" />
              )}
            </div>
          ) : null}

          {/* Phone only: explicit backlog expiry and 1-tap keep right under the title. */}
          {expiring !== null && !leaving && (
            <div className="relative z-10 mt-2 hidden flex-wrap items-center gap-2 max-sm:flex @max-[520px]:flex">
              <span
                className={cx(
                  "text-[13.5px]",
                  expiring <= 1 ? "font-medium text-glut" : "text-text-2",
                )}
              >
                {expiryPhrase(expiring, language)}
              </span>
              {onExtend && (
                <Button
                  size="sm"
                  variant="secondary"
                  className="max-sm:h-11 max-sm:px-3.5"
                  onClick={(event) => {
                    event.stopPropagation();
                    onExtend(task);
                  }}
                >
                  {t("webTasks.keepSevenDays")}
                </Button>
              )}
            </div>
          )}

          {task.status === "doing" && <TaskRunStatus task={task.num} />}
        </div>

        {/* Right rail: desktop shows metadata + keep + assignee + menu; phone keeps only the 44px menu. */}
        <div className="flex shrink-0 items-center gap-2.5 text-meta text-text-2 max-sm:-mt-1">
          {draft && (
            <Chip tone="draft" className="max-sm:hidden">
              {t("labels.statusDraft")}
            </Chip>
          )}
          {task.status === "review" && (
            <Chip tone="gold" className="max-sm:hidden">
              {t("webTasks.statusReviewShort")}
            </Chip>
          )}
          {due && (
            <span
              title={
                task.dueOn
                  ? t("webTasks.dueOnDate", { date: task.dueOn })
                  : undefined
              }
              className={cx(
                "tabular whitespace-nowrap max-sm:hidden",
                overdue
                  ? "font-medium text-glut"
                  : dueIsToday &&
                      "rounded-full bg-fill-3 px-[9px] py-[3px] font-semibold text-text shadow-[inset_0_1px_0_rgb(255_255_255/0.14)]",
              )}
            >
              {planned && !dueIsToday
                ? t("webTasks.dueOnShort", { date: due })
                : due}
            </span>
          )}
          {expiring !== null && (
            <span className="flex items-center gap-2 max-sm:hidden @max-[520px]:hidden">
              <span
                className={cx(
                  "tabular whitespace-nowrap",
                  expiring <= 1 ? "font-medium text-glut" : "text-text-2",
                )}
              >
                {expiryPhrase(expiring, language)}
              </span>
              {onExtend && !leaving && (
                <Button
                  size="sm"
                  variant="secondary"
                  className="relative z-10 h-7 px-2.5 text-[12.5px]"
                  onClick={(event) => {
                    event.stopPropagation();
                    onExtend(task);
                  }}
                >
                  {t("webTasks.keepSevenDays")}
                </Button>
              )}
            </span>
          )}
          {!hideAssignee && (
            <span className="max-sm:hidden">
              {assignee ? (
                <Avatar
                  actor={assignee}
                  size="xs"
                  me={assignee.handle === meHandle}
                />
              ) : (
                <span
                  className="block size-5 rounded-full border border-dashed border-contrast/30"
                  title={t("webViews.unassigned")}
                />
              )}
            </span>
          )}
          {actions && (
            <div
              className={cx(
                "relative z-10 -my-1 flex items-center transition-opacity duration-150 pointer-fine:opacity-0 pointer-fine:group-hover:opacity-100 pointer-fine:focus-within:opacity-100 pointer-fine:has-[[data-popup-open]]:opacity-100 max-sm:my-0 max-sm:opacity-100",
                selected && "pointer-fine:opacity-100",
              )}
            >
              <RowMenuContext.Provider value={{ menu, setMenu }}>
                {actions}
              </RowMenuContext.Provider>
            </div>
          )}
        </div>
      </div>
    </div>
  );
});
