import type { ReactNode } from "react";
import { IconChevron } from "../ui/icons";

/**
 * A card that shows its title and a count and opens on a click. The idea
 * page keeps its working parts (assumptions, experiments, evidence, notes)
 * in these, so the page starts with the verdict and the next step, not with
 * a wall of forms.
 */
export function FoldCard({
  title,
  count,
  hint,
  children,
  open,
}: {
  title: string;
  count?: number;
  /** One quiet line on the right while closed. */
  hint?: ReactNode;
  children: ReactNode;
  open?: boolean;
}) {
  return (
    <details open={open} className="glass-tile group rounded-[20px]">
      <summary className="press flex min-h-14 cursor-pointer list-none items-center gap-2.5 rounded-[20px] px-4 text-title font-semibold text-text outline-none select-none focus-visible:outline-solid sm:px-5 [&::-webkit-details-marker]:hidden">
        <IconChevron
          size={13}
          className="shrink-0 text-text-2 transition-transform duration-150 ease-[var(--ease-out)] group-open:rotate-90"
        />
        {title}
        {count !== undefined && (
          <span className="tabular font-normal text-text-3">{count}</span>
        )}
        {hint && (
          <span className="ml-auto min-w-0 truncate text-meta font-normal text-text-2 group-open:hidden max-sm:hidden">
            {hint}
          </span>
        )}
      </summary>
      <div className="px-4 pb-4 sm:px-5 sm:pb-5">{children}</div>
    </details>
  );
}
