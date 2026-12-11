/**
 * Short 3 — Point 3: A brain that knows everything (meetings, wiki, search).
 */
import { defineVideo } from "../lib/script.ts";

export default defineVideo({
  id: "brain",
  title: "One brain: meetings, wiki, search",
  feature: "Meetings -> proposals + wiki shared memory & search",
  langs: ["de", "en"],
  scenes: [
    {
      id: "meeting",
      app: "meeting-proposals",
      sec: 6.5,
      words: {
        de: "Aus Meetings werden Vorschläge. Ein Klick.",
        en: "Meetings turn into proposals. One click.",
      },
      say: {
        de: "Jedes Meeting wird zu Entscheidungen und Aufgabenvorschlägen, mit Zitat aus dem Gespräch.",
        en: "Every meeting turns into decisions and task proposals, each with a quote from the conversation.",
      },
    },
    {
      id: "wiki",
      app: "wiki-search",
      sec: 6.5,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Wiki und Suche: Wissen für alle.",
        en: "Wiki and search: shared memory for all.",
      },
      say: {
        de: "Im Wiki suchen Menschen und Agents denselben Stand: Abläufe, Diagramme und klare Regeln.",
        en: "In the wiki, people and agents look things up in the same place: runbooks, diagrams and clear guardrails.",
      },
    },
    {
      id: "graph",
      html: "brain",
      sec: 4.5,
      cues: [
        { cue: "cut", at: 0, gainDb: -2 },
        { cue: "brain_bed", at: 0.05 },
      ],
      words: {
        de: "Ein Gehirn für Menschen und Agents.",
        en: "One brain for people and agents.",
      },
      say: {
        de: "Alles an einem Ort, für das ganze Team und jeden verbundenen Agent.",
        en: "Everything in one place, for your whole team and every connected agent.",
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
});
