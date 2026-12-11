import { AsyncLocalStorage } from "node:async_hooks";
import type { ChildProcess } from "node:child_process";

const captures = new AsyncLocalStorage<AbortSignal>();

export function captureSignal() {
  return captures.getStore();
}

/** Interrupt pending work; resource owners unwind their normal finally blocks. */
export async function withCaptureSignals<T>(work: () => Promise<T>) {
  const controller = new AbortController();
  const interrupt = (name: NodeJS.Signals) => {
    // A second signal ends a cleanup that hangs.
    if (controller.signal.aborted) process.exit(name === "SIGINT" ? 130 : 143);
    controller.abort(new Error("Capture interrupted"));
  };
  process.on("SIGINT", interrupt);
  process.on("SIGTERM", interrupt);
  try {
    const result = await captures.run(controller.signal, work);
    controller.signal.throwIfAborted();
    return result;
  } finally {
    process.off("SIGTERM", interrupt);
    process.off("SIGINT", interrupt);
  }
}

export function interruptChild(child: ChildProcess) {
  const signal = captureSignal();
  if (!signal) return;
  const kill = () => child.kill("SIGKILL");
  signal.addEventListener("abort", kill, { once: true });
  child.once("close", () => signal.removeEventListener("abort", kill));
  if (signal.aborted) kill();
}
