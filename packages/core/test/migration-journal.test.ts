import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { migrationsFolder } from "../src/db/index.ts";

/**
 * Drizzle applies a migration only when its journal timestamp is newer than
 * the last one the database has seen. A migration that was written early and
 * renumbered late keeps its old timestamp and is skipped without an error on
 * every database that is already ahead of it, production included.
 */
type Entry = { idx: number; when: number; tag: string };
const { entries } = JSON.parse(
  readFileSync(join(migrationsFolder, "meta", "_journal.json"), "utf8"),
) as { entries: Entry[] };

describe("migration journal", () => {
  it("numbers migrations without gaps, in file order", () => {
    expect(entries.map((entry) => entry.idx)).toEqual(
      entries.map((_, index) => index),
    );
    for (const entry of entries)
      expect(entry.tag.slice(0, 4)).toBe(String(entry.idx).padStart(4, "0"));
  });

  it("gives every migration a newer timestamp than the one before it", () => {
    const late = entries.filter(
      (entry, index) => index > 0 && entry.when <= entries[index - 1].when,
    );
    expect(late.map((entry) => entry.tag)).toEqual([]);
  });

  it("lists exactly the migration files that exist", () => {
    const files = readdirSync(migrationsFolder)
      .filter((file) => file.endsWith(".sql"))
      .map((file) => file.slice(0, -4))
      .sort();
    expect(entries.map((entry) => entry.tag)).toEqual(files);
  });
});
