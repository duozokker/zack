import { useQuery } from "@tanstack/react-query";
import { useLanguage, useT } from "../i18n";
import { useProjects } from "../shell/data";
import { tierKey } from "../tasks/labels";
import type { Project } from "../tasks/model";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { projectHues } from "../ui/hue";
import { IconChevron } from "../ui/icons";
import { archivedProjectsQuery, useProjectActions } from "./data";
import { ago } from "./time";

/** Archived projects, newest first (the server filters and sorts). */
export function useArchivedProjects() {
  return useQuery(archivedProjectsQuery).data ?? [];
}

function ArchivedRow({
  project,
  fallback,
}: {
  project: Project;
  fallback?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const actions = useProjectActions();
  const { hue } = useProjects();
  return (
    <li className="flex min-h-12 items-center gap-3.5 rounded-[14px] py-1.5 pr-1.5 pl-4">
      <Bead hue={hue(project.slug) ?? fallback} size={9} />
      <span className="min-w-0 flex-1">
        <span className="block truncate text-body font-medium text-text-2">
          {project.name}
        </span>
        <span className="block text-meta text-text-3">
          {t(tierKey[project.tier])}
          {project.archivedAt && (
            <>
              {" · "}
              {t("webProjects.archivedPrefix")}{" "}
              <time dateTime={project.archivedAt} suppressHydrationWarning>
                {ago(project.archivedAt, undefined, language)}
              </time>
            </>
          )}
        </span>
      </span>
      <Button
        size="sm"
        variant="ghost"
        onClick={() => void actions.restore(project).catch(() => {})}
      >
        {t("webViews.restore")}
      </Button>
    </li>
  );
}

/**
 * Archived projects, folded away at the end of the Projekte page. Archiving
 * hides a project everywhere else; this is where it can come back.
 */
export function ProjectArchive({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  const archived = useArchivedProjects();
  const active = useProjects();
  // Same rule as everywhere: a stored colour, else a bead in list order. A
  // subproject whose parent is still active keeps a shade of that parent.
  const parents = new Map(
    archived.flatMap((project) => {
      const parent = project.parentId && active.byId.get(project.parentId);
      return parent
        ? [[parent.id, { ...parent, color: active.hue(parent.slug) }] as const]
        : [];
    }),
  );
  const hues = projectHues([...parents.values(), ...archived]);
  if (!archived.length) return null;
  return (
    <section id="archiv" aria-labelledby="archiv-heading" className="mt-10">
      <h2 id="archiv-heading">
        <button
          type="button"
          aria-expanded={open}
          aria-controls="archiv-list"
          onClick={() => onOpenChange(!open)}
          className="press flex h-9 items-center gap-2 rounded-[10px] px-4 text-eyebrow font-semibold text-text-2 outline-none hover-fine:text-text focus-visible:outline-solid pointer-coarse:h-11"
        >
          <IconChevron
            size={12}
            className={
              open
                ? "rotate-90 transition-transform duration-150 ease-[var(--ease-out)]"
                : "transition-transform duration-150 ease-[var(--ease-out)]"
            }
          />
          {t("webProjects.archive")}
          <span className="tabular font-normal text-text-3">
            {archived.length}
          </span>
        </button>
      </h2>
      {open && (
        <>
          <p className="px-4 pb-2 text-meta text-text-3">
            {t("webProjects.archiveHint")}
          </p>
          <ul id="archiv-list" className="flex flex-col gap-0.5">
            {archived.map((project) => (
              <ArchivedRow
                key={project.id}
                project={project}
                fallback={hues.get(project.id)}
              />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
