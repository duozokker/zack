import { spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { lstat, readFile, realpath } from "node:fs/promises";
import { homedir, hostname } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import type { OpInput, OpOutput } from "@zack/core";
import { t } from "@zack/i18n";
import { getCredentials, invoke, profile, readJson } from "./client.ts";
import { Usage } from "./commands.ts";
import { mkdir, rename, rm, writeFile } from "./home-fs.ts";
import { shouldSilence } from "./hook-events.ts";
import { hookCache } from "./hook-runtime.ts";

const harnesses = {
  claude: {
    path: () =>
      join(
        process.env.CLAUDE_CONFIG_DIR ?? join(homedir(), ".claude"),
        "settings.json",
      ),
    entries: [
      ["PreToolUse", "^AskUserQuestion$", 36],
      ["PermissionRequest", "^(?!AskUserQuestion$).*$", 8],
      [
        "Notification",
        "elicitation_dialog|elicitation_url_dialog|agent_needs_input",
        8,
      ],
    ],
  },
  codex: {
    path: () =>
      join(process.env.CODEX_HOME ?? join(homedir(), ".codex"), "hooks.json"),
    entries: [["PermissionRequest", undefined, 8]],
  },
  gemini: {
    path: () =>
      join(
        process.env.GEMINI_CLI_HOME ?? homedir(),
        ".gemini",
        "settings.json",
      ),
    entries: [["Notification", "ToolPermission", 8000]],
  },
} as const;

type Harness = keyof typeof harnesses;
type Handler = { command?: string; [key: string]: unknown };
type Group = { hooks: Handler[]; [key: string]: unknown };
type Config = { hooks?: Record<string, Group[]>; [key: string]: unknown };

export function hookCommand(args: string[]) {
  const script = resolve(process.argv[1]);
  if (process.platform !== "win32") {
    const quote = (arg: string) => `'${arg.replaceAll("'", "'\\''")}'`;
    return [quote(process.execPath), quote(script), ...args].join(" ");
  }
  // The CLI install on Windows requires node (or Bun for source runs) on PATH.
  // Leave the executable bare so both PowerShell and Cmd invoke it directly.
  return [basename(process.execPath), `"${script}"`, ...args].join(" ");
}

function commandFor(harness: Harness) {
  return hookCommand(["__zack-request-hook", harness, profile()]);
}

export function requestHookEntries(harness: Harness, connected = false) {
  return harnesses[harness].entries.map(([event, matcher, timeout]) => ({
    event,
    group: {
      ...(matcher ? { matcher } : {}),
      hooks: [
        {
          type: "command",
          timeout,
          command: commandFor(harness) + (connected ? " connect" : ""),
          ...(harness === "gemini" ? { name: "zack-request" } : {}),
        },
      ],
    },
  }));
}

export async function changeHooks(action: "install" | "remove") {
  const changed: string[] = [];
  for (const harness of Object.keys(harnesses) as Harness[]) {
    const { path } = harnesses[harness];
    const configured = path();
    const actual = await realpath(configured).catch(
      async (error: NodeJS.ErrnoException) => {
        if (error.code !== "ENOENT") throw error;
        const link = await lstat(configured).catch(
          (failure: NodeJS.ErrnoException) => {
            if (failure.code !== "ENOENT") throw failure;
            return undefined;
          },
        );
        if (link?.isSymbolicLink())
          throw new Usage(
            `Repair the dangling config link at ${configured} before changing hooks.`,
          );
        return null;
      },
    );
    if (
      !actual &&
      (action === "remove" ||
        spawnSync(harness, ["--version"], { stdio: "ignore", timeout: 5000 })
          .status !== 0)
    )
      continue;
    const file = actual ?? configured;
    const config: Config = actual
      ? JSON.parse(await readFile(file, "utf8"))
      : {};
    const before = JSON.stringify(config);
    config.hooks ??= {};
    for (const { event, group } of requestHookEntries(harness)) {
      const current = config.hooks[event] ?? [];
      const marker = new RegExp(
        ` __zack-request-hook ${harness}(?: [a-zA-Z0-9_-]+)?$`,
      );
      const owned = (handler: Handler) => marker.test(handler.command ?? "");
      const groups = current.flatMap((group) => {
        if (!group.hooks.some(owned)) return [group];
        const kept = group.hooks.filter((handler) => !owned(handler));
        return kept.length ? [{ ...group, hooks: kept }] : [];
      });
      if (action === "install") groups.push(group);
      if (groups.length) config.hooks[event] = groups;
      else if (current.length) delete config.hooks[event];
    }
    if (!Object.keys(config.hooks).length) delete config.hooks;
    if (before === JSON.stringify(config)) continue;
    await mkdir(dirname(file), { recursive: true, mode: 0o700 });
    const temp = `${file}.zack-${randomUUID()}`;
    try {
      await writeFile(temp, `${JSON.stringify(config, null, 2)}\n`, {
        flag: "wx",
        mode: 0o600,
      });
      await rename(temp, file);
    } finally {
      await rm(temp, { force: true });
    }
    changed.push(file);
  }
  return changed;
}

type Hook = {
  cursor_version?: string;
  hook_event_name?: string;
  session_id?: string;
  cwd?: string;
  tool_name?: string;
  tool_use_id?: string;
  turn_id?: string;
  notification_type?: string;
  tool_input?: {
    questions?: {
      question: string;
      multiSelect?: boolean;
      options: { label: string }[];
    }[];
  };
};

export async function reportHook(harness: Harness, raw: string) {
  const input: Hook = JSON.parse(raw);
  if (
    !input ||
    shouldSilence(
      harness === "claude" ? "claude-code" : harness,
      input.cursor_version,
    )
  )
    return;
  const event = input.hook_event_name;
  if (!input.session_id || !input.cwd || !event) return;
  const isQuestion =
    harness === "claude" &&
    event === "PreToolUse" &&
    input.tool_name === "AskUserQuestion";
  if (!isQuestion && event !== "PermissionRequest" && event !== "Notification")
    return;

  const credential = await getCredentials(AbortSignal.timeout(1500));
  if (!credential) return;
  const questions = isQuestion ? input.tool_input?.questions : undefined;
  const single =
    questions?.length === 1 && !questions[0].multiSelect
      ? questions[0]
      : undefined;
  const tool = input.tool_name?.match(/^[a-zA-Z0-9_]{1,60}$/)?.[0];
  const brief = await readJson(join(hookCache(), "brief.json")).catch(
    () => null,
  );
  const language = brief?.recipientLanguage === "de" ? "de" : "en";
  const label =
    event === "PermissionRequest" ||
    input.notification_type === "ToolPermission"
      ? t(language, "runner.permission", { suffix: tool ? ` (${tool})` : "" })
      : isQuestion
        ? t(language, "runner.claudeQuestion")
        : t(language, "runner.openSession");
  const key = createHash("sha256")
    .update(
      JSON.stringify([
        input.session_id,
        input.cwd,
        event,
        input.tool_use_id,
        input.turn_id,
        input.notification_type,
        input.tool_name,
        // Use a digest solely for deduplication. Never send the tool's raw arguments.
        input.tool_input,
        isQuestion ? null : Math.floor(Date.now() / 60_000),
      ]),
    )
    .digest("hex");
  const card: OpInput<"request.prompt"> = {
    harness,
    key,
    machine: hostname().slice(0, 120),
    cwd: input.cwd.slice(-240),
    session: input.session_id.slice(0, 120),
    label,
  };
  if (single) {
    card.label = single.question;
    card.choices = single.options.map((option) => option.label);
  }
  let row: OpOutput<"request.prompt">;
  try {
    row = (await invoke(
      credential,
      "request.prompt",
      card,
    )) as OpOutput<"request.prompt">;
  } catch (error) {
    if (
      !single ||
      !(error instanceof Error) ||
      !("code" in error) ||
      error.code !== "validation"
    )
      return;
    row = (await invoke(credential, "request.prompt", {
      ...card,
      label,
      choices: undefined,
    })) as OpOutput<"request.prompt">;
  }
  if (!single || !row.prompt?.interactive) return;
  while (row.state === "pending") {
    row = (await invoke(credential, "request.wait", {
      id: row.id,
    })) as OpOutput<"request.prompt">;
  }
  if (row.state !== "answered" || !row.answer) return;
  return {
    hookSpecificOutput: {
      hookEventName: "PreToolUse",
      permissionDecision: "allow",
      updatedInput: { questions, answers: { [single.question]: row.answer } },
    },
  };
}

export function isHarness(value: string): value is Harness {
  return Object.hasOwn(harnesses, value);
}
