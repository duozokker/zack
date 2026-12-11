import { type PlainKey, t } from "@zack/i18n";
import type { Side, Tier } from "../tasks/model";

const legacy = <K extends string>(keys: Record<K, PlainKey>) =>
  Object.fromEntries(
    Object.entries(keys).map(([k, key]) => [k, t("de", key as PlainKey)]),
  ) as Record<K, string>;

/**
 * One line for every word Zack made up, shown where the word appears (a
 * tooltip, a quiet line under a heading). Short enough to read in passing;
 * this is not a manual.
 */
export const termKey = {
  heute: "nav.todayHint",
  inbox: "nav.inboxHint",
  pinnwand: "nav.pinboardHint",
  backlog: "nav.backlogHint",
  projekte: "nav.projectsHint",
  alle: "nav.allHint",
  team: "nav.teamHint",
  wiki: "nav.wikiHint",
  verlauf: "nav.historyHint",
  zeit: "nav.timeHint",
  ideen: "nav.ideasHint",
  asse: "webShell.termAsse",
  agents: "nav.agentsHint",
  schluessel: "nav.keysHint",
  fokus: "webShell.termFocus",
  stand: "webShell.termStand",
  gewicht: "webShell.termWeight",
  entwurf: "webShell.termDraft",
  verlaengern: "webShell.termExtend",
  archiv: "webShell.termArchive",
} as const satisfies Record<string, PlainKey>;

/** The views of the Ideen page, one line each. */
export const ideaViewHintKey = {
  wand: "webShell.ideaViewWall",
  pipeline: "webShell.ideaViewPipeline",
  matrix: "webShell.ideaViewMatrix",
  experimente: "webShell.ideaViewExperiments",
  archiv: "webShell.ideaViewArchive",
  vorlagen: "webShell.ideaViewPlaybooks",
} as const satisfies Record<string, PlainKey>;

/** What each area of projects is for, next to every place it is chosen. */
export const tierHintKey: Record<Tier, PlainKey> = {
  firma: "webShell.tierHintCompany",
  produkt: "webShell.tierHintProducts",
  beratung: "webShell.tierHintConsulting",
};

export const sideHintKey: Record<Side, PlainKey> = {
  sales: "webShell.sideHintSales",
  produkt: "webShell.sideHintProduct",
};

/** Tooltip for each Asse tab: what that view shows. */
export const asseTabHintKey = {
  ueberblick: "webShell.asseTabOverview",
  produkte: "webShell.asseTabProducts",
  kontakte: "webShell.asseTabContacts",
  hebel: "webShell.asseTabLevers",
  erfolge: "webShell.asseTabWins",
} as const satisfies Record<string, PlainKey>;

/** Legacy German strings for areas not yet converted; use `*Key` + `useT()`. */
export const terms = legacy(termKey);
export const ideaViewHint = legacy(ideaViewHintKey);
export const tierHint: Record<Tier, string> = legacy(tierHintKey);
export const sideHint: Record<Side, string> = legacy(sideHintKey);
export const asseTabHint = legacy(asseTabHintKey);
