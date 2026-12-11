import {
  draggable,
  dropTargetForElements,
  monitorForElements,
} from "@atlaskit/pragmatic-drag-and-drop/element/adapter";
import { disableNativeDragPreview } from "@atlaskit/pragmatic-drag-and-drop/element/disable-native-drag-preview";
import { autoScrollForElements } from "@atlaskit/pragmatic-drag-and-drop-auto-scroll/element";
import {
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useT } from "../i18n";
import { playSound } from "../settings/sound";
import { useMe, useProjects } from "../shell/data";
import { toast } from "../ui/Toast";
import type { TaskActions } from "./actions";
import { type ChainStep, useTaskActions } from "./actions";
import { BatchRefusal, currentJob } from "./batch";
import { agentRefusal, isoDate, type Side, type TaskCard } from "./model";

/**
 * The one drag layer for tasks. A task row, board card or team line is a
 * source (`bindTaskDrag`); Heute, Backlog, Pinnwand and the projects in the
 * rail, a person on Team, a board column and a product's Sales/Product side
 * are targets (`useTaskDrop`). Every drop maps to an existing operation with
 * its existing rules (`dropVerdict`), lands in one place (`land`) and is one
 * undoable action with the usual toast. Escape, or a drop anywhere else,
 * sends the task back and writes nothing. Native HTML5 drag (through
 * pragmatic-drag-and-drop), so mouse and touch take the same path.
 */

export type DragTask = Pick<
  TaskCard,
  | "num"
  | "title"
  | "status"
  | "assignee"
  | "project"
  | "plannedOn"
  | "side"
  | "weight"
>;

type BoardStatus = "backlog" | "todo" | "doing" | "review" | "done";

export type TaskDrop =
  | { kind: "today" }
  | { kind: "backlog" }
  | { kind: "pinboard" }
  | { kind: "project"; slug: string; name: string }
  | { kind: "person"; handle: string; name: string; agent: boolean }
  | { kind: "status"; status: BoardStatus; label: string }
  | { kind: "side"; side: Side; newestFirst?: boolean };

export type DropOp =
  | { op: "plan"; on: string }
  | { op: "backlog" }
  | { op: "release" }
  | { op: "assign"; assignee: string | null }
  | { op: "project"; slug: string }
  | { op: "complete" }
  | {
      op: "status";
      status: Exclude<BoardStatus, "done">;
      label: string;
    }
  | { op: "side"; side: Side };

type Reason =
  | {
      key:
        | "taskDrag.approveFirst"
        | "taskDrag.reopenFirst"
        | "taskDrag.reviewFirst"
        | "taskDrag.hardNeedsPerson"
        | "taskDrag.bigNeedsPerson";
    }
  | { key: "taskDrag.heldBy"; values: { handle: string } };

/** What a drop would do: an operation, a refusal with its reason, or `null` when nothing would change (the target stays dark). */
export type Verdict = { op: DropOp } | { refused: Reason } | null;

function groupVerdict(verdicts: Verdict[]): Verdict {
  return (
    verdicts.find((v) => v && "op" in v) ??
    verdicts.find((v) => v && "refused" in v) ??
    null
  );
}

const refuse = (refused: Reason): Verdict => ({ refused });

/** The server's own reasons, said before the drop instead of after it. */
function closedReason(task: DragTask): Verdict | undefined {
  if (task.status === "draft") return refuse({ key: "taskDrag.approveFirst" });
  if (task.status === "done") return refuse({ key: "taskDrag.reopenFirst" });
  if (task.status === "review") return refuse({ key: "taskDrag.reviewFirst" });
}

/** Pinnwand, `task.release` and `task.claim` take work in these states. */
const pinnable = ["todo", "backlog", "doing"];

export function dropVerdict(
  task: DragTask,
  target: TaskDrop,
  who: { handle: string; today: string },
): Verdict {
  if (task.status === "trash") return null;
  switch (target.kind) {
    case "today": {
      // todo.plan: not for drafts, closed work or work awaiting approval.
      const closed = closedReason(task);
      if (closed) return closed;
      const mine = task.assignee === who.handle;
      if (
        mine &&
        task.status !== "backlog" &&
        (task.plannedOn ?? who.today) === who.today
      )
        return null;
      // todo.plan keeps the assignee: it would land on their day, not mine.
      if (task.assignee && !mine)
        return refuse({
          key: "taskDrag.heldBy",
          values: { handle: task.assignee },
        });
      return { op: { op: "plan", on: who.today } };
    }
    case "backlog":
      // task.status backlog: from a person it confirms a draft, reopens done work.
      if (task.status === "backlog") return null;
      return { op: { op: "backlog" } };
    case "pinboard":
      if (!task.assignee && pinnable.includes(task.status)) return null;
      if (!pinnable.includes(task.status)) return closedReason(task) ?? null;
      return task.assignee === who.handle
        ? { op: { op: "release" } }
        : { op: { op: "assign", assignee: null } };
    case "project":
      if (task.project === target.slug) return null;
      return { op: { op: "project", slug: target.slug } };
    case "person":
      if (task.assignee === target.handle) return null;
      if (target.agent) {
        const reason = agentRefusal(task);
        if (reason) return refuse({ key: reason });
      }
      return { op: { op: "assign", assignee: target.handle } };
    case "status":
      // The task lands in the column it is dropped on. From a person,
      // task.status confirms a draft in the same write; Done approves work
      // awaiting approval.
      if (task.status === target.status) return null;
      if (target.status === "done") return { op: { op: "complete" } };
      return {
        op: { op: "status", status: target.status, label: target.label },
      };
    case "side":
      if ((task.side ?? "produkt") === target.side) return null;
      return { op: { op: "side", side: target.side } };
  }
}

const TASK = Symbol("task");
const LANDS = Symbol("lands");
type Data = Record<string | symbol, unknown>;

type CurrentRow = (num: number) => DragTask | undefined;
const MEMBERS = Symbol("members");
export const taskDragData = (
  task: DragTask,
  members?: DragTask[],
  current?: CurrentRow,
): Data => ({
  current,
  [TASK]: task,
  [MEMBERS]: members,
});
const membersOf = (data: Data) => data[MEMBERS] as DragTask[] | undefined;
const taskOf = (data: Data) => data[TASK] as DragTask | undefined;
export const isTaskDrag = (data: Data) => TASK in data;

type DropActions = Pick<
  TaskActions,
  | "plan"
  | "toBacklog"
  | "release"
  | "assign"
  | "update"
  | "complete"
  | "setStatus"
>;
type Translate = ReturnType<typeof useT>;

/**
 * Each operation is the action the row menu and the pickers already run.
 * A side move is the product page's own (`useTaskSideDrag`).
 */
export function runDrop(
  actions: DropActions,
  task: DragTask,
  op: Exclude<DropOp, { op: "side" }>,
  { t, projectName }: { t: Translate; projectName: (slug: string) => string },
): Promise<unknown> {
  switch (op.op) {
    case "plan":
      return actions.plan(task, op.on);
    case "backlog":
      return actions.toBacklog(task);
    case "release":
      return actions.release(task);
    case "assign":
      return actions.assign(task, op.assignee);
    case "project":
      return actions.update(
        task,
        { project: op.slug },
        {
          undoLabel: t("taskDrag.movedToProject", {
            name: projectName(op.slug),
          }),
        },
      );
    case "complete":
      return actions.complete(task);
    case "status":
      return actions.setStatus(
        task,
        op.status,
        t("webViews.movedTo", { column: op.label }),
      );
  }
}

export type BatchDrop = () => Promise<number[]>;
export type RunDrop = (
  task: DragTask,
  op: DropOp,
  write?: BatchDrop,
) => unknown;

/** The default for every target: `runDrop` with this page's actions. */
export function useRunDrop(): RunDrop {
  const actions = useTaskActions();
  const t = useT();
  const projects = useProjects();
  return useCallback(
    (task, op) =>
      op.op === "side"
        ? undefined
        : runDrop(actions, task, op, {
            t,
            projectName: (slug) => projects.bySlug.get(slug)?.name ?? slug,
          }).catch(() => undefined),
    [actions, t, projects],
  );
}

// Tasks whose drop is still saving: one cannot be picked up again until
// its write settled, whatever the outcome.
const saving = new Set<number>();

/** Whether a task can be picked up now, by pointer or Shift+arrow. */
export const liftable = (num: number) => !saving.has(num);

/**
 * The one place a task drop lands, and where its sound is made: `drop` once
 * the write succeeded. A failure already sounds `error` where it is handled
 * (`useTaskActions().run`, the project side move); a refused or inert drop and
 * a drop that completes the task (`complete` sounds) stay silent here.
 */
function land(
  task: DragTask,
  verdict: Verdict,
  { run, t, batch, target, who, accepts }: TargetState,
  group?: DragTask[],
  current: CurrentRow = (num) => group?.find((task) => task.num === num),
) {
  let started: unknown;
  let playCue: (result: unknown) => boolean;
  if (group && group.length > 1 && batch && target) {
    if (group.some((member) => !liftable(member.num))) return;
    const resolve = (num: number) => {
      const row = current(num);
      return row && row.status !== "trash" && accepts?.(row) !== false
        ? row
        : undefined;
    };
    const newestFirst =
      target?.kind === "side"
        ? target.newestFirst
        : target?.kind === "status" && target.status === "done";
    const ordered = newestFirst ? group.toReversed() : group;
    const jobs = ordered.map(({ num }) =>
      currentJob(
        num,
        resolve,
        t("desktopApi.taskChanged"),
        (task): ChainStep | null => {
          const verdict = dropVerdict(task, target, who);
          const id = task.num;
          if (!verdict) return null;
          if ("refused" in verdict)
            throw new BatchRefusal(reasonText(t, verdict.refused));
          const { op } = verdict;
          switch (op.op) {
            case "release":
              return { name: "task.release", input: { id } };
            case "assign":
              return {
                name: "task.assign",
                input: { id, assignee: op.assignee },
              };
            case "plan":
              return { name: "todo.plan", input: { id, on: op.on } };
            case "project":
              return { name: "task.update", input: { id, project: op.slug } };
            case "side":
              return { name: "task.update", input: { id, side: op.side } };
            case "backlog":
              return { name: "task.status", input: { id, status: "backlog" } };
            case "status":
              return { name: "task.status", input: { id, status: op.status } };
            case "complete":
              return task.status === "review"
                ? { name: "task.approve", input: { id } }
                : { name: "task.status", input: { id, status: "done" } };
          }
        },
      ),
    );
    const write = () => batch(jobs);
    const side = target.kind === "side" ? target.side : null;
    const placement =
      side &&
      group
        .map((t) => resolve(t.num))
        .find((t) => t && (t.side ?? "produkt") !== side);
    for (const member of group) saving.add(member.num);
    started =
      placement && side ? run(placement, { op: "side", side }, write) : write();
    playCue = (result) => !!side && Array.isArray(result) && result.length > 0;
  } else {
    if (!verdict) return;
    if ("refused" in verdict) return void toast(reasonText(t, verdict.refused));
    saving.add(task.num);
    const { op } = verdict;
    started = run(task, op);
    playCue = (result) =>
      op.op !== "complete" &&
      (op.op === "side" ? started !== undefined : result !== undefined);
  }
  void Promise.resolve(started)
    .then((result) => {
      if (playCue(result)) playSound("drop");
    })
    .catch(() => undefined)
    .finally(() => {
      for (const member of group ?? [task]) saving.delete(member.num);
    });
}

function useWho() {
  const me = useMe();
  return { handle: me.handle, today: isoDate(new Date()) };
}

// The task being dragged, for targets that show themselves and lists that
// keep its row mounted. One drag at a time.
type Dragging = { task: DragTask; height: number; members?: DragTask[] };
let dragging: Dragging | null = null;
let hint: { text: string; refused: boolean; owner: object } | null = null;
const listeners = new Set<() => void>();
const emit = () => {
  for (const listener of listeners) listener();
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};

export function useDraggingTask() {
  return useSyncExternalStore(
    subscribe,
    () => dragging,
    () => null,
  );
}

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const canScroll = ({ source }: { source: { data: Data } }) =>
  isTaskDrag(source.data);

let mainScroll: { count: number; stop: () => void } | null = null;
/** The page scrolls while a task is held near its top or bottom edge. */
function retainMainScroll() {
  if (!mainScroll) {
    const main = document.getElementById("main");
    mainScroll = {
      count: 0,
      stop: main
        ? autoScrollForElements({ element: main, canScroll })
        : () => {},
    };
  }
  const held = mainScroll;
  held.count++;
  return () => {
    if (--held.count > 0 || mainScroll !== held) return;
    held.stop();
    mainScroll = null;
  };
}

/** A scroll area (board, column, rail tree) that scrolls under a held task. */
export function useDragAutoScroll(ref: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    return autoScrollForElements({ element, canScroll });
  }, [ref]);
}

/** Presses that start a drag: the row's open target, or the card itself. */
function grabbable(element: HTMLElement, x: number, y: number) {
  const control = document
    .elementFromPoint(x, y)
    ?.closest("a, button, input, textarea, select, [contenteditable]");
  return (
    !control ||
    control === element ||
    control.hasAttribute("data-row-open") ||
    !element.contains(control)
  );
}

type Lift = {
  source: HTMLElement;
  image: HTMLElement;
  caption: HTMLElement;
  origin: { clientX: number; clientY: number };
  unsubscribe: () => void;
};
// The copy under the pointer. It lives here, not in a binding: lists rebind
// their rows when they render, and a drag must survive that.
let lift: Lift | null = null;

function follow(x: number, y: number) {
  if (lift)
    lift.image.style.translate = `${x - lift.origin.clientX}px ${y - lift.origin.clientY}px`;
}
// The source's own `drag` events carry the pointer too (Firefox sends 0, 0).
const onNativeDrag = (event: DragEvent) => {
  if (event.clientX || event.clientY) follow(event.clientX, event.clientY);
};

/** Removes the held copy; `only` leaves a newer lift alone. */
function putDown(only?: Lift) {
  if (!lift || (only && only !== lift)) return;
  window.removeEventListener("drag", onNativeDrag, true);
  lift.unsubscribe();
  lift.image.remove();
  lift.source.style.opacity = "";
  lift = null;
}

let watching = false;
function watchDrags() {
  if (watching) return;
  watching = true;
  for (const type of ["pointerup", "pointercancel", "dragend"])
    addEventListener(type, letGo, true);
  monitorForElements({
    canMonitor: ({ source }) => isTaskDrag(source.data),
    onDrag: ({ location }) =>
      follow(location.current.input.clientX, location.current.input.clientY),
    onDrop: ({ location }) => {
      dragging = null;
      hint = null;
      emit();
      const landed = Boolean(location.current.dropTargets[0]?.data[LANDS]);
      const current = lift;
      if (!current || reduced()) return putDown();
      current.caption.remove();
      // Landed: the copy sinks into the target. Not: it flies back.
      const animation = current.image.animate(
        landed
          ? [{ opacity: 1 }, { opacity: 0, scale: "0.92" }]
          : [{}, { translate: "0px 0px", rotate: "0deg" }],
        { duration: landed ? 140 : 200, easing: "ease-out", fill: "forwards" },
      );
      animation.onfinish = () => putDown(current);
      animation.oncancel = () => putDown(current);
    },
  });
}

/** A wide row is held as a compact card. */
const HELD_WIDTH = 320;

function liftCopy(
  source: HTMLElement,
  origin: { clientX: number; clientY: number },
  count: number,
) {
  putDown();
  const rect = source.getBoundingClientRect();
  const width = Math.min(rect.width, HELD_WIDTH);
  const image = document.createElement("div");
  const copy = source.cloneNode(true) as HTMLElement;
  copy.removeAttribute("data-task");
  copy.removeAttribute("data-board-card");
  for (const child of copy.querySelectorAll("[id]"))
    child.removeAttribute("id");
  copy.classList.add("glass-sheet");
  Object.assign(copy.style, {
    width: `${width}px`,
    height: `${rect.height}px`,
    opacity: "1",
    boxShadow: "0 18px 40px rgb(0 0 12 / 0.45)",
  });
  const caption = document.createElement("div");
  caption.className =
    "glass-sheet mt-2 ml-3 w-fit max-w-[min(360px,90vw)] rounded-full px-3 py-1 text-[12.5px] font-medium text-text empty:hidden data-refused:text-bernstein";
  image.append(copy, caption);
  image.inert = true;
  image.setAttribute("aria-hidden", "true");
  image.setAttribute("data-task-drag-image", "");
  // It hangs below-right of the pointer: the target under it stays visible.
  Object.assign(image.style, {
    position: "fixed",
    pointerEvents: "none",
    zIndex: "60",
    left: `${Math.max(8, Math.min(origin.clientX + 14, innerWidth - width - 8))}px`,
    top: `${origin.clientY + 10}px`,
    rotate: reduced() ? "" : "-1.2deg",
  });
  document.body.append(image);
  const show = () => {
    caption.textContent = [count > 1 ? String(count) : "", hint?.text]
      .filter(Boolean)
      .join(" · ");
    caption.toggleAttribute("data-refused", Boolean(hint?.refused));
  };
  show();
  lift = { source, image, caption, origin, unsubscribe: subscribe(show) };
  window.addEventListener("drag", onNativeDrag, true);
}

// The source a press holds still (not draggable) until the press ends. It
// lives here: a list may rebind its rows during the press (focus selects
// the row), and binding marks an element draggable again.
let stillOn: HTMLElement | null = null;
function letGo() {
  if (stillOn) stillOn.draggable = true;
  stillOn = null;
}

/**
 * Presses that must not start a native drag: touch where `touch` is off
 * (task rows: swipe and the long-press menu own it), and a mouse press in a
 * selectable title, where selecting text wins. The browser decides on a
 * drag only after the press began.
 */
function holdStill(element: HTMLElement, touch: boolean) {
  const press = (event: PointerEvent) => {
    letGo();
    // The title is selectable only with a fine primary pointer.
    const inTitle =
      event.pointerType === "mouse" &&
      event.target instanceof Element &&
      event.target.closest("[data-task-title]") &&
      matchMedia("(pointer: fine)").matches;
    if (!inTitle && (touch || event.pointerType !== "touch")) return;
    stillOn = element;
    element.draggable = false;
  };
  element.addEventListener("pointerdown", press, true);
  return () => element.removeEventListener("pointerdown", press, true);
}

/**
 * Makes `element` a drag source for `task`. A copy of the card follows the
 * pointer and names what the target under it will do; the original stays
 * faint in place (or hidden, `hideSource`, where the page shows a gap). A
 * drop that writes nothing sends the copy back to where it came from.
 * `touch: false` leaves touch to the element's own gestures.
 */
export function bindTaskDrag(
  element: HTMLElement,
  task: DragTask,
  {
    hideSource = false,
    touch = true,
    members,
    current,
  }: {
    current?: CurrentRow;
    hideSource?: boolean;
    touch?: boolean;
    members?: DragTask[];
  } = {},
) {
  watchDrags();
  const release = retainMainScroll();
  const still = holdStill(element, touch);
  const stop = draggable({
    element,
    canDrag: ({ input }) =>
      (!members || members.every((member) => liftable(member.num))) &&
      liftable(task.num) &&
      grabbable(element, input.clientX, input.clientY),
    getInitialData: () => taskDragData(task, members, current),
    onGenerateDragPreview: ({ nativeSetDragImage, location }) => {
      disableNativeDragPreview({ nativeSetDragImage });
      liftCopy(
        element.querySelector<HTMLElement>("[data-task]") ?? element,
        location.initial.input,
        members?.length ?? 1,
      );
    },
    onDragStart: () => {
      if (!lift) return;
      lift.source.style.opacity = hideSource ? "0" : "0.35";
      dragging = {
        task,
        members,
        height: lift.source.getBoundingClientRect().height,
      };
      emit();
    },
  });
  if (stillOn === element) element.draggable = false;
  return () => {
    stop();
    still();
    release();
  };
}

/**
 * The keyboard's way to a target (Shift+← → on the board): the same rules
 * and the same landing as a drop; a refusal says why in a toast.
 */
export function useDropByKey() {
  const t = useT();
  const who = useWho();
  const runDefault = useRunDrop();
  const { batch } = useTaskActions();
  return (
    task: DragTask,
    target: TaskDrop,
    run: RunDrop = runDefault,
    members?: DragTask[],
    current?: CurrentRow,
    accepts?: TargetState["accepts"],
  ) => {
    if (liftable(task.num))
      land(
        task,
        dropVerdict(task, target, who),
        { run, t, batch, target, who, accepts },
        members,
        current,
      );
  };
}

export type DropPhase = "idle" | "ready" | "over" | "refused";

/** The look of a target, the same everywhere: faint when it can take the held task, lit under it, amber when it refuses. */
export const dropClass: Record<DropPhase, string> = {
  idle: "",
  ready: "shadow-[inset_0_0_0_1px_rgb(111_157_255/0.4)]",
  over: "bg-strom/18 shadow-[inset_0_0_0_1.5px_rgb(111_157_255/0.75)]",
  refused: "bg-bernstein/10 shadow-[inset_0_0_0_1.5px_rgb(255_190_92/0.6)]",
};

const reasonText = (t: Translate, reason: Reason) =>
  reason.key === "taskDrag.heldBy"
    ? t(reason.key, reason.values)
    : t(reason.key);

/** The text under the held task while it is over a target. */
export function hintText(
  t: Translate,
  task: DragTask,
  target: TaskDrop,
  verdict: Verdict,
) {
  if (!verdict) return null;
  if ("refused" in verdict) return reasonText(t, verdict.refused);
  // Into a status: a draft is confirmed on the way, done work reopened.
  const into = (name: string) =>
    task.status === "draft"
      ? t("taskDrag.confirmTo", { name })
      : task.status === "done"
        ? t("taskDrag.reopenTo", { name })
        : t("taskDrag.moveTo", { name });
  switch (target.kind) {
    case "today":
      return t("taskDrag.planToday");
    case "backlog":
      return task.status === "draft" || task.status === "done"
        ? into(t("labels.statusBacklog"))
        : t("webTasks.toBacklog");
    case "pinboard":
      return t("webTasks.backToPinboard");
    case "person":
      return t("taskDrag.assignTo", { name: target.name });
    case "project":
      return t("taskDrag.moveTo", { name: target.name });
    case "status":
      return into(target.label);
    case "side":
      return null;
  }
}

type Who = { handle: string; today: string };
type TargetState = {
  target: TaskDrop | null;
  who: Who;
  run: RunDrop;
  batch?: ReturnType<typeof useTaskActions>["batch"];
  accepts?: (task: DragTask) => boolean;
  t: Translate;
};

/** What `useTaskDrop` registers with the library for one target. */
export function taskTarget(
  read: () => TargetState,
  setOver: (over: boolean) => void = () => {},
) {
  const owner = {};
  const verdictFor = (task: DragTask) => {
    const { target, who, accepts } = read();
    if (!target || (accepts && !accepts(task))) return null;
    return dropVerdict(task, target, who);
  };
  const verdictOf = (data: Data) => {
    const group = membersOf(data);
    if (group?.length) return groupVerdict(group.map(verdictFor));
    const task = taskOf(data);
    return task ? verdictFor(task) : null;
  };
  const show = (data: Data, inner: boolean) => {
    setOver(inner);
    const { target, t } = read();
    const task = taskOf(data);
    if (inner && target && task) {
      const verdict = verdictOf(data);
      const text = hintText(t, task, target, verdict);
      hint = text
        ? { text, refused: Boolean(verdict && "refused" in verdict), owner }
        : null;
      emit();
    } else if (hint?.owner === owner) {
      hint = null;
      emit();
    }
  };
  return {
    // Every task drag, even one this target would not change: it stays the
    // innermost target, dark, instead of handing the drop to the one around
    // it (an agent's line inside its owner's block).
    canDrop: ({ source }) => isTaskDrag(source.data),
    getData: ({ source }) => {
      const verdict = verdictOf(source.data);
      return { [LANDS]: Boolean(verdict && "op" in verdict) };
    },
    onDropTargetChange: ({ source, location, self }) =>
      show(
        source.data,
        location.current.dropTargets[0]?.element === self.element,
      ),
    onDragLeave: ({ source }) => show(source.data, false),
    onDrop: ({ source, location, self }) => {
      show(source.data, false);
      const task = taskOf(source.data);
      // Only the innermost target lands the drop. A refusal says why again
      // and writes nothing; a target that would change nothing stays quiet.
      if (task && location.current.dropTargets[0]?.element === self.element)
        land(
          task,
          verdictFor(task),
          read(),
          membersOf(source.data),
          source.data.current as CurrentRow | undefined,
        );
    },
  } satisfies Omit<Parameters<typeof dropTargetForElements>[0], "element">;
}

/**
 * Makes an element a drop target for tasks. `accepts` adds a page's own
 * rule (a product's sides take only its own tasks); `run` replaces the
 * default `runDrop` where the page keeps its own state around the write.
 */
export function useTaskDrop<E extends HTMLElement = HTMLElement>(
  target: TaskDrop | null,
  {
    run,
    accepts,
  }: { run?: RunDrop; accepts?: (task: DragTask) => boolean } = {},
) {
  const t = useT();
  const who = useWho();
  const runDefault = useRunDrop();
  const { batch } = useTaskActions();
  const [element, setElement] = useState<E | null>(null);
  const [over, setOver] = useState(false);
  const held = useDraggingTask();
  const state = (): TargetState => ({
    target,
    who,
    run: run ?? runDefault,
    batch,
    accepts,
    t,
  });
  const latest = useRef(state());
  useLayoutEffect(() => {
    latest.current = state();
  });
  const key = target && JSON.stringify(target);
  useEffect(() => {
    if (!element || !key) return;
    return dropTargetForElements({
      element,
      ...taskTarget(() => latest.current, setOver),
    });
  }, [element, key]);

  const verdict =
    held && target
      ? groupVerdict(
          (held.members ?? [held.task]).map((task) =>
            !accepts || accepts(task) ? dropVerdict(task, target, who) : null,
          ),
        )
      : null;
  const phase: DropPhase = !verdict
    ? "idle"
    : "refused" in verdict
      ? over
        ? "refused"
        : "idle"
      : over
        ? "over"
        : "ready";
  return { ref: setElement, phase, over: phase === "over" };
}
