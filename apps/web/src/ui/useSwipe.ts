import {
  type MouseEvent,
  type PointerEvent,
  type TouchEvent,
  useEffect,
  useRef,
  useState,
} from "react";

type Direction = "left" | "right";
export function swipeDirection(
  dx: number,
  velocity: number,
  width: number,
): Direction | null {
  const flick =
    dx * velocity > 0 && Math.abs(velocity) > 600 && Math.abs(dx) > 24;
  if (!flick && Math.abs(dx) <= width * 0.35) return null;
  return dx > 0 ? "right" : "left";
}

export function useSwipe(
  onSwipe: (direction: Direction) => void,
  onHold: () => void,
) {
  const [offset, setOffset] = useState(0);
  const suppressClick = useRef(false);
  const drag = useRef<{
    id: number;
    x: number;
    y: number;
    lastX: number;
    lastTime: number;
    velocity: number;
    horizontal: boolean;
    timer: ReturnType<typeof setTimeout> | null;
  } | null>(null);
  function reset() {
    if (drag.current?.timer) clearTimeout(drag.current.timer);
    drag.current = null;
    setOffset(0);
  }
  useEffect(
    () => () => {
      if (drag.current?.timer) clearTimeout(drag.current.timer);
    },
    [],
  );
  return {
    offset,
    handlers: {
      onPointerDown(event: PointerEvent) {
        suppressClick.current = false;
        reset();
        if (
          event.pointerType !== "touch" ||
          !event.isPrimary ||
          (event.target as Element).closest(
            "input, a:not([data-row-open]), [role=dialog], [role=menu]",
          )
        )
          return;
        drag.current = {
          id: event.pointerId,
          x: event.clientX,
          y: event.clientY,
          lastX: event.clientX,
          lastTime: event.timeStamp,
          velocity: 0,
          horizontal: false,
          timer: (event.target as Element).closest("button")
            ? null
            : setTimeout(() => {
                suppressClick.current = true;
                reset();
                onHold();
              }, 500),
        };
      },
      onPointerMove(event: PointerEvent) {
        const s = drag.current;
        if (!s || s.id !== event.pointerId) return;
        const dx = event.clientX - s.x;
        const dy = event.clientY - s.y;
        if (!s.horizontal) {
          if (Math.hypot(dx, dy) < 8) return;
          if (s.timer) clearTimeout(s.timer);
          suppressClick.current = true;
          if (Math.abs(dx) <= Math.abs(dy) * 1.25) {
            reset();
            return;
          }
          s.horizontal = true;
        }
        const dt = event.timeStamp - s.lastTime;
        if (dt > 0) s.velocity = (1000 * (event.clientX - s.lastX)) / dt;
        s.lastX = event.clientX;
        s.lastTime = event.timeStamp;
        setOffset(dx);
      },
      onPointerCancel: reset,
      onPointerUp(event: PointerEvent) {
        const s = drag.current;
        if (!s || s.id !== event.pointerId) return;
        reset();
        if (!s.horizontal) return;
        const velocity = event.timeStamp - s.lastTime < 100 ? s.velocity : 0;
        const direction = swipeDirection(
          event.clientX - s.x,
          velocity,
          event.currentTarget.clientWidth,
        );
        if (direction) onSwipe(direction);
      },
      onTouchEnd(event: TouchEvent) {
        // A synthesized click can land on the newly opened sheet at lift-off.
        if (suppressClick.current && event.cancelable) event.preventDefault();
      },
      onClickCapture(event: MouseEvent) {
        if (!suppressClick.current || !event.detail) return;
        suppressClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      },
    },
  };
}
