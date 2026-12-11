import { and, eq, isNull } from "drizzle-orm";
import { z } from "zod";
import { areaDisabled, isAreaOn } from "../areas.ts";
import {
  type ActionMode,
  type AutonomyPreset,
  actor,
  autonomyPresets,
  type RequestActionKind,
  requestActionKinds,
} from "../db/schema.ts";
import { forbidden, found } from "../errors.ts";
import { defineOp, type OpContext } from "./define.ts";
import { actorRef } from "./fields.ts";

export const actionKind = z.enum(requestActionKinds);
const mode = z.enum(["self", "approval", "never"]);

export const autonomyPreset = z.enum(autonomyPresets);

export function ownerPreset(owner: Pick<OpContext["actor"], "autonomyPreset">) {
  return owner.autonomyPreset ?? "safe";
}

export function presetActionMode(
  preset: AutonomyPreset,
  kind: RequestActionKind,
): ActionMode {
  if (preset === "self") return "self";
  if (preset === "approval") return "approval";
  if (kind === "move-money") return "never";
  if (kind === "delete") return "approval";
  return "self";
}

export async function effectiveActionPolicy(
  ctx: OpContext,
  requester = ctx.actor,
) {
  const [owner] = requester.ownerId
    ? await ctx.db
        .select({ autonomyPreset: actor.autonomyPreset })
        .from(actor)
        .where(
          and(
            eq(actor.id, requester.ownerId),
            eq(actor.kind, "human"),
            isNull(actor.disabledAt),
          ),
        )
    : [];
  function modeFor(kind: RequestActionKind): ActionMode {
    if (requester.kind !== "agent") return "self";
    if (!owner) return "never";
    const override = requester.actionPolicy?.[kind];
    if (override === "never") return override;
    const preset = ownerPreset(owner);
    return preset === "approval"
      ? "approval"
      : (override ?? presetActionMode(preset, kind));
  }
  return Object.fromEntries(
    requestActionKinds.map((kind) => [kind, modeFor(kind)]),
  ) as Record<RequestActionKind, ActionMode>;
}

export async function effectiveActionMode(
  ctx: OpContext,
  kind: RequestActionKind,
  requester = ctx.actor,
) {
  return (await effectiveActionPolicy(ctx, requester))[kind];
}

export const setActionPolicy = defineOp({
  name: "agent.action-policy",
  kind: "write",
  summary: "As owner, set an action category to self, approval or never.",
  positional: ["agent", "actionKind", "mode"],
  input: z.strictObject({ agent: actorRef, actionKind, mode }),
  async handler(ctx, input) {
    if (input.actionKind === "run-task" && !(await isAreaOn(ctx.db, "runner")))
      throw areaDisabled("runner");
    if (ctx.actor.kind !== "human")
      forbidden("Only a human can manage agent action policy.");
    const [target] = await ctx.db
      .select()
      .from(actor)
      .where(
        and(
          eq(actor.handle, input.agent),
          eq(actor.ownerId, ctx.actor.id),
          eq(actor.kind, "agent"),
          isNull(actor.disabledAt),
        ),
      );
    const current = found(target, "Owned agent");
    const actionPolicy = {
      ...current.actionPolicy,
      [input.actionKind]: input.mode,
    };
    await ctx.audit.update("actor", current, { actionPolicy });
    return { agent: input.agent, actionPolicy };
  },
});
