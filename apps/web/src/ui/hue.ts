import { pickProjectColor, projectColors } from "@zack/core/project-identity";

/**
 * Every project has a bead. The server gives a new top-level project a
 * colour no other active one wears (`@zack/core/project-identity`); people
 * can change it in the project's settings. Projects from before that have no
 * colour and get the next free bead in list order. A subproject wears a
 * lighter or deeper shade of its parent's hue: one family, not one colour.
 */
export { projectColors };

const shades = [
  "color-mix(in oklab, {h} 62%, #fff)",
  "color-mix(in oklab, {h} 72%, #04050b)",
  "color-mix(in oklab, {h} 40%, #fff)",
  "color-mix(in oklab, {h} 55%, #04050b)",
] as const;

/** The shade of `parentHue` for the `index`-th subproject. */
export function familyHue(parentHue: string, index: number) {
  return (shades[index % shades.length] ?? shades[0]).replace("{h}", parentHue);
}

type Hued = {
  id: string;
  color?: string | null;
  parentId?: string | null;
  tier?: string;
};

const railOrder = ["firma", "produkt", "beratung"];

/**
 * The hue of every project in `list` (active projects in display order), by
 * id. One rule, used wherever a project shows its bead:
 *
 * - A colour someone chose (or the server assigned) always wins.
 * - A top-level project without one (made by the time import, or from before
 *   colours) gets a bead in rail order: areas in rail order, projects in list
 *   order. It takes the least used bead that differs from the project above
 *   it and from a chosen colour just below it; ties go to palette order.
 *   Same list, same colours, on every screen and device.
 * - A subproject without one wears a shade of its parent's hue.
 */
export function projectHues(list: Hued[]) {
  const hues = new Map<string, string>();
  const ids = new Set(list.map((p) => p.id));
  const roots = list
    .filter((p) => !p.parentId || !ids.has(p.parentId))
    .map((p, index) => ({ p, index }))
    .sort(
      (a, b) => railRank(a.p.tier) - railRank(b.p.tier) || a.index - b.index,
    )
    .map(({ p }) => p);
  const used = roots.flatMap((p) => (p.color ? [p.color] : []));
  roots.forEach((project, i) => {
    if (project.color) {
      hues.set(project.id, project.color);
      return;
    }
    const avoid = [
      i > 0 ? hues.get(roots[i - 1].id) : undefined,
      roots[i + 1]?.color ?? undefined,
    ].flatMap((c) => (c ? [c.toLowerCase()] : []));
    const hue = pickProjectColor(used, avoid);
    used.push(hue);
    hues.set(project.id, hue);
  });
  const siblings = new Map<string, number>();
  for (const project of list) {
    if (hues.has(project.id) || !project.parentId) continue;
    const index = siblings.get(project.parentId) ?? 0;
    siblings.set(project.parentId, index + 1);
    const parent = hues.get(project.parentId);
    hues.set(
      project.id,
      project.color ?? (parent ? familyHue(parent, index) : projectColors[0]),
    );
  }
  return hues;
}

function railRank(tier?: string) {
  const rank = tier ? railOrder.indexOf(tier) : -1;
  return rank === -1 ? railOrder.length : rank;
}
