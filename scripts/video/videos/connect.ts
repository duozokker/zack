/**
 * Short 4 — Point 4: Set-up with one pasted prompt (auto-connect, no token).
 */
import { defineVideo } from "../lib/script.ts";

export default defineVideo({
  id: "connect",
  title: "One pasted prompt, zero setup",
  feature: "One-click pairing prompt with auto-connect",
  langs: ["de", "en"],
  scenes: [
    {
      id: "zero",
      html: "terminal",
      sec: 3.5,
      words: {
        de: "Jede neue Sitzung weiß nichts.",
        en: "Every new session starts from zero.",
      },
      say: {
        de: "Jede neue Agent-Sitzung startet bei null. Du erklärst deine Firma schon wieder.",
        en: "Every new agent session starts from zero. You explain your company all over again.",
      },
      data: {
        title: { de: "Sitzung 3 · 14:12", en: "Session 3 · 14:12" },
        lines: [
          {
            label: "toni",
            who: "you",
            text: {
              de: "Wir sind sechs Leute, zwei Releases, Fokus Farnquadrat …",
              en: "We are six people, two releases, focus Farnquadrat …",
            },
          },
          {
            label: "agent",
            tone: "warn",
            text: {
              de: "Kannst du auch die offenen Aufgaben und das Wiki einfügen?",
              en: "Could you paste the open tasks and the wiki too?",
            },
          },
        ],
      },
    },
    {
      id: "plugin",
      app: "connect",
      sec: 7.5,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Ein Prompt. Er verbindet sich selbst.",
        en: "One prompt. It connects on its own.",
      },
      say: {
        de: "Prompt kopieren, einfügen, fertig. Kein Token abtippen — dein Agent verbindet sich selbst und kennt sofort die Firma.",
        en: "Copy the prompt, paste it, done. No token to copy — your agent connects itself and knows the company at once.",
      },
      data: {
        terminal: {
          title: { de: "Neue Agent-Sitzung", en: "New agent session" },
          // The first line of the prompt "Copy prompt" copies, then lines
          // `zack connect` prints (English only) on the demo workspace.
          pastedLine: {
            de: "Verbinde dich mit Zack (https://zack.farnquadrat.example). Ich bestätige dich einmal im Browser.",
            en: "Connect to Zack (https://zack.farnquadrat.example). I’ll approve once in my browser.",
          },
          steps: [
            "Connected to https://zack.farnquadrat.example as @claude-toni (work).",
            "--- zack prime ---",
            "# Zack manual: you are Claude (Toni) (@claude-toni), agent of Toni Hartwig · Thu 2026-12-10 14:12 Europe/Berlin",
            {
              de: "Projects: tonregal, firma, flockentakt, flockentakt-brennplan, flockentakt-migration, farnquadrat, glutbogen.",
              en: "Projects: flockentakt-brennplan, company, farnquadrat, flockentakt, flockentakt-migration, glutbogen, tonregal.",
            },
          ],
        },
      },
    },
    {
      id: "end",
      html: "endcard",
      sec: 3.5,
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
    loop: [{ scene: "plugin", from: 0.4, sec: 6.2 }],
    poster: { scene: "plugin", at: 4.6 },
  },
});
