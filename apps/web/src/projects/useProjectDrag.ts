import {
  draggable,
  dropTargetForElements,
} from "@atlaskit/pragmatic-drag-and-drop/element/adapter";
import { useEffect, useRef, useState } from "react";
import { useProjects } from "../shell/data";
import type { Project } from "../tasks/model";
import { dropClass } from "../tasks/task-drag";
import { useProjectActions } from "./data";
import { canLiftProject, type Placement, planPlacement } from "./placement";

export function useProjectDrag(project: Project) {
  const ref = useRef<HTMLDivElement>(null);
  const { bySlug, list } = useProjects();
  const { move } = useProjectActions();
  const [over, setOver] = useState<Placement | "refused" | null>(null);
  const [held, setHeld] = useState(false);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const source = draggable({
      element,
      canDrag: ({ input }) =>
        canLiftProject(project.id) &&
        !document
          .elementFromPoint(input.clientX, input.clientY)
          ?.closest("button"),
      getInitialData: () => ({ projectSlug: project.slug }),
      onDragStart: () => setHeld(true),
      onDrop: () => setHeld(false),
    });
    const placement = (y: number): Placement => {
      const rect = element.getBoundingClientRect();
      const fraction = (y - rect.top) / rect.height;
      return fraction < 0.3 ? "before" : fraction > 0.7 ? "after" : "inside";
    };
    const stop = dropTargetForElements({
      element,
      canDrop: ({ source }) =>
        typeof source.data.projectSlug === "string" &&
        canLiftProject(project.id),
      onDrag: ({ source, location }) => {
        const from = bySlug.get(String(source.data.projectSlug));
        const place = placement(location.current.input.clientY);
        if (from)
          setOver(
            planPlacement(list, from, project, place).refused
              ? "refused"
              : place,
          );
      },
      onDragLeave: () => setOver(null),
      onDrop: ({ source, location, self }) => {
        setOver(null);
        if (location.current.dropTargets[0]?.element !== self.element) return;
        void move(
          String(source.data.projectSlug),
          project.slug,
          placement(location.current.input.clientY),
        );
      },
    });
    return () => {
      source();
      stop();
    };
  }, [project, bySlug, list, move]);
  return {
    ref,
    style: held
      ? "opacity-35"
      : over === "refused"
        ? dropClass.refused
        : over === "inside"
          ? dropClass.over
          : over === "before"
            ? "border-t-2 border-strom"
            : over === "after"
              ? "border-b-2 border-strom"
              : "",
  };
}
