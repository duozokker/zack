import { mkdtempSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { join, relative } from "node:path";
import { defineConfig } from "vitest/config";

// The CLI changes files only inside ZACK_TEST_HOME under test
// (packages/cli/src/home-fs.ts). It is set here for the whole process, not
// with vi.stubEnv, so a test that restores its environment (or times out
// while vitest does) cannot take it away. Temp directories live inside it.
const home =
  process.env.ZACK_TEST_HOME ??
  mkdtempSync(join(process.env.TMPDIR ?? tmpdir(), "zack-test-home-"));
if (!relative(userInfo().homedir, home).startsWith(".."))
  throw new Error(`ZACK_TEST_HOME ${home} must be outside the real home.`);
process.env.ZACK_TEST_HOME = home;
export default defineConfig({
  test: {
    env: { ZACK_TEST_HOME: home, TMPDIR: home },
    globalSetup: ["./vitest.teardown.ts"],
  },
});
