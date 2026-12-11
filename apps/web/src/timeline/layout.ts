import { DAY, toDate } from "../projects/time";
import type { Level } from "./kinds";

export type Positioned = { id: string; at: string; level: number };

/** Height of the "Heute" marker at the top. */
export const NOW_HEIGHT = 28;
/** Row height per level: milestones breathe, atomic entries are dense. */
export const rowHeight = (level: number) =>
  level <= 1 ? 44 : level === 2 ? 40 : 32;
/** A pause at least this long is drawn as a labelled empty stretch. */
export const SILENCE_DAYS = 21;
const SILENCE_MIN_PX = 76;
const HIDDEN_MIN_PX = 44;

/**
 * Pixels per log-day: elapsed time is drawn as distance, compressed with
 * ln(1 + days) so a year does not take a screen per day. Zooming in also
 * stretches time a little, so the three levels feel like one continuous zoom.
 */
const stretch: Record<Level, number> = { 1: 28, 2: 32, 3: 36 };

export type Gap = {
  key: string;
  y: number;
  height: number;
  /** Longest stretch without any entry inside this gap, in days. */
  silence: number;
  /** Entries inside this gap that the current zoom hides. */
  hidden: number;
  /** The stretch between today and the newest entry: how stale it is. */
  leading: boolean;
};

export type Layout = {
  /** Target y per entry id; hidden entries sit at their gap's centre. */
  y: Map<string, number>;
  visible: Set<string>;
  gaps: Gap[];
  height: number;
};

const days = (newer: number, older: number) =>
  Math.max(0, (newer - older) / DAY);

/**
 * Places entries (newest first) on a vertical axis for a zoom level.
 * `extra` adds height below an entry (the expanded one).
 */
export function layoutTimeline(
  entries: Positioned[],
  zoom: Level,
  now: Date,
  extra: Map<string, number>,
): Layout {
  const y = new Map<string, number>();
  const visible = new Set<string>();
  const gaps: Gap[] = [];
  const times = entries.map((e) => toDate(e.at).getTime());
  let cursor = NOW_HEIGHT;
  let newer = now.getTime();
  let pending: number[] = [];

  const closeGap = (key: string, olderTime: number, trailing = false) => {
    let silence = 0;
    let last = newer;
    for (const index of pending) {
      silence = Math.max(silence, days(last, times[index]));
      last = times[index];
    }
    silence = Math.max(silence, days(last, olderTime));
    let height = stretch[zoom] * Math.log1p(days(newer, olderTime));
    if (pending.length) height = Math.max(height, HIDDEN_MIN_PX);
    if (silence >= SILENCE_DAYS) height = Math.max(height, SILENCE_MIN_PX);
    if (trailing) height = Math.max(height, 56);
    const middle = cursor + height / 2;
    for (const index of pending) {
      const entry = entries[index];
      y.set(entry.id, middle - rowHeight(entry.level) / 2);
    }
    gaps.push({
      key,
      y: cursor,
      height,
      silence,
      hidden: pending.length,
      leading: gaps.length === 0,
    });
    cursor += height;
    pending = [];
  };

  entries.forEach((entry, index) => {
    if (entry.level > zoom) {
      pending.push(index);
      return;
    }
    closeGap(`gap-${entry.id}`, times[index]);
    visible.add(entry.id);
    y.set(entry.id, cursor);
    cursor += rowHeight(entry.level) + (extra.get(entry.id) ?? 0);
    newer = times[index];
  });
  if (pending.length) {
    const oldest = times[pending[pending.length - 1]];
    closeGap("gap-end", oldest, true);
  }
  return { y, visible, gaps, height: cursor + 24 };
}
