import type { ComponentType } from "react";
import type { PlainKey } from "../i18n";
import type { ShortcutId } from "../keyboard/shortcuts";
import type { FileRoutesByTo } from "../routeTree.gen";
import {
  IconAll,
  IconAsse,
  IconBacklog,
  IconBulb,
  IconClock,
  IconFolder,
  IconHistory,
  IconInbox,
  IconKey,
  IconPin,
  IconSpark,
  IconTeam,
  IconToday,
  IconWiki,
} from "../ui/icons";

export type NavItem = {
  to: keyof FileRoutesByTo;
  /** A message key: the rail, the palette and the phone's sheet translate it. */
  label: PlainKey;
  icon: ComponentType<{ size?: number; className?: string }>;
  shortcut?: ShortcutId;
  /** One line for the tooltip: what this place is for. */
  hint?: PlainKey;
  /** The project tree hangs under this entry in the rail. */
  tree?: true;
};

export type NavGroup = { label?: PlainKey; items: NavItem[] };

/**
 * Every destination, grouped and ordered by how often people need it. The
 * rail, the phone's "Mehr" sheet, the palette and the `g` shortcuts read this.
 * A new destination is one line in its group (and its key in
 * `keyboard/shortcuts.ts`).
 */
// biome-ignore format: one destination per line keeps additions to one line
export const navGroups: NavGroup[] = [
  {
    items: [
      { to: "/", label: "nav.today", icon: IconToday, shortcut: "nav.heute", hint: "nav.todayHint" },
      { to: "/inbox", label: "nav.inbox", icon: IconInbox, shortcut: "nav.inbox", hint: "nav.inboxHint" },
      { to: "/pinnwand", label: "nav.pinboard", icon: IconPin, shortcut: "nav.pinnwand", hint: "nav.pinboardHint" },
      { to: "/backlog", label: "nav.backlog", icon: IconBacklog, shortcut: "nav.backlog", hint: "nav.backlogHint" },
      { to: "/zeit", label: "nav.time", icon: IconClock, shortcut: "nav.zeit", hint: "nav.timeHint" },
    ],
  },
  {
    label: "nav.groupOverview",
    items: [
      { to: "/projekte", label: "nav.projects", icon: IconFolder, shortcut: "nav.projekte", hint: "nav.projectsHint", tree: true },
      { to: "/ideen", label: "nav.ideas", icon: IconBulb, shortcut: "nav.ideen", hint: "nav.ideasHint" },
      { to: "/asse", label: "nav.aces", icon: IconAsse, shortcut: "nav.asse" },
      { to: "/alle", label: "nav.all", icon: IconAll, shortcut: "nav.alle", hint: "nav.allHint" },
      { to: "/team", label: "nav.team", icon: IconTeam, shortcut: "nav.team", hint: "nav.teamHint" },
    ],
  },
  {
    label: "nav.groupKnowledge",
    items: [
      { to: "/wiki", label: "nav.wiki", icon: IconWiki, shortcut: "nav.wiki", hint: "nav.wikiHint" },
      { to: "/verlauf", label: "nav.history", icon: IconHistory, shortcut: "nav.verlauf", hint: "nav.historyHint" },
      { to: "/agents", label: "nav.agents", icon: IconSpark, shortcut: "nav.agents", hint: "nav.agentsHint" },
      { to: "/schluessel", label: "nav.keys", icon: IconKey, hint: "nav.keysHint" },
    ],
  },
];
export const allNav = navGroups.flatMap((group) => group.items);
