import {
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  symlink,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it, vi } from "vitest";
import { changeHooks } from "./hooks.ts";

it.skipIf(process.platform === "win32")(
  "installs and removes managed hooks through a config symlink",
  async () => {
    const dir = await mkdtemp(join(tmpdir(), "zack-hooks-test-"));
    vi.stubEnv("CLAUDE_CONFIG_DIR", join(dir, "claude"));
    vi.stubEnv("CODEX_HOME", join(dir, "codex"));
    vi.stubEnv("GEMINI_CLI_HOME", join(dir, "gemini"));
    const file = join(dir, "shared.json");
    const link = join(dir, "claude", "settings.json");
    const original = {
      hooks: {
        Notification: [{ hooks: [{ type: "command", command: "unrelated" }] }],
      },
    };
    try {
      await mkdir(join(dir, "claude"));
      await writeFile(file, JSON.stringify(original));
      await symlink("../shared.json", link);
      await changeHooks("install");
      expect((await lstat(link)).isSymbolicLink()).toBe(true);
      expect(await readFile(file, "utf8")).toContain(
        "__zack-request-hook claude",
      );
      expect(await changeHooks("install")).toEqual([]);
      await changeHooks("remove");
      expect((await lstat(link)).isSymbolicLink()).toBe(true);
      expect(JSON.parse(await readFile(file, "utf8"))).toEqual(original);
    } finally {
      vi.unstubAllEnvs();
      await rm(dir, { recursive: true, force: true });
    }
  },
);
