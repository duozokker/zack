import { and, desc, eq, gt, inArray, isNull, lte, not, or } from "drizzle-orm";
import { z } from "zod";
import {
  actor,
  keyBundle,
  keyGroup,
  keyLease,
  keyVersion,
} from "../db/schema.ts";
import { forbidden, found } from "../errors.ts";
import { defineOp, type RunContext } from "./define.ts";
import { recordId, slug } from "./fields.ts";
import {
  bundleOps,
  collectionOf,
  isPersonal,
  keyRef,
  personOf,
  standing,
  storedName,
  visibleBundle,
} from "./key-bundles.ts";
import { liveLeaseDestination } from "./key-destinations.ts";
import {
  canExtend,
  extend,
  extensionTargets,
  sameDestination,
} from "./key-extensions.ts";
import { fetchKeys } from "./key-pickup.ts";
import { ask, orderStatus } from "./key-reviews.ts";
import { endKeyGrant, rotationReminder } from "./key-rotation.ts";
import { sshOps } from "./key-ssh.ts";
import { valueOps } from "./key-values.ts";

const leases = defineOp({
  name: "key.leases",
  mcp: "code-only",
  kind: "read",
  summary: "List visible requests, decisions, time limits and fetched names.",
  input: z.strictObject({ bundle: slug.optional() }),
  async handler(ctx, i) {
    const rows = await ctx.db
      .select({
        lease: keyLease,
        bundle: keyBundle.name,
        owner: keyBundle.ownerId,
        rotationUrl: keyBundle.rotationUrl,
        installationActive: liveLeaseDestination(ctx.db, ctx.now),
      })
      .from(keyLease)
      .innerJoin(keyBundle, eq(keyBundle.id, keyLease.bundleId))
      .where(
        and(
          or(
            eq(keyLease.requesterId, ctx.actor.id),
            eq(keyLease.personId, ctx.actor.id),
            and(
              eq(keyLease.vouched, true),
              eq(keyBundle.ownerId, ctx.actor.id),
            ),
          ),
          isNull(keyLease.reusedId),
          i.bundle ? eq(keyBundle.name, storedName(ctx, i.bundle)) : undefined,
        ),
      )
      .orderBy(desc(keyLease.createdAt));
    // Each grant with its collection and its keys as collection/NAME.
    return rows.map(({ owner, ...row }) => {
      const of = { name: row.bundle, ownerId: owner };
      return {
        ...row,
        collection: collectionOf(of),
        keys: row.lease.selected.map((n) => keyRef(of, n)),
        fetched: row.lease.fetched.map((n) => keyRef(of, n)),
      };
    });
  },
});
const end = defineOp({
  name: "key.end",
  mcp: "code-only",
  kind: "write",
  summary:
    "End a single grant now and identify fetched names to rotate at their provider.",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  async handler(ctx, { id }) {
    const selected = found(
      await ctx.db.query.keyLease.findFirst({ where: eq(keyLease.id, id) }),
      "Grant",
    );
    const row = selected.reusedId
      ? found(
          await ctx.db.query.keyLease.findFirst({
            where: eq(keyLease.id, selected.reusedId),
          }),
          "Grant",
        )
      : selected;
    const b = found(
      await ctx.db.query.keyBundle.findFirst({
        where: eq(keyBundle.id, row.bundleId),
      }),
      "Bundle",
    );
    if (
      ctx.actor.kind !== "human" ||
      (b.ownerId !== ctx.actor.id && row.personId !== ctx.actor.id)
    )
      forbidden("Only the person or bundle owner may end this grant.");
    const names = await endKeyGrant(ctx, b, row);
    return {
      rotate: names.map((n) => keyRef(b, n)),
      rotationUrl: b.rotationUrl,
    };
  },
});
export async function expireKeyLeases(ctx: RunContext) {
  const expired = await ctx.db
    .select()
    .from(keyLease)
    .where(
      and(
        isNull(keyLease.reusedId),
        or(
          lte(keyLease.expiresAt, ctx.now.toISOString()),
          and(
            eq(keyLease.stage, "ready"),
            not(liveLeaseDestination(ctx.db, ctx.now)),
          ),
        ),
        isNull(keyLease.remindedAt),
      ),
    )
    .limit(100);
  for (const row of expired) {
    await ctx.audit.update("key_lease", row, {
      remindedAt: ctx.now.toISOString(),
      ...(row.expiresAt && Date.parse(row.expiresAt) > +ctx.now
        ? { revokedAt: row.revokedAt ?? ctx.now.toISOString() }
        : {}),
    });
    if (!row.revokedAt && row.fetched.length) {
      const b = await ctx.db.query.keyBundle.findFirst({
        where: eq(keyBundle.id, row.bundleId),
      });
      if (b) await rotationReminder(ctx, b, row);
    }
    await ctx.audit.flush(
      "Key grant expired. Fetched names are recorded for rotation.",
    );
  }
}
const overview = defineOp({
  name: "key.overview",
  mcp: "code-only",
  kind: "read",
  summary:
    "One read for a key screen: visible bundles with standing access by name, each key's last change, and the live grants you may see. Names only, never values.",
  input: z.strictObject({}),
  async handler(ctx) {
    const me = personOf(ctx.actor);
    const bundles = (
      await ctx.db
        .select()
        .from(keyBundle)
        .where(isNull(keyBundle.archivedAt))
        .orderBy(keyBundle.name)
    ).filter((b) => visibleBundle(ctx, b));
    const ids = bundles.map((b) => b.id);
    const [people, groups, versions, grants, targets] = await Promise.all([
      ctx.db
        .select({
          id: actor.id,
          handle: actor.handle,
          name: actor.name,
          kind: actor.kind,
          role: actor.role,
          ownerId: actor.ownerId,
          disabledAt: actor.disabledAt,
        })
        .from(actor),
      ctx.db.select().from(keyGroup).orderBy(keyGroup.name),
      ids.length
        ? ctx.db
            .select({
              bundleId: keyVersion.bundleId,
              name: keyVersion.name,
              version: keyVersion.version,
              createdAt: keyVersion.createdAt,
            })
            .from(keyVersion)
            .where(inArray(keyVersion.bundleId, ids))
            .orderBy(desc(keyVersion.version))
        : [],
      ids.length
        ? ctx.db
            .select()
            .from(keyLease)
            .where(
              and(
                inArray(keyLease.bundleId, ids),
                eq(keyLease.stage, "ready"),
                isNull(keyLease.reusedId),
                liveLeaseDestination(ctx.db, ctx.now),
                isNull(keyLease.revokedAt),
                gt(keyLease.expiresAt, ctx.now.toISOString()),
              ),
            )
            .orderBy(keyLease.expiresAt)
        : [],
      extensionTargets(ctx),
    ]);
    const who = (id: string) => {
      const p = people.find((x) => x.id === id);
      return p
        ? { id: p.id, handle: p.handle, name: p.name, kind: p.kind }
        : { id, handle: "", name: "", kind: "human" as const };
    };
    const self = people.find((p) => p.id === me);
    const humans = people.filter((p) => p.kind === "human" && !p.disabledAt);
    return {
      extensionTargets: targets.map(({ id, handle, machine }) => ({
        id,
        handle,
        machine: machine || id,
      })),
      people: humans.map((p) => ({ ...who(p.id), role: p.role })),
      groups: groups.map((g) => ({
        name: g.name,
        members: g.members.map((id) => who(id).handle).filter(Boolean),
      })),
      bundles: await Promise.all(
        bundles.map(async (b) => {
          const mine = b.ownerId === me;
          const usable =
            !!self &&
            (await standing(ctx, b, { ...self } as typeof actor.$inferSelect));
          return {
            name: b.name,
            personal: isPersonal(b),
            purpose: b.purpose,
            owner: who(b.ownerId),
            mine,
            // You can reveal and copy here without a request.
            usable: usable && (!b.alwaysAsk || mine),
            alwaysAsk: b.alwaysAsk,
            lowRisk: b.lowRisk,
            rotationUrl: b.rotationUrl,
            access: {
              people: b.standing.map(who),
              roles: b.roles,
              groups: b.groups.map(
                (id) => groups.find((g) => g.id === id)?.name ?? "",
              ),
            },
            keys: b.variables.map((name) => {
              const latest = versions.find(
                (v) => v.bundleId === b.id && v.name === name,
              );
              return {
                name,
                services: Object.keys(b.aliases).filter(
                  (alias) => b.aliases[alias] === name,
                ),
                version: latest?.version ?? 0,
                changedAt: latest?.createdAt ?? null,
              };
            }),
            grants: grants
              .filter(
                (g) =>
                  g.bundleId === b.id &&
                  g.revision === b.revision &&
                  (mine || g.personId === me || g.requesterId === ctx.actor.id),
              )
              .map((g) => {
                const extendable =
                  g.personId === ctx.actor.id &&
                  ctx.actor.kind === "human" &&
                  canExtend(g);
                return {
                  id: g.id,
                  batch: g.batchId,
                  to: who(g.requesterId),
                  person: who(g.personId),
                  names: g.selected,
                  fetched: g.fetched,
                  until: g.expiresAt,
                  automatic: g.automatic,
                  machine: g.machine,
                  connectionId: g.connectionId,
                  canExtend: extendable,
                  extensionTargetIds: extendable
                    ? targets
                        .filter(
                          ({ agentId, machine, id }) =>
                            !sameDestination(g, agentId, machine, id),
                        )
                        .map(({ id }) => id)
                    : [],
                };
              }),
          };
        }),
      ),
    };
  },
});
export const keyOps = [
  ...bundleOps,
  ...valueOps,
  ask,
  orderStatus,
  fetchKeys,
  end,
  extend,
  leases,
  overview,
  ...sshOps,
] as const;
