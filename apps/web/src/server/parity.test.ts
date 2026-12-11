import { execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { createMcpHandler } from "@modelcontextprotocol/server";

import {
  type AreaState,
  browserOnly,
  callOp,
  EventBus,
  invokeOp,
  invokeOpWithEvents,
  type ManifestEntry,
  manifest,
  operations,
  readAreas,
  schema,
} from "@zack/core";
import { zackProvider } from "@zack/core/code/zack";
import { createZackMcp, groupedMcpManifest } from "@zack/core/mcp";
import { createTestDb, enableTestAreas } from "@zack/core/testing";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { commandTree } from "../../../../packages/cli/src/commands.ts";
import { getOpenApi, getOps, getTypes, postOp } from "./http.server";

vi.mock("./code-worker.server", async () => {
  const { executeCode } = await import(
    "../../../../packages/core/src/code/sandbox.ts"
  );
  return { executeInWorker: executeCode };
});

let areaOwner: typeof schema.actor.$inferSelect;
let database: Awaited<ReturnType<typeof createTestDb>>;
beforeAll(async () => {
  database = await createTestDb();
  await enableTestAreas(database.db);
  [areaOwner] = await database.db
    .insert(schema.actor)
    .values({ kind: "human", role: "owner", handle: "owner", name: "Owner" })
    .returning();
}, 30_000);
afterAll(async () => database?.close());
vi.mock("./runtime.server", () => ({ getRuntime: async () => database }));
vi.mock("./auth.server", () => ({
  getAuth: async () => ({}),
  sessionIdentity: async () => ({
    actor: areaOwner,
  }),
}));

it("keeps REST, CLI and Code Mode complete and groups the default MCP actions", async () => {
  const rest = await getOps(new Request("http://localhost:4310/api/v1/ops"));
  expect(rest.status).toBe(200);
  const { data }: { data: ManifestEntry[] } = await rest.json();
  const names = operations.map((op) => op.name).sort();
  expect(new Set(names).size).toBe(names.length);
  expect(data.map((op) => op.name).sort()).toEqual(names);
  const provider = zackProvider(
    "fixture",
    async () => {
      throw new Error("Operation listing does not need an actor.");
    },
    false,
  );
  expect(provider.methods.map(({ name }) => name).sort()).toEqual(names);

  const invoked: string[] = [];
  const rpc = mcpClient(false, invoked);
  const list = await rpc("tools/list");
  const requestTool = list.result.tools.find(
    (tool: Tool) => tool.name === "zack_request",
  );
  // request.answer names the exact keys a reviewer releases (approvedKeys).
  expect(Buffer.byteLength(JSON.stringify(requestTool))).toBeLessThanOrEqual(
    5660, // Includes withdrawal guidance and the human Inbox recipient.
  );
  const order = [
    "zack_prime",
    "zack_search",
    "zack_task",
    "zack_comment",
    "zack_inbox",
    "zack_project",
    "zack_doc",
    "zack_source",
    "zack_history",
    "zack_people",
    "zack_worker",
    "zack_run",
    "zack_time",
    "zack_docs",
    "zack_idea",
    "zack_experiment",
    "zack_asset",
    "zack_link",
    "zack_win",
    "zack_request",
    "zack_key",
    "zack_routine",
    "zack_meeting",
  ];
  expect(list.result.tools.map((tool: Tool) => tool.name)).toEqual(order);

  for (const tool of list.result.tools as Tool[]) {
    expect(tool).not.toHaveProperty("outputSchema");
    for (const action of tool.inputSchema.properties.action.enum) {
      const group = tool.name.slice(5);
      const name =
        group === action ||
        action.includes(".") ||
        ["me", "sweep"].includes(action)
          ? action
          : `${group}.${action}`;
      const op = data.find((op) => op.name === name);
      expect(op, name).toBeDefined();
      if (!op) continue;
      const args = Object.fromEntries(
        (op.input.required ?? []).map((key) => [
          key,
          sample(op.input.properties?.[key] as Field),
        ]),
      );
      if (name === "run.preview")
        Object.assign(args, {
          repo: "/fixture/repository",
          baseCommit: "a".repeat(40),
        });
      const called = await rpc("tools/call", {
        name: tool.name,
        arguments: { action, ...args },
      });
      expect(called.result?.structuredContent, JSON.stringify(called)).toEqual({
        data: name,
      });
    }
  }
  // The approval page's operations never reach agents' tool lists.
  expect(invoked.sort()).toEqual(
    groupedMcpManifest(manifest)
      .map(({ name }) => name)
      .filter((name) => !browserOnly.has(name))
      .sort(),
  );
  expect(
    commandTree(data)
      .filter(
        ({ path, op }) => path.join(".") === op.name.replace(/^key\./, "keys."),
      )
      .map(({ op }) => op.name)
      .sort(),
  ).toEqual(names);
}, 30_000);

type Field = {
  anyOf?: Field[];
  type?: string;
  format?: string;
  pattern?: string;
  const?: unknown;
  enum?: unknown[];
  items?: Field;
  minItems?: number;
  properties?: Record<string, Field>;
  required?: string[];
};

type Tool = {
  name: string;
  inputSchema: { properties: { action: { enum: string[] } } };
};

function sample(field: Field): unknown {
  if (field.anyOf) return sample(field.anyOf[0]);
  if (field.const !== undefined) return field.const;
  if (field.enum) return field.enum[0];
  if (field.format === "uuid") return "730c3964-72e8-47d7-af09-6d506f6e8dde";
  if (field.format === "date-time") return "2026-04-20T12:00:00Z";
  if (field.format === "date") return "2026-04-20";
  if (field.pattern === "^[a-f0-9]{64}$") return "b".repeat(64);
  if (field.pattern?.startsWith("^secret:"))
    return "secret://730c3964-72e8-47d7-af09-6d506f6e8dde";
  if (field.pattern?.includes("asset|project|idea")) return "project:example";
  if (field.pattern?.includes("[01]")) return "09:30";
  if (field.type === "integer" || field.type === "number") return 1;
  if (field.type === "boolean") return true;
  if (field.type === "object")
    return Object.fromEntries(
      (field.required ?? []).map((key) => [
        key,
        sample(field.properties?.[key] ?? {}),
      ]),
    );
  if (field.type === "array")
    return Array.from({ length: field.minItems ?? 1 }, () =>
      sample(field.items ?? {}),
    );
  return "example";
}

function mcpClient(
  readonly: boolean,
  invoked: string[] = [],
  areaState?: () => Promise<AreaState>,
  invoke?: typeof invokeOp,
  catalog = manifest,
) {
  const handler = createMcpHandler(() =>
    createZackMcp(
      catalog,
      async (name, input) => {
        invoked.push(name);
        return invoke
          ? invoke(
              {
                db: database.db,
                actor: areaOwner,
                now: new Date(),
                via: "mcp",
              },
              name,
              input,
            )
          : name;
      },
      readonly,
      undefined,
      areaState,
    ),
  );
  return async (method: string, params?: unknown) => {
    const response = await handler.fetch(
      new Request("http://localhost:4310/mcp", {
        method: "POST",
        headers: {
          "content-type": "application/json",
          accept: "application/json, text/event-stream",
          "mcp-protocol-version": "2025-11-25",
        },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
      }),
    );
    expect(response.status).toBe(200);
    const payload = (await response.text())
      .replace(/^event:.*\n/m, "")
      .replace(/^data: /m, "");
    return JSON.parse(payload);
  };
}

it("validates the selected action and rejects readonly writes", async () => {
  const rpc = mcpClient(false);
  const expectError = async (
    call: ReturnType<typeof mcpClient>,
    args: object,
    message: string | RegExp,
  ) => {
    const { result } = await call("tools/call", {
      name: "zack_task",
      arguments: args,
    });
    expect(result.isError).toBe(true);
    expect(result.content[0].text).toMatch(message);
  };
  await expectError(rpc, { action: "link", id: 42 }, /^Missing: to\./);
  await expectError(rpc, { action: "get", id: "invalid" }, /id/);
  await expectError(
    rpc,
    { action: "get", id: 42, title: "x" },
    /unavailable.*title/,
  );
  await expectError(rpc, { action: "unknown" }, /action: Choose.*claim/);
  const declined = await rpc("tools/call", {
    name: "zack_task",
    arguments: {
      action: "decline",
      id: "Z-42",
      reason: `  ${"x".repeat(200)}  `,
    },
  });
  expect(declined.result.structuredContent).toEqual({ data: "task.decline" });

  const readonly = mcpClient(true);
  const { result } = await readonly("tools/list");
  expect(
    result.tools.every(
      (tool: { annotations: { readOnlyHint: boolean } }) =>
        tool.annotations.readOnlyHint,
    ),
  ).toBe(true);
  await expectError(
    readonly,
    { action: "create", title: "Write" },
    /^action: Choose get, links, list, next, tags\.$/,
  );
});

it("advertises and accepts both forms of the source text field", async () => {
  const rpc = mcpClient(false);
  const { result } = await rpc("tools/list");
  const source = result.tools.find((tool: Tool) => tool.name === "zack_source");
  expect(source.inputSchema.properties.text.anyOf).toEqual(
    expect.arrayContaining([
      expect.objectContaining({ type: "string" }),
      expect.objectContaining({ type: "boolean" }),
    ]),
  );
  const { result: called } = await rpc("tools/call", {
    name: "zack_source",
    arguments: {
      action: "get",
      id: "730c3964-72e8-47d7-af09-6d506f6e8dde",
      text: true,
    },
  });
  expect(called.structuredContent).toEqual({ data: "source.get" });
});

it("uses only the configured origin for onboarding and both installers", async () => {
  const dir = await mkdtemp(join(tmpdir(), "zack-origin-"));
  vi.stubEnv("ZACK_CLI_DIST", dir);
  vi.stubEnv("BETTER_AUTH_URL", "https://zack.example.test");
  try {
    await writeFile(
      join(dir, "manifest.json"),
      JSON.stringify({
        bundle: "/cli/zack.mjs",
        sha256: "a".repeat(64),
      }),
    );
    const request = (path: string) =>
      new Request(`http://hostile'&.example${path}`, {
        headers: {
          host: "hostile'&.example",
          "x-forwarded-host": "hostile.example",
          "x-forwarded-proto": "https",
        },
      });
    const { install, setup, onboardingPrompt, llms } = await import(
      "./http.server"
    );
    const playbook = await setup(request("/setup.md")).text();
    const sh = await (await install(request("/install.sh"), "sh")).text();
    const ps1 = await (await install(request("/install.ps1"), "ps1")).text();
    expect(playbook).toContain(
      "curl -fsS https://zack.example.test/install.sh | sh",
    );
    expect(sh).toContain("curl -fsS 'https://zack.example.test/cli/zack.mjs'");
    expect(ps1).toContain("-Uri 'https://zack.example.test/cli/zack.mjs'");
    for (const body of [playbook, sh, ps1])
      expect(body).not.toContain("hostile");
    expect(
      (await onboardingPrompt(request("/api/v1/onboarding.prompt")).json()).data
        .prompt,
    ).toContain("https://zack.example.test/setup.md");
    expect(await llms(request("/llms.txt")).text()).not.toContain("hostile");
    vi.stubEnv("NODE_ENV", "development");
    vi.stubEnv("BETTER_AUTH_URL", undefined);
    expect(await setup(request("/setup.md")).text()).toContain(
      "http://localhost:4310/install.sh",
    );
    expect(
      await (await install(request("/install.sh"), "sh")).text(),
    ).toContain("http://localhost:4310/cli/zack.mjs");
    expect(
      await (await install(request("/install.ps1"), "ps1")).text(),
    ).toContain("http://localhost:4310/cli/zack.mjs");
    vi.stubEnv("NODE_ENV", "production");
    expect(() => setup(request("/setup.md"))).toThrow(
      "Invalid BETTER_AUTH_URL",
    );
    vi.stubEnv("BETTER_AUTH_URL", "http://zack.example.test");
    expect(() => setup(request("/setup.md"))).toThrow(
      "Invalid BETTER_AUTH_URL",
    );
    expect((await install(request("/install.sh"), "sh")).status).toBe(500);
    expect((await install(request("/install.ps1"), "ps1")).status).toBe(500);
    for (const host of ["localhost", "127.0.0.2", "[::1]"]) {
      vi.stubEnv("BETTER_AUTH_URL", `http://${host}:4310`);
      expect(await setup(request("/setup.md")).text()).toContain(
        `http://${host}:4310/install.sh`,
      );
    }
    vi.stubEnv("BETTER_AUTH_URL", "https://hostile'&.example");
    expect(() => setup(request("/setup.md"))).toThrow(
      "Invalid BETTER_AUTH_URL",
    );
  } finally {
    vi.unstubAllEnvs();
    await rm(dir, { recursive: true, force: true });
  }
});

it("omits administrative fields and actions from grouped schemas", async () => {
  const { result } = await mcpClient(false)("tools/list");
  const time = result.tools.find((tool: Tool) => tool.name === "zack_time");
  expect(time.inputSchema.properties.action.enum).toContain("report");
  expect(time.inputSchema.properties.action.enum).not.toContain("import");
  expect(time.inputSchema.properties.clients.anyOf).toContainEqual({
    type: "array",
    items: { type: "string" },
  });
  expect(time.inputSchema.properties).not.toHaveProperty("entries");
  const worker = result.tools.find((tool: Tool) => tool.name === "zack_worker");
  expect(worker.inputSchema.properties.action.enum).toEqual(["assign", "list"]);
  const run = result.tools.find((tool: Tool) => tool.name === "zack_run");
  expect(run.inputSchema.properties.action.enum).toEqual(["list", "output"]);
});

it("redirects hidden actions and removed namespaces without invoking them", async () => {
  const invoked: string[] = [];
  for (const readonly of [false, true]) {
    const call = mcpClient(readonly, invoked);
    for (const [name, action, operation] of [
      ["zack_time", "import", "time.import"],
      ["zack_worker", "queue", "worker.queue"],
      ["zack_run", "heartbeat", "run.heartbeat"],
      ["zack_push", "test", "push.test"],
      ["push.list", undefined, "push.list"],
    ]) {
      const { result } = await call("tools/call", {
        name,
        arguments: { action },
      });
      expect(result.isError).toBe(true);
      expect(result.structuredContent.error.code).toBe("not_found");
      expect(result.content[0].text).toContain(
        `${operation} is unavailable in grouped MCP. Use Code Mode (/mcp/code) or the CLI.`,
      );
    }
  }
  expect(invoked).toEqual([]);
});

it("omits namespaces with a single remaining action while keeping standalone commands", () => {
  expect(
    groupedMcpManifest(
      manifest
        .filter(({ name }) =>
          ["prime", "search", "push.list", "push.test"].includes(name),
        )
        .map((op) =>
          op.name === "push.list" ? { ...op, mcp: "default" } : op,
        ),
    ).map(({ name }) => name),
  ).toEqual(["prime", "search"]);
});

it("keeps the grouped tool list identical when registration order changes", async () => {
  const normal = await mcpClient(false)("tools/list");
  const reversed = await mcpClient(
    false,
    [],
    undefined,
    undefined,
    [...manifest].reverse(),
  )("tools/list");
  expect(JSON.stringify(normal.result)).toBe(JSON.stringify(reversed.result));
});

it("accepts private transfers behind a TLS-terminating proxy using the configured origin", async () => {
  const invoke = (name: string, input: unknown) =>
    postOp(
      new Request(`http://keys.example.test/api/v1/op/${name}`, {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-forwarded-proto": "https",
        },
        body: JSON.stringify(input),
      }),
      name,
    );
  try {
    vi.stubEnv("BETTER_AUTH_URL", "https://keys.example.test");
    vi.stubEnv(
      "ZACK_REQUEST_SECRET_KEY",
      Buffer.alloc(32, 7).toString("base64"),
    );
    const name = "PROXY_TEST",
      credential = "fixture-only";
    expect((await invoke("key.set", { name, credential })).status).toBe(200);
    const response = await invoke("key.reveal", { name, intent: "reveal" });
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect((await response.json()).data.value).toBe(credential);
    vi.stubEnv("BETTER_AUTH_URL", "http://localhost:4310");
    for (const op of ["key.set", "key.import", "key.fetch", "key.reveal"]) {
      expect((await invoke(op, {})).status).toBe(403);
    }
  } finally {
    vi.unstubAllEnvs();
  }
});

it("enforces grouped visibility for legacy bridge requests only", async () => {
  const url = "http://localhost:4310/api/v1/op/push.list";
  const request = (via?: string) =>
    new Request(url, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        ...(via && { "x-zack-via": via }),
      },
      body: '{"unexpected":true}',
    });
  const groupedError = await mcpClient(false)("tools/call", {
    name: "zack_push",
    arguments: { action: "list" },
  });
  for (const via of ["mcp", "mcp-readonly"]) {
    const response = await postOp(request(via), "push.list");
    expect(response.status).toBe(404);
    expect((await response.json()).error).toEqual(
      groupedError.result.structuredContent.error,
    );
  }
  for (const via of [undefined, "cli"]) {
    const response = await postOp(request(via), "push.list");
    expect(response.status).toBe(422);
  }
});

it("documents grouped availability from the full operations catalog", async () => {
  for (const [operation, guidance] of [
    ["task.delete", 'Grouped MCP: zack_task with action "delete".'],
    ["sweep", "Use Code Mode (/mcp/code) or the CLI."],
  ]) {
    const response = await postOp(
      new Request("http://localhost:4310/api/v1/op/docs.get", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ name: "operations", operation }),
      }),
      "docs.get",
    );
    expect((await response.json()).data.markdown).toContain(guidance);
  }
});

it("publishes registry response schemas in OpenAPI", async () => {
  const { paths } = await (await getOpenApi()).json();
  const data = (name: string) =>
    paths[`/api/v1/op/${name}`].post.responses[200].content["application/json"]
      .schema.properties.data;
  for (const { name } of manifest) expect(data(name), name).not.toEqual({});
  expect(data("task.list")).toMatchObject({
    type: "array",
    items: {
      properties: { num: { type: "number" } },
      required: expect.arrayContaining(["num"]),
    },
  });
  expect(data("doc.get")).toMatchObject({
    type: "object",
    properties: { bodyMd: { type: "string" } },
  });
});

it("returns the same disabled-area error through REST, MCP and the CLI", async () => {
  const ctx = {
    db: database.db,
    actor: areaOwner,
    now: new Date(),
    via: "api",
  } as const;
  const error = {
    code: "area_disabled",
    message:
      "Zeit ist in diesem Workspace ausgeschaltet. Die Workspace-Leitung kann es unter Einstellungen → Bereiche einschalten.",
  };
  const host = "http://localhost:4310";
  const request = () =>
    new Request(`${host}/api/v1/op/time.status`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: "{}",
    });
  const dir = await mkdtemp(join(tmpdir(), "zack-area-cli-"));
  await callOp(ctx, "area.set", { area: "time", enabled: false });
  // Keep the command parser and transport real. The parity fixture supplies the
  // same authenticated test owner to each REST adapter call.
  const subscribers = new Set<import("node:http").ServerResponse>();
  const bus = new EventBus();
  const unsubscribe = bus.subscribe((event) => {
    for (const subscriber of subscribers)
      subscriber.write(`data: ${JSON.stringify(event)}\n\n`);
  });
  const cliServer = createServer(async (req, res) => {
    if (req.url === "/api/v1/stream") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write(": connected\n\n");
      subscribers.add(res);
      res.on("close", () => subscribers.delete(res));
      return;
    }
    try {
      const url = `${host}${req.url}`;
      const response =
        req.method === "GET"
          ? await getOps(new Request(url))
          : await postOp(request(), req.url?.split("/").at(-1) ?? "");
      res.writeHead(response.status, Object.fromEntries(response.headers));
      res.end(await response.text());
    } catch {
      res.writeHead(500).end();
    }
  });
  try {
    expect(await (await postOp(request(), "time.status")).json()).toEqual({
      ok: false,
      error,
    });
    const catalog = await (
      await getOps(new Request(`${host}/api/v1/ops`))
    ).json();
    expect(
      catalog.data.some((op: ManifestEntry) => op.name.startsWith("time.")),
    ).toBe(false);
    const types = await (await getTypes()).text();
    expect(types).toContain("readonly task:");
    expect(types).not.toContain("readonly time:");
    expect(types).not.toContain("readonly client:");
    const mcp = mcpClient(false, [], () => readAreas(database.db), invokeOp);
    expect(
      (await mcp("tools/list")).result.tools.map((tool: Tool) => tool.name),
    ).not.toContain("zack_time");
    expect(
      (
        await mcp("tools/call", {
          name: "zack_time",
          arguments: { action: "status" },
        })
      ).result,
    ).toMatchObject({ isError: true, structuredContent: { error } });

    cliServer.listen(0, "127.0.0.1");
    await once(cliServer, "listening");
    const address = cliServer.address();
    if (!address || typeof address === "string")
      throw new Error("Missing test HTTP port.");
    const cli = await new Promise<{
      code: number | string | null | undefined;
      stdout: string;
    }>((resolve) => {
      execFile(
        "bun",
        ["run", "zack", "time", "status", "--json"],
        {
          timeout: 15_000,
          env: {
            ...process.env,
            XDG_CONFIG_HOME: dir,
            ZACK_URL: `http://127.0.0.1:${address.port}`,
            ZACK_TOKEN: "test-token",
          },
        },
        (failure, stdout) => resolve({ code: failure?.code, stdout }),
      );
    });
    expect(cli.code).toBe(3);
    expect(JSON.parse(cli.stdout)).toMatchObject({ ok: false, data: error });
    const env = {
      ...process.env,
      XDG_CONFIG_HOME: dir,
      ZACK_URL: `http://127.0.0.1:${address.port}`,
      ZACK_TOKEN: "test-token",
    };
    const cliText = async (args: string[]) =>
      new Promise<string>((resolve, reject) => {
        execFile(
          "bun",
          ["run", "zack", ...args],
          { timeout: 15_000, env },
          (failure, stdout) => (failure ? reject(failure) : resolve(stdout)),
        );
      });
    const [help, commands, completions] = await Promise.all([
      cliText(["--help"]),
      cliText(["commands", "--json"]),
      cliText(["completions", "bash"]),
    ]);
    expect(help).not.toContain("clockify");
    expect(commands).not.toContain("clockify");
    expect(completions).not.toContain("clockify");
    expect(completions).toContain("outline");
    expect(completions).not.toContain("time status");

    const stdio = spawn("bun", ["run", "zack", "mcp"], {
      env,
      stdio: ["pipe", "pipe", "ignore"],
    });
    const messages = createInterface({ input: stdio.stdout })[
      Symbol.asyncIterator
    ]();
    const timeout = setTimeout(() => stdio.kill(), 12_000);
    const send = (method: string, id?: number, params?: object) =>
      stdio.stdin.write(
        `${JSON.stringify({ jsonrpc: "2.0", method, id, params })}\n`,
      );
    const next = async () => {
      const line = await messages.next();
      if (line.done) throw new Error("stdio closed");
      return JSON.parse(line.value);
    };
    try {
      send("initialize", 1, {
        protocolVersion: "2025-11-25",
        capabilities: {},
        clientInfo: { name: "test", version: "1" },
      });
      expect((await next()).result.capabilities.tools.listChanged).toBe(true);
      send("notifications/initialized");
      send("tools/list", 2);
      expect(
        (await next()).result.tools.map((tool: Tool) => tool.name),
      ).not.toContain("zack_time");
      await vi.waitFor(() => expect(subscribers.size).toBe(1));
      const events = await invokeOpWithEvents({ ...ctx, bus }, "area.set", {
        area: "time",
        enabled: true,
      });
      expect(await next()).toMatchObject({
        method: "notifications/tools/list_changed",
      });
      send("tools/list", 3);
      expect(
        (await next()).result.tools.map((tool: Tool) => tool.name),
      ).toContain("zack_time");
      const eventId = events.events?.[0];
      if (!eventId) throw new Error("Missing area event");
      await callOp({ ...ctx, bus }, "history.revert", { id: eventId });
      expect(await next()).toMatchObject({
        method: "notifications/tools/list_changed",
      });
    } finally {
      clearTimeout(timeout);
      stdio.stdin.end();
      stdio.kill();
    }
  } finally {
    unsubscribe();
    for (const subscriber of subscribers) subscriber.end();
    cliServer.close();
    await rm(dir, { recursive: true, force: true });
    await callOp(ctx, "area.set", { area: "time", enabled: true });
  }
}, 30_000);

it("returns the disabled-area error for Code Mode reads and preview writes", async () => {
  const ctx = {
    db: database.db,
    actor: areaOwner,
    now: new Date(),
    via: "api",
  } as const;
  const { prepareExecution, typesResponse } = await import("./code.server");
  const types = await typesResponse({
    ...(await readAreas(ctx.db)),
    runner: false,
  }).text();
  expect(types).toContain("    answer(input:");
  expect(types).toContain("    handoff(input:");
  expect(types).not.toContain("readonly worker:");
  expect(types).not.toContain("readonly run:");
  const run = prepareExecution(areaOwner.id, async () => ctx);
  await callOp(ctx, "area.set", { area: "time", enabled: false });
  try {
    for (const [action, input] of [
      ["status", "{}"],
      ["start", "{}"],
    ]) {
      const result = await run({
        code: `return await zack.time.${action}(${input});`,
        dryRun: true,
      });
      expect(result.error).toMatchObject({
        code: "area_disabled",
        operation: `zack.time.${action}`,
      });
      expect(result.nextWrite).toBeUndefined();
    }
  } finally {
    await callOp(ctx, "area.set", { area: "time", enabled: true });
  }
});
