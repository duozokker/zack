import { homedir } from "node:os";
import { join } from "node:path";

export const harnesses = [
  "claude-code",
  "codex",
  "gemini",
  "antigravity",
  "cursor",
] as const;
export type Harness = (typeof harnesses)[number];
export const hookEvents = [
  "session-start",
  "prompt",
  "stop",
  "pre-compact",
  "subagent-start",
  "session-end",
] as const;
export type HookEvent = (typeof hookEvents)[number];

export const claudeHome = () =>
  process.env.CLAUDE_CONFIG_DIR || join(homedir(), ".claude");
export const codexHome = () =>
  process.env.CODEX_HOME || join(homedir(), ".codex");
export const geminiHome = () =>
  join(process.env.GEMINI_CLI_HOME || homedir(), ".gemini");
export const antigravityHome = () => join(homedir(), ".gemini", "config");
export const cursorHome = () => join(homedir(), ".cursor");

const modelHooks = {
  "claude-code": {
    "session-start": "SessionStart",
    prompt: "UserPromptSubmit",
    stop: "Stop",
    "pre-compact": "PreCompact",
    "session-end": "SessionEnd",
    "subagent-start": "SubagentStart",
  },
  codex: {
    "session-start": "SessionStart",
    prompt: "UserPromptSubmit",
    stop: "Stop",
    "subagent-start": "SubagentStart",
  },
  gemini: {
    "session-start": "SessionStart",
    prompt: "BeforeAgent",
    "session-end": "SessionEnd",
    stop: "AfterAgent",
  },
  antigravity: {
    "session-start": "SessionStart",
    prompt: "PreInvocation",
    stop: "Stop",
  },
  cursor: { "session-start": "sessionStart", stop: "stop" },
} satisfies Record<Harness, Partial<Record<HookEvent, string>>>;

export function eventName(harness: Harness, event: HookEvent) {
  return (modelHooks[harness] as Partial<Record<HookEvent, string>>)[event];
}

export function shouldSilence(harness: Harness, cursorVersion?: string) {
  return (
    process.env.ZACK_HOOKS === "off" ||
    (harness === "claude-code" &&
      !!(
        process.env.CURSOR_VERSION ||
        cursorVersion ||
        process.env.CURSOR_AGENT
      ))
  );
}
