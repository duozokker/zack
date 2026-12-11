import {
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  symlink,
} from "node:fs/promises";
import { homedir, tmpdir, userInfo } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

// Importing the installer is slow under load. A test that times out keeps
// running after vitest restored its environment, so give it the time instead.
vi.setConfig({ testTimeout: 60_000 });

let home = "";
beforeEach(async () => {
  home = await mkdtemp(join(tmpdir(), "zack-home-fs-"));
  vi.stubEnv("HOME", home);
  vi.stubEnv("USERPROFILE", home);
  vi.stubEnv("CLAUDE_CONFIG_DIR", undefined);
  expect(homedir()).toBe(home);
  vi.resetModules();
});
afterEach(async () => {
  vi.unstubAllEnvs();
  await rm(home, { recursive: true, force: true });
});

it("writes no skill when the destination is outside the test home", async () => {
  vi.stubEnv("ZACK_TEST_HOME", join(home, "different"));
  const { changeSkillSet } = await import("./skill-set.ts");
  const [result] = await changeSkillSet("install", undefined, ["claude-code"], {
    only: ["zack"],
    checkServer: false,
  });
  expect(result).toMatchObject({
    state: "failed",
    error: expect.stringContaining("outside ZACK_TEST_HOME"),
  });
  expect(await readdir(home)).toEqual([]);
});

it("keeps refusing the real home after a test's environment is restored", async () => {
  vi.stubEnv("ZACK_TEST_HOME", home);
  // What a timed-out test sees once vitest restored its environment: the
  // process-wide test home from vitest.config.ts is still there.
  vi.unstubAllEnvs();
  expect(process.env.ZACK_TEST_HOME).toBeTruthy();
  const { guardHomeWrite } = await import("./home-fs.ts");
  expect(() =>
    guardHomeWrite(join(userInfo().homedir, ".claude", "skills", "zack")),
  ).toThrow("outside ZACK_TEST_HOME");
  // A working directory inside the real home is no way out either.
  expect(() =>
    guardHomeWrite(join(process.cwd(), "node_modules", ".zack-test")),
  ).toThrow("outside ZACK_TEST_HOME");
});

it("follows a symlink to where a write would land", async () => {
  vi.stubEnv("ZACK_TEST_HOME", home);
  const outside = await mkdtemp(
    join(process.env.ZACK_TEST_HOME ?? "", "..", "zack-outside-"),
  );
  try {
    await mkdir(join(home, ".claude"), { recursive: true });
    await symlink(outside, join(home, ".claude", "skills"));
    const { guardHomeWrite } = await import("./home-fs.ts");
    expect(() =>
      guardHomeWrite(join(home, ".claude", "skills", "zack", "SKILL.md")),
    ).toThrow("outside ZACK_TEST_HOME");
    expect(() => guardHomeWrite(join(home, ".claude", "x"))).not.toThrow();
  } finally {
    await rm(outside, { recursive: true, force: true });
  }
});

it("installs into the test home when the destination is inside it", async () => {
  vi.stubEnv("ZACK_TEST_HOME", home);
  const { changeSkillSet } = await import("./skill-set.ts");
  const [result] = await changeSkillSet("install", undefined, ["claude-code"], {
    only: ["zack"],
    checkServer: false,
  });
  expect(result.state).toBe("installed");
  expect(await readdir(join(home, ".claude", "skills"))).toContain("zack");
});

it("leaves every filesystem change in the CLI to home-fs.ts", async () => {
  const mutating =
    /\b(?:writeFile|appendFile|mkdir|mkdtemp|rename|rm|rmdir|unlink|symlink|link|chmod|chown|copyFile|cp|truncate|utimes|open|createWriteStream)(?:Sync)?\b/;
  const dir = join(import.meta.dirname);
  const offenders: string[] = [];
  for (const file of await readdir(dir)) {
    if (!file.endsWith(".ts") || file.endsWith(".test.ts")) continue;
    if (file === "home-fs.ts") continue;
    const text = await readFile(join(dir, file), "utf8");
    for (const match of text.matchAll(
      /import\s+(?:type\s+)?([\s\S]*?)\s+from\s+"(?:node:)?fs(?:\/promises)?"/g,
    )) {
      const clause = match[1];
      if (/^\*|^[A-Za-z_$][\w$]*\s*(?:,|$)/.test(clause))
        offenders.push(`${file}: imports the fs module as a whole`);
      for (const name of clause.replace(/[{}]/g, "").split(","))
        if (mutating.test(name.trim().split(/\s+as\s+/)[0]))
          offenders.push(`${file}: ${name.trim()}`);
    }
    if (/\bBun\.write\(|require\(\s*["'](?:node:)?fs/.test(text))
      offenders.push(`${file}: writes around home-fs.ts`);
  }
  expect(offenders).toEqual([]);
});
