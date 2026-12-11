import type { ComponentProps, ReactNode } from "react";
import type { ShortcutId } from "../keyboard/shortcuts";
import { cx } from "./cx";
import { Kbd } from "./Kbd";
import { useMetalMotion } from "./metal-budget";

type Variant = "primary" | "secondary" | "ghost" | "danger";
type Size = "sm" | "md" | "lg";

/** Key caps on polished chrome are dark, like the label. */
export const kbdOnChrome =
  "[&_kbd]:bg-[rgb(10_16_50/0.12)] [&_kbd]:text-[#1a2038] [&_kbd]:shadow-[inset_0_1px_0_rgb(255_255_255/0.5),inset_0_-1px_0_rgb(10_16_50/0.18)]";

const base =
  "press relative inline-flex shrink-0 items-center justify-center gap-2 whitespace-nowrap rounded-full select-none transition-[background-color,color,box-shadow,filter,transform] duration-150 ease-out disabled:pointer-events-none disabled:opacity-45 disabled:saturate-50";

const variants: Record<Variant, string> = {
  // Chrome is what you press: one primary action per view.
  primary:
    "chrome-face font-semibold hover-fine:brightness-[1.06] hover-fine:saturate-[1.1] active:brightness-[0.92]",
  secondary:
    "bg-control font-semibold text-text shadow-[inset_0_0_0_1px_var(--color-line),inset_0_1px_0_rgb(255_255_255/0.16)] hover-fine:bg-control-hover active:bg-control-active",
  ghost:
    "font-medium text-text-2 hover-fine:bg-fill-2 hover-fine:text-text active:bg-fill-1",
  danger:
    "bg-glut/15 font-semibold text-glut-ink-soft shadow-[inset_0_0_0_1px_rgb(255_111_74/0.42)] hover-fine:bg-glut/25 active:bg-glut/20",
};

const sizes: Record<Size, string> = {
  // 30 px to the eye; on touch the invisible hit area grows to 44 px.
  sm: "h-[30px] px-3 text-meta pointer-coarse:before:absolute pointer-coarse:before:-inset-[7px] pointer-coarse:before:content-['']",
  md: "h-9 px-4 text-[14.5px]",
  lg: "h-12 px-6 text-title",
};

export type ButtonProps = ComponentProps<"button"> & {
  variant?: Variant;
  size?: Size;
  icon?: ReactNode;
  /** Renders the key caps of a registry shortcut inside the button. */
  shortcut?: ShortcutId;
  /** Primary only: request a slow sheen (subject to the motion budget). */
  animateMetal?: boolean;
  /** Icon-only button; `aria-label` is required then. */
  square?: boolean;
  /** Full width of the container. */
  wide?: boolean;
};

export function Button({
  variant = "secondary",
  size = "md",
  icon,
  shortcut,
  animateMetal = false,
  square = false,
  wide = false,
  className,
  children,
  type = "button",
  ref,
  ...props
}: ButtonProps) {
  const primary = variant === "primary";
  const motion = useMetalMotion(primary && animateMetal);
  return (
    <button
      ref={ref}
      type={type}
      className={cx(
        base,
        variants[variant],
        sizes[size],
        square && "aspect-square px-0",
        wide && "w-full",
        primary && animateMetal && "metal-sheen",
        className,
      )}
      data-animated={motion.animate && !motion.paused ? "" : undefined}
      {...props}
    >
      {icon}
      {children}
      {shortcut && (
        <Kbd
          shortcut={shortcut}
          className={cx("-mr-1.5", primary && kbdOnChrome)}
        />
      )}
    </button>
  );
}

const orbSizes = {
  sm: "size-[34px]",
  md: "size-[38px]",
  lg: "size-14",
  xl: "size-16",
} as const;

/**
 * The orb: a drop of chrome. Reserved for "new", send and play; `glass` is
 * the same shape for a second round control next to a primary action (the
 * microphone in the composer). `aria-label` is required.
 */
export function Orb({
  size = "md",
  glass = false,
  className,
  type = "button",
  ref,
  ...props
}: ComponentProps<"button"> & {
  size?: keyof typeof orbSizes;
  glass?: boolean;
}) {
  return (
    <button
      ref={ref}
      type={type}
      className={cx(
        "relative inline-grid shrink-0 place-items-center rounded-full transition-[transform,filter,background-color] duration-150 ease-out select-none active:scale-[0.93] disabled:pointer-events-none disabled:opacity-45 disabled:saturate-50",
        glass
          ? "bg-control text-text shadow-[inset_0_0_0_1px_var(--color-line-strong),inset_0_1px_0_rgb(255_255_255/0.18)] hover-fine:bg-control-hover"
          : "chrome-orb hover-fine:brightness-[1.08]",
        orbSizes[size],
        className,
      )}
      {...props}
    />
  );
}

/** A link that looks like a button, for downloads and other plain navigation. */
export function ButtonLink({
  variant = "secondary",
  size = "md",
  className,
  ...props
}: ComponentProps<"a"> & { variant?: Variant; size?: Size }) {
  return (
    <a
      className={cx(base, variants[variant], sizes[size], className)}
      {...props}
    />
  );
}
