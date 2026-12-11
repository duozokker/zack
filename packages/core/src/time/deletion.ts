import type { NextCall } from "../contract.ts";
import { forbidden } from "../errors.ts";
import type { RunContext } from "../ops/define.ts";
import { blocked, counted } from "../ops/deletion.ts";
import { type Entry, frozenTime, humanActor, settings } from "./access.ts";

/**
 * Who may remove recorded time: the person or an owner, an agent only what it
 * recorded itself, and nothing that is protected.
 */
export async function checkRemovable(ctx: RunContext, entries: Entry[]) {
  const person = await humanActor(ctx);
  for (const entry of entries)
    if (entry.actorId !== person.id && person.role !== "owner")
      forbidden("Ask the workspace owner to remove another person's time.");
  await protectTime(ctx, entries);
  for (const entry of entries)
    if (ctx.actor.kind === "agent" && entry.createdBy !== ctx.actor.id)
      forbidden("Agents may remove only the entries they recorded.");
}

export async function protectTime(
  ctx: RunContext,
  entries: Entry[],
  alternatives: NextCall[] = [],
) {
  if (!entries.length) return;
  const config = await settings(ctx);
  const frozen = [];
  const calls = new Map<string, NextCall>();
  for (const entry of entries) {
    const reasons = await frozenTime(ctx, entry, config);
    if (!reasons.length) continue;
    frozen.push(
      `${entry.id}: ${reasons.map(({ message }) => message).join(" ")}`,
    );
    for (const { op, input } of reasons) {
      const exact = op === "time.uninvoice" ? { ids: [entry.id] } : input;
      calls.set(JSON.stringify([op, exact]), { op, input: exact });
    }
  }
  if (frozen.length)
    blocked(
      "Protected time blocks this change.",
      [counted("time entries", frozen)],
      [...[...calls.values()].slice(0, 5), ...alternatives],
    );
}
