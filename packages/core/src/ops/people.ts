import { createHash, randomBytes, timingSafeEqual } from "node:crypto";
import { and, eq, inArray, isNull, lt, or, sql } from "drizzle-orm";
import { z } from "zod";
import { harnessHooks, levelOf, requireAccess } from "../access.ts";
import { ensureAgentPage } from "../agent-page.ts";
import { areaDisabled, initializeAreas, isAreaOn } from "../areas.ts";
import type { OpKind } from "../contract.ts";
import { type Db, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, OpError, validation } from "../errors.ts";
import { Audit, type EventBus } from "../events.ts";
import { resolvedActorLanguage, workspaceLanguage } from "../language.ts";
import { fieldLimits } from "../text-limits.ts";
import { isTimeOwner, timeOwner } from "../time/access.ts";
import { capacity, cents } from "../time/master.ts";
import { agentDetails, whoHas } from "./agent-directory.ts";
import {
  type Actor,
  defineOp,
  type OpContext,
  type RunContext,
} from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import {
  actorRef,
  getActor,
  human,
  limit,
  owner,
  recordId,
  searchLike,
  stamp,
} from "./fields.ts";
import { rerouteUnavailableHandoffs } from "./requests.ts";

export function publicActor(actor: Actor, money: boolean) {
  const {
    userId,
    hourlyRateCents,
    costRateCents,
    inviteEmail,
    removedAt: _removedAt,
    workerDelivery: _delivery,
    wakeEnabled: _wakeEnabled,
    wakeAfter: _wakeAfter,
    runDefault: _run,
    workspaceRunDefault: _workspaceRun,
    ...profile
  } = actor;
  return {
    ...profile,
    signedIn: userId !== null,
    ...(money ? { hourlyRateCents, costRateCents, inviteEmail } : {}),
  };
}

export async function loginRemoved(db: Db, email: string) {
  return !!(await db.query.removedLogin.findFirst({
    where: eq(s.removedLogin.email, email.toLowerCase()),
  }));
}

export async function currentWriteActor(ctx: OpContext, db: Db) {
  const current = ctx.revalidateCredential
    ? await ctx.revalidateCredential(db)
    : (await db.select().from(s.actor).where(eq(s.actor.id, ctx.actor.id)))[0];
  if (ctx.revalidateCredential && (!current || current.id !== ctx.actor.id))
    throw new OpError("unauthorized", "Sign in or supply a valid Zack token.");
  if (!current || current.disabledAt)
    forbidden("This actor is disabled or no longer exists.");
  return current;
}

/**
 * The writer and its access, both read under the write lock: a disconnect or
 * downgrade that committed while the request waited applies to this write.
 */
export async function currentWriter(
  ctx: OpContext,
  db: Db,
  name: string,
  kind: OpKind,
  aboutItself = false,
) {
  const actor = await currentWriteActor(ctx, db);
  if (!ctx.currentScopes) {
    if (!aboutItself) requireAccess(ctx, name, kind);
    return { actor, scopes: ctx.scopes };
  }
  const scopes = await ctx.currentScopes(db);
  if (!scopes)
    throw new OpError(
      "unauthorized",
      "This agent is not connected to Zack (disconnected, expired or not yet approved).",
    );
  if (!aboutItself) requireAccess({ ...ctx, scopes }, name, kind);
  return { actor, scopes };
}

export async function actorForUser(db: Db, userId: string) {
  const [actor] = await db
    .select()
    .from(s.actor)
    .where(eq(s.actor.userId, userId));
  return actor;
}

export function handleBase(value: string) {
  return value
    .toLowerCase()
    .normalize("NFC")
    .replaceAll("ä", "ae")
    .replaceAll("ö", "oe")
    .replaceAll("ü", "ue")
    .replaceAll("ß", "ss")
    .normalize("NFD")
    .replace(/\p{Mark}/gu, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 68);
}

export async function availableHandle(
  value: string,
  exists: (handle: string) => Promise<boolean>,
) {
  const base = handleBase(value) || "user";
  let handle = base;
  let suffix = 2;
  while (await exists(handle)) handle = `${base}-${suffix++}`;
  return handle;
}

export async function provisionActor(
  db: Db,
  user: { id: string; email: string; name: string; emailVerified?: boolean },
  bus?: EventBus,
  /**
   * Whether the address may still sign in, asked under the write lock: an
   * invitation withdrawn a moment ago must not create a person.
   */
  admit?: (tx: Db) => Promise<boolean>,
) {
  const existing = await actorForUser(db, user.id);
  if (existing && !existing.removedAt) return existing;
  const result = await writeTransaction(db, async (tx) => {
    if (await loginRemoved(tx, user.email))
      forbidden("This person has been removed from the workspace.");
    const concurrent = await actorForUser(tx, user.id);
    if (concurrent) return { actor: concurrent, events: [] };
    if (admit && !(await admit(tx)))
      forbidden("This address may not sign in to the workspace.");
    const [invite] = await tx
      .select()
      .from(s.actor)
      .where(
        and(
          eq(s.actor.kind, "human"),
          isNull(s.actor.userId),
          isNull(s.actor.removedAt),
          sql`lower(${s.actor.inviteEmail}) = lower(${user.email})`,
        ),
      );
    if (invite && user.emailVerified !== true)
      forbidden("Verify your email address to claim the invited person.");
    const [first] = await tx
      .select()
      .from(s.actor)
      .where(eq(s.actor.kind, "human"))
      .limit(1);
    if (!first) await initializeAreas(tx);
    const handle = await availableHandle(
      user.email.split("@")[0],
      async (handle) =>
        !!(await tx.query.actor.findFirst({
          where: eq(s.actor.handle, handle),
        })),
    );
    const now = new Date().toISOString();
    // The person is in now; their invitation link has done its job, however
    // they signed in.
    if (invite)
      await tx
        .update(s.invitation)
        .set({ tokenHash: null })
        .where(eq(s.invitation.actorId, invite.id));
    const [actor] = invite
      ? await tx
          .update(s.actor)
          .set({ userId: user.id, inviteEmail: null })
          .where(eq(s.actor.id, invite.id))
          .returning()
      : await tx
          .insert(s.actor)
          .values({
            kind: "human",
            userId: user.id,
            name: user.name || handle,
            handle,
            role: first ? "member" : "owner",
            createdAt: now,
          })
          .returning();
    await tx.insert(s.event).values({
      at: now,
      actorId: actor.id,
      via: "system",
      op: "actor.provision",
      entity: "actor",
      entityId: actor.id,
      before: invite ?? null,
      after: actor,
      changes: [
        { entity: "actor", id: actor.id, before: invite ?? null, after: actor },
      ],
      summary: "Provisioned a signed-in human.",
    });
    // A new workspace starts with the page its team tells agents how it works in.
    if (!first) await ensureAgentPage(tx, new Date(now));
    return {
      actor,
      events: [
        {
          entity: "actor",
          id: actor.id,
          op: "actor.provision",
          actorId: actor.id,
        },
      ],
    };
  });
  bus?.publish(result.events);
  return result.actor;
}

const sha256 = (token: string) => createHash("sha256").update(token).digest();
export async function authenticateToken(
  db: Db,
  token: string,
  now: Date | null = new Date(),
) {
  return (await authenticateTokenRecord(db, token, now))?.actor ?? null;
}
/**
 * An app session ends after this many days without use. Each authenticated
 * request extends it; a dry run (`now` null) does not count as use.
 */
export const appSessionDays = 30;

/**
 * The actor behind a `zk_` token and whether the token is the desktop app's
 * own sign-in (see mintAppSession). An app session unused for
 * appSessionDays is no longer accepted.
 */
export async function authenticateTokenRecord(
  db: Db,
  token: string,
  now: Date | null = new Date(),
) {
  if (!/^zk_[A-Za-z0-9_-]{43}$/.test(token)) return null;
  const cutoff = new Date(
    (now ?? new Date()).getTime() - appSessionDays * 86_400_000,
  ).toISOString();
  const live = sql`(not ${s.apiToken.appSession} or coalesce(${s.apiToken.lastUsedAt}, ${s.apiToken.createdAt}) > ${cutoff})`;
  const [record] = await db
    .select({ token: s.apiToken, actor: s.actor })
    .from(s.apiToken)
    .innerJoin(s.actor, eq(s.actor.id, s.apiToken.actorId))
    .where(
      and(
        eq(s.apiToken.prefix, token.slice(0, 15)),
        isNull(s.apiToken.revokedAt),
        isNull(s.actor.disabledAt),
        live,
      ),
    );
  const hash = record
    ? Buffer.from(record.token.tokenHash, "hex")
    : Buffer.alloc(32);
  if (!timingSafeEqual(sha256(token), hash) || !record) return null;
  // One statement, forward only, and only while the token is still live: a
  // slower request never moves the last use back, and a revoked or ended
  // session is never touched.
  if (now)
    await db
      .update(s.apiToken)
      .set({ lastUsedAt: now.toISOString() })
      .where(
        and(
          eq(s.apiToken.id, record.token.id),
          isNull(s.apiToken.revokedAt),
          live,
          or(
            isNull(s.apiToken.lastUsedAt),
            lt(s.apiToken.lastUsedAt, now.toISOString()),
          ),
        ),
      );
  return { actor: record.actor, appSession: record.token.appSession };
}

const name = z
  .string()
  .trim()
  .min(1)
  .max(fieldLimits.displayName)
  .describe("Display name.");
const color = z
  .string()
  .max(32)
  .nullable()
  .optional()
  .describe("Display color.");
const me = defineOp({
  name: "me",
  summary: "Show my actor and, as an agent, my access.",
  kind: "read",
  input: z.strictObject({}),
  async handler(ctx) {
    const workspace = await workspaceLanguage(ctx.db);
    const recipient =
      ctx.actor.kind === "agent" && ctx.actor.ownerId
        ? await ctx.db.query.actor.findFirst({
            columns: { language: true },
            where: eq(s.actor.id, ctx.actor.ownerId),
          })
        : ctx.actor;
    const connection =
      ctx.connectionId && ctx.scopes
        ? await ctx.db.query.agentConnection.findFirst({
            columns: { capabilities: true, hooks: true },
            where: eq(s.agentConnection.id, ctx.connectionId),
          })
        : undefined;
    return {
      workspaceLanguage: workspace,
      recipientLanguage: resolvedActorLanguage(
        recipient?.language ?? null,
        workspace,
      ),
      ...publicActor(
        ctx.actor,
        (await isAreaOn(ctx.db, "time")) && (await isTimeOwner(ctx)),
      ),
      ...(ctx.scopes
        ? {
            connection: {
              id: ctx.connectionId ?? null,
              access: levelOf(ctx.scopes),
              scopes: ctx.scopes,
              capabilities: connection?.capabilities ?? [],
              hooks: harnessHooks(connection?.hooks ?? {}),
              wakeCheck: connection?.hooks.wakeCheck ?? null,
            },
          }
        : {}),
    };
  },
});
const list = defineOp({
  name: "actor.list",
  summary: "Find handles, languages, and who has a task or key.",
  kind: "read",
  input: z.strictObject({
    kind: z.enum(s.actorKind.enumValues).optional().describe("Human or agent."),
    disabled: z.boolean().optional().describe("Include disabled actors."),
    query: z
      .string()
      .trim()
      .min(1)
      .max(200)
      .optional()
      .describe("Name, handle, Z-n, key NAME or words."),
    limit,
  }),
  async handler(ctx, { kind, disabled, query, limit }) {
    const has = query ? await whoHas(ctx, query) : null;
    const rows = ctx.db
      .select()
      .from(s.actor)
      .where(
        and(
          kind ? eq(s.actor.kind, kind) : undefined,
          isNull(s.actor.removedAt),
          disabled ? undefined : isNull(s.actor.disabledAt),
          query
            ? or(
                searchLike(s.actor.handle, query.replace(/^@/, "")),
                searchLike(s.actor.name, query),
                has?.size ? inArray(s.actor.id, [...has.keys()]) : undefined,
              )
            : undefined,
        ),
      )
      .orderBy(s.actor.handle);
    const actors = await (limit === undefined ? rows : rows.limit(limit));
    const money = (await isAreaOn(ctx.db, "time")) && (await isTimeOwner(ctx));
    const workspace = await workspaceLanguage(ctx.db);
    const details = await agentDetails(
      ctx,
      actors.filter((actor) => actor.kind === "agent"),
    );
    return actors.map((actor) => ({
      ...publicActor(actor, money),
      recipientLanguage: resolvedActorLanguage(actor.language, workspace),
      ...details.get(actor.id),
      ...(has?.get(actor.id) ? { matched: has.get(actor.id) } : {}),
    }));
  },
});
const update = defineOp({
  name: "actor.update",
  mcp: "code-only",
  summary: "Edit an actor's profile.",
  kind: "write",
  positional: ["handle"],
  input: z.strictObject({
    handle: actorRef,
    newHandle: actorRef.optional().describe("New handle."),
    name: name.optional(),
    color,
    disabled: z.boolean().optional().describe("Disable or reenable the actor."),
    hourlyRateCents: cents
      .nullable()
      .optional()
      .describe("Person hourly billing rate in cents."),
    costRateCents: cents
      .nullable()
      .optional()
      .describe("Person hourly cost rate in cents."),
    dailyCapacityMinutes: capacity
      .nullable()
      .optional()
      .describe("Capacity per workday, or null for the workspace default."),
    slackUserId: z
      .string()
      .max(100)
      .nullable()
      .optional()
      .describe("Linked Slack user ID."),
  }),
  async handler(ctx, { handle, newHandle, disabled, ...values }) {
    const timeFields =
      values.hourlyRateCents !== undefined ||
      values.costRateCents !== undefined ||
      values.dailyCapacityMinutes !== undefined;
    const time = await isAreaOn(ctx.db, "time");
    if (timeFields) {
      if (!time) throw areaDisabled("time");
      await timeOwner(ctx);
    }
    if (values.slackUserId !== undefined && !(await isAreaOn(ctx.db, "slack")))
      throw areaDisabled("slack");
    const timeOnly =
      timeFields &&
      newHandle === undefined &&
      disabled === undefined &&
      values.name === undefined &&
      values.color === undefined &&
      values.slackUserId === undefined;
    if (!timeOnly) human(ctx);
    const actor = await getActor(ctx, handle, false);
    if (actor.removedAt) forbidden("Restore this actor through history first.");
    if (timeFields && actor.kind !== "human")
      validation("Choose a human actor for time rates and capacity.");
    if (
      !timeOnly &&
      actor.id !== ctx.actor.id &&
      actor.ownerId !== ctx.actor.id
    )
      owner(ctx);
    if (disabled && actor.role === "owner")
      conflict("The workspace owner cannot be disabled.");
    if (disabled !== undefined && actor.kind === "human") owner(ctx);
    const updated = await ctx.audit.update("actor", actor, {
      ...values,
      handle: newHandle,
      disabledAt:
        disabled === undefined ? undefined : disabled ? stamp(ctx) : null,
    });
    if (disabled && actor.kind === "agent")
      await rerouteUnavailableHandoffs(ctx, actor.id);
    return publicActor(updated, time && (await isTimeOwner(ctx)));
  },
});
const agent = defineOp({
  name: "agent.create",
  mcp: "code-only",
  summary: "Create an agent owned by a human.",
  kind: "write",
  positional: ["handle"],
  input: z.strictObject({
    handle: actorRef,
    name: name.optional(),
    owner: actorRef.optional().describe("Owner handle (defaults to me)."),
    color,
  }),
  async handler(ctx, { owner: ownerHandle, ...values }) {
    human(ctx);
    if (ownerHandle && ownerHandle !== ctx.actor.handle) owner(ctx);
    const person = ownerHandle ? await getActor(ctx, ownerHandle) : ctx.actor;
    if (person.kind !== "human")
      forbidden("An agent must belong to a human owner.");
    return publicActor(
      await ctx.audit.insert("actor", {
        ...values,
        name: values.name ?? values.handle,
        ownerId: person.id,
        kind: "agent",
      }),
      await isTimeOwner(ctx),
    );
  },
});

/** token.list's audience: a person's own and their agents' tokens; the workspace owner all. */
export const mayListTokens = (ctx: Pick<OpContext, "actor">, actor: Actor) =>
  ctx.actor.kind === "human" &&
  (actor.id === ctx.actor.id ||
    actor.ownerId === ctx.actor.id ||
    ctx.actor.role === "owner");

function tokenAccess(ctx: RunContext, actor: Actor) {
  if (mayListTokens(ctx, actor)) return;
  human(ctx);
  owner(ctx);
}
const tokenFields = {
  id: s.apiToken.id,
  actorId: s.apiToken.actorId,
  name: s.apiToken.name,
  prefix: s.apiToken.prefix,
  createdAt: s.apiToken.createdAt,
  lastUsedAt: s.apiToken.lastUsedAt,
  revokedAt: s.apiToken.revokedAt,
  appSession: s.apiToken.appSession,
};
const tokenCreate = defineOp({
  name: "token.create",
  mcp: "code-only",
  summary: "Mint a token and show it once.",
  kind: "write",
  positional: ["name"],
  input: z.strictObject({
    name,
    actor: actorRef.optional().describe("Token owner handle (defaults to me)."),
  }),
  async handler(ctx, input) {
    human(ctx);
    const actor = input.actor ? await getActor(ctx, input.actor) : ctx.actor;
    tokenAccess(ctx, actor);
    if (actor.removedAt) forbidden("Restore this actor through history first.");
    const token = `zk_${randomBytes(32).toString("base64url")}`;
    const { tokenHash: _hash, ...info } = await ctx.audit.insert("api_token", {
      actorId: actor.id,
      name: input.name,
      prefix: token.slice(0, 15),
      tokenHash: sha256(token).toString("hex"),
    });
    return { ...info, token };
  },
});
/**
 * The desktop app's sign-in: a token with a personal token's rights plus
 * connection.pair, connection.request and connection.decide (never on the
 * MCP endpoints). Only the desktop's own email-code verification mints one
 * (the web server calls this as that sign-in succeeds); no session or token
 * of any kind can, and token.create never sets the mark. It is listed and
 * revoked like any token.
 */
export async function mintAppSession(
  db: Db,
  userId: string,
  device: string,
  now = new Date(),
) {
  const place = device.trim().slice(0, 80) || "Desktop";
  return writeTransaction(db, async (tx) => {
    const actor = await actorForUser(tx, userId);
    if (actor?.kind !== "human" || actor.disabledAt || actor.removedAt)
      forbidden("This person may not sign in to the workspace.");
    const audit = new Audit(tx, {
      actorId: actor.id,
      via: "ui",
      at: now.toISOString(),
      op: "token.app-session",
      proposed: false,
    });
    const token = `zk_${randomBytes(32).toString("base64url")}`;
    const row = await audit.insert("api_token", {
      actorId: actor.id,
      name: `Desktop-App · ${place}`,
      prefix: token.slice(0, 15),
      tokenHash: sha256(token).toString("hex"),
      appSession: true,
    });
    await audit.flush(`Signed in the desktop app on ${place}.`);
    return { id: row.id, name: row.name, token };
  });
}
const tokenList = defineOp({
  name: "token.list",
  mcp: "code-only",
  summary: "List token metadata.",
  kind: "read",
  input: z.strictObject({
    actor: actorRef.optional().describe("Token owner handle (defaults to me)."),
    revoked: z.boolean().optional().describe("Include revoked tokens."),
  }),
  async handler(ctx, input) {
    human(ctx);
    const actor = input.actor
      ? await getActor(ctx, input.actor, false)
      : ctx.actor;
    tokenAccess(ctx, actor);
    if (actor.removedAt) found(undefined, "Actor");
    return ctx.db
      .select(tokenFields)
      .from(s.apiToken)
      .where(
        and(
          eq(s.apiToken.actorId, actor.id),
          input.revoked ? undefined : isNull(s.apiToken.revokedAt),
        ),
      )
      .orderBy(s.apiToken.createdAt);
  },
});
const tokenRevoke = defineOp({
  name: "token.revoke",
  mcp: "code-only",
  summary: "Revoke a token.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({ id: recordId.describe("Token ID."), dryRun }),
  async handler(ctx, { id, dryRun }) {
    human(ctx);
    const [row] = await ctx.db
      .select({ token: s.apiToken, actor: s.actor })
      .from(s.apiToken)
      .innerJoin(s.actor, eq(s.actor.id, s.apiToken.actorId))
      .where(eq(s.apiToken.id, id));
    const { token, actor } = found(row, "Token");
    tokenAccess(ctx, actor);
    const plan = new Deletion(ctx, id, dryRun);
    if (!token.revokedAt) {
      plan.add("deleted", "token access", [token.name], async () => {
        await ctx.audit.update(
          "api_token",
          token,
          { revokedAt: stamp(ctx) },
          true,
        );
        if (actor.kind === "agent")
          await rerouteUnavailableHandoffs(ctx, actor.id);
      });
      plan.irreversible(
        "API tokens cannot be reactivated. Create a new token if needed.",
      );
    }
    return {
      ...(await plan.finish("Revoked API token.")),
      revoked: !dryRun || !!token.revokedAt,
    };
  },
});

export const peopleOps = [
  me,
  list,
  update,
  agent,
  tokenCreate,
  tokenList,
  tokenRevoke,
] as const;
