import { useQuery } from "@tanstack/react-query";
import { lazy, Suspense, useEffect, useState } from "react";
import { useT } from "../i18n";
import { opQuery } from "../lib/api";
import { openTasksQuery } from "../projects/data";
import { EmptyState } from "../ui/EmptyState";
import { usePhone } from "../ui/media";
import { LinkList } from "./LinkList";

/** React Flow and dagre load only when a graph is actually shown. */
const GraphCanvas = lazy(() => import("./GraphCanvas"));

export const graphFrame =
  "well h-[560px] w-full overflow-hidden rounded-[22px] bg-[radial-gradient(rgb(255_255_255/0.07)_1px,transparent_1.3px)] [background-size:22px_22px] max-sm:h-[440px]";

/** How many tasks the graph shows: linked ones, plus the project's loose ones. */
export function useGraphSize(project: string | undefined, enabled: boolean) {
  const { data: links = [] } = useQuery({
    ...opQuery("task.links", project ? { project } : {}),
    enabled,
  });
  const { data: open = [] } = useQuery({
    ...openTasksQuery,
    enabled: enabled && !!project,
  });
  if (!links.length) return 0;
  const shown = new Set(links.flatMap((link) => [link.from, link.to]));
  if (project)
    for (const task of open) if (task.project === project) shown.add(task.num);
  return shown.size;
}

/**
 * Tasks as nodes, `task.links` as edges. Pass `project` to show one
 * project's tasks; without it, every linked open task. Without links there is
 * no canvas, just one line. A phone gets the links as a list.
 */
export function TaskGraph({ project }: { project?: string }) {
  const t = useT();
  const { data: links } = useQuery(
    opQuery("task.links", project ? { project } : {}),
  );
  // The canvas measures the DOM, so it renders after hydration only.
  const phone = usePhone();
  const [client, setClient] = useState(false);
  useEffect(() => setClient(true), []);

  if (!links) return <div className="min-h-48" />;
  if (!links.length)
    return (
      <EmptyState hint={t("webGraph.verknuepfeAufgabenImAufgabenpanel")}>
        {project
          ? t("webGraph.keineVerknuepfungenInDiesem")
          : t("webGraph.nochKeineVerknuepfungen")}
      </EmptyState>
    );
  const frame = <div className={graphFrame} />;
  if (!client) return frame;
  if (phone) return <LinkList links={links} />;
  return (
    <Suspense fallback={frame}>
      <GraphCanvas project={project} links={links} />
    </Suspense>
  );
}
