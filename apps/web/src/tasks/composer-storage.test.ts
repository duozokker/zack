import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { primaryComposerFields } from "./Composer";
import {
  beginSend,
  charCount,
  endSend,
  LONG_TITLE,
  lengthProblem,
  loadComposerDraft,
  onSent,
  saveComposerDraft,
  splitPastedText,
} from "./composer-storage";

describe("splitPastedText", () => {
  it("splits multi-line clipboard content into line 1 title and remaining details", () => {
    const pasted =
      "Kunden-Feedback aus Call\n1. Export zu langsam\n2. PDF-Vorschau fehlt\nhttps://example.com/call";
    const result = splitPastedText(pasted, "", 0, 0, "");
    expect(result).toEqual({
      title: "Kunden-Feedback aus Call",
      body: "1. Export zu langsam\n2. PDF-Vorschau fehlt\nhttps://example.com/call",
      split: true,
      caret: "Kunden-Feedback aus Call".length,
    });
  });

  it("ignores leading blank lines and appends to existing details", () => {
    const result = splitPastedText(
      "\n\nErste Zeile\n\nZweiter Absatz",
      "",
      0,
      0,
      "Vorhandene Notiz",
    );
    expect(result).toEqual({
      title: "Erste Zeile",
      body: "Vorhandene Notiz\n\nZweiter Absatz",
      split: true,
      caret: "Erste Zeile".length,
    });
  });

  it("splits a single long paragraph at the first sentence when pasted into an empty title", () => {
    const pasted =
      "Export für Brennpläne beschleunigen. Die PDF-Vorschau dauert aktuell über vier Sekunden und blockiert den Tab beim Scrollen durch größere Dokumente.";
    expect(charCount(pasted)).toBeGreaterThan(LONG_TITLE);
    const result = splitPastedText(pasted, "", 0, 0, "");
    expect(result?.split).toBe(true);
    expect(result?.title).toBe("Export für Brennpläne beschleunigen.");
    expect(result?.body).toContain("Die PDF-Vorschau dauert aktuell");
  });

  it("returns null for ordinary single-line paste within limit", () => {
    expect(splitPastedText("Kurzer Titel", "", 0, 0, "")).toBeNull();
  });
});

describe("lengthProblem", () => {
  const title = Array(25).fill("Rückruf").join(" ");
  const body = "Ablauf".repeat(250);

  it("sends a person's long title and details whole, as the server takes them", () => {
    expect([charCount(title), charCount(body)]).toEqual([199, 1500]);
    expect(lengthProblem("Kurz", body, "human", "de")).toBeNull();
    expect(lengthProblem(title, "", "human", "de")).toBeNull();
    expect(lengthProblem(title, body, "human", "de")).toBeNull();
  });

  it("refuses an agent's text where the server would", () => {
    expect(lengthProblem("Kurz", body, "agent", "de")).toEqual({
      field: "body",
      message: "Details zu lang: 1500/800 Zeichen. Kürze um 700 Zeichen.",
    });
    expect(lengthProblem(title, "", "agent", "de")?.field).toBe("title");
  });
});

describe("primaryComposerFields", () => {
  it("stays within the four-control budget before + Mehr", () => {
    expect(primaryComposerFields.length).toBeLessThanOrEqual(4);
    expect([...primaryComposerFields]).toEqual([
      "assignee",
      "project",
      "due",
      "priority",
    ]);
  });
});

describe("a send in flight", () => {
  const store = new Map<string, string>();
  beforeEach(() => {
    store.clear();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, value),
      removeItem: (key: string) => store.delete(key),
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  const draft = (title: string) => ({
    title,
    body: "",
    project: null,
    side: null,
    weight: "easy" as const,
    priority: "mid" as const,
    dueOn: null,
    dueTime: null,
    recurrence: null,
    later: false,
    withOptions: false,
    answers: ["", ""],
  });

  it("runs once at a time and clears only what was sent", () => {
    const heard: string[] = [];
    const stop = onSent((sent) => heard.push(sent.title));
    saveComposerDraft("me", draft("Erste"));
    expect(beginSend({ title: "Erste", body: "" })).toBe(true);
    expect(beginSend({ title: "Erste", body: "" })).toBe(false);
    saveComposerDraft("me", draft("Zweite, getippt während des Sendens"));
    endSend("me", true);
    expect(loadComposerDraft("me")?.title).toBe(
      "Zweite, getippt während des Sendens",
    );
    expect(heard).toEqual(["Erste"]);
    stop();
  });

  it("keeps the draft when the send fails", () => {
    saveComposerDraft("me", draft("Wichtig"));
    expect(beginSend({ title: "Wichtig", body: "" })).toBe(true);
    endSend("me", false);
    expect(loadComposerDraft("me")?.title).toBe("Wichtig");
    expect(beginSend({ title: "Wichtig", body: "" })).toBe(true);
    endSend("me", true);
    expect(loadComposerDraft("me")).toBeNull();
  });
});
