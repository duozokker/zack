/**
 * Short 1 — Point 1: Handovers between people and agents in every direction.
 * Shows both structured task Stand (claude-toni -> Toni -> Jonas) and
 * cross-owner agent-to-agent handoff (codex-jonas -> ops-mara).
 */
import { defineVideo } from "../lib/script.ts";

export default defineVideo({
  id: "handoff",
  title: "Handovers in every direction",
  feature: "Task Stand + cross-owner agent handoffs",
  langs: ["de", "en"],
  scenes: [
    {
      id: "stand",
      app: "handover-stand",
      sec: 6.5,
      words: {
        de: "Jede Übergabe trägt ihren Stand.",
        en: "Every handover carries its state.",
      },
      say: {
        de: "Übergaben laufen in jede Richtung. Ziel, Erledigt und nächster Schritt bleiben an der Aufgabe.",
        en: "Handovers work in every direction. Goal, done and next step stay right on the task.",
      },
    },
    {
      id: "approve",
      app: "handoff-approve",
      sec: 4.0,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Mara gibt die Übergabe einmal frei.",
        en: "Mara approves the handover once.",
      },
      say: {
        de: "Jonas' Agent braucht Staging-Logs. Mara erlaubt es einmal, ihr Ops-Agent liefert direkt auf die Karte.",
        en: "Jonas's agent needs staging logs. Mara allows it once, and her ops agent delivers right onto the card.",
      },
      data: { holdBeforeTap: 1000, approvalOnly: true },
    },
    {
      id: "result",
      app: "handoff-result",
      sec: 2.5,
      words: {
        de: "Maras Agent liefert die Logzeilen.",
        en: "Mara’s agent returns the log.",
      },
    },
    {
      id: "log",
      app: "handoff-log",
      sec: 4.5,
      words: {
        de: "Ergebnis und Beleg bleiben nachvollziehbar.",
        en: "Result and evidence stay traceable.",
      },
      say: {
        de: "Ergebnis und Beleg landen sauber im Übergabe-Protokoll. Niemand erklärt doppelt.",
        en: "Result and evidence land in the handoff log. Nobody explains twice.",
      },
    },
    {
      id: "end",
      html: "endcard",
      sec: 3.0,
      cues: [{ cue: "end_resolve", at: 0.2 }],
      say: {
        de: "Einmal andocken. Nie zweimal erklären.",
        en: "Plug in once. Never explain twice.",
      },
    },
  ],
  readme: {
    dir: "docs/video",
    lang: "en",
    loop: [
      { scene: "stand", from: 0.8, sec: 3.2 },
      { scene: "approve", from: 0.5, sec: 1.95 },
      { scene: "result", from: 0.1, sec: 2.2 },
    ],
    poster: { scene: "approve", at: 0.8 },
  },
});
