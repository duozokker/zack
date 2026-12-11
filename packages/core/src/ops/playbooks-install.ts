import type { PgDatabase, PgQueryResultHKT } from "drizzle-orm/pg-core";
import * as schema from "../db/schema.ts";
import { builtInPlaybooks } from "./playbooks-builtin.ts";

/**
 * Installs the nine built-in validation playbooks idempotently right after
 * database migrations run. Read operations never write playbooks.
 */
export async function installBuiltInPlaybooks(
  db: PgDatabase<PgQueryResultHKT, typeof schema>,
) {
  await db
    .insert(schema.playbook)
    .values(
      builtInPlaybooks.map((item) => ({
        slug: item.slug,
        name: item.name,
        whenToUse: item.whenToUse,
        hypothesisTemplate: item.hypothesisTemplate,
        metric: item.metric,
        defaultThreshold: item.defaultThreshold,
        typicalDurationDays: item.typicalDurationDays,
        durationLabel: item.durationLabel,
        steps: item.steps,
        notice: item.notice,
        builtIn: true,
      })),
    )
    .onConflictDoNothing({ target: schema.playbook.slug });
}
