import { createFileRoute, Link, useNavigate } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useEffect, useState } from "react";
import { useGraphSize } from "../../graph/TaskGraph";
import { useT } from "../../i18n";
import { type AlleView, alleViews } from "../../keyboard/shortcuts";
import { opQuery } from "../../lib/api";
import { useMe } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { areaViews } from "../../shell/views";
import { useTasks } from "../../tasks/queries";
import { ViewSwitcher } from "../../ui/ViewSwitcher";
import { FilterBar } from "../../views/FilterBar";
import {
  type AlleSearch,
  parseAlleSearch,
  toTaskFilter,
} from "../../views/filters";
import { viewById, views } from "../../views/registry";
import { readFilters, writeFilters } from "../../views/remember";

export const Route = createFileRoute("/_app/alle")({
  validateSearch: (
    search: Record<string, unknown>,
  ): AlleSearch & { ansicht?: AlleView } => ({
    ...parseAlleSearch(search),
    ansicht: alleViews.find((view) => view === search.ansicht),
  }),
  loaderDeps: ({ search }) => parseAlleSearch(search),
  loader: ({ context: { queryClient }, deps }) =>
    queryClient.query(opQuery("task.list", toTaskFilter(deps))),
  head: ({ match }) => ({
    meta: [
      { title: translate(match.context.language, "webRoutes.allPageTitle") },
    ],
  }),
  component: Alle,
});

/**
 * The view: from the address when it names one, else the one remembered per
 * user in this browser. Any view but the list is put in the address, so a
 * shared link opens the same view.
 */
function useView(handle: string, requested?: AlleView) {
  const key = `zack.alle.view.${handle}`;
  const navigate = useNavigate({ from: Route.fullPath });
  const [stored, setStored] = useState<AlleView | null>(null);
  const remember = (view: AlleView) => {
    try {
      localStorage.setItem(key, view);
    } catch {
      // Storage may be blocked; not remembered this time.
    }
  };
  const show = (view: AlleView | undefined) =>
    void navigate({
      search: (previous) => ({
        ...previous,
        ansicht: view === views[0].id ? undefined : view,
      }),
      replace: true,
      resetScroll: false,
    });
  useEffect(() => {
    try {
      const value = localStorage.getItem(key);
      setStored(alleViews.find((view) => view === value) ?? views[0].id);
    } catch {
      setStored(views[0].id);
    }
  }, [key]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: remember what the address shows
  useEffect(() => {
    if (requested) remember(requested);
  }, [requested]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when the address names no view
  useEffect(() => {
    if (!requested && stored && stored !== views[0].id) show(stored);
  }, [requested, stored]);
  const choose = (next: AlleView) => {
    remember(next);
    setStored(next);
    show(next);
  };
  return [viewById(requested ?? stored), choose] as const;
}

function Alle() {
  const t = useT();
  const { ansicht, ...search } = Route.useSearch();
  const navigate = useNavigate({ from: Route.fullPath });
  const me = useMe();
  const [view, chooseView] = useView(me.handle, ansicht);
  const filter = toTaskFilter(
    view.ownsStatus ? { ...search, status: undefined } : search,
  );
  const listed = useTasks(
    view.statuses ? { ...filter, statuses: [...view.statuses] } : filter,
  ).tasks.length;
  const graphed = useGraphSize(filter.project, view.id === "graph");
  const count = view.id === "graph" ? graphed : listed;
  const filtered = Object.keys(search).length > 0;

  const update = (patch: Partial<AlleSearch>) => {
    const next = parseAlleSearch({ ...search, ...patch });
    writeFilters(me.id, "alle", next);
    void navigate({
      search: (previous) => ({
        ...parseAlleSearch({ ...previous, ...patch }),
        ansicht: previous.ansicht ?? ansicht,
      }),
      replace: true,
      resetScroll: false,
    });
  };
  // Coming in with no filters in the address: the ones this person chose last.
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, on arrival
  useEffect(() => {
    if (Object.keys(search).length) return;
    const remembered = readFilters(me.id, "alle");
    if (!Object.keys(remembered).length) return;
    void navigate({
      search: (previous) => ({ ...previous, ...remembered }),
      replace: true,
      resetScroll: false,
    });
  }, []);

  const View = view.component;
  const fullWidth = view.id === "board" || view.id === "table";
  const content = (
    <>
      <PageHeader
        title={t("nav.all")}
        meta={
          <>
            <span className="tabular">
              {t("webRoutes.taskCount", { count })}
              {view.id === "board" && t("webRoutes.allOpenSuffix")}
              {view.id === "graph" && t("webRoutes.allGraphSuffix")}
            </span>
            <span className="px-1.5 text-text-3">·</span>
            {/* Recurring tasks live under Asse; the way there starts here. */}
            <Link
              to="/asse"
              search={{ tab: "routinen" }}
              className="rounded-[4px] underline-offset-4 outline-none hover-fine:text-text hover-fine:underline focus-visible:outline-solid pointer-coarse:py-3"
            >
              {t("webRoutes.todayRoutines")}
            </Link>
          </>
        }
        tabs={
          <ViewSwitcher
            views={areaViews.alle}
            label={t("webUi.view")}
            describe={(id) => {
              const found = views.find((v) => v.id === id);
              return { label: found ? t(found.label) : id };
            }}
            value={view.id as AlleView}
            onChange={chooseView}
          />
        }
      />
      <div className="pb-5">
        <FilterBar
          search={search}
          onChange={update}
          showStatus={!view.ownsStatus}
          showSort={view.id !== "table"}
        />
      </div>
      <View
        filter={filter}
        empty={
          filtered ? t("webRoutes.allEmptyFiltered") : t("webRoutes.allEmpty")
        }
        emptyHint={filtered ? undefined : t("webRoutes.allEmptyHint")}
      />
    </>
  );

  if (fullWidth)
    return <div className="w-full px-[22px] pb-32 sm:px-8">{content}</div>;
  return <PageColumn wide={view.id === "graph"}>{content}</PageColumn>;
}
