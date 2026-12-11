import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { Fragment, useCallback, useEffect, useMemo, useState } from "react";
import { useT } from "../../i18n";
import { useShortcut } from "../../keyboard/registry";
import { ProjectArchive, useArchivedProjects } from "../../projects/Archive";
import { CreateProject } from "../../projects/CreateProject";
import { archivedProjectsQuery, useProjectActions } from "../../projects/data";
import { MoveProject } from "../../projects/MoveProject";
import { ProjectRow } from "../../projects/ProjectRow";
import { ProjectSettings } from "../../projects/ProjectSettings";
import { rootProjects, useProjects } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { tierHintKey } from "../../shell/terms";
import { tierKey } from "../../tasks/labels";
import { type Project, type Tier, tiers } from "../../tasks/model";
import { Button } from "../../ui/Button";
import { EmptyState } from "../../ui/EmptyState";
import { IconPlus } from "../../ui/icons";

export const Route = createFileRoute("/_app/projekte/")({
  validateSearch: (search: Record<string, unknown>): { neu?: true } =>
    search.neu === true ? { neu: true } : {},
  // The archive count is in the header; load it with the page so the
  // header does not grow after first paint.
  loader: ({ context }) => context.queryClient.query(archivedProjectsQuery),
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webRoutes.projectsPageTitle"),
      },
    ],
  }),
  component: Projects,
});

type Node = Project & { children: Project[] };

/** Roots per tier; a child whose parent is archived is shown as a root. */
function buildTree(list: Project[]) {
  const byTier = new Map<Tier, Node[]>(tiers.map((tier) => [tier, []]));
  for (const project of rootProjects(list)) {
    byTier.get(project.tier)?.push({
      ...project,
      children: list.filter((child) => child.parentId === project.id),
    });
  }
  return byTier;
}

function Projects() {
  const t = useT();
  const { list } = useProjects();
  const actions = useProjectActions();
  const navigate = useNavigate({ from: Route.fullPath });
  const { neu } = Route.useSearch();
  const tree = useMemo(() => buildTree(list), [list]);
  const [selected, setSelected] = useState<string | null>(null);
  /** Which create row is open: a tier, or a parent project's id. */
  const [creating, setCreating] = useState<string | null>(null);

  const order = useMemo(
    () =>
      tiers.flatMap((tier) =>
        (tree.get(tier) ?? []).flatMap((p) => [p, ...p.children]),
      ),
    [tree],
  );
  const current = order.find((p) => p.slug === selected);
  const [createTier, setCreateTier] = useState<Tier>("firma");
  useEffect(() => {
    try {
      const saved = localStorage.getItem("project-create-tier");
      setCreateTier(tiers.find((t) => t === saved) ?? "firma");
    } catch {}
  }, []);
  useEffect(() => {
    if (!neu) return;
    setCreating("root");
    void navigate({
      search: (previous) => ({ ...previous, neu: undefined }),
      replace: true,
      resetScroll: false,
    });
  }, [neu, navigate]);
  const onSelect = useCallback(
    (project: Project) => setSelected(project.slug),
    [],
  );
  const onAddChild = useCallback(
    (project: Project) => setCreating(project.id),
    [],
  );
  const [moving, setMoving] = useState<Project | null>(null);
  const [editing, setEditing] = useState<Project | null>(null);
  const onEdit = useCallback((project: Project) => setEditing(project), []);
  const onArchive = useCallback(
    (project: Project) => void actions.archive(project),
    [actions],
  );

  const focusRow = (slug: string) =>
    requestAnimationFrame(() => {
      const link = document.querySelector<HTMLElement>(
        `[data-project="${slug}"] a`,
      );
      link?.focus({ preventScroll: true });
      link?.scrollIntoView({ block: "nearest" });
    });
  const move = (delta: number) => {
    if (!order.length) return;
    const index = current
      ? order.indexOf(current)
      : delta > 0
        ? -1
        : order.length;
    const next = order[Math.max(0, Math.min(order.length - 1, index + delta))];
    if (!next) return;
    setSelected(next.slug);
    focusRow(next.slug);
  };
  useShortcut("list.down", () => move(1));
  useShortcut("list.up", () => move(-1));
  useShortcut("list.open", () => {
    if (current)
      void navigate({ to: "/projekte/$slug", params: { slug: current.slug } });
  });
  useShortcut("project.new", () => setCreating("root"));

  const archived = useArchivedProjects().length;
  const [archiveOpen, setArchiveOpen] = useState(false);
  return (
    <PageColumn>
      <PageHeader
        title={t("nav.projects")}
        meta={
          <>
            <span className="tabular">
              {t("webRoutes.projectsCount", { count: list.length })}
            </span>
            {archived > 0 && (
              <>
                <span className="px-1.5 text-text-3">·</span>
                <button
                  type="button"
                  onClick={() => {
                    setArchiveOpen(true);
                    requestAnimationFrame(() =>
                      document
                        .getElementById("archiv")
                        ?.scrollIntoView({ block: "start" }),
                    );
                  }}
                  className="tabular rounded-[4px] underline-offset-4 outline-none hover-fine:text-text hover-fine:underline focus-visible:outline-solid"
                >
                  {t("webRoutes.projectsInArchive", { count: archived })}
                </button>
              </>
            )}
          </>
        }
        actions={
          <Button
            id="project-create"
            variant="primary"
            icon={<IconPlus size={14} />}
            shortcut="project.new"
            onClick={() => setCreating("root")}
          >
            {t("shell.newProject")}
          </Button>
        }
      />
      {creating === "root" && (
        <div className="mb-8">
          <CreateProject
            open
            tier={createTier}
            onTierChange={setCreateTier}
            onOpenChange={() => {
              setCreating(null);
              requestAnimationFrame(() =>
                document.getElementById("project-create")?.focus(),
              );
            }}
            onCreated={(slug) => {
              setSelected(slug);
              try {
                localStorage.setItem("project-create-tier", createTier);
              } catch {}
            }}
          />
        </div>
      )}
      {list.length === 0 && creating !== "root" && (
        <EmptyState
          hint={t("webRoutes.projectsEmptyHint")}
          action={
            <Button
              variant="primary"
              icon={<IconPlus size={14} />}
              onClick={() => setCreating("root")}
            >
              {t("webRoutes.projectsCreateFirst")}
            </Button>
          }
        >
          {t("webRoutes.projectsEmpty")}
        </EmptyState>
      )}
      <div className="flex flex-col gap-8">
        {tiers.map((tier) => {
          const roots = tree.get(tier) ?? [];
          const all = roots.reduce((n, p) => n + 1 + p.children.length, 0);
          // A category without projects is not shown; it is one choice in the
          // chip when a project is created.
          if (!all) return null;
          return (
            <section key={tier} aria-labelledby={`tier-${tier}`}>
              <div className="px-4 pb-1.5">
                <h2
                  id={`tier-${tier}`}
                  title={t(tierHintKey[tier])}
                  className="flex items-baseline gap-2 text-eyebrow font-semibold text-text-2"
                >
                  {t(tierKey[tier])}
                  <span className="tabular font-normal text-text-3">{all}</span>
                </h2>
              </div>
              <div className="flex flex-col gap-0.5">
                {roots.map((project) => (
                  <Fragment key={project.id}>
                    <ProjectRow
                      project={project}
                      selected={project.slug === selected}
                      canNest={!project.parentId}
                      onSelect={onSelect}
                      onAddChild={onAddChild}
                      onArchive={onArchive}
                      onEdit={onEdit}
                      onMove={setMoving}
                    />
                    {(project.children.length > 0 ||
                      creating === project.id) && (
                      <div className="relative ml-[21px] flex flex-col gap-0.5 border-l border-line pl-3">
                        {project.children.map((child) => (
                          <ProjectRow
                            key={child.id}
                            project={child}
                            nested
                            selected={child.slug === selected}
                            canNest={false}
                            onSelect={onSelect}
                            onAddChild={onAddChild}
                            onArchive={onArchive}
                            onEdit={onEdit}
                            onMove={setMoving}
                          />
                        ))}
                        <CreateProject
                          tier={tier}
                          parent={project}
                          open={creating === project.id}
                          onOpenChange={(open) =>
                            setCreating(open ? project.id : null)
                          }
                          onCreated={setSelected}
                        />
                      </div>
                    )}
                  </Fragment>
                ))}
              </div>
            </section>
          );
        })}
      </div>
      <ProjectArchive open={archiveOpen} onOpenChange={setArchiveOpen} />
      {moving && <MoveProject source={moving} close={() => setMoving(null)} />}
      {editing && (
        <ProjectSettings
          project={editing}
          open
          onOpenChange={(open) => !open && setEditing(null)}
        />
      )}
    </PageColumn>
  );
}
