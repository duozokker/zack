/**
 * Main video: Zack as one shared company brain for people and all their agents.
 *
 * Tells the four core capabilities in order:
 * 1. Handovers between people and agents in every direction (Stand + agent-to-agent)
 * 2. Blockers that reach the right person, answered with one click, waking the agent
 * 3. Safe key sharing (one-tap approval, values never shown) + shared brain (meetings, wiki, search)
 * 4. One-prompt agent set-up with automatic connection (no token copying)
 */
import { defineVideo } from "../lib/script.ts";

const terminal = (
  title: string,
  lines: {
    label: string;
    text: { en: string; de: string } | string;
    who?: string;
    tone?: string;
  }[],
) => ({ title, lines });

export default defineVideo({
  id: "company-brain",
  title: "Zack — one shared brain for your team and every agent",
  feature: "All four core capabilities + key store",
  langs: ["de", "en"],
  scenes: [
    {
      id: "sink",
      html: "terminal",
      sec: 3.5,
      words: {
        de: "Entscheidungen versinken im Chat.",
        en: "Decisions get buried in the chat.",
      },
      say: {
        de: "Dein Agent braucht eine Entscheidung. Die Frage versinkt im Chat.",
        en: "Your agent needs a decision. The question gets buried in the chat.",
      },
      data: terminal("#team", [
        {
          label: "claude-toni",
          text: {
            de: "Kurze Frage: Darf der Test das Saalpult steuern?",
            en: "Quick question: may the test send live cues?",
          },
        },
        {
          label: "jonas",
          who: "you",
          text: { de: "Deploy ist durch.", en: "Deploy is done." },
        },
        { label: "lea", who: "you", text: { de: "Mittag?", en: "lunch?" } },
        {
          label: "claude-toni",
          tone: "warn",
          text: {
            de: "Warte seit 3 Stunden auf eine Antwort.",
            en: "Waiting 3 hours for an answer.",
          },
        },
      ]),
    },
    {
      id: "brain",
      html: "brain",
      sec: 6.5,
      cues: [
        { cue: "cut", at: 0 },
        { cue: "brain_bed", at: 0.05 },
        { cue: "arrive", at: 3.1, gainDb: -4 },
        { cue: "arrive", at: 4.5, gainDb: -5 },
      ],
      words: {
        de: "Kein Agent-Gedächtnis. Ein Gehirn für die ganze Firma.",
        en: "Not one agent's memory. The whole company's brain.",
      },
      say: {
        de: "Zack ist kein Gedächtnis für einen Agent. Es ist das gemeinsame Gehirn deiner Firma: Menschen und alle ihre Agents an einem Ort.",
        en: "Zack is not memory for one agent. It is your company's shared brain: people and all their agents in one place.",
      },
    },
    {
      id: "handover-stand",
      app: "handover-stand",
      sec: 6.5,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Übergaben in jede Richtung. Mensch und Agent.",
        en: "Handovers in every direction. People and agents.",
      },
      say: {
        de: "Jede Übergabe trägt ihren Stand: Ziel, Erledigt, nächster Schritt. Zwischen Menschen und Agents, in jede Richtung.",
        en: "Every handover carries its state: goal, done, next step. Between people and agents, in every direction.",
      },
    },
    {
      id: "handoff-agents",
      app: "handoff-approve",
      sec: 6.5,
      words: {
        de: "Mara gibt frei. Ihr Agent liefert das Protokoll.",
        en: "Mara approves. Her agent returns the log.",
      },
      say: {
        de: "Fehlt etwas, fragt Jonas' Agent den Ops-Agent von Mara. Sie erlaubt es einmal, ihr Agent liefert.",
        en: "When something is missing, Jonas's agent asks Mara's ops agent. She allows it once, and her agent delivers.",
      },
      data: { holdBeforeTap: 1100 },
    },
    {
      id: "ask",
      app: "ask-answer",
      sec: 6.5,
      voice: "agent",
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Blocker landen bei dir. Ein Klick.",
        en: "Blockers reach the right person. One click.",
      },
      say: {
        de: "Toni, darf der Lichttest das Saalpult steuern? Ich empfehle unser Probepult.",
        en: "Toni, may the lighting test send live cues? I recommend our rehearsal desk.",
      },
    },
    {
      id: "wake",
      html: "terminal",
      sec: 3.0,
      voice: "agent",
      cues: [{ cue: "wake", at: 0.85 }],
      words: {
        de: "Der Agent wacht auf und macht weiter.",
        en: "The agent wakes up and carries on.",
      },
      say: {
        de: "Probepult. Alles klar, weiter geht's.",
        en: "rehearsal desk. Got it, carrying on.",
      },
      data: terminal("claude-toni · lighting test", [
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
            de: "Verstanden. Weiter mit dem Probepult.",
            en: "Understood. Carrying on with the rehearsal desk.",
          },
        },
      ]),
    },
    {
      id: "keys",
      app: "keys-approve",
      sec: 5.5,
      words: {
        de: "Schlüssel per Klick. Niemand sieht den Wert.",
        en: "Keys in one tap. Nobody sees the value.",
      },
      say: {
        de: "Braucht ein Agent einen Schlüssel, gibt Mara ihn mit einem Klick frei. Den Wert sieht niemand im Chat.",
        en: "When an agent needs a key, Mara releases it in one tap. Nobody ever sees the value in chat.",
      },
      data: { holdBeforeTap: 1100 },
    },
    {
      id: "meeting",
      app: "meeting-proposals",
      sec: 6.0,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Aus Meetings werden Aufgaben. Ein Klick.",
        en: "Meetings become proposals. One click.",
      },
      say: {
        de: "Aus Meetings entstehen Entscheidungen und Aufgabenvorschläge, direkt zur Freigabe.",
        en: "Meetings turn into decisions and task proposals, ready to accept in one click.",
      },
    },
    {
      id: "wiki",
      app: "wiki-search",
      sec: 6.5,
      words: {
        de: "Wiki und Suche: das Gedächtnis für alle.",
        en: "Wiki and search: shared memory for all.",
      },
      say: {
        de: "Das Wiki ist das gemeinsame Gedächtnis mit Sofortsuche, für das ganze Team und jeden Agent.",
        en: "The wiki is shared memory with instant search, for the whole team and every agent.",
      },
    },
    {
      id: "connect",
      app: "connect",
      sec: 6.5,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Ein Prompt. Jeder Agent kennt die Firma.",
        en: "One prompt. Any agent knows the company.",
      },
      say: {
        de: "Einen Prompt kopieren, in irgendeinen Agent einfügen. Er verbindet sich selbst und kennt sofort den Stand.",
        en: "Copy one prompt, paste it into any agent. It connects on its own and knows the workspace at once.",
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
      sec: 4.0,
      cues: [
        { cue: "cut", at: 0, gainDb: -3 },
        { cue: "end_resolve", at: 0.25 },
      ],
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
      { scene: "brain", from: 1.5, sec: 4.2 },
      { scene: "ask", from: 0.8, sec: 4.0 },
    ],
    poster: { scene: "brain", at: 4.8 },
  },
});
