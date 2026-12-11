import { t } from "@zack/i18n";
import type { OpKind } from "./contract.ts";
import { OpError } from "./errors.ts";

/**
 * What an agent connection may do is a list of namespaced scopes, decided in
 * one place ({@link permits}). Today Zack knows three ordered levels:
 *
 * - `zack:read`  read everything this person may read
 * - `zack:work`  also write (drafts, comments, status, wiki, time)
 * - `zack:admin` also the destructive operations (trash, archive, remove, revert)
 *
 * Sessions and classic `zk_` tokens carry no scope list and keep the actor's
 * full rights. The actor's own rules (human-only, owner-only, drafts,
 * suggestions) always apply on top. Later namespaces plug in here: a private
 * area would add `zack:privat`, connected outside services `hub:<id>:read`
 * and `hub:<id>:write`; an operation that needs one names it, and `permits`
 * checks it like the levels.
 */
export const accessLevels = ["read", "work", "admin"] as const;
export type Access = (typeof accessLevels)[number];

export const levelScope: Record<Access, string> = {
  read: "zack:read",
  work: "zack:work",
  admin: "zack:admin",
};

/** One line each, shown on the consent page and the Agents page. */
export const accessLabels: Record<Access, { title: string; detail: string }> = {
  read: {
    title: "Nur lesen",
    detail: "Sieht Aufgaben, Wiki und Zeiten. Ändert nichts.",
  },
  work: {
    title: "Mitarbeiten",
    detail:
      "Schreibt Entwürfe, Kommentare, Status, Wiki und Zeiten. Löscht nichts.",
  },
  admin: {
    title: "Alles, auch Löschen",
    detail:
      "Zusätzlich Papierkorb, archivieren, entfernen und Änderungen zurücknehmen.",
  },
};

const needed: Record<OpKind, Access> = {
  read: "read",
  write: "work",
  destructive: "admin",
};
export const requiredAccess = (kind: OpKind) => needed[kind];

/** The scope list a level grants: the level and every level below it. */
export function scopesFor(level: Access): string[] {
  return accessLevels
    .slice(0, accessLevels.indexOf(level) + 1)
    .map((item) => levelScope[item]);
}

/** The highest Zack level in a scope list, or null if there is none. */
export function levelOf(scopes: Iterable<string>): Access | null {
  const granted = new Set(scopes);
  for (const level of [...accessLevels].reverse())
    if (granted.has(levelScope[level])) return level;
  return null;
}

/** The single check: may a grant with these scopes run an operation of this kind? */
export function permits(
  scopes: readonly string[] | undefined,
  op: { kind: OpKind },
) {
  if (!scopes) return true;
  const level = levelOf(scopes);
  return (
    level !== null &&
    accessLevels.indexOf(level) >= accessLevels.indexOf(needed[op.kind])
  );
}

/** Reason this login reads wait results directly instead of claiming session deliveries. */
export function listenerMode(
  kind: string,
  connectionId: string | null | undefined,
  scopes: readonly string[] | undefined,
) {
  if (kind !== "agent" || !connectionId)
    return "Listener mode · no agent connection";
  if (!permits(scopes, { kind: "write" }))
    return "Listener mode · read-only agent connection";
  return null;
}

/**
 * Operations only the signed-in app can use: the web app on a browser session,
 * or the desktop app on its app session (`ctx.app`), never a token a person
 * handed out or an agent. An app session carries a personal token's rights
 * plus these three, never on the MCP endpoints. Agents' tool lists and
 * catalogs leave them out.
 */
export const browserOnly: ReadonlySet<string> = new Set([
  "connection.request",
  "connection.decide",
  "connection.pair",
]);

/**
 * Suggestions for what an agent declares it can do from one machine. The
 * list is free text; these only help people and agents phrase it alike.
 */
export const suggestedCapabilities = [
  "Shell",
  "Browser mit deinen Logins",
  "Computer bedienen",
  "E-Mails senden",
  "Code schreiben und testen",
] as const;
export const capabilityLimit = { items: 12, length: 80 } as const;

/** The harnesses `zack connect` installs hooks for, by display name. */
export const hookHarnesses = {
  "claude-code": "Claude Code",
  codex: "Codex",
  cursor: "Cursor",
  gemini: "Gemini CLI",
  antigravity: "Antigravity",
} as const;
/**
 * Whether a harness will run Zack's hooks, as the CLI found it: `ready`
 * installed with nothing pending, `review` installed but skipped until the
 * person approves them in the harness (Codex: /hooks), `unknown` the CLI
 * could not ask the harness.
 */
export const hookStates = ["ready", "review", "unknown"] as const;
export type HookState = (typeof hookStates)[number];

type HarnessHooks = Partial<Record<keyof typeof hookHarnesses, HookState>>;
export type ConnectionHooks = HarnessHooks & {
  wakeCheck?: {
    version: string;
    refreshFailed?: boolean;
    runnerExpected: boolean;
    daemon?: boolean;
  };
  workerId?: string;
  resume?: ("cursor" | "gemini" | "antigravity")[];
};
export function harnessHooks(value: ConnectionHooks) {
  const { wakeCheck, workerId, resume, ...hooks } = value;
  return hooks;
}

/**
 * The one access check for anything an agent does: operations and the file
 * upload endpoint. Read-only MCP and the connection's level both apply.
 */
export function requireAccess(
  ctx: { readonly?: boolean; scopes?: readonly string[] },
  name: string,
  kind: OpKind,
) {
  if (ctx.readonly && kind !== "read")
    throw new OpError("forbidden", "Only read operations are available.");
  if (!permits(ctx.scopes, { kind }))
    throw new OpError(
      "forbidden",
      `This agent connection allows "${accessLabels[levelOf(ctx.scopes ?? []) ?? "read"].title}"; ${name} needs "${accessLabels[requiredAccess(kind)].title}".`,
      "Ask your human to raise this agent's access under Agents in Zack, or leave this step to them.",
    );
}

export const wakeModeText = (state: string) =>
  t("en", "agentsConnect.wakeMode", { state });
