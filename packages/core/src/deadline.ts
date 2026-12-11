import { performance } from "node:perf_hooks";
import { OpError } from "./errors.ts";

export type DispatchDeadline = {
  signal: AbortSignal;
  expiresAt: number;
  onWriteStart?: () => void;
};

export function remainingTime(deadline: DispatchDeadline): number {
  const ms = deadline.expiresAt - performance.now();
  if (deadline.signal.aborted || ms <= 0)
    throw new OpError(
      "conflict",
      "Operation deadline reached before dispatch.",
    );
  return Math.ceil(ms);
}
