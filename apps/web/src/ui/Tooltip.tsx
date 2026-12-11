import { Tooltip as Base } from "@base-ui/react/tooltip";
import { type ReactElement, type ReactNode, useEffect, useState } from "react";
import type { ShortcutId } from "../keyboard/shortcuts";
import { Kbd } from "./Kbd";

export const TooltipProvider = ({ children }: { children: ReactNode }) => (
  <Base.Provider delay={500} closeDelay={0}>
    {children}
  </Base.Provider>
);

/**
 * A short hint on hover or focus, optionally with the registry shortcut.
 * Once one tooltip is open, neighbours open instantly and without motion.
 * It closes as soon as its trigger loses focus or the pointer.
 */
export function Tooltip({
  content,
  shortcut,
  side = "top",
  children,
}: {
  content: ReactNode;
  shortcut?: ShortcutId;
  side?: "top" | "bottom" | "left" | "right";
  children: ReactElement;
}) {
  const [open, setOpen] = useState(false);
  // Moving on with the keyboard closes it, even while the pointer rests on it.
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Tab") setOpen(false);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open]);
  return (
    <Base.Root open={open} onOpenChange={setOpen}>
      <Base.Trigger
        render={children}
        onBlur={() => setOpen(false)}
        onPointerLeave={() => setOpen(false)}
      />
      <Base.Portal>
        <Base.Positioner side={side} sideOffset={8} className="z-50">
          <Base.Popup className="glass-float flex max-w-[300px] origin-[var(--transform-origin)] items-center gap-2 rounded-[10px] bg-popover px-2.5 py-1.5 text-meta font-medium text-text transition-[transform,opacity] duration-150 ease-[var(--ease-out)] data-[ending-style]:scale-[0.97] data-[ending-style]:opacity-0 data-[instant]:transition-none data-[starting-style]:scale-[0.97] data-[starting-style]:opacity-0">
            {content}
            {shortcut && <Kbd shortcut={shortcut} />}
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  );
}
