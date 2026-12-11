import { type ComponentProps, useEffect, useLayoutEffect, useRef } from "react";
import { cx } from "./cx";

/** A sunken well; focus lights its edge in Strom, an error in Glut. */
export const field =
  "well w-full rounded-card px-3.5 text-body text-text outline-none transition-[box-shadow,background-color] duration-150 ease-out placeholder:text-text-3 focus:bg-well-focus focus:shadow-[inset_0_0_0_1.5px_var(--color-strom),0_0_0_4px_rgb(111_157_255/0.22),inset_0_2px_6px_rgb(0_0_10/0.35)] aria-[invalid=true]:shadow-[inset_0_0_0_1.5px_var(--color-glut),0_0_0_4px_rgb(255_111_74/0.18)] disabled:opacity-50";

export function Input({ className, ...props }: ComponentProps<"input">) {
  return <input className={cx(field, "h-11", className)} {...props} />;
}

const sizedByCss = (element: HTMLElement) =>
  getComputedStyle(element).getPropertyValue("field-sizing") === "content";

/**
 * A textarea that grows with its content. `bare` drops the field chrome for
 * in-place editing (panel title and body).
 */
export function Textarea({
  className,
  bare = false,
  value,
  ref,
  ...props
}: ComponentProps<"textarea"> & { bare?: boolean }) {
  const own = useRef<HTMLTextAreaElement | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: resize whenever the text changes
  useLayoutEffect(() => {
    const element = own.current;
    // Where CSS sizes it (field-sizing: content), it already has its height
    // on first paint; measuring again would only move it by a few pixels.
    if (!element || sizedByCss(element)) return;
    element.style.height = "auto";
    element.style.height = `${element.scrollHeight}px`;
  }, [value]);
  // And when its width changes (window resized, phone turned): the text wraps
  // onto more or fewer lines, so a frozen height would clip it.
  useEffect(() => {
    const element = own.current;
    if (!element || sizedByCss(element)) return;
    let width = element.clientWidth;
    const observer = new ResizeObserver(() => {
      if (element.clientWidth === width) return;
      width = element.clientWidth;
      element.style.height = "auto";
      element.style.height = `${element.scrollHeight}px`;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return (
    <textarea
      ref={(element) => {
        own.current = element;
        if (typeof ref === "function") ref(element);
        else if (ref) ref.current = element;
      }}
      rows={1}
      value={value}
      className={cx(
        "resize-none overflow-hidden",
        bare
          ? "w-full bg-transparent outline-none placeholder:text-text-3"
          : cx(field, "py-2.5"),
        className,
      )}
      {...props}
    />
  );
}

/** Inline error or hint under a field, announced to screen readers. */
export function FieldMessage({
  children,
  id,
}: {
  children?: string | null;
  id?: string;
}) {
  if (!children) return null;
  return (
    <p id={id} role="alert" className="mt-1.5 text-meta text-glut-ink">
      {children}
    </p>
  );
}
