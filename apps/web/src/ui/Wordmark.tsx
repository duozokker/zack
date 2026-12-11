import { cx } from "./cx";

/**
 * The ZACK block letters, 7 × 7 with strokes two blocks thick. The step in
 * the Z is the "Zacke". `z` is the optical size for 32 px and below.
 */
export const glyphs = {
  Z: [
    "#######",
    "#######",
    "....###",
    "..###..",
    "###....",
    "#######",
    "#######",
  ],
  A: [
    "..###..",
    ".#####.",
    "##...##",
    "##...##",
    "#######",
    "##...##",
    "##...##",
  ],
  C: [
    ".######",
    "#######",
    "##.....",
    "##.....",
    "##.....",
    "#######",
    ".######",
  ],
  K: [
    "##...##",
    "##..##.",
    "##.##..",
    "####...",
    "##.##..",
    "##..##.",
    "##...##",
  ],
  z: ["#####", "...#.", "..#..", ".#...", "#####"],
} as const;

type Glyph = keyof typeof glyphs;

/** A small deterministic random source, so the blocks look the same everywhere. */
function random(seed: number) {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Block positions for a word, in units where one block is 1 wide. */
export function wordBlocks(word: string, gap = 0.14, kern = 1.2) {
  const pitch = 1 + gap;
  const next = random(11);
  const blocks: { x: number; y: number; light: number }[] = [];
  let x0 = 0;
  let rows = 0;
  for (const char of word) {
    const glyph = glyphs[char as Glyph];
    if (!glyph) continue;
    rows = glyph.length;
    glyph.forEach((row, r) => {
      [...row].forEach((cell, c) => {
        if (cell === "#")
          blocks.push({ x: x0 + c * pitch, y: r * pitch, light: next() });
      });
    });
    x0 += glyph[0].length * pitch + kern * pitch;
  }
  return {
    blocks,
    width: x0 - kern * pitch - gap,
    height: rows * pitch - gap,
  };
}

const full = wordBlocks("ZACK");
const single = wordBlocks("z", 0.1);

/**
 * The wordmark as vector blocks, for the sizes the interface uses (under
 * 8 px per block there is no bevel, so it stays sharp). Each block catches a
 * little more or less light, which reads as chrome without a texture. The
 * big textured version lives in docs/brand.
 */
export function Wordmark({
  height = 28,
  mark = false,
  className,
}: {
  height?: number;
  /** Only the Z, for tight places such as the collapsed rail. */
  mark?: boolean;
  className?: string;
}) {
  const shape = mark ? single : full;
  const id = mark ? "zk-z" : "zk-w";
  return (
    <svg
      role="img"
      aria-label="Zack"
      viewBox={`0 0 ${shape.width} ${shape.height}`}
      height={height}
      width={(height * shape.width) / shape.height}
      className={cx("shrink-0 overflow-visible", className)}
    >
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="0.25" y2="1">
          {/* The plain looks (looks.css) set it in the text colour. */}
          <stop offset="0" style={{ stopColor: "var(--wordmark-top, #fff)" }} />
          <stop
            offset="1"
            style={{ stopColor: "var(--wordmark-bottom, #b8c6e6)" }}
          />
        </linearGradient>
      </defs>
      <g
        fill={`url(#${id})`}
        style={{
          filter:
            "var(--wordmark-shadow, drop-shadow(0 1px 2px rgb(0 0 10 / 0.5)))",
        }}
      >
        {shape.blocks.map((block) => (
          <rect
            key={`${block.x}:${block.y}`}
            x={block.x}
            y={block.y}
            width="1"
            height="1"
            rx="0.16"
            opacity={0.72 + block.light * 0.28}
          />
        ))}
      </g>
    </svg>
  );
}
