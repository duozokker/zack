import {
  cpSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PGlite } from "@electric-sql/pglite";
import { pg_trgm } from "@electric-sql/pglite/contrib/pg_trgm";
import { drizzle } from "drizzle-orm/pglite";
import { migrate } from "drizzle-orm/pglite/migrator";
import { afterAll, describe, expect, it } from "vitest";
import { migrationsFolder } from "../src/db/index.ts";

/**
 * A workspace that never chose to require projects gets the new default
 * (projects optional); one whose history shows it turned the rule back on
 * keeps it.
 */
const before = mkdtempSync(join(tmpdir(), "zack-migrations-"));
cpSync(migrationsFolder, before, { recursive: true });
const journal = join(before, "meta", "_journal.json");
const entries = JSON.parse(readFileSync(journal, "utf8"));
entries.entries = entries.entries.filter(
  (entry: { tag: string }) => entry.tag < "0018",
);
writeFileSync(journal, JSON.stringify(entries));

afterAll(() => rmSync(before, { recursive: true, force: true }));

async function upgraded(history: "none" | "switched back on") {
  const client = new PGlite({ extensions: { pg_trgm } });
  const db = drizzle(client);
  await migrate(db, { migrationsFolder: before });
  if (history === "switched back on") {
    const { rows } = await client.query<{ id: string }>(
      `select id from time_settings`,
    );
    const id = rows[0].id;
    for (const [from, to] of [
      [true, false],
      [false, true],
    ])
      await client.query(
        `insert into event (at, via, op, entity, entity_id, before, after, changes, summary)
         values (now(), 'api', 'time.settings_update', 'time_settings', $1, $2, $3, $4, 'settings')`,
        [
          id,
          { requireProject: from },
          { requireProject: to },
          JSON.stringify([
            {
              entity: "time_settings",
              id,
              before: { requireProject: from },
              after: { requireProject: to },
            },
          ]),
        ],
      );
  }
  await migrate(db, { migrationsFolder });
  const { rows } = await client.query<{ require_project: boolean }>(
    `select require_project from time_settings`,
  );
  await client.close();
  return rows[0].require_project;
}

describe("the time settings migration", () => {
  it("makes projects optional where the seeded value was never chosen", async () => {
    expect(await upgraded("none")).toBe(false);
  }, 60_000);

  it("keeps the rule where the workspace switched it back on", async () => {
    expect(await upgraded("switched back on")).toBe(true);
  }, 60_000);
});
