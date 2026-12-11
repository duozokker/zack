import { useQuery } from "@tanstack/react-query";
import { fieldLimits } from "@zack/core/text-limits";
import { useT } from "../i18n";
import { errorText, opQuery } from "../lib/api";
import { fitTo } from "../lib/limits";
import type { TaskDetail } from "../tasks/model";
import { Button } from "../ui/Button";
import { toast } from "../ui/Toast";
import { useTimeWrite } from "./actions";

export function PinTaskButton({ task }: { task: TaskDetail }) {
  const t = useT();
  const query = useQuery(opQuery("time.favourites", { limit: 1 }));
  const { write, busy } = useTimeWrite();
  if (!task.project || task.status === "draft" || task.status === "trash")
    return null;
  const existing = query.data?.favourites.find(
    (fav) => fav.task?.num === task.num && !fav.description,
  );
  return (
    <Button
      size="sm"
      variant="ghost"
      disabled={busy}
      onClick={() => {
        if (existing) {
          void write(
            "time.favourite_delete",
            { id: existing.id },
            t("webTime.favouriteUnpinned"),
          ).catch((err) => toast.error(errorText(err)));
        } else {
          void write(
            "time.favourite_save",
            {
              task: task.num,
              label: fitTo(task.title, fieldLimits.favouriteLabel),
            },
            t("webTime.taskPinned"),
          ).catch((err) => toast.error(errorText(err)));
        }
      }}
    >
      {existing ? t("webTime.angeheftet") : t("webTime.anheften")}
    </Button>
  );
}
