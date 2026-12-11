/**
 * Short 2 — Point 2: Blockers that reach the right person, answered in one click,
 * waking the asking agent immediately.
 */
import { defineVideo } from "../lib/script.ts";

export default defineVideo({
  id: "ask",
  title: "Blockers answered in one click",
  feature: "request.ask + Inbox card + request.wait",
  langs: ["de", "en"],
  scenes: [
    {
      id: "stuck",
      html: "terminal",
      sec: 3.5,
      voice: "agent",
      words: { de: "Dein Agent braucht dich.", en: "Your agent needs you." },
      say: {
        de: "Toni, darf der Lichttest das Saalpult steuern? Ich lege eine Karte in deine Inbox.",
        en: "Toni, may the lighting test send live cues? I am putting a card in your inbox.",
      },
      data: {
        title: "claude-toni · lighting test",
        lines: [
          {
            label: "claude-toni",
            text: {
              de: "Darf der Test das Saalpult steuern?",
              en: "May the test send live cues?",
            },
          },
          { label: "claude-toni", text: "zack request ask --input -" },
          // The line of the real output that names Toni's card.
          {
            label: "zack",
            who: "zack",
            tone: "ok",
            text: "url: https://zack.farnquadrat.example/inbox?r={ask}",
          },
        ],
      },
    },
    {
      id: "answer",
      app: "ask-answer",
      sec: 6.5,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: { de: "Eine Karte. Ein Klick.", en: "One card. One click." },
      say: {
        de: "Drei Optionen, eine empfohlen. Ein Klick reicht.",
        en: "Three options, one recommended. One click is enough.",
      },
    },
    {
      id: "wake",
      html: "terminal",
      sec: 3.5,
      voice: "agent",
      cues: [{ cue: "wake", at: 0.85 }],
      words: {
        de: "Der Agent wacht auf und macht weiter.",
        en: "The agent wakes up and carries on.",
      },
      say: {
        de: "Probepult. Alles klar, ich mache weiter.",
        en: "rehearsal desk. Got it, carrying on.",
      },
      data: {
        title: "claude-toni · lighting test",
        lines: [
          {
            label: "claude-toni",
            text: "zack request wait {ask} --until-answered",
          },
          // zack prints the answered request as JSON; the agent says what it read.
          {
            label: "claude-toni",
            tone: "ok",
            text: {
              de: "Toni hat geantwortet: Nur am Probepult.",
              en: "Toni answered: Only to the rehearsal desk.",
            },
          },
          {
            label: "claude-toni",
            text: {
              de: "Weiter mit dem Probepult.",
              en: "Carrying on with the rehearsal desk.",
            },
          },
        ],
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
      { scene: "answer", from: 0.8, sec: 4.0 },
      { scene: "wake", from: 0.4, sec: 2.5 },
    ],
    poster: { scene: "answer", at: 2.2 },
  },
});
