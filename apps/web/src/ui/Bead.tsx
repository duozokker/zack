import type { CSSProperties } from "react";
import { cx } from "./cx";

/** A project's pearl of light. Decorative: the name always stands next to it. */
export function Bead({
  hue,
  size,
  className,
}: {
  hue?: string | null;
  size?: number;
  className?: string;
}) {
  return (
    <span
      aria-hidden="true"
      className={cx("bead", className)}
      style={
        {
          ...(hue ? { "--h": hue } : null),
          ...(size ? { "--bead": `${size}px` } : null),
        } as CSSProperties
      }
    />
  );
}
