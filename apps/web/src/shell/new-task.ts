import { useLocation } from "@tanstack/react-router";
import { useProjects } from "./data";
import { useShell } from "./shell-state";

/**
 * Opens the composer the way `C` does on this page: on a project page the
 * new task starts in that project, on the Pinnwand it goes on the Pinnwand.
 */
export function useNewTask() {
  const { openComposer } = useShell();
  const { bySlug } = useProjects();
  const path = useLocation({ select: (location) => location.pathname });
  return (options?: unknown) => {
    const instant =
      typeof options === "object" &&
      options !== null &&
      "instant" in options &&
      (options as { instant?: boolean }).instant === true;
    const slug = path.match(/^\/projekte\/([^/]+)/)?.[1];
    const project = slug ? bySlug.get(decodeURIComponent(slug)) : undefined;
    openComposer({
      ...(project
        ? { project: project.slug, side: project.focus }
        : path === "/pinnwand"
          ? { pinnwand: true }
          : {}),
      ...(instant ? { instant: true } : {}),
    });
  };
}
