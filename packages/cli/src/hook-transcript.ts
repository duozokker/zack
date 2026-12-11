import { stat } from "node:fs/promises";
import { open } from "./home-fs.ts";
import type { Harness } from "./hook-events.ts";

export type TranscriptEvent = {
  prompt?: string;
  answer?: string;
  edit?: boolean;
  usedZack?: boolean;
};
type Row = {
  type?: string;
  role?: string;
  name?: string;
  message?: Row;
  payload?: Row;
  content?: string | (Row & { text?: string })[];
  text?: string;
  message_text?: string;
  arguments?: string;
  input?: { command?: string };
  command?: string[];
  status?: string;
  toolCalls?: Row[];
};

const edits = new Set([
  "Edit",
  "Write",
  "MultiEdit",
  "NotebookEdit",
  "apply_patch",
  "replace",
  "write_file",
  "edit_file",
  "str_replace_editor",
]);
const delegates = new Set([
  "Agent",
  "Task",
  "spawn_agent",
  "wait_agent",
  "invoke_subagent",
]);
function edit(row: Row) {
  if (!row.name) return false;
  if (edits.has(row.name) || delegates.has(row.name)) return true;
  const command = shellCommand(row);
  return /(?:\bapply_patch\b|\bsed\s+-i\b|(?:^|\n|;)\s*(?:cat|printf|echo)\b[^\n]*\s>>?\s*[^&\s])/.test(
    command ?? "",
  );
}

const shellTools = new Set([
  "Bash",
  "exec_command",
  "shell_command",
  "run_shell_command",
]);
function shellCommand(row: Row) {
  if (!row.name || !shellTools.has(row.name)) return;
  const args: { cmd?: string; command?: string } | undefined = row.arguments
    ? JSON.parse(row.arguments)
    : row.input;
  const command = args?.cmd ?? args?.command;
  return typeof command === "string" ? command : undefined;
}

const setupCommands = new Set([
  "auth",
  "commands",
  "completions",
  "connect",
  "doctor",
  "help",
  "hook",
  "login",
  "logout",
  "mcp",
  "open",
  "skills",
  "types",
  "update",
]);
function usedZack(row: Row) {
  if (row.name?.startsWith("mcp__zack__")) return true;
  const command = shellCommand(row);
  if (!command) return false;
  // Look at command segments, keeping quoted text together so an argument
  // containing Zack instructions does not count as an invocation.
  const segments = command.matchAll(
    /(?:'[^']*'|"(?:\\.|[^"\\])*"|\\.|[^;&|\n'"\\])+/gu,
  );
  for (const [segment] of segments) {
    const invocation =
      /^\s*(?:env\s+)?(?:\w+=\S+\s+)*(?:[^\s]*\/)?zack\s+(?:(?:--(?:profile|select)(?:=\S+|\s+\S+)|--json|--quiet)\s+)*([a-z][\w-]*)(?=\s|$)/u.exec(
        segment,
      );
    if (
      invocation &&
      !setupCommands.has(invocation[1]) &&
      !/(?:^|\s)(?:--help|-h)(?=\s|$)/u.test(segment)
    )
      return true;
  }
  return false;
}

function content(row: Row) {
  return typeof row.content === "string"
    ? row.content
    : row.content
        ?.filter((part) =>
          ["text", "input_text", "output_text"].includes(part.type ?? ""),
        )
        .map((part) => part.text)
        .join("\n");
}

function classify(row: Row, harness: Harness): TranscriptEvent {
  if (!row || typeof row !== "object") return {};
  const message = row.message ?? row.payload ?? row;
  if (row.type === "event_msg") {
    if (message.type === "patch_apply_end" && message.status !== "failed")
      return { edit: true };
    if (message.type === "collab_waiting_end") return { edit: true };
    return {};
  }
  if (message.type === "function_call" || message.type === "custom_tool_call")
    return { edit: edit(message), usedZack: usedZack(message) };
  const status = message.role ?? row.type;
  if (status === "assistant" || status === "gemini") {
    const tools = [
      ...(message.toolCalls ?? []),
      ...(Array.isArray(message.content)
        ? message.content.filter((part) => part.type === "tool_use")
        : []),
    ];
    return {
      answer: content(message),
      edit: tools.some(edit),
      usedZack: tools.some(usedZack),
    };
  }
  if (status === "user" && !(harness === "claude-code" && row.type !== "user"))
    return { prompt: content(message) };
  return {};
}

const maxScan = 2 * 1024 * 1024;
export async function transcript(
  path: string | undefined,
  harness: Harness,
  offset: number,
) {
  if (!path || !(await stat(path).catch(() => null))?.isFile())
    return { offset, events: [] as TranscriptEvent[] };
  const file = await open(path, "r");
  try {
    const { size } = await file.stat();
    const gemini = harness === "gemini" && path.endsWith(".json");
    if (gemini && size > maxScan) return { offset, events: [] };
    const position = gemini
      ? 0
      : Math.max(size - maxScan, offset <= size ? offset : 0);
    const bytes = Buffer.alloc(size - position);
    const { bytesRead } = await file.read(bytes, 0, bytes.length, position);
    const raw = bytes.subarray(0, bytesRead).toString("utf8");
    if (gemini) {
      const { messages } = JSON.parse(raw) as { messages: Row[] };
      return {
        offset: messages.length,
        events: messages
          .slice(offset <= messages.length ? offset : 0)
          .map((row) => classify(row, harness)),
      };
    }
    const rows = raw.split("\n");
    const trailing = rows.pop() ?? "";
    return {
      offset: position + bytesRead - Buffer.byteLength(trailing),
      events: rows.flatMap((line) => {
        try {
          return [classify(JSON.parse(line), harness)];
        } catch {
          return [];
        }
      }),
    };
  } finally {
    await file.close();
  }
}

const metaScan = 1024 * 1024;
/**
 * Where a Codex session runs, from its transcript's first line
 * (`session_meta`): "exec" for `codex exec`, whose last message is the
 * run's output. The transcript format is not a stable interface, so an
 * unreadable first line counts as unknown.
 */
export async function transcriptSource(path: string | undefined) {
  if (!path || !(await stat(path).catch(() => null))?.isFile()) return;
  const file = await open(path, "r");
  try {
    const bytes = Buffer.alloc(metaScan);
    const { bytesRead } = await file.read(bytes, 0, metaScan, 0);
    const text = bytes.subarray(0, bytesRead).toString("utf8");
    const end = text.indexOf("\n");
    if (end < 0) return;
    const row = JSON.parse(text.slice(0, end)) as Row & {
      payload?: { source?: unknown };
    };
    const source = row.type === "session_meta" ? row.payload?.source : null;
    return typeof source === "string" ? source : undefined;
  } catch {
    return;
  } finally {
    await file.close();
  }
}
