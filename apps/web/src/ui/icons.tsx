import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement> & { size?: number };

function Icon({ size = 16, children, ...props }: IconProps) {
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
      {children}
    </svg>
  );
}

export const IconToday = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="8" cy="8" r="2.6" />
    <path d="M8 1.8v1.4M8 12.8v1.4M1.8 8h1.4M12.8 8h1.4M3.6 3.6l1 1M11.4 11.4l1 1M3.6 12.4l1-1M11.4 4.6l1-1" />
  </Icon>
);
export const IconInbox = (p: IconProps) => (
  <Icon {...p}>
    <path d="M2.2 9.2 3.8 3.6A1.2 1.2 0 0 1 5 2.8h6a1.2 1.2 0 0 1 1.2.8l1.6 5.6v3a1.2 1.2 0 0 1-1.2 1.2H3.4a1.2 1.2 0 0 1-1.2-1.2z" />
    <path d="M2.4 9.2h3.1l.9 1.6h3.2l.9-1.6h3.1" />
  </Icon>
);
export const IconBacklog = (p: IconProps) => (
  <Icon {...p}>
    <path d="m8 2.2 5.6 2.9L8 8 2.4 5.1z" />
    <path d="m2.4 8 5.6 2.9L13.6 8M2.4 10.9 8 13.8l5.6-2.9" />
  </Icon>
);
export const IconAll = (p: IconProps) => (
  <Icon {...p}>
    <path d="M5.6 4h8M5.6 8h8M5.6 12h8" />
    <circle cx="2.6" cy="4" r=".6" fill="currentColor" />
    <circle cx="2.6" cy="8" r=".6" fill="currentColor" />
    <circle cx="2.6" cy="12" r=".6" fill="currentColor" />
  </Icon>
);
export const IconTeam = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="6" cy="5.4" r="2.3" />
    <path d="M1.8 13.4c.4-2.3 2.1-3.6 4.2-3.6s3.8 1.3 4.2 3.6" />
    <path d="M10.6 3.4a2.1 2.1 0 0 1 0 4.1M11.8 9.9c1.3.4 2.2 1.6 2.4 3.3" />
  </Icon>
);
export const IconWiki = (p: IconProps) => (
  <Icon {...p}>
    <path d="M3 2.6h6.8a1.6 1.6 0 0 1 1.6 1.6v9.2H4.6A1.6 1.6 0 0 1 3 11.8z" />
    <path d="M3 11.8a1.6 1.6 0 0 1 1.6-1.6h6.8M13 4.4v9" />
  </Icon>
);
export const IconHistory = (p: IconProps) => (
  <Icon {...p}>
    <path d="M2.4 8a5.6 5.6 0 1 0 1.7-4" />
    <path d="M2.2 2.4v2.4h2.4M8 5v3.2l2 1.3" />
  </Icon>
);
export const IconAsse = (p: IconProps) => (
  <Icon {...p}>
    <rect
      x="4.25"
      y="2.25"
      width="8.5"
      height="11.5"
      rx="1.75"
      transform="rotate(12 8.5 8)"
    />
    <path d="M2.6 4.7 1.8 12a1.5 1.5 0 0 0 1.3 1.7M8.6 5.3l1.5 2.9-2 2.4-1.5-2.9z" />
  </Icon>
);

export const IconSpark = (p: IconProps) => (
  <Icon {...p} strokeWidth={0} fill="currentColor">
    <path d="M8 1.2c.3 2.9 1 4.4 1.9 5.2.9.8 2.4 1.3 4.9 1.6-2.5.3-4 .8-4.9 1.6-.9.8-1.6 2.3-1.9 5.2-.3-2.9-1-4.4-1.9-5.2C5.2 8.8 3.7 8.3 1.2 8c2.5-.3 4-.8 4.9-1.6C7 5.6 7.7 4.1 8 1.2Z" />
  </Icon>
);
export const IconFolder = (p: IconProps) => (
  <Icon {...p}>
    <path d="M2.2 4.4a1.2 1.2 0 0 1 1.2-1.2h2.8l1.4 1.5h5a1.2 1.2 0 0 1 1.2 1.2v6a1.2 1.2 0 0 1-1.2 1.2H3.4a1.2 1.2 0 0 1-1.2-1.2z" />
  </Icon>
);
export const IconPlus = (p: IconProps) => (
  <Icon {...p}>
    <path d="M8 3v10M3 8h10" />
  </Icon>
);
export const IconSearch = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="7" cy="7" r="4.4" />
    <path d="m10.4 10.4 3.2 3.2" />
  </Icon>
);
export const IconCheck = (p: IconProps) => (
  <Icon {...p}>
    <path d="m3.4 8.4 3 3 6.2-6.6" />
  </Icon>
);
export const IconClose = (p: IconProps) => (
  <Icon {...p}>
    <path d="m4 4 8 8M12 4l-8 8" />
  </Icon>
);
export const IconChevron = (p: IconProps) => (
  <Icon {...p}>
    <path d="m6 4 4 4-4 4" />
  </Icon>
);
export const IconLink = (p: IconProps) => (
  <Icon {...p}>
    <path d="M6.8 9.2a2.6 2.6 0 0 0 3.7 0l2-2a2.6 2.6 0 0 0-3.7-3.7l-.6.6" />
    <path d="M9.2 6.8a2.6 2.6 0 0 0-3.7 0l-2 2a2.6 2.6 0 0 0 3.7 3.7l.6-.6" />
  </Icon>
);
export const IconBlock = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="8" cy="8" r="5.6" />
    <path d="m4 12 8-8" />
  </Icon>
);
export const IconMore = (p: IconProps) => (
  <Icon {...p} strokeWidth={0} fill="currentColor">
    <circle cx="3.6" cy="8" r="1.1" />
    <circle cx="8" cy="8" r="1.1" />
    <circle cx="12.4" cy="8" r="1.1" />
  </Icon>
);
export const IconSidebar = (p: IconProps) => (
  <Icon {...p}>
    <rect x="2" y="2.8" width="12" height="10.4" rx="2" />
    <path d="M6.2 2.8v10.4" />
  </Icon>
);
export const IconUndo = (p: IconProps) => (
  <Icon {...p}>
    <path d="M5.4 3.4 2.6 6.2 5.4 9" />
    <path d="M2.8 6.2h6.6a3.8 3.8 0 0 1 0 7.6H7" />
  </Icon>
);
export const IconCalendar = (p: IconProps) => (
  <Icon {...p}>
    <rect x="2.4" y="3.2" width="11.2" height="10.4" rx="2" />
    <path d="M2.4 6.6h11.2M5.4 1.8v2.6M10.6 1.8v2.6" />
  </Icon>
);
export const IconUser = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="8" cy="5.6" r="2.6" />
    <path d="M3 13.6c.5-2.6 2.5-4 5-4s4.5 1.4 5 4" />
  </Icon>
);
export const IconFlag = (p: IconProps) => (
  <Icon {...p}>
    <path d="M3.4 14V2.6M3.4 3h8.2l-1.8 3 1.8 3H3.4" />
  </Icon>
);
export const IconTrash = (p: IconProps) => (
  <Icon {...p}>
    <path d="M2.8 4.4h10.4M6.4 4.4V3a.8.8 0 0 1 .8-.8h1.6a.8.8 0 0 1 .8.8v1.4M4 4.4l.6 8.4a1.2 1.2 0 0 0 1.2 1.1h4.4a1.2 1.2 0 0 0 1.2-1.1l.6-8.4" />
  </Icon>
);
export const IconPlay = (p: IconProps) => (
  <Icon {...p}>
    <path d="M5 3.4v9.2L12.4 8z" />
  </Icon>
);
export const IconPause = (p: IconProps) => (
  <Icon {...p}>
    <path d="M5.6 3.6v8.8M10.4 3.6v8.8" />
  </Icon>
);
export const IconComment = (p: IconProps) => (
  <Icon {...p}>
    <path d="M2.6 4a1.4 1.4 0 0 1 1.4-1.4h8A1.4 1.4 0 0 1 13.4 4v5.6A1.4 1.4 0 0 1 12 11H6.4l-3 2.4V11H4" />
  </Icon>
);
export const IconLogout = (p: IconProps) => (
  <Icon {...p}>
    <path d="M6.4 13.4H4a1.4 1.4 0 0 1-1.4-1.4V4A1.4 1.4 0 0 1 4 2.6h2.4M10.4 11l3-3-3-3M13.2 8H6.4" />
  </Icon>
);
export const IconKeyboard = (p: IconProps) => (
  <Icon {...p}>
    <rect x="1.8" y="3.8" width="12.4" height="8.4" rx="1.6" />
    <path d="M4.4 6.4h.01M6.8 6.4h.01M9.2 6.4h.01M11.6 6.4h.01M5 9.6h6" />
  </Icon>
);
export const IconCopy = (p: IconProps) => (
  <Icon {...p}>
    <rect x="5.4" y="5.4" width="8" height="8" rx="1.6" />
    <path d="M10.6 5.4V4a1.4 1.4 0 0 0-1.4-1.4H4A1.4 1.4 0 0 0 2.6 4v5.2A1.4 1.4 0 0 0 4 10.6h1.4" />
  </Icon>
);
export const IconTranscript = (p: IconProps) => (
  <Icon {...p}>
    <path d="M9.4 2.6H4.6A1.4 1.4 0 0 0 3.2 4v8a1.4 1.4 0 0 0 1.4 1.4h6.8a1.4 1.4 0 0 0 1.4-1.4V5.8z" />
    <path d="M9.2 2.8v3.2h3.2M5.8 8.4h4.4M5.8 10.8h2.8" />
  </Icon>
);
export const IconSettings = (p: IconProps) => (
  <Icon {...p}>
    <path d="M2.6 4.6h6.6M12.2 4.6h1.2M2.6 11.4h1.2M6.8 11.4h6.6" />
    <circle cx="10.7" cy="4.6" r="1.5" />
    <circle cx="5.3" cy="11.4" r="1.5" />
  </Icon>
);
export const IconKey = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="5.4" cy="10.6" r="2.8" />
    <path d="M7.4 8.6l5.4-5.4M10.8 5.2l1.6 1.6M9.2 6.8l1.2 1.2" />
  </Icon>
);

/** Weight glyph: three bars, filled up to the weight (easy 1, hard 2, big 3). */
export function WeightGlyph({
  weight,
  className,
}: {
  weight: "easy" | "hard" | "big";
  className?: string;
}) {
  const level = weight === "big" ? 3 : weight === "hard" ? 2 : 1;
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 14 14"
      aria-hidden="true"
      className={className}
    >
      {[0, 1, 2].map((i) => (
        <rect
          key={i}
          x={2 + i * 4}
          y={9 - i * 3}
          width="2.2"
          height={3 + i * 3}
          rx="1.1"
          fill="currentColor"
          opacity={i < level ? 1 : 0.22}
        />
      ))}
    </svg>
  );
}

export const IconMic = (p: IconProps) => (
  <Icon {...p}>
    <rect x="5.8" y="2" width="4.4" height="7.8" rx="2.2" />
    <path d="M3.5 7.7a4.5 4.5 0 0 0 9 0M8 12.2v2M6 14.2h4" />
  </Icon>
);

export const IconPin = (p: IconProps) => (
  <Icon {...p}>
    <path d="m8 2 6 6-2 1-2 3-6-6 3-2zM7 9l-4 4" />
  </Icon>
);
export const IconClock = (p: IconProps) => (
  <Icon {...p}>
    <circle cx="8" cy="8" r="5.7" />
    <path d="M8 5v3l2 1.4" />
  </Icon>
);
export const IconForward = (p: IconProps) => (
  <Icon {...p}>
    <path d="M9.2 3.6 13.4 8l-4.2 4.4" />
    <path d="M13.2 8H6.4a3.8 3.8 0 0 0-3.8 3.8v.6" />
  </Icon>
);
export const IconArrowUp = (p: IconProps) => (
  <Icon {...p}>
    <path d="M8 12.8V3.6M4 7.4l4-4 4 4" />
  </Icon>
);
export const IconDownload = (p: IconProps) => (
  <Icon {...p}>
    <path d="M8 2.6v7.6M4.6 6.9 8 10.3l3.4-3.4M3 13.2h10" />
  </Icon>
);
export const IconBulb = (p: IconProps) => (
  <Icon {...p}>
    <path d="M5.6 11.4c0-1.1-.6-1.8-1.3-2.6a4.4 4.4 0 1 1 7.4 0c-.7.8-1.3 1.5-1.3 2.6" />
    <path d="M6 13.6h4M6.6 11.4h2.8" />
  </Icon>
);
export const IconArchive = (p: IconProps) => (
  <Icon {...p}>
    <rect x="2" y="2.8" width="12" height="3.2" rx="0.9" />
    <path d="M3.2 6v6a1.2 1.2 0 0 0 1.2 1.2h7.2a1.2 1.2 0 0 0 1.2-1.2V6M6.4 8.6h3.2" />
  </Icon>
);
export const IconPencil = (p: IconProps) => (
  <Icon {...p}>
    <path d="M10.6 2.8a1.5 1.5 0 0 1 2.1 2.1L5.4 12.2l-2.8.7.7-2.8z" />
    <path d="m9.6 3.8 2.1 2.1" />
  </Icon>
);
