import { type KeyboardEvent, useId, useRef } from "react";
import { useT } from "../i18n";
import { cx } from "./cx";
import { IconChevron, IconMore } from "./icons";
import { Menu, type MenuEntry } from "./Menu";
import type { PageTab } from "./PageTabs";

/** An area's views: the tabs, in order, and the ones behind the menu. */
export type ViewList<Id extends string> = {
  tabs: readonly Id[];
  more: readonly Id[];
};

/**
 * The page-level view switch with the rare views folded away: the views a
 * person uses every day are segments, the rest (graphs, matrices, maps) sit
 * behind one "Mehr" segment at the end of the same capsule. When one of the
 * folded views is open, that segment shows its name and is lit, so the
 * person always knows where they are.
 *
 * Same contract as `PageTabs`: it goes in `PageHeader`'s `tabs` slot, the
 * caller keeps the view in the URL and passes it as `value`. Arrow keys move
 * between the segments; the "Mehr" segment opens a menu.
 */
export function ViewSwitcher<Id extends string>({
  views,
  describe,
  value,
  onChange,
  label,
  moreLabel,
  extraItems,
}: {
  /**
   * The area's lists from `shell/views.ts`: what is rendered is exactly
   * what a budget test counts.
   */
  views: ViewList<Id>;
  /** How each view is shown: its label, hint and optional count. */
  describe: (id: Id) => Omit<PageTab<Id>, "id">;
  value: Id;
  onChange: (id: Id) => void;
  /** Accessible name of the switch, e.g. "Ansicht". */
  label: string;
  /** The menu's name; `null` shows only the three dots. */
  moreLabel?: string | null;
  /** Actions that go into the same menu, below the views. */
  extraItems?: MenuEntry[];
}) {
  const t = useT();
  const defaultMore = t("webUi.moreViews");
  const resolvedMore = moreLabel === undefined ? defaultMore : moreLabel;
  const base = useId();
  const more = useRef<HTMLButtonElement>(null);
  const show = (id: Id): PageTab<Id> => ({ id, ...describe(id) });
  const extra = views.more.map(show);
  const primary = views.tabs.map(show);
  const active = extra.find((tab) => tab.id === value);
  const hasMenu = extra.length > 0 || (extraItems?.length ?? 0) > 0;
  const index = Math.max(
    0,
    primary.findIndex((tab) => tab.id === value),
  );

  const onKeyDown = (event: KeyboardEvent) => {
    const step =
      event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    if (!step) return;
    // From the "Mehr" segment only the way back counts.
    const fromMore = event.target === more.current;
    if (fromMore && step > 0) return;
    event.preventDefault();
    event.stopPropagation();
    // Where the key was pressed, which is not always the selected view.
    const target = primary.findIndex(
      (tab) => document.getElementById(`${base}-${tab.id}`) === event.target,
    );
    const at = fromMore ? primary.length : target >= 0 ? target : index;
    const next = at + step;
    if (next >= primary.length) {
      if (hasMenu) more.current?.focus();
      return;
    }
    const tab = primary[Math.max(0, next)];
    if (!tab) return;
    onChange(tab.id);
    document.getElementById(`${base}-${tab.id}`)?.focus();
  };

  return (
    <div className="no-scrollbar -mx-1 overflow-x-auto px-1 py-0.5">
      <div
        role="tablist"
        aria-label={label}
        className="segmented"
        onKeyDown={onKeyDown}
      >
        {primary.map((tab) => (
          <button
            key={tab.id}
            id={`${base}-${tab.id}`}
            type="button"
            role="tab"
            aria-selected={tab.id === value}
            tabIndex={
              tab.id === value || (!active && tab === primary[0] && index === 0)
                ? 0
                : -1
            }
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
        {hasMenu && (
          <Menu
            align="end"
            trigger={
              <button
                ref={more}
                type="button"
                role="tab"
                aria-selected={active !== undefined}
                aria-label={active ? undefined : (resolvedMore ?? defaultMore)}
                title={active ? undefined : (resolvedMore ?? defaultMore)}
                tabIndex={active ? 0 : -1}
                className={cx(
                  "segment outline-none focus-visible:outline-solid",
                  !active && resolvedMore === null && "px-3",
                )}
              >
                {active ? (
                  active.label
                ) : resolvedMore === null ? (
                  <IconMore size={14} />
                ) : (
                  resolvedMore
                )}
                {(active || resolvedMore !== null) && (
                  <IconChevron size={11} className="rotate-90 opacity-70" />
                )}
              </button>
            }
            items={[
              ...extra.map((tab) => ({
                label: String(tab.label),
                onSelect: () => onChange(tab.id),
              })),
              ...(extra.length && extraItems?.length
                ? (["separator"] as const)
                : []),
              ...(extraItems ?? []),
            ]}
          />
        )}
      </div>
    </div>
  );
}
