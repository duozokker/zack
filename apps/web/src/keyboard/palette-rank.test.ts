import { describe, expect, it } from "vitest";
import {
  chooseSelectedId,
  quickAssignQuery,
  type RankableItem,
  scorePaletteItem,
} from "./palette-rank";

describe("scorePaletteItem", () => {
  it("ranks exact page name 'Team' first and never matches Transcript import", () => {
    const items: RankableItem[] = [
      {
        id: "action:transcript",
        label: "Transkript hier ablegen",
        keywords: ["meeting", "treffen", "protokoll", "datei", "audio"],
        category: "action",
      },
      {
        id: "task:39",
        label: "Team-Offsite im Frühjahr planen",
        category: "result",
        serverMatched: true,
      },
      {
        id: "task:40",
        label: "Video-Tutorial für das Pilotteam",
        category: "result",
        serverMatched: true,
      },
      {
        id: "dest:/team",
        label: "Team",
        keywords: ["leute", "personen", "kollegen"],
        category: "destination",
      },
    ];

    const ranked = items
      .map((item) => ({ item, score: scorePaletteItem(item, "Team") }))
      .filter((entry) => entry.score > 0)
      .sort((a, b) => b.score - a.score);

    expect(ranked[0].item.id).toBe("dest:/team");
    expect(ranked.some((r) => r.item.id === "action:transcript")).toBe(false);
  });

  it("puts a person before a month when the name starts like one", () => {
    const person: RankableItem = {
      id: "person:janne",
      label: "Janne Weber",
      keywords: ["janne", "@janne"],
      category: "person",
    };
    const january: RankableItem = {
      id: "history:2026-01-01:2026-01-31",
      label: "Verlauf: Januar",
      keywords: ["Jan", "verlauf"],
      category: "history-range",
    };
    expect(scorePaletteItem(person, "Jan")).toBeGreaterThan(
      scorePaletteItem(january, "Jan"),
    );
  });

  it("finds Papierkorb by name or English alias", () => {
    const trash: RankableItem = {
      id: "dest:papierkorb",
      label: "Papierkorb",
      keywords: [
        "trash",
        "gelöscht",
        "weggeworfen",
        "müll",
        "wiederherstellen",
      ],
      category: "destination",
    };
    expect(scorePaletteItem(trash, "Papierkorb")).toBe(1000);
    expect(scorePaletteItem(trash, "trash")).toBeGreaterThan(800);
    expect(scorePaletteItem(trash, "muell")).toBeGreaterThan(800);
  });

  it("ranks a matching person ahead of a task merely mentioning their name", () => {
    const mara: RankableItem = {
      id: "person:mara",
      label: "Mara Lindqvist",
      keywords: ["mara", "@mara"],
      category: "person",
    };
    const task: RankableItem = {
      id: "task:15",
      label: "Feedback zum Bewerbungsgespräch Frontend an Mara schicken",
      category: "result",
      serverMatched: true,
    };
    expect(scorePaletteItem(mara, "Mara")).toBeGreaterThan(
      scorePaletteItem(task, "Mara"),
    );
  });
});

describe("chooseSelectedId", () => {
  it("never steals selection when async search hits arrive for the same query", () => {
    // User typed "Team": sync match selects dest:/team immediately.
    const initial = chooseSelectedId({
      visibleIds: ["dest:/team"],
      currentId: null,
      queryChanged: true,
      userMoved: false,
    });
    expect(initial).toBe("dest:/team");

    // Async results arrive (even if something else appeared in the list): selection stays locked!
    const afterAsync = chooseSelectedId({
      visibleIds: ["dest:/team", "task:39", "task:40"],
      currentId: initial,
      queryChanged: false,
      userMoved: false,
    });
    expect(afterAsync).toBe("dest:/team");

    // Even if user arrowed down to task:39 and more async results arrive: stays on task:39!
    const afterArrow = chooseSelectedId({
      visibleIds: ["dest:/team", "task:39", "task:40", "idea:7"],
      currentId: "task:39",
      queryChanged: false,
      userMoved: true,
    });
    expect(afterArrow).toBe("task:39");
  });

  it("selects the first arriving async hit when sync list was empty", () => {
    const syncEmpty = chooseSelectedId({
      visibleIds: [],
      currentId: "dest:/team",
      queryChanged: true,
      userMoved: false,
    });
    expect(syncEmpty).toBeNull();

    const asyncArrived = chooseSelectedId({
      visibleIds: ["task:12", "task:18"],
      currentId: syncEmpty,
      queryChanged: false,
      userMoved: false,
    });
    expect(asyncArrived).toBe("task:12");
  });
});

describe("quickAssignQuery", () => {
  it("requires whitespace after word prefixes while keeping @ as a sigil", () => {
    expect(quickAssignQuery("Tom")).toBe("tom");
    expect(quickAssignQuery("Forrest")).toBe("forrest");
    expect(quickAssignQuery("Anna")).toBe("anna");
    expect(quickAssignQuery("to Toni")).toBe("toni");
    expect(quickAssignQuery("for Toni")).toBe("toni");
    expect(quickAssignQuery("assign to Toni")).toBe("toni");
    expect(quickAssignQuery("an Toni")).toBe("toni");
    expect(quickAssignQuery("für Toni")).toBe("toni");
    expect(quickAssignQuery("zuweisen an Toni")).toBe("toni");
    expect(quickAssignQuery("@toni")).toBe("toni");
    expect(quickAssignQuery("@ toni")).toBe("toni");
  });
});
