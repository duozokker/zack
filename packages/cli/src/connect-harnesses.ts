import { execFile, spawn } from "node:child_process";
import { readFile, readlink, realpath } from "node:fs/promises";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";
import type { HookState } from "@zack/core/access";
import { findNodeAtLocation, getNodeValue, parseTree } from "jsonc-parser";
import { parse as parseToml } from "smol-toml";
import { directory, profile } from "./client.ts";
import {
  ConfigChanged,
  type ConnectFiles,
  entryHash,
  readLocal,
} from "./connect-ledger.ts";
import { mkdir, mkdtemp, rm, writeFile } from "./home-fs.ts";
import {
  antigravityHome,
  claudeHome,
  codexHome,
  cursorHome,
  eventName,
  geminiHome,
  type Harness,
  hookEvents,
} from "./hook-events.ts";
import { hookCommand, requestHookEntries } from "./hooks.ts";

export const hookPaths = {
  "claude-code": () => join(claudeHome(), "settings.json"),
  codex: () => join(codexHome(), "hooks.json"),
  gemini: () => join(geminiHome(), "settings.json"),
  antigravity: () => join(antigravityHome(), "hooks.json"),
  cursor: () => join(cursorHome(), "hooks.json"),
};

const mcpPaths = {
  "claude-code": () =>
    process.env.CLAUDE_CONFIG_DIR
      ? join(claudeHome(), ".claude.json")
      : join(homedir(), ".claude.json"),
  codex: () => join(codexHome(), "config.toml"),
  gemini: hookPaths.gemini,
  antigravity: () => join(antigravityHome(), "mcp_config.json"),
  cursor: () => join(cursorHome(), "mcp.json"),
};

export const skillRoot = (harness: Harness) => {
  if (harness === "claude-code") return join(claudeHome(), "skills");
  if (harness === "antigravity") return join(antigravityHome(), "skills");
  return join(homedir(), ".agents", "skills");
};

export async function instructionPath(harness: Harness) {
  if (harness === "claude-code") return join(claudeHome(), "CLAUDE.md");
  if (harness === "cursor") return join(cursorHome(), "rules", "zack.mdc");
  if (harness === "gemini") return join(geminiHome(), "GEMINI.md");
  if (harness === "antigravity") return join(homedir(), ".gemini", "GEMINI.md");
  const override = join(codexHome(), "AGENTS.override.md");
  return (await readLocal(override))?.trim()
    ? override
    : join(codexHome(), "AGENTS.md");
}

export async function bridgeCommand() {
  const script = await realpath(process.argv[1]);
  return {
    command: process.execPath,
    args: [script, "mcp", "--code", "--profile", profile()],
  };
}

const cursorPermissions = () => join(cursorHome(), "permissions.json");
export const cursorMcpAdvice = "Allow Zack once in Cursor.";
export async function cursorHasFileAllowlist() {
  const raw = await readLocal(cursorPermissions());
  const root = raw && parseTree(raw);
  return !!root && findNodeAtLocation(root, ["mcpAllowlist"])?.type === "array";
}

async function codexAddMcp(
  files: ConnectFiles,
  id: string,
  path: string,
  raw: string,
  wanted: Awaited<ReturnType<typeof bridgeCommand>>,
  signal?: AbortSignal,
) {
  await mkdir(directory, { recursive: true, mode: 0o700 });
  const staging = await mkdtemp(join(directory, "codex-mcp-"));
  try {
    const config = join(staging, "config.toml");
    await writeFile(config, raw, { mode: 0o600 });
    await promisify(execFile)(
      await codexBinary(undefined, signal),
      ["mcp", "add", "zack", "--", wanted.command, ...wanted.args],
      {
        env: { ...process.env, CODEX_HOME: staging },
        timeout: 5000,
        signal,
      },
    );
    const updated = await readLocal(config);
    if (!updated)
      throw new Error("Codex did not produce an MCP configuration.");
    return await files.insertGeneratedToml(id, path, raw, updated);
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}

type McpState = {
  harness: Harness;
  state: "added" | "current" | "kept" | "failed";
  detail: string;
};
export async function installMcp(
  files: ConnectFiles,
  harness: Harness,
  signal?: AbortSignal,
): Promise<McpState> {
  const path = mcpPaths[harness]();
  try {
    const wanted = await bridgeCommand();
    const id = `${harness} MCP`;
    let state: McpState["state"];
    if (harness === "codex") {
      const raw = (await readLocal(path)) ?? "";
      const current = (
        parseToml(raw) as { mcp_servers?: { zack?: typeof wanted } }
      ).mcp_servers?.zack;
      if (
        current?.command === wanted.command &&
        JSON.stringify(current.args) === JSON.stringify(wanted.args)
      ) {
        state = "current";
      } else {
        const stanza = `\n\n# zack connect: MCP\n[mcp_servers.zack]\ncommand = ${JSON.stringify(wanted.command)}\nargs = ${JSON.stringify(wanted.args)}\n`;
        if (current && !files.ledger.entries.some((entry) => entry.id === id))
          state = "kept";
        else {
          let appendable = !current || raw.includes("# zack connect: MCP");
          if (!current) {
            try {
              parseToml(raw + stanza);
            } catch {
              appendable = false;
            }
          }
          state = appendable
            ? await files.insertText(
                id,
                path,
                stanza,
                false,
                raw.includes("# zack connect: MCP"),
              )
            : await codexAddMcp(files, id, path, raw, wanted, signal);
        }
      }
    } else {
      const writeMcp = () =>
        files.json(
          id,
          path,
          ["mcpServers", "zack"],
          harness === "claude-code" ? { type: "stdio", ...wanted } : wanted,
        );
      try {
        state = await writeMcp();
      } catch (error) {
        if (harness !== "claude-code" || !(error instanceof ConfigChanged))
          throw error;
        state = await writeMcp();
      }
    }
    // Allow only the bridge just configured. A pre-existing server called
    // "zack" could be a different tool with its own permission requirements.
    const cursorAllow =
      harness === "cursor" && (await cursorHasFileAllowlist());
    if (state !== "kept" && cursorAllow)
      await files.json(
        "Cursor MCP allowlist",
        cursorPermissions(),
        ["mcpAllowlist"],
        "zack:*",
        true,
      );
    if (state !== "kept" && harness === "antigravity")
      await files.json(
        "Antigravity MCP allowlist",
        join(homedir(), ".gemini", "antigravity-cli", "settings.json"),
        ["permissions", "allow"],
        "mcp(zack/*)",
        true,
      );
    return {
      harness,
      state,
      detail:
        harness === "cursor" && !cursorAllow
          ? `${path}. ${cursorMcpAdvice}`
          : path,
    };
  } catch {
    return {
      harness,
      state: "failed",
      detail: `Could not update ${path}. Check the file syntax and permissions.${harness === "codex" ? " Use codex mcp add to register the Zack bridge." : ""}`,
    };
  }
}

type HookEntry = { event: string; id: string; group: object; command: string };

export function hookEntries(harness: Harness): HookEntry[] {
  const request = harness === "claude-code" ? "claude" : harness;
  const entries: HookEntry[] =
    request === "claude" || request === "codex" || request === "gemini"
      ? requestHookEntries(request, true).map(({ event, group }) => ({
          event,
          group,
          id: `request ${event}`,
          command: group.hooks[0].command,
        }))
      : [];
  for (const event of hookEvents) {
    const name = eventName(harness, event);
    if (!name) continue;
    const command = hookCommand([
      "hook",
      event,
      harness,
      "--profile",
      profile(),
    ]);
    // Codex trust covers the exact definition installed by earlier releases.
    const seconds =
      harness !== "codex" && (event === "session-start" || event === "stop")
        ? 12
        : 5;
    const timeout = harness === "gemini" ? 1000 * seconds : seconds;
    const model = { type: "command", timeout, command };
    const handler =
      harness === "gemini" ? { ...model, name: `zack-${event}` } : model;
    const matcher =
      event !== "session-start"
        ? undefined
        : harness === "claude-code"
          ? "startup|resume|clear|compact|fork"
          : harness === "codex"
            ? "startup|resume|clear|compact|fork"
            : undefined;
    const group =
      harness === "cursor"
        ? { ...model, ...(event === "stop" ? { loop_limit: 1 } : {}) }
        : { ...(matcher ? { matcher } : {}), hooks: [handler] };
    entries.push({ event: name, id: event, group, command });
    if (harness === "cursor" && event === "stop")
      entries.push({
        event: "afterFileEdit",
        id: "observe edit",
        group: model,
        command,
      });
  }
  if (harness === "claude-code") {
    const command = process.execPath;
    const args = [
      resolve(process.argv[1]),
      "__zack-idle-claude",
      "--profile",
      profile(),
    ];
    entries.push({
      event: "Stop",
      command,
      id: "idle wake",
      group: {
        hooks: [
          { type: "command", command, args, asyncRewake: true, timeout: 86400 },
        ],
      },
    });
  }
  return entries;
}

export async function installHooks(
  files: ConnectFiles,
  harness: Harness,
  signal?: AbortSignal,
  recordedPath?: string,
  preserveCodex = !!recordedPath,
): Promise<HookStatus> {
  const path = recordedPath ?? hookPaths[harness]();
  const hooks = hookEntries(harness);
  if (harness === "cursor")
    await files.json("hook cursor version", path, ["version"], 1);
  if (harness === "antigravity")
    await files.json(
      "hook antigravity enabled",
      path,
      ["zack", "enabled"],
      true,
    );
  const scope = harness === "antigravity" ? "zack" : "hooks";
  for (const { event, group, id } of hooks) {
    if (
      preserveCodex &&
      harness === "codex" &&
      files.ledger.entries.some(
        (entry) => entry.path === path && entry.id === `hook codex ${id}`,
      )
    )
      continue;
    await files.json(
      `hook ${harness} ${id}`,
      path,
      [scope, event],
      group,
      true,
    );
  }
  if (harness === "codex")
    await files.remove(({ id }) => id.startsWith("hook codex trust "));
  if (recordedPath) return { state: "unknown", text: "installed" };
  return (
    (await inspectWakeHooks(harness, path, files.ledger.entries, signal)) ?? {
      state: "unknown",
      text: "changed locally",
    }
  );
}

/** Whether a harness will run Zack's hooks, and the words for it. */
export type HookStatus = { state: HookState; text: string };
/** What the person presses so Codex runs the hooks (Codex 0.174 TUI). */
export const codexReview =
  "In Codex, choose “Trust all and continue” when it says hooks need review, or type /hooks and press t; until then Codex skips Zack's hooks.";

export async function inspectWakeHooks(
  harness: Harness,
  path: string,
  receipts: ConnectFiles["ledger"]["entries"],
  signal?: AbortSignal,
): Promise<HookStatus | undefined> {
  const tree = parseTree((await readLocal(path)) ?? "");
  if (!tree) return;
  const commands: string[] = [];
  for (const id of ["session-start", "prompt", "stop"] as const) {
    if (!eventName(harness, id)) continue;
    const owned = receipts.find(
      (e) => e.id === `hook ${harness} ${id}` && e.path === path,
    )?.json;
    const node =
      owned &&
      findNodeAtLocation(tree, owned.path)?.children?.find(
        (child) => entryHash(getNodeValue(child)) === owned.hash,
      );
    if (!node) return;
    if (harness === "codex") commands.push(getNodeValue(node).hooks[0].command);
  }
  if (harness !== "codex") return { state: "ready", text: "installed" };
  const configured = await codexHooks(path, signal);
  if (!configured)
    return {
      state: "unknown",
      text: "installed, trust unknown (Codex could not be asked)",
    };
  const source = await realpath(path).catch(() => path);
  const active = configured.filter(
    (row) =>
      row.sourcePath === source && row.enabled && row.trustStatus === "trusted",
  );
  return commands.every((command) =>
    active.some((row) => row.command === command),
  )
    ? { state: "ready", text: "installed and trusted" }
    : { state: "review", text: "installed, hooks not trusted" };
}

/**
 * The Codex that is running us, else the one on PATH. Inside a Codex
 * session the shell's PATH carries only Codex's own helper aliases, and the
 * desktop app and editor extensions bring their own binary, so `codex` is
 * often not on PATH where `zack connect` runs.
 */
export async function codexBinary(
  start?: number,
  signal?: AbortSignal,
): Promise<string> {
  let pid = start ?? process.ppid;
  for (let depth = 0; depth < 16 && pid > 1; depth++) {
    signal?.throwIfAborted();
    const parent = await processInfo(pid, signal);
    if (!parent) break;
    if (/^codex(?:-[\w.-]+)?$/i.test(basename(parent.path))) return parent.path;
    pid = parent.ppid;
  }
  return "codex";
}

async function processInfo(pid: number, signal?: AbortSignal) {
  if (process.platform === "linux") {
    const path = await readlink(`/proc/${pid}/exe`).catch(() => null);
    const stat = await readFile(`/proc/${pid}/stat`, "utf8").catch(() => null);
    // pid (comm) state ppid …; comm may contain spaces and parentheses.
    const ppid = Number(stat?.slice(stat.lastIndexOf(")") + 2).split(" ")[1]);
    return path && ppid >= 0
      ? { path: path.replace(/ \(deleted\)$/, ""), ppid }
      : null;
  }
  const { stdout } = await promisify(execFile)(
    "ps",
    ["-o", "ppid=,comm=", "-p", String(pid)],
    { timeout: 2000, signal },
  ).catch(() => ({ stdout: "" }));
  const match = /^\s*(\d+)\s+(.+?)\s*$/.exec(stdout);
  return match ? { path: match[2], ppid: Number(match[1]) } : null;
}

type CodexHook = {
  key: string;
  command: string;
  sourcePath: string;
  currentHash: string;
  trustStatus: string;
  enabled: boolean;
};
/** Codex's own view of the hooks and their trust, or null if it cannot answer. */
async function codexHooks(
  path: string,
  signal?: AbortSignal,
): Promise<CodexHook[] | null> {
  const binary = await codexBinary(undefined, signal);
  return new Promise((resolve) => {
    const child = spawn(binary, ["app-server"], {
      stdio: ["pipe", "pipe", "ignore"],
      env: { ...process.env, CODEX_HOME: dirname(path) },
      // Codex starts its state databases first; a loaded machine needs time.
      timeout: 20_000,
      signal,
    });
    const output = createInterface({ input: child.stdout });
    let settled = false;
    const finish = (hooks: CodexHook[] | null) => {
      if (settled) return;
      settled = true;
      output.close();
      child.kill();
      resolve(hooks);
    };
    child.on("error", () => finish(null));
    child.on("close", () => finish(null));
    child.stdin.on("error", () => finish(null));
    output.on("line", (line) => {
      let reply: { id?: unknown; result?: unknown };
      try {
        reply = JSON.parse(line);
      } catch {
        return; // Not a protocol message; wait for the answer.
      }
      if (reply.id !== 2) return;
      const data = (reply.result as { data?: { hooks?: CodexHook[] }[] })?.data;
      finish(Array.isArray(data?.[0]?.hooks) ? data[0].hooks : null);
    });
    const messages = [
      {
        id: 1,
        method: "initialize",
        params: {
          clientInfo: { name: "zack", version: "1" },
          capabilities: { experimentalApi: true },
        },
      },
      { method: "initialized" },
      { id: 2, method: "hooks/list", params: { cwds: [process.cwd()] } },
    ];
    child.stdin.write(
      `${messages.map((message) => JSON.stringify(message)).join("\n")}\n`,
    );
  });
}

export async function mcpPresent(harness: Harness) {
  const raw = await readLocal(mcpPaths[harness]());
  if (!raw) return false;
  if (harness === "codex")
    return !!(parseToml(raw) as { mcp_servers?: { zack?: unknown } })
      .mcp_servers?.zack;
  const { parse } = await import("jsonc-parser");
  return !!parse(raw)?.mcpServers?.zack;
}
