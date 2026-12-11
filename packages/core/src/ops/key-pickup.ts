import { z } from "zod";
import { keyBundle } from "../db/schema.ts";
import { forbidden, found, validation } from "../errors.ts";
import { defineOp } from "./define.ts";
import {
  collectionOf,
  resolveRef,
  variable,
  visibleBundle,
} from "./key-bundles.ts";
import { matchesDestination } from "./key-destinations.ts";
import { activeGrants, approvedKey, explainMissing } from "./key-grants.ts";
import { countAttempt, readValue, versionsOf } from "./key-values.ts";
import { requestLine } from "./request-text.ts";

export const fetchKeys = defineOp({
  name: "key.fetch",
  kind: "write",
  summary:
    "Inject approved values under their real names: zack keys run <collection | NAME…> -- <program>. MCP returns instructions.",
  input: z.strictObject({
    names: z.array(requestLine(161)).min(1).max(64),
    machine: requestLine(120).optional(),
  }),
  prepare: countAttempt,
  async handler(ctx, input) {
    if (ctx.via === "mcp")
      return {
        delivery:
          "Use zack keys run <approved names> -- <program> on the destination machine.",
      };
    if (ctx.via !== "cli" && ctx.via !== "api")
      forbidden("Use the private CLI or REST for process injection.");
    const active = await activeGrants(ctx);
    // What each reference means comes from the collections the caller can
    // see, exactly as for key.request; the grant is then looked up by that
    // collection's id, so a grant elsewhere can never stand in for it.
    const catalog = (await ctx.db.select().from(keyBundle)).filter((b) =>
      visibleBundle(ctx, b),
    );
    const usable = active.grants.filter(({ lease }) =>
      matchesDestination(lease, input.machine, ctx.connectionId),
    );
    const covers = (bundleId: string, name: string) =>
      usable.some(
        (g) => g.bundle.id === bundleId && g.lease.selected.includes(name),
      );
    const values: Record<string, string> = {};
    // Which collection (by id) set each variable, and its label.
    const source = new Map<string, { id: string; label: string }>();
    const fetched = new Map<string, Set<string>>();
    // Per collection: its id and the names taken from it.
    const taken = new Map<string, string[]>();
    for (const ref of new Set(input.names)) {
      const target = resolveRef(catalog, ref, (b, n) => covers(b.id, n));
      const names = target.whole
        ? [
            ...new Set(
              usable
                .filter((g) => g.bundle.id === target.bundle.id)
                .flatMap((g) => g.lease.selected),
            ),
          ]
        : target.names;
      if (!names.length)
        await explainMissing(ctx, ref, input.machine, target.bundle.id, true);
      for (const want of names) {
        const { bundle, lease, name } = await approvedKey(
          ctx,
          active,
          want,
          input.machine,
          target.bundle.id,
        );
        variable.parse(name); // Also protect grants created before a name was reserved.
        // One process gets one DATABASE_URL: two collections cannot both set it.
        const from = source.get(name);
        if (from && from.id !== bundle.id)
          validation(
            `${name} would come from ${from.label} and ${collectionOf(bundle)}. Run one collection at a time.`,
          );
        source.set(name, { id: bundle.id, label: collectionOf(bundle) });
        const row = found(
          (await versionsOf(ctx, bundle, name))[0],
          "Key value",
        );
        values[name] = await readValue(ctx, row);
        taken.set(bundle.id, [...(taken.get(bundle.id) ?? []), name]);
        const names = fetched.get(lease.id) ?? new Set(lease.fetched);
        names.add(name);
        fetched.set(lease.id, names);
      }
    }
    for (const { lease } of active.grants) {
      const names = fetched.get(lease.id);
      if (names)
        await ctx.audit.update("key_lease", lease, { fetched: [...names] });
    }
    // One record per collection, so history names where each value came from.
    for (const [bundleId, names] of taken)
      await ctx.audit.insert("key_access", {
        actorId: ctx.actor.id,
        action: "process",
        bundleId,
        names: [...new Set(names)],
      });
    return { values };
  },
});
