import { fileURLToPath } from "node:url";
import { sql } from "drizzle-orm";
import type { PgDatabase, PgQueryResultHKT } from "drizzle-orm/pg-core";
import { drizzle } from "drizzle-orm/postgres-js";
import { migrate } from "drizzle-orm/postgres-js/migrator";
import postgres from "postgres";
import { type DispatchDeadline, remainingTime } from "../deadline.ts";
import { OpError } from "../errors.ts";
import { installBuiltInPlaybooks } from "../ops/playbooks-install.ts";
import * as schema from "./schema.ts";

export type Db = PgDatabase<PgQueryResultHKT, typeof schema>;
export const migrationsFolder = fileURLToPath(
  new URL("./migrations/", import.meta.url),
);

/** The rows of a raw `execute`, whichever driver answered. */
export function resultRows<T>(result: unknown): T[] {
  return Array.isArray(result)
    ? (result as T[])
    : ((result as { rows?: T[] })?.rows ?? []);
}

export function createDb(url: string) {
  const client = postgres(url, { prepare: false, onnotice: () => {} });
  const db = drizzle(client, { schema });
  return {
    db,
    migrate: async (folder = migrationsFolder) => {
      // Hold the lock on a dedicated connection while Drizzle applies the migration.
      const connection = postgres(url, { max: 1, onnotice: () => {} });
      const lockDb = drizzle(connection);
      try {
        await lockDb.execute(sql`select pg_advisory_lock(60217001)`);
        await migrate(db, { migrationsFolder: folder });
        await installBuiltInPlaybooks(db);
      } finally {
        await connection.end();
      }
    },
    close: () => client.end({ timeout: 5 }),
  };
}

export async function writeTransaction<T>(
  db: Db,
  run: (tx: Db) => Promise<T>,
  deadline?: DispatchDeadline,
) {
  if (deadline) remainingTime(deadline);
  return db.transaction(async (tx) => {
    // All domain writes share the lock, including the scheduler and auth provisioning.
    if (deadline) {
      const ms = String(remainingTime(deadline));
      await tx.execute(
        sql`select set_config('statement_timeout', ${ms}, true), set_config('lock_timeout', ${ms}, true)`,
      );
    }
    try {
      await tx.execute(sql`select pg_advisory_xact_lock(60217002)`);
    } catch (error) {
      const cause =
        error && typeof error === "object" && "cause" in error
          ? error.cause
          : error;
      if (
        deadline &&
        cause &&
        typeof cause === "object" &&
        "code" in cause &&
        (cause.code === "55P03" || cause.code === "57014")
      )
        throw new OpError(
          "conflict",
          "Operation timed out waiting for the write lock.",
        );
      throw error;
    }
    if (deadline) remainingTime(deadline);
    return run(tx);
  });
}

/**
 * A write transaction whose nested operations defer their live events and
 * background jobs until this transaction has committed. On rollback, none run.
 */
export async function deferredTransaction<T>(
  db: Db,
  run: (tx: Db, deferred: ((db: Db) => void)[]) => Promise<T>,
) {
  const deferred: ((db: Db) => void)[] = [];
  const result = await writeTransaction(db, (tx) => run(tx, deferred));
  for (const settle of deferred) settle(db);
  return result;
}
