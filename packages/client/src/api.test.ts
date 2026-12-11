import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import ts from "typescript";
import { expect, it } from "vitest";
import { createZackClient } from "./index.js";

const root = resolve(import.meta.dirname, "../../..");

it("keeps the generated client and discovery signatures in sync with the registry", () => {
  execFileSync("bun", ["run", "client:check"], { cwd: root, stdio: "pipe" });
}, 180_000);

it("uses the typed client to issue ordinary API calls", async () => {
  const client = createZackClient(async (path, body) => ({ path, body }));
  expect(await client.me()).toEqual({ path: "/api/v1/op/me", body: {} });
  const policy = {
    agent: "worker",
    actionKind: "delete",
    mode: "never",
  } as const;
  expect(await client.agent["action-policy"](policy)).toEqual({
    path: "/api/v1/op/agent.action-policy",
    body: policy,
  });
  expect(await client.task.list({ priority: "low" })).toEqual({
    path: "/api/v1/op/task.list",
    body: { priority: "low" },
  });
  expect(await client.worker["delivery-settings"]()).toEqual({
    path: "/api/v1/op/worker.delivery-settings",
    body: {},
  });
});

it("checks each worked program against the generated interface", () => {
  const guide = readFileSync(
    resolve(root, "docs/agents/skill/references/code-mode.md"),
    "utf8",
  );
  const examples = [...guide.matchAll(/^```ts code-mode\n([\s\S]*?)^```$/gm)];
  expect(examples).toHaveLength(3);
  const code = [
    'import type { Zack } from "./api.js";',
    "declare const zack: Zack;",
    ...examples.map(
      ([, body], i) => `async function example${i}() {\n${body}}\n`,
    ),
  ].join("\n");
  const filename = resolve(import.meta.dirname, "code-mode-examples.ts");
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    skipLibCheck: true,
    module: ts.ModuleKind.NodeNext,
    target: ts.ScriptTarget.ES2023,
    types: [],
  };
  const host = ts.createCompilerHost(options);
  const read = host.readFile.bind(host);
  host.readFile = (name) => (name === filename ? code : read(name));
  const diagnostics = ts.getPreEmitDiagnostics(
    ts.createProgram([filename], options, host),
  );
  expect(
    diagnostics.map(({ messageText }) =>
      ts.flattenDiagnosticMessageText(messageText, "\n"),
    ),
  ).toEqual([]);
}, 30_000);
