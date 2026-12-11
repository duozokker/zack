import type { CSSProperties, ReactNode } from "react";
import { cx } from "./cx";
import { useMetalMotion } from "./metal-budget";

export type MetalKind = "chrome" | "gold" | "rose" | "gunmetal";

type MetalProps = {
  kind: MetalKind;
  /** Ask for an animated surface. Granted only within the global budget. */
  animate?: boolean;
  /** Higher priority wins a budget slot (composer 10, shell 0). */
  priority?: number;
  className?: string;
};

/**
 * A hairline ring of light on an element you render: spread `props` on it and
 * add `className`. `chrome` is a silver rim, `gold` the Glut edge.
 */
export function useMetalRing({
  kind,
  animate = false,
  priority = 0,
  width = 1,
}: Omit<MetalProps, "className"> & { width?: number }) {
  const motion = useMetalMotion(animate, priority);
  return {
    className: "metal-ring",
    props: {
      "data-metal": kind,
      "data-animated": motion.animate && !motion.paused ? "" : undefined,
      style: { "--ring-width": `${width}px` } as CSSProperties,
    },
  };
}

const fills: Record<MetalKind, string> = {
  chrome: "metal-fill-chrome",
  gold: "metal-fill-gold",
  rose: "metal-fill-rose",
  gunmetal: "metal-fill-gunmetal",
};

/**
 * A small lit surface. `chrome` is the liquid metal, `gold` the Glut edge
 * light (urgent), `rose` and `gunmetal` the beads of the two product sides.
 */
export function MetalFill({
  kind,
  animate = false,
  priority = 0,
  className,
  children,
  label,
}: MetalProps & { children?: ReactNode; label?: string }) {
  const motion = useMetalMotion(animate, priority);
  const surface = {
    className: cx(fills[kind], "metal-sheen", className),
    "data-animated": motion.animate && !motion.paused ? "" : undefined,
  };
  return label ? (
    <span role="img" aria-label={label} {...surface}>
      {children}
    </span>
  ) : (
    <span aria-hidden="true" {...surface}>
      {children}
    </span>
  );
}
