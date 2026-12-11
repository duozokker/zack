import { useT } from "../i18n";
import { Button } from "../ui/Button";
import { IconPlus } from "../ui/icons";
import { useNewTask } from "./new-task";

/** The first action of an empty task list: the composer, seeded for this page. */
export function NewTaskButton({ label }: { label?: string }) {
  const t = useT();
  const newTask = useNewTask();
  return (
    <Button icon={<IconPlus size={14} />} shortcut="newTask" onClick={newTask}>
      {label ?? t("shell.newTask")}
    </Button>
  );
}
