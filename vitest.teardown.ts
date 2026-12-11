import { rm } from "node:fs/promises";
import { basename } from "node:path";

/** Removes the test home vitest.config.ts made for this run. */
export async function teardown() {
  const home = process.env.ZACK_TEST_HOME;
  if (home && basename(home).startsWith("zack-test-home-"))
    await rm(home, { recursive: true, force: true });
}
