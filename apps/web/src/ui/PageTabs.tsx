import { type KeyboardEvent, type ReactNode, useId } from "react";
import { cx } from "./cx";

export type PageTab<Id extends string> = {
  id: Id;
  label: ReactNode;
  /** A quiet number after the label (e.g. items in that view). */
  count?: number;
  /** Tooltip: what this view shows. */
  hint?: string;
};

/**
 * The one page-level view switch. It sits in `PageHeader`'s `tabs` slot,
 * below the meta line, so the title stays where it is on every page. The
 * caller keeps the chosen tab in the URL (a search param) and passes it as
 * `value`. Arrow keys move between tabs; on a phone the row scrolls
 * sideways instead of wrapping.
 */
export function PageTabs<Id extends string>({
  tabs,
  value,
  onChange,
  label,
  className,
}: {
  tabs: readonly PageTab<Id>[];
  value: Id;
  onChange: (id: Id) => void;
  /** Accessible name, e.g. "Ansicht". */
  label: string;
  className?: string;
}) {
  const base = useId();
  const index = Math.max(
    0,
    tabs.findIndex((tab) => tab.id === value),
  );
  const onKeyDown = (event: KeyboardEvent) => {
    const step =
      event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    const edge = event.key === "Home" ? 0 : event.key === "End" ? -1 : null;
    if (!step && edge === null) return;
    event.preventDefault();
    event.stopPropagation();
    const next =
      edge === null
        ? tabs[(index + step + tabs.length) % tabs.length]
        : tabs.at(edge);
    if (!next) return;
    onChange(next.id);
    const button = document.getElementById(`${base}-${next.id}`);
    button?.focus();
    button?.scrollIntoView({ block: "nearest", inline: "nearest" });
  };
  return (
    <div
      className={cx(
        "no-scrollbar -mx-1 overflow-x-auto px-1 py-0.5",
        className,
      )}
    >
      <div
        role="tablist"
        aria-label={label}
        className="segmented"
        onKeyDown={onKeyDown}
      >
        {tabs.map((tab) => (
          <button
            key={tab.id}
            id={`${base}-${tab.id}`}
            type="button"
            role="tab"
            aria-selected={tab.id === value}
            tabIndex={tab.id === value ? 0 : -1}
            title={tab.hint}
            onClick={() => onChange(tab.id)}
            className="segment outline-none focus-visible:outline-solid"
          >
            {tab.label}
            {tab.count !== undefined && (
              <span className="tabular font-normal text-text-3">
                {tab.count}
              </span>
            )}
          </button>
        ))}
      </div>
    </div>
  );
}
