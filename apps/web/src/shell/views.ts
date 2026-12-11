/**
 * The views of the areas that have more than a person needs every day: the
 * ones shown as tabs and the ones behind the "Mehr Ansichten" menu. One list
 * per area, so the pages and a test that counts them read the same thing:
 * `ViewSwitcher` renders from `areaViews`.
 *
 * Budget: at most three tabs per area for a member, four for an owner; the
 * menu is not counted.
 */

/** A project's page: tasks and timeline; the graph is in the menu. */
export const projectTabs = ["aufgaben", "timeline"] as const;
export const projectMoreViews = ["graph"] as const;
export type ProjectView =
  | (typeof projectTabs)[number]
  | (typeof projectMoreViews)[number];

/** Alle: no tabs; every view sits in the one view menu, which names the open one. */
export const alleTabs = [] as const;
export const alleMoreViews = ["list", "board", "table", "graph"] as const;

/** Ideen: the wall and the archive; the rest is in the menu. */
export const ideaTabs = ["wand", "archiv"] as const;
export const ideaMoreViews = [
  "pipeline",
  "matrix",
  "experimente",
  "vorlagen",
] as const;

/** Asse: overview, contacts and proof; products and levers are in the menu. */
export const asseTabs = ["ueberblick", "kontakte", "erfolge"] as const;
export const asseMoreViews = ["produkte", "hebel"] as const;

/** Backlog: mine (default), everyone's, and the trash as its own place. */
export const backlogTabs = ["meine", "alle", "papierkorb"] as const;
export type BacklogTab = (typeof backlogTabs)[number];

/** Every area's views in one place; a budget test counts `tabs` per area. */
export const areaViews = {
  projekt: { tabs: projectTabs, more: projectMoreViews },
  alle: { tabs: alleTabs, more: alleMoreViews },
  ideen: { tabs: ideaTabs, more: ideaMoreViews },
  asse: { tabs: asseTabs, more: asseMoreViews },
} as const;
