import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, expect, it, vi } from "vitest";

const manifest = [
  {
    name: "task.create",
    summary: "Create a task.",
    kind: "write",
    input: { type: "object", properties: { idempotencyKey: {} } },
    cli: {},
  },
  {
    name: "task.status",
    summary: "Change status.",
    kind: "write",
    input: { type: "object", properties: {} },
    cli: {},
  },
];
// Each test imports the CLI client afresh, which is slow on a busy machine.
const credentials = { url: "https://zack.example.test", token: "zk_test" };
let dir = "";

async function client(
  failures: Record<string, number>,
  brokenBodies: Record<string, number> = {},
) {
  dir = await mkdtemp(join(tmpdir(), "zack-retry-test-"));
  vi.stubEnv("XDG_CONFIG_HOME", dir);
  vi.resetModules();
  const keys: (string | null)[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (url.endsWith("/api/v1/ops"))
        return Response.json({ ok: true, data: manifest });
      const name = url.split("/").at(-1) ?? "";
      keys.push(new Headers(init?.headers).get("idempotency-key"));
      if ((failures[name] ?? 0) > 0) {
        failures[name] -= 1;
        throw new TypeError("socket hang up");
      }
      if ((brokenBodies[name] ?? 0) > 0) {
        brokenBodies[name] -= 1;
        return new Response(
          new ReadableStream({
            start(controller) {
              controller.error(new TypeError("terminated"));
            },
          }),
          { headers: { "content-type": "application/json" } },
        );
      }
      return Response.json({ ok: true, data: { num: 7 } });
    }),
  );
  return { ...(await import("./client.ts")), keys };
}

afterEach(async () => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  await rm(dir, { recursive: true, force: true });
});

it("sends one idempotency key per call and repeats a lost create with it once", async () => {
  const { invoke, keys } = await client({ "task.create": 1 });
  await expect(
    invoke(credentials, "task.create", { title: "Retry" }),
  ).resolves.toEqual({ num: 7 });
  expect(keys).toHaveLength(2);
  expect(keys[0]).toMatch(/^[0-9a-f-]{36}$/);
  expect(keys[1]).toBe(keys[0]);
  await invoke(credentials, "task.create", { title: "Next" });
  expect(keys[2]).not.toBe(keys[0]);
}, 30_000);

it("does not repeat a write the server cannot recognise as a retry", async () => {
  const { invoke, keys, NetworkError } = await client({ "task.status": 1 });
  await expect(
    invoke(credentials, "task.status", { id: 7, status: "done" }),
  ).rejects.toBeInstanceOf(NetworkError);
  expect(keys).toHaveLength(1);
}, 30_000);

it("repeats a create whose answer broke off while streaming, with the same key", async () => {
  const { invoke, keys } = await client({}, { "task.create": 1 });
  await expect(
    invoke(credentials, "task.create", { title: "Retry" }),
  ).resolves.toEqual({ num: 7 });
  expect(keys).toHaveLength(2);
  expect(keys[1]).toBe(keys[0]);
}, 30_000);
