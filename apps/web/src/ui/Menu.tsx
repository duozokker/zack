import { Menu as Base } from "@base-ui/react/menu";
import { Popover as BasePopover } from "@base-ui/react/popover";
import type { ReactElement, ReactNode } from "react";
import type { ShortcutId } from "../keyboard/shortcuts";
import { cx } from "./cx";
import { Kbd } from "./Kbd";

/** Shared surface for menus, popovers and pickers. */
export const popupSurface =
  "glass-sheet origin-[var(--transform-origin)] rounded-[16px] text-text outline-none transition-[transform,opacity] duration-200 ease-[var(--ease-out)] data-[ending-style]:scale-[0.96] data-[ending-style]:opacity-0 data-[ending-style]:duration-100 data-[starting-style]:scale-[0.96] data-[starting-style]:opacity-0";

/** One row in a menu or picker; the highlighted one is a lit strip of glass. */
export const menuItem =
  "flex h-9 items-center gap-2.5 rounded-[10px] px-2.5 text-[14.5px] font-medium outline-none select-none data-[disabled]:opacity-40 data-[highlighted]:bg-fill-3 data-[highlighted]:shadow-[inset_0_1px_0_rgb(255_255_255/0.16)] pointer-coarse:h-11 pointer-coarse:text-body";

/** The same row inside a cmdk list (pickers, filters), where cmdk marks the selection. */
export const listItem =
  "flex h-9 items-center gap-2.5 rounded-[10px] px-2.5 text-[14.5px] font-medium text-text outline-none select-none data-[disabled=true]:opacity-40 data-[selected=true]:bg-fill-3 data-[selected=true]:shadow-[inset_0_1px_0_rgb(255_255_255/0.16)] pointer-coarse:h-11 pointer-coarse:text-body";

/** Group heading inside a cmdk list. */
export const listHeading =
  "[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:pt-2.5 [&_[cmdk-group-heading]]:pb-1 [&_[cmdk-group-heading]]:text-eyebrow [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:text-text-3";

export type MenuEntry =
  | {
      label: string;
      id?: string;
      icon?: ReactNode;
      shortcut?: ShortcutId;
      onSelect: () => void;
      tone?: "danger";
      disabled?: boolean;
    }
  | "separator";

/** A dropdown of actions. Every action shows its registry shortcut. */
export function Menu({
  trigger,
  items,
  align = "end",
  label,
  open,
  onOpenChange,
}: {
  trigger: ReactElement;
  items: MenuEntry[];
  align?: "start" | "center" | "end";
  label?: string;
  /** Controlled open state (e.g. opened from a context menu). */
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <Base.Root open={open} onOpenChange={onOpenChange}>
      <Base.Trigger render={trigger} aria-label={label} />
      <Base.Portal>
        <Base.Positioner sideOffset={8} align={align} className="z-50">
          <Base.Popup className={cx(popupSurface, "min-w-56 p-1.5")}>
            {items.map((item, index) =>
              item === "separator" ? (
                <Base.Separator
                  // biome-ignore lint/suspicious/noArrayIndexKey: separators have no identity
                  key={`separator-${index}`}
                  className="mx-2.5 my-1.5 h-px bg-line"
                />
              ) : (
                <Base.Item
                  key={item.id ?? item.label}
                  disabled={item.disabled}
                  onClick={item.onSelect}
                  className={cx(
                    menuItem,
                    item.tone === "danger" ? "text-glut-ink" : "text-text",
                  )}
                >
                  {item.icon && (
                    <span className="flex w-4 justify-center text-current opacity-75">
                      {item.icon}
                    </span>
                  )}
                  <span className="flex-1 truncate">{item.label}</span>
                  {item.shortcut && <Kbd shortcut={item.shortcut} />}
                </Base.Item>
              ),
            )}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  );
}

/** An anchored popup for richer content, e.g. a picker. Controlled or not. */
export function Popover({
  trigger,
  children,
  open,
  onOpenChange,
  align = "start",
  side = "bottom",
  className,
}: {
  trigger: ReactElement;
  children: ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  align?: "start" | "center" | "end";
  side?: "top" | "bottom" | "left" | "right";
  className?: string;
}) {
  return (
    <BasePopover.Root open={open} onOpenChange={onOpenChange}>
      <BasePopover.Trigger render={trigger} />
      <BasePopover.Portal>
        <BasePopover.Positioner
          sideOffset={8}
          align={align}
          side={side}
          className="z-50"
        >
          <BasePopover.Popup className={cx(popupSurface, className)}>
            {children}
          </BasePopover.Popup>
        </BasePopover.Positioner>
      </BasePopover.Portal>
    </BasePopover.Root>
  );
}
