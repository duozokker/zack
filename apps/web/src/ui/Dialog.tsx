import { Dialog as Base } from "@base-ui/react/dialog";
import { Drawer } from "@base-ui/react/drawer";
import { type ReactNode, type RefObject, useEffect } from "react";
import { useT } from "../i18n";
import { type Scope, useScope } from "../keyboard/registry";
import { Button } from "./Button";
import { cx } from "./cx";
import { IconClose } from "./icons";
import { usePhone } from "./media";
import { takeModal, takePanel } from "./Toast";

type DialogProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Accessible title. Rendered visibly unless `hideTitle`. */
  title: string;
  hideTitle?: boolean;
  description?: string;
  children: ReactNode;
  className?: string;
  initialFocus?: RefObject<HTMLElement | null>;
  /**
   * Opening animation. Off for things opened by keyboard many times a day;
   * a short settle for occasional dialogs.
   */
  animated?: boolean;
  /**
   * `center` is a sheet in the middle (from the bottom edge on phones),
   * `top` hangs near the top like a command bar, `dock` rises from the
   * bottom centre, where the "new task" control sits.
   */
  placement?: "center" | "top" | "dock";
  /** Kept for callers; the composer no longer wears a ring. */
  metal?: boolean;
};

const placements = {
  center:
    "top-1/2 -translate-y-1/2 origin-center max-sm:top-auto max-sm:bottom-[calc(8px+var(--keyboard))] max-sm:w-[calc(100vw-16px)] max-sm:translate-y-0 max-sm:origin-bottom max-sm:rounded-[30px]",
  top: "top-[max(10vh,calc(var(--safe-top)+12px))] origin-top max-sm:top-[calc(var(--safe-top)+10px)] max-sm:w-[calc(100vw-16px)]",
  dock: "bottom-5 origin-bottom max-sm:bottom-[calc(8px+var(--keyboard))] max-sm:w-[calc(100vw-16px)] max-sm:rounded-[30px]",
} as const;

const motions = {
  center:
    "data-[ending-style]:scale-[0.97] data-[starting-style]:scale-[0.97] max-sm:data-[ending-style]:translate-y-8 max-sm:data-[ending-style]:scale-100 max-sm:data-[starting-style]:translate-y-8 max-sm:data-[starting-style]:scale-100",
  top: "data-[ending-style]:-translate-y-2.5 data-[ending-style]:scale-[0.965] data-[starting-style]:-translate-y-2.5 data-[starting-style]:scale-[0.965]",
  dock: "data-[ending-style]:translate-y-3 data-[ending-style]:scale-[0.94] data-[starting-style]:translate-y-3 data-[starting-style]:scale-[0.94]",
} as const;

/**
 * A modal sheet of glass. While open, page shortcuts are muted: the
 * registry's `modal` scope is active.
 */
export function Dialog({
  open,
  onOpenChange,
  title,
  hideTitle = false,
  description,
  children,
  className,
  initialFocus,
  animated = true,
  placement = "center",
}: DialogProps) {
  const t = useT();
  useScope("modal", open);
  useEffect(() => (open ? takeModal() : undefined), [open]);
  return (
    <Base.Root open={open} onOpenChange={onOpenChange}>
      <Base.Portal>
        <Base.Backdrop
          className={cx(
            "fixed inset-0 z-40 bg-scrim/50",
            animated &&
              "transition-opacity duration-200 ease-out data-[ending-style]:opacity-0 data-[starting-style]:opacity-0",
          )}
        />
        <Base.Popup
          initialFocus={initialFocus}
          className={cx(
            // Never taller than the visible area (short windows, the phone
            // keyboard); the body below the title scrolls.
            "phone-sheet glass-sheet rim fixed left-1/2 z-50 flex max-h-[calc(100dvh-32px-var(--keyboard,0px)-var(--safe-top,0px))] w-[min(640px,calc(100vw-32px))] -translate-x-1/2 flex-col rounded-window text-text outline-none",
            placements[placement],
            animated &&
              cx(
                "transition-[translate,scale,opacity] duration-[280ms] ease-[var(--ease-out)] data-[ending-style]:opacity-0 data-[ending-style]:duration-150 data-[starting-style]:opacity-0 motion-reduce:transition-opacity",
                motions[placement],
              ),
            className,
          )}
        >
          <Base.Title
            className={
              hideTitle
                ? "sr-only"
                : "shrink-0 px-6 pt-6 pr-16 pb-1 text-panel font-semibold text-balance"
            }
          >
            {title}
          </Base.Title>
          {/* A titled dialog closes by pointer and touch too, not only Esc. */}
          {!hideTitle && (
            <div className="absolute top-4 right-4 z-10">
              <Base.Close
                render={
                  <Button
                    variant="ghost"
                    square
                    aria-label={t("common.close")}
                    title={t("webUi.closeEsc")}
                    icon={<IconClose />}
                  />
                }
              />
            </div>
          )}
          {description && (
            <Base.Description className="shrink-0 px-6 pt-0.5 pb-1 text-body text-text-2">
              {description}
            </Base.Description>
          )}
          <div className="scroll-fade flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
            {children}
          </div>
        </Base.Popup>
      </Base.Portal>
    </Base.Root>
  );
}

/**
 * The detail panel: a second sheet of glass. On a wide screen it floats at
 * the right edge and slides in; on a phone it rises from the bottom and is
 * dragged down to close.
 */
export function Sheet({
  open,
  onOpenChange,
  title,
  children,
  scope = "panel",
  onClosed,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  children: ReactNode;
  scope?: Scope;
  /** Called after the closing animation finished. */
  onClosed?: () => void;
}) {
  useScope(scope, open);
  const phone = usePhone();
  // Toasts make room for the panel instead of covering it.
  useEffect(() => (open ? takePanel() : undefined), [open]);
  return (
    <Drawer.Root
      open={open}
      onOpenChange={onOpenChange}
      swipeDirection={phone ? "down" : "right"}
      onOpenChangeComplete={(next) => {
        if (!next) onClosed?.();
      }}
    >
      <Drawer.Portal>
        <Drawer.Backdrop className="fixed inset-0 z-30 bg-scrim/35 opacity-[calc(1-var(--drawer-swipe-progress,0))] transition-opacity duration-300 ease-out data-[ending-style]:opacity-0 data-[starting-style]:opacity-0 data-[swiping]:duration-0 max-sm:bg-scrim/60" />
        <Drawer.Viewport className="fixed inset-0 z-30 flex justify-end p-2.5 max-sm:items-end max-sm:p-0 max-sm:pt-[calc(var(--safe-top)+10px)]">
          <Drawer.Popup
            className={cx(
              "phone-sheet glass-sheet rim relative flex h-full w-full max-w-[480px] flex-col overflow-hidden rounded-panel bg-sheet outline-none",
              "transition-transform duration-[460ms] ease-[var(--ease-out)] data-[ending-style]:duration-[240ms] data-[swiping]:duration-0 data-[swiping]:select-none",
              "sm:[transform:translateX(var(--drawer-swipe-movement-x,0px))] sm:data-[ending-style]:[transform:translateX(calc(100%+24px))] sm:data-[starting-style]:[transform:translateX(calc(100%+24px))]",
              "max-sm:max-w-none max-sm:rounded-t-[30px] max-sm:rounded-b-none max-sm:[transform:translateY(var(--drawer-swipe-movement-y,0px))] max-sm:data-[ending-style]:[transform:translateY(100%)] max-sm:data-[starting-style]:[transform:translateY(100%)]",
              "motion-reduce:transition-opacity motion-reduce:data-[ending-style]:opacity-0 motion-reduce:data-[starting-style]:opacity-0 motion-reduce:data-[ending-style]:[transform:none] motion-reduce:data-[starting-style]:[transform:none]",
            )}
          >
            <span
              aria-hidden="true"
              className="relative mx-auto mt-2.5 -mb-1 h-[5px] w-10 shrink-0 rounded-full bg-contrast/30 sm:hidden"
            />
            <Drawer.Title className="sr-only">{title}</Drawer.Title>
            {children}
          </Drawer.Popup>
        </Drawer.Viewport>
      </Drawer.Portal>
    </Drawer.Root>
  );
}

/**
 * A sheet that rises from the bottom edge on every screen size: the phone's
 * "Mehr" navigation and other short lists. Drag it down to close.
 */
export function BottomSheet({
  open,
  onOpenChange,
  title,
  children,
  className,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  children: ReactNode;
  className?: string;
}) {
  useScope("modal", open);
  return (
    <Drawer.Root open={open} onOpenChange={onOpenChange} swipeDirection="down">
      <Drawer.Portal>
        <Drawer.Backdrop className="fixed inset-0 z-40 bg-scrim/60 opacity-[calc(1-var(--drawer-swipe-progress,0))] transition-opacity duration-300 ease-out data-[ending-style]:opacity-0 data-[starting-style]:opacity-0 data-[swiping]:duration-0" />
        <Drawer.Viewport className="fixed inset-0 z-40 flex items-end justify-center px-2 pt-[calc(var(--safe-top)+10px)] pb-2">
          <Drawer.Popup
            className={cx(
              "phone-sheet glass-sheet rim relative flex max-h-full w-full max-w-[520px] flex-col overflow-hidden rounded-[30px] bg-sheet outline-none [transform:translateY(var(--drawer-swipe-movement-y,0px))] transition-transform duration-[460ms] ease-[var(--ease-out)] data-[ending-style]:[transform:translateY(calc(100%+16px))] data-[ending-style]:duration-[240ms] data-[starting-style]:[transform:translateY(calc(100%+16px))] data-[swiping]:duration-0 data-[swiping]:select-none motion-reduce:transition-opacity motion-reduce:data-[ending-style]:opacity-0 motion-reduce:data-[starting-style]:opacity-0",
              className,
            )}
          >
            <div
              aria-hidden="true"
              className="flex h-11 shrink-0 touch-pan-x items-center justify-center"
            >
              <span className="pointer-events-none h-[5px] w-10 rounded-full bg-contrast/30" />
            </div>
            <Drawer.Title className="sr-only">{title}</Drawer.Title>
            {children}
          </Drawer.Popup>
        </Drawer.Viewport>
      </Drawer.Portal>
    </Drawer.Root>
  );
}

export const SheetClose = Drawer.Close;
export const DialogClose = Base.Close;
