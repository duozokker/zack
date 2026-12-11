import { type Language, t } from "@zack/i18n";

export const areaIds = [
  "time",
  "ideas",
  "asse",
  "wiki",
  "runner",
  "slack",
  "privat",
  "meetings",
  "hub",
  "profile",
  "keys",
] as const;
export const defaultAreaIds = ["wiki", "runner"] as const;
export const areaReviewAction = "review-areas";

export type Area = (typeof areaIds)[number];
export type AreaState = Record<Area, boolean>;

export const areaDefinitions = {
  time: {
    name: "Zeit",
    description: "Erfasst Arbeitszeit und bereitet die Abrechnung vor.",
    hides: "Timer, Stundenzettel, Berichte und Abrechnung werden ausgeblendet.",
  },
  ideas: {
    name: "Ideen",
    description: "Sammelt, bewertet und erprobt Ideen im Team.",
    hides:
      "Ideen, Abstimmungen, Experimente und Erinnerungen werden ausgeblendet.",
  },
  asse: {
    name: "Asse",
    description: "Zeigt, was die Firma aufgebaut hat.",
    hides: "Landkarte, Asse und Wins werden ausgeblendet.",
  },
  wiki: {
    name: "Wiki",
    description: "Hält das Wissen des Teams in gemeinsamen Dokumenten fest.",
    hides: "Dokumente, Wiki-Suche und Projektverweise werden ausgeblendet.",
  },
  runner: {
    name: "Agent-Ausführung",
    description: "Lässt verbundene Agenten Aufgaben automatisch übernehmen.",
    hides: "Ausführungen werden ausgeblendet und neue Starts gesperrt.",
  },
  slack: {
    name: "Slack",
    description: "Verbindet Slack mit Aufgaben, Inbox und dem Zack-Agenten.",
    hides:
      "Der Slack-Agent, Slack-Nachrichten und Zusammenfassungen pausieren.",
  },
  privat: {
    name: "Privat",
    description: "Hält persönliche Arbeit im eigenen Bereich.",
    hides: "Persönliche Ansichten werden ausgeblendet.",
  },
  meetings: {
    name: "Meetings",
    description: "Übernimmt Besprechungen und ihre Ergebnisse.",
    hides: "Automatische Übernahme und Besprechungsansichten pausieren.",
  },
  hub: {
    name: "Hub",
    description: "Verbindet externe Dienste mit Zack.",
    hides: "Verbundene Dienste stehen in Zack nicht zur Verfügung.",
  },
  keys: {
    name: "Schlüssel",
    description:
      "Verwaltet verschlüsselte technische Schlüssel und befristete Freigaben.",
    hides: "Schlüssel, Freigabeanfragen und Abrufe werden deaktiviert.",
  },
  profile: {
    name: "Profil und Bibliothek",
    description: "Teilt Arbeitspräferenzen und Vorlagen mit Agents.",
    hides: "Profile und Vorlagen werden ausgeblendet.",
  },
} satisfies Record<Area, { name: string; description: string; hides: string }>;

const areaKeys = {
  time: {
    name: "areas.timeName",
    description: "areas.timeDescription",
    hides: "areas.timeHides",
  },
  ideas: {
    name: "areas.ideasName",
    description: "areas.ideasDescription",
    hides: "areas.ideasHides",
  },
  asse: {
    name: "areas.asseName",
    description: "areas.asseDescription",
    hides: "areas.asseHides",
  },
  wiki: {
    name: "areas.wikiName",
    description: "areas.wikiDescription",
    hides: "areas.wikiHides",
  },
  runner: {
    name: "areas.runnerName",
    description: "areas.runnerDescription",
    hides: "areas.runnerHides",
  },
  slack: {
    name: "areas.slackName",
    description: "areas.slackDescription",
    hides: "areas.slackHides",
  },
  privat: {
    name: "areas.privatName",
    description: "areas.privatDescription",
    hides: "areas.privatHides",
  },
  meetings: {
    name: "areas.meetingsName",
    description: "areas.meetingsDescription",
    hides: "areas.meetingsHides",
  },
  hub: {
    name: "areas.hubName",
    description: "areas.hubDescription",
    hides: "areas.hubHides",
  },
  keys: {
    name: "areas.keysName",
    description: "areas.keysDescription",
    hides: "areas.keysHides",
  },
  profile: {
    name: "areas.profileName",
    description: "areas.profileDescription",
    hides: "areas.profileHides",
  },
} as const;

export function areaDefinition(area: Area, language: Language) {
  const keys = areaKeys[area];
  return {
    name: t(language, keys.name),
    description: t(language, keys.description),
    hides: t(language, keys.hides),
  };
}

export function disabledAreaMessage(area: Area, language: Language) {
  return t(language, "serverErrors.areaDisabledNamed", {
    area: t(language, areaKeys[area].name),
  });
}

// The namespace is the first segment, including for single-word operations.
export const operationNamespaces = {
  core: [
    "actor",
    "agent",
    "ai",
    "area",
    "comment",
    "connection",
    "session",
    "docs",
    "file",
    "history",
    "inbox",
    "invite",
    "language",
    "me",
    "person",
    "prime",
    "project",
    "request",
    "routine",
    "push",
    "search",
    "secret",
    "source",
    "suggestion",
    "sweep",
    "tag",
    "task",
    "timeline",
    "todo",
    "token",
  ],
  time: ["client", "time"],
  ideas: ["assumption", "evidence", "experiment", "idea", "playbook"],
  asse: ["asset", "link", "win"],
  wiki: ["doc"],
  runner: ["run", "worker"],
  slack: [],
  privat: ["privat", "private"],
  meetings: ["meeting"],
  hub: ["hub"],
  profile: ["library", "profile"],
  keys: ["key"],
} satisfies Record<"core" | Area, string[]>;

const byNamespace = new Map(
  Object.entries(operationNamespaces).flatMap(([area, entries]) =>
    entries.map((namespace) => [namespace, area as "core" | Area] as const),
  ),
);

export function namespaceArea(name: string) {
  return byNamespace.get(name.split(".", 1)[0]);
}

const places: Record<string, Area> = {
  "/zeit": "time",
  "/ideen": "ideas",
  "/asse": "asse",
  "/wiki": "wiki",
  "/schluessel": "keys",
};

export function placeArea(path: string) {
  return places[`/${path.split("/")[1]}`];
}

// Cross-area records that can appear in the core audit trail.
export const areaEntities = {
  time: [
    "client",
    "time_settings",
    "time_week",
    "time_entry",
    "time_preference",
    "time_runaway_alert",
    "time_favourite",
    "time_absence",
    "time_suggestion_dismissal",
  ],
  ideas: [
    "idea",
    "assumption",
    "experiment",
    "evidence",
    "playbook",
    "idea_vote",
    "idea_rating",
    "idea_round",
    "idea_round_vote",
    "idea_comment",
  ],
  asse: ["asset", "asset_metric", "portfolio_link", "win"],
  wiki: ["doc", "doc_pin", "doc_version"],
  runner: ["agent_run", "worker", "worker_delivery"],
  slack: [],
  privat: [],
  meetings: [
    "meeting",
    "meeting_proposal",
    "meeting_series",
    "meeting_connection",
    "meeting_setting",
    "meet_space",
  ],
  hub: [],
  profile: [],
  keys: [
    "key_bundle",
    "key_version",
    "key_group",
    "key_access",
    "key_lease",
    "ssh_registration",
  ],
} satisfies Record<Area, readonly string[]>;
