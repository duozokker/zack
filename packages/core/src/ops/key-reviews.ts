import { randomUUID } from "node:crypto";
import { t } from "@zack/i18n";
import { and, eq, inArray, sql } from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import type { Db } from "../db/index.ts";
import {
  actor,
  type Change,
  type KeyReviewCard,
  keyBundle,
  keyLease,
  type request,
  task as taskTable,
  worker,
} from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { languageOfActor } from "../language.ts";
import { sessionRun } from "../run-fields.ts";
import { freezeApproval } from "./approval-action.ts";
import { defineOp, type OpContext, type RunContext } from "./define.ts";
import { getTask, recordId, taskRef, workspaceUrl } from "./fields.ts";
import {
  collectionOf,
  isPersonal,
  keyRef,
  minutes,
  resolveRef,
  standing,
  visibleBundle,
} from "./key-bundles.ts";
import {
  liveLeaseDestination,
  requestDestination,
} from "./key-destinations.ts";
import {
  existingExtension,
  extensionSource,
  extensionTerms,
  priorRelease,
  recordExtension,
  sameNames,
} from "./key-extensions.ts";
import { relatedKeyActivity, relatedSummary } from "./key-related.ts";
import { endKeyGrant } from "./key-rotation.ts";
import {
  assertRequestTaskAvailable,
  assertRequestTaskVisible,
} from "./request-access.ts";
import { effectiveActionMode } from "./request-policy.ts";
import { cardNext, requestLine, requestText } from "./request-text.ts";
import { limitRequests, notifyOwner } from "./requests.ts";

type Lease = typeof keyLease.$inferSelect;
type Bundle = typeof keyBundle.$inferSelect;
type Person = typeof actor.$inferSelect;
type Part = { lease: Lease; bundle: Bundle };
const personOf = (p: Person) => (p.kind === "human" ? p.id : p.ownerId);
const reused = alias(keyLease, "reused_lease");
async function parts(db: Db, batch: string, now: Date, requester?: string) {
  const rows = await db
    .select({
      lease: keyLease,
      bundle: keyBundle,
      reused,
      destinationLive: sql<boolean>`coalesce(${liveLeaseDestination(db, now)}, false)`,
    })
    .from(keyLease)
    .innerJoin(keyBundle, eq(keyBundle.id, keyLease.bundleId))
    .leftJoin(reused, eq(reused.id, keyLease.reusedId))
    .where(
      and(
        eq(keyLease.batchId, batch),
        requester ? eq(keyLease.requesterId, requester) : undefined,
      ),
    )
    .orderBy(keyBundle.name);
  return rows.map(({ lease, bundle, reused, destinationLive }) => {
    const current = reused ?? lease;
    return {
      lease: {
        ...current,
        batchId: lease.batchId,
        context: reused
          ? {
              ...lease.context,
              endedByRequester: current.context.endedByRequester,
            }
          : lease.context,
      },
      bundle,
      destinationLive,
    };
  });
}
async function card(
  ctx: RunContext,
  reviewer: string,
  stage: "person" | "owner",
  items: Part[],
  recipient: Person,
) {
  const { lease: first } = items[0];
  const human = found(
    await ctx.db.query.actor.findFirst({ where: eq(actor.id, reviewer) }),
    "Reviewer",
  );
  if (human.kind !== "human" || human.disabledAt)
    forbidden("The addressed person is unavailable.");
  await assertRequestTaskVisible(
    { ...ctx, actor: human },
    first.context.taskId,
  );
  const person = found(
    await ctx.db.query.actor.findFirst({ where: eq(actor.id, first.personId) }),
    "Person",
  );
  const task = first.context.taskId
    ? await ctx.db.query.task.findFirst({
        where: eq(taskTable.id, first.context.taskId),
      })
    : undefined;
  const keys = items.flatMap((p) =>
    p.lease.selected.map((n) => keyRef(p.bundle, n)),
  );
  const parts: KeyReviewCard["items"] = [];
  for (const { lease, bundle } of items) {
    const owner = found(
      await ctx.db.query.actor.findFirst({
        where: eq(actor.id, bundle.ownerId),
      }),
      "Bundle owner",
    );
    const next = stage === "person" && lease.scope.needsOwner;
    parts.push({
      bundle: collectionOf(bundle),
      purpose: bundle.purpose,
      personal: isPersonal(bundle),
      keys: lease.selected,
      owner: { handle: owner.handle, name: owner.name },
      next: next ? { handle: owner.handle, name: owner.name } : null,
      prior:
        stage === "person" && !next
          ? await priorRelease(ctx, person.id, lease)
          : undefined,
    });
  }
  const removed =
    stage === "owner"
      ? items.flatMap(({ lease, bundle }) =>
          lease.requested
            .filter((k) => !lease.selected.includes(k))
            .map((k) => keyRef(bundle, k)),
        )
      : [];
  const language = await languageOfActor(ctx.db, human);
  // One key by its reference, or how many from which collection.
  const what =
    keys.length === 1
      ? keys[0]
      : items.length === 1
        ? t(language, "serverInbox.keyReviewManyFromBundle", {
            count: keys.length,
            bundle: collectionOf(items[0].bundle),
          })
        : t(language, "serverInbox.keyReviewMany", { count: keys.length });
  const target =
    stage === "person"
      ? t(language, "serverInbox.keyReviewTargetOwn", {
          handle: recipient.handle,
          what,
        })
      : t(language, "serverInbox.keyReviewTargetOther", {
          handle: recipient.handle,
          person: person.name,
          what,
        });
  // The exact parameters this card binds, readable in every client.
  const values: Record<string, string | number> = {
    agent: `@${recipient.handle}`,
    person: `@${person.handle}`,
    grund: first.context.reason,
    minuten: first.minutes,
    beginn: t(language, "serverInbox.keyReviewStartsAfterApproval"),
  };
  values.maschine = first.machine
    ? first.connectionId
      ? `${t(language, "keyExtensions.verifiedInstallation", { machine: first.machine })} · ${first.connectionId}`
      : t(language, "keyExtensions.reportedMachine", { machine: first.machine })
    : t(language, "keyExtensions.anyMachine");
  if (task) values.aufgabe = `Z-${task.num}`;
  if (first.context.runId) values.lauf = first.context.runId;
  for (const [i, part] of parts.entries()) {
    values[`schluessel-${i + 1}`] =
      `${part.bundle}: ${part.keys.join(", ")}${part.next ? t(language, "serverInbox.keyReviewThenTo", { handle: part.next.handle }) : ""}`;
    if (part.prior)
      values[`schluessel-${i + 1}`] += ` · ${t(
        language,
        "keyExtensions.prior",
        {
          agent: part.prior.handle,
          collection: part.bundle,
          machine:
            part.prior.machine ?? t(language, "keyExtensions.anyMachine"),
          until: part.prior.until,
        },
      )} · ${part.prior.id}`;
  }
  if (removed.length) values.entfernt = removed.join(", ");
  const approval = freezeApproval({
    kind: "other",
    target,
    values: Object.entries(values).map(([name, value]) => ({ name, value })),
  });
  const reviewCard: KeyReviewCard = {
    agent: {
      id: recipient.id,
      handle: recipient.handle,
      kind: recipient.kind === "agent" ? "agent" : "human",
    },
    person: { id: person.id, handle: person.handle, name: person.name },
    reason: first.context.reason,
    minutes: first.minutes,
    machine: first.machine,
    installation: !!first.connectionId,
    task: task?.num ?? null,
    items: parts,
    vouched: stage === "owner" && first.vouched ? { removed } : null,
  };
  const row = await ctx.audit.insert("request", {
    ownerId: reviewer,
    requesterId: recipient.id,
    taskId: first.context.taskId,
    runId: first.context.runId,
    deadline: first.context.deadline,
    approval: {
      ...approval,
      resource: "key-review",
      review: { batch: first.batchId, stage, keys, card: reviewCard },
    },
    question: {
      question: target,
      activity: first.context.reason,
      blocker: "",
      fallback: t(language, "serverInbox.keyReviewNoApproval"),
      options: [],
      recommended: "",
      reason: "",
    },
  });
  for (const { lease } of items)
    await ctx.audit.update("key_lease", lease, { reviewId: row.id });
  await notifyOwner(ctx, row);
}
async function advance(ctx: RunContext, batch: string, recipient: Person) {
  const all = await parts(ctx.db, batch, ctx.now);
  for (const { lease } of all) {
    if (lease.stage === "ready" && !lease.revokedAt && !lease.expiresAt)
      await ctx.audit.update("key_lease", lease, {
        expiresAt: new Date(+ctx.now + lease.minutes * 60000).toISOString(),
      });
  }
  const personal = all.filter(
    (p) => p.lease.stage === "person" && !p.lease.revokedAt,
  );
  if (personal.length) {
    if (!personal[0].lease.reviewId)
      await card(
        ctx,
        personal[0].lease.personId,
        "person",
        personal,
        recipient,
      );
    return;
  }
  const ownerGroups = new Map<string, Part[]>();
  for (const p of all) {
    if (p.lease.revokedAt) continue;
    if (p.lease.stage === "owner" && !p.lease.reviewId) {
      const group = ownerGroups.get(p.bundle.ownerId) ?? [];
      group.push(p);
      ownerGroups.set(p.bundle.ownerId, group);
    }
  }
  for (const [id, items] of ownerGroups)
    await card(ctx, id, "owner", items, recipient);
}
/**
 * The asker took a pending key request back (request.stop with a reason):
 * no part of it can be approved later or stay a grant. Values already
 * fetched under a part that was ready are listed for rotation.
 */
export async function withdrawKeyBatch(
  ctx: RunContext,
  batch: string,
  reason: string,
) {
  for (const { lease, bundle } of await parts(ctx.db, batch, ctx.now)) {
    const expired =
      !!lease.expiresAt && Date.parse(lease.expiresAt) <= +ctx.now;
    if (lease.revokedAt || lease.stage === "refused" || expired) continue;
    await endKeyGrant(ctx, bundle, lease, { withdrawn: reason });
  }
}
/** A batch the caller asked for, or one their own agent asked for. */
export async function keyBatchOf(ctx: RunContext, id: string) {
  const [lease] = await ctx.db
    .select({
      batch: keyLease.batchId,
      withdrawn: sql<boolean>`bool_or(${keyLease.context} ? 'withdrawn')`,
    })
    .from(keyLease)
    .where(
      and(
        eq(keyLease.batchId, id),
        ctx.actor.kind === "human"
          ? eq(keyLease.personId, ctx.actor.id)
          : eq(keyLease.requesterId, ctx.actor.id),
      ),
    )
    .groupBy(keyLease.batchId);
  return lease ?? null;
}

export async function endOwnKeyBatch(ctx: RunContext, id: string) {
  const rotate: string[] = [];
  for (const { lease, bundle } of await parts(
    ctx.db,
    id,
    ctx.now,
    ctx.actor.id,
  )) {
    if (lease.stage !== "ready") continue;
    if (lease.revokedAt || Date.parse(lease.expiresAt ?? "") > +ctx.now)
      rotate.push(
        ...(
          await endKeyGrant(ctx, bundle, lease, { endedByRequester: true })
        ).map((name) => keyRef(bundle, name)),
      );
    else rotate.push(...lease.fetched.map((name) => keyRef(bundle, name)));
  }
  return { id, rotate };
}
/**
 * What an answer on a key card did, read from the lease changes it recorded:
 * the keys released now and those that went on to a collection owner, by
 * reference. Names only. Null when the answer moved no lease.
 */
export type KeyOutcome = {
  released: string[];
  waiting: { handle: string; keys: string[] }[];
};
export async function keyReviewOutcome(
  db: Db,
  changes: Change[],
  reviewId: string,
): Promise<KeyOutcome | null> {
  const moved = changes.flatMap((change) =>
    change.entity === "key_lease" &&
    change.before?.reviewId === reviewId &&
    change.after
      ? [change.after as unknown as Lease]
      : [],
  );
  if (!moved.length) return null;
  const bundles = await db
    .select({ bundle: keyBundle, owner: actor.handle })
    .from(keyBundle)
    .innerJoin(actor, eq(actor.id, keyBundle.ownerId))
    .where(inArray(keyBundle.id, [...new Set(moved.map((l) => l.bundleId))]));
  const released: string[] = [];
  const waiting: { handle: string; keys: string[] }[] = [];
  for (const lease of moved) {
    const found = bundles.find(({ bundle }) => bundle.id === lease.bundleId);
    if (!found || (lease.stage !== "ready" && lease.stage !== "owner"))
      continue;
    const keys = lease.selected.map((name) => keyRef(found.bundle, name));
    const entry = waiting.find((w) => w.handle === found.owner);
    if (lease.stage === "ready") released.push(...keys);
    else if (entry) entry.keys.push(...keys);
    else waiting.push({ handle: found.owner, keys });
  }
  return { released, waiting };
}
export async function applyKeyReview(
  ctx: RunContext,
  row: typeof request.$inferSelect,
  selected: string[],
  note?: string,
) {
  const review = row.approval?.review;
  if (!review) return;
  const recipient = found(
    await ctx.db.query.actor.findFirst({
      where: eq(actor.id, row.requesterId),
    }),
    "Requester",
  );
  const extension =
    !!selected.length &&
    review.card?.installation &&
    review.card.items.every(
      (item) => item.prior && !item.prior.differences.length,
    );
  const pending = (await parts(ctx.db, review.batch, ctx.now)).filter(
    ({ lease }) => lease.reviewId === row.id && lease.stage === review.stage,
  );
  if (extension && pending.length !== review.card?.items.length)
    conflict("The original release changed or ended. Request fresh approval.");
  if (extension && selected.length !== review.keys.length)
    validation(
      "Extend the exact set shown on the card, or request a new release.",
    );
  for (const [index, { lease, bundle, destinationLive }] of pending.entries()) {
    // Cards name keys as collection/NAME; cards from before collections
    // could hold a name only once, so a bare name still matches there.
    const keep = lease.selected.filter(
      (name) =>
        selected.includes(keyRef(bundle, name)) || selected.includes(name),
    );
    const valid =
      !lease.revokedAt &&
      destinationLive &&
      !bundle.archivedAt &&
      bundle.revision === lease.revision;
    if (extension) {
      const prior = review.card?.items.find(
        (item) => item.bundle === collectionOf(bundle),
      )?.prior;
      if (
        !valid ||
        !prior ||
        lease.scope.needsOwner ||
        lease.context.runId ||
        !lease.connectionId
      )
        conflict(
          "The original release changed or ended. Request fresh approval.",
        );
      const { lease: source } = await extensionSource(
        ctx,
        prior.id,
        recipient,
        lease.connectionId,
      );
      if (
        source.bundleId !== bundle.id ||
        source.context.taskId !== lease.context.taskId ||
        source.expiresAt !== prior.until ||
        !sameNames(source.selected, keep)
      )
        conflict(
          "The original release changed or ended. Request fresh approval.",
        );
      const existing = await existingExtension(
        ctx,
        source.id,
        lease.requesterId,
        lease.connectionId,
      );
      if (existing && !existing.revokedAt) {
        await ctx.audit.update("key_lease", lease, {
          ...extensionTerms(source),
          reusedId: existing.id,
          reviewId: null,
          ...(note ? { context: { ...lease.context, note } } : {}),
        });
        continue;
      }
      const added = await ctx.audit.update("key_lease", lease, {
        ...extensionTerms(source),
        reviewId: null,
        ...(note ? { context: { ...lease.context, note } } : {}),
      });
      await recordExtension(ctx, added, index < pending.length - 1);
      continue;
    }
    const next =
      !keep.length || !valid
        ? "refused"
        : review.stage === "person" && lease.scope.needsOwner
          ? "owner"
          : "ready";
    await ctx.audit.update("key_lease", lease, {
      stage: next,
      vouched: lease.vouched || (valid && keep.length > 0),
      selected: valid ? keep : [],
      ownerApproved: next === "ready" && row.ownerId === bundle.ownerId,
      reviewId: null,
      ...(note ? { context: { ...lease.context, note } } : {}),
    });
  }
  await advance(ctx, review.batch, recipient);
}
export async function status(ctx: OpContext, batch: string) {
  const all = (await parts(ctx.db, batch, ctx.now)).filter(
    ({ lease, bundle }) =>
      lease.requesterId === ctx.actor.id ||
      lease.personId === ctx.actor.id ||
      (bundle.ownerId === ctx.actor.id && lease.vouched),
  );
  if (!all.length) forbidden("This key request is unavailable.");
  return describeKeyStatus(all, batch, ctx.now, ctx.origin);
}

export async function keyRequesterStatus(
  db: Db,
  batch: string,
  requester: string,
  now: Date,
  origin?: string,
) {
  const all = await parts(db, batch, now, requester);
  return all.length ? describeKeyStatus(all, batch, now, origin) : null;
}

function describeKeyStatus(
  all: (Part & { destinationLive: boolean })[],
  batch: string,
  now: Date,
  origin?: string,
) {
  const items = all.map(({ lease, bundle, destinationLive }) => {
    const expired =
      Date.parse(lease.expiresAt ?? lease.context.deadline) <= +now;
    const state = lease.context.withdrawn
      ? "withdrawn"
      : lease.revokedAt || !destinationLive
        ? "revoked"
        : expired
          ? "expired"
          : lease.stage === "refused" ||
              lease.revision !== bundle.revision ||
              bundle.archivedAt
            ? "refused"
            : lease.stage;
    // Each key by its reference, so two collections' DATABASE_URL differ.
    const refs = (names: string[]) => names.map((n) => keyRef(bundle, n));
    return {
      id: lease.id,
      bundle: bundle.name,
      collection: collectionOf(bundle),
      owner: bundle.ownerId,
      state,
      requested: refs(lease.requested),
      selected: refs(lease.selected),
      refused: refs(
        state === "withdrawn"
          ? []
          : state === "refused"
            ? lease.requested
            : lease.requested.filter((k) => !lease.selected.includes(k)),
      ),
      // `zack keys run` takes the whole collection when the grant covers it.
      run:
        lease.selected.length > 1 &&
        bundle.variables.every((n) => lease.selected.includes(n))
          ? [collectionOf(bundle)]
          : refs(lease.selected),
      reviewId: lease.reviewId,
      // The Inbox card a person decides this part on (request.* url).
      card: lease.reviewId
        ? workspaceUrl({ origin }, `/inbox?r=${lease.reviewId}`)
        : null,
      minutes: lease.minutes,
      expiresAt: lease.expiresAt,
      fetched: refs(lease.fetched),
      note: lease.context.note ?? null,
    };
  });
  const notes = [...new Set(items.flatMap((i) => (i.note ? [i.note] : [])))];
  const pending = items
    .filter((i) => i.state === "person" || i.state === "owner")
    .flatMap((i) => i.selected);
  const ready = items.filter((i) => i.state === "ready");
  const approved = ready.flatMap((i) => i.selected);
  const refused = items.flatMap((i) => i.refused);
  const ended = items
    .filter((i) => i.state === "expired" || i.state === "revoked")
    .flatMap((i) => i.selected);
  const selfEnded =
    ended.length > 0 &&
    all
      .filter(({ lease }) => lease.revokedAt && !lease.context.withdrawn)
      .every(({ lease }) => Boolean(lease.context.endedByRequester)) &&
    all.some(({ lease }) =>
      Boolean(lease.revokedAt && lease.context.endedByRequester),
    );
  const withdrawn = items
    .filter((i) => i.state === "withdrawn")
    .flatMap((i) => i.requested);
  // Every card a person releases keys on, while they wait: the links to pass on.
  const links = [
    ...new Set(
      items.flatMap((i) =>
        (i.state === "person" || i.state === "owner") && i.reviewId
          ? [workspaceUrl({ origin }, `/inbox?r=${i.reviewId}`)]
          : [],
      ),
    ),
  ];
  // The one link to hand a person: the card still waiting, else the first.
  const url = links[0] ?? items.find((i) => i.card)?.card ?? null;
  const next = pending.length
    ? `${cardNext(links, batch)} No longer needed? request.stop ${batch} with a reason.`
    : approved.length
      ? `${nextRun(ready, all)} When done early: zack request stop ${batch} --reason "Done".`
      : withdrawn.length && !refused.length
        ? "nothing; ask again with key.request if you need keys later."
        : selfEnded && !refused.length
          ? "the grant is ended; a new key.request starts a new grant."
          : "tell your person; ask again only with a changed request.";
  return {
    id: batch,
    url,
    next,
    deadline: all[0].lease.context.deadline,
    items,
    pending,
    approved,
    ended,
    refused,
    notes,
    summary: [
      `Approved: ${approved.join(", ") || "none"}.`,
      `Pending: ${pending.join(", ") || "none"}.`,
      `Refused: ${refused.join(", ") || "none"}.`,
      ended.length ? `Ended: ${ended.join(", ")}.` : "",
      withdrawn.length ? `Withdrawn: ${withdrawn.join(", ")}.` : "",
      notes.length ? `Note from the reviewer: ${notes.join(" / ")}.` : "",
      `Next: ${next}`,
    ]
      .filter(Boolean)
      .join(" "),
  };
}
/**
 * The command that uses what was approved. One process gets one value per
 * name, so collections that share a name (two DATABASE_URL) run apart.
 */
function nextRun(
  ready: { id: string; run: string[] }[],
  all: { lease: { id: string; selected: string[] } }[],
) {
  const names = ready.flatMap(
    (i) => all.find((a) => a.lease.id === i.id)?.lease.selected ?? [],
  );
  const run = (refs: string[]) =>
    `zack keys run ${refs.join(" ")} -- your-program`;
  if (new Set(names).size === names.length)
    return `${run(ready.flatMap((i) => i.run))}.`;
  return `${ready.map((i) => run(i.run)).join("; ")}. One run per collection: they share a name.`;
}
export const orderStatus = defineOp({
  name: "key.status",
  kind: "read",
  summary: "Show approved, pending and refused names for a request.",
  positional: ["id"],
  input: z.strictObject({ id: recordId }),
  handler: (ctx, { id }) => status(ctx, id),
});
// A reference: NAME, alias, collection or collection/NAME.
const names = z.array(requestLine(161)).min(1).max(64);
export const ask = defineOp({
  name: "key.request",
  kind: "write",
  summary:
    "Ask for a collection or key with reason and minutes. Request in the CLI profile you run from. Wait. Never print values.",
  positional: ["name"],
  input: z.strictObject({
    name: requestLine(161).optional(),
    names: names.optional(),
    reason: requestLine(160),
    minutes,
    machine: requestLine(120).optional(),
    task: taskRef.optional(),
  }),
  async handler(ctx, input) {
    const requested = input.names ?? (input.name ? [input.name] : []);
    if (!requested.length || (input.names && input.name))
      validation("Supply a service name or an array of names.");
    const catalog = (await ctx.db.select().from(keyBundle)).filter((b) =>
      visibleBundle(ctx, b),
    );
    const selected = new Map<Bundle, Set<string>>();
    for (const ref of requested) {
      const { bundle: b, names } = resolveRef(catalog, ref);
      const set = selected.get(b) ?? new Set<string>();
      for (const k of names) set.add(k);
      selected.set(b, set);
    }
    const flat = [...selected.values()].flatMap((set) => [...set]);
    if (selected.size > 8 || flat.length > 64)
      validation("Choose up to 64 keys from up to eight collections.");
    const person = found(
      await ctx.db.query.actor.findFirst({
        where: eq(actor.id, personOf(ctx.actor) ?? ctx.actor.id),
      }),
      "Person",
    );
    if (person.kind !== "human" || person.disabledAt)
      forbidden("An active human identity is required.");
    const mode = await effectiveActionMode(ctx, "other");
    if (mode === "never") forbidden("Agent policy forbids this request.");
    await limitRequests(ctx);
    const taskId = input.task ? (await getTask(ctx, input.task)).id : null;
    await assertRequestTaskVisible(ctx, taskId);
    await assertRequestTaskAvailable(ctx, taskId);
    const run = taskId ? await sessionRun(ctx, taskId) : null;
    let reportedMachine = input.machine ? requestText(input.machine) : null;
    if (run?.workerId) {
      const registered = await ctx.db.query.worker.findFirst({
        where: and(
          eq(worker.id, run.workerId),
          eq(worker.agentId, ctx.actor.id),
        ),
      });
      if (
        !registered ||
        (reportedMachine && registered.machine !== reportedMachine)
      )
        forbidden(
          "Request this run’s bundle from its registered worker machine.",
        );
      reportedMachine = registered.machine;
    }
    const { machine, connectionId } = await requestDestination(
      ctx,
      person.id,
      reportedMachine,
    );
    const batchId = randomUUID();
    for (const [bundle, keys] of selected) {
      const needsOwner =
        person.id !== bundle.ownerId &&
        (bundle.alwaysAsk || !(await standing(ctx, bundle, person)));
      const context = {
        reason: requestText(input.reason),
        taskId,
        runId: run?.id ?? null,
        deadline: new Date(+ctx.now + 86400000).toISOString(),
        askedFrom: ctx.connectionId ?? null,
      };
      const prior =
        ctx.actor.kind === "agent" &&
        (await priorRelease(ctx, person.id, {
          bundleId: bundle.id,
          requesterId: ctx.actor.id,
          machine,
          connectionId,
          requested: [...keys],
          minutes: input.minutes,
          context,
        }));
      const automatic =
        !prior &&
        ctx.actor.kind === "agent" &&
        mode === "self" &&
        bundle.lowRisk &&
        (bundle.rules[person.id] ?? 0) >= input.minutes &&
        !(person.id === bundle.ownerId && bundle.alwaysAsk);
      const stage =
        ctx.actor.kind === "agent" && !automatic
          ? "person"
          : needsOwner
            ? "owner"
            : "ready";
      await ctx.audit.insert("key_lease", {
        id: randomUUID(),
        batchId,
        vouched: stage !== "person",
        requesterId: ctx.actor.id,
        bundleId: bundle.id,
        stage,
        requested: [...keys],
        selected: [...keys],
        ownerApproved:
          ctx.actor.kind === "human" && person.id === bundle.ownerId,
        context,
        scope: {
          workerId: run?.workerId ?? null,
          needsOwner,
        },
        revision: bundle.revision,
        machine,
        connectionId,
        minutes: input.minutes,
        personId: person.id,
        automatic,
      });
    }
    await advance(ctx, batchId, ctx.actor);
    const result = await status(ctx, batchId);
    const related = await relatedKeyActivity(
      ctx,
      [...selected].flatMap(([bundle, keys]) =>
        [...keys].map((name) => ({ bundleId: bundle.id, name })),
      ),
    );
    return related
      ? {
          ...result,
          related,
          summary: `${result.summary} ${relatedSummary(related, batchId)}`,
        }
      : result;
  },
});
