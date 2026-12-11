import { performance } from "node:perf_hooks";
import { QuickJSRuntime } from "quickjs-emscripten-core";
import { expect, it, vi } from "vitest";
import { OpError } from "../errors.ts";
import { type CodeMethod, type CodeProvider, codeLimits } from "./contract.ts";
import { executeCode } from "./sandbox.ts";

function provider(...methods: CodeMethod[]): CodeProvider {
  return { namespace: "zack", methods };
}

it.each([
  [
    "file system",
    `return [typeof require, typeof readFile, typeof std, typeof os]`,
    ["undefined", "undefined", "undefined", "undefined"],
  ],
  [
    "network",
    `return [typeof fetch, typeof WebSocket, typeof XMLHttpRequest]`,
    ["undefined", "undefined", "undefined"],
  ],
  [
    "environment",
    `return [typeof process, typeof env, typeof Bun, typeof Deno]`,
    ["undefined", "undefined", "undefined", "undefined"],
  ],
  [
    "host globals",
    `return [typeof Buffer, typeof WebAssembly, typeof Worker, typeof Date, typeof Temporal, typeof performance, typeof setTimeout]`,
    [
      "undefined",
      "undefined",
      "undefined",
      "undefined",
      "undefined",
      "undefined",
      "undefined",
    ],
  ],
])("excludes %s", async (_, source, missing) => {
  expect(await executeCode(source, [])).toEqual({
    output: [],
    result: missing,
  });
});

it("calls registered hyphenated methods with bracket notation", async () => {
  const report = await executeCode(
    'return await zack.agent["action-policy"]()',
    [
      provider({
        name: "agent.action-policy",
        kind: "read",
        invoke: async () => ({ data: "ok" }),
      }),
    ],
  );
  expect(report.result).toBe("ok");
});

it("has no module loader for path or network imports", async () => {
  for (const specifier of ["node:fs", "https://example.invalid/module.js"]) {
    const source = `return await import(${JSON.stringify(specifier)})`;
    expect((await executeCode(source, [])).error?.code).toBe("program");
  }
});

it("keeps guest prototypes separate between executions", async () => {
  expect(
    (
      await executeCode(
        `Object.prototype.zackProbe = true; return ({}).zackProbe;`,
        [],
      )
    ).result,
  ).toBe(true);
  expect(Object.hasOwn(Object.prototype, "zackProbe")).toBe(false);
  expect(
    (
      await executeCode(
        `return Object.hasOwn(Object.prototype, "zackProbe")`,
        [],
      )
    ).result,
  ).toBe(false);
});

it.each([
  ["infinite loop", "while (true) {}", "limit"],
  ["infinite microtasks", "while (true) await Promise.resolve();", "limit"],
  [
    "memory growth",
    "return new ArrayBuffer(16 * 1024 * 1024).byteLength;",
    "program",
  ],
  ["huge output", "console.log('x'.repeat(20000)); return 'hidden';", "limit"],
  ["huge result", "return 'x'.repeat(20000);", "limit"],
])("stops %s", async (_, source, reason) => {
  const report = await executeCode(source, []);
  expect(report.error?.code).toBe(reason);
  expect(report.result).toBeUndefined();
});

it("limits calls before dispatching a flood", async () => {
  const invoke = vi.fn(async () => ({ data: 1 }));
  const report = await executeCode(
    `await Promise.all(Array.from({ length: ${codeLimits.calls + 1} }, () => zack.read()));`,
    [provider({ name: "read", kind: "read", invoke })],
  );
  expect(report.error?.code).toBe("limit");
  expect(invoke).not.toHaveBeenCalled();
});

it("keeps the first guard error and prior write receipts even with a catch block", async () => {
  const write = vi.fn(async () => ({ data: 1, events: ["event-1"] }));
  const guard = vi.fn(async () => {
    throw new OpError("forbidden", "Denied by policy.");
  });
  const report = await executeCode(
    `await zack.write(); try { await zack.guard(); } catch {} await zack.write(); return "success";`,
    [
      provider(
        { name: "write", kind: "write", invoke: write },
        { name: "guard", kind: "write", invoke: guard },
      ),
    ],
  );
  expect(report).toMatchObject({
    completed: [{ operation: "zack.write", events: ["event-1"] }],
    error: { code: "forbidden", operation: "zack.guard" },
  });
  expect(write).toHaveBeenCalledTimes(1);
  expect(report.result).toBeUndefined();
});

it("previews the first write after real reads without inventing write results", async () => {
  const invoke = vi.fn(async () => ({ data: 2 }));
  const result = await executeCode(
    "const count = await zack.read(); await zack.write({ count });",
    [
      provider(
        { name: "read", kind: "read", invoke: async () => ({ data: 1 }) },
        { name: "write", kind: "write", invoke },
      ),
    ],
    true,
  );
  expect(result.nextWrite).toEqual({
    operation: "zack.write",
    input: { count: 1 },
  });
  expect(invoke).not.toHaveBeenCalled();
  expect(result.result).toBeUndefined();
});

it("dispatches a registered hyphenated operation through bracket notation", async () => {
  const report = await executeCode(
    'return await zack.worker["set-default"]();',
    [
      provider({
        name: "worker.set-default",
        kind: "write",
        invoke: async () => ({ data: "saved" }),
      }),
    ],
  );
  expect(report.result).toBe("saved");
});

it("combines a second registered namespace with Zack from TypeScript", async () => {
  const first = provider({
    name: "read",
    kind: "read",
    invoke: async () => ({ data: 2 }),
  });
  const second: CodeProvider = {
    namespace: "example",
    methods: [
      {
        name: "math.double",
        kind: "read",
        invoke: async (input) => ({ data: Number(input) * 2 }),
      },
    ],
  };
  const report = await executeCode(
    "const count: number = await zack.read(); return await example.math.double(count);",
    [first, second],
  );
  expect(report).toEqual({ output: [], result: 4 });
});

it.each([
  ["result", "await Promise.resolve(); return 1;"],
  ["write", "await Promise.resolve(); await zack.write();"],
])(
  "checks the CPU budget after guest jobs before accepting a %s",
  async (_, source) => {
    const write = vi.fn(async () => ({ data: 1 }));
    const jobs = QuickJSRuntime.prototype.executePendingJobs;
    // Script time is the thread's CPU time, reported in microseconds.
    let now = 0;
    const clock = vi
      .spyOn(process, "threadCpuUsage")
      .mockImplementation(() => ({ user: now * 1000, system: 0 }));
    const continuation = vi
      .spyOn(QuickJSRuntime.prototype, "executePendingJobs")
      .mockImplementation(function (this: QuickJSRuntime, maxJobs) {
        const result = jobs.call(this, maxJobs);
        // Simulate crossing the budget inside one job, after its final engine interrupt check.
        now += codeLimits.cpu + 1;
        return result;
      });
    try {
      const report = await executeCode(source, [
        provider({ name: "write", kind: "write", invoke: write }),
      ]);
      expect(report.error?.code).toBe("limit");
      expect(report.result).toBeUndefined();
      expect(write).not.toHaveBeenCalled();
    } finally {
      continuation.mockRestore();
      clock.mockRestore();
    }
  },
);

it("does not count time spent waiting for a core as script time", async () => {
  // A busy machine stretches wall-clock time inside every slice of the
  // program; only the thread's CPU time may end it.
  let now = 0;
  const wall = vi.spyOn(performance, "now").mockImplementation(() => {
    now += codeLimits.cpu;
    return now % (codeLimits.wall / 2);
  });
  try {
    const report = await executeCode("await zack.read(); return 1;", [
      provider({
        name: "read",
        kind: "read",
        invoke: async () => ({ data: 1 }),
      }),
    ]);
    expect(report).toEqual({ output: [], result: 1 });
  } finally {
    wall.mockRestore();
  }
});

it("names the call that exists when a program calls one that does not", async () => {
  const status = vi.fn(async () => ({ data: "closed" }));
  const methods = [
    { name: "task.status", kind: "write" as const, invoke: status },
    {
      name: "task.claim",
      kind: "write" as const,
      invoke: async () => ({ data: null }),
    },
  ];
  const done = await executeCode(
    'return await zack.task.done({ id: "Z-1", note: "test passes" })',
    [provider(...methods)],
  );
  expect(done.error).toMatchObject({
    code: "program",
    message:
      'zack.task.done is not an operation. Use zack.task.status({ id: "Z-12", status: "done", note: "<one line of proof>" }).',
  });
  expect(status).not.toHaveBeenCalled();
  const other = await executeCode("return await zack.task.closeAll()", [
    provider(...methods),
  ]);
  expect(other.error?.message).toBe(
    "zack.task.closeAll is not an operation. zack.task has: status, claim.",
  );
  // Reading a registered name, or serializing the namespace, is unchanged.
  expect(
    (
      await executeCode(
        "return [typeof zack.task.status, JSON.stringify(zack.task)]",
        [provider(...methods)],
      )
    ).result,
  ).toEqual(["function", "{}"]);
});
