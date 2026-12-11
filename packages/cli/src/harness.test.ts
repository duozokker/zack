import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it } from "vitest";
import { builtInHarnesses, executeHarness, parseHarnesses } from "./harness.ts";

it("describes a custom stdin harness with an explicit session ID and fixed arguments", () => {
  const parsed = parseHarnesses({
    fixture: {
      command: "node",
      start: ["fixture.mjs", "start", "{run}", "{options}"],
      resume: ["fixture.mjs", "resume", "{session}"],
      modelFlag: "--model",
    },
  });
  expect(Object.keys(parsed)).toEqual([
    "claude",
    "codex",
    "gemini",
    "t3",
    "fixture",
  ]);
  expect(parsed.fixture.resume).toContain("{session}");
});

it.each([
  { command: "", start: [] },
  { command: "node", start: ["{prompt}"] },
  { command: "node", start: ["{session}"] },
  { command: "node", start: [], resume: ["{cwd}"] },
  { command: "node", start: [], modelFlag: "--bad option" },
  { command: "node", start: [], shell: true },
])("rejects ambiguous or shell-driven description %j", (fixture) => {
  expect(() => parseHarnesses({ fixture })).toThrow("Invalid harness");
});

it.each([undefined, "session-fixture"])(
  "passes the verified Git common directory to Codex for turn %s",
  async (session) => {
    const folder = await mkdtemp(join(tmpdir(), "zack-codex-args-"));
    try {
      const script = join(folder, "capture.mjs");
      await writeFile(
        script,
        'import {writeFileSync} from "node:fs"; writeFileSync("args.json", JSON.stringify(process.argv.slice(2)));',
      );
      await executeHarness(
        builtInHarnesses.codex,
        { command: process.execPath, prefix: [script] },
        {
          ownerLanguage: "en",
          run: "turn",
          task: 1,
          cwd: folder,
          folder,
          prompt: "",
          session,
          gitCommonDir: join(folder, "repo .git"),
        },
        AbortSignal.timeout(6000),
        process.env,
      );
      const args = JSON.parse(
        await readFile(join(folder, "args.json"), "utf8"),
      );
      expect(args).toContain(
        `sandbox_workspace_write.writable_roots=${JSON.stringify([join(folder, "repo .git")])}`,
      );
    } finally {
      await rm(folder, { recursive: true, force: true });
    }
  },
);
