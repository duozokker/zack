import { and, desc, eq, gt, inArray, isNull, ne, or, sql } from "drizzle-orm";
import { isAreaOn } from "../areas.ts";
import { actor, event, keyBundle, keyVersion, request } from "../db/schema.ts";
import type { RunContext } from "./define.ts";
import { keyRef, personOf, visibleBundle } from "./key-bundles.ts";
import { keyRefFor, mayLearn, storedKeyRef } from "./recipients.ts";
import { requestParticipant, requestTaskVisibility } from "./request-access.ts";

const iso = (value: string) => new Date(value).toISOString();
type Wanted = { bundleId?: string; name: string };

/**
 * What else is known about the keys an agent is about to ask a person for:
 * where a key of the same name is stored that the asker could request
 * instead (collection, when, by whom), and which hand-overs it can read
 * already wait on the same key. Names and times only, never a value. Two agents should
 * not ask the same person twice.
 */
export async function relatedKeyActivity(
  ctx: RunContext,
  wanted: Wanted[],
  { exceptRequest }: { exceptRequest?: string } = {},
) {
  const names = [...new Set(wanted.map((item) => item.name))];
  if (!names.length || !(await isAreaOn(ctx.db, "keys"))) return null;
  const asked = (bundleId: string, name: string) =>
    wanted.some(
      (item) =>
        item.name === name && (!item.bundleId || item.bundleId === bundleId),
    );
  const versions = await ctx.db
    .selectDistinctOn([keyVersion.bundleId, keyVersion.name], {
      bundle: keyBundle,
      name: keyVersion.name,
      storedAt: keyVersion.createdAt,
      storedBy: actor.handle,
    })
    .from(keyVersion)
    .innerJoin(keyBundle, eq(keyBundle.id, keyVersion.bundleId))
    .leftJoin(
      event,
      // The write that stored it (its first change may be the bundle).
      and(
        eq(event.at, keyVersion.createdAt),
        sql`${event.changes} @> jsonb_build_array(jsonb_build_object('id', ${keyVersion.id}::text))`,
      ),
    )
    .leftJoin(actor, eq(actor.id, event.actorId))
    .where(and(inArray(keyVersion.name, names), isNull(keyBundle.archivedAt)))
    .orderBy(keyVersion.bundleId, keyVersion.name, desc(keyVersion.version));
  const stored = versions
    .filter(
      (row) =>
        visibleBundle(ctx, row.bundle) && !asked(row.bundle.id, row.name),
    )
    .map((row) => ({
      key: keyRef(row.bundle, row.name),
      storedAt: iso(row.storedAt),
      storedBy: row.storedBy,
    }));
  const handoffs = await ctx.db
    .select({ row: request, asker: actor })
    .from(request)
    .innerJoin(actor, eq(actor.id, request.requesterId))
    .where(
      and(
        ne(request.requesterId, ctx.actor.id),
        exceptRequest ? ne(request.id, exceptRequest) : undefined,
        // Only requests this asker may read (rule A); another agent's key
        // batch is its own and never listed here.
        requestParticipant(ctx),
        requestTaskVisibility(ctx, request.taskId),
        isNull(request.answeredAt),
        isNull(request.stoppedAt),
        isNull(request.fallbackAt),
        gt(request.deadline, ctx.now.toISOString()),
        or(
          ...names.map(
            (name) =>
              sql`split_part(${request.handoff}->>'key', '/', 2) = ${name} or ${request.handoff}->>'key' = ${name}`,
          ),
        ),
      ),
    )
    .orderBy(desc(request.createdAt));
  // Each entry also passes what this asker may learn of its key (rule C).
  const others = [];
  for (const { row, asker } of handoffs) {
    const ref = storedKeyRef(row.handoff?.key ?? "", personOf(asker));
    if (
      !(await mayLearn(ctx.db, ctx.actor, {
        key: { collection: ref.collection, writer: personOf(asker) },
        taskId: row.taskId,
      }))
    )
      continue;
    others.push({
      agent: asker.handle,
      key: keyRefFor(ctx.actor, ref.collection, ref.name),
      request: row.id,
      at: iso(row.createdAt),
      state: "pending",
    });
  }
  const unique = [
    ...new Map(
      others.map((item) => [`${item.agent}|${item.key}|${item.request}`, item]),
    ).values(),
  ].slice(0, 10);
  if (!stored.length && !unique.length) return null;
  return { stored: stored.slice(0, 10), asked: unique };
}

/** One sentence for the response summary an agent reads first. */
export function relatedSummary(
  related: Awaited<ReturnType<typeof relatedKeyActivity>>,
  id: string,
) {
  if (!related) return "";
  const parts = [
    ...related.stored.map(
      (item) =>
        `${item.key} is stored (${item.storedAt}${item.storedBy ? ` by @${item.storedBy}` : ""})`,
    ),
    ...related.asked.map(
      (item) =>
        `@${item.agent} already asked for ${item.key} (${item.request}, ${item.state})`,
    ),
  ];
  return `Also: ${parts.join("; ")}. If one covers your need, use it and withdraw this request with request.stop ${id} and a reason instead of asking the person twice.`;
}
