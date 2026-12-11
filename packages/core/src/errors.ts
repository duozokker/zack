import type { ErrorCode, ErrorDetails } from "./contract.ts";

export class OpError extends Error {
  constructor(
    public code: ErrorCode,
    message: string,
    public hint?: string,
    public details?: ErrorDetails,
  ) {
    super(message);
  }
}
/**
 * The next step when a time entry would end after now. The web client
 * matches it to say so in the person's language, so both read this one.
 */
export const timeAfterNowHint =
  "Choose a start and end at or before the current time.";
export function validation(message: string, hint?: string): never {
  throw new OpError("validation", message, hint);
}
export function maxLengthMessage(limit: number, length: number) {
  return `Use at most ${limit} characters (received ${length})`;
}
export function forbidden(message: string, hint?: string): never {
  throw new OpError("forbidden", message, hint);
}
export function conflict(message: string, hint?: string): never {
  throw new OpError("conflict", message, hint);
}
/** A lookup's row, or not_found: lookups answer undefined or null for none. */
export function found<T>(value: T | null | undefined, what: string): T {
  if (value === undefined || value === null)
    throw new OpError("not_found", `${what} not found.`);
  return value;
}

export function operationHint(name: string) {
  return `Read docs.get with {"name":"operations","operation":"${name}"} for the input schema.`;
}
