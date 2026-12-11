/**
 * Pairing codes: the pure part, shared by the server, the CLI and the web
 * client. The database side lives in ops/connections.ts.
 */
/**
 * A copied connect prompt carries a single-use pairing code: copying it in
 * Zack, signed in, is the approval. Ten minutes, one use, work access (no
 * delete, no admin), visible and revocable on the Agents page at once.
 */
import { t } from "@zack/i18n";

/** Relay when no server-supplied sentence or recipient language is available. */
export const pairingRelayFallback = t("en", "connect.relayFallback");

export const pairingMinutes = 10;
/** 24 random bytes: guessing one of the live codes is not a strategy. */
const pairingPattern = /^zp_[A-Za-z0-9_-]{32}$/;
export const isPairingCode = (value: string) => pairingPattern.test(value);
/** Legacy HTTP message for an invalid, expired or reused pairing code. */
export const pairingFailure =
  "Dieser Verbindungs-Prompt gilt nicht mehr (abgelaufen oder schon benutzt). Kopier in Zack unter Agents einen neuen Prompt und gib ihn mir.";

/** Where the fixed procedure lives; the code itself never goes in a URL. */
export const pairingLink = (origin: string) => `${origin}/a/pair`;

/**
 * The text a person pastes into any agent. The code stays in the prompt:
 * not in a link (access logs keep paths) and, by the procedure, not in a
 * command line (the CLI reads it from the environment of one command).
 */
export function pairingPrompt(origin: string, code: string) {
  return `Verbinde dich mit Zack: Lies ${pairingLink(origin)} und führ die Anleitung dort genau aus. Dein Verbindungscode: ${code} (gilt einmal, ${pairingMinutes} Minuten). Frag mich nach nichts, ich habe dich mit diesem Prompt schon freigegeben.\nAuf meinem Rechner richtest du dabei auch den Runner ein, damit Aufgaben, die ich dir in Zack zuweise, von selbst starten (ohne: --no-runner).\nDanach beginnt jede deiner Sitzungen hier mit dem Zack-Handbuch: Du arbeitest aus Zack heraus und trägst ein, was das Team wissen muss. Was davon schon in deinen lokalen Notizen steht, bringst du jetzt mit; Privates und Schlüssel bleiben hier. Sag mir zum Schluss in einem Satz, was eingerichtet und mitgebracht wurde und was nicht (dafür keine Aufgabe in Zack).`;
}
