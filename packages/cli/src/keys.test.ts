import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { mkdtemp, readdir, readFile, rm, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseEnvBlock } from "@zack/core/env";
import { expect, it } from "vitest";
import { fromTerminal, runKey } from "./keys.ts";

const keyModule = fileURLToPath(new URL("./keys.ts", import.meta.url));

function fixture(program: string) {
  const wrapper = [
    `import { runKey } from ${JSON.stringify(keyModule)}`,
    "const value = process.env.FIXTURE_VALUE; delete process.env.FIXTURE_VALUE;",
    "const result = await runKey(async () => ({values: {APP_KEY: value}}), ['APP_KEY'], [process.argv[1], '-e', process.argv[2]]);",
    "if (typeof result === 'string') process.kill(process.pid, result); else process.exitCode = result;",
  ].join("\n");
  return spawn("bun", ["-e", wrapper, process.execPath, program], {
    env: {
      PATH: process.env.PATH,
      FIXTURE_VALUE: "üfixture.+",
      ZACK_TOKEN: "fixture-agent",
    },
    stdio: ["pipe", "pipe", "pipe"],
  });
}

it("streams a prompt, stdin and more than 8 MiB while masking split UTF-8 on both pipes", async () => {
  const child = fixture(
    [
      "const key = Buffer.from(process.env.APP_KEY);",
      "process.stdout.write('ready\\n');",
      "process.stdin.once('data', input => {",
      "  if (input.toString() !== 'go' || process.env.ZACK_TOKEN !== 'fixture-agent') process.exit(1);",
      "  for (const pipe of [process.stdout,process.stderr]) pipe.write(key.subarray(0,1));",
      "  setTimeout(() => {",
      "    for (const pipe of [process.stdout,process.stderr]) pipe.write(key.subarray(1));",
      "    process.stdout.write(Buffer.alloc(9*1024*1024, 97));",
      "    process.exitCode=23;",
      "  }, 20);",
      "});",
    ].join("\n"),
  );
  const out: Buffer[] = [],
    err: Buffer[] = [];
  const closed = once(child, "close");
  try {
    child.stdout.on("data", (chunk) => out.push(chunk));
    child.stderr.on("data", (chunk) => err.push(chunk));
    await once(child.stdout, "data");
    expect(Buffer.concat(out).toString()).toBe("ready\n");
    child.stdin.end("go");
    expect(await closed).toEqual([23, null]);
    const stdout = Buffer.concat(out);
    const prefix = "ready\n[hidden]";
    expect(stdout.length).toBe(prefix.length + 9 * 1024 * 1024);
    expect(stdout.subarray(0, prefix.length).toString()).toBe(prefix);
    expect(Buffer.concat(err).toString()).toBe("[hidden]");
  } finally {
    child.kill();
  }
}, 30000);

it.skipIf(process.platform === "win32")(
  "forwards a termination signal to the running program",
  async () => {
    const child = fixture(
      "process.on('SIGTERM', () => process.exit(42)); process.stdout.write('ready'); setInterval(() => {}, 1000).unref(); setTimeout(() => process.exit(1), 15000);",
    );
    const closed = once(child, "close");
    try {
      await once(child.stdout, "data");
      child.kill("SIGTERM");
      expect(await closed).toEqual([42, null]);
    } finally {
      child.kill();
    }
  },
  30000,
);

const mainModule = fileURLToPath(new URL("./main.ts", import.meta.url));

async function zack(args: string[]) {
  const home = await mkdtemp(join(tmpdir(), "zack-keys-cli-"));
  try {
    const child = spawn("bun", [mainModule, ...args], {
      env: { PATH: process.env.PATH, HOME: home, XDG_CONFIG_HOME: home },
      stdio: ["ignore", "pipe", "pipe"],
    });
    const out: Buffer[] = [];
    child.stdout.on("data", (chunk) => out.push(chunk));
    child.stderr.on("data", (chunk) => out.push(chunk));
    const [code] = await once(child, "close");
    return { code, output: Buffer.concat(out).toString() };
  } finally {
    await rm(home, { recursive: true, force: true });
  }
}

it("reads zack's own flags only before --, so the program keeps its -h", async () => {
  // psql -h, mysql -h and redis-cli -h name a host: zack must not print
  // its help and report success without running anything.
  const run = await zack([
    "keys",
    "run",
    "PGPASSWORD",
    "--",
    "psql",
    "-h",
    "db",
  ]);
  expect(run.code).not.toBe(0);
  expect(run.output).not.toContain("Usage");
  expect(run.output).toContain("zack login");
  const help = await zack(["keys", "run", "--help"]);
  expect(help.code).toBe(0);
  expect(help.output).toContain("keys run");
}, 30000);

it.skipIf(process.platform === "win32")(
  "ends the program when only zack gets SIGINT, as agent harnesses send it",
  async () => {
    const child = fixture(
      "process.on('SIGINT', () => process.exit(42)); process.stdout.write('ready'); setInterval(() => {}, 1000).unref(); setTimeout(() => process.exit(1), 8000);",
    );
    const closed = once(child, "close");
    try {
      await once(child.stdout, "data");
      // No terminal: the signal reached zack's pid alone and must go on.
      child.kill("SIGINT");
      expect(await closed).toEqual([42, null]);
    } finally {
      child.kill();
    }
  },
  30000,
);

it("tells a terminal's Ctrl-C from a signal sent to zack alone", () => {
  // /proc/self/stat after the command: state ppid pgrp session tty_nr tpgid
  const stat = (pgrp: number, tpgid: number) =>
    `100 (zack keys) S 1 ${pgrp} ${pgrp} 34816 ${tpgid} 4194560`;
  expect(fromTerminal(true, stat(100, 100))).toBe(true);
  // Started in the background with &: the terminal cannot have sent it.
  expect(fromTerminal(true, stat(100, 200))).toBe(false);
  // No terminal at all: a harness sent it.
  expect(fromTerminal(false, stat(100, 100))).toBe(false);
  // Without /proc (macOS), a terminal keeps the earlier behaviour.
  expect(fromTerminal(true, null)).toBe(true);
});

it.skipIf(process.platform === "win32")(
  "leaves no file behind when --file is interrupted during the fetch",
  async () => {
    const dir = await mkdtemp(join(tmpdir(), "zack-keys-file-"));
    const target = join(dir, "key.txt");
    const wrapper = [
      `import { runKey } from ${JSON.stringify(keyModule)}`,
      "await runKey(async () => { process.stdout.write('fetching'); await new Promise((r) => setTimeout(r, 8000)); return { values: { APP_KEY: 'late' } }; }, ['APP_KEY'], [], process.argv[1]);",
    ].join("\n");
    const child = spawn("bun", ["-e", wrapper, target], {
      env: { PATH: process.env.PATH },
      stdio: ["ignore", "pipe", "pipe"],
    });
    const closed = once(child, "close");
    try {
      await once(child.stdout, "data");
      child.kill("SIGINT");
      const [code, signal] = await closed;
      expect(code === 130 || signal === "SIGINT").toBe(true);
      expect(await readdir(dir)).toEqual([]);
    } finally {
      child.kill();
      await rm(dir, { recursive: true, force: true });
    }
  },
  30000,
);

it("writes --file completely with mode 600 or not at all", async () => {
  const dir = await mkdtemp(join(tmpdir(), "zack-keys-file-"));
  try {
    const target = join(dir, "key.txt");
    expect(
      await runKey(
        async () => ({ values: { APP_KEY: "whole" } }) as never,
        ["APP_KEY"],
        [],
        target,
      ),
    ).toBe(0);
    expect(await readFile(target, "utf8")).toBe("whole");
    if (process.platform !== "win32")
      expect((await stat(target)).mode & 0o777).toBe(0o600);
    await expect(
      runKey(
        async () => ({ values: { APP_KEY: "again" } }) as never,
        ["APP_KEY"],
        [],
        target,
      ),
    ).rejects.toThrow("exists");
    expect(await readFile(target, "utf8")).toBe("whole");
    await expect(
      runKey(
        async () => {
          throw new Error("No grant");
        },
        ["APP_KEY"],
        [],
        join(dir, "other.txt"),
      ),
    ).rejects.toThrow("No grant");
    expect((await readdir(dir)).sort()).toEqual(["key.txt"]);
    // A whole collection is refused before any value is fetched.
    const asked: string[] = [];
    await expect(
      runKey(
        async (name) => {
          asked.push(name);
          return (
            name === "key.list"
              ? [{ collection: "orchard" }]
              : { values: { A: "1", B: "2" } }
          ) as never;
        },
        ["orchard"],
        [],
        join(dir, "orchard.txt"),
      ),
    ).rejects.toThrow("Name one as orchard/NAME");
    expect(asked).toEqual(["key.list"]);
    // The personal collection by its stored name is a collection too.
    asked.length = 0;
    const personalStored = "personal-730c3964-72e8-47d7-af09-6d506f6e8dde";
    await expect(
      runKey(
        async (name) => {
          asked.push(name);
          return (
            name === "key.list" ? [] : { values: { A: "1", B: "2" } }
          ) as never;
        },
        [personalStored],
        [],
        join(dir, "own.txt"),
      ),
    ).rejects.toThrow(`${personalStored} is a collection`);
    expect(asked).toEqual([]);
    // An alias that turned out to hold more than one value writes nothing.
    await expect(
      runKey(
        async (name) =>
          (name === "key.list" ? [] : { values: { A: "1", B: "2" } }) as never,
        ["sprache"],
        [],
        join(dir, "two.txt"),
      ),
    ).rejects.toThrow("--file writes one");
    expect((await readdir(dir)).sort()).toEqual(["key.txt"]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

it("advertises zack keys list [query] in CLI help", async () => {
  const help = await zack(["keys", "list", "--help"]);
  expect(help.code).toBe(0);
  expect(help.output).toContain("Usage: zack keys list [query]");
}, 30000);

it("parses .env files with the shared comment and empty-value rules", () => {
  const cases: {
    name: string;
    input: string;
    entries: [string, string][];
    empty: string[];
    invalid: string[];
  }[] = JSON.parse(
    readFileSync(
      new URL("../../core/test/env-cases.json", import.meta.url),
      "utf8",
    ),
  );
  for (const fixture of cases) {
    const parsed = parseEnvBlock(fixture.input);
    expect(
      parsed.entries.map((e) => [e.name, e.value]),
      fixture.name,
    ).toEqual(fixture.entries);
    expect(parsed.empty, fixture.name).toEqual(fixture.empty);
    expect(parsed.invalid, fixture.name).toEqual(fixture.invalid);
  }
});
