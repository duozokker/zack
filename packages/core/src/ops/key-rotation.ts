import { t } from "@zack/i18n";
import { and, eq, inArray, isNull } from "drizzle-orm";
import { isAreaOn } from "../areas.ts";
import { actor, type keyBundle, keyLease } from "../db/schema.ts";
import { formatKeyEnded, type KeyEndedData } from "../inbox-copy.ts";
import { languageOfActor } from "../language.ts";
import { configuredPush, sendPush } from "../push.ts";
import type { RunContext } from "./define.ts";
import { collectionOf, isPersonal } from "./key-bundles.ts";

export async function endKeyGrant(
  ctx: RunContext,
  bundle: typeof keyBundle.$inferSelect,
  lease: typeof keyLease.$inferSelect,
  contextPatch?: Partial<typeof keyLease.$inferSelect.context>,
) {
  const at = ctx.now.toISOString();
  const extensions = lease.originId
    ? []
    : await ctx.db
        .select()
        .from(keyLease)
        .where(and(eq(keyLease.originId, lease.id), isNull(keyLease.reusedId)));
  const names = new Set(lease.fetched);
  for (const row of [lease, ...extensions]) {
    for (const name of row.fetched) names.add(name);
    if (row.revokedAt) continue;
    await ctx.audit.update("key_lease", row, {
      revokedAt: at,
      remindedAt: row.remindedAt ?? at,
      ...(row.id === lease.id && contextPatch
        ? {
            reviewId: null,
            context: { ...row.context, ...contextPatch },
          }
        : {}),
    });
    if (row.stage === "ready")
      await rotationReminder(
        ctx,
        bundle,
        row,
        contextPatch?.withdrawn ? undefined : ctx.actor.id,
      );
  }
  return [...names].sort();
}

/**
 * A grant whose values were fetched has ended (it expired, was ended, its
 * access was withdrawn, or the request was withdrawn). Both people who let
 * it happen learn what was fetched: the bundle's owner, who rotates the
 * values at the provider, and the person who approved their agent's use.
 * `skip` is whoever ended it just now and already holds the list.
 *
 * The note is an inbox row of its own kind, `key_ended`: a record under
 * Notiert that nothing waits on (inbox-cards.ts), shown only while the keys
 * area is on and, in history, only to its recipient. The owner also gets a
 * push, because only they can change the values.
 */
export async function rotationReminder(
  ctx: RunContext,
  bundle: typeof keyBundle.$inferSelect,
  lease: typeof keyLease.$inferSelect,
  skip?: string,
) {
  const names = lease.fetched;
  if (!names.length) return;
  const ids = [...new Set([bundle.ownerId, lease.requesterId, lease.personId])];
  const people = await ctx.db
    .select()
    .from(actor)
    .where(inArray(actor.id, ids));
  const by = (id: string) => people.find((p) => p.id === id);
  const requester = by(lease.requesterId);
  const person = by(lease.personId);
  const owner = by(bundle.ownerId);
  const personal = isPersonal(bundle);
  const recipients = [bundle.ownerId, lease.personId].filter(
    (id, i, all) =>
      all.indexOf(id) === i &&
      id !== skip &&
      // A person who fetched for themselves already knows.
      id !== lease.requesterId &&
      by(id)?.kind === "human",
  );
  for (const recipient of recipients) {
    const forOwner = recipient === bundle.ownerId;
    const data: KeyEndedData = {
      bundle: bundle.name,
      personal,
      fetched: names,
      forOwner,
      requesterKind: requester?.kind ?? null,
      requesterHandle: requester?.handle ?? null,
      requesterName: requester?.name ?? null,
      personName: person?.name ?? null,
      ownerName: owner?.name ?? null,
    };
    const recipientLanguage = await languageOfActor(ctx.db, recipient);
    const rendered = formatKeyEnded(data, recipientLanguage);
    await ctx.audit.insert("inbox_item", {
      actorId: recipient,
      kind: "key_ended",
      title: rendered.title,
      meta: {
        ...data,
        collection: collectionOf(bundle),
        where: bundle.rotationUrl ?? null,
        detail: rendered.detail,
      },
    });
    const push = ctx.push ?? configuredPush;
    if (push && forOwner)
      ctx.afterCommit.push(async (db) => {
        if (!(await isAreaOn(db, "keys"))) return;
        await sendPush(db, push, recipient, (language) => ({
          title: t(language, "serverPush.keyRotateTitle"),
          body: formatKeyEnded(data, language).title,
          path: "/schluessel",
          tag: `zack-key-ended-${lease.id}`,
        }));
      });
  }
}
