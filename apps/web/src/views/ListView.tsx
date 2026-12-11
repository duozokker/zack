import { useMemo } from "react";
import { useT } from "../i18n";
import { statusKey } from "../tasks/labels";
import type { Status } from "../tasks/model";
import { useTasks } from "../tasks/queries";
import { TaskList } from "../tasks/TaskList";
import type { ViewProps } from "./registry";

const order: Status[] = [
  "doing",
  "review",
  "todo",
  "backlog",
  "draft",
  "done",
  "trash",
];

/** The plain list, grouped by status; the default view. */
export function ListView({ filter, empty, emptyHint }: ViewProps) {
  const t = useT();
  const { tasks } = useTasks(filter);
  const sections = useMemo(
    () =>
      order.map((status) => ({
        id: status,
        label: t(statusKey[status]),
        tasks: tasks.filter((task) => task.status === status),
      })),
    [t, tasks],
  );
  return <TaskList sections={sections} empty={empty} emptyHint={emptyHint} />;
}
