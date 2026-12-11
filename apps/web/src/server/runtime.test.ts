import { afterEach, describe, expect, it, vi } from "vitest";

const seed = vi.hoisted(() => ({
  run: (): Promise<unknown> => Promise.resolve(),
}));
vi.mock("@zack/core", () => {
  // Any query the start-up timers run finds nothing.
  const rows: unknown = new Proxy(() => rows, {
    get: (_, key) =>
      key === "then"
        ? (resolve: (value: unknown[]) => void) => resolve([])
        : rows,
    apply: () => rows,
  });
  return {
    callOp: vi.fn(),
    createDb: () => ({
      db: rows,
      migrate: async () => undefined,
      close: async () => undefined,
    }),
    EventBus: class {
      subscribe() {
        return () => undefined;
      }
    },
    ensureAgentPage: vi.fn(),
    meetingTick: async () => undefined,
    registerMailer: vi.fn(),
    resumeSources: async () => undefined,
    schema: { actor: {} },
    sendWorkNotices: async () => undefined,
    settleStale: async () => undefined,
    writeTransaction: () => seed.run(),
  };
});
vi.mock("./mail.server", () => ({ webMailer: () => undefined }));
vi.mock("./runner-delivery.server", () => ({ workNotifier: vi.fn() }));
vi.mock("./slack/config", () => ({ slackConfig: () => undefined }));
vi.mock("./slack/worker", () => ({ scanSlack: vi.fn() }));
vi.stubEnv("DATABASE_URL", "postgres://test.invalid/zack");
vi.stubEnv("ZACK_MIGRATIONS_DIR", "/nonexistent");

const { getRuntime } = await import("./runtime.server");

afterEach(async () => {
  await (await getRuntime()).close();
});

describe("start-up", () => {
  it("is ready only once the page for agents exists", async () => {
    let finish = () => {};
    seed.run = () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      });
    let ready = false;
    const runtime = getRuntime().then((value) => {
      ready = true;
      return value;
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(ready).toBe(false);
    finish();
    await runtime;
    expect(ready).toBe(true);
  });

  it("still starts when the page cannot be created", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    seed.run = () => Promise.reject(new Error("seed failed"));
    await expect(getRuntime()).resolves.toBeDefined();
    expect(error).toHaveBeenCalledWith(
      "Could not create the page Für Agenten.",
    );
    error.mockRestore();
  });
});
