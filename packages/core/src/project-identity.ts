/**
 * How a project gets its identifier and its colour. Pure, so the web client,
 * the desktop app's reference and the server derive the same values.
 */

/**
 * The bead family (docs/DESIGN.md): light, slightly cool hues that read on
 * smoked glass and never collide with the state colours (Strom is reserved for
 * work in progress, Glut and Bernstein for urgency and blockers). Silver is
 * the quietest bead and comes last.
 */
export const projectColors = [
  "#a78bfa", // violet
  "#5fd4f5", // cyan
  "#ff8fb1", // pink
  "#c8e870", // lime
  "#8fa8ff", // periwinkle
  "#62e6b4", // mint
  "#f0d9a8", // sand
  "#e58cf0", // orchid
  "#dfe6f5", // silver
] as const;

/**
 * The colour for a new top-level project: the first bead no other active
 * top-level project wears, else the least used one. Beads in `avoid` (say,
 * the neighbours in the rail) are skipped while another bead is left.
 */
export function pickProjectColor(
  used: readonly (string | null)[],
  avoid: readonly string[] = [],
) {
  const counts = new Map<string, number>(projectColors.map((c) => [c, 0]));
  for (const color of used) {
    const key = color?.toLowerCase();
    if (key && counts.has(key)) counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  const skip = new Set(avoid.map((c) => c.toLowerCase()));
  const open = projectColors.filter((c) => !skip.has(c));
  const pool = open.length ? open : projectColors;
  let best: string = pool[0];
  for (const color of pool)
    if ((counts.get(color) ?? 0) < (counts.get(best) ?? 0)) best = color;
  return best;
}

/** A slug from a German name: "Töpferei & Bühne" → "toepferei-buehne". */
export function slugify(name: string) {
  return (
    name
      .toLowerCase()
      .replace(/ä/g, "ae")
      .replace(/ö/g, "oe")
      .replace(/ü/g, "ue")
      .replace(/ß/g, "ss")
      .normalize("NFKD")
      .replace(/[̀-ͯ]/g, "")
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 60)
      .replace(/-+$/, "") || "projekt"
  );
}

/** The first of `base`, `base-2`, `base-3` … that is not taken. */
export function freeSlug(base: string, taken: ReadonlySet<string>) {
  let slug = base;
  for (let n = 2; taken.has(slug); n++) slug = `${base}-${n}`;
  return slug;
}

/** Two names mean the same project when they differ only in case and spacing. */
/** A project name for comparison: case and spacing do not count. */
export function projectNameKey(name: string) {
  return name.toLowerCase().replace(/\s+/g, " ").trim();
}

export function sameProjectName(a: string, b: string) {
  return projectNameKey(a) === projectNameKey(b);
}
