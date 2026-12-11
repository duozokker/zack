import { animate, type MotionValue } from "motion/react";
import { type MouseEvent, type PointerEvent, useRef } from "react";
import { useDragEscape } from "../ui/useDragEscape";

export type Swipe = "right" | "left";
export type Velocity = { x: number; y: number };

export const COMMIT_X = 120;
const FLICK = 600;
export const snapBack = { type: "spring", duration: 0.4, bounce: 0.2 } as const;

export function useInboxSwipe({
  x,
  y,
  enabled,
  onSwipe,
  onTap,
}: {
  x: MotionValue<number>;
  y?: MotionValue<number>;
  enabled: (dir: Swipe) => boolean;
  onSwipe: (dir: Swipe, velocity: Velocity) => boolean;
  onTap?: () => void;
}) {
  const drag = useRef<{
    id: number;
    sx: number;
    sy: number;
    moved: boolean;
    startX: number;
  } | null>(null);
  const suppressClick = useRef(false);
  const springHome = (velocity?: Velocity) => {
    drag.current = null;
    animate(x, 0, { ...snapBack, velocity: velocity?.x });
    if (y) animate(y, 0, { ...snapBack, velocity: velocity?.y });
  };
  const watchEscape = useDragEscape(springHome);

  return {
    onPointerDown(event: PointerEvent) {
      if (event.button !== 0 || (!onTap && !event.isPrimary)) return;
      suppressClick.current = false;
      // Rows wait for the axis lock before taking capture.
      if (onTap) event.currentTarget.setPointerCapture(event.pointerId);
      x.stop();
      y?.stop();
      drag.current = {
        id: event.pointerId,
        sx: event.clientX,
        startX: x.get(),
        sy: event.clientY - (y?.get() ?? 0),
        moved: false,
      };
      watchEscape(event);
    },
    onPointerMove(event: PointerEvent) {
      const state = drag.current;
      if (!state || state.id !== event.pointerId) return;
      const dx = event.clientX - state.sx;
      const dy = event.clientY - state.sy;
      const offset = state.startX + dx;
      if (!state.moved && Math.hypot(onTap ? offset : dx, dy) > 6) {
        if (!onTap) {
          suppressClick.current = true;
          if (Math.abs(dx) <= Math.abs(dy) * 1.25) {
            springHome();
            return;
          }
          event.currentTarget.setPointerCapture(event.pointerId);
        }
        state.moved = true;
      }
      if (!onTap && !state.moved) return;
      x.set(enabled(offset > 0 ? "right" : "left") ? offset : offset * 0.2);
      y?.set(dy * 0.15);
    },
    onPointerUp(event: PointerEvent) {
      const state = drag.current;
      if (!state || state.id !== event.pointerId) return;
      drag.current = null;
      if (!state.moved) {
        onTap?.();
        return;
      }
      const ox = x.get();
      const velocity = { x: x.getVelocity(), y: y?.getVelocity() ?? 0 };
      const dir: Swipe = ox > 0 ? "right" : "left";
      const flick =
        Math.sign(velocity.x) === Math.sign(ox) &&
        Math.abs(velocity.x) > FLICK &&
        Math.abs(ox) > 24;
      if (
        enabled(dir) &&
        (Math.abs(ox) > COMMIT_X || flick) &&
        onSwipe(dir, velocity)
      )
        return;
      springHome(velocity);
    },
    onPointerCancel() {
      if (onTap || drag.current) springHome();
    },
    onClickCapture(event: MouseEvent) {
      if (onTap || !event.detail || !suppressClick.current) return;
      suppressClick.current = false;
      event.stopPropagation();
    },
  };
}
