import type { ReactNode } from "react";
import { cx } from "./cx";

/**
 * Where content would be: one line that says what belongs here, an optional
 * quieter `hint` (what the place is for, or how things get here) and the
 * first action. "Alles erledigt." when a list is simply done.
 */
export function EmptyState({
  children,
  hint,
  action,
  className,
}: {
  children: ReactNode;
  hint?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "flex min-h-48 flex-col items-center justify-center gap-4 px-6 text-center",
        className,
      )}
    >
      <div className="flex max-w-[52ch] flex-col gap-1.5">
        <p className="text-[17px] leading-6 font-medium text-balance text-text-2">
          {children}
        </p>
        {hint && <p className="text-body text-balance text-text-3">{hint}</p>}
      </div>
      {action}
    </div>
  );
}
