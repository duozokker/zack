import { createHash, randomBytes } from "node:crypto";
import { resolveLanguage, t } from "@zack/i18n";
import {
  and,
  count,
  desc,
  eq,
  gt,
  isNotNull,
  isNull,
  lt,
  or,
} from "drizzle-orm";
import { z } from "zod";
import {
  type Access,
  accessLabels,
  accessLevels,
  capabilityLimit,
  harnessHooks,
  hookHarnesses,
  hookStates,
  levelOf,
  scopesFor,
  suggestedCapabilities,
} from "../access.ts";
import { type Db, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { Audit, type EventBus } from "../events.ts";
import {
  type AgentConnectedData,
  formatAgentConnected,
} from "../inbox-copy.ts";
import { languageOfActor } from "../language.ts";
import {
  isPairingCode,
  pairingLink,
  pairingMinutes,
  pairingPrompt,
} from "../pairing.ts";
import { configuredPush, type PushService, sendPush } from "../push.ts";
import { fieldLimits } from "../text-limits.ts";
import { harnessName } from "./agent-machines.ts";
import {
  type Actor,
  type DeviceRequest,
  defineOp,
  type GrantService,
  type OpContext,
  type RunContext,
} from "./define.ts";
import { actorRef, getActor, human, recordId, stamp } from "./fields.ts";
import { connectionAudience } from "./key-destinations.ts";

export { harnessName };

import { availableHandle, publicActor } from "./people.ts";
import { reopenInstallationHandoffs } from "./requests.ts";
import { visibleSessions } from "./sessions.ts";
import { connectionWakeStatus } from "./wake-status.ts";

/** Default approval span in days; `null` means until someone disconnects. */
// One approval per machine: a connection lasts until disconnected; a machine
// unused for 30 days loses its refresh token and asks again.
const defaultDays = null as 1 | 30 | 90 | null;

const access = z
  .enum(accessLevels)
  .describe(
    `What the agent may do: ${accessLevels.map((level) => `${level} = ${accessLabels[level].title}`).join(", ")}.`,
  );
const days = z
  .union([z.literal(1), z.literal(30), z.literal(90), z.null()])
  .describe("Days the approval holds (1, 30 or 90), or null for no end.");
const userCode = z
  .string()
  .trim()
  .regex(/^[A-Za-z0-9-]{4,24}$/)
  .describe("The code from the approval link (user_code).");
const authorization = z
  .string()
  .min(10)
  .max(8000)
  .describe(
    "The signed query of a browser authorization (the consent page's search string).",
  );

/**
 * How a grant (device code, authorization code, refresh token) is kept for
 * comparison: SHA-256, base64url, as Better Auth stores its tokens.
 */
export const grantDigest = (value: string) =>
  createHash("sha256").update(value).digest("base64url");

/** The device code behind a pending user code, for binding its approval. */
async function deviceGrant(db: Db, userCode: string) {
  const [row] = await db
    .select({ deviceCode: s.deviceCode.deviceCode })
    .from(s.deviceCode)
    .where(eq(s.deviceCode.userCode, userCode));
  return row?.deviceCode ?? null;
}

function grants(ctx: OpContext): GrantService {
  if (!ctx.grants)
    throw new Error("Agent connections need the web server's grant service.");
  return ctx.grants;
}
/** The signed-in app: a browser session, or the desktop app's own sign-in. */
function browser(ctx: OpContext) {
  human(ctx);
  if (ctx.via !== "ui" && !ctx.app)
    forbidden(
      "Only a signed-in person in the Zack app can approve an agent.",
      "Send the approval link to your human; agents never approve themselves.",
    );
}
function target(input: { code?: string; authorization?: string }) {
  if (!!input.code === !!input.authorization)
    validation("Pass either code (device link) or authorization (browser).");
  return input.code
    ? ({ kind: "device", code: input.code } as const)
    : ({ kind: "browser", query: input.authorization ?? "" } as const);
}
async function describeRequest(
  ctx: OpContext,
  request: ReturnType<typeof target>,
) {
  return request.kind === "device"
    ? grants(ctx).deviceRequest(request.code)
    : grants(ctx).authorizationRequest(request.query);
}

function expiry(ctx: OpContext, value: number | null) {
  return value === null
    ? null
    : new Date(ctx.now.getTime() + value * 86_400_000).toISOString();
}

/** Preselect the least a request asked for, never "admin". */
/**
 * What the approval page offers first: what was asked for, at most work, and
 * at most the previous level. Admin is always the human's own choice.
 */
function preselect(scopes: string[], previous?: Access | null): Access {
  const levels = [levelOf(scopes) ?? "work", "work", previous ?? "admin"];
  return accessLevels[
    Math.min(...levels.map((level) => accessLevels.indexOf(level as Access)))
  ];
}

async function myAgents(ctx: OpContext) {
  return ctx.db
    .select({ handle: s.actor.handle, name: s.actor.name })
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "agent"),
        eq(s.actor.ownerId, ctx.actor.id),
        isNull(s.actor.disabledAt),
      ),
    )
    .orderBy(s.actor.handle);
}

/**
 * Which of my agents a request most likely is: the one this installation
 * connected before, else a same-named one (preferably without a live
 * connection), so reconnecting never duplicates an agent.
 */
/**
 * My live connections whose client gave this name ("Codex auf werkbank-7"),
 * newest first: the same harness on the same machine, as far as the server
 * can tell. The name is the client's claim, so it only ever selects among
 * the person's own connections.
 */
async function sameMachineConnections(
  ctx: OpContext,
  clientName: string,
  agentId?: string,
) {
  return ctx.db
    .select({ connection: s.agentConnection, agent: s.actor })
    .from(s.agentConnection)
    .innerJoin(
      s.oauthClient,
      eq(s.oauthClient.clientId, s.agentConnection.clientId),
    )
    .innerJoin(s.actor, eq(s.actor.id, s.agentConnection.agentId))
    .where(
      and(
        eq(s.agentConnection.ownerId, ctx.actor.id),
        eq(s.oauthClient.name, clientName),
        isNull(s.agentConnection.revokedAt),
        isNull(s.actor.disabledAt),
        agentId ? eq(s.agentConnection.agentId, agentId) : undefined,
      ),
    )
    .orderBy(desc(s.agentConnection.createdAt));
}

/** The span the person chose for a connection, from its dates. */
function chosenDays(row: typeof s.agentConnection.$inferSelect) {
  if (!row.expiresAt) return null;
  const span =
    (Date.parse(row.expiresAt) - Date.parse(row.createdAt)) / 86_400_000;
  return ([1, 30, 90] as const).reduce((best, days) =>
    Math.abs(days - span) < Math.abs(best - span) ? days : best,
  );
}

async function likelyAgent(
  ctx: OpContext,
  info: DeviceRequest,
  harness: string,
) {
  // The same installation connected before (maybe since disconnected).
  const [existing] = await ctx.db
    .select({ connection: s.agentConnection, agent: s.actor })
    .from(s.agentConnection)
    .innerJoin(s.actor, eq(s.actor.id, s.agentConnection.agentId))
    .where(
      and(
        eq(s.agentConnection.clientId, info.clientId),
        eq(s.agentConnection.ownerId, ctx.actor.id),
        isNull(s.actor.disabledAt),
      ),
    )
    .orderBy(desc(s.agentConnection.createdAt))
    .limit(1);
  const agents = await myAgents(ctx);
  // Otherwise the agent this harness on this machine is connected as: a
  // fresh install pairing again is that agent, not a new one.
  const [sameMachine] =
    existing || !info.clientName
      ? []
      : await sameMachineConnections(ctx, info.clientName);
  // Otherwise a same-named agent of mine, preferably one without a live
  // connection, is most likely this one reinstalled: reconnecting must not
  // duplicate it.
  const idle =
    existing || sameMachine
      ? undefined
      : await Promise.all(
          agents
            .filter((agent) => agent.name === harness)
            .map(async (agent) => {
              const live = await ctx.db
                .select({ id: s.agentConnection.id })
                .from(s.agentConnection)
                .innerJoin(s.actor, eq(s.actor.id, s.agentConnection.agentId))
                .where(
                  and(
                    eq(s.actor.handle, agent.handle),
                    isNull(s.agentConnection.revokedAt),
                    or(
                      isNull(s.agentConnection.expiresAt),
                      gt(s.agentConnection.expiresAt, ctx.now.toISOString()),
                    ),
                  ),
                )
                .limit(1);
              return live.length ? null : agent.handle;
            }),
        ).then(
          // Else the same-named one: a new agent is one click away, a
          // duplicate is not.
          (handles) =>
            handles.find(Boolean) ??
            agents.find((agent) => agent.name === harness)?.handle,
        );
  return {
    existing,
    agents,
    suggested:
      existing?.agent.handle ?? sameMachine?.agent.handle ?? idle ?? null,
  };
}

async function replacementFor(ctx: OpContext, info: DeviceRequest) {
  const id = info.replacement?.connectionId;
  if (!id) return;
  return ctx.db.query.agentConnection.findFirst({
    where: and(
      eq(s.agentConnection.id, id),
      eq(s.agentConnection.ownerId, ctx.actor.id),
      isNull(s.agentConnection.revokedAt),
      isNotNull(s.agentConnection.issuedAt),
      or(
        isNull(s.agentConnection.expiresAt),
        gt(s.agentConnection.expiresAt, stamp(ctx)),
      ),
    ),
  });
}

const request = defineOp({
  name: "connection.request",
  mcp: "code-only",
  summary:
    "Show who asks to connect an agent (for the approval page; browser only).",
  kind: "read",
  input: z.strictObject({
    code: userCode.optional(),
    authorization: authorization.optional(),
  }),
  async handler(ctx, input) {
    browser(ctx);
    const info: DeviceRequest = await describeRequest(ctx, target(input));
    const harness = harnessName(info.clientName);
    const replacement = await replacementFor(ctx, info);
    const { existing, agents, suggested } = await likelyAgent(
      ctx,
      info,
      harness,
    );
    const replacementAgent = replacement
      ? (
          await ctx.db.query.actor.findFirst({
            where: and(
              eq(s.actor.id, replacement.agentId),
              isNull(s.actor.disabledAt),
            ),
          })
        )?.handle
      : undefined;
    const { replacement: _replacement, ...publicInfo } = info;
    return {
      ...publicInfo,
      replacementAgent,
      harness,
      suggestedName: harness,
      suggestedHandle: await availableHandle(
        `${harness}-${ctx.actor.handle}`,
        async (handle) =>
          !!(await ctx.db.query.actor.findFirst({
            where: eq(s.actor.handle, handle),
          })),
      ),
      agents,
      currentAgent: replacementAgent ?? suggested,
      access: preselect(
        info.requestedScopes,
        levelOf(replacement?.scopes ?? existing?.connection.scopes ?? []),
      ),
      days: defaultDays,
    };
  },
});

async function announce(
  ctx: RunContext,
  agent: Actor,
  info: DeviceRequest,
  level: Access,
) {
  const owners = await ctx.db
    .select()
    .from(s.actor)
    .where(
      and(
        eq(s.actor.kind, "human"),
        eq(s.actor.role, "owner"),
        isNull(s.actor.disabledAt),
      ),
    );
  const data: AgentConnectedData = {
    kind: "connected",
    actorName: ctx.actor.name,
    harness: harnessName(info.clientName),
    agentHandle: agent.handle,
    level,
  };
  // The approver gets a record too: a phished approval shows up on every
  // device they use. Workspace owners also get a push.
  const people = [
    ctx.actor,
    ...owners.filter((person) => person.id !== ctx.actor.id),
  ];
  for (const person of people) {
    const personLanguage = await languageOfActor(ctx.db, person);
    await ctx.audit.insert("inbox_item", {
      actorId: person.id,
      kind: "agent_connected",
      title: formatAgentConnected(data, personLanguage),
      meta: data,
    });
    const push = ctx.push ?? configuredPush;
    if (push && person.id !== ctx.actor.id)
      ctx.afterCommit.push((db) =>
        sendPush(db, push, person.id, (language) => ({
          title: t(language, "serverPush.agentConnectedTitle"),
          body: formatAgentConnected(data, language),
          path: "/agents",
          tag: `zack-agent-${agent.id}`,
        })),
      );
  }
}

/**
 * The one way a connection is made, for the approval page and the pairing
 * code alike: pick or create the agent, replace this client's previous
 * connection (its tokens end), record the new one, let Better Auth mint the
 * chosen scope plus refresh, and tell the approver and the workspace owners.
 */
async function connect<T>(
  ctx: RunContext,
  info: DeviceRequest,
  choice: {
    agent?: string;
    name?: string;
    level: Access;
    days: 1 | 30 | 90 | null;
  },
  approve: (scope: string) => Promise<T>,
  /** The exact grant this approval is for, known once approved. */
  grant: (result: T) => Promise<string | null> | string | null,
  /**
   * Pairing: the connection stays pending (unlisted, unusable, unannounced)
   * until its tokens are issued and the exchange finishes.
   */
  pending = false,
) {
  let agent: Actor;
  if (choice.agent) {
    agent = await getActor(ctx, choice.agent);
    if (agent.kind !== "agent" || agent.ownerId !== ctx.actor.id)
      forbidden("Choose one of your own agents.");
    // A runner set up by this connect takes only its person's work until
    // they choose otherwise on the Agents page.
    if (!agent.workFrom)
      agent = await ctx.audit.update("actor", agent, { workFrom: "owner" });
  } else {
    const name = choice.name ?? harnessName(info.clientName);
    agent = await ctx.audit.insert("actor", {
      kind: "agent",
      ownerId: ctx.actor.id,
      workFrom: "owner",
      name,
      handle: await availableHandle(
        `${name}-${ctx.actor.handle}`,
        async (handle) =>
          !!(await ctx.db.query.actor.findFirst({
            where: eq(s.actor.handle, handle),
          })),
      ),
    });
  }
  // One active connection per client and person, and per agent and
  // harness on one machine: approving or pairing again replaces it.
  const replacement = await replacementFor(ctx, info);
  const replaces =
    replacement?.agentId === agent.id && replacement.clientId !== info.clientId
      ? replacement
      : undefined;
  const previous = [
    ...(await ctx.db
      .select()
      .from(s.agentConnection)
      .where(
        and(
          eq(s.agentConnection.clientId, info.clientId),
          eq(s.agentConnection.ownerId, ctx.actor.id),
          isNull(s.agentConnection.revokedAt),
        ),
      )),
    ...(info.clientName
      ? await sameMachineConnections(ctx, info.clientName, agent.id).then(
          (rows) => rows.map(({ connection }) => connection),
        )
      : []),
  ]
    .filter(
      (row, index, rows) => rows.findIndex(({ id }) => id === row.id) === index,
    )
    .filter(({ id }) => id !== replaces?.id)
    .sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  // Its tokens end too: credentials never carry over to the new approval.
  for (const row of previous) await disconnect(ctx, row);
  // What the person chose for the one it replaces stays. A pairing has no
  // choice of its own; an approval page keeps the level and span picked
  // there.
  const earlier = replaces ?? previous[0];
  const level = (pending && earlier && levelOf(earlier.scopes)) || choice.level;
  const days = pending && earlier ? chosenDays(earlier) : choice.days;
  const connection = await ctx.audit.insert("agent_connection", {
    clientId: info.clientId,
    ownerId: ctx.actor.id,
    agentId: agent.id,
    scopes: scopesFor(level),
    replacesConnection: replaces?.id,
    expiresAt: expiry(ctx, days),
    wakeEnabled: earlier?.wakeEnabled ?? true,
    capabilities: earlier?.capabilities ?? [],
    hooks: harnessHooks(earlier?.hooks ?? {}),
  });
  if (!replaces && earlier && earlier.agentId === agent.id) {
    await ctx.db
      .update(s.harnessSession)
      .set({ connectionId: connection.id, state: "replacing" })
      .where(eq(s.harnessSession.connectionId, earlier.id));
  }
  // Tokens carry the hierarchy explicitly, plus refresh.
  const result = await approve(
    [...scopesFor(level), "offline_access"].join(" "),
  );
  // Each approval is bound to its own grant: tokens for an older grant of
  // the same client never come out bound to this connection. Not audited:
  // the event log keeps no grant material.
  const value = await grant(result);
  if (!value) conflict("The approval has no grant to bind; start again.");
  await ctx.db
    .update(s.agentConnection)
    .set({ grantHash: grantDigest(value) })
    .where(eq(s.agentConnection.id, connection.id));
  if (!pending) await announce(ctx, agent, info, level);
  return { agent, connection, result, level };
}

const decide = defineOp({
  name: "connection.decide",
  mcp: "code-only",
  summary: "Approve or decline an agent's connection request (browser only).",
  kind: "write",
  input: z.strictObject({
    code: userCode.optional(),
    authorization: authorization.optional(),
    decision: z.enum(["approve", "decline"]).describe("Approve or decline."),
    agent: actorRef
      .optional()
      .describe("Reconnect this existing agent of mine instead of a new one."),
    name: z
      .string()
      .trim()
      .min(1)
      .max(fieldLimits.connectionName)
      .optional()
      .describe("Name for a new agent (default: the harness name)."),
    access: access.optional(),
    days: days.optional(),
  }),
  async handler(ctx, input) {
    browser(ctx);
    const request = target(input);
    // A browser authorization returns to the agent's client through the
    // browser that consents; its code is bound to that browser's session.
    if (request.kind === "browser" && ctx.app)
      forbidden(
        "Diese Anfrage bestätigst du im Browser: Öffne dort den Link deines Agents.",
        "Only the web app can decide a browser authorization; the desktop app decides codes.",
      );
    const service = grants(ctx);
    if (input.decision === "decline") {
      const redirect =
        request.kind === "device"
          ? await service
              .decideDevice(request.code, { approve: false }, ctx.db)
              .then(() => null)
          : await service.decideAuthorization(request.query, {
              approve: false,
            });
      return { decision: "declined" as const, redirect };
    }
    const info = await describeRequest(ctx, request);
    if (info.status !== "pending")
      conflict("This request was already decided. Start a new one.");
    const level = input.access ?? preselect(info.requestedScopes);
    const {
      agent,
      connection,
      result: { redirect },
    } = await connect(
      ctx,
      info,
      {
        agent: input.agent,
        name: input.name,
        level,
        days: input.days === undefined ? defaultDays : input.days,
      },
      async (scope) =>
        request.kind === "device"
          ? {
              redirect: null,
              grant: await service.decideDevice(
                request.code,
                { approve: true, scope },
                ctx.db,
              ),
            }
          : await service
              .decideAuthorization(request.query, { approve: true, scope })
              .then((redirect) => ({
                redirect,
                grant: URL.parse(redirect)?.searchParams.get("code") ?? null,
              })),
      ({ grant }) => grant,
    );
    return {
      decision: "approved" as const,
      redirect,
      agent: publicActor(agent, false),
      connection: {
        id: connection.id,
        access: level,
        expiresAt: connection.expiresAt,
      },
    };
  },
});

function view(
  row: typeof s.agentConnection.$inferSelect,
  agent: Actor,
  owner: Actor,
  client: { name: string | null; clientId: string },
) {
  return {
    id: row.id,
    agent: agent.handle,
    agentName: agent.name,
    workFrom: agent.workFrom ?? "anyone",
    wakeEnabled: row.wakeEnabled,
    agentWakeEnabled: agent.wakeEnabled,
    owner: owner.handle,
    client: client.name,
    verifiedHost: verifiedHost(client.clientId),
    access: levelOf(row.scopes),
    scopes: row.scopes,
    capabilities: row.capabilities,
    hooks: harnessHooks(row.hooks),
    createdAt: row.createdAt,
    lastUsedAt: row.lastUsedAt,
    expiresAt: row.expiresAt,
    revokedAt: row.revokedAt,
  };
}

/** A Client ID Metadata Document URL proves its host; anything else is a claim. */
export function verifiedHost(clientId: string) {
  const url = URL.parse(clientId);
  return url?.protocol === "https:" ? url.hostname : null;
}

const list = defineOp({
  name: "connection.list",
  mcp: "code-only",
  summary: "List agent connections and recent sessions.",
  kind: "read",
  input: z.strictObject({
    agent: actorRef.optional().describe("Only this agent's connections."),
    ended: z
      .boolean()
      .optional()
      .describe("Include revoked and expired connections."),
  }),
  async handler(ctx, input) {
    const agentActor = s.actor;
    const rows = await ctx.db
      .select({
        connection: s.agentConnection,
        agent: agentActor,
        client: { name: s.oauthClient.name, clientId: s.oauthClient.clientId },
        pairing: s.pairingCode.id,
      })
      .from(s.agentConnection)
      .innerJoin(agentActor, eq(agentActor.id, s.agentConnection.agentId))
      .innerJoin(
        s.oauthClient,
        eq(s.oauthClient.clientId, s.agentConnection.clientId),
      )
      .leftJoin(
        s.pairingCode,
        eq(s.pairingCode.connectionId, s.agentConnection.id),
      )
      .where(
        and(
          connectionAudience(ctx),
          input.agent ? eq(agentActor.handle, input.agent) : undefined,
          // A pending connection is nobody's yet: its tokens are not out.
          isNotNull(s.agentConnection.issuedAt),
          input.ended
            ? undefined
            : and(
                isNull(s.agentConnection.revokedAt),
                or(
                  isNull(s.agentConnection.expiresAt),
                  gt(s.agentConnection.expiresAt, stamp(ctx)),
                ),
              ),
        ),
      )
      .orderBy(desc(s.agentConnection.createdAt));
    const owners = new Map(
      (
        await ctx.db.select().from(s.actor).where(eq(s.actor.kind, "human"))
      ).map((person) => [person.id, person]),
    );
    const sessions = await visibleSessions(ctx);
    const wake = await connectionWakeStatus(ctx);
    return rows.map(({ connection, agent, client, pairing }) => ({
      wakeStatus: wake.get(connection.id)?.reason ?? null,
      sessions: sessions.filter((row) => row.connectionId === connection.id),
      ...view(
        connection,
        agent,
        found(owners.get(connection.ownerId), "Owner"),
        client,
      ),
      // Made by a copied prompt (its `connection.pair` id), else null.
      pairing,
    }));
  },
});

async function manage(ctx: OpContext, id: string) {
  human(ctx);
  const [row] = await ctx.db
    .select()
    .from(s.agentConnection)
    .where(eq(s.agentConnection.id, id));
  const connection = found(row, "Connection");
  if (connection.ownerId !== ctx.actor.id && ctx.actor.role !== "owner")
    forbidden(
      "Only the person who approved it or the workspace owner can change this connection.",
    );
  return connection;
}

const update = defineOp({
  name: "connection.update",
  mcp: "code-only",
  summary: "Set access, expiry, capabilities or waking.",
  kind: "write",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.describe("Connection ID."),
    access: access.optional(),
    days: days.optional(),
    capabilities: z
      .array(z.string().trim().min(1).max(capabilityLimit.length))
      .max(capabilityLimit.items)
      .optional()
      .describe(
        `What the agent can do from this machine, in plain words (e.g. ${suggestedCapabilities.slice(0, 3).join(", ")}). Replaces the list.`,
      ),
    wakeCheck: z
      .strictObject({
        version: z.string().max(80),
        refreshFailed: z.boolean().optional(),
        runnerExpected: z.boolean(),
        daemon: z.boolean().optional(),
      })
      .optional(),
    wakeEnabled: z.boolean().optional(),
    agentWakeEnabled: z.boolean().optional(),
    workFrom: z
      .enum(["owner", "anyone"])
      .optional()
      .describe(
        "Whose assigned tasks the agent's runner starts: only its person's (owner) or any member's (anyone).",
      ),
    hooks: z
      .partialRecord(
        z.enum(Object.keys(hookHarnesses) as [keyof typeof hookHarnesses]),
        z.enum(hookStates),
      )
      .optional()
      .describe(
        "Per harness, whether it will run Zack's hooks here: ready, review (waits for the person's approval in the harness) or unknown. Merged into the stored map. Reported by zack connect and zack doctor.",
      ),
  }),
  async handler(
    ctx,
    {
      id,
      access: level,
      days: span,
      capabilities,
      workFrom,
      hooks,
      wakeCheck,
      wakeEnabled,
      agentWakeEnabled,
    },
  ) {
    // An agent may declare its own capabilities and hook status; everything
    // else is the human's.
    const own = id === ctx.connectionId;
    const connection =
      own &&
      level === undefined &&
      span === undefined &&
      !workFrom &&
      wakeEnabled === undefined &&
      agentWakeEnabled === undefined
        ? found(
            (
              await ctx.db
                .select()
                .from(s.agentConnection)
                .where(eq(s.agentConnection.id, id))
            )[0],
            "Connection",
          )
        : await manage(ctx, id);
    if (connection.revokedAt) conflict("This connection was disconnected.");
    if (
      level === undefined &&
      span === undefined &&
      !capabilities &&
      !workFrom &&
      !hooks &&
      !wakeCheck &&
      wakeEnabled === undefined &&
      agentWakeEnabled === undefined
    )
      validation("Pass access, days, capabilities, workFrom or hooks.");
    if (wakeCheck && !own)
      forbidden("Only this installation can report its wake status.");
    if (workFrom || agentWakeEnabled !== undefined) {
      const [agent] = await ctx.db
        .select()
        .from(s.actor)
        .where(eq(s.actor.id, connection.agentId));
      if (agent)
        await ctx.audit.update("actor", agent, {
          workFrom,
          wakeEnabled: agentWakeEnabled,
        });
    }
    const updated = await ctx.audit.update("agent_connection", connection, {
      scopes: level === undefined ? undefined : scopesFor(level),
      expiresAt: span === undefined ? undefined : expiry(ctx, span),
      capabilities: capabilities && [...new Set(capabilities)],
      wakeEnabled,
      hooks:
        hooks || wakeCheck
          ? {
              ...(wakeCheck && hooks
                ? {
                    workerId: connection.hooks.workerId,
                    resume: connection.hooks.resume,
                  }
                : connection.hooks),
              ...hooks,
              ...(wakeCheck && { wakeCheck }),
            }
          : undefined,
    });
    return {
      id,
      access: levelOf(updated.scopes),
      expiresAt: updated.expiresAt,
      capabilities: updated.capabilities,
      hooks: harnessHooks(updated.hooks),
      wakeEnabled: updated.wakeEnabled,
      agentWakeEnabled,
      ...(workFrom ? { workFrom } : {}),
    };
  },
});

export async function disconnect(
  ctx: RunContext,
  connection: typeof s.agentConnection.$inferSelect,
) {
  if (connection.revokedAt) return;
  await ctx.audit.update("agent_connection", connection, {
    revokedAt: stamp(ctx),
  });
  await reopenInstallationHandoffs(ctx, connection.id);
  const [owner] = await ctx.db
    .select()
    .from(s.actor)
    .where(eq(s.actor.id, connection.ownerId));
  if (owner?.userId)
    await grants(ctx).revoke(connection.clientId, owner.userId);
}

const revoke = defineOp({
  name: "connection.revoke",
  mcp: "code-only",
  summary:
    "Disconnect one agent connection, or all of mine, at once. An agent may disconnect its own.",
  kind: "destructive",
  positional: ["id"],
  input: z.strictObject({
    id: recordId.optional().describe("Connection ID."),
    all: z
      .literal(true)
      .optional()
      .describe("Disconnect every active connection I approved."),
  }),
  async handler(ctx, { id, all }) {
    if (!id === !all) validation("Pass id, or all: true.");
    if (id && id === ctx.connectionId) {
      // An agent may always disconnect itself (`zack logout`).
      const [own] = await ctx.db
        .select()
        .from(s.agentConnection)
        .where(eq(s.agentConnection.id, id));
      await disconnect(ctx, found(own, "Connection"));
      return { revoked: [id] };
    }
    if (id) {
      await disconnect(ctx, await manage(ctx, id));
      return { revoked: [id] };
    }
    human(ctx);
    const rows = await ctx.db
      .select()
      .from(s.agentConnection)
      .where(
        and(
          eq(s.agentConnection.ownerId, ctx.actor.id),
          isNull(s.agentConnection.revokedAt),
        ),
      );
    for (const row of rows) await disconnect(ctx, row);
    return { revoked: rows.map((row) => row.id) };
  },
});

// ---------------------------------------------------------------- pairing

const pairingHash = (code: string) =>
  createHash("sha256").update(code).digest("hex");
/** Open codes per person; more means something is copying in a loop. */
const pairingOpen = 20;
/** Used codes are kept this long so a late second use is still caught. */
const pairingMemoryDays = 30;

const pair = defineOp({
  name: "connection.pair",
  mcp: "code-only",
  summary:
    "Create a single-use connect prompt for one of my agents (valid ten minutes; copying it approves the agent with work access).",
  kind: "write",
  input: z.strictObject({}),
  async handler(ctx) {
    // Copying in the signed-in app is the approval; a token cannot stand in.
    browser(ctx);
    const now = ctx.now.getTime();
    await ctx.db
      .delete(s.pairingCode)
      .where(
        and(
          eq(s.pairingCode.ownerId, ctx.actor.id),
          or(
            and(
              isNull(s.pairingCode.usedAt),
              lt(s.pairingCode.expiresAt, ctx.now.toISOString()),
            ),
            lt(
              s.pairingCode.createdAt,
              new Date(now - pairingMemoryDays * 86_400_000).toISOString(),
            ),
          ),
        ),
      );
    const [open] = await ctx.db
      .select({ value: count() })
      .from(s.pairingCode)
      .where(
        and(
          eq(s.pairingCode.ownerId, ctx.actor.id),
          isNull(s.pairingCode.usedAt),
        ),
      );
    if ((open?.value ?? 0) >= pairingOpen)
      conflict(
        "Zu viele offene Verbindungs-Prompts. Warte ein paar Minuten und kopier dann neu.",
      );
    const code = `zp_${randomBytes(24).toString("base64url")}`;
    const [row] = await ctx.db
      .insert(s.pairingCode)
      .values({
        ownerId: ctx.actor.id,
        codeHash: pairingHash(code),
        expiresAt: new Date(now + pairingMinutes * 60_000).toISOString(),
      })
      .returning();
    return {
      id: row.id,
      code,
      link: ctx.origin ? pairingLink(ctx.origin) : null,
      prompt: ctx.origin ? pairingPrompt(ctx.origin, code) : null,
      expiresAt: row.expiresAt,
    };
  },
});

/** Where a code stands, before any work is spent on it. */
export async function pairingState(db: Db, code: string) {
  const [row] = await db
    .select({
      own: s.actor.language,
      workspace: s.workspaceSettings.defaultLanguage,
      usedAt: s.pairingCode.usedAt,
      expiresAt: s.pairingCode.expiresAt,
    })
    .from(s.pairingCode)
    .innerJoin(s.actor, eq(s.actor.id, s.pairingCode.ownerId))
    .leftJoin(
      s.workspaceSettings,
      eq(s.workspaceSettings.id, s.workspaceSettingsId),
    )
    .where(eq(s.pairingCode.codeHash, pairingHash(code)));
  return {
    language: row ? resolveLanguage(row) : undefined,
    state: !row
      ? "unknown"
      : row.usedAt
        ? "used"
        : Date.parse(row.expiresAt) <= Date.now()
          ? "expired"
          : "open",
  } as const;
}

export type PairingResult =
  | {
      state: "connected";
      agent: Actor;
      connection: typeof s.agentConnection.$inferSelect;
      level: Access;
      /**
       * Call once the tokens exist (true) or could not be made (false).
       * Resolves true only if the same connection is still eligible: then
       * it is issued and announced. False: it was ended, hand out nothing.
       */
      finish: (issued: boolean) => Promise<boolean>;
    }
  | { state: "unknown" | "expired" | "reused" };

type PairingRuntime = {
  db: Db;
  bus?: EventBus;
  grants: GrantService;
  push?: PushService;
  origin?: string;
};

/** A write on behalf of the person who copied the code. */
function ownerRun(
  runtime: PairingRuntime,
  db: Db,
  owner: Actor,
  afterCommit: RunContext["afterCommit"],
) {
  const now = new Date();
  const audit = new Audit(db, {
    actorId: owner.id,
    via: "api",
    op: "connection.pair",
    proposed: false,
    at: now.toISOString(),
  });
  const ctx: RunContext = {
    db,
    bus: runtime.bus,
    grants: runtime.grants,
    push: runtime.push,
    origin: runtime.origin,
    actor: owner,
    via: "api",
    now,
    audit,
    afterCommit,
  };
  return { ctx, audit, now };
}

function settle(
  runtime: PairingRuntime,
  audit: Audit,
  afterCommit: RunContext["afterCommit"],
) {
  runtime.bus?.publish(audit.events);
  for (const job of afterCommit)
    void job(runtime.db).catch(() =>
      console.error("Zack background job failed."),
    );
}

/**
 * Exchanges a pairing code for a connection, on behalf of the person who
 * copied it. `userCode` is a pending device request of the exchanging
 * client (the web layer starts it); this approves it exactly as the
 * approval page would. A code is good once: the first second use ends the
 * connection the first one made and tells its owner; later ones change
 * nothing.
 */
export async function redeemPairing(
  runtime: PairingRuntime,
  code: string,
  userCode: string,
): Promise<PairingResult> {
  if (!isPairingCode(code)) return { state: "unknown" };
  const afterCommit: RunContext["afterCommit"] = [];
  type Outcome =
    | {
        result: { state: "unknown" | "expired" | "reused" };
        audit?: Audit;
      }
    | {
        result: Omit<Extract<PairingResult, { state: "connected" }>, "finish">;
        audit: Audit;
        owner: Actor;
        info: DeviceRequest;
      };
  const outcome = await writeTransaction<Outcome>(runtime.db, async (db) => {
    const [row] = await db
      .select()
      .from(s.pairingCode)
      .where(eq(s.pairingCode.codeHash, pairingHash(code)))
      .for("update");
    if (!row) return { result: { state: "unknown" } as const };
    const [owner] = await db
      .select()
      .from(s.actor)
      .where(
        and(
          eq(s.actor.id, row.ownerId),
          eq(s.actor.kind, "human"),
          isNull(s.actor.disabledAt),
          isNotNull(s.actor.userId),
        ),
      );
    if (!owner) return { result: { state: "unknown" } as const };
    const { ctx, audit, now } = ownerRun(runtime, db, owner, afterCommit);
    if (row.usedAt) {
      if (row.replayedAt) return { result: { state: "reused" } as const };
      await db
        .update(s.pairingCode)
        .set({ replayedAt: now.toISOString() })
        .where(eq(s.pairingCode.id, row.id));
      await reusedPairing(ctx, row.connectionId);
      await audit.flush("Ended a connection whose prompt was used twice");
      return { result: { state: "reused" } as const, audit };
    }
    if (Date.parse(row.expiresAt) <= now.getTime())
      return { result: { state: "expired" } as const };
    const info = await pendingDevice(db, userCode);
    if (!info)
      conflict("The device request is gone; start the exchange again.");
    await db
      .update(s.pairingCode)
      .set({ usedAt: now.toISOString() })
      .where(eq(s.pairingCode.id, row.id));
    const harness = harnessName(info.clientName);
    const { suggested } = await likelyAgent(ctx, info, harness);
    const { agent, connection, level } = await connect(
      ctx,
      info,
      { agent: suggested ?? undefined, level: "work", days: defaultDays },
      async (scope) => {
        // What Better Auth's deviceApprove does, for the person who copied
        // the code instead of a browser session.
        const approved = await db
          .update(s.deviceCode)
          .set({ status: "approved", userId: owner.userId, scope })
          .where(
            and(
              eq(s.deviceCode.userCode, userCode),
              eq(s.deviceCode.status, "pending"),
              gt(s.deviceCode.expiresAt, now),
            ),
          )
          .returning({ id: s.deviceCode.id });
        if (!approved.length) conflict("The device request expired.");
      },
      () => deviceGrant(db, userCode),
      true,
    );
    await db
      .update(s.pairingCode)
      .set({ connectionId: connection.id })
      .where(eq(s.pairingCode.id, row.id));
    await audit.flush("Connected an agent with a copied prompt");
    return {
      result: { state: "connected" as const, agent, connection, level },
      audit,
      owner,
      info,
    };
  });
  if (!("owner" in outcome)) {
    if (outcome.audit) settle(runtime, outcome.audit, afterCommit);
    return outcome.result;
  }
  const { owner, info, result, audit: first } = outcome;
  let finished: Promise<boolean> | undefined;
  /**
   * Inside one transaction: the same connection must still be live and its
   * code not replayed. Only then is it issued (listed, usable) and
   * announced; otherwise it is ended, its tokens are dropped, and the caller
   * hands out nothing.
   */
  const finish = (issued: boolean) => {
    finished ??= (async () => {
      const jobs: RunContext["afterCommit"] = [];
      const { ok, audit } = await writeTransaction(runtime.db, async (db) => {
        const { ctx, audit, now } = ownerRun(runtime, db, owner, jobs);
        const [current] = await db
          .select()
          .from(s.agentConnection)
          .where(eq(s.agentConnection.id, result.connection.id))
          .for("update");
        const [code] = await db
          .select({ replayedAt: s.pairingCode.replayedAt })
          .from(s.pairingCode)
          .where(eq(s.pairingCode.connectionId, result.connection.id))
          .for("update");
        const eligible =
          issued && !!current && !current.revokedAt && !code?.replayedAt;
        if (eligible) {
          await db
            .update(s.agentConnection)
            .set({ issuedAt: now.toISOString() })
            .where(eq(s.agentConnection.id, current.id));
          await announce(ctx, result.agent, info, result.level);
          await audit.flush(
            "Announced an agent connected with a copied prompt",
          );
          return { ok: true, audit };
        }
        if (current && !current.revokedAt) await disconnect(ctx, current);
        // Tokens minted before a replay or revocation landed end too.
        else if (owner.userId)
          await grants(ctx).revoke(result.connection.clientId, owner.userId);
        await audit.flush(
          "Ended a connection whose tokens were not handed out",
        );
        return { ok: false, audit };
      });
      settle(runtime, first, afterCommit);
      settle(runtime, audit, jobs);
      return ok;
    })();
    return finished;
  };
  return { ...result, finish };
}

/** A device request as the approval page would describe it, unclaimed. */
async function pendingDevice(
  db: Db,
  userCode: string,
): Promise<DeviceRequest | null> {
  const [row] = await db
    .select({ device: s.deviceCode, name: s.oauthClient.name })
    .from(s.deviceCode)
    .innerJoin(
      s.oauthClient,
      eq(s.oauthClient.clientId, s.deviceCode.oauthClientId),
    )
    .where(
      and(
        eq(s.deviceCode.userCode, userCode),
        eq(s.deviceCode.status, "pending"),
        isNull(s.deviceCode.userId),
      ),
    );
  if (!row?.device.oauthClientId) return null;
  return {
    clientId: row.device.oauthClientId,
    clientName: row.name?.trim().slice(0, 80) || null,
    verifiedHost: null,
    requestedScopes: (row.device.scope ?? "").split(/\s+/).filter(Boolean),
    requestedAt: null,
    expiresAt: row.device.expiresAt.toISOString(),
    ip: row.device.requestIp,
    userAgent: row.device.requestAgent,
    status: "pending",
  };
}

/**
 * A code used twice was copied by someone else too: end what the first use
 * made (the owner reconnects with a fresh prompt) and say so everywhere.
 */
async function reusedPairing(ctx: RunContext, connectionId: string | null) {
  const [row] = connectionId
    ? await ctx.db
        .select({ connection: s.agentConnection, agent: s.actor })
        .from(s.agentConnection)
        .innerJoin(s.actor, eq(s.actor.id, s.agentConnection.agentId))
        .where(eq(s.agentConnection.id, connectionId))
    : [];
  if (row && !row.connection.revokedAt) await disconnect(ctx, row.connection);
  const data: AgentConnectedData = {
    kind: "reused_pairing",
    agentHandle: row?.agent.handle ?? null,
  };
  const actorLanguage = await languageOfActor(ctx.db, ctx.actor);
  await ctx.audit.insert("inbox_item", {
    actorId: ctx.actor.id,
    kind: "agent_connected",
    title: formatAgentConnected(data, actorLanguage),
    meta: data,
  });
  const push = ctx.push ?? configuredPush;
  if (push)
    ctx.afterCommit.push((db) =>
      sendPush(db, push, ctx.actor.id, (language) => ({
        title: t(language, "serverPush.agentDisconnectedTitle"),
        body: formatAgentConnected(data, language),
        path: "/agents",
        tag: `zack-pairing-${connectionId ?? "reused"}`,
      })),
    );
}

export const connectionOps = [
  request,
  decide,
  list,
  update,
  revoke,
  pair,
] as const;
