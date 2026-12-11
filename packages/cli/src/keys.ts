import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { access } from "node:fs/promises";
import { constants, hostname } from "node:os";
import { basename, dirname, join } from "node:path";
import { createInterface } from "node:readline/promises";
import { type Readable, Writable } from "node:stream";
import { pipeline } from "node:stream/promises";
import type { OpInput, OpName, OpOutput } from "@zack/core";
import { parseEnvBlock } from "@zack/core/env";
import { type Credentials, invoke } from "./client.ts";
import { Usage } from "./commands.ts";
import { link, open, rename, unlinkSync } from "./home-fs.ts";

export type Call = <N extends OpName>(
  name: N,
  input: OpInput<N>,
) => Promise<OpOutput<N>>;
export const keysUsage = `One collection per project; run a project with its environment: zack keys run orchard -- bun run dev
zack keys set [COLLECTION/]NAME | import <file> --collection COLLECTION [--overwrite] | run <collection | collection/NAME | NAME…> -- <program> | run [COLLECTION/]NAME --file <new path> | reveal [COLLECTION/]NAME`;
/** What each local subcommand does, for `zack keys <action> --help`. */
export const keysHelp: Record<string, string> = {
  set: `Usage: zack keys set [COLLECTION/]NAME
Store a value under NAME. Type it at the hidden prompt or pipe it in; it never goes on the command line.
A name is unique within its collection, so every project keeps its own DATABASE_URL. Without a collection, a new name goes to your personal one.

Example: zack keys set orchard/DATABASE_URL`,
  import: `Usage: zack keys import FILE --collection COLLECTION [--overwrite]
Read a project's .env on this machine into its collection in one step: one collection per project.
Shows the names, never the values. Names the collection already has need --overwrite; other collections are never touched.

Example: zack keys import .env --collection orchard`,
  run: `Usage: zack keys run COLLECTION -- PROGRAM [ARGS…]
       zack keys run COLLECTION/NAME… -- PROGRAM [ARGS…]
       zack keys run [COLLECTION/]NAME --file NEW_PATH
Run a project with its environment: PROGRAM starts with every approved value of the collection under its real name.
Name single keys as collection/NAME; a bare NAME works while only one granted collection has it.
--file writes one value to a new file (mode 600). Exact values in the program's output are shown as [hidden].
Ask first with zack keys request orchard --reason … --minutes ….

Example: zack keys run orchard -- bun run dev`,
  reveal: `Usage: zack keys reveal [COLLECTION/]NAME
Print one value for you, a person with access. The reveal is recorded. Agents use zack keys run instead.

Example: zack keys reveal orchard/DATABASE_URL`,
};
async function privateInput() {
  if (!process.stdin.isTTY) {
    const chunks: Buffer[] = [];
    let size = 0;
    for await (const chunk of process.stdin) {
      const b = Buffer.from(chunk);
      size += b.length;
      if (size > 8194) throw new Usage("Limit the value to 8192 bytes.");
      chunks.push(b);
    }
    return Buffer.concat(chunks)
      .toString()
      .replace(/\r?\n$/, "");
  }
  const reader = createInterface({
    input: process.stdin,
    output: new Writable({
      write(_chunk, _encoding, done) {
        done();
      },
    }),
    terminal: true,
  });
  process.stderr.write("Value (hidden): ");
  try {
    return await reader.question("");
  } finally {
    reader.close();
    process.stderr.write("\n");
  }
}
// Latin-1 maps each byte to one character, preserving binary output and split UTF-8.
function maskKeys(values: string[]) {
  const keys = values
    .map((v) => Buffer.from(v).toString("latin1"))
    .sort((a, b) => b.length - a.length);
  // Search for initial bytes only, so large keys never become large regexes.
  const starts = [...new Set(keys.map((k) => k.charCodeAt(0)))];
  const pattern = new RegExp(
    starts.map((code) => `\\x${code.toString(16).padStart(2, "0")}`).join("|"),
    "g",
  );
  let pending = "";
  function redact(data: string, final: boolean) {
    let output = "";
    let offset = 0;
    pattern.lastIndex = 0;
    for (let match = pattern.exec(data); match; match = pattern.exec(data)) {
      const i = match.index;
      output += data.slice(offset, i);
      // Hold only a possible unfinished match, at most longest-key length minus one.
      if (
        !final &&
        data.length - i < keys[0].length &&
        keys.some(
          (k) => k.length > data.length - i && k.startsWith(data.slice(i)),
        )
      ) {
        pending = data.slice(i);
        return output;
      }
      const key = keys.find((k) => data.startsWith(k, i));
      output += key ? "[hidden]" : match[0];
      if (key) pattern.lastIndex = i + key.length;
      offset = pattern.lastIndex;
    }
    pending = "";
    return output + data.slice(offset);
  }
  return async function* (source: Readable | AsyncIterable<Buffer>) {
    for await (const chunk of source) {
      const output = redact(pending + chunk.toString("latin1"), false);
      if (output) yield Buffer.from(output, "latin1");
    }
    if (pending) yield Buffer.from(redact(pending, true), "latin1");
  };
}

/**
 * Whether a SIGINT or SIGQUIT came from the terminal. A terminal signals
 * its whole foreground process group, which the program shares with zack,
 * so the program already has it. Otherwise (no terminal, or zack running in
 * the background) the signal reached zack alone, as an agent harness sends
 * it, and zack passes it on. `stat` is /proc/self/stat; without it (macOS,
 * Windows) a terminal keeps the old rule of not forwarding.
 */
export function fromTerminal(tty: boolean, stat: string | null) {
  if (!tty) return false;
  if (!stat) return true;
  // After "(command) ": state ppid pgrp session tty_nr tpgid …
  const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
  return fields[2] === fields[5];
}
function terminalSent() {
  let stat: string | null = null;
  try {
    stat = readFileSync("/proc/self/stat", "utf8");
  } catch {}
  return fromTerminal(
    Boolean(process.stdin.isTTY || process.stderr.isTTY),
    stat,
  );
}

const exists = (path: string) =>
  access(path).then(
    () => true,
    () => false,
  );

/**
 * One value into a new file: complete, mode 600, or not at all. It is
 * written to a hidden file beside the target and linked into place only
 * when whole; an interrupt or error removes the hidden file.
 */
async function keyFile(call: Call, name: string, file: string) {
  // A whole collection is many values; check before anything is fetched.
  // Variable names are uppercase, collections and aliases lowercase.
  if (
    /^[a-z0-9][a-z0-9-]*$/.test(name) &&
    (/^personal-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(
      name,
    ) ||
      (await call("key.list", { query: name })).some(
        (b) => b.collection === name,
      ))
  )
    throw new Usage(
      `${name} is a collection; --file writes one value. Name one as ${name}/NAME.`,
    );
  if (await exists(file))
    throw new Error(
      `${file} exists. Choose a new path; zack never overwrites a file with a key.`,
    );
  const temp = join(
    dirname(file),
    `.${basename(file)}.zack-${randomBytes(6).toString("hex")}`,
  );
  let created = false;
  const discard = () => {
    if (!created) return;
    created = false;
    try {
      unlinkSync(temp);
    } catch {}
  };
  const signals: NodeJS.Signals[] =
    process.platform === "win32"
      ? ["SIGINT", "SIGTERM"]
      : ["SIGINT", "SIGTERM", "SIGHUP"];
  const stop = (signal: NodeJS.Signals) => {
    discard();
    process.exit(128 + constants.signals[signal]);
  };
  for (const signal of signals) process.on(signal, stop);
  try {
    const result = await call("key.fetch", {
      names: [name],
      machine: hostname(),
    });
    const values = Object.values(result.values ?? {});
    if (values.length > 1)
      throw new Usage(
        `${name} holds ${values.length} values; --file writes one. Name one as collection/NAME.`,
      );
    const value = values[0];
    if (value === undefined)
      throw new Error("The requested values are unavailable.");
    const output = await open(temp, "wx", 0o600);
    created = true;
    try {
      await output.writeFile(value);
      await output.sync();
    } finally {
      await output.close();
    }
    try {
      // A hard link fails if the target appeared meanwhile.
      await link(temp, file);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code !== "EPERM" && code !== "ENOTSUP" && code !== "EXDEV")
        throw error;
      if (await exists(file))
        throw new Error(`${file} exists. Choose a new path.`);
      // Filesystems without hard links: a rename is still all or nothing.
      await rename(temp, file);
      created = false;
    }
    return 0;
  } finally {
    discard();
    for (const signal of signals) process.off(signal, stop);
  }
}

export async function runKey(
  call: Call,
  names: string[],
  command: string[],
  file?: string,
) {
  if (
    !names.length ||
    !!file === !!command.length ||
    (file && names.length !== 1)
  )
    throw new Usage(keysUsage);
  if (file) return keyFile(call, names[0], file);
  const result = await call("key.fetch", { names, machine: hostname() });
  if (!result.values) throw new Error("The requested values are unavailable.");
  if (Object.values(result.values).some((value) => value.includes("\0")))
    throw new Error(
      "A value contains a NUL byte and cannot enter a process environment.",
    );
  const env = { ...process.env, ...result.values };
  delete env.ZACK_REQUEST_SECRET_KEY;
  delete env.ZACK_PREVIOUS_REQUEST_SECRET_KEY;
  const child = spawn(command[0], command.slice(1), {
    env,
    stdio: ["inherit", "pipe", "pipe"],
  });
  // Ctrl-C and Ctrl-\ from a terminal already reach the program, which
  // shares zack's process group; passing them on would deliver them twice.
  // A harness signals zack's pid alone, so then they are passed on
  // (fromTerminal). SIGTERM and SIGHUP always go to this pid alone.
  const interrupts: NodeJS.Signals[] =
    process.platform === "win32" ? ["SIGINT"] : ["SIGINT", "SIGQUIT"];
  const forwarded: NodeJS.Signals[] =
    process.platform === "win32" ? ["SIGTERM"] : ["SIGHUP", "SIGTERM"];
  const interrupt = (signal: NodeJS.Signals) => {
    if (!terminalSent()) child.kill(signal);
  };
  const forward = (signal: NodeJS.Signals) => {
    child.kill(signal);
  };
  for (const signal of interrupts) process.on(signal, interrupt);
  for (const signal of forwarded) process.on(signal, forward);
  try {
    const values = Object.values(result.values);
    const [[code, signal]] = await Promise.all([
      once(child, "close"),
      pipeline(child.stdout, maskKeys(values), process.stdout, {
        end: false,
      }),
      pipeline(child.stderr, maskKeys(values), process.stderr, {
        end: false,
      }),
    ]);
    if (signal) return signal as NodeJS.Signals;
    return Number(code ?? 1);
  } catch {
    child.kill();
    throw new Error("Could not run the program or forward its output.");
  } finally {
    for (const signal of interrupts) process.off(signal, interrupt);
    for (const signal of forwarded) process.off(signal, forward);
  }
}
export async function localKeys(credentials: Credentials, args: string[]) {
  const url = new URL(credentials.url);
  if (
    url.protocol !== "https:" &&
    !(
      url.protocol === "http:" &&
      ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)
    )
  )
    throw new Usage("Connect to Zack over HTTPS.");
  const call: Call = (name, input) =>
    invoke(credentials, name, input) as Promise<OpOutput<typeof name>>;
  const [action, ...rest] = args;
  if (action === "run") {
    const split = rest.indexOf("--");
    if (split > 0 && split < rest.length - 1) {
      const status = await runKey(
        call,
        rest.slice(0, split),
        rest.slice(split + 1),
      );
      if (typeof status === "number") process.exitCode = status;
      else {
        process.exitCode = 128 + constants.signals[status];
        process.kill(process.pid, status);
      }
      return;
    }
    if (rest.length === 3 && rest[1] === "--file" && rest[2] !== "-") {
      await runKey(call, [rest[0]], [], rest[2]);
      return;
    }
    throw new Usage(keysUsage);
  }
  if (
    rest.some(
      (arg) => arg === "--credential" || arg.startsWith("--credential="),
    )
  )
    throw new Usage(
      "A value never goes on the command line, where shell history keeps it. Type it at the hidden prompt or pipe it in: zack keys set NAME < value.txt",
    );
  const [target, ...flags] = rest;
  if (!target || target.startsWith("-"))
    throw new Usage(keysHelp[action] ?? keysUsage);
  let bundle: string | undefined,
    overwrite = false;
  for (let i = 0; i < flags.length; i++) {
    // --bundle is the older word for --collection.
    if (
      (flags[i] === "--collection" || flags[i] === "--bundle") &&
      flags[i + 1] &&
      !bundle
    ) {
      bundle = flags[++i];
      continue;
    }
    if (flags[i] === "--overwrite" && action === "import") {
      overwrite = true;
      continue;
    }
    throw new Usage(keysHelp[action] ?? keysUsage);
  }
  if (action === "set") {
    const saved = await call("key.set", {
      name: target,
      bundle,
      credential: await privateInput(),
    });
    if ("name" in saved)
      console.log(
        saved.version > 1
          ? `Saved a new value for ${saved.name} (version ${saved.version}). Programs get it from their next start.`
          : `Saved ${saved.name}.`,
      );
    return;
  }
  if (action === "reveal") {
    const reply = await call("key.reveal", {
      name: target,
      bundle,
      intent: "reveal",
      machine: hostname(),
    });
    if (reply.value !== undefined) process.stdout.write(`${reply.value}\n`);
    return;
  }
  if (action === "import") {
    const source = await open(target, "r").catch((error) => {
      if (error?.code === "ENOENT")
        throw new Usage(`File not found: ${target}`);
      throw new Usage(`Cannot read ${target}.`);
    });
    let content: string;
    try {
      if ((await source.stat()).size > 1024 * 1024)
        throw new Usage("Use a file smaller than one MiB.");
      content = await source.readFile("utf8");
    } finally {
      await source.close();
    }
    const parsed = parseEnvBlock(content);
    if (parsed.invalid.length)
      throw new Usage(
        `Rename ${parsed.invalid.join(", ")} in the file: names use uppercase letters, digits and underscores, like SPEECH_KEY. Nothing was imported.`,
      );
    const entries = parsed.entries.map(({ name, value }) => ({
      name,
      credential: value,
    }));
    if (!entries.length || entries.length > 100)
      throw new Usage(
        !entries.length && parsed.empty.length
          ? `Skipped empty: ${parsed.empty.join(", ")}. Nothing to import.`
          : "Import one to 100 names.",
      );
    const catalog = await call("key.list", bundle ? { query: bundle } : {});
    const existing: string[] = [];
    for (const e of entries) {
      if (
        catalog.some(
          (b) =>
            (!bundle || b.collection === bundle) &&
            b.variables.includes(e.name),
        ) &&
        (await call("key.versions", { name: e.name, bundle })).length
      )
        existing.push(e.name);
    }
    if (existing.length && !overwrite)
      throw new Usage(
        `${existing.join(", ")} already exist. Nothing was imported. Repeat with --overwrite to replace them.`,
      );
    const saved = await call("key.import", { entries, bundle, overwrite });
    const names = Array.isArray(saved) ? saved.map((e) => e.name) : [];
    console.log(
      `Saved ${names.join(", ")}${bundle ? ` in collection ${bundle}` : ""}.${existing.length ? ` Replaced: ${existing.join(", ")}.` : ""}${parsed.empty.length ? ` Skipped empty: ${parsed.empty.join(", ")}.` : ""}`,
    );
    return;
  }
  throw new Usage(keysUsage);
}
