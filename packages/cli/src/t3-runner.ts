import { readFile } from "node:fs/promises";
import { setTimeout as sleep } from "node:timers/promises";
import { type Language, t } from "@zack/i18n";
import { blocked, readResult, resultSchema } from "./executor.ts";

export type T3Control = {
  endpoint: string;
  tokenFile: string;
  projectId: string;
};
type Reply = {
  threadId?: string;
  runId?: string;
  status?: string;
  output?: unknown;
};
type T3Call = (
  name: string,
  args: Record<string, unknown>,
  signal: AbortSignal,
) => Promise<Reply>;

// T3's authenticated Streamable HTTP endpoint. Keep OAuth credentials out of argv.
export function t3Client(config: T3Control): T3Call {
  let session: string | null = null;
  let protocol = "2025-11-25";
  let initialized = false;
  let id = 0;
  async function rpc(
    method: string,
    params: object,
    signal: AbortSignal,
    notification = false,
  ) {
    const token = (await readFile(config.tokenFile, "utf8")).trim();
    if (!token) throw new Error("Missing T3 authentication.");
    const response = await fetch(config.endpoint, {
      method: "POST",
      headers: {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
        "mcp-protocol-version": protocol,
        ...(session ? { "mcp-session-id": session } : {}),
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        ...(!notification && { id: ++id }),
        method,
        params,
      }),
      redirect: "error",
      signal,
    });
    if (!response.ok) {
      await response.body?.cancel();
      throw new Error("T3 rejected the control request.");
    }
    session = response.headers.get("mcp-session-id") ?? session;
    if (notification) {
      await response.body?.cancel();
      return;
    }
    if (!response.headers.get("content-type")?.includes("text/event-stream"))
      return response.json();
    const reader = response.body
      ?.pipeThrough(new TextDecoderStream())
      .getReader();
    if (!reader) throw new Error("Missing T3 control reply.");
    try {
      let pending = "";
      while (true) {
        const { done, value } = await reader.read();
        if (done) throw new Error("T3 closed the control stream.");
        pending += value;
        if (pending.length > 200_000)
          throw new Error("T3 control reply exceeded its limit.");
        let end = pending.indexOf("\n");
        while (end !== -1) {
          const line = pending.slice(0, end).trimEnd();
          pending = pending.slice(end + 1);
          if (line.startsWith("data: ")) {
            const event = JSON.parse(line.slice(6));
            if (event.id === id) return event;
          }
          end = pending.indexOf("\n");
        }
      }
    } finally {
      await reader.cancel().catch(() => undefined);
    }
  }
  return async (name, args, signal) => {
    const callSignal = AbortSignal.any([signal, AbortSignal.timeout(12_000)]);
    if (!initialized) {
      const hello = await rpc(
        "initialize",
        {
          protocolVersion: protocol,
          capabilities: {},
          clientInfo: { name: "Zack runner", version: "1" },
        },
        callSignal,
      );
      if (!hello?.result?.protocolVersion)
        throw new Error("T3 initialization failed.");
      protocol = hello.result.protocolVersion;
      await rpc("notifications/initialized", {}, callSignal, true);
      initialized = true;
    }
    const reply = (
      await rpc("tools/call", { name, arguments: args }, callSignal)
    )?.result;
    if (!reply || reply.isError)
      throw new Error("T3 control operation failed.");
    return (
      reply.structuredContent ?? JSON.parse(reply.content?.[0]?.text ?? "{}")
    );
  };
}

const interrupted = ["cancelled", "interrupted"];
const terminal = [...interrupted, "completed", "failed", "rolled_back"];

export async function stopT3Turn(
  call: T3Call,
  input: {
    threadId: string;
    runId?: string;
    lease: string;
    suspended?: boolean;
  },
  signal: AbortSignal,
) {
  const confirm = AbortSignal.any([signal, AbortSignal.timeout(8000)]);
  const { threadId, lease, suspended } = input;
  const stopped = await call(
    "t3_thread_interrupt",
    { threadId, runId: input.runId, clientRequestId: `${lease}:stop` },
    confirm,
  ).catch(() => undefined);
  const runId = input.runId ?? stopped?.runId;
  if (!runId) return false;
  const matches = (reply?: Reply) =>
    reply?.runId === runId &&
    (!reply.threadId || reply.threadId === threadId) &&
    (suspended ? terminal : interrupted).includes(reply.status ?? "");
  if (matches(stopped)) return true;
  return matches(
    await call(
      "t3_thread_wait",
      { threadId, runId, timeoutMs: 4500 },
      confirm,
    ).catch(() => undefined),
  );
}

export async function runT3Turn(
  call: T3Call,
  input: {
    ownerLanguage: Language;
    projectId: string;
    task: number;
    lease: string;
    prompt: string;
    worktree?: string;
    previous?: string;
    previousRunId?: string;
    branch?: string;
  },
  persist: (thread: string) => Promise<void>,
  signal: AbortSignal,
) {
  let threadId = input.previous;
  let runId: string | undefined;
  let sent = false;
  try {
    if (!threadId) {
      const created = await call(
        "t3_thread_launch",
        {
          title: `Zack Z-${input.task}`,
          projectId: input.projectId,
          clientRequestId: `${input.lease}:thread`,
          runtimeMode: "approval-required",
          ...(input.worktree && {
            workspaceStrategy: {
              type: "existing_worktree",
              worktreePath: input.worktree,
            },
          }),
        },
        signal,
      );
      threadId = created.threadId;
      if (!threadId) throw new Error("T3 did not return the thread ID.");
    }
    await persist(threadId);
    signal.throwIfAborted();
    sent = true;
    const turn = await call(
      "t3_thread_send",
      {
        threadId,
        message: input.prompt,
        clientRequestId: input.lease,
        outputSchema: resultSchema,
      },
      signal,
    );
    runId = turn.runId;
    if (!runId) throw new Error("T3 did not return the turn ID.");
    let staleReceipts = 0;
    while (!signal.aborted) {
      const reply = await call(
        "t3_thread_wait",
        { threadId, runId, timeoutMs: 2000, untilOutput: true },
        signal,
      );
      if (reply.threadId && reply.threadId !== threadId) break;
      const ended = terminal.includes(reply.status ?? "");
      if (ended && reply.runId !== runId) {
        signal.throwIfAborted();
        if (++staleReceipts > 3)
          return {
            result: blocked(t(input.ownerLanguage, "runner.t3Unknown")),
            externalRef: threadId,
            unknown: true,
          };
        await sleep(200, undefined, { signal });
        continue;
      }
      staleReceipts = 0;
      // A restarted thread can report a replacement for the originally sent turn.
      runId = reply.runId || runId;
      if (reply.status === "waiting" && !reply.runId)
        return {
          result: blocked(t(input.ownerLanguage, "runner.t3NoId")),
          externalRef: threadId,
          unknown: true,
        };
      if (reply.status === "waiting")
        return {
          result: {
            ...blocked(t(input.ownerLanguage, "runner.t3NeedsInput")),
            outcome: "needs_input" as const,
          },
          externalRef: threadId,
          providerRunId: runId,
        };
      if (reply.status === "completed" && reply.output)
        return {
          result: readResult(reply.output, input.branch),
          externalRef: threadId,
          providerRunId: runId,
        };
      if (ended)
        return {
          result: blocked(t(input.ownerLanguage, "runner.t3NoResult")),
          externalRef: threadId,
          stopConfirmed: interrupted.includes(reply.status ?? ""),
        };
    }
  } catch {
    // A lost send response can still have submitted the turn.
  }
  if (threadId && (sent || input.previous)) {
    if (
      (sent || input.previousRunId) &&
      (await stopT3Turn(
        call,
        {
          threadId,
          runId: sent ? runId : input.previousRunId,
          lease: input.lease,
          suspended: !sent,
        },
        new AbortController().signal,
      ))
    )
      return {
        result: blocked(t(input.ownerLanguage, "runner.t3Stopped")),
        externalRef: threadId,
        stopConfirmed: true,
      };
    return {
      result: blocked(t(input.ownerLanguage, "runner.t3StopUnconfirmed")),
      externalRef: threadId,
      unknown: true,
    };
  }
  return {
    result: blocked(t(input.ownerLanguage, "runner.t3LaunchFailed")),
    externalRef: threadId,
    stopConfirmed: true,
  };
}
