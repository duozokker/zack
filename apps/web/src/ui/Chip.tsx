import type { ComponentProps, ReactNode } from "react";
import { cx } from "./cx";

type Tone = "default" | "draft" | "gold" | "warn" | "danger" | "ok";

const hair = "shadow-[inset_0_0_0_1px_var(--color-line)]";
const tones: Record<Tone, string> = {
  default: cx("bg-fill-1 text-text-2", hair),
  // Not yet real: dashed until a human approves it.
  draft: "border border-dashed border-contrast/35 text-text-2",
  // Needs the owner: lit by Glut.
  gold: "bg-glut/15 text-glut-ink-soft shadow-[inset_0_0_0_1px_rgb(255_111_74/0.4)]",
  warn: "bg-bernstein/12 text-bernstein shadow-[inset_0_0_0_1px_rgb(255_196_90/0.36)]",
  danger:
    "bg-glut/15 text-glut-ink-soft shadow-[inset_0_0_0_1px_rgb(255_111_74/0.4)]",
  ok: "bg-minze/12 text-minze shadow-[inset_0_0_0_1px_rgb(98_230_180/0.34)]",
};

const chip =
  "inline-flex max-w-full shrink-0 items-center gap-1.5 rounded-full leading-none font-medium whitespace-nowrap";

/** A small status pill. The Glut tone is reserved for "needs the owner". */
export function Chip({
  tone = "default",
  icon,
  className,
  children,
}: {
  tone?: Tone;
  icon?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  return (
    <span
      className={cx(
        chip,
        "h-[26px] px-2.5 text-[13px]",
        tones[tone],
        className,
      )}
    >
      {icon}
      <span className="truncate">{children}</span>
    </span>
  );
}

/**
 * An interactive chip for a field: shows the value, or the field name in a
 * quiet color when empty. Used in the task panel and the composer.
 */
export function FieldChip({
  label,
  value,
  icon,
  className,
  ref,
  ...props
}: Omit<ComponentProps<"button">, "value"> & {
  label: string;
  value?: ReactNode;
  icon?: ReactNode;
}) {
  const empty = value == null || value === false;
  return (
    <button
      ref={ref}
      type="button"
      aria-label={empty ? label : undefined}
      className={cx(
        chip,
        "press h-[30px] gap-[7px] bg-fill-1 pr-3 pl-2.5 text-meta shadow-[inset_0_0_0_1px_var(--color-line),inset_0_1px_0_rgb(255_255_255/0.08)] transition-[background-color,box-shadow,color,transform] duration-150 ease-out hover-fine:bg-fill-3 data-[popup-open]:bg-strom/20 data-[popup-open]:shadow-[inset_0_0_0_1px_rgb(111_157_255/0.6)] pointer-coarse:h-[38px] pointer-coarse:pr-4 pointer-coarse:pl-3 pointer-coarse:text-body",
        empty ? "text-text-2" : "text-text",
        className,
      )}
      {...props}
    >
      {icon && <span className="shrink-0 text-text-2">{icon}</span>}
      <span className="truncate">{empty ? label : value}</span>
    </button>
  );
}
