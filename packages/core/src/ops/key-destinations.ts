import { isIP } from "node:net";
import {
  and,
  eq,
  exists,
  gt,
  isNotNull,
  isNull,
  or,
  type SQL,
  sql,
} from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { permits } from "../access.ts";
import type { Db } from "../db/index.ts";
import { agentConnection, keyLease, oauthClient } from "../db/schema.ts";
import { forbidden } from "../errors.ts";
import type { OpContext } from "./define.ts";

type Destination = Pick<
  typeof keyLease.$inferSelect,
  "machine" | "connectionId"
>;

/** Registration stores a label, optionally with a harness, profile and reconnect suffix. */
export function machineName(
  label?: string | null,
  registered: boolean | "explicit" = false,
) {
  const name = label?.trim().toLowerCase();
  if (!name) return null;
  const parts = registered
    ? name
        .replace(/ @ [a-f0-9]{6}$/, "")
        .split(" · ", 1)[0]
        .split(/\s+(?:auf|on|@)\s+/)
    : [name];
  if (registered === "explicit" && parts.length === 1) return null;
  return parts.at(-1)?.trim() || null;
}

export function shortMachineName(host: string) {
  return isIP(host) || !/^[a-z0-9_][a-z0-9_.-]*$/.test(host)
    ? host
    : host.split(".", 1)[0];
}

function matchesMachine(host: string | null, registered: string | null) {
  return (
    !!host &&
    !!registered &&
    (host === registered ||
      (host === shortMachineName(host) &&
        host === shortMachineName(registered)))
  );
}

export function matchesDestination(
  lease: Destination,
  machine?: string | null,
  connectionId?: string | null,
) {
  return lease.connectionId
    ? lease.connectionId === connectionId
    : !lease.machine || lease.machine === machine;
}

export function liveConnection(now: Date) {
  return and(
    isNotNull(agentConnection.issuedAt),
    isNull(agentConnection.revokedAt),
    or(
      isNull(agentConnection.expiresAt),
      gt(agentConnection.expiresAt, now.toISOString()),
    ),
  );
}

/**
 * connection.list's audience: people see their own agents' connections,
 * the workspace owner sees all, an agent sees its own. Whoever lists or
 * addresses connections goes through it.
 */
export function connectionAudience(ctx: Pick<OpContext, "actor">) {
  return ctx.actor.kind === "agent"
    ? eq(agentConnection.agentId, ctx.actor.id)
    : ctx.actor.role === "owner"
      ? undefined
      : eq(agentConnection.ownerId, ctx.actor.id);
}

export function connectionsFor(
  db: Db,
  now: Date,
  ownerId: string,
  id?: string,
  audience?: SQL,
) {
  return db
    .select({
      id: agentConnection.id,
      agentId: agentConnection.agentId,
      machine: oauthClient.name,
      softwareId: oauthClient.softwareId,
      scopes: agentConnection.scopes,
    })
    .from(agentConnection)
    .innerJoin(oauthClient, eq(oauthClient.clientId, agentConnection.clientId))
    .where(
      and(
        liveConnection(now),
        eq(agentConnection.ownerId, ownerId),
        id ? eq(agentConnection.id, id) : undefined,
        audience,
      ),
    );
}

export function canPickUp(connection: { scopes: string[] }) {
  return permits(connection.scopes, { kind: "write" });
}

export async function requestDestination(
  ctx: OpContext,
  ownerId: string,
  machine: string | null,
): Promise<Destination> {
  const reported = { machine, connectionId: null };
  if (!machine || !ctx.connectionId) return reported;
  const own = (await connectionsFor(ctx.db, ctx.now, ownerId)).filter(
    (row) => row.agentId === ctx.actor.id,
  );
  if (!own.some((row) => row.id === ctx.connectionId))
    forbidden("This installation is no longer connected.");
  const installations = own.filter(
    (row) =>
      canPickUp(row) &&
      (row.softwareId === "zack-cli" || row.softwareId === "zack-pair"),
  );
  const current = installations.find((row) => row.id === ctx.connectionId);
  const host = machineName(machine);
  const matches = installations.filter((row) =>
    matchesMachine(host, machineName(row.machine, true)),
  );
  // A custom label has no explicit hostname to contradict the request.
  const currentHost = machineName(current?.machine, "explicit");
  const contradictsCurrent =
    host &&
    currentHost &&
    shortMachineName(host) !== shortMachineName(currentHost);
  const target =
    matches.find((row) => row === current) ??
    (matches.length === 1
      ? matches[0]
      : contradictsCurrent
        ? undefined
        : current);
  return target
    ? { machine: target.machine || target.id, connectionId: target.id }
    : reported;
}

const origin = alias(keyLease, "origin_lease");

export function liveLeaseDestination(db: Db, now: Date) {
  const valid = (
    row:
      | Pick<typeof keyLease, "connectionId" | "requesterId" | "personId">
      | Pick<typeof origin, "connectionId" | "requesterId" | "personId">,
  ) =>
    or(
      isNull(row.connectionId),
      exists(
        db
          .select({ id: agentConnection.id })
          .from(agentConnection)
          .where(
            and(
              eq(agentConnection.id, row.connectionId),
              eq(agentConnection.agentId, row.requesterId),
              eq(agentConnection.ownerId, row.personId),
              liveConnection(now),
            ),
          ),
      ),
    );
  const parent = db
    .select({ id: origin.id })
    .from(origin)
    .where(and(eq(origin.id, keyLease.originId), valid(origin)));
  return sql<boolean>`(${valid(keyLease)} and (${isNull(keyLease.originId)} or ${exists(parent)}))`;
}
