import { performance } from "node:perf_hooks";
import variant from "@jitl/quickjs-singlefile-browser-release-sync";
import { transformSync } from "amaro";
import {
  newQuickJSWASMModuleFromVariant,
  type QuickJSDeferredPromise,
  type QuickJSHandle,
} from "quickjs-emscripten-core";
import { OpError } from "../errors.ts";
import {
  type CodeMethod,
  type CodeProvider,
  type CodeResult,
  codeLimits,
  codeTimeout,
} from "./contract.ts";

type Pending = {
  operation: string;
  input: unknown;
  promise: QuickJSDeferredPromise;
};

const engine = newQuickJSWASMModuleFromVariant(variant);

// Script time is this thread's CPU time, in milliseconds. Time the process
// spends waiting for a core on a busy machine is not the program's work and
// must not end it; the wall-clock deadline still bounds the whole run.
function scriptClock() {
  const { user, system } = process.threadCpuUsage();
  return (user + system) / 1000;
}

/** CLI shortcuts an agent carries over into Code Mode, as the call that exists. */
const shortcuts: Record<string, string> = {
  "zack.task.done":
    'zack.task.status({ id: "Z-12", status: "done", note: "<one line of proof>" })',
  "zack.task.start": 'zack.task.status({ id: "Z-12", status: "doing" })',
  "zack.task.todo": 'zack.task.status({ id: "Z-12", status: "todo" })',
  "zack.task.add": 'zack.task.create({ title: "…" })',
  "zack.task.comment": 'zack.comment.add({ id: "Z-12", text: "…" })',
};

/** What a program called that is no operation, and what it can call. */
function unknownOperation(name: string, methods: ReadonlyMap<string, unknown>) {
  const shortcut = shortcuts[name];
  if (shortcut) return `${name} is not an operation. Use ${shortcut}.`;
  const group = name.slice(0, name.lastIndexOf("."));
  const siblings = [...methods.keys()]
    .filter((key) => key.startsWith(`${group}.`))
    .map((key) => key.slice(group.length + 1))
    .filter((key) => !key.includes("."));
  if (!siblings.length) return `${name} is not an operation.`;
  const listed = siblings.slice(0, 30).join(", ");
  return `${name} is not an operation. ${group} has: ${listed}${siblings.length > 30 ? ", …" : ""}.`;
}

export async function executeCode(
  source: string,
  providers: CodeProvider[],
  dryRun = false,
): Promise<CodeResult> {
  const reply: CodeResult = { output: [] };
  const fail = (
    code: NonNullable<CodeResult["error"]>["code"],
    message: string,
    operation?: string,
    mayCommit?: true,
  ) => {
    reply.error ??= { code, message, operation, mayCommit };
    return reply;
  };
  if (Buffer.byteLength(source) > codeLimits.source)
    return fail("limit", "Program exceeds 16 KiB.");

  const methods = new Map<string, CodeMethod>();
  for (const { namespace, methods: entries } of providers) {
    for (const method of entries) {
      const path = [namespace, ...method.name.split(".")];
      if (
        !/^[a-zA-Z_$][\w$]*$/.test(namespace) ||
        path.slice(1).some((part) => !/^[a-zA-Z_$][\w$-]*$/.test(part))
      )
        throw new Error("Invalid code provider method path.");
      const key = path.join(".");
      if (methods.has(key)) throw new Error("Duplicate code provider method.");
      methods.set(key, method);
    }
  }

  const deadline = performance.now() + codeLimits.wall;
  const completed: NonNullable<CodeResult["completed"]> = [];
  const queue: Pending[] = [];
  try {
    // Amaro strips types from source text. QuickJS is the only evaluator.
    let script: string;
    try {
      script = transformSync(`async function program() {\n${source}\n}`, {
        mode: "strip-only",
      }).code;
    } catch {
      return fail("program", "Invalid JavaScript or erasable TypeScript.");
    }
    const wasm = await engine;
    using runtime = wasm.newRuntime();
    runtime.setMemoryLimit(codeLimits.heap);
    runtime.setMaxStackSize(codeLimits.stack);
    let slice = scriptClock();
    let cpu = 0;
    const runGuest = <T>(action: () => T) => {
      slice = scriptClock();
      try {
        return action();
      } finally {
        cpu += scriptClock() - slice;
      }
    };
    runtime.setInterruptHandler(() => {
      if (
        performance.now() < deadline &&
        cpu + scriptClock() - slice < codeLimits.cpu
      )
        return false;
      fail("limit", codeTimeout);
      return true;
    });

    using vm = runtime.newContext();
    using _pendingCalls = {
      [Symbol.dispose]() {
        for (const { promise } of queue) promise.dispose();
      },
    };
    let calls = 0;
    let bytes = 0;
    const decode = (handle: QuickJSHandle, max: number) => {
      if (vm.typeof(handle) !== "string")
        throw new Error("Expected a serialized JSON string.");
      const text = vm.getString(handle);
      const size = Buffer.byteLength(text);
      if (size > max) throw new RangeError();
      return { data: JSON.parse(text), size };
    };
    using bridge = vm.newFunction("call", (name, input) => {
      if (reply.error) return vm.undefined;
      if (++calls > codeLimits.calls) {
        fail("limit", `Program exceeds ${codeLimits.calls} operation calls.`);
        return vm.undefined;
      }
      const operation = vm.getString(name);
      if (!methods.has(operation)) {
        fail("program", unknownOperation(operation, methods));
        return vm.undefined;
      }
      try {
        const { data } = decode(input, codeLimits.input);
        const promise = vm.newPromise();
        queue.push({ operation, input: data, promise });
        return promise.handle.dup();
      } catch {
        fail("limit", "Operation input must fit in 32 KiB of JSON.", operation);
        return vm.undefined;
      }
    });
    using print = vm.newFunction("print", (value) => {
      try {
        if (!reply.error) {
          const { data, size } = decode(value, codeLimits.output - bytes);
          // Count the enclosing array separator, including empty logs.
          bytes += size + 1;
          if (bytes > codeLimits.output) throw new RangeError();
          reply.output.push(data);
        }
      } catch {
        fail("limit", "Program output exceeds 16 KiB of JSON.");
      }
    });
    vm.setProp(vm.global, "__zackCall", bridge);
    vm.setProp(vm.global, "__zackPrint", print);

    // Keep host callbacks and the original JSON functions in a closure the
    // program cannot access. Compile the program separately from that closure.
    const setup = runGuest(() =>
      vm.evalCode(
        `
        (() => {
          "use strict";
          const call = globalThis.__zackCall;
          const print = globalThis.__zackPrint;
          delete globalThis.__zackCall;
          delete globalThis.__zackPrint;
          const parse = JSON.parse, stringify = JSON.stringify;
          const root = Object.create(null);
          for (const name of ${JSON.stringify([...methods.keys()])}) {
            const path = name.split(".");
            const leaf = path.pop();
            let node = root;
            for (const key of path) node = node[key] ??= Object.create(null);
            node[leaf] = async (input = {}) =>
              parse(await call(name, stringify(input)));
          }
          // A name that is no operation still reaches the host, which says
          // which call exists instead of a bare "is not a function".
          const plain = new Set(["then", "toJSON", "toString", "valueOf", "constructor"]);
          function freeze(node, path) {
            for (const [key, value] of Object.entries(node)) {
              if (typeof value === "object") node[key] = freeze(value, path + "." + key);
            }
            return new Proxy(Object.freeze(node), {
              get(target, key) {
                if (typeof key !== "string" || key in target || plain.has(key))
                  return target[key];
                const name = path + "." + key;
                return async () => {
                  call(name, "{}");
                  throw new TypeError(name + " is not an operation.");
                };
              },
            });
          }
          for (const [key, provider] of Object.entries(root))
            Object.defineProperty(globalThis, key, { value: freeze(provider, key) });
          const log = (...values) => print(stringify(values));
          Object.defineProperty(globalThis, "console", {
            value: Object.freeze({ log }),
          });
          delete globalThis.Date;
          delete globalThis.performance;
          delete globalThis.Atomics;
          delete globalThis.SharedArrayBuffer;
          delete Math.random;
          return async program => stringify((await program()) ?? null);
        })()
      `,
        "sdk.js",
        { type: "global" },
      ),
    );
    if (setup.error) {
      setup.error.dispose();
      return fail("program", "Sandbox initialization failed.");
    }
    using serialize = setup.value;
    const program = runGuest(() =>
      vm.evalCode(`"use strict"; (${script}\n)`, "program.js", {
        type: "global",
      }),
    );
    if (program.error) {
      program.error.dispose();
      return fail("program", "Program could not be compiled.");
    }
    using fn = program.value;
    const evaluation = runGuest(() =>
      vm.callFunction(serialize, vm.undefined, fn),
    );
    if (evaluation.error) {
      evaluation.error.dispose();
      return fail("program", "Program could not start.");
    }
    using result = evaluation.value;
    while (!reply.error) {
      if (performance.now() >= deadline || cpu >= codeLimits.cpu)
        return fail("limit", codeTimeout);
      const jobs = runGuest(() => runtime.executePendingJobs());
      if (jobs.error) {
        jobs.error.dispose();
        return fail("program", "A promise continuation failed.");
      }
      if (reply.error) return reply;
      if (performance.now() >= deadline || cpu >= codeLimits.cpu)
        return fail("limit", codeTimeout);
      const state = vm.getPromiseState(result);
      if (state.type === "rejected") {
        state.error.dispose();
        return fail("program", "Program threw or ran out of sandbox memory.");
      }
      if (state.type === "fulfilled") {
        using value = state.value;
        if (queue.length)
          return fail("program", "Await all operation calls before returning.");
        try {
          reply.result = decode(value, codeLimits.output - bytes).data;
          return reply;
        } catch {
          return fail("limit", "Program result exceeds 16 KiB of JSON.");
        }
      }
      const pending = queue.shift();
      if (!pending)
        return fail(
          "program",
          "Program is waiting without an operation to run.",
        );
      using promise = pending.promise;
      const { operation, input } = pending;
      const method = methods.get(operation);
      if (!method) return fail("program", "Unknown operation.");
      if (dryRun && method.kind !== "read") {
        reply.nextWrite = { operation, input };
        return reply;
      }

      let timer: ReturnType<typeof setTimeout> | undefined;
      const timeout = Symbol();
      const controller = new AbortController();
      try {
        let writeStarted = false;
        const flight = method.invoke(input, {
          signal: controller.signal,
          expiresAt: deadline,
          onWriteStart: () => {
            writeStarted = true;
          },
        });
        const outcome = await Promise.race([
          flight,
          new Promise<typeof timeout>((resolve) => {
            timer = setTimeout(
              () => {
                resolve(timeout);
                controller.abort();
              },
              Math.max(0, deadline - performance.now()),
            );
          }),
        ]);
        if (outcome === timeout)
          return fail(
            "unsettled",
            "An operation exceeded the program deadline. Check Zack before retrying.",
            operation,
            writeStarted ? true : undefined,
          );
        completed.push({ operation, events: outcome.events });
        const payload = JSON.stringify(outcome.data ?? null);
        if (Buffer.byteLength(payload) > codeLimits.reply)
          return fail(
            "limit",
            "Operation response exceeds 512 KiB. Narrow the query.",
            operation,
          );
        using value = vm.newString(payload);
        runGuest(() => promise.resolve(value));
      } catch (error) {
        return error instanceof OpError
          ? fail(error.code, error.message.slice(0, 512), operation)
          : fail("internal", "Operation failed.", operation);
      } finally {
        clearTimeout(timer);
      }
    }
    return reply;
  } catch {
    return fail("internal", "Code sandbox failed.");
  } finally {
    if (reply.error || reply.nextWrite) reply.completed = completed;
  }
}
