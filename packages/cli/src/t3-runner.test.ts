import { expect, it } from "vitest";
import { runT3Turn } from "./t3-runner.ts";

it.each(["interrupted", "running"])(
  "persists the thread before sending and uses the terminal T3 receipt (%s)",
  async (status) => {
    const calls: string[] = [];
    const abort = new AbortController();
    const reply = await runT3Turn(
      async (name, args) => {
        calls.push(name);
        if (name === "t3_thread_launch") {
          expect(args).not.toHaveProperty("message");
          return { threadId: "thread-1" };
        }
        if (name === "t3_thread_send") {
          expect(calls.at(-2)).toBe("persist:thread-1");
          abort.abort();
          return { runId: "turn-1" };
        }
        expect(args).toMatchObject({ threadId: "thread-1", runId: "turn-1" });
        return {
          runId: "turn-1",
          status:
            name === "t3_thread_interrupt" ? "interrupt_requested" : status,
        };
      },
      {
        ownerLanguage: "en",
        projectId: "project",
        task: 1,
        prompt: "Fixture",
        lease: "lease-1",
      },
      async (thread) => {
        calls.push(`persist:${thread}`);
      },
      abort.signal,
    );
    expect(calls).toContain("t3_thread_interrupt");
    expect(reply).toMatchObject(
      status === "interrupted" ? { stopConfirmed: true } : { unknown: true },
    );
  },
);

it("returns the exact provider turn ID when T3 suspends", async () => {
  const reply = await runT3Turn(
    async (name, args) => {
      if (name === "t3_thread_launch") return { threadId: "thread-1" };
      if (name === "t3_thread_send") return { runId: "provider-turn-1" };
      expect(args).toMatchObject({
        threadId: "thread-1",
        runId: "provider-turn-1",
      });
      return { status: "waiting", runId: "provider-turn-1" };
    },
    {
      ownerLanguage: "en",
      projectId: "project",
      task: 1,
      prompt: "Fixture",
      lease: "lease-1",
    },
    async () => {},
    AbortSignal.timeout(1000),
  );
  expect(reply).toMatchObject({
    externalRef: "thread-1",
    providerRunId: "provider-turn-1",
    result: { outcome: "needs_input" },
  });
});

it.each(["replacement-1", undefined])(
  "uses the waiting turn after a restart on a resumed session (%s)",
  async (waitingRunId) => {
    const reply = await runT3Turn(
      async (name, args) => {
        if (name === "t3_thread_send") {
          expect(args.threadId).toBe("thread-1");
          return { runId: "sent-turn" };
        }
        expect(name).toBe("t3_thread_wait");
        expect(args.runId).toBe("sent-turn");
        return { status: "waiting", runId: waitingRunId };
      },
      {
        ownerLanguage: "en",
        projectId: "project",
        task: 1,
        prompt: "Answer",
        lease: "new-lease",
        previous: "thread-1",
        previousRunId: "old-turn",
      },
      async () => {},
      AbortSignal.timeout(1000),
    );
    expect(reply).toMatchObject(
      waitingRunId ? { providerRunId: waitingRunId } : { unknown: true },
    );
  },
);

it("does not confirm a stop before sending an answer to a legacy session", async () => {
  const reply = await runT3Turn(
    async () => {
      throw new Error("No provider call expected.");
    },
    {
      ownerLanguage: "en",
      projectId: "project",
      task: 1,
      prompt: "Answer",
      lease: "lease-1",
      previous: "legacy-thread",
    },
    async () => {
      throw new Error("No launch authorization.");
    },
    AbortSignal.timeout(1000),
  );
  expect(reply).toMatchObject({ unknown: true });
});

it.each(["matching receipt", "only stale receipts"])(
  "waits for the resumed turn without interrupting it after %s",
  async (scenario) => {
    const calls: string[] = [];
    let waits = 0;
    const reply = await runT3Turn(
      async (name, args) => {
        calls.push(name);
        if (name === "t3_thread_send") return { runId: "resumed-turn" };
        if (name === "t3_thread_wait") {
          expect(args.runId).toBe("resumed-turn");
          if (++waits === 2 && scenario === "matching receipt")
            return { status: "waiting", runId: "resumed-turn" };
        }
        return {
          status: "interrupted",
          threadId: "thread-1",
          runId: "previous-turn",
        };
      },
      {
        ownerLanguage: "en",
        projectId: "project",
        task: 1,
        prompt: "Answer",
        lease: "new-lease",
        previous: "thread-1",
        previousRunId: "previous-turn",
      },
      async () => {},
      AbortSignal.timeout(3000),
    );
    expect(calls).not.toContain("t3_thread_interrupt");
    if (scenario === "matching receipt") {
      expect(waits).toBe(2);
      expect(reply).toMatchObject({
        providerRunId: "resumed-turn",
        result: { outcome: "needs_input" },
      });
    } else {
      expect(waits).toBe(4);
      expect(reply).toMatchObject({ unknown: true });
    }
  },
);
