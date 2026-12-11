import { useQuery } from "@tanstack/react-query";
import type { OpOutput } from "@zack/core";
import { useT } from "../i18n";
import { openTasksQuery } from "../projects/data";
import { useActors, useMe } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { type TaskCard, taskId } from "../tasks/model";
import { Avatar } from "../ui/Avatar";
import { cx } from "../ui/cx";
import { ringState, StateRing } from "../ui/StateRing";

type Link = OpOutput<"task.links">[number];

function LinkedTask({ num, task }: { num: number; task?: TaskCard }) {
  const t = useT();
  const open = useOpenTask();
  const actors = useActors();
  const me = useMe();
  const assignee = task?.assignee
    ? actors.byHandle.get(task.assignee)
    : undefined;
  return (
    <button
      type="button"
      onClick={() => open(num)}
      className="flex w-full items-start gap-3 rounded-[14px] px-3 py-2.5 text-left outline-none active:bg-fill-1 focus-visible:outline-solid"
    >
      <StateRing
        size={22}
        state={task ? ringState(task) : "open"}
        className="mt-px"
      />
      <span className="min-w-0 flex-1">
        <span className="line-clamp-2 text-[16.5px] leading-[22px] font-medium text-text">
          {task?.title ?? t("webGraph.nichtGeladen")}
        </span>
        <span className="mt-0.5 flex items-center gap-2 text-meta text-text-2">
          <span className="shrink-0 font-mono text-[12.5px] whitespace-nowrap">
            {taskId(num)}
          </span>
          {task?.blocker && (
            <span className="min-w-0 truncate text-bernstein">
              {task.blocker}
            </span>
          )}
        </span>
      </span>
      {assignee && (
        <Avatar
          actor={assignee}
          size="sm"
          me={assignee.id === me.id}
          className="mt-0.5"
        />
      )}
    </button>
  );
}

/**
 * The graph on a phone: every link as one tile, the two tasks joined by a
 * short line that names the relation. A canvas of nodes needs more room than
 * 390 px has; links are made in the task panel there.
 */
export function LinkList({ links }: { links: Link[] }) {
  const t = useT();
  const { data: open = [] } = useQuery(openTasksQuery);
  const byNum = new Map(open.map((task) => [task.num, task]));
  const sorted = [...links].sort(
    (a, b) => Number(b.kind === "blocks") - Number(a.kind === "blocks"),
  );
  return (
    <div>
      <ul className="flex flex-col gap-2.5">
        {sorted.map((link) => {
          const blocks = link.kind === "blocks";
          return (
            <li key={link.id} className="glass-tile rounded-[20px] p-1.5">
              <LinkedTask num={link.from} task={byNum.get(link.from)} />
              <div className="flex h-6 items-center gap-3 pl-3">
                <span
                  aria-hidden="true"
                  className={cx(
                    "mx-[10px] h-full w-0.5 rounded-full",
                    blocks ? "bg-bernstein/70" : "bg-line-strong",
                  )}
                />
                <span
                  className={cx(
                    "text-meta font-medium",
                    blocks ? "text-bernstein" : "text-text-2",
                  )}
                >
                  {blocks ? t("webGraph.blocks") : t("webGraph.verbundenMit")}
                </span>
              </div>
              <LinkedTask num={link.to} task={byNum.get(link.to)} />
            </li>
          );
        })}
      </ul>
      <p className="px-1 pt-4 text-meta text-text-2">
        {t("webGraph.neueVerknuepfungenLegstDu")}
      </p>
    </div>
  );
}
