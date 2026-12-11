import { useNavigate, useSearch } from "@tanstack/react-router";
import { useShortcut } from "../keyboard/registry";

/** The task after (or before) the open one in a view's order. */
export function stepFrom(
  order: readonly number[],
  open: number,
  delta: number,
): number | undefined {
  const index = order.indexOf(open);
  const next =
    index < 0
      ? order.at(delta > 0 ? 0 : -1)
      : order[Math.max(0, Math.min(order.length - 1, index + delta))];
  return next === open ? undefined : next;
}

/**
 * With the task panel open, J and K show the next and previous task of the
 * view behind it, in that view's order (`order`: a list top to bottom, a
 * board column by column). The arrows stay with the panel. Replacing `?t=`
 * keeps Back for leaving the panel, not for every task passed on the way.
 */
export function usePanelStep(
  order: readonly number[],
  {
    enabled = true,
    onStep,
  }: { enabled?: boolean; onStep?: (num: number) => void } = {},
) {
  const navigate = useNavigate();
  const open = useSearch({ strict: false, select: (search) => search.t });
  const step = (delta: number) => {
    if (typeof open !== "number") return;
    const next = stepFrom(order, open, delta);
    if (next === undefined) return;
    onStep?.(next);
    void navigate({
      to: ".",
      search: (previous: Record<string, unknown>) => ({ ...previous, t: next }),
      replace: true,
      resetScroll: false,
    });
  };
  const panel = { scope: "panel", enabled } as const;
  useShortcut("list.down", () => step(1), { ...panel, keys: ["j"] });
  useShortcut("list.up", () => step(-1), { ...panel, keys: ["k"] });
}
