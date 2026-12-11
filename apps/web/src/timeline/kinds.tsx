import type { OpOutput } from "@zack/core";
import type { ReactNode, SVGProps } from "react";
import type { PlainKey } from "../i18n";

export type TimelineEntry = OpOutput<"timeline.list">[number];
export type Kind = TimelineEntry["kind"];
export type Level = 1 | 2 | 3;

export const kinds: Kind[] = [
  "meeting",
  "call",
  "mail",
  "slack",
  "commit",
  "milestone",
  "decision",
  "note",
  "done",
];

export const kindLabel: Record<Kind, PlainKey> = {
  meeting: "webTimeline.meeting",
  call: "webTimeline.call",
  mail: "webTimeline.email",
  slack: "webTimeline.slack",
  commit: "webTimeline.commit",
  milestone: "webTimeline.milestone",
  decision: "webTimeline.decision",
  note: "webTimeline.note",
  done: "labels.statusDone",
};

/** The level a new entry of this kind usually has. */
export const defaultLevel: Record<Kind, Level> = {
  meeting: 2,
  call: 2,
  mail: 3,
  slack: 3,
  commit: 3,
  milestone: 1,
  decision: 1,
  note: 2,
  done: 3,
};

export const levelLabel: Record<Level, PlainKey> = {
  1: "webTimeline.milestones",
  2: "webTimeline.allesWichtige",
  3: "webTimeline.atomic",
};
/** Singular, for the level of one entry. */
export const levelName: Record<Level, PlainKey> = {
  1: "webTimeline.milestone",
  2: "webTimeline.important",
  3: "webTimeline.atomic",
};

const paths: Record<Kind, ReactNode> = {
  meeting: (
    <>
      <circle cx="5.6" cy="6" r="2" />
      <circle cx="10.8" cy="6.4" r="1.6" />
      <path d="M2 12.6c.4-2 1.8-3.1 3.6-3.1s3.2 1.1 3.6 3.1M9.8 9.6c1.6.1 2.8 1.1 3.2 2.9" />
    </>
  ),
  call: (
    <path d="M5.2 2.6 6.6 5.4 5.4 6.6a7.4 7.4 0 0 0 4 4l1.2-1.2 2.8 1.4-.5 2a1.4 1.4 0 0 1-1.5 1C7 13.4 2.6 9 2.2 4.6a1.4 1.4 0 0 1 1-1.5z" />
  ),
  mail: (
    <>
      <rect x="2.2" y="3.6" width="11.6" height="8.8" rx="1.4" />
      <path d="m2.8 4.6 5.2 4 5.2-4" />
    </>
  ),
  slack: <path d="M6 2.6 4.8 13.4M11.2 2.6 10 13.4M2.8 6h10.6M2.6 10h10.6" />,
  commit: (
    <>
      <circle cx="8" cy="8" r="2.4" />
      <path d="M1.8 8h3.8M10.4 8h3.8" />
    </>
  ),
  milestone: (
    <>
      <path d="M3.6 14V2.6" />
      <path d="M3.6 3h8.2l-1.8 2.8 1.8 2.8H3.6" />
    </>
  ),
  decision: <path d="M8 2.2 13.8 8 8 13.8 2.2 8z" />,
  note: (
    <>
      <path d="M3.4 2.6h9.2v10.8H3.4z" />
      <path d="M5.6 5.6h4.8M5.6 8h4.8M5.6 10.4h2.8" />
    </>
  ),
  done: <path d="m3.2 8.4 3 3 6.6-6.8" />,
};

/** One glyph per timeline kind, drawn like the rest of the icon set. */
export function KindIcon({
  kind,
  size = 14,
  ...props
}: SVGProps<SVGSVGElement> & { kind: Kind; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.4}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...props}
    >
      {paths[kind]}
    </svg>
  );
}
