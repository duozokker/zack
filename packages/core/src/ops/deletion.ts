import { z } from "zod";
import { readAreas } from "../areas.ts";
import type { Blocker, NextCall } from "../contract.ts";
import { requireRecordChange } from "../db/record-areas.ts";
import { OpError } from "../errors.ts";
import type { Entity, Row } from "../events.ts";
import type { approvalPayload } from "./approval-action.ts";
import type { RunContext } from "./define.ts";
import { authorizeActionDispatch } from "./requests.ts";

export const dryRun = z
  .boolean()
  .optional()
  .describe("Preview counts and examples. No writes or history.");

type Effect = "deleted" | "moved" | "kept";
type AuditPrimary = NonNullable<Parameters<RunContext["audit"]["flush"]>[2]>;
export type DeletionResult = {
  id: string;
  dryRun: boolean;
  deleted: Blocker[];
  moved: Blocker[];
  kept: Blocker[];
  irreversible: string[];
  eventId: string | null;
  approvalPayload?: z.output<typeof approvalPayload>;
};

export function counted(kind: string, refs: readonly string[]): Blocker {
  return { kind, count: refs.length, examples: refs.slice(0, 5) };
}

export function blocked(
  message: string,
  blockers: Blocker[],
  next: NextCall[],
): never {
  const summary = blockers
    .map(
      ({ kind, count, examples }) =>
        `${count} ${kind}${examples.length ? ` (${examples.join(", ")})` : ""}`,
    )
    .join("; ");
  const hint = next
    .map(({ op, input }) => `${op} ${JSON.stringify(input)}`)
    .join(" or ");
  throw new OpError(
    "conflict",
    summary ? `${message} ${summary}.` : message,
    hint || undefined,
    {
      blockers,
      next,
    },
  );
}

export class Deletion {
  private removesRecords = false;
  private removalPrimary?: AuditPrimary;
  private previewChecks: (() => Promise<void>)[] = [];
  private steps: (() => Promise<unknown>)[] = [];
  private result: DeletionResult;

  constructor(
    private ctx: RunContext,
    id: string,
    dryRun = false,
  ) {
    this.result = {
      id,
      dryRun,
      deleted: [],
      moved: [],
      kept: [],
      irreversible: [],
      eventId: null,
    };
  }

  add(
    effect: Effect,
    kind: string,
    refs: readonly string[],
    apply?: () => Promise<unknown>,
  ) {
    if (!refs.length) return;
    this.result[effect].push(counted(kind, refs));
    if (apply) this.steps.push(apply);
  }

  /** A step the preview and the result do not mention (someone's private meeting). */
  quietly(apply: () => Promise<unknown>) {
    this.steps.push(apply);
  }

  include(effect: Effect, group: Blocker) {
    if (group.count) this.result[effect].push(group);
  }

  remove<E extends Entity>(
    entity: E,
    rows: Row<E>[],
    ref: (row: Row<E>) => string = (row) => String(row.id),
    irreversible = false,
  ) {
    if (rows.length) this.removesRecords = true;
    if (this.result.dryRun && rows.length)
      this.previewChecks.push(async () => {
        const areas = await readAreas(this.ctx.db);
        for (const row of rows)
          await requireRecordChange(
            this.ctx.db,
            async () => areas,
            entity,
            row,
            null,
          );
      });
    const target = rows.find((row) => row.id === this.result.id);
    const first = target ?? rows[0];
    if (entity !== "doc_version" && first && (!this.removalPrimary || target))
      this.removalPrimary = { entity, id: String(first.id) };
    this.add("deleted", entity, rows.map(ref), async () => {
      for (const row of rows)
        await this.ctx.audit.remove(entity, row, irreversible);
    });
  }

  irreversible(message: string) {
    this.result.irreversible.push(message);
  }

  async finish(summary: string, primary?: AuditPrimary) {
    for (const check of this.previewChecks) await check();
    if (this.removesRecords && this.ctx.deletion) {
      const { operation, parameters } = this.ctx.deletion;
      const payload = {
        kind: "delete" as const,
        target: operation,
        values: [
          { name: "record-id", value: this.result.id },
          { name: "parameters", value: JSON.stringify(parameters) },
        ],
      };
      if (this.result.dryRun) this.result.approvalPayload = payload;
      else {
        await authorizeActionDispatch(this.ctx, payload, { taskId: null });
        primary ??= this.removalPrimary;
      }
    }
    if (!this.result.dryRun) {
      for (const step of this.steps) await step();
      const event = await this.ctx.audit.flush(summary, undefined, primary);
      this.result.eventId = event?.id ?? null;
    }
    return this.result;
  }
}
