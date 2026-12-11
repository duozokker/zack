import { spawnSync } from "node:child_process";
import {
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  stat,
  utimes,
  writeFile,
} from "node:fs/promises";
import { homedir, hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { taskRule } from "@zack/core/rules";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Harness, HookEvent } from "./hook-events.ts";

let home: string;
let run: (
  event: HookEvent,
  harness: Harness,
  input: object,
) => Promise<unknown>;
let fetcher: ReturnType<typeof vi.fn>;
const names = [
  { name: "Flockenwinkel", kind: "project", ref: "flockenwinkel" },
];
const manual =
  "# Zack manual\nListener mode · waking paused\nUse the team's wiki.";
let touches: object[] = [];
let offline = false;
let paused = false;
let writes: unknown[] = [];
let standWhere: string | undefined;
const session = {
  session_id: "fixture-id",
  source: "startup",
  cwd: "/workspace/flockenwinkel",
};

beforeEach(async () => {
  home = await mkdtemp(join(tmpdir(), "zack-hook-test-"));
  vi.stubEnv("HOME", home);
  vi.stubEnv("USERPROFILE", home);
  expect(homedir()).toBe(home);
  vi.stubEnv("XDG_CONFIG_HOME", join(home, ".config"));
  vi.stubEnv("ZACK_URL", undefined);
  vi.stubEnv("ZACK_TOKEN", undefined);
  vi.stubEnv("ZACK_TOKEN_FILE", undefined);
  vi.stubEnv("XDG_STATE_HOME", join(home, "state"));
  vi.stubEnv("ZACK_PROFILE", undefined);
  vi.stubEnv("ZACK_HOOKS", undefined);
  vi.stubEnv("CURSOR_AGENT", undefined);
  vi.stubEnv("CURSOR_VERSION", undefined);
  vi.stubEnv("CLAUDE_CODE_ENTRYPOINT", undefined);
  vi.resetModules();
  touches = [];
  offline = false;
  paused = false;
  writes = [];
  standWhere = undefined;
  const fetchRead = vi.fn(async (url: string, init: RequestInit) => {
    if (offline) throw new Error("offline fixture");
    if (paused) return new Response(null, { status: 403 });
    expect(new Headers(init.headers).get("authorization")).toBe(
      "Bearer fixture-access",
    );
    expect(new Headers(init.headers).get("x-zack-via")).toBe("mcp-readonly");
    const body = JSON.parse(String(init.body));
    const data = url.endsWith("/prime")
      ? {
          manual,
          names: body.names ? names : undefined,
          tasks: [
            {
              num: 12,
              status: "doing",
              stand: { current: true, where: standWhere },
            },
          ],
        }
      : writes;
    return Response.json({ ok: true, data });
  });
  fetcher = fetchRead;
  vi.stubGlobal("fetch", (url: string, init: RequestInit) => {
    if (url.endsWith("/session.touch")) {
      touches.push(JSON.parse(String(init.body)));
      return Promise.resolve(
        Response.json({
          ok: true,
          data: { id: "00000000-0000-4000-8000-000000000001" },
        }),
      );
    }
    return fetchRead(url, init);
  });
  const cache = join(home, ".cache", "zack", "default");
  await mkdir(cache, { recursive: true });
  const config = join(home, ".config", "zack");
  await mkdir(config, { recursive: true });
  await writeFile(
    join(config, "hook-identity-default.json"),
    JSON.stringify({ handle: "takt" }),
  );
  await writeFile(
    join(config, "config.json"),
    JSON.stringify({
      url: "http://127.0.0.1:4396",
      oauth: {
        clientId: "fixture",
        store: "file",
        tokens: {
          accessToken: "fixture-access",
          refreshToken: "fixture-refresh",
          expiresAt: Date.now() + 300_000,
        },
      },
    }),
  );
  const { runHook } = await import("./hook-runtime.ts");
  run = (event, harness, input) =>
    runHook(event, harness, JSON.stringify(input));
}, 30_000);

afterEach(async () => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  await rm(home, { recursive: true, force: true });
});

it("starts from OAuth, refreshes names hourly, caches privately and re-injects after compaction", async () => {
  expect(await run("session-start", "codex", session)).toEqual({
    hookSpecificOutput: {
      hookEventName: "SessionStart",
      additionalContext: manual,
    },
  });
  expect(JSON.parse(fetcher.mock.calls[0][1].body)).toEqual({ names: true });
  expect(
    await run("session-start", "claude-code", {
      ...session,
      source: "compact",
    }),
  ).toEqual({
    hookSpecificOutput: {
      hookEventName: "SessionStart",
      additionalContext: expect.stringContaining("just compacted"),
    },
  });
  expect(touches.at(-1)).not.toHaveProperty("receive");
  expect(touches.at(-1)).toMatchObject({ state: "busy" });
  expect(JSON.parse(fetcher.mock.calls[1][1].body)).toEqual({});
  if (process.platform !== "win32")
    expect(
      (await stat(join(home, ".cache/zack/default/brief.json"))).mode & 0o777,
    ).toBe(0o600);
  offline = true;
  expect(await run("session-start", "cursor", session)).toEqual({
    additional_context: expect.stringMatching(
      /From .*Zack is unreachable now.*# Zack manual/s,
    ),
  });
});

it("uses local names, remembers matches per session and never runs for automated prompts", async () => {
  await run("session-start", "claude-code", session);
  fetcher.mockClear();
  expect(
    await run("prompt", "claude-code", {
      ...session,
      prompt: "<task-notification>Flockenwinkel",
    }),
  ).toBeUndefined();
  expect(
    await run("prompt", "claude-code", {
      ...session,
      prompt: "FLOCKENWINKEL?",
    }),
  ).toMatchObject({
    hookSpecificOutput: {
      additionalContext: expect.stringContaining('"Flockenwinkel"'),
    },
  });
  expect(
    await run("prompt", "claude-code", { ...session, prompt: "Flockenwinkel" }),
  ).toBeUndefined();
  expect(
    await run("prompt", "codex", { ...session, prompt: "Flockenwinkelchen" }),
  ).toMatchObject({
    hookSpecificOutput: {
      additionalContext: expect.stringMatching(/^Zack: check/),
    },
  });
  expect(fetcher).not.toHaveBeenCalled();
});

it("supports Antigravity model invocations and Gemini prompt context", async () => {
  const agy = {
    conversationId: "fixture-agy",
    workspacePaths: ["/workspace"],
    lastUserInput: "Flockenwinkel",
  };
  expect(await run("session-start", "antigravity", agy)).toEqual({
    injectSteps: [{ systemMessage: { systemMessage: manual } }],
  });
  expect(
    await run("prompt", "antigravity", { ...agy, invocationNum: 2 }),
  ).toBeUndefined();
  expect(
    await run("prompt", "antigravity", { ...agy, invocationNum: 0 }),
  ).toMatchObject({
    injectSteps: [
      {
        systemMessage: {
          systemMessage: expect.stringContaining("Flockenwinkel"),
        },
      },
    ],
  });
  expect(
    await run("prompt", "gemini", { ...session, prompt: "Flockenwinkel" }),
  ).toMatchObject({
    hookSpecificOutput: {
      additionalContext: expect.stringContaining("Flockenwinkel"),
    },
  });
});

const editTool = { name: "Write" };
const searchTool = {
  name: "mcp__zack__zack_search",
  input: { query: "CSV" },
};
async function stopWithTools(
  cwd: string,
  id: string,
  ...tools: { name: string; input?: object }[]
) {
  const transcript_path = join(home, `${id}.jsonl`);
  await writeFile(
    transcript_path,
    `${JSON.stringify({
      type: "assistant",
      message: {
        role: "assistant",
        content: tools.map((tool) => ({ type: "tool_use", ...tool })),
      },
    })}\n`,
  );
  return run("stop", "claude-code", {
    ...session,
    session_id: id,
    cwd,
    transcript_path,
  });
}

it("lets an unrelated Claude edit stop after pairing and the automatic brief", async () => {
  const cwd = join(home, "python-exercises");
  await mkdir(cwd);
  const unrelated = { ...session, cwd };
  await run("session-start", "claude-code", unrelated);
  await run("prompt", "claude-code", {
    ...unrelated,
    prompt: "Write a prime number script.",
  });
  fetcher.mockClear();
  expect(
    await stopWithTools(
      cwd,
      "setup",
      {
        name: "Bash",
        input: {
          command: "zack --profile=sample connect && zack doctor && zack login",
        },
      },
      editTool,
    ),
  ).toBeUndefined();
  expect(await stopWithTools(cwd, "unrelated", editTool)).toBeUndefined();
  expect(fetcher).not.toHaveBeenCalled();
});

it.each([
  searchTool,
  {
    name: "Bash",
    input: { command: 'zack --profile sample search "CSV export"' },
  },
])(
  "remembers a folder after a chosen Zack lookup via $name",
  async (lookup) => {
    const cwd = join(home, "export-work");
    const child = join(cwd, "src");
    const sibling = join(home, "export-work-other");
    await Promise.all([mkdir(child, { recursive: true }), mkdir(sibling)]);
    await run("session-start", "claude-code", {
      ...session,
      cwd,
      session_id: "first",
    });
    expect(await stopWithTools(cwd, "first", lookup, editTool)).toMatchObject({
      decision: "block",
    });
    expect(await stopWithTools(cwd, "later", editTool)).toMatchObject({
      decision: "block",
    });
    expect(await stopWithTools(child, "child", editTool)).toMatchObject({
      decision: "block",
    });
    fetcher.mockClear();
    expect(await stopWithTools(sibling, "sibling", editTool)).toBeUndefined();
    expect(fetcher).not.toHaveBeenCalled();
  },
);

it("remembers the Git top level after a read-only session in a subfolder", async () => {
  const root = join(home, "repository");
  const cwd = join(root, "first");
  const sibling = join(root, "second");
  await Promise.all([
    mkdir(cwd, { recursive: true }),
    mkdir(sibling, { recursive: true }),
  ]);
  const init = spawnSync("git", ["init", "--quiet"], { cwd: root });
  expect(init.status).toBe(0);
  expect(await stopWithTools(cwd, "first", searchTool)).toBeUndefined();
  expect(await stopWithTools(root, "root", editTool)).toMatchObject({
    decision: "block",
  });
  expect(await stopWithTools(sibling, "sibling", editTool)).toMatchObject({
    decision: "block",
  });
});

it("expires a remembered folder after 90 days without a Zack call there", async () => {
  const cwd = join(home, "export-work");
  await mkdir(cwd);
  await stopWithTools(cwd, "first", searchTool);
  const dir = join(home, ".cache", "zack", "default", "workspaces");
  const [file] = await readdir(dir);
  const marker = join(dir, file);
  const day = 24 * 60 * 60_000;
  const beforeExpiry = new Date(Date.now() - 89 * day);
  await utimes(marker, beforeExpiry, beforeExpiry);
  expect(await stopWithTools(cwd, "first", searchTool)).toBeUndefined();
  expect(await stopWithTools(cwd, "before-expiry", editTool)).toMatchObject({
    decision: "block",
  });
  expect((await stat(marker)).mtimeMs).toBe(beforeExpiry.getTime());
  const expired = new Date(Date.now() - 91 * day);
  await utimes(marker, expired, expired);
  expect(await stopWithTools(cwd, "after-expiry", editTool)).toBeUndefined();
});

it("keeps at most 200 recent folders and prunes expired markers", async () => {
  const dir = join(home, ".cache", "zack", "default", "workspaces");
  const cwd = join(home, "new-work");
  await Promise.all([mkdir(dir, { recursive: true }), mkdir(cwd)]);
  const day = 24 * 60 * 60_000;
  const recent = new Date(Date.now() - day);
  const expired = new Date(Date.now() - 91 * day);
  const markers = Array.from({ length: 201 }, (_, i) =>
    i.toString(16).padStart(64, "0"),
  );
  await Promise.all(
    markers.map(async (name, i) => {
      const path = join(dir, name);
      await writeFile(path, "null");
      const at = i === 0 ? expired : recent;
      await utimes(path, at, at);
    }),
  );
  await stopWithTools(cwd, "new-work", searchTool);
  const kept = await readdir(dir);
  expect(kept).toHaveLength(200);
  expect(kept).not.toContain(markers[0]);
  expect(await stopWithTools(cwd, "later", editTool)).toMatchObject({
    decision: "block",
  });
});

it("never learns the home directory or the filesystem root", async () => {
  const cwd = join(home, "unrelated");
  await mkdir(cwd);
  await stopWithTools(home, "home", searchTool);
  await stopWithTools("/", "root", searchTool);
  expect(await stopWithTools(cwd, "unrelated", editTool)).toBeUndefined();
});

it("checks an edit below the path in the current task's Stand", async () => {
  standWhere = "/workspace/export";
  await run("session-start", "claude-code", session);
  expect(
    await stopWithTools("/workspace/export-notes", "sibling", editTool),
  ).toBeUndefined();
  expect(
    await stopWithTools("/workspace/export/subfolder", "child", editTool),
  ).toMatchObject({
    decision: "block",
  });
});

it("blocks once after a Claude edit and honors the edits-only folder opt-out", async () => {
  const transcript_path = join(home, "claude.jsonl");
  await writeFile(
    transcript_path,
    `${JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", name: "Edit" }] } })}\n`,
  );
  await run("session-start", "claude-code", session);
  const blocked = (await run("stop", "claude-code", {
    ...session,
    transcript_path,
    stop_hook_active: false,
  })) as { reason?: string };
  expect(blocked).toMatchObject({
    decision: "block",
    reason: expect.stringMatching(
      /^Zack checkpoint:.*needs no task of its own\. If you record something, say so in one line; if nothing belongs there, stop without a reply\.$/,
    ),
  });
  // The same words as the manual and the standing block.
  expect(blocked.reason).toContain(taskRule);
  const calls = fetcher.mock.calls.length;
  expect(fetcher.mock.calls.at(-1)?.[0]).toMatch(/history/);
  expect(JSON.parse(fetcher.mock.calls.at(-1)?.[1].body)).toMatchObject({
    actor: "takt",
    limit: 1,
  });
  expect(
    await run("stop", "claude-code", {
      ...session,
      transcript_path,
      stop_hook_active: true,
      last_assistant_message: "",
    }),
  ).toBeUndefined();
  expect(
    await run("stop", "claude-code", {
      ...session,
      session_id: "new-session",
      transcript_path,
    }),
  ).toBeUndefined();
  expect(fetcher).toHaveBeenCalledTimes(calls);
});

it("checks Codex apply_patch events, skips if history shows a write and fails open offline", async () => {
  const transcript_path = join(home, "codex.jsonl");
  await writeFile(
    transcript_path,
    '{"type":"event_msg","payload":{"type":"patch_apply_end","status":"completed"}}\n',
  );
  await run("session-start", "codex", session);
  writes = [{ op: "task.stand" }];
  expect(
    await run("stop", "codex", { ...session, transcript_path }),
  ).toBeUndefined();
  expect(fetcher.mock.calls.at(-1)?.[0]).toMatch(/history/);
  offline = true;
  expect(
    await run("stop", "codex", {
      ...session,
      session_id: "new-session",
      transcript_path,
    }),
  ).toBeUndefined();
  expect(
    await run("session-start", "codex", { session_id: "offline" }),
  ).toMatchObject({
    hookSpecificOutput: {
      additionalContext: expect.stringContaining("unreachable"),
    },
  });
});

it("injects subagent and compaction guidance, and silences opted-out or paused connections", async () => {
  await run("session-start", "codex", session);
  expect(
    await run("subagent-start", "claude-code", {
      ...session,
      agent_id: "child",
      agent_type: "Explore",
    }),
  ).toMatchObject({
    hookSpecificOutput: {
      hookEventName: "SubagentStart",
      additionalContext: expect.stringContaining("@takt with Z-12"),
    },
  });
  expect(
    await run("pre-compact", "claude-code", { ...session, trigger: "auto" }),
  ).toMatch(/not yet in Zack/);
  vi.stubEnv("CURSOR_AGENT", "1");
  expect(
    await run("prompt", "claude-code", { ...session, prompt: "Flockenwinkel" }),
  ).toBeUndefined();
  vi.stubEnv("ZACK_HOOKS", "off");
  expect(await run("session-start", "codex", session)).toBeUndefined();
  vi.stubEnv("ZACK_HOOKS", undefined);
  paused = true;
  expect(await run("session-start", "codex", session)).toBeUndefined();
  expect(
    await run("prompt", "codex", { ...session, prompt: "Flockenwinkel" }),
  ).toBeUndefined();
});

it("continues Antigravity and Gemini checkpoints and observes Cursor edits without a transcript", async () => {
  const agy = {
    conversationId: "agy-edit",
    cwd: "/workspace",
    lastUserInput: "From now on use PDF.",
    invocationNum: 0,
  };
  await run("session-start", "antigravity", agy);
  await run("prompt", "antigravity", agy);
  expect(
    await run("stop", "antigravity", {
      ...agy,
      terminationReason: "NO_TOOL_CALL",
    }),
  ).toMatchObject({ decision: "continue" });
  expect(
    await run("stop", "antigravity", { ...agy, continuationActive: true }),
  ).toBeUndefined();
  const gemini = { ...session, prompt: "Please remember the new deadline." };
  await run("prompt", "gemini", gemini);
  expect(
    await run("stop", "gemini", { ...gemini, stop_hook_active: false }),
  ).toMatchObject({ decision: "deny" });
  const cursor = {
    conversation_id: "cursor-edit",
    workspace_roots: [session.cwd],
  };
  expect(
    await run("stop", "cursor", {
      ...cursor,
      hook_event_name: "afterFileEdit",
      file_path: "/workspace/sample.txt",
    }),
  ).toBeUndefined();
  expect(
    await run("stop", "cursor", {
      ...cursor,
      hook_event_name: "stop",
      status: "completed",
      loop_count: 0,
    }),
  ).toMatchObject({
    followup_message: expect.stringContaining("edited files"),
  });
  expect(
    await run("stop", "cursor", {
      ...cursor,
      hook_event_name: "stop",
      status: "completed",
      loop_count: 1,
    }),
  ).toBeUndefined();
});

it("is silent when offline before ever caching a session manual", async () => {
  offline = true;
  expect(await run("session-start", "claude-code", session)).toBeUndefined();
});

it("uses the dated cache for expired access without exchanging a refresh token", async () => {
  await run("session-start", "codex", session);
  const path = join(home, ".config/zack/config.json");
  const config = JSON.parse(await readFile(path, "utf8"));
  config.oauth.tokens.expiresAt = Date.now() - 1;
  await writeFile(path, JSON.stringify(config));
  fetcher.mockClear();
  expect(await run("session-start", "codex", session)).toMatchObject({
    hookSpecificOutput: { additionalContext: expect.stringContaining(manual) },
  });
  await run("prompt", "codex", {
    ...session,
    prompt: "Please remember the new deadline.",
  });
  expect(await run("stop", "codex", session)).toBeUndefined();
  expect(fetcher).not.toHaveBeenCalled();

  fetcher.mockResolvedValueOnce(
    Response.json({
      access_token: "next-access",
      refresh_token: "next-refresh",
    }),
  );
  const { getCredentials } = await import("./client.ts");
  const timeout = vi.spyOn(AbortSignal, "timeout");
  try {
    expect(await getCredentials()).toMatchObject({ token: "next-access" });
    expect(fetcher.mock.calls[0][0]).toContain("/oauth2/token");
    expect(timeout).toHaveBeenCalledWith(60_000);
  } finally {
    timeout.mockRestore();
  }
});

it("ignores Codex injected transcript rows and ordinary German turns as checkpoint signals", async () => {
  await run("session-start", "codex", session);
  const path = join(home, "rollout.jsonl");
  await writeFile(
    path,
    [
      "# AGENTS.md instructions\n<INSTRUCTIONS>\nRemember that Flockenwinkel uses Zack.",
      "<environment_context><cwd>~/src/flockenwinkel-export</cwd></environment_context>",
      "<hook_prompt>Zack checkpoint: remember that Flockenwinkel uses Zack.</hook_prompt>",
    ]
      .map((text) =>
        JSON.stringify({
          type: "response_item",
          payload: {
            type: "message",
            role: "user",
            content: [{ type: "input_text", text }],
          },
        }),
      )
      .join("\n") + "\n",
  );
  fetcher.mockClear();
  await run("prompt", "codex", { ...session, prompt: "geht immer noch nicht" });
  expect(
    await run("stop", "codex", { ...session, transcript_path: path }),
  ).toBeUndefined();
  expect(fetcher).not.toHaveBeenCalled();
  await run("prompt", "codex", {
    ...session,
    prompt: "Bitte immer als PDF senden.",
  });
  expect(
    await run("stop", "codex", { ...session, transcript_path: path }),
  ).toMatchObject({ decision: "block" });
});

it("keeps the answer last in claude -p and codex exec, and goes quiet only when nothing was written", async () => {
  const edit = `${JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", name: "Edit" }] } })}\n`;
  const claude = join(home, "claude.jsonl");
  await writeFile(claude, edit);
  const headless =
    /This run's output is your last message: end with your answer to the person again, complete and unchanged, at most one line on what you recorded before it\.$/;
  vi.stubEnv("CLAUDE_CODE_ENTRYPOINT", "sdk-cli");
  await run("session-start", "claude-code", session);
  expect(
    await run("stop", "claude-code", { ...session, transcript_path: claude }),
  ).toMatchObject({
    decision: "block",
    reason: expect.stringMatching(headless),
  });
  // The repeated answer is no "nothing": the history decides.
  writes = [{ op: "doc.remember" }];
  fetcher.mockClear();
  await run("stop", "claude-code", {
    ...session,
    transcript_path: claude,
    stop_hook_active: true,
    last_assistant_message: "Betreff: Musterkarten als PDF …",
  });
  expect(fetcher.mock.calls.at(-1)?.[0]).toMatch(/history/);
  writes = [];
  expect(
    await run("stop", "claude-code", {
      ...session,
      session_id: "after-a-write",
      transcript_path: claude,
    }),
  ).toMatchObject({ decision: "block" });

  // An interactive Claude Code session keeps the short reply.
  vi.stubEnv("CLAUDE_CODE_ENTRYPOINT", "cli");
  expect(
    await run("stop", "claude-code", {
      ...session,
      session_id: "at-the-keyboard",
      transcript_path: claude,
    }),
  ).toMatchObject({
    reason: expect.stringMatching(/stop without a reply\.$/),
  });

  const rollout = (source: string) =>
    `${[
      { type: "session_meta", payload: { id: "fixture", source } },
      { type: "event_msg", payload: { type: "patch_apply_end" } },
    ]
      .map((row) => JSON.stringify(row))
      .join("\n")}\n`;
  const exec = join(home, "exec.jsonl");
  const tui = join(home, "tui.jsonl");
  await writeFile(exec, rollout("exec"));
  await writeFile(tui, rollout("cli"));
  expect(
    await run("stop", "codex", {
      ...session,
      session_id: "codex-exec",
      transcript_path: exec,
    }),
  ).toMatchObject({ reason: expect.stringMatching(headless) });
  expect(
    await run("stop", "codex", {
      ...session,
      session_id: "codex-tui",
      transcript_path: tui,
    }),
  ).toMatchObject({
    reason: expect.stringMatching(/stop without a reply\.$/),
  });
});

it("uses both documented Cursor markers to silence Claude hooks and recovers after cache deletion", async () => {
  vi.stubEnv("CURSOR_VERSION", "1.7.2");
  expect(await run("session-start", "claude-code", session)).toBeUndefined();
  vi.stubEnv("CURSOR_VERSION", undefined);
  const cursor = {
    ...session,
    cursor_version: "1.7.2",
    hook_event_name: "PreToolUse",
    tool_name: "AskUserQuestion",
  };
  expect(await run("session-start", "claude-code", cursor)).toBeUndefined();
  const { reportHook } = await import("./hooks.ts");
  expect(await reportHook("claude", JSON.stringify(cursor))).toBeUndefined();
  expect(fetcher).not.toHaveBeenCalled();
  await rm(join(home, ".cache"), { recursive: true });
  expect(await run("session-start", "claude-code", session)).toMatchObject({
    hookSpecificOutput: { additionalContext: manual },
  });
});

it.each(["dead owner", "old empty lock"])(
  "recovers refresh after a %s",
  async (kind) => {
    const path = join(home, ".config/zack/config.json");
    const config = JSON.parse(await readFile(path, "utf8"));
    config.oauth.tokens.expiresAt = Date.now() - 1;
    await writeFile(path, JSON.stringify(config));
    const lock = `${path}.lock`;
    await mkdir(lock);
    if (kind === "dead owner") {
      const child = spawnSync(process.execPath, ["-e", ""]);
      expect(child.status).toBe(0);
      await writeFile(
        join(lock, "owner-5a12.json"),
        JSON.stringify({ pid: child.pid, host: hostname() }),
      );
    } else {
      const stale = new Date(Date.now() - 121_000);
      await utimes(lock, stale, stale);
    }
    fetcher.mockResolvedValueOnce(
      Response.json({
        access_token: "next-access",
        refresh_token: "next-refresh",
      }),
    );
    const { getCredentials } = await import("./client.ts");
    expect(await getCredentials()).toMatchObject({ token: "next-access" });
    expect(fetcher).toHaveBeenCalledTimes(1);
    await expect(stat(lock)).rejects.toMatchObject({ code: "ENOENT" });
  },
);

it("reports the harness session and its T3 thread on start, prompt and stop", async () => {
  vi.stubEnv("T3CODE_THREAD_ID", "outer-thread");
  await run("session-start", "codex", session);
  await run("prompt", "codex", { ...session, prompt: "Check the project" });
  await run("stop", "codex", session);
  expect(touches).toEqual(
    ["idle", "busy", "idle"].map((state, index) => ({
      harness: "codex",
      session: session.session_id,
      machine: hostname(),
      thread: "outer-thread",
      state,
      ...(state !== "busy" ? { receive: index === 0 ? "start" : "stop" } : {}),
      ...(index === 0 ? { lifecycle: "new" } : {}),
    })),
  );
});

it("keeps the same recorded answer out of shell, JSON, hook and managed continuation output", async () => {
  const { waitPointers, wakeMessage, managedResumePrompt } = await import(
    "./session-wake.ts"
  );
  const answer = "private-fixture-answer\nsecond line";
  const update = {
    message: answer,
    cursor: 7,
    kind: "outcome",
    request: "fixture-request",
    sender: "fixture-sender",
  };
  const id = crypto.randomUUID();
  const originalFetch = fetch;
  vi.stubGlobal("fetch", (url: string, init: RequestInit) =>
    url.endsWith("/session.touch")
      ? Promise.resolve(
          Response.json({
            ok: true,
            data: { id, batch: { id, events: [update] } },
          }),
        )
      : originalFetch(url, init),
  );
  const hook = await run("stop", "claude-code", session);
  for (const output of [
    wakeMessage([update]),
    JSON.stringify(waitPointers([update])),
    JSON.stringify(hook),
    managedResumePrompt({ answer, signal: update }),
  ]) {
    expect(output).toContain(update.request);
    expect(output).not.toContain("private-fixture-answer");
  }
});

it.each([true, false])(
  "prints a Codex brief inside five seconds when both reads stall (cached %s)",
  async (cached) => {
    if (cached) await run("session-start", "codex", session);
    vi.stubGlobal("fetch", (_url: string, { signal }: RequestInit) =>
      delay(10000, null, { signal: signal! }),
    );
    const started = Date.now();
    expect(await run("session-start", "codex", session)).toMatchObject({
      hookSpecificOutput: {
        additionalContext: expect.stringContaining(
          cached ? manual : "Zack is unreachable",
        ),
      },
    });
    expect(Date.now() - started).toBeLessThan(5000);
  },
  10000,
);
