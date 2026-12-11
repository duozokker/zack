import { createHash } from "node:crypto";
import { and, eq, lt } from "drizzle-orm";
import { z } from "zod";
import type { Db } from "../db/index.ts";
import { idempotencyKey as keys } from "../db/schema.ts";
import { conflict, validation } from "../errors.ts";

const keyFormat = z.string().trim().min(1).max(200);

const window = 86_400_000;

/** The key a call carries: from its input, else from the transport. */
export function requestedKey(input: unknown, transport?: string) {
  const given =
    input && typeof input === "object" && "idempotencyKey" in input
      ? input.idempotencyKey
      : transport;
  if (given === undefined) return undefined;
  const parsed = keyFormat.safeParse(given);
  if (!parsed.success)
    validation(
      "idempotencyKey: Send 1 to 200 characters.",
      "Use one random key per intended write, such as a UUID.",
    );
  return parsed.data;
}

/**
 * What the call asks for, without its key: a hash of the validated input
 * with sorted object keys. Undefined when the input is invalid, so the
 * operation reports the validation error instead of replaying.
 */
export function fingerprint(
  schema: { safeParse(input: unknown): { success: boolean; data?: unknown } },
  input: unknown,
) {
  const parsed = schema.safeParse(input);
  if (!parsed.success) return undefined;
  const sorted = (value: unknown): unknown =>
    Array.isArray(value)
      ? value.map(sorted)
      : value && typeof value === "object"
        ? Object.fromEntries(
            Object.entries(value)
              .sort(([a], [b]) => (a < b ? -1 : 1))
              .map(([name, item]) => [name, sorted(item)]),
          )
        : value;
  // Only the call's own replay key; a nested field of that name is input.
  const top = parsed.data;
  const data =
    top && typeof top === "object" && !Array.isArray(top)
      ? Object.fromEntries(
          Object.entries(top).filter(([name]) => name !== "idempotencyKey"),
        )
      : top;
  return createHash("sha256")
    .update(JSON.stringify(sorted(data) ?? null))
    .digest("hex");
}

/**
 * The stored first result for this actor and key, if it is younger than a day.
 * Runs inside the write transaction, after the shared write lock is held.
 */
export async function replay(
  db: Db,
  actorId: string,
  op: string,
  key: string,
  print: string,
  now: Date,
) {
  const since = new Date(now.getTime() - window).toISOString();
  // Expired keys of this actor are free to use again.
  await db
    .delete(keys)
    .where(and(eq(keys.actorId, actorId), lt(keys.createdAt, since)));
  const [row] = await db
    .select()
    .from(keys)
    .where(and(eq(keys.actorId, actorId), eq(keys.key, key)));
  if (!row) return undefined;
  if (row.op !== op)
    conflict(
      `This idempotencyKey was already used for ${row.op}.`,
      "Use a new key for each intended write.",
    );
  if (row.fingerprint !== print)
    conflict(
      "This idempotencyKey was already used with different input.",
      "A retry repeats the same request; use a new key for a changed one.",
    );
  return { data: (row.result as { data: unknown }).data };
}

export async function remember(
  db: Db,
  actorId: string,
  op: string,
  key: string,
  print: string,
  data: unknown,
  now: Date,
) {
  await db.insert(keys).values({
    actorId,
    key,
    op,
    fingerprint: print,
    result: { data: JSON.parse(JSON.stringify(data ?? null)) },
    createdAt: now.toISOString(),
  });
}
