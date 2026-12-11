import {
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  symlink,
  writeFile,
} from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { harnesses } from "./hook-events.ts";
import { standingBlock } from "./standing-block.ts";

const race = vi.hoisted(() => ({ path: "", remaining: 0, simulateBus: false }));
vi.mock("node:fs/promises", async (importOriginal) => {
  const fs = await importOriginal<typeof import("node:fs/promises")>();
  return {
    ...fs,
    readlink: async (...args: Parameters<typeof fs.readlink>) => {
      if (args[0] === `/proc/${process.ppid}/exe`)
        throw Object.assign(new Error("Fixture process tree ends here"), {
          code: "ENOENT",
        });
      return fs.readlink(...args);
    },
    stat: async (...args: Parameters<typeof fs.stat>) =>
      race.simulateBus && args[0] === `/run/user/${process.getuid?.()}/bus`
        ? { uid: process.getuid?.(), isSocket: () => true }
        : fs.stat(...args),
    writeFile: async (...args: Parameters<typeof fs.writeFile>) => {
      await fs.writeFile(...args);
      if (
        race.path &&
        race.remaining > 0 &&
        typeof args[0] === "string" &&
        args[0].startsWith(`${race.path}.`) &&
        args[0].endsWith(".tmp")
      ) {
        await fs.writeFile(
          race.path,
          JSON.stringify({ theme: `concurrent ${race.remaining--}` }),
        );
      }
    },
  };
});

// Importing the installer is slow under load. A test that times out keeps
// running after vitest restored HOME, so give it the time instead.
vi.setConfig({ testTimeout: 60_000 });
let home: string;
const identity = {
  url: "https://zack.example.test",
  handle: "takt",
  person: "Nela Flock",
};

beforeEach(async () => {
  home = await mkdtemp(join(tmpdir(), "zack-connect-test-"));
  vi.stubEnv("HOME", home);
  vi.stubEnv("USERPROFILE", home);
  vi.stubEnv("ZACK_TEST_HOME", home);
  expect(homedir()).toBe(home);
  vi.stubEnv("XDG_CONFIG_HOME", join(home, ".config"));
  vi.stubEnv("CODEX_HOME", join(home, ".codex"));
  vi.stubEnv("CLAUDE_CONFIG_DIR", undefined);
  vi.stubEnv("GEMINI_CLI_HOME", undefined);
  vi.stubEnv("ZACK_PROFILE", undefined);
  vi.stubEnv("PATH", ""); // Unit tests exercise formats; live Codex supplies trust hashes.
  vi.resetModules();
}, 30_000);
afterEach(async () => {
  race.simulateBus = false;
  vi.unstubAllEnvs();
  await rm(home, { recursive: true, force: true });
});

async function fixture(path: string, value: string) {
  await mkdir(dirname(join(home, path)), { recursive: true });
  await writeFile(join(home, path), value);
}
async function harnessFiles() {
  const snapshot = new Map<string, string>();
  for (const dir of [
    ".claude",
    ".codex",
    ".gemini",
    ".cursor",
    ".agents",
    ".claude.json",
  ]) {
    const visit = async (path: string): Promise<void> => {
      const entries = await readdir(join(home, path), {
        withFileTypes: true,
      }).catch(() => undefined);
      if (entries) {
        for (const entry of entries) await visit(join(path, entry.name));
        return;
      }
      const raw = await readFile(join(home, path), "utf8").catch(() => null);
      if (raw !== null) snapshot.set(path, raw);
    };
    await visit(dir);
  }
  return snapshot;
}

it("installs all five formats and restores every pre-existing file byte for byte", async () => {
  await fixture(
    ".claude/CLAUDE.md",
    `\uFEFF${"Personal instructions\r\n".repeat(150)}Last line has no newline`,
  );
  const settings =
    '{"theme":"dark","hooks":{"Stop":[{"hooks":[{"type":"command","command":"notify-send done"}]}]}}';
  await fixture(".claude/settings.json", settings);
  await fixture(
    ".claude.json",
    '{ "mcpServers": {"demo":{"command":"fixture","env":{"SECRET":"private-fixture-value"}}} }',
  );
  await fixture(".codex/AGENTS.md", "Global fallback");
  await fixture(".codex/AGENTS.override.md", "Override\n");
  await fixture(".codex/config.toml", '# Personal config\nmodel = "local"\n');
  await fixture(".gemini/GEMINI.md", "Shared notes\n");
  await fixture(".gemini/settings.json", "{\n}\n");
  await fixture(
    ".cursor/mcp.json",
    '{\n// Workspace preference\n"mcpServers": {},\n}\n',
  );
  await fixture(".cursor/permissions.json", '{"mcpAllowlist":["demo:search"]}');
  const before = await harnessFiles();
  const { installConnection, removeConnection } = await import(
    "./connect-install.ts"
  );
  const report = await installConnection(identity, [...harnesses]);
  expect(report.skills.every(({ state }) => state === "installed")).toBe(true);
  expect(report.mcp.every(({ state }) => state === "added")).toBe(true);
  const installed = await harnessFiles();
  expect(installed.get(".claude/CLAUDE.md")?.slice(0, 1536)).toContain(
    "Before finishing, record",
  );
  expect(installed.get(".claude/settings.json")).toContain("subagent-start");
  expect(installed.get(".codex/hooks.json")).toContain("PermissionRequest");
  expect(installed.get(".codex/AGENTS.md")).toBe("Global fallback");
  expect(installed.get(".codex/AGENTS.override.md")).toContain(
    "Zack, this team's shared brain",
  );
  expect(installed.get(".gemini/GEMINI.md")?.match(/zack:begin/g)).toHaveLength(
    1,
  );
  expect(installed.get(".gemini/config/hooks.json")).toContain("PreInvocation");
  expect(installed.get(".gemini/settings.json")).toContain("BeforeAgent");
  expect(installed.get(".cursor/rules/zack.mdc")).toMatch(
    /^---\ndescription: .*\nalwaysApply: true/,
  );
  expect(installed.get(".cursor/permissions.json")).toContain("zack:*");
  expect(
    await readFile(join(home, ".config/zack/connect-install.json"), "utf8"),
  ).not.toContain("private-fixture-value");
  await installConnection(identity, [...harnesses]);
  expect(await harnessFiles()).toEqual(installed);
  await fixture(
    ".claude/settings.json",
    (installed.get(".claude/settings.json") ?? "").replace('"dark"', '"light"'),
  );
  before.set(".claude/settings.json", settings.replace('"dark"', '"light"'));
  await removeConnection();
  expect(await harnessFiles()).toEqual(before);
}, 30_000);

it("keeps damaged markers and locally changed hooks while removing other installed entries", async () => {
  const { installConnection, inspectConnection, removeConnection } =
    await import("./connect-install.ts");
  await installConnection(identity, ["claude-code", "cursor"]);
  const block = "My text\n<!-- zack:begin v1 -->\nDamaged\n";
  await fixture(".claude/CLAUDE.md", block);
  const path = ".claude/settings.json";
  const config = JSON.parse(await readFile(join(home, path), "utf8"));
  config.hooks.Stop[0].hooks[0].command = "my-own-command";
  config.localPreference = true;
  await fixture(path, JSON.stringify(config));
  expect(await inspectConnection(["claude-code"])).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        name: "claude-code",
        detail: expect.stringContaining("damaged"),
      }),
    ]),
  );
  const removed = await removeConnection();
  expect(removed).toEqual(
    expect.arrayContaining([expect.stringContaining("Kept changed")]),
  );
  expect(await readFile(join(home, ".claude/CLAUDE.md"), "utf8")).toBe(block);
  expect(JSON.parse(await readFile(join(home, path), "utf8"))).toEqual({
    hooks: {
      Stop: [
        {
          hooks: [{ type: "command", timeout: 12, command: "my-own-command" }],
        },
      ],
    },
    localPreference: true,
  });
  expect((await harnessFiles()).has(".cursor/hooks.json")).toBe(false);
}, 30_000);

it("leaves room for an international identity within the standing block budget", () => {
  expect(
    Buffer.byteLength(
      standingBlock({
        url: `https://zack.example.test/${"x".repeat(300)}`,
        handle: "h".repeat(64),
        person: "界".repeat(150),
      }),
    ),
  ).toBeLessThanOrEqual(1536);
});

it("leaves Cursor account permissions alone and rewrites Zack-owned entries on profile or handle changes", async () => {
  const { installConnection, inspectConnection, removeConnection } =
    await import("./connect-install.ts");
  const { hookEntries } = await import("./connect-harnesses.ts");
  const initial = await installConnection(identity, [
    "cursor",
    "claude-code",
    "codex",
  ]);
  expect(
    initial.mcp.find(({ harness }) => harness === "cursor")?.detail,
  ).toContain("Allow Zack once in Cursor");
  expect((await harnessFiles()).has(".cursor/permissions.json")).toBe(false);
  expect(
    (await inspectConnection(["cursor"])).find(({ name }) => name === "cursor")
      ?.detail,
  ).toContain("Allow Zack once in Cursor");
  expect(
    hookEntries("codex").find(({ id }) => id === "session-start")?.group,
  ).toMatchObject({ matcher: expect.stringContaining("clear|compact|fork") });
  expect(
    hookEntries("claude-code").find(({ id }) => id === "session-start")?.group,
  ).toMatchObject({ matcher: expect.stringContaining("fork") });
  vi.stubEnv("ZACK_PROFILE", "other");
  await installConnection(
    { ...identity, handle: "new-agent", url: "https://new.example.test" },
    ["claude-code"],
  );
  await installConnection(
    { ...identity, handle: "renamed", url: "https://new.example.test" },
    ["claude-code"],
  );
  const updated = await harnessFiles();
  expect(updated.get(".claude/CLAUDE.md")).toContain("@renamed");
  expect(updated.get(".claude/settings.json")).toContain("--profile other");
  expect(updated.get(".claude/settings.json")).not.toContain(
    "--profile default",
  );
  expect(updated.get(".codex/config.toml")).toContain('"other"');
  expect(
    JSON.parse(
      await readFile(
        join(home, ".config/zack/hook-identity-other.json"),
        "utf8",
      ),
    ),
  ).toEqual({ handle: "renamed" });
  await writeFile(join(home, ".config/zack/hook-identity-other.json"), "{}");
  expect(
    (await inspectConnection(["claude-code"])).find(
      ({ name }) => name === "claude-code",
    )?.detail,
  ).toContain("hook identity missing");
  await removeConnection();
  expect((await harnessFiles()).get(".claude/CLAUDE.md")).toBeUndefined();
});

it("validates Codex inline TOML before writing and reports later positional trust entries", async () => {
  const { installConnection, removeConnection } = await import(
    "./connect-install.ts"
  );
  const original = 'mcp_servers = { other = { command = "o" } }\n';
  await fixture(".codex/config.toml", original);
  // No Codex on PATH in this test, so the safe fallback is the manual command.
  const report = await installConnection(identity, ["codex"]);
  expect(report.mcp[0]).toMatchObject({
    state: "failed",
    detail: expect.stringContaining("codex mcp add"),
  });
  expect((await harnessFiles()).get(".codex/config.toml")).toBe(original);
  const path = ".codex/hooks.json";
  const config = JSON.parse((await harnessFiles()).get(path) ?? "");
  const later = { hooks: [{ type: "command", command: "local-command" }] };
  config.hooks.Stop.push(later);
  await fixture(path, JSON.stringify(config));
  expect(await removeConnection()).toContain(
    "Review later Codex hooks again in /hooks if removing Zack shifted their trust entries.",
  );
  expect(
    JSON.parse(await readFile(join(home, path), "utf8")).hooks.Stop,
  ).toEqual([later]);
});

/**
 * A stand-in `codex` that answers `app-server` the way Codex 0.174 does:
 * every hook in $CODEX_HOME/hooks.json, each with the trust state given.
 */
async function fakeCodex(trust: "untrusted" | "trusted") {
  const bin = join(home, "bin");
  await mkdir(bin, { recursive: true });
  const script = `#!${process.execPath.endsWith("node") ? process.execPath : "/usr/bin/env node"}
const fs = require("node:fs"), path = require("node:path");
const file = path.join(process.env.CODEX_HOME, "hooks.json");
const lines = require("node:readline").createInterface({ input: process.stdin });
lines.on("line", (line) => {
  const message = JSON.parse(line);
  if (message.id === 1) console.log(JSON.stringify({ id: 1, result: {} }));
  if (message.id !== 2) return;
  const hooks = [];
  const config = JSON.parse(fs.readFileSync(file, "utf8"));
  for (const [event, groups] of Object.entries(config.hooks))
    groups.forEach((group, g) => group.hooks.forEach((hook, h) => hooks.push({
      key: \`\${file}:\${event}:\${g}:\${h}\`, command: hook.command,
      sourcePath: fs.realpathSync(file), currentHash: "sha256:" + "0".repeat(64),
      trustStatus: event === "SubagentStart" ? "untrusted" : ${JSON.stringify(trust)}, enabled: true })));
  console.log(JSON.stringify({ id: 2, result: { data: [{ hooks }] } }));
  process.exit(0);
});
`;
  await writeFile(join(bin, "codex"), script, { mode: 0o755 });
  vi.stubEnv("PATH", `${bin}:/usr/bin:/bin`);
}

it("never trusts Codex hooks itself and says they wait for the person", async () => {
  await fakeCodex("untrusted");
  const config = '# Personal config\nmodel = "local"\n';
  await fixture(".codex/config.toml", config);
  const { installConnection, inspectConnection, removeConnection } =
    await import("./connect-install.ts");
  const report = await installConnection(identity, ["codex"]);
  expect(report.hooks.codex).toEqual({
    state: "review",
    text: "installed, hooks not trusted",
  });
  const files = await harnessFiles();
  expect(files.get(".codex/config.toml")).not.toContain("hooks.state");
  expect(files.get(".codex/config.toml")).not.toContain("trusted_hash");
  const [row] = await inspectConnection(["codex"]);
  expect(row).toMatchObject({
    name: "codex",
    hooks: "review",
    ok: false,
    detail: expect.stringContaining("hooks installed, hooks not trusted"),
    fix: expect.stringContaining("/hooks and press t"),
  });
  await removeConnection();
  expect((await harnessFiles()).get(".codex/config.toml")).toBe(config);
});

it("drops trust entries an earlier Zack wrote when connect runs again, and nothing else", async () => {
  await fakeCodex("untrusted");
  const { installConnection } = await import("./connect-install.ts");
  await installConnection(identity, ["codex"]);
  const path = join(home, ".codex/config.toml");
  const mine = '# Personal config\nmodel = "local"\n';
  await writeFile(path, mine);
  // What the old installer appended, through the same ledger.
  const { ConnectFiles, readConnectLedger, saveConnectLedger } = await import(
    "./connect-ledger.ts"
  );
  const ledger = await readConnectLedger();
  if (!ledger) throw new Error("No ledger");
  await new ConnectFiles(ledger).insertText(
    "hook codex trust session-start",
    path,
    `\n\n# zack connect: trust\n[hooks.state."${home}/.codex/hooks.json:session_start:0:0"]\ntrusted_hash = "sha256:${"1".repeat(64)}"\n`,
    false,
    true,
  );
  await saveConnectLedger(ledger);
  // The person adds their own line after it.
  await writeFile(
    path,
    `${await readFile(path, "utf8")}approval_policy = "never"\n`,
  );
  await installConnection(identity, ["codex"]);
  expect(await readFile(path, "utf8")).toBe(
    `${mine}approval_policy = "never"\n`,
  );
  expect(
    (await readConnectLedger())?.entries.some(({ id }) =>
      id.startsWith("hook codex trust "),
    ),
  ).toBe(false);
});

it("reports Codex hooks as ready once the person trusted them, and unknown without Codex", async () => {
  await fakeCodex("trusted");
  const { installConnection, inspectConnection } = await import(
    "./connect-install.ts"
  );
  expect((await installConnection(identity, ["codex"])).hooks.codex).toEqual({
    state: "ready",
    text: "installed and trusted",
  });
  expect((await inspectConnection(["codex"]))[0].hooks).toBe("ready");
  vi.stubEnv("PATH", "");
  expect((await inspectConnection(["codex"]))[0]).toMatchObject({
    hooks: "unknown",
    detail: expect.stringContaining("trust unknown"),
  });
});

it.skipIf(process.platform !== "linux")(
  "finds the Codex that runs it when codex is not on PATH",
  async () => {
    const { codexBinary } = await import("./connect-harnesses.ts");
    const copy = join(home, "vendor", "codex");
    await mkdir(dirname(copy), { recursive: true });
    await writeFile(copy, await readFile("/bin/sleep"), { mode: 0o755 });
    const { spawn } = await import("node:child_process");
    const parent = spawn(copy, ["30"]);
    try {
      await new Promise((resolve) => parent.once("spawn", resolve));
      expect(await codexBinary(parent.pid)).toBe(copy);
      expect(await codexBinary(1)).toBe("codex");
    } finally {
      parent.kill();
    }
  },
);

it("updates an unchanged ledger hook definition and keeps its neighboring bytes", async () => {
  const { ConnectFiles } = await import("./connect-ledger.ts");
  const path = join(home, ".claude/settings.json");
  const original =
    '{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"notify-send done"}]}]}}';
  await fixture(".claude/settings.json", original);
  const files = new ConnectFiles({
    schema: 1,
    identity,
    profile: "default",
    harnesses: [],
    skills: [],
    entries: [],
  });
  const hook = {
    hooks: [
      { type: "command", command: "zack hook stop claude-code", timeout: 5 },
    ],
  };
  await files.json(
    "hook claude-code stop",
    path,
    ["hooks", "Stop"],
    hook,
    true,
  );
  await files.json(
    "hook claude-code stop",
    path,
    ["hooks", "Stop"],
    { ...hook, matcher: "updated" },
    true,
  );
  expect(JSON.parse(await readFile(path, "utf8")).hooks.Stop).toHaveLength(2);
  expect(await readFile(path, "utf8")).toContain('"matcher":"updated"');
  await files.json(
    "hook claude-code stop",
    path,
    ["hooks", "SessionStart"],
    { ...hook, matcher: "moved" },
    true,
  );
  expect(JSON.parse(await readFile(path, "utf8")).hooks.Stop).toHaveLength(1);
  expect(await readFile(path, "utf8")).toContain('"matcher":"moved"');
  await files.remove(() => true);
  expect(await readFile(path, "utf8")).toBe(original);
});

it.each([1, 2])(
  "preserves concurrent Claude writes and installs Zack after %s recheck failures",
  async (count) => {
    const { installConnection } = await import("./connect-install.ts");
    const path = join(home, ".claude.json");
    await fixture(".claude.json", '{"theme":"original"}');
    race.path = path;
    race.remaining = count;
    try {
      const attempt = await installConnection(identity, ["claude-code"]);
      expect(attempt.mcp[0].state).toBe(count === 1 ? "added" : "failed");
      if (count === 2) {
        expect(JSON.parse(await readFile(path, "utf8"))).toEqual({
          theme: "concurrent 1",
        });
        expect(
          (await installConnection(identity, ["claude-code"])).mcp[0].state,
        ).toBe("added");
      }
      expect(JSON.parse(await readFile(path, "utf8"))).toMatchObject({
        theme: "concurrent 1",
        mcpServers: { zack: { type: "stdio" } },
      });
    } finally {
      race.path = "";
      race.remaining = 0;
    }
  },
);

it("finds the Codex inline MCP entry after a longer model setting moves it", async () => {
  const { ConnectFiles } = await import("./connect-ledger.ts");
  const files = new ConnectFiles({
    schema: 1,
    identity,
    profile: "default",
    harnesses: [],
    skills: [],
    entries: [],
  });
  const path = ".codex/config.toml";
  const initial = 'model = "x"\nmcp_servers = { other = { command = "o" } }\n';
  const original = initial.replace('"x"', '"gpt-longer"');
  const generated = (config: string, profile: string) =>
    config.replace(
      " } }",
      ` } , zack = { command = "zack", args = ["mcp", "--profile", "${profile}"] } }`,
    );
  await fixture(path, initial);
  await files.insertGeneratedToml(
    "codex MCP",
    join(home, path),
    initial,
    generated(initial, "default"),
  );
  const moved = generated(original, "default");
  await fixture(path, moved);
  expect(
    await files.insertGeneratedToml(
      "codex MCP",
      join(home, path),
      moved,
      generated(original, "work"),
    ),
  ).toBe("added");
  await fixture(
    path,
    generated(original, "work").replace('"gpt-longer"', '"gpt-longer-again"'),
  );
  await files.remove(() => true);
  expect(await readFile(join(home, path), "utf8")).toBe(
    original.replace('"gpt-longer"', '"gpt-longer-again"'),
  );
});

it("refuses setup when its files are outside the test home", async () => {
  const { installConnection } = await import("./connect-install.ts");
  vi.stubEnv("ZACK_TEST_HOME", join(home, "different"));
  await expect(installConnection(identity, ["claude-code"])).rejects.toThrow(
    "outside ZACK_TEST_HOME",
  );
  expect((await harnessFiles()).size).toBe(0);
});

it.skipIf(process.platform !== "linux")(
  "removes the user unit only when this connect profile installed it",
  async () => {
    const { installConnection, removeConnection } = await import(
      "./connect-install.ts"
    );
    const { readConnectLedger, saveConnectLedger } = await import(
      "./connect-ledger.ts"
    );
    const unit = ".config/systemd/user/zack-runner-default.service";
    await fixture(unit, "[Unit]\n");
    const bin = join(home, "bin");
    await mkdir(bin);
    await writeFile(
      join(bin, "systemctl"),
      '#!/bin/sh\necho "$@ $DBUS_SESSION_BUS_ADDRESS" >> "$HOME/manager-calls"\n',
      { mode: 0o700 },
    );
    vi.stubEnv("PATH", bin);
    race.simulateBus = true;
    vi.stubEnv("XDG_RUNTIME_DIR", undefined);
    vi.stubEnv("DBUS_SESSION_BUS_ADDRESS", undefined);
    await installConnection(identity, []);
    await removeConnection();
    expect(await readFile(join(home, unit), "utf8")).toContain("[Unit]");
    await installConnection(identity, []);
    const ledger = await readConnectLedger();
    if (!ledger) throw new Error("Missing connect ledger");
    vi.stubEnv("XDG_STATE_HOME", join(home, "state"));
    await fixture(
      "state/zack/runner/default/service.json",
      JSON.stringify({ installed: true, installedByConnect: true }),
    );
    await saveConnectLedger({
      ...ledger,
      runnerExpected: true,
      runnerProfiles: ["default"],
    });
    await removeConnection(true);
    expect((await readConnectLedger())?.runnerExpected).toBe(true);
    expect(await readFile(join(home, unit), "utf8")).toContain("[Unit]");
    await removeConnection();
    expect((await readConnectLedger())?.runnerExpected).toBe(false);
    await expect(readFile(join(home, unit))).rejects.toMatchObject({
      code: "ENOENT",
    });
    expect(await readFile(join(home, "manager-calls"), "utf8")).toContain(
      `disable --now zack-runner-default.service unix:path=/run/user/${process.getuid?.()}/bus`,
    );
  },
);

it("refreshes the recorded settings after environment changes, preserves Codex bytes and stops after removal", async () => {
  const setup = await import("./connect-install.ts");
  const { ConnectFiles, readConnectLedger, saveConnectLedger } = await import(
    "./connect-ledger.ts"
  );
  const read = (file: string) => readFile(file, "utf8");
  const custom = join(home, "custom");
  vi.stubEnv("CLAUDE_CONFIG_DIR", custom);
  vi.stubEnv("CODEX_HOME", join(home, "custom-codex"));
  await setup.installConnection(identity, ["gemini", "claude-code", "codex"]);
  const ledger = (await readConnectLedger())!;
  // Recreate the owned definitions present before the idle hook shipped.
  await new ConnectFiles(ledger).remove(
    (e) => e.id === "hook claude-code idle wake",
  );
  ledger.hooksVersion = "old";
  await saveConnectLedger(ledger);
  const claude = join(custom, "settings.json"),
    codex = join(home, "custom-codex/hooks.json");
  const configured = JSON.parse(await read(claude));
  delete configured.hooks.PreCompact;
  await writeFile(claude, JSON.stringify(configured));
  const [route] = await setup.inspectConnection(["claude-code"]);
  expect(route.hooks).toBe("ready");
  const trusted = await read(codex);
  const prior = process.argv[1];
  const alias = join(home, "zack-link");
  await symlink(prior, alias);
  vi.stubEnv("CLAUDE_CONFIG_DIR", undefined);
  vi.stubEnv("CODEX_HOME", undefined);
  const gemini = ledger.entries.find((e) =>
    e.id.startsWith("hook gemini "),
  )!.path;
  await writeFile(gemini, "{");
  try {
    process.argv[1] = alias;
    for (let i = 1; i <= 3; i++) {
      await setup.updateStandingBlocks(true);
      const current = (await readConnectLedger())!;
      expect(current.refreshRetry?.attempts).toBe(i);
      current.refreshRetry!.after = 0;
      await saveConnectLedger(current);
    }
    await setup.updateStandingBlocks(true);
    expect((await readConnectLedger())?.refreshRetry?.attempts).toBe(3);
    expect(await read(claude)).toContain("__zack-idle-claude");
    expect(await read(codex)).toBe(trusted);
    await expect(
      readFile(join(home, ".claude/settings.json")),
    ).rejects.toMatchObject({ code: "ENOENT" });
    await writeFile(gemini, "{}");
    const changed = (await read(claude)).replace(
      "__zack-idle-claude",
      "locally-edited",
    );
    await saveConnectLedger(ledger); // Old receipts, before the idle hook existed.
    await writeFile(claude, "{}");
    await setup.updateStandingBlocks();
    expect(await read(claude)).toBe("{}");
    await writeFile(claude, changed);
    await setup.removeConnection(true);
    const removed = await read(claude);
    expect(removed).toContain("locally-edited");
    await setup.updateStandingBlocks();
    expect(await read(claude)).toBe(removed);
  } finally {
    process.argv[1] = prior;
  }
});
