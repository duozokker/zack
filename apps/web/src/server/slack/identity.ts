import {
  type Actor,
  type Db,
  isAreaOn,
  type Language,
  languageOfActor,
  resolvedWorkspaceLanguage,
  schema,
} from "@zack/core";
import { t } from "@zack/i18n";
import { and, eq, isNull, ne, sql } from "drizzle-orm";
import { SlackApiError, type SlackClient, type SlackUser } from "./client";
import type { SlackConfig } from "./config";

export const unmappedHint = (language: Language) =>
  t(language, "serverSlack.unmapped");

/**
 * The language of a Slack message for one person: their own choice, else the
 * workspace's. Someone Zack does not know (no actor) gets the workspace's.
 * A message for a whole channel uses `resolvedWorkspaceLanguage` directly.
 */
export function slackLanguage(
  db: Db,
  actor: Actor | string | null | undefined,
): Promise<Language> {
  return actor ? languageOfActor(db, actor) : resolvedWorkspaceLanguage(db);
}

/**
 * The language for a Slack user by the mapping Zack already keeps, without
 * asking Slack: for replies that must go out within Slack's three seconds.
 * Only an active human's mapping counts.
 */
export async function languageOfSlackUser(
  db: Db,
  slackUserId: string,
): Promise<Language> {
  const [row] = await db
    .select({ actor: schema.actor })
    .from(schema.slackMember)
    .innerJoin(schema.actor, eq(schema.actor.id, schema.slackMember.actorId))
    .where(
      and(
        eq(schema.slackMember.slackUserId, slackUserId),
        eq(schema.actor.kind, "human"),
        isNull(schema.actor.disabledAt),
      ),
    );
  return slackLanguage(db, row?.actor);
}

function displayName(user: SlackUser) {
  return (
    user.profile?.real_name ||
    user.real_name ||
    user.profile?.display_name ||
    user.id
  );
}

/** Exactly one active human with this verified email, or nobody. */
async function humanByEmail(db: Db, email: string) {
  const matches = await db
    .select({ actor: schema.actor })
    .from(schema.actor)
    .innerJoin(schema.user, eq(schema.actor.userId, schema.user.id))
    .where(
      and(
        eq(schema.actor.kind, "human"),
        isNull(schema.actor.disabledAt),
        eq(schema.user.emailVerified, true),
        sql`lower(${schema.user.email}) = ${email}`,
      ),
    )
    .limit(2);
  return matches.length === 1 ? matches[0].actor : undefined;
}

function usable(user: SlackUser, config: SlackConfig, team?: string) {
  const expected = team ?? config.teamId;
  return !(
    user.deleted ||
    user.is_bot ||
    user.is_stranger ||
    (expected && user.team_id && user.team_id !== expected)
  );
}

async function remember(db: Db, actor: Actor, slackUserId: string) {
  if (!(await isAreaOn(db, "slack"))) return;
  // One Slack user per human and one human per Slack user.
  await db
    .delete(schema.slackMember)
    .where(
      and(
        eq(schema.slackMember.slackUserId, slackUserId),
        ne(schema.slackMember.actorId, actor.id),
      ),
    );
  await db
    .insert(schema.slackMember)
    .values({ actorId: actor.id, slackUserId })
    .onConflictDoUpdate({
      target: schema.slackMember.actorId,
      set: { slackUserId, updatedAt: new Date().toISOString() },
    });
}

/**
 * Maps a Slack user to a Zack human by the email Slack reports. Re-checked on
 * every request, so a changed email or a disabled account loses access at once.
 */
export function createUserLookup(
  db: Db,
  client: SlackClient,
  config: SlackConfig,
  team: string,
) {
  const cache = new Map<
    string,
    Promise<{ name: string; actor: Actor | undefined }>
  >();
  async function lookup(id: string) {
    let user: SlackUser;
    try {
      user = await client.user(id);
    } catch (error) {
      if (error instanceof SlackApiError && error.code === "user_not_found")
        return { name: id, actor: undefined };
      throw error;
    }
    const name = displayName(user);
    const email = user.profile?.email?.trim().toLowerCase();
    if (!email || !usable(user, config, team))
      return { name, actor: undefined };
    const actor = await humanByEmail(db, email);
    if (actor) await remember(db, actor, id);
    return { name, actor };
  }
  return (id: string) => {
    let pending = cache.get(id);
    if (!pending) {
      pending = lookup(id);
      cache.set(id, pending);
    }
    return pending;
  };
}

/** The Slack user a Zack human can be reached at, verified in both directions. */
export async function slackUserFor(
  db: Db,
  client: SlackClient,
  config: SlackConfig,
  actor: Actor,
) {
  if (actor.kind !== "human" || actor.disabledAt || !actor.userId) return;
  const [person] = await db
    .select({ email: schema.user.email, verified: schema.user.emailVerified })
    .from(schema.user)
    .where(eq(schema.user.id, actor.userId));
  if (!person?.verified) return;
  const email = person.email.trim().toLowerCase();
  let user: SlackUser;
  try {
    user = await client.userByEmail(email);
  } catch (error) {
    if (error instanceof SlackApiError && error.code === "users_not_found")
      return;
    throw error;
  }
  if (
    !usable(user, config) ||
    user.profile?.email?.trim().toLowerCase() !== email ||
    (await humanByEmail(db, email))?.id !== actor.id
  )
    return;
  await remember(db, actor, user.id);
  return user.id;
}
