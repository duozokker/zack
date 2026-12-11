import { useCallback, useLayoutEffect, useRef } from "react";
import type { Side } from "../tasks/model";
import {
  type BatchDrop,
  type DragTask,
  type RunDrop,
  useDraggingTask,
  useTaskDrop,
} from "../tasks/task-drag";

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const animation = { duration: 150, easing: "ease-out" };
const SETTLE_MS = 600;

/** A drop target on a ref the page also uses (focus). */
function useSideTarget<E extends HTMLElement>(
  side: Side,
  run: RunDrop,
  accepts: (task: DragTask) => boolean,
  newestFirst: boolean,
) {
  const drop = useTaskDrop<E>(
    { kind: "side", side, newestFirst },
    { run, accepts },
  );
  const element = useRef<E | null>(null);
  const { ref } = drop;
  const bind = useCallback(
    (node: E | null) => {
      element.current = node;
      ref(node);
    },
    [ref],
  );
  return { element, bind, over: drop.over };
}

/**
 * A product's Sales and Product sides as targets of the task drag layer:
 * the columns and, on a phone, their tabs. While a task is held over the
 * other side, that side shows a gap where it lands; rows glide into place.
 */
export function useTaskSideDrag(
  move: (num: number, side: Side, write?: BatchDrop) => unknown,
  accepts: (task: DragTask) => boolean,
  newestFirst: boolean,
) {
  const scope = useRef<HTMLDivElement>(null);
  // The save promise, so the task stays down until it has settled.
  const run: RunDrop = (task, op, write) =>
    op.op === "side" ? move(task.num, op.side, write) : undefined;
  const sales = useSideTarget<HTMLElement>("sales", run, accepts, newestFirst);
  const product = useSideTarget<HTMLElement>(
    "produkt",
    run,
    accepts,
    newestFirst,
  );
  const salesTab = useSideTarget<HTMLButtonElement>(
    "sales",
    run,
    accepts,
    newestFirst,
  );
  const productTab = useSideTarget<HTMLButtonElement>(
    "produkt",
    run,
    accepts,
    newestFirst,
  );
  const held = useDraggingTask();
  const target: Side | undefined =
    sales.over || salesTab.over
      ? "sales"
      : product.over || productTab.over
        ? "produkt"
        : undefined;
  const preview =
    held && accepts(held.task)
      ? { num: held.task.num, height: held.height, target }
      : undefined;

  // Rows glide to their new place while a drag runs and just after it.
  const last = useRef(new Map<Element, { left: number; top: number }>());
  const reflows = useRef(new WeakMap<Element, Animation>());
  const heldAt = useRef(0);
  if (held) heldAt.current = performance.now();
  useLayoutEffect(() => {
    const box = scope.current?.getBoundingClientRect();
    if (!box) return;
    const settling = performance.now() - heldAt.current < SETTLE_MS;
    const next = new Map<Element, { left: number; top: number }>();
    for (const row of scope.current?.querySelectorAll("[data-task]") ?? []) {
      reflows.current.get(row)?.cancel();
      const rect = row.getBoundingClientRect();
      const to = { left: rect.left - box.left, top: rect.top - box.top };
      next.set(row, to);
      const from = last.current.get(row);
      if (!settling || reduced() || !from) continue;
      if (from.left !== to.left || from.top !== to.top)
        reflows.current.set(
          row,
          row.animate(
            [
              {
                translate: `${from.left - to.left}px ${from.top - to.top}px`,
              },
              { translate: "0px 0px" },
            ],
            animation,
          ),
        );
    }
    last.current = next;
  });

  return {
    scope,
    preview,
    sales: sales.element,
    product: product.element,
    salesTab: salesTab.element,
    productTab: productTab.element,
    bind: {
      sales: sales.bind,
      product: product.bind,
      salesTab: salesTab.bind,
      productTab: productTab.bind,
    },
  };
}
