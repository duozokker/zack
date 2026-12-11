/**
 * Short 5 — Key store: agents get keys after one-tap approval, values never shown.
 */
import { defineVideo } from "../lib/script.ts";

export default defineVideo({
  id: "keys",
  title: "Keys without anyone seeing them",
  feature: "Encrypted key store + one-tap approval + process env",
  langs: ["de", "en"],
  scenes: [
    {
      id: "store",
      app: "keys-store",
      sec: 4.5,
      words: {
        de: "Team-Schlüssel verschlüsselt an einem Ort.",
        en: "Team keys encrypted in one place.",
      },
      say: {
        de: "API-Schlüssel liegen verschlüsselt in Sammlungen. Namen und Freigaben sind sichtbar, Werte nie.",
        en: "API keys are stored encrypted in collections. You see the names and who has access, never the values.",
      },
    },
    {
      id: "approve",
      app: "keys-approve",
      sec: 6.0,
      cues: [{ cue: "cut", at: 0, gainDb: -3 }],
      words: {
        de: "Ein Klick gibt den Schlüssel frei.",
        en: "One click releases the key.",
      },
      say: {
        de: "Braucht ein Agent den Staging-Key, fragt er in der Inbox. Mara gibt ihn einmal frei.",
        en: "When an agent needs the staging key, it asks in the inbox. Mara approves once.",
      },
      data: { holdBeforeTap: 1000 },
    },
    {
      id: "env",
      html: "terminal",
      sec: 3.5,
      voice: "agent",
      cues: [{ cue: "wake", at: 0.85 }],
      words: {
        de: "Im Prozess, niemals im Chat.",
        en: "In the process, never in chat.",
      },
      say: {
        de: "Freigabe ist da. Der Schlüssel läuft direkt im Prozess, nie im Chat.",
        en: "Approval granted. The key goes straight into the process, never into the chat.",
      },
      data: {
        title: "ops-mara · staging test",
        lines: [
          // Only the command: `zack keys run` prints nothing of its own, and
          // the film runs no program whose output it could show.
          {
            label: "ops-mara",
            text: "zack keys run farnquadrat-staging -- bun test",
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
});
