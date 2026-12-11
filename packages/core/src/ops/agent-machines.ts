import {
  and,
  desc,
  eq,
  gt,
  inArray,
  isNotNull,
  isNull,
  max,
  or,
} from "drizzle-orm";
import { isAreaOn } from "../areas.ts";
import {
  agentConnection,
  harnessSession,
  oauthClient,
  worker,
} from "../db/schema.ts";
import { validation } from "../errors.ts";
import type { Actor, OpContext } from "./define.ts";
import { workerTtl } from "./handoff-work.ts";
import {
  canPickUp,
  connectionAudience,
  connectionsFor,
  machineName,
  shortMachineName,
} from "./key-destinations.ts";

/** worker.list's audience: an agent sees its own workers, people all. */
export const workerAudience = (ctx: Pick<OpContext, "actor">) =>
  ctx.actor.kind === "agent" ? eq(worker.agentId, ctx.actor.id) : undefined;

/** "Claude Code auf toni-mbp" → "Claude Code". */
export function harnessName(clientName: string | null) {
  const name = (clientName ?? "")
    .split(/\s+(?:auf|on|@)\s+/)[0]
    .replace(/[^\p{L}\p{N} ._-]/gu, "")
    .trim()
    .slice(0, 40);
  return name || "Agent";
}

/** The host a connection's label names, as key releases read it. */
const hostOf = (label: string | null) => machineName(label, true);

/** A machine named in an address: what `connection.list` shows. */
const machinePattern = /^[A-Za-z0-9][A-Za-z0-9._-]{0,119}$/;

/** `handle` or `handle@machine`. */
export function splitAddress(address: string) {
  const at = address.indexOf("@", 1);
  const handle = (at < 0 ? address : address.slice(0, at)).replace(/^@/, "");
  const machine = at < 0 ? null : address.slice(at + 1);
  if (machine !== null && !machinePattern.test(machine))
    validation(
      "Name a machine as handle@machine, as connection.list shows it.",
    );
  return { handle, machine };
}

/**
 * `handle@machine` names one installation: the agent's writable CLI
 * connection whose label names that host (case-folded; a short name only
 * when exactly one installation has it). Only connections the caller could
 * list (connection.list's audience) are candidates, so a machine it cannot
 * list fails exactly like one that does not exist.
 */
export async function resolveInstallation(
  ctx: OpContext,
  agent: Actor,
  name: string,
) {
  const rows = agent.ownerId
    ? (
        await connectionsFor(
          ctx.db,
          ctx.now,
          agent.ownerId,
          undefined,
          connectionAudience(ctx),
        )
      )
        .filter(
          (row) =>
            row.agentId === agent.id &&
            canPickUp(row) &&
            (row.softwareId === "zack-cli" || row.softwareId === "zack-pair"),
        )
        .map((row) => ({ id: row.id, host: hostOf(row.machine) }))
    : [];
  const wanted = name.trim().toLowerCase();
  const full = rows.filter((row) => row.host === wanted);
  const hits = full.length
    ? full
    : rows.filter((row) => row.host && shortMachineName(row.host) === wanted);
  if (hits.length === 1 && hits[0].host)
    return { connectionId: hits[0].id, machine: hits[0].host };
  const known = [
    ...new Set(rows.flatMap((row) => (row.host ? [row.host] : []))),
  ].sort();
  validation(
    `@${agent.handle} has ${hits.length ? `${hits.length} installations` : "no installation you can address"} on ${name}. Machines you can address: ${known.join(", ") || "none"} (connection.list).`,
  );
}

/**
 * Where an agent can be reached, as this caller could list it: live
 * connections through connection.list's audience (with the machine and
 * harness their client named), workers through worker.list's and only
 * with Runner on. Newest use first.
 */
export async function agentMachines(ctx: OpContext, agentIds: string[]) {
  if (!agentIds.length) return [];
  const connections = await ctx.db
    .select({
      agentId: agentConnection.agentId,
      client: oauthClient.name,
      lastUsedAt: agentConnection.lastUsedAt,
    })
    .from(agentConnection)
    .innerJoin(oauthClient, eq(oauthClient.clientId, agentConnection.clientId))
    .where(
      and(
        inArray(agentConnection.agentId, agentIds),
        isNotNull(agentConnection.issuedAt),
        isNull(agentConnection.revokedAt),
        or(
          isNull(agentConnection.expiresAt),
          gt(agentConnection.expiresAt, ctx.now.toISOString()),
        ),
        connectionAudience(ctx),
      ),
    )
    .orderBy(desc(agentConnection.lastUsedAt));
  const sessions = await ctx.db
    .select({
      agentId: agentConnection.agentId,
      machine: harnessSession.machine,
      harness: harnessSession.harness,
      lastSeen: max(harnessSession.lastSeen),
    })
    .from(harnessSession)
    .innerJoin(
      agentConnection,
      eq(agentConnection.id, harnessSession.connectionId),
    )
    .where(
      and(
        inArray(agentConnection.agentId, agentIds),
        isNull(agentConnection.revokedAt),
        or(
          isNull(agentConnection.expiresAt),
          gt(agentConnection.expiresAt, ctx.now.toISOString()),
        ),
        connectionAudience(ctx),
        inArray(harnessSession.state, ["busy", "idle"]),
        gt(
          harnessSession.lastSeen,
          new Date(+ctx.now - 24 * 3600000).toISOString(),
        ),
      ),
    )
    .groupBy(
      agentConnection.agentId,
      harnessSession.machine,
      harnessSession.harness,
    );
  const workers = (await isAreaOn(ctx.db, "runner"))
    ? await ctx.db
        .select()
        .from(worker)
        .where(and(inArray(worker.agentId, agentIds), workerAudience(ctx)))
        .orderBy(desc(worker.lastSeen))
    : [];
  return [
    ...sessions.map((row) => ({ ...row, via: "session" as const, live: true })),
    ...connections.flatMap((row) => {
      const machine = hostOf(row.client);
      return machine
        ? [
            {
              agentId: row.agentId,
              machine,
              harness: harnessName(row.client),
              via: "connection" as const,
              lastSeen: row.lastUsedAt,
              live: false,
            },
          ]
        : [];
    }),
    ...workers.map((row) => ({
      agentId: row.agentId,
      machine: row.machine,
      harness: row.harnesses.join(", "),
      via: "worker" as const,
      lastSeen: row.lastSeen,
      live:
        row.state === "ready" &&
        Date.parse(row.lastSeen) > +ctx.now - workerTtl,
    })),
  ];
}
