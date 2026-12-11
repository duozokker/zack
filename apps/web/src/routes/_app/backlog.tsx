import { useQuery } from "@tanstack/react-query";
import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { type Translate, t as translate } from "@zack/i18n";
import { useMemo } from "react";
import { useT } from "../../i18n";
import { useShortcut } from "../../keyboard/registry";
import { opQuery } from "../../lib/api";
import { useMe } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { useShell } from "../../shell/shell-state";
import { type BacklogTab, backlogTabs } from "../../shell/views";
import { useTaskActions } from "../../tasks/actions";
import type { TaskCard, TaskFilter } from "../../tasks/model";
import { useTasks } from "../../tasks/queries";
import { TaskList, type TaskSection } from "../../tasks/TaskList";
import { PageTabs } from "../../ui/PageTabs";
import { TrashList, trashFilter } from "../../views/Trash";

const backlog: TaskFilter = { statuses: ["backlog"], limit: 500 };

export const Route = createFileRoute("/_app/backlog")({
  validateSearch: (search: Record<string, unknown>): { tab?: BacklogTab } => ({
    tab: backlogTabs.find((value) => value === search.tab),
  }),
  loader: ({ context: { queryClient } }) =>
    Promise.all([
      queryClient.query(opQuery("task.list", backlog)),
      queryClient.query(opQuery("task.list", trashFilter)).catch(() => null),
    ]),
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webRoutes.backlogPageTitle"),
      },
    ],
  }),
  component: Backlog,
});

/** Soonest to expire first; tasks with a deadline after them, by date. */
function backlogSections(tasks: TaskCard[], t: Translate): TaskSection[] {
  const dated = tasks
    .filter((item) => item.dueOn)
    .sort((a, b) => (a.dueOn ?? "").localeCompare(b.dueOn ?? ""));
  const expiring = tasks
    .filter((item) => !item.dueOn)
    .sort((a, b) => (a.expiresAt ?? "").localeCompare(b.expiresAt ?? ""));
  return [
    { id: "expiring", tasks: expiring },
    { id: "dated", label: t("webRoutes.backlogDated"), tasks: dated },
  ];
}

function Backlog() {
  const t = useT();
  const { tab: requested } = Route.useSearch();
  const navigate = useNavigate({ from: Route.fullPath });
  const me = useMe();
  const { tasks } = useTasks(backlog);
  const { data: trashed = [] } = useQuery(opQuery("task.list", trashFilter));
  const tab: BacklogTab = requested ?? "meine";

  const mine = useMemo(
    () => tasks.filter((item) => item.assignee === me.handle),
    [tasks, me.handle],
  );
  const shown = tab === "alle" ? tasks : mine;
  const sections = useMemo(() => backlogSections(shown, t), [shown, t]);
  const shell = useShell();
  const actions = useTaskActions();

  const today = (task: TaskCard) =>
    actions.setStatus(task, "todo", t("webTasks.movedToToday"));
  const drop = (task: TaskCard) =>
    actions.setStatus(task, "trash", t("webTasks.dropTask"));

  const selected = () =>
    shell.selected?.status === "backlog" ? shell.selected : null;
  const on = (run: (task: TaskCard) => void) => () => {
    const task = selected();
    if (task) run(task);
  };
  useShortcut("task.today", on(today), { enabled: tab !== "papierkorb" });
  useShortcut(
    "task.extend",
    on((task) => void actions.extend(task)),
    { enabled: tab !== "papierkorb" },
  );
  useShortcut("task.drop", on(drop), { enabled: tab !== "papierkorb" });

  const expiringSoon = shown.filter(
    (item) =>
      !item.dueOn &&
      item.expiresAt &&
      Date.parse(item.expiresAt) - Date.now() <= 86_400_000,
  ).length;

  const chooseTab = (next: BacklogTab) =>
    void navigate({
      search: (previous) => ({
        ...previous,
        tab: next === "meine" ? undefined : next,
      }),
      replace: true,
      resetScroll: false,
    });

  const trashAtLimit = trashed.length >= (trashFilter.limit ?? 0);

  return (
    <PageColumn>
      <PageHeader
        title={
          tab === "papierkorb" ? t("labels.statusTrash") : t("nav.backlog")
        }
        meta={
          tab === "papierkorb" ? (
            trashed.length > 0 ? (
              <span className="tabular">
                {trashAtLimit
                  ? t("webRoutes.backlogTrashMany", {
                      count: `${trashed.length}+`,
                    })
                  : t("webRoutes.backlogTrashCount", { count: trashed.length })}
              </span>
            ) : (
              t("webRoutes.backlogTrashEmpty")
            )
          ) : shown.length > 0 ? (
            <>
              <span className="tabular">
                {t("webRoutes.taskCount", { count: shown.length })}
              </span>
              {expiringSoon > 0 && (
                <>
                  <span className="px-1.5 text-text-3">·</span>
                  <span className="tabular text-danger">
                    {t("webRoutes.backlogExpiringSoon", {
                      count: expiringSoon,
                    })}
                  </span>
                </>
              )}
            </>
          ) : tab === "meine" ? (
            t("webRoutes.backlogMineMeta")
          ) : (
            t("webRoutes.backlogAllMeta")
          )
        }
        tabs={
          <PageTabs
            label={t("webUi.view")}
            tabs={[
              {
                id: "meine",
                label: t("webRoutes.backlogTabMine"),
                count: mine.length,
              },
              { id: "alle", label: t("nav.all"), count: tasks.length },
              {
                id: "papierkorb",
                label: t("labels.statusTrash"),
                count: trashed.length,
              },
            ]}
            value={tab}
            onChange={chooseTab}
          />
        }
      />
      {tab === "papierkorb" ? (
        <TrashList tasks={trashed} />
      ) : (
        <TaskList
          sections={sections}
          hideAssignee={tab === "meine"}
          empty={
            tab === "meine"
              ? t("webRoutes.backlogEmptyMine")
              : t("webRoutes.backlogEmptyAll")
          }
          emptyHint={
            tab === "meine" && tasks.length > 0
              ? t("webRoutes.backlogEmptyMineTeamHint", { count: tasks.length })
              : t("webRoutes.backlogEmptyHint")
          }
        />
      )}
    </PageColumn>
  );
}
