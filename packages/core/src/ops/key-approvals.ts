import { eq } from "drizzle-orm";
import { actor } from "../db/schema.ts";
import { forbidden } from "../errors.ts";
import { freezeApproval } from "./approval-action.ts";
import type { RunContext } from "./define.ts";
import { limitRequests, notifyOwner } from "./requests.ts";

export async function keyApproval(
  ctx: RunContext,
  ownerId: string,
  target: string,
  values: Record<string, string | number>,
  reason: string,
) {
  await limitRequests(ctx);
  const owner = await ctx.db.query.actor.findFirst({
    where: eq(actor.id, ownerId),
  });
  if (owner?.kind !== "human" || owner.disabledAt)
    forbidden("An active human owner is required.");
  const approval = freezeApproval({
    kind: "other",
    target: `Schlüssel: ${target}`,
    values: Object.entries(values).map(([name, value]) => ({ name, value })),
  });
  const row = await ctx.audit.insert("request", {
    ownerId,
    requesterId: ctx.actor.id,
    approval: { ...approval, resource: "ssh" },
    deadline: new Date(+ctx.now + 86400000).toISOString(),
    question: {
      question: approval.payload.target,
      activity: reason,
      blocker: "",
      options: [],
      recommended: "",
      reason: "",
      fallback: "Keine Freigabe.",
    },
  });
  await notifyOwner(ctx, row);
  return row;
}
