import { Link } from "@tanstack/react-router";
import { memo } from "react";
import { useT } from "../i18n";
import { useProjects } from "../shell/data";
import { sideKey } from "../tasks/labels";
import type { Project } from "../tasks/model";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { IconArchive, IconMore, IconPencil, IconPlus } from "../ui/icons";
import { Menu } from "../ui/Menu";
import { StandInline } from "./Stand";
import { useProjectDrag } from "./useProjectDrag";

/** Open tasks of a product per side; the focus side reads brighter. */
function SideSplit({
  count,
  focus,
}: {
  count: Project["open"];
  focus: Project["focus"];
}) {
  const t = useT();
  return (
    <>
      <span className="text-meta tabular whitespace-nowrap text-text-2 sm:hidden">
        {count.total
          ? t("webProjects.openCount", { count: count.total })
          : t("webProjects.noneOpenLower")}
      </span>
      <span className="flex items-center gap-4 text-meta tabular max-sm:hidden">
        {(["sales", "produkt"] as const).map((side) => (
          <span
            key={side}
            className={cx(
              "flex items-baseline gap-1.5 whitespace-nowrap",
              focus === side || !focus ? "text-text-2" : "text-text-3",
            )}
          >
            {t(sideKey[side])}
            <span
              className={cx(
                "font-semibold",
                focus === side || !focus ? "text-text" : "text-text-2",
              )}
            >
              {count[side]}
            </span>
          </span>
        ))}
      </span>
    </>
  );
}

export type ProjectRowProps = {
  project: Project;
  nested?: boolean;
  selected: boolean;
  /** Sub-projects nest one level; a child cannot get children. */
  canNest: boolean;
  onSelect: (project: Project) => void;
  onAddChild: (project: Project) => void;
  onArchive: (project: Project) => void;
  onMove: (project: Project) => void;
  onEdit: (project: Project) => void;
};

/**
 * One project, one row: name (with the focus for products), the current
 * status with its age, and the open count at the right.
 */
export const ProjectRow = memo(function ProjectRow({
  project,
  nested = false,
  selected,
  canNest,
  onSelect,
  onAddChild,
  onArchive,
  onEdit,
  onMove,
}: ProjectRowProps) {
  const t = useT();
  const drag = useProjectDrag(project);
  const count = project.open;
  const product = project.tier === "produkt";
  const pending = project.id.startsWith("temp-");
  const { hue } = useProjects();
  return (
    <div
      ref={drag.ref}
      data-project={project.slug}
      onPointerDown={() => onSelect(project)}
      className={cx(
        "group relative flex min-h-[64px] items-center gap-3.5 rounded-[16px] py-2.5 pr-2 pl-4 transition-[background-color] duration-150",
        selected ? "glass-lit" : "hover-fine:bg-fill-1",
        drag.style,
        "select-none",
        pending && "opacity-60",
      )}
    >
      <Bead hue={hue(project.slug)} size={nested ? 8 : 11} />
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-baseline gap-2">
          <Link
            to="/projekte/$slug"
            params={{ slug: project.slug }}
            tabIndex={selected ? 0 : -1}
            disabled={pending}
            draggable={false}
            onFocus={() => onSelect(project)}
            className={cx(
              "min-w-0 truncate text-title font-semibold text-text outline-none after:absolute after:inset-0 after:rounded-[16px] focus-visible:after:outline-2 focus-visible:after:outline-strom",
              nested && "text-body font-medium",
            )}
          >
            {project.name}
          </Link>
          {product && project.focus && (
            <span className="shrink-0 text-[12.5px] font-medium whitespace-nowrap text-text-2 max-sm:hidden">
              {t("webProjects.focusSide", { side: t(sideKey[project.focus]) })}
            </span>
          )}
        </div>
        <StandInline project={project} tabIndex={selected ? 0 : -1} />
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {product ? (
          <SideSplit count={count} focus={project.focus} />
        ) : (
          <span
            className={cx(
              "text-meta tabular whitespace-nowrap",
              count.total ? "text-text-2" : "text-text-3",
            )}
          >
            {count.total
              ? t("webProjects.openCount", { count: count.total })
              : t("webProjects.noneOpenLower")}
          </span>
        )}
        <Menu
          label={t("webProjects.actionsFor", { name: project.name })}
          trigger={
            <Button
              variant="ghost"
              size="sm"
              square
              disabled={pending}
              aria-label={t("webProjects.actionsFor", { name: project.name })}
              icon={<IconMore size={14} />}
              className="relative z-10 ml-1 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 data-[popup-open]:opacity-100 pointer-coarse:opacity-100 max-sm:opacity-100"
            />
          }
          items={[
            { label: t("webProjects.move"), onSelect: () => onMove(project) },
            {
              label: t("webProjects.edit"),
              icon: <IconPencil size={14} />,
              onSelect: () => onEdit(project),
            },
            ...(canNest
              ? [
                  {
                    label: t("webProjects.createSubproject"),
                    icon: <IconPlus size={14} />,
                    onSelect: () => onAddChild(project),
                  },
                ]
              : []),
            {
              label: t("webProjects.archiveAction"),
              icon: <IconArchive size={14} />,
              onSelect: () => onArchive(project),
            },
          ]}
        />
      </div>
    </div>
  );
});
