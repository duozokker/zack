import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  access,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { saveJson } from "./client.ts";
import { type Job, waitForT3, worker } from "./executor.ts";
import { dispatch } from "./work.ts";

let folder: string;
let repo: string;
let bin: string;

beforeEach(async () => {
  folder = await mkdtemp(join(tmpdir(), "zack-executor-"));
  repo = join(folder, "repo");
  bin = join(folder, "bin");
  await mkdir(bin);
  for (const args of [
    ["init", "-q", "-b", "main", repo],
    ["-C", repo, "config", "user.name", "Executor fixture"],
    ["-C", repo, "config", "user.email", "fixture@example.test"],
    ["-C", repo, "commit", "--allow-empty", "-qm", "Initial commit"],
  ])
    execFileSync("git", args);
  vi.stubEnv("PATH", bin + delimiter + process.env.PATH);
  vi.stubEnv("ZACK_TOKEN", "test-token");
});

afterEach(async () => {
  vi.unstubAllEnvs();
  await rm(folder, { recursive: true, force: true });
});

const fixture = (executor: Job["executor"]): Job => ({
  id: randomUUID(),
  task: 1,
  repo,
  baseCommit: execFileSync("git", ["-C", repo, "rev-parse", "HEAD"], {
    encoding: "utf8",
  }).trim(),
  executor,
  prompt: "Edit the repo",
  branch: "zack/proof",
  leaseUntil: new Date(Date.now() + 120_000).toISOString(),
  deadline: new Date(Date.now() + 180_000).toISOString(),
});
const start = (executor: Job["executor"], state = folder) =>
  saveJson(join(state, "job.json"), fixture(executor));

it.skipIf(process.platform === "win32")(
  "accepts structured output only from the original T3 waiter",
  async () => {
    await writeFile(
      join(bin, "t3"),
      `#!/usr/bin/env node
const { execFileSync } = require("node:child_process");
const args = process.argv.slice(2);
if (!args.includes("--wait") || !args.includes("--json")) process.exit(1);
execFileSync("git", ["commit", "--allow-empty", "-qm", "Agent commit"]);
execFileSync("git", ["branch", args[args.indexOf("--branch") + 1]]);
console.log(JSON.stringify({threadId: "test-thread", runId: "test-run", status: "completed",
  reply: "A plain-text reply",
  output: {outcome: "done", bullets: ["Structured result"], evidence: "Agent commit", branch: "zack/proof", pr: null}}));
`,
      { mode: 0o755 },
    );
    expect(
      await waitForT3(fixture("t3"), folder, AbortSignal.timeout(2000), "de"),
    ).toMatchObject({
      outcome: "done",
      bullets: ["Structured result"],
      evidence: "Agent commit",
    });
  },
);

it.skipIf(process.platform === "win32")(
  "launches Claude with an allowlist and no Zack token by default",
  async () => {
    await writeFile(
      join(bin, "claude"),
      `#!/usr/bin/env node
const fs = require("node:fs");
fs.writeFileSync("../claude-arguments", JSON.stringify({ args: process.argv.slice(2), hasToken: !!process.env.ZACK_TOKEN }));
console.log(JSON.stringify({structured_output: {outcome: "blocked", bullets: [], evidence: "Fixture", branch: "", pr: null}}));
`,
      { mode: 0o755 },
    );
    await start("claude");
    await worker(folder);
    const argumentsPath = join(folder, "claude-arguments");
    const readArgs = async () =>
      JSON.parse(await readFile(argumentsPath, "utf8"));
    expect(await readArgs()).toMatchObject({
      hasToken: false,
      args: expect.arrayContaining([
        "dontAsk",
        "--safe-mode",
        "--tools",
        "--allowedTools",
        "Read",
        "Write",
      ]),
    });
  },
);

it.skipIf(process.platform === "win32").each([false, true])(
  "blocks an old T3 job without renewing its lease (stale output: %s)",
  async (staleOutput) => {
    const state = join(folder, "run-state");
    await start("t3", state);
    if (staleOutput) {
      await saveJson(join(state, "result.json"), {
        outcome: "done",
        bullets: [],
        evidence: "Recovered by an older runner",
      });
      await saveJson(join(state, "external.json"), { id: "t3-thread" });
    }
    const heartbeat = vi.fn();
    const finish = vi.fn((result: object) => result);
    await writeFile(
      join(bin, "t3"),
      `#!/bin/sh
touch ../unexpected-t3
echo '[]'
`,
      { mode: 0o755 },
    );
    const api = (async (name: string, input: object) => {
      switch (name) {
        case "me":
          return { kind: "agent", recipientLanguage: "de" };
        case "run.list":
          return [
            {
              id: "run-state",
              runner: "laptop",
              task: 1,
              executor: "t3",
              leaseUntil: new Date(Date.now() + 120_000).toISOString(),
            },
          ];
        case "run.heartbeat":
          heartbeat();
          return {};
        case "run.finish":
          return finish(input);
        default:
          throw new Error(name);
      }
    }) as Parameters<typeof dispatch>[0];
    await dispatch(
      api,
      {
        executor: "t3",
        concurrency: 1,
        minutes: 45,
        once: true,
        dryRun: false,
      },
      {},
      { root: folder, runner: "laptop", url: "http://localhost" },
      AbortSignal.timeout(1800),
      async () => {},
    );
    expect(finish).toHaveBeenCalledWith(
      expect.objectContaining({
        outcome: "blocked",
        evidence: expect.stringMatching(/Runner-Neustart/),
        externalRef: staleOutput ? "t3-thread" : undefined,
      }),
    );
    expect(heartbeat).not.toHaveBeenCalled();
    await expect(access(join(folder, "unexpected-t3"))).rejects.toMatchObject({
      code: "ENOENT",
    });
  },
);

it.skipIf(process.platform === "win32")(
  "blocks a T3 input pause and names its original thread",
  async () => {
    await start("t3");
    await writeFile(
      join(bin, "t3"),
      `#!/bin/sh
echo '{"threadId":"t3-thread","runId":"t3-run","status":"waiting"}'
exit 2
`,
      { mode: 0o755 },
    );
    expect(
      await waitForT3(fixture("t3"), folder, AbortSignal.timeout(2000), "de"),
    ).toMatchObject({
      outcome: "blocked",
      evidence: expect.stringMatching(
        /T3-Thread t3-thread wartet auf eine Eingabe/,
      ),
    });
  },
);

it.skipIf(process.platform === "win32")(
  "blocks a timed-out original T3 waiter",
  async () => {
    await writeFile(
      join(bin, "t3"),
      `#!/bin/sh
sleep 30
`,
      { mode: 0o755 },
    );
    const result = await waitForT3(
      {
        ...fixture("t3"),
        deadline: new Date(Date.now() + 10_200).toISOString(),
      },
      folder,
      AbortSignal.timeout(2000),
      "de",
    );
    expect(result).toMatchObject({
      outcome: "blocked",
      evidence: expect.stringContaining("Zeitlimit erreicht"),
    });
  },
);

it.skipIf(process.platform === "win32")(
  "starts from the approved commit after HEAD advances",
  async () => {
    const baseCommit = execFileSync("git", ["-C", repo, "rev-parse", "HEAD"], {
      encoding: "utf8",
    }).trim();
    const job = { ...fixture("claude"), baseCommit };
    execFileSync("git", [
      "-C",
      repo,
      "commit",
      "--allow-empty",
      "-qm",
      "New unreviewed HEAD",
    ]);
    await writeFile(
      join(bin, "claude"),
      `#!/bin/sh
git rev-parse HEAD > ../launched-commit
echo '{"structured_output":{"outcome":"blocked","bullets":[],"evidence":"Fixture","branch":"","pr":null}}'
`,
      { mode: 0o755 },
    );
    await saveJson(join(folder, "job.json"), job);
    await worker(folder);
    expect(
      (await readFile(join(folder, "launched-commit"), "utf8")).trim(),
    ).toBe(baseCommit);
  },
);
