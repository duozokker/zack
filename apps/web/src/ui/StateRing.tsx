import type { CSSProperties } from "react";
import { cx } from "./cx";
import { IconCheck, IconSpark } from "./icons";

export type RingState =
  | "open"
  | "doing"
  | "blocked"
  | "agent"
  | "review"
  | "draft"
  | "done";

/**
 * The ring carries a task's state: empty (open), half Strom (in progress),
 * amber pause (blocked), Schimmer (an agent is on it), Glut dot (waits for
 * approval), dashed (draft), chrome (done). Styles live in styles.css.
 */
export function StateRing({
  state,
  size,
  className,
}: {
  state: RingState;
  size?: number;
  className?: string;
}) {
  return (
    <span
      aria-hidden="true"
      className={cx("state-ring", className)}
      data-state={state}
      style={size ? ({ "--ring": `${size}px` } as CSSProperties) : undefined}
    >
      {state === "agent" ? (
        <IconSpark />
      ) : state === "done" || state === "open" ? (
        <IconCheck strokeWidth={2.4} />
      ) : null}
    </span>
  );
}

/** Maps a task to its ring. */
export function ringState(task: {
  status: string;
  blocker?: string | null;
  assigneeKind?: string | null;
}): RingState {
  if (task.status === "done") return "done";
  if (task.status === "draft") return "draft";
  if (task.blocker) return "blocked";
  if (task.status === "review") return "review";
  if (task.status === "doing")
    return task.assigneeKind === "agent" ? "agent" : "doing";
  return "open";
}
