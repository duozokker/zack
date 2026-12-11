import { execFile } from "node:child_process";
import {
  chmod,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { invokeOp, provisionActor, schema } from "@zack/core";
import { afterEach, describe, expect, it } from "vitest";
import { createTestDb } from "../../core/src/db/testing.ts";
import {
  formatSessionHookPlan,
  hookConfigPath,
  hookScriptPath,
  installSessionHooks,
  planSessionHooks,
  renderSessionStartScript,
  SESSION_HOOK_BYTE_BUDGET,
  uninstallSessionHooks,
} from "./session-hooks.ts";
import { skillSetClients } from "./skill-set.ts";
import { runSkillsCommand } from "./skills-command.ts";

const execFileAsync = promisify(execFile);

describe("session-start hooks", () => {
  const tempDirs: string[] = [];
  const origEnv = { ...process.env };

  async function withTempHome() {
    const home = await mkdtemp(join(tmpdir(), "zack-hooks-home-"));
    tempDirs.push(home);
    process.env.HOME = home;
    process.env.XDG_CONFIG_HOME = join(home, ".config");
    delete process.env.CLAUDE_CONFIG_DIR;
    delete process.env.CODEX_HOME;
    delete process.env.GEMINI_CLI_HOME;
    return home;
  }

  afterEach(async () => {
    for (const key of [
      "HOME",
      "XDG_CONFIG_HOME",
      "CLAUDE_CONFIG_DIR",
      "CODEX_HOME",
      "GEMINI_CLI_HOME",
    ]) {
      if (origEnv[key] === undefined) delete process.env[key];
      else process.env[key] = origEnv[key];
    }
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop();
      if (dir) await rm(dir, { recursive: true, force: true });
    }
  });

  it("preserve permissions, exact hook entries, custom scripts, and pre-existing settings files", async () => {
    const home = await withTempHome();

    // Seed pre-existing 0600 Claude settings with a hand-written hook that mentions session-start.sh.
    const claudeSettings = hookConfigPath("claude-code");
    await mkdir(join(home, ".claude"), { recursive: true });
    const handWrittenCommand = `echo wrapper && '${hookScriptPath()}' --custom`;
    await writeFile(
      claudeSettings,
      JSON.stringify(
        {
          theme: "dark",
          hooks: {
            SessionStart: [
              {
                matcher: "startup",
                hooks: [{ type: "command", command: handWrittenCommand }],
              },
            ],
          },
        },
        null,
        2,
      ),
      { mode: 0o600 },
    );
    await chmod(claudeSettings, 0o600);

    // Seed an empty pre-existing Cursor hooks file (Zack did not create it -> must NOT delete on uninstall).
    const cursorHooks = hookConfigPath("cursor");
    await mkdir(join(home, ".cursor"), { recursive: true });
    await writeFile(cursorHooks, "{}\n", { mode: 0o600 });
    await chmod(cursorHooks, 0o600);

    const plan = await planSessionHooks(skillSetClients, { platform: "linux" });
    expect(plan.byteBudget).toBe(SESSION_HOOK_BYTE_BUDGET);
    expect(SESSION_HOOK_BYTE_BUDGET).toBeLessThan(1536);
    const preview = formatSessionHookPlan(plan);
    expect(preview).toContain(plan.scriptPath);
    expect(preview).toContain("startup|resume|clear|compact");
    expect(preview).toContain("sessionStart");
    expect(preview).toContain("zack-session-start");

    const installed = await installSessionHooks(skillSetClients, {
      platform: "linux",
    });
    expect(installed.results.map((r) => [r.client, r.state])).toEqual([
      ["claude-code", "installed"],
      ["codex", "installed"],
      ["cursor", "installed"],
      ["gemini", "installed"],
    ]);

    // pre-existing 0600 preserved, and newly created hooks.json is 0600.
    expect((await stat(claudeSettings)).mode & 0o777).toBe(0o600);
    expect((await stat(hookConfigPath("codex"))).mode & 0o777).toBe(0o600);

    // hand-written hook mentioning session-start.sh survived untouched.
    const claudeJson = JSON.parse(await readFile(claudeSettings, "utf8"));
    expect(claudeJson.hooks.SessionStart).toHaveLength(2);
    expect(claudeJson.hooks.SessionStart[0].hooks[0].command).toBe(
      handWrittenCommand,
    );

    // Re-running install is idempotent.
    const second = await installSessionHooks(skillSetClients, {
      platform: "linux",
    });
    expect(second.results.every((r) => r.state === "current")).toBe(true);

    // user edits session-start.sh -> reinstall preserves it and uninstall does not delete it.
    await writeFile(
      hookScriptPath(),
      "#!/bin/sh\n# user custom edit\necho '{}'\n",
    );
    const afterEdit = await installSessionHooks(["claude-code"], {
      platform: "linux",
    });
    expect(afterEdit.scriptModified).toBe(true);
    expect(await readFile(hookScriptPath(), "utf8")).toContain(
      "user custom edit",
    );

    // Uninstall removes only exact recorded entries, keeps hand-written hooks, keeps pre-existing cursor file, deletes Zack-created codex/gemini files, keeps edited script.
    const removed = await uninstallSessionHooks(skillSetClients, {
      platform: "linux",
    });
    expect(removed.scriptRemoved).toBe(false);
    expect(removed.scriptModified).toBe(true);
    expect(removed.results.every((r) => r.state === "removed")).toBe(true);

    const claudeAfter = JSON.parse(await readFile(claudeSettings, "utf8"));
    expect(claudeAfter.hooks.SessionStart).toHaveLength(1);
    expect(claudeAfter.hooks.SessionStart[0].hooks[0].command).toBe(
      handWrittenCommand,
    );
    expect((await stat(claudeSettings)).mode & 0o777).toBe(0o600);

    // Pre-existing Cursor file still exists (not deleted) with 0600 preserved.
    expect((await stat(cursorHooks)).mode & 0o777).toBe(0o600);
    // Zack-created Codex & Gemini configs were deleted.
    await expect(readFile(hookConfigPath("codex"))).rejects.toThrow();
    await expect(readFile(hookConfigPath("gemini"))).rejects.toThrow();
    // User-edited script was preserved.
    expect(await readFile(hookScriptPath(), "utf8")).toContain(
      "user custom edit",
    );
  });

  it("refuses a session-start script Zack did not write before touching any file", async () => {
    const home = await withTempHome();
    await mkdir(join(home, ".config", "zack"), { recursive: true });
    const foreign = "#!/bin/sh\n# somebody else's script\n";
    await writeFile(hookScriptPath(), foreign);

    await expect(
      runSkillsCommand(["install", "--hooks", "--client", "claude-code"], {
        json: true,
        platform: "linux",
        checkServer: false,
      }),
    ).rejects.toThrow(/not written by Zack/);
    await expect(
      installSessionHooks(["claude-code"], { platform: "linux" }),
    ).rejects.toThrow(/not written by Zack/);
    expect(await readFile(hookScriptPath(), "utf8")).toBe(foreign);
    await expect(readFile(hookConfigPath("claude-code"))).rejects.toThrow();
    await expect(
      readFile(join(home, ".claude", "skills", "zack", "SKILL.md")),
    ).rejects.toThrow();
  });

  it("neither duplicates nor claims an identical hook entry it did not write", async () => {
    const home = await withTempHome();
    const settings = hookConfigPath("claude-code");
    await mkdir(join(home, ".claude"), { recursive: true });
    const plan = await planSessionHooks(["claude-code"], { platform: "linux" });
    const handCopied = { hooks: { SessionStart: [plan.entries[0].entry] } };
    await writeFile(settings, JSON.stringify(handCopied));

    const installed = await installSessionHooks(["claude-code"], {
      platform: "linux",
    });
    expect(installed.results[0].state).toBe("current");
    expect(JSON.parse(await readFile(settings, "utf8"))).toEqual(handCopied);

    await uninstallSessionHooks(["claude-code"], { platform: "linux" });
    expect(JSON.parse(await readFile(settings, "utf8"))).toEqual(handCopied);
  });

  it("refuses --hooks on native Windows before writing any files", async () => {
    const home = await withTempHome();
    await expect(
      planSessionHooks(["claude-code"], { platform: "win32" }),
    ).rejects.toThrow(/Windows/i);
    await expect(
      installSessionHooks(["claude-code"], { platform: "win32" }),
    ).rejects.toThrow(/Windows/i);
    await expect(
      runSkillsCommand(["install", "--hooks", "--client", "claude-code"], {
        json: true,
        platform: "win32",
        checkServer: false,
      }),
    ).rejects.toThrow(/Windows/i);
    await expect(readFile(hookScriptPath())).rejects.toThrow();
    await expect(readFile(hookConfigPath("claude-code"))).rejects.toThrow();
    await expect(
      readFile(join(home, ".claude", "skills", "zack", "SKILL.md")),
    ).rejects.toThrow();
  });

  it("hardens curl options, uses a single transfer, rejects non-http(s) URLs, and exits silently offline", async () => {
    const home = await withTempHome();
    const scriptText = renderSessionStartScript();
    expect(scriptText).toContain("curl -q -fsS --globoff");
    expect(scriptText).toContain("--proto '=http,https'");
    expect(scriptText).toContain("X-Zack-Via: mcp-readonly");
    expect(scriptText).toContain('-- "$URL/api/v1/op/prime"');
    // Only one curl invocation exists (single transfer budget).
    expect(scriptText.match(/\bcurl -q\b/g)).toHaveLength(1);

    await installSessionHooks(["claude-code"], { platform: "linux" });
    const script = hookScriptPath();
    const secretToken = "zk_secret_token_never_print_1234567890abcdef";

    // Invalid / non-http(s) / option-like URLs exit silently with `{}`.
    for (const badUrl of [
      "file:///etc/passwd",
      "-K/tmp/evil",
      "http://127.0.0.1:4375?foo=bar",
      "http://127.0.0.1:4375/{a,b}",
      "ftp://127.0.0.1:4375",
    ]) {
      const res = await execFileAsync("/bin/sh", [script, "claude-code"], {
        env: {
          PATH: process.env.PATH,
          HOME: home,
          XDG_CONFIG_HOME: join(home, ".config"),
          ZACK_URL: badUrl,
          ZACK_TOKEN: secretToken,
        },
        encoding: "utf8",
        timeout: 5000,
      });
      expect(res.stderr).toBe("");
      expect(JSON.parse(res.stdout)).toEqual({});
      expect(res.stdout).not.toContain(secretToken);
    }

    // Unreachable loopback port fails fast and silently.
    const closedPort = await new Promise<number>((resolve, reject) => {
      const probe = createServer();
      probe.once("error", reject);
      probe.listen(0, "127.0.0.1", () => {
        const port = (probe.address() as AddressInfo).port;
        probe.close(() => resolve(port));
      });
    });

    const start = Date.now();
    const res = await execFileAsync("/bin/sh", [script, "claude-code"], {
      env: {
        PATH: process.env.PATH,
        HOME: home,
        XDG_CONFIG_HOME: join(home, ".config"),
        ZACK_URL: `http://127.0.0.1:${closedPort}`,
        ZACK_TOKEN: secretToken,
      },
      encoding: "utf8",
      timeout: 5000,
    });
    expect(res.stderr).toBe("");
    expect(JSON.parse(res.stdout)).toEqual({});
    expect(res.stdout).not.toContain(secretToken);
    expect(Date.now() - start).toBeLessThan(4000);
  });

  it("injects <1.5 KB compact rules + read-only prime headlines and omits switched-off workspace areas", async () => {
    const home = await withTempHome();
    await installSessionHooks(skillSetClients, { platform: "linux" });
    const script = hookScriptPath();
    const secretToken = "zk_live_hook_token_0123456789abcdef012345678";

    let includeOptionalAreas = false;
    let observedVia = "";
    const server = createServer((req, res) => {
      observedVia = String(req.headers["x-zack-via"] ?? "");
      if (
        req.method === "POST" &&
        req.url === "/api/v1/op/prime" &&
        req.headers.authorization === `Bearer ${secretToken}`
      ) {
        const tasks = Array.from({ length: 120 }, (_, i) => ({
          num: i + 1,
          title: `Aufgabe für Überprüfung #${i + 1} mit "Anführungszeichen"`,
          status: "todo",
        }));
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            ok: true,
            data: {
              actor: { handle: "demo-agent", kind: "agent" },
              inbox: { assigned: 2 },
              requests: [{ id: "r1" }],
              tasks,
              projects: [{ slug: "alpha", name: "Alpha" }],
              ...(includeOptionalAreas
                ? {
                    ideen: { active: 3, runningExperiments: 1 },
                    portfolio:
                      "Portfolio operations: asset.overview and asset.map.",
                  }
                : {}),
            },
          }),
        );
        return;
      }
      res.writeHead(401, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: false }));
    });

    await new Promise<void>((resolve) =>
      server.listen(0, "127.0.0.1", resolve),
    );
    const port = (server.address() as AddressInfo).port;
    const url = `http://127.0.0.1:${port}`;

    try {
      await mkdir(join(home, ".config", "zack"), { recursive: true });
      await writeFile(
        join(home, ".config", "zack", "config.json"),
        JSON.stringify({ url, token: secretToken }),
      );

      // 1. Optional areas switched off: must not mention ideen/asse/wiki/time/runner operations.
      for (const client of skillSetClients) {
        const res = await execFileAsync("/bin/sh", [script, client], {
          env: {
            PATH: process.env.PATH,
            HOME: home,
            XDG_CONFIG_HOME: join(home, ".config"),
          },
          encoding: "utf8",
          timeout: 5000,
        });
        expect(res.stderr).toBe("");
        expect(res.stdout).not.toContain(secretToken);
        expect(observedVia).toBe("mcp-readonly");

        const parsed = JSON.parse(res.stdout);
        const context: string =
          client === "cursor"
            ? parsed.additional_context
            : parsed.hookSpecificOutput?.additionalContext;
        expect(typeof context, `${client}: missing context`).toBe("string");
        expect(Buffer.byteLength(context, "utf8")).toBeLessThanOrEqual(
          SESSION_HOOK_BYTE_BUDGET,
        );
        expect(context).toContain("demo-agent");
        expect(context).toContain("Z-1");
        expect(context).toContain("alpha");
        expect(context).toContain("1 requests");
        // No switched-off area operations or labels.
        expect(context).not.toMatch(
          /\b(?:doc\.get|time\.|idea\.|asset\.|worker\.|Ideas:|Aces:)\b/,
        );
      }

      // 2. When optional areas ARE enabled in prime, headlines appear and still fit <1.5 KB.
      includeOptionalAreas = true;
      const withAreas = await execFileAsync(
        "/bin/sh",
        [script, "claude-code"],
        {
          env: {
            PATH: process.env.PATH,
            HOME: home,
            XDG_CONFIG_HOME: join(home, ".config"),
          },
          encoding: "utf8",
          timeout: 5000,
        },
      );
      const ctxWithAreas: string = JSON.parse(withAreas.stdout)
        .hookSpecificOutput.additionalContext;
      expect(Buffer.byteLength(ctxWithAreas, "utf8")).toBeLessThanOrEqual(
        SESSION_HOOK_BYTE_BUDGET,
      );
      expect(ctxWithAreas).toContain("Ideas: 3 active, 1 running experiments");
      expect(ctxWithAreas).toContain("Aces: enabled");
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }
  });

  it("read-only prime does not advance prime.checkpoint before prime --since last", async () => {
    const { db, close } = await createTestDb();
    try {
      const [user] = await db
        .insert(schema.user)
        .values({
          id: "user-s7",
          email: "owner@example.test",
          name: "Owner",
        })
        .returning();
      const owner = await provisionActor(db, user);
      const baseCtx = {
        db,
        actor: owner,
        via: "cli" as const,
        now: new Date("2026-12-08T10:00:00Z"),
      };

      // Initial real prime establishes checkpoint at 10:00.
      await invokeOp(baseCtx, "prime", {});
      // A task is created at 10:05.
      await invokeOp(
        { ...baseCtx, now: new Date("2026-12-08T10:05:00Z") },
        "task.create",
        { title: "Created before hook" },
      );
      // Hook runs at 10:10 with readonly: true (matching X-Zack-Via: mcp-readonly).
      await invokeOp(
        { ...baseCtx, now: new Date("2026-12-08T10:10:00Z"), readonly: true },
        "prime",
        {},
      );
      const eventsAfterHook = await db
        .select({ op: schema.event.op, at: schema.event.at })
        .from(schema.event);
      const checkpointAfterHook = eventsAfterHook.find(
        (row) => row.op === "prime.checkpoint",
      );
      expect(new Date(checkpointAfterHook?.at ?? 0).toISOString()).toBe(
        "2026-12-08T10:00:00.000Z",
      );

      // Agent's later `prime --since last` at 10:15 still sees the 10:05 task creation!
      const delta = (await invokeOp(
        { ...baseCtx, now: new Date("2026-12-08T10:15:00Z") },
        "prime",
        { since: "last" },
      )) as { changes?: { op: string }[] };
      expect(delta.changes?.some((c) => c.op === "task.create")).toBe(true);
    } finally {
      await close();
    }
  }, 30_000);
});
