import type { ChainStep } from "./actions";
import type { TaskCard } from "./model";

export class BatchRefusal extends Error {}
type PlanState = Pick<TaskCard, "status" | "assignee" | "plannedOn"> &
  Partial<Pick<TaskCard, "dueOn" | "expiresAt">>;
export type TaskJob = {
  num: number;
  step: () => ChainStep | null;
};

export function currentJob<T extends PlanState>(
  num: number,
  resolve: (num: number) => T | undefined,
  missing: string,
  operation: (row: T) => ChainStep | null,
): TaskJob {
  return {
    num,
    step: () => {
      const task = resolve(num);
      if (!task) throw new BatchRefusal(missing);
      const op = operation(task);
      return op?.name === "todo.plan" && samePlan(task, op.input.on)
        ? null
        : op;
    },
  };
}

export async function applyBatch(
  jobs: readonly TaskJob[],
  send: (op: ChainStep) => Promise<{ events: string[] }>,
) {
  const events: string[] = [];
  const changed: number[] = [];
  const failures: { num: number; error: unknown }[] = [];
  for (const { num, step } of jobs) {
    try {
      const op = step();
      const receipt = op && (await send(op));
      if (receipt?.events.length) {
        changed.push(num);
        events.push(...receipt.events);
      }
    } catch (error) {
      failures.push({ num, error });
    }
  }
  return { changed, failures, events };
}

function samePlan(t: PlanState, day: string | null) {
  return (
    t.plannedOn === day &&
    !t.expiresAt &&
    (day
      ? !!t.assignee && (t.status === "todo" || t.status === "doing")
      : t.status === "backlog" && !!t.dueOn)
  );
}
