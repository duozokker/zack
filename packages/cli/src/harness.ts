import { access, constants, readFile } from "node:fs/promises";
import { delimiter, isAbsolute, join } from "node:path";
import { type Language, t } from "@zack/i18n";
import { saveJson } from "./client.ts";
import { Usage } from "./commands.ts";
import { blocked, command, readResult, resultSchema } from "./executor.ts";

type Format = "json" | "claude" | "codex" | "gemini" | "t3";
export type Harness = {
  command: string;
  start: string[];
  resume?: string[];
  format?: Format;
  modelFlag?: string;
  effortFlag?: string;
  desktop?: boolean;
  capabilities?: string[];
};
const claudeSafe = [
  "--permission-mode",
  "dontAsk",
  "--safe-mode",
  "--strict-mcp-config",
  "--permission-prompts",
  "none",
  "--tools",
  "Read,Glob,Grep,Edit,Write,Bash",
  "--allowedTools",
  "Read,Glob,Grep,Edit,Write,Bash(git status *),Bash(git add *),Bash(git commit *),Bash(git diff *)",
  "--max-budget-usd",
  "5",
];
const claudeArgs = [
  "-p",
  "--output-format",
  "json",
  "--json-schema",
  "{schema}",
  ...claudeSafe,
];
const codexArgs = [
  "--json",
  "--output-schema",
  "{schemaFile}",
  "-o",
  "{outputFile}",
  "--skip-git-repo-check",
];
export const builtInHarnesses: Record<string, Harness> = {
  claude: {
    command: "claude",
    start: [...claudeArgs, "--session-id", "{run}"],
    resume: [...claudeArgs, "--resume", "{session}"],
    modelFlag: "--model",
    effortFlag: "--effort",
    format: "claude",
  },
  codex: {
    command: "codex",
    start: [
      "exec",
      "--sandbox",
      "workspace-write",
      ...codexArgs,
      "{options}",
      "-",
    ],
    // Resume uses the CLI's stored session. Pass the sandbox through config.
    resume: [
      "exec",
      "resume",
      "-c",
      'sandbox_mode="workspace-write"',
      ...codexArgs,
      "{options}",
      "{session}",
      "-",
    ],
    modelFlag: "--model",
    effortFlag: "-c",
    format: "codex",
  },
  gemini: {
    command: "gemini",
    start: ["--output-format", "json", "--sandbox", "{options}"],
    resume: [
      "--output-format",
      "json",
      "--sandbox",
      "--resume",
      "{session}",
      "{options}",
    ],
    modelFlag: "--model",
    format: "gemini",
  },
  t3: {
    command: "t3",
    start: [
      "thread",
      "start",
      "--title",
      "Zack {task}",
      "--wait",
      "--json",
      "--output-schema",
      "{schemaFile}",
      "{cwd}",
      "-",
    ],
    resume: [
      "thread",
      "send",
      "--wait",
      "--json",
      "--output-schema",
      "{schemaFile}",
      "{session}",
      "-",
    ],
    format: "t3",
  },
};

const placeholders = new Set([
  "run",
  "session",
  "cwd",
  "schema",
  "schemaFile",
  "outputFile",
  "task",
  "options",
]);

function strings(value: unknown): value is string[] {
  return (
    Array.isArray(value) &&
    value.length <= 60 &&
    value.every(
      (item) =>
        typeof item === "string" && item.length <= 1000 && !item.includes("\0"),
    )
  );
}

export function parseHarnesses(value: unknown): Record<string, Harness> {
  if (value === undefined) return { ...builtInHarnesses };
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new Usage("harnesses must be an object keyed by harness name.");
  const custom: Record<string, Harness> = Object.create(null);
  for (const [name, raw] of Object.entries(value)) {
    const fail = () =>
      new Usage(
        `Invalid harness "${name}". Use command, start, optional resume, modelFlag and effortFlag. Prompts arrive on stdin.`,
      );
    if (
      !/^[a-z][a-z0-9-]{0,39}$/.test(name) ||
      !raw ||
      typeof raw !== "object" ||
      Array.isArray(raw)
    )
      throw fail();
    if (
      Object.keys(raw).some(
        (key) =>
          ![
            "command",
            "start",
            "resume",
            "modelFlag",
            "effortFlag",
            "desktop",
            "capabilities",
          ].includes(key),
      ) ||
      typeof raw.command !== "string" ||
      !raw.command.trim() ||
      /[\0\r\n]/.test(raw.command) ||
      !strings(raw.start) ||
      (raw.resume !== undefined &&
        (!strings(raw.resume) || !raw.resume.includes("{session}")))
    )
      throw fail();
    if (
      [raw.modelFlag, raw.effortFlag].some(
        (flag) =>
          flag !== undefined &&
          (typeof flag !== "string" || !/^--[a-z][a-z0-9-]*$/.test(flag)),
      )
    )
      throw fail();
    if (
      (raw.desktop !== undefined && typeof raw.desktop !== "boolean") ||
      (raw.capabilities !== undefined &&
        (!strings(raw.capabilities) ||
          raw.capabilities.length > 16 ||
          raw.capabilities.some(
            (label: string) =>
              !/^[a-z][a-z0-9:-]{0,39}$/.test(label) ||
              (!raw.desktop &&
                ["computer-use", "signed-in-browser"].includes(label)),
          )))
    )
      throw fail();
    for (const arg of [...raw.start, ...(raw.resume ?? [])]) {
      for (const match of arg.matchAll(/\{([a-zA-Z]+)\}/g))
        if (!placeholders.has(match[1])) throw fail();
      if (arg.includes("{options}") && arg !== "{options}") throw fail();
    }
    if (raw.start.some((arg: string) => arg.includes("{session}")))
      throw fail();
    custom[name] = raw;
  }
  if (
    new Set([...Object.keys(custom), ...Object.keys(builtInHarnesses)]).size >
    25
  )
    throw new Usage("Configure at most 25 harnesses including the built-ins.");
  return { ...builtInHarnesses, ...custom };
}

export async function resolveExecutable(command: string) {
  const paths = isAbsolute(command)
    ? [command]
    : (process.env.PATH ?? "")
        .split(delimiter)
        .filter(isAbsolute)
        .flatMap((dir) =>
          process.platform === "win32" &&
          !command.toLowerCase().endsWith(".exe")
            ? [join(dir, `${command}.exe`), join(dir, `${command}.cmd`)]
            : [join(dir, command)],
        );
  for (const candidate of paths) {
    if (
      await access(candidate, constants.X_OK).then(
        () => true,
        () => false,
      )
    ) {
      if (!candidate.toLowerCase().endsWith(".cmd"))
        return { command: candidate, prefix: [] };
      // npm's Windows shims require cmd.exe. Resolve its known package entry
      // point directly so no prompt or remotely selected option goes via a shell.
      const packageName = {
        gemini: "@google/gemini-cli",
        codex: "@openai/codex",
        claude: "@anthropic-ai/claude-code",
      }[command];
      if (!packageName) continue;
      const root = join(candidate, "..", "node_modules", packageName);
      const pkg = JSON.parse(
        await readFile(join(root, "package.json"), "utf8").catch(() => "{}"),
      );
      const target = typeof pkg.bin === "string" ? pkg.bin : pkg.bin?.[command];
      if (typeof target === "string")
        return { command: process.execPath, prefix: [join(root, target)] };
    }
  }
  return null;
}

type Executable = NonNullable<Awaited<ReturnType<typeof resolveExecutable>>>;
type Session = {
  ownerLanguage: Language;
  run: string;
  task: number;
  cwd: string;
  folder: string;
  prompt: string;
  branch?: string;
  session?: string;
  model?: string;
  effort?: string;
  gitCommonDir?: string;
};

function decode(
  response: { stdout: string; code: number | null },
  format: Format,
) {
  if (format === "codex") {
    const event = response.stdout
      .split("\n")
      .find((entry) => entry.includes('"thread.started"'));
    return { session: event ? JSON.parse(event).thread_id : undefined };
  }
  const row = JSON.parse(response.stdout);
  if (format === "claude")
    return {
      session: row.session_id,
      report: row.structured_output ?? row.result,
      waiting: row.stop_reason === "tool_deferred",
    };
  if (format === "gemini")
    return { session: row.session_id, report: row.response };
  if (format === "t3")
    return {
      session: row.threadId,
      report: row.output,
      waiting: row.status === "waiting" || response.code === 2,
    };
  return { session: row.sessionId, report: row };
}

export async function executeHarness(
  harness: Harness,
  executable: Executable,
  session: Session,
  signal: AbortSignal,
  env: NodeJS.ProcessEnv,
  onOutput?: Parameters<typeof command>[7],
  beforeSpawn?: () => Promise<void>,
) {
  const schemaFile = join(session.folder, "schema.json");
  const outputFile = join(session.folder, "last.json");
  await saveJson(schemaFile, resultSchema).catch(() => {
    throw new Usage(t(session.ownerLanguage, "runner.schemaWrite"));
  });
  const substitutions: Record<string, string> = {
    run: session.run,
    task: `Z-${session.task}`,
    cwd: session.cwd,
    schema: JSON.stringify(resultSchema),
    schemaFile,
    outputFile,
    session: session.session ?? "",
  };
  const options = [
    ...(harness.format === "codex" && session.gitCommonDir
      ? [
          "-c",
          `sandbox_workspace_write.writable_roots=${JSON.stringify([session.gitCommonDir])}`,
        ]
      : []),
    ...(harness.modelFlag && session.model
      ? [harness.modelFlag, session.model]
      : []),
    ...(harness.effortFlag && session.effort
      ? [
          harness.effortFlag,
          harness.format === "codex"
            ? `model_reasoning_effort="${session.effort}"`
            : session.effort,
        ]
      : []),
  ];
  const template = session.session ? harness.resume : harness.start;
  if (!template)
    return { result: blocked(t(session.ownerLanguage, "runner.noResume")) };
  const argumentsForRun = template.flatMap((arg) =>
    arg === "{options}"
      ? options
      : [
          arg.replace(
            /\{([a-zA-Z]+)\}/g,
            (match, key) => substitutions[key] ?? match,
          ),
        ],
  );
  if (!template.includes("{options}")) argumentsForRun.push(...options);
  if (beforeSpawn) await beforeSpawn();
  const response = await command(
    executable.command,
    [...executable.prefix, ...argumentsForRun],
    session.cwd,
    signal,
    session.prompt,
    env,
    undefined,
    onOutput,
  );
  try {
    const decoded = decode(response, harness.format ?? "json");
    const externalRef =
      typeof decoded.session === "string" &&
      /^[a-zA-Z0-9][a-zA-Z0-9_.:-]{0,199}$/.test(decoded.session)
        ? decoded.session
        : session.session;
    if (decoded.waiting && externalRef)
      return {
        result: {
          ...blocked(t(session.ownerLanguage, "runner.sessionNeedsInput")),
          outcome: "needs_input" as const,
        },
        externalRef,
      };
    if (response.code !== 0)
      return {
        result: blocked(t(session.ownerLanguage, "runner.earlyExit")),
        externalRef,
      };
    const report =
      harness.format === "codex"
        ? await readFile(outputFile, "utf8")
        : decoded.report;
    const result = readResult(report, session.branch);
    if (result.outcome === "needs_input" && !harness.resume)
      return {
        result: blocked(t(session.ownerLanguage, "runner.inputNoResume")),
        externalRef,
      };
    return { result, externalRef };
  } catch {
    return {
      result: blocked(t(session.ownerLanguage, "runner.invalidResult")),
    };
  }
}
