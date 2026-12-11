import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { readFile, realpath, stat } from "node:fs/promises";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import type { LiveEvent } from "@zack/core/contract";
import {
  type Credentials,
  directory,
  fetchApi,
  installedCli,
  invoke,
  NetworkError,
  RemoteError,
  readJson,
  responseData,
  uploadFile,
} from "./client.ts";
import { type Command, commandFlags, Usage } from "./commands.ts";
import { embeddedVersion } from "./embedded.ts";
import { guardHomeWrite, rename, rm, writeFile } from "./home-fs.ts";

export async function upload(credentials: Credentials, path: string) {
  const details = await stat(path);
  if (!details.isFile()) throw new Usage("Supply a file path.");
  if (details.size > 10 * 1024 * 1024)
    throw new Usage("Files must be 10 MB or smaller.");
  const name = basename(path);
  const { id } = await uploadFile(
    credentials,
    new File([await readFile(path)], name),
  );
  const url = `${credentials.url}/api/v1/files/${id}`;
  return {
    id,
    url,
    markdown: `[${name.replace(/[[\]\\\r\n]/g, "_")}](${url})`,
  };
}

export async function download(
  credentials: Credentials,
  id: string,
  output?: string,
) {
  const response = await fetchApi(
    credentials.url,
    `/api/v1/files/${encodeURIComponent(id)}`,
    undefined,
    credentials.token,
  );
  if (!response.ok) await responseData(response);
  const bytes = Buffer.from(await response.arrayBuffer());
  if (output === "-") {
    await new Promise<void>((resolve, reject) =>
      process.stdout.write(bytes, (error) =>
        error ? reject(error) : resolve(),
      ),
    );
    return;
  }
  const header = response.headers.get("content-disposition");
  const name = header?.split("UTF-8''")[1];
  const safe = name
    ? Array.from(decodeURIComponent(name), (char) =>
        char.charCodeAt(0) < 32 || /[/\\:]/.test(char) ? "_" : char,
      ).join("")
    : id;
  const path = output ?? (safe === "." || safe === ".." ? id : safe);
  try {
    await writeFile(path, bytes, { flag: "wx" });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EEXIST")
      throw new RemoteError("conflict", `File already exists: ${path}`);
    throw error;
  }
  return { path, size: bytes.length };
}

export async function openBrowser(url: string) {
  const command =
    process.platform === "win32"
      ? "rundll32.exe"
      : process.platform === "darwin"
        ? "open"
        : "xdg-open";
  const args =
    process.platform === "win32" ? ["url.dll,FileProtocolHandler", url] : [url];
  await new Promise<void>((resolve, reject) => {
    const child = spawn(command, args, { stdio: "ignore" });
    child.once("error", reject);
    child.once("exit", (code) =>
      code === 0
        ? resolve()
        : reject(new Error("Cannot open a browser. Use zack open --url.")),
    );
  });
}

/**
 * The server this CLI was installed from (written by the installer, or by
 * the first self-update). Code and runner updates come only from there.
 */
export const pinPath = () => join(directory, "origin");
async function pinned() {
  return (await readFile(pinPath(), "utf8").catch(() => "")).trim() || null;
}

// A read transaction spans active work. Replacement needs the exclusive lock on
// the same executable across profiles and origins. Process exit releases either.
export async function executableClaim(write = false, skipBusy = false) {
  const path = await realpath(process.argv[1]);
  if (path !== (await installedCli())) return;
  const file = path + ".update.db";
  guardHomeWrite(file);
  const deadline = Date.now() + 30000;
  for (;;) {
    const db = new DatabaseSync(file);
    try {
      db.exec(
        write ? "BEGIN EXCLUSIVE" : "BEGIN; SELECT count(*) FROM sqlite_schema",
      );
      return db;
    } catch (error) {
      db.close();
      if (
        (error as { errcode?: number }).errcode !== 5 &&
        !String(error).includes("database is locked")
      )
        throw error;
      if (skipBusy || Date.now() >= deadline)
        throw new Usage(
          "Zack work or an update is already running on this computer.",
        );
      await sleep(100);
    }
  }
}

export async function update(
  url: string,
  signal?: AbortSignal,
  detached = false,
) {
  const claim = await executableClaim(true, detached);
  try {
    return await replaceRelease(url, signal, await realpath(process.argv[1]));
  } finally {
    claim?.close();
  }
}

async function replaceRelease(
  url: string,
  signal: AbortSignal | undefined,
  path: string,
): Promise<{
  version: string;
  updated: boolean;
  command?: string;
  note?: string;
}> {
  // Code comes only from the recorded server. A CLI without that record
  // (installed before it existed) does not replace itself from whichever
  // server the next prompt names.
  const from = await pinned();
  const origin = new URL(url).origin;
  const refused = {
    version: embeddedVersion,
    updated: false,
    note: `${
      from
        ? `This CLI updates only from ${from}, where it was installed`
        : "This CLI does not know which server it was installed from, so it does not update itself"
    }; to switch on purpose, write ${origin} into ${pinPath()} and run zack update.`,
  };
  if (from && from !== origin) return refused;
  const response = await fetchApi(url, "/cli/manifest.json", { signal });
  if (!response.ok)
    throw new Error("This server does not publish a CLI build.");
  const data = await response.json();
  if (
    typeof data.version !== "string" ||
    !/^\d+\.\d+\.\d+\+git\.[a-f0-9]{7,12}$/i.test(data.version) ||
    !/^[a-f0-9]{64}$/.test(data.sha256) ||
    data.bundle !== `/cli/zack-${data.version}.mjs`
  )
    throw new Error("Invalid CLI release manifest.");
  if (data.version === embeddedVersion)
    return { version: data.version, updated: false };
  const pkg = await readJson(join(dirname(path), "package.json"));
  if (basename(path) === "zack.mjs" && pkg?.bin?.zack === "./zack.mjs") {
    if (data.tarball !== `/cli/zack-${data.version}.tgz`)
      throw new Error("Invalid CLI tarball path.");
    const publicOrigin = new URL(url).origin;
    if (!/^https?:\/\/[a-z0-9.:[\]-]+$/i.test(publicOrigin))
      throw new Usage(
        "The Zack origin cannot be used in an npm install command.",
      );
    return {
      version: data.version,
      updated: false,
      command: `npm install -g '${publicOrigin}${data.tarball}'`,
    };
  }
  if (from !== origin) return refused;
  if (path !== (await installedCli()))
    throw new Usage(
      `Install the CLI with the script from ${url}/setup.md first.`,
    );
  if (
    createHash("sha256")
      .update(await readFile(path))
      .digest("hex") === data.sha256
  )
    return { version: data.version, updated: true };
  const artifact = await fetchApi(url, data.bundle, { signal });
  if (!artifact.ok) throw new Error("Could not download the CLI release.");
  const bytes = Buffer.from(await artifact.arrayBuffer());
  if (createHash("sha256").update(bytes).digest("hex") !== data.sha256)
    throw new Error("Zack checksum mismatch.");
  const temporary = `${path}.${randomUUID()}.tmp`;
  try {
    await writeFile(temporary, bytes, { flag: "wx", mode: 0o755 });
    await rename(temporary, path);
  } finally {
    await rm(temporary, { force: true });
  }
  return { version: data.version, updated: true };
}

export async function streamEvents(
  credentials: Credentials,
  signal: AbortSignal,
  onEvent: (event: LiveEvent) => void,
  onOpen?: () => void,
) {
  const stream = new AbortController();
  const combined = AbortSignal.any([signal, stream.signal]);
  const timer = setTimeout(() => stream.abort(), 40_000);
  try {
    const response = await fetch(`${credentials.url}/api/v1/stream`, {
      headers: {
        authorization: `Bearer ${credentials.token}`,
        accept: "text/event-stream",
      },
      redirect: "error",
      signal: combined,
    });
    if (!response.ok) await responseData(response);
    if (!response.body)
      throw new NetworkError("Zack returned an empty event stream.");
    onOpen?.();
    const reader = response.body
      .pipeThrough(new TextDecoderStream())
      .getReader();
    let buffer = "";
    try {
      while (!combined.aborted) {
        const { done, value } = await reader.read();
        if (done) return;
        timer.refresh();
        buffer += value;
        let end = buffer.indexOf("\n");
        while (end !== -1) {
          const line = buffer.slice(0, end);
          buffer = buffer.slice(end + 1);
          if (line.startsWith("data: ")) onEvent(JSON.parse(line.slice(6)));
          end = buffer.indexOf("\n");
        }
      }
    } finally {
      await reader.cancel().catch(() => undefined);
    }
  } finally {
    clearTimeout(timer);
  }
}

export async function watch(
  credentials: Credentials,
  signal: AbortSignal,
  task?: string,
) {
  const id = task
    ? ((await invoke(credentials, "task.get", { id: task })) as { id: string })
        .id
    : undefined;
  while (!signal.aborted) {
    try {
      await streamEvents(credentials, signal, (event) => {
        if (
          !id ||
          event.taskId === id ||
          (event.entity === "task" && event.id === id)
        )
          console.log(JSON.stringify(event));
      });
    } catch (error) {
      if (error instanceof RemoteError) throw error;
    }
    await sleep(2000, undefined, { signal }).catch(() => undefined);
  }
}

export function completions(
  shell: string,
  commands: Command[],
  builtins: string[],
  imports = ["outline"],
) {
  const groups = new Map<string, Set<string>>();
  const add = (prefix: string, values: string[]) => {
    const current = groups.get(prefix) ?? new Set<string>();
    for (const value of values) current.add(value);
    groups.set(prefix, current);
  };
  add("", [
    "--profile",
    "--help",
    "--version",
    "--json",
    "--quiet",
    "--select",
  ]);
  add(
    "",
    builtins.filter((name) => !["file", "auth"].includes(name)),
  );
  const paths = [
    ...commands.map((command) => ({
      path: command.path,
      flags: commandFlags(command),
    })),
    ...[
      "file upload",
      "file get",
      "auth status",
      ...(builtins.includes("work") ? ["work map"] : []),
      ...imports.map((name) => `import ${name}`),
    ].map((path) => ({ path: path.split(" "), flags: [] })),
  ];
  for (const { path, flags } of paths) {
    path.forEach((word, i) => {
      add(path.slice(0, i).join(" "), [word]);
    });
    add(path.join(" "), flags);
  }
  if (shell === "fish") {
    return [...groups]
      .flatMap(([prefix, words]) =>
        [...words].map((word) => {
          const match = prefix
            ? `string match -q 'zack ${prefix}*' (commandline -cp)`
            : "__fish_use_subcommand";
          return (
            'complete -c zack -n "' +
            match +
            '" ' +
            (word.startsWith("--") ? `-l ${word.slice(2)}` : `-a ${word}`)
          );
        }),
      )
      .join("\n");
  }
  const cases = [...groups]
    .map(
      ([prefix, words]) =>
        `    '${prefix}') candidates='${[...words].join(" ")}' ;;`,
    )
    .join("\n");
  if (shell === "zsh")
    return [
      "#compdef zack",
      "_zack() {",
      '  local prefix="" candidates=""',
      "  (( CURRENT > 2 )) && prefix=$words[2]",
      '  (( CURRENT > 3 )) && prefix="$prefix $words[3]"',
      '  case "$prefix" in',
      cases,
      "  esac",
      `  compadd -- \${=candidates}`,
      "}",
      "compdef _zack zack",
    ].join("\n");
  if (shell === "bash")
    return [
      "_zack() {",
      '  local prefix="" candidates=""',
      `  (( COMP_CWORD > 1 )) && prefix=\${COMP_WORDS[1]}`,
      `  (( COMP_CWORD > 2 )) && prefix="$prefix \${COMP_WORDS[2]}"`,
      '  case "$prefix" in',
      cases,
      "  esac",
      `  COMPREPLY=( $(compgen -W "$candidates" -- "\${COMP_WORDS[COMP_CWORD]}") )`,
      "}",
      "complete -F _zack zack",
    ].join("\n");
  if (shell === "pwsh") {
    const catalog = JSON.stringify(
      Object.fromEntries([...groups].map(([key, words]) => [key, [...words]])),
    );
    return [
      "Register-ArgumentCompleter -Native -CommandName zack -ScriptBlock {",
      "  param($wordToComplete, $commandAst, $cursorPosition)",
      `  $catalog = ConvertFrom-Json -AsHashtable '${catalog}'`,
      "  $before = $commandAst.ToString().Substring(0, $cursorPosition - $commandAst.Extent.StartOffset) -replace '\\S*$', ''",
      "  $prefix = (($before.Trim() -split '\\s+' | Select-Object -Skip 1 -First 2) -join ' ')",
      '  $catalog[$prefix] | Where-Object { $_ -like "$wordToComplete*" }',
      "}",
    ].join("\n");
  }
  throw new Usage("Use zack completions bash|zsh|fish|pwsh.");
}

export function taskUrl(origin: string, ref?: string) {
  const url = new URL(origin);
  if (ref) {
    if (!/^(?:Z-)?[1-9]\d{0,9}$/i.test(ref))
      throw new Usage("Supply a task number such as Z-12.");
    url.searchParams.set("t", ref.replace(/^Z-/i, ""));
  }
  return url.href;
}
