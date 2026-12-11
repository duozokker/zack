import { type ReactNode, useMemo, useRef, useState } from "react";
import { cx } from "../ui/cx";
import { usePhone } from "../ui/media";
import { useDragEscape } from "../ui/useDragEscape";

export type MatrixPoint = {
  id: string;
  label: string;
  sublabel?: string;
  /** X position on [minX, maxX] */
  x: number;
  /** Y position on [minY, maxY] */
  y: number;
  /** Visual hue/tone from the Glut im Glas palette */
  tone: "minze" | "strom" | "bernstein" | "glut" | "neutral";
  /** Extra luminous ring (e.g., backed by Einsatz evidence or riskiest assumption) */
  strong?: boolean;
  /** Optional small badge text inside or beside the point */
  badge?: string;
};

export type MatrixQuadrant = {
  topLeft: string;
  topRight: string;
  bottomLeft: string;
  bottomRight: string;
  highlight?: "topLeft" | "topRight";
};

const toneDot: Record<MatrixPoint["tone"], string> = {
  minze:
    "bg-minze/15/90 text-minze shadow-[inset_0_0_0_1.5px_var(--color-minze),0_4px_16px_rgb(98_230_180/0.25)]",
  strom:
    "bg-strom/15/90 text-strom-ink shadow-[inset_0_0_0_1.5px_var(--color-strom),0_4px_16px_rgb(111_157_255/0.28)]",
  bernstein:
    "bg-bernstein/15/90 text-bernstein shadow-[inset_0_0_0_1.5px_var(--color-bernstein),0_4px_14px_rgb(255_196_90/0.22)]",
  glut: "bg-glut/15/90 text-glut-ink-soft shadow-[inset_0_0_0_1.5px_var(--color-glut),0_4px_18px_rgb(255_111_74/0.32)]",
  neutral:
    "bg-raised/90 text-text-2 shadow-[inset_0_0_0_1px_var(--color-line-strong)]",
};

/**
 * Resolve 2D pill overlaps with gentle vertical-first nudging while keeping
 * points close to their true coordinates and inside safe bounds [10, 90].
 */
function layoutPoints(
  raw: { id: string; x: number; y: number }[],
  minDx: number,
  minDy: number,
) {
  const placed = raw.map((p) => ({ ...p }));
  for (let pass = 0; pass < 18; pass++) {
    let moved = false;
    for (let i = 0; i < placed.length; i++) {
      for (let j = i + 1; j < placed.length; j++) {
        const a = placed[i];
        const b = placed[j];
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        if (Math.abs(dx) < minDx && Math.abs(dy) < minDy) {
          const pushY = (minDy - Math.abs(dy)) / 2 + 0.6;
          const dirY = dy >= 0 ? 1 : -1;
          a.y = Math.max(12, Math.min(88, a.y - dirY * pushY));
          b.y = Math.max(12, Math.min(88, b.y + dirY * pushY));
          // Slight horizontal nudge when stacked on the same exact spot
          if (Math.abs(dx) < 2) {
            a.x = Math.max(11, Math.min(89, a.x - 1.2));
            b.x = Math.max(11, Math.min(89, b.x + 1.2));
          }
          moved = true;
        }
      }
    }
    if (!moved) break;
  }
  return new Map(placed.map((p) => [p.id, { x: p.x, y: p.y }]));
}

/**
 * Reusable interactive 2D scatter matrix.
 * Used for Ideas (Wert vs Aufwand, 1..5) and Assumptions (Wichtigkeit vs Unsicherheit, 1..2).
 * Drag a point to reposition it; click to open or select it.
 */
export function ScatterMatrix({
  points,
  xAxis,
  yAxis,
  minX = 1,
  maxX = 5,
  minY = 1,
  maxY = 5,
  quadrants,
  onMove,
  onSelect,
  legend,
  compact = false,
}: {
  points: MatrixPoint[];
  xAxis: { label: string; low: string; high: string };
  yAxis: { label: string; low: string; high: string };
  minX?: number;
  maxX?: number;
  minY?: number;
  maxY?: number;
  quadrants: MatrixQuadrant;
  onMove?: (id: string, x: number, y: number) => void;
  onSelect?: (id: string) => void;
  legend?: ReactNode;
  compact?: boolean;
}) {
  const phone = usePhone();
  const boardRef = useRef<HTMLDivElement>(null);
  const [dragging, setDragging] = useState<{
    id: string;
    px: number;
    py: number;
    moved: boolean;
  } | null>(null);
  const watchEscape = useDragEscape(() => setDragging(null));

  const toPctX = (val: number) =>
    maxX === minX ? 50 : 14 + ((val - minX) / (maxX - minX)) * 72;
  const toPctY = (val: number) =>
    maxY === minY ? 50 : 86 - ((val - minY) / (maxY - minY)) * 72;

  const fromClient = (clientX: number, clientY: number) => {
    const rect = boardRef.current?.getBoundingClientRect();
    if (!rect) return null;
    const rx = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
    const ry = Math.max(0, Math.min(1, (clientY - rect.top) / rect.height));
    const normX = Math.max(0, Math.min(1, (rx - 0.14) / 0.72));
    const normY = Math.max(0, Math.min(1, (0.86 - ry) / 0.72));
    const x = Math.round(minX + normX * (maxX - minX));
    const y = Math.round(minY + normY * (maxY - minY));
    return { x, y, px: rx * 100, py: ry * 100 };
  };

  // De-overlap pills cleanly based on viewport density
  const positions = useMemo(() => {
    const raw = points.map((p) => ({
      id: p.id,
      x: maxX === minX ? 50 : 14 + ((p.x - minX) / (maxX - minX)) * 72,
      y: maxY === minY ? 50 : 86 - ((p.y - minY) / (maxY - minY)) * 72,
    }));
    return layoutPoints(raw, phone ? 39 : 17, compact ? 13 : phone ? 12 : 8.5);
  }, [points, phone, compact, minX, maxX, minY, maxY]);

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-stretch gap-2">
        {/* Clean vertical Y-axis rail */}
        <div className="flex w-5 shrink-0 flex-col items-center justify-between py-4 text-[11px] font-medium text-text-3 select-none">
          <span className="font-mono">{maxY}</span>
          <span className="rotate-180 tracking-wider uppercase [writing-mode:vertical-rl]">
            {yAxis.label}
          </span>
          <span className="font-mono">{minY}</span>
        </div>

        {/* Plot canvas */}
        <div
          ref={boardRef}
          className={cx(
            "glass-tile relative w-full overflow-hidden rounded-[20px] select-none",
            compact ? "h-[290px] sm:h-[320px]" : "h-[380px] sm:h-[470px]",
          )}
        >
          {/* Quadrant highlights */}
          {quadrants.highlight === "topLeft" && (
            <div
              aria-hidden="true"
              className="pointer-events-none absolute top-0 left-0 h-1/2 w-1/2 bg-[radial-gradient(120%_120%_at_0%_0%,rgb(98_230_180/0.11),transparent_70%)]"
            />
          )}
          {quadrants.highlight === "topRight" && (
            <div
              aria-hidden="true"
              className="pointer-events-none absolute top-0 right-0 h-1/2 w-1/2 bg-[radial-gradient(120%_120%_at_100%_0%,rgb(255_111_74/0.14),transparent_70%)]"
            />
          )}

          {/* Crosshair hairlines */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-x-0 top-1/2 h-px bg-line-strong"
          />
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-y-0 left-1/2 w-px bg-line-strong"
          />

          {/* Subtle grid ticks for 5x5 */}
          {maxX - minX >= 4 && (
            <>
              {[25, 75].map((pct) => (
                <div
                  key={`gx-${pct}`}
                  aria-hidden="true"
                  style={{ left: `${pct}%` }}
                  className="pointer-events-none absolute inset-y-0 w-px bg-line/60"
                />
              ))}
              {[25, 75].map((pct) => (
                <div
                  key={`gy-${pct}`}
                  aria-hidden="true"
                  style={{ top: `${pct}%` }}
                  className="pointer-events-none absolute inset-x-0 h-px bg-line/60"
                />
              ))}
            </>
          )}

          {/* Quadrant corner labels */}
          <span className="pointer-events-none absolute top-2.5 left-3 text-[11px] font-medium text-text-3">
            {quadrants.topLeft}
          </span>
          <span className="pointer-events-none absolute top-2.5 right-3 text-right text-[11px] font-medium text-text-3">
            {quadrants.topRight}
          </span>
          <span className="pointer-events-none absolute bottom-2.5 left-3 text-[11px] font-medium text-text-3">
            {quadrants.bottomLeft}
          </span>
          <span className="pointer-events-none absolute right-3 bottom-2.5 text-right text-[11px] font-medium text-text-3">
            {quadrants.bottomRight}
          </span>

          {/* Points */}
          {points.map((point) => {
            const pos = positions.get(point.id) ?? {
              x: toPctX(point.x),
              y: toPctY(point.y),
            };
            const isDragging = dragging?.id === point.id;
            const left = isDragging ? dragging.px : pos.x;
            const top = isDragging ? dragging.py : pos.y;

            return (
              <button
                key={point.id}
                type="button"
                style={{ left: `${left}%`, top: `${top}%` }}
                title={
                  point.sublabel
                    ? `${point.label} — ${point.sublabel}`
                    : point.label
                }
                onPointerDown={(e) => {
                  if (!onMove) return;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  setDragging({
                    id: point.id,
                    px: left,
                    py: top,
                    moved: false,
                  });
                  watchEscape(e);
                }}
                onPointerMove={(e) => {
                  if (!dragging || dragging.id !== point.id || !onMove) return;
                  const next = fromClient(e.clientX, e.clientY);
                  if (!next) return;
                  setDragging({
                    id: point.id,
                    px: next.px,
                    py: next.py,
                    moved: true,
                  });
                }}
                onPointerUp={(e) => {
                  if (!dragging || dragging.id !== point.id) return;
                  const wasMoved = dragging.moved;
                  setDragging(null);
                  if (wasMoved && onMove) {
                    const next = fromClient(e.clientX, e.clientY);
                    if (next) onMove(point.id, next.x, next.y);
                  } else {
                    onSelect?.(point.id);
                  }
                }}
                onClick={() => {
                  if (!onMove) onSelect?.(point.id);
                }}
                className={cx(
                  "group absolute z-10 flex -translate-x-1/2 -translate-y-1/2 items-center gap-1.5 rounded-full px-2.5 py-1.5 text-left text-[12px] leading-none font-medium transition-[transform,filter,box-shadow] duration-150 outline-none focus-visible:outline-solid",
                  phone ? "max-w-[108px]" : "max-w-[162px]",
                  toneDot[point.tone],
                  onMove
                    ? "cursor-grab active:cursor-grabbing"
                    : "cursor-pointer",
                  point.strong && "ring-2 ring-white/25",
                  isDragging
                    ? "z-30 scale-110 brightness-125"
                    : "hover-fine:z-20 hover-fine:scale-105 hover-fine:brightness-115",
                )}
              >
                {point.badge && (
                  <span className="shrink-0 font-mono text-[11px] opacity-85">
                    {point.badge}
                  </span>
                )}
                <span className="truncate">{point.label}</span>
              </button>
            );
          })}
        </div>
      </div>

      {/* X-axis label */}
      <div className="flex items-center justify-between pl-7 text-[11.5px] font-medium text-text-3 select-none">
        <span>{xAxis.low}</span>
        <span className="tracking-wider uppercase">{xAxis.label}</span>
        <span>{xAxis.high}</span>
      </div>

      {legend && <div className="pl-0 sm:pl-7">{legend}</div>}
    </div>
  );
}
