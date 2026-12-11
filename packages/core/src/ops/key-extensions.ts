import { randomUUID } from "node:crypto";
import { and, desc, eq, gt, isNull } from "drizzle-orm";
import { z } from "zod";
import {
  actor,
  keyBundle,
  keyLease,
  type PriorKeyRelease,
} from "../db/schema.ts";
import { conflict, forbidden } from "../errors.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import { recordId } from "./fields.ts";
import { collectionOf, standing } from "./key-bundles.ts";
import {
  canPickUp,
  connectionsFor,
  liveLeaseDestination,
  machineName,
} from "./key-destinations.ts";
import {
  assertRequestTaskAvailable,
  assertRequestTaskVisible,
} from "./request-access.ts";
import { effectiveActionMode } from "./request-policy.ts";

type Lease = typeof keyLease.$inferSelect;
type Actor = typeof actor.$inferSelect;

/** A ready, manual agent lease without a second reviewer was approved by its person. */
export function canExtend(lease: Lease) {
  return (
    lease.stage === "ready" &&
    !lease.automatic &&
    !lease.originId &&
    !lease.reusedId &&
    lease.scope.needsOwner === false &&
    !lease.context.runId &&
    lease.personId !== lease.requesterId
  );
}

export async function releasesOf(
  ctx: OpContext,
  personId: string,
  bundleId?: string,
) {
  return (
    await ctx.db
      .select({ lease: keyLease, handle: actor.handle })
      .from(keyLease)
      .innerJoin(actor, eq(actor.id, keyLease.requesterId))
      .innerJoin(keyBundle, eq(keyBundle.id, keyLease.bundleId))
      .where(
        and(
          eq(keyLease.personId, personId),
          eq(actor.ownerId, personId),
          eq(actor.kind, "agent"),
          isNull(actor.disabledAt),
          eq(keyLease.stage, "ready"),
          eq(keyLease.automatic, false),
          isNull(keyLease.originId),
          isNull(keyLease.revokedAt),
          isNull(keyBundle.archivedAt),
          eq(keyLease.revision, keyBundle.revision),
          gt(keyLease.expiresAt, ctx.now.toISOString()),
          liveLeaseDestination(ctx.db, ctx.now),
          bundleId ? eq(keyLease.bundleId, bundleId) : undefined,
        ),
      )
      .orderBy(desc(keyLease.expiresAt))
  ).filter(({ lease }) => canExtend(lease));
}

export function sameDestination(
  lease: Lease,
  agentId: string,
  machine: string | null,
  connectionId: string | null,
) {
  if (lease.requesterId !== agentId) return false;
  return lease.connectionId
    ? lease.connectionId === connectionId
    : !lease.machine ||
        machineName(lease.machine) === machineName(machine, !!connectionId);
}

export function sameNames(a: string[], b: string[]) {
  return a.length === b.length && a.every((name) => b.includes(name));
}

export async function priorRelease(
  ctx: OpContext,
  personId: string,
  intent: Pick<
    Lease,
    | "bundleId"
    | "requesterId"
    | "machine"
    | "connectionId"
    | "requested"
    | "minutes"
    | "context"
  >,
): Promise<PriorKeyRelease | undefined> {
  const prior = (await releasesOf(ctx, personId, intent.bundleId))
    .filter(
      ({ lease }) =>
        !sameDestination(
          lease,
          intent.requesterId,
          intent.machine,
          intent.connectionId,
        ),
    )
    .map(({ lease, handle }) => {
      const differences: PriorKeyRelease["differences"] = [];
      const until = lease.expiresAt ?? "";
      if (!sameNames(lease.selected, intent.requested))
        differences.push("names");
      if (Date.parse(until) - +ctx.now < intent.minutes * 60_000)
        differences.push("time");
      if (
        intent.context.runId ||
        lease.context.taskId !== intent.context.taskId
      )
        differences.push("scope");
      if (!intent.connectionId) differences.push("machine");
      return {
        id: lease.id,
        handle,
        machine: lease.machine,
        installation: !!lease.connectionId,
        until,
        names: lease.selected,
        differences,
      };
    });
  return prior.find((p) => !p.differences.length) ?? prior[0];
}

/** The registered client label describes the connection; capabilities are editable. */
export async function extensionTargets(ctx: OpContext) {
  if (ctx.actor.kind !== "human") return [];
  const [agents, connections] = await Promise.all([
    ctx.db
      .select({ id: actor.id, handle: actor.handle })
      .from(actor)
      .where(
        and(
          eq(actor.kind, "agent"),
          eq(actor.ownerId, ctx.actor.id),
          isNull(actor.disabledAt),
        ),
      )
      .orderBy(actor.handle),
    connectionsFor(ctx.db, ctx.now, ctx.actor.id),
  ]);
  return agents.flatMap(({ id, handle }) =>
    connections
      .filter(
        (connection) => connection.agentId === id && canPickUp(connection),
      )
      .map((connection) => ({
        id: connection.id,
        agentId: id,
        handle,
        machine: connection.machine,
      })),
  );
}

export function existingExtension(
  ctx: RunContext,
  originId: string,
  requesterId: string,
  connectionId: string,
) {
  return ctx.db.query.keyLease.findFirst({
    where: and(
      eq(keyLease.originId, originId),
      eq(keyLease.requesterId, requesterId),
      eq(keyLease.connectionId, connectionId),
      isNull(keyLease.reusedId),
    ),
    orderBy: desc(keyLease.createdAt),
  });
}

export async function extensionSource(
  ctx: RunContext,
  id: string,
  recipient: Actor,
  connectionId: string,
) {
  if (
    ctx.actor.kind !== "human" ||
    recipient.kind !== "agent" ||
    recipient.disabledAt ||
    recipient.ownerId !== ctx.actor.id
  )
    forbidden(
      "Only the reviewer may extend this release to their own active agent.",
    );
  const [destination] = await connectionsFor(
    ctx.db,
    ctx.now,
    ctx.actor.id,
    connectionId,
  );
  if (!destination || destination.agentId !== recipient.id)
    forbidden("Choose one of your own agent's active installations.");
  if (!canPickUp(destination))
    forbidden(
      "The destination installation needs write access to pick up keys.",
    );
  const source = (await releasesOf(ctx, ctx.actor.id)).find(
    ({ lease }) => lease.id === id,
  );
  if (!source)
    conflict(
      "The original release is unavailable or ended. Request fresh approval.",
    );
  const { lease } = source;
  if (sameDestination(lease, recipient.id, destination.machine, connectionId))
    forbidden(
      "Choose a different agent or machine and keep a machine-bound release bound.",
    );
  const bundle = await ctx.db.query.keyBundle.findFirst({
    where: eq(keyBundle.id, lease.bundleId),
  });
  const owner =
    bundle &&
    (await ctx.db.query.actor.findFirst({
      where: eq(actor.id, bundle.ownerId),
    }));
  if (
    !bundle ||
    !owner ||
    owner.disabledAt ||
    (!lease.ownerApproved &&
      (bundle.alwaysAsk || !(await standing(ctx, bundle, ctx.actor)))) ||
    (await effectiveActionMode({ ...ctx, actor: recipient }, "other")) ===
      "never"
  )
    forbidden("Request fresh approval for these keys.");
  const asAgent = { ...ctx, actor: recipient };
  await assertRequestTaskVisible(asAgent, lease.context.taskId);
  await assertRequestTaskAvailable(asAgent, lease.context.taskId);
  return { lease, bundle };
}

export function extensionTerms(source: Lease) {
  return {
    originId: source.id,
    stage: "ready" as const,
    expiresAt: source.expiresAt,
    minutes: source.minutes,
    selected: source.selected,
    vouched: true,
    ownerApproved: source.ownerApproved,
    automatic: false,
  };
}

export async function recordExtension(
  ctx: RunContext,
  lease: Lease,
  onlyLease = false,
) {
  await ctx.audit.flush(
    "Extended a key release.",
    undefined,
    { entity: "key_lease", id: lease.id },
    onlyLease,
  );
}

export const extend = defineOp({
  name: "key.extend",
  mcp: "code-only",
  kind: "write",
  summary: "As reviewer, extend a release to your agent on a known machine.",
  positional: ["id", "connection"],
  input: z.strictObject({ id: recordId, connection: recordId }),
  async handler(ctx, { id, connection }) {
    if (ctx.actor.kind !== "human")
      forbidden("Only the reviewer may extend a release.");
    const [target] = await connectionsFor(
      ctx.db,
      ctx.now,
      ctx.actor.id,
      connection,
    );
    if (!target) forbidden("Choose an active installation you approved.");
    const recipient = await ctx.db.query.actor.findFirst({
      where: eq(actor.id, target.agentId),
    });
    if (!recipient) forbidden("Choose one of your own active agents.");
    const agent = recipient.handle;
    const machine = target.machine || connection;
    const { lease, bundle } = await extensionSource(
      ctx,
      id,
      recipient,
      connection,
    );
    const existing = await existingExtension(ctx, id, recipient.id, connection);
    if (existing?.revokedAt)
      conflict("This extension ended. Ask the agent to request it again.");
    const row =
      existing ??
      (await ctx.audit.insert("key_lease", {
        ...extensionTerms(lease),
        id: randomUUID(),
        batchId: randomUUID(),
        machine,
        connectionId: connection,
        bundleId: bundle.id,
        requesterId: recipient.id,
        personId: ctx.actor.id,
        requested: lease.selected,
        context: {
          reason: `Extended by @${ctx.actor.handle} from release ${lease.id}.`,
          taskId: lease.context.taskId,
          runId: null,
          deadline: lease.expiresAt ?? lease.context.deadline,
        },
        scope: lease.scope,
        revision: lease.revision,
      }));
    if (!existing) await recordExtension(ctx, row);
    return {
      id: row.id,
      originId: id,
      agent,
      machine,
      collection: collectionOf(bundle),
      names: row.selected,
      expiresAt: row.expiresAt,
    };
  },
});
