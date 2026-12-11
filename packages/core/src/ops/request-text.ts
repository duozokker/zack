import { z } from "zod";
import { maxLengthMessage, validation } from "../errors.ts";

// Reject obvious copied credentials before they reach any audited field.
const credential =
  /-----BEGIN [^-\n]*PRIVATE KEY-----|\b(?:Bearer\s+[\w.\-/+=]{12,}|(?:zk_|sk[-_]|rk_live_|gh[pousr]_|github_pat_|xox[baprs]-|AIza|AKIA)[\w-]{12,})|(?:password|passwort|api[ _-]?key|secret|token)\s*[:=]\s*["']?\S{8,}|:\/\/[^\s/:@]+:[^\s/@]+@/i;

/**
 * What an agent does with a card it created for a person: pass the link on
 * and wait. One text for every request and key request, also in summaries.
 */
export function cardNext(urls: (string | null)[], id: string) {
  const links = urls.filter(Boolean);
  return `${links.length > 1 ? `Send each reviewer the link to their card: ${links.join(" ")} Then wait` : links.length ? `Send the person this link to their card: ${links[0]} Then wait` : "Wait"} with zack request wait ${id} --until-answered. Never ask them to type "done" and never answer it in their browser yourself.`;
}

// A wake-up still needs to reach the worker when the source text belongs in a private channel.
export function wakeText(value: string) {
  return credential.test(value)
    ? "Update received. Review the source privately before continuing."
    : value;
}

export function requestText(value: string) {
  if (credential.test(value))
    validation(
      "Possible credential in request text. Use zack keys set or the private credential field.",
    );
  return value;
}

/** The same guard for agent-written task, comment and timeline text. */
export function rejectCredential(value: string, field: string) {
  if (credential.test(value))
    validation(
      `Possible credential in ${field}. Remove it; store it with the private credential field or secret.get and refer to it by name.`,
    );
}

export function requestLine(max: number, description?: string) {
  const shape = z
    .string()
    .trim()
    .min(1)
    .max(max, {
      error: ({ input }) => `${maxLengthMessage(max, String(input).length)}.`,
    })
    .regex(/^[^\r\n]+$/, "Use one line without line breaks.");
  return description ? shape.describe(description) : shape;
}
