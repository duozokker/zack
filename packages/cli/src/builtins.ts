import type { ManifestEntry } from "@zack/core/contract";

export const builtins = {
  connect: {
    usage:
      "connect [--url <origin>] [--start Z-12|I-3|next] [--can <text>]... [--access read|work|admin] [--name <text>] [--wait <s>] [--begin | --resume <code> | --finish <code> | --new] [--no-runner] | connect --remove",
    summary:
      "Connect this agent after one browser approval, then install its standing instructions, hooks, skill and MCP.",
    example: "zack connect --url https://zack.example.com",
  },
  keys: {
    usage:
      "keys run <collection | collection/NAME | NAME…> -- <program> | keys set [COLLECTION/]NAME | keys import FILE --collection COLLECTION [--overwrite] | keys run [COLLECTION/]NAME --file PATH | keys reveal [COLLECTION/]NAME",
    summary:
      "One collection per project: run a project with its environment, or store a key privately.",
    example: "zack keys run orchard -- bun run dev",
  },
  hook: {
    usage: "hook install | hook remove | hook <event> <harness>",
    summary: "Run a harness hook or manage local request notifications.",
    example: "zack hook install",
  },
  login: {
    usage:
      "login [--url <origin>] [--access read|work|admin] [--wait <s>] [--begin | --resume <code> | --finish <code> | --new] | login --url <origin> --token",
    summary:
      "Sign in with one browser approval, or save a zk_ token privately with --token.",
    example: "zack login --url https://zack.example.com",
  },
  doctor: {
    usage: "doctor [--json]",
    summary: "Check config, token, manifest and versions.",
    example: "zack doctor --json",
  },
  skills: {
    usage:
      "skills install|update|uninstall|remove|list|doctor [--client claude-code|codex|cursor|gemini] [--all] [--only <names>] [--list] [--hooks] [--dry-run]",
    summary:
      "Manage Zack's bundled agent skills and optional session-start hooks.",
    example: "zack skills install",
  },
  commands: {
    usage: "commands [--json]",
    summary: "List CLI commands and their inputs.",
    example: "zack commands --json",
  },
  mcp: {
    usage: "mcp [--code | --readonly]",
    summary:
      "Serve MCP over stdio: --code proxies Code Mode (search, execute); without it, the grouped tools.",
    example: "zack mcp --code",
  },
  logout: {
    usage: "logout",
    summary: "Disconnect and remove the saved credential for this profile.",
    example: "zack --profile staging logout",
  },
  auth: {
    usage: "auth status",
    summary: "Check the selected profile and its identity.",
    example: "zack auth status --json",
  },
  file: {
    usage: "file upload <path> | file get <id> [--output <path|->]",
    summary: "Upload an attachment or download it by ID.",
    example: "zack file upload notes.md",
  },
  open: {
    usage: "open [Z-12] [--url]",
    summary: "Open the Zack workspace or a task in your browser.",
    example: "zack open Z-12 --url",
  },
  wait: {
    usage: "wait [--since last|CURSOR] [--resume HARNESS SESSION_ID] [--json]",
    summary:
      "Wait for an addressed event and resume from the last printed cursor.",
    example: "zack wait --since last",
  },
  watch: {
    usage: "watch [--task Z-12] [--json]",
    summary: "Stream live events as NDJSON.",
    example: "zack watch --task Z-12 --json",
  },
  completions: {
    usage: "completions bash|zsh|fish|pwsh",
    summary: "Generate shell completions from the operation catalog.",
    example: "zack completions bash",
  },
  update: {
    usage: "update",
    summary: "Update the CLI from the configured Zack server.",
    example: "zack update",
  },
  runner: {
    usage:
      "runner install | status | remove | start [--once] | desktop-stop | desktop-resume",
    summary: "Run an agent worker as a per-user background service.",
    example: "zack runner install",
  },
  run: {
    usage: "run [<file>|-] [--dry-run] [--json]",
    summary: "Execute a JavaScript or TypeScript program on Zack.",
    example: "zack run report.ts --json",
  },
  types: {
    usage: "types [--json]",
    summary: "Print the configured Zack server's TypeScript declarations.",
    example: "zack types",
  },
  work: {
    usage:
      "work [--executor t3|claude|codex] [--once] [--dry-run] [--json] [--concurrency N] [--minutes N] [--allow-broader-permissions] | work map <project> <repo>",
    summary: "Run ready easy tasks assigned to this agent.",
    example: "zack work --executor claude --once",
  },
  import: {
    usage:
      "import outline <export.zip|dir> [--project-map file] [--dry-run] [--json] | import clockify <dir> [--map file] [--dry-run] [--json] | import clockify --fetch-to <dir>",
    summary: "Import Outline documents or Clockify time.",
    example: "zack import outline export.zip --dry-run",
  },
};

// File transfer is local plumbing. Other file actions come from the registry.
export function isFileTransfer(action: string | undefined) {
  return action === "upload" || action === "get";
}

export function isBuiltin(
  name: string,
  action?: string,
): name is keyof typeof builtins {
  return (
    Object.hasOwn(builtins, name) &&
    (name !== "keys" ||
      ["set", "import", "reveal", "run"].includes(action ?? "")) &&
    (name !== "file" ||
      !action ||
      action.startsWith("-") ||
      isFileTransfer(action))
  );
}

export function availableBuiltins(manifest: ManifestEntry[]) {
  const has = (name: string) => manifest.some((op) => op.name === name);
  const items: Record<string, (typeof builtins)[keyof typeof builtins]> = {
    ...builtins,
  };
  if (!has("run.list")) delete items.work;
  if (!has("worker.list")) delete items.runner;
  const imports = [
    ...(has("doc.create") ? ["outline"] : []),
    ...(has("time.import") ? ["clockify"] : []),
  ];
  if (!imports.length) delete items.import;
  else if (imports.length === 1) {
    items.import =
      imports[0] === "outline"
        ? {
            usage:
              "import outline <export.zip|dir> [--project-map file] [--dry-run] [--json]",
            summary: "Import Outline documents.",
            example: "zack import outline export.zip --dry-run",
          }
        : {
            usage:
              "import clockify --fetch-to <dir> | <dir> [--map file] [--dry-run] [--json]",
            summary: "Import Clockify time.",
            example: "zack import clockify export --dry-run",
          };
  }
  return { items, imports };
}
