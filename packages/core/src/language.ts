import {
  defaultLanguage,
  isLanguage,
  type Language,
  resolveLanguage,
} from "@zack/i18n";
import { eq, sql } from "drizzle-orm";
import type { Db } from "./db/index.ts";
import * as s from "./db/schema.ts";

export { type Language, languages } from "@zack/i18n";

export function recipientLanguage(db: Db, email?: string): Promise<Language> {
  return email
    ? languageOfEmail(db, email)
    : workspaceLanguage(db).then((workspace) =>
        resolvedActorLanguage(null, workspace),
      );
}

export function resolvedActorLanguage(
  own: string | null,
  workspace: WorkspaceLanguage,
): Language {
  return resolveLanguage({ own, workspace });
}

export type WorkspaceLanguage = Language | "auto";

/** The owner's default for the workspace; a workspace nobody configured is English. */
export async function workspaceLanguage(db: Db): Promise<WorkspaceLanguage> {
  const [row] = await db
    .select({ language: s.workspaceSettings.defaultLanguage })
    .from(s.workspaceSettings);
  return row?.language === "auto" || isLanguage(row?.language)
    ? row.language
    : defaultLanguage;
}

/**
 * Concrete language for server-made text persisted to the shared workspace.
 * Resolves workspace `"auto"` to `"en"` (matching the web's explicit default).
 */
export async function resolvedWorkspaceLanguage(db: Db): Promise<Language> {
  return resolvedActorLanguage(null, await workspaceLanguage(db));
}

/**
 * The language to word something for a person who is not here (a push
 * notification, an e-mail). Their own choice, else the workspace default;
 * "auto" means their browser decides, which the server cannot see, so English.
 */
export async function languageOfActor(
  db: Db,
  actor: { language: string | null } | string,
): Promise<Language> {
  const own =
    typeof actor === "string"
      ? (await db.select().from(s.actor).where(eq(s.actor.id, actor)))[0]
          ?.language
      : actor.language;
  if (isLanguage(own)) return own;
  return resolvedActorLanguage(null, await workspaceLanguage(db));
}

/**
 * What a request says about the language its client shows: the language the
 * sign-in page last used (its own switch, or the desktop app's language),
 * else the browser's `Accept-Language`. Used where the server has no person
 * yet, in the same order the pages use.
 */
export function languageHint(headers?: {
  get(name: string): string | null;
}): string | null {
  const chosen = /(?:^|;\s*)zack_lang=(en|de)(?:;|$)/.exec(
    headers?.get("cookie") ?? "",
  )?.[1];
  const forced = /(?:^|;\s*)zack_lang_force=(en|de)(?:;|$)/.exec(
    headers?.get("cookie") ?? "",
  )?.[1];
  return forced ?? chosen ?? headers?.get("accept-language") ?? null;
}

/**
 * The language for an e-mail to an address: the person's own choice (the
 * actor behind a login or an invitation), else the workspace default, else
 * the `Accept-Language` of the request that asked for it, else English.
 */
export async function languageOfEmail(
  db: Db,
  email: string,
  acceptLanguage?: string | null,
): Promise<Language> {
  const [row] = await db
    .select({ language: s.actor.language })
    .from(s.actor)
    .leftJoin(s.user, eq(s.user.id, s.actor.userId))
    .where(
      sql`lower(${s.user.email}) = lower(${email}) or lower(${s.actor.inviteEmail}) = lower(${email})`,
    );
  return resolveLanguage({
    own: row?.language,
    workspace: await workspaceLanguage(db),
    browser: acceptLanguage,
  });
}
