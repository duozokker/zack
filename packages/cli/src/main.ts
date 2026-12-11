#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import { hostname } from "node:os";
import { createInterface } from "node:readline/promises";
import { Writable } from "node:stream";
import { setTimeout as sleep } from "node:timers/promises";
import { codePath, typesPath } from "@zack/client/source";
import {
  type Area,
  type AreaState,
  areaIds,
  disabledAreaMessage,
} from "@zack/core/area-definitions";
import type { CodeResult } from "@zack/core/code";
import { OpError } from "@zack/core/errors";
import {
  deletionUndoIds,
  formatDeletion,
  formatResult,
} from "@zack/core/output";
import { versionLabel } from "@zack/core/version";
import { availableBuiltins, isBuiltin, isFileTransfer } from "./builtins.ts";
import {
  bridgeCredentials,
  fetchApi,
  getConfig,
  getCredentials,
  getManifest,
  invoke,
  logout,
  NetworkError,
  normalizeUrl,
  profile,
  RemoteError,
  request,
  saveCredentials,
} from "./client.ts";
import { importClockify } from "./clockify.ts";
import {
  commandExample,
  commandTree,
  commandUsage,
  parseInput,
  printHelp,
  Usage,
} from "./commands.ts";
import { connectFlags } from "./connect.ts";
import { connectCommand } from "./connect-command.ts";
import {
  installConnection,
  removeConnection,
  updateStandingBlocks,
} from "./connect-install.ts";
import { doctor, wakeLines } from "./doctor.ts";
import {
  embeddedManifest,
  embeddedVersion as zackVersion,
} from "./embedded.ts";
import { embeddedNotices } from "./embedded-notices.ts";
import { worker } from "./executor.ts";
import { open } from "./home-fs.ts";
import {
  type Harness,
  type HookEvent,
  harnesses,
  hookEvents,
  shouldSilence,
} from "./hook-events.ts";
import { deactivateHooks, runHook } from "./hook-runtime.ts";
import { changeHooks, isHarness, reportHook } from "./hooks.ts";
import { keysHelp, keysUsage, localKeys } from "./keys.ts";
import {
  completions,
  download,
  openBrowser,
  streamEvents,
  taskUrl,
  update,
  upload,
  watch,
} from "./local.ts";
import { runManaged } from "./managed-runner.ts";
import { importOutline } from "./outline.ts";
import { manageRunner } from "./runner-service.ts";
import { getCredential } from "./secrets.ts";
import { signalReference, wakeMessage } from "./session-wake.ts";
import { runSkillsCommand } from "./skills-command.ts";
import { manualText } from "./standing-block.ts";
import {
  focusedWaitCommand,
  sessionResume,
  waitForAgent,
  waitForFocusedAnswer,
} from "./wait.ts";
import { mapProject, work } from "./work.ts";

async function stdin(max = 10 * 1024 * 1024) {
  let text = "";
  process.stdin.setEncoding("utf8");
  for await (const chunk of process.stdin) {
    text += chunk;
    if (Buffer.byteLength(text) > max)
      throw new Usage("Input exceeds the allowed size.");
  }
  return text;
}

function display(value: unknown): string {
  if (value === null || value === undefined) return "No result.";
  if (Array.isArray(value))
    return value.length ? value.map(display).join("\n") : "No items.";
  if (typeof value !== "object") return String(value);
  const item = value as Record<string, unknown>;
  if (typeof item.token === "string") return item.token;
  if (typeof item.num === "number")
    return `${"stage" in item ? "I" : "Z"}-${item.num}  ${item.title ?? ""}${item.stage || item.status ? `  [${item.stage ?? item.status}]` : ""}`.trim();
  if (item.kind && item.task && typeof item.title === "string")
    return `${item.id}  ${item.kind}  Z-${item.task}  ${item.title}${item.blocker ? ` · blocked: ${item.blocker}` : ""}`;
  if (typeof item.summary === "string" && item.op)
    return `${item.id}  ${item.op}  ${item.summary}`;
  if (typeof item.handle === "string")
    return `${item.handle}  ${item.kind ?? ""}  ${item.role ?? ""}`.trim();
  return Object.entries(item)
    .filter(([, value]) => value !== null)
    .map(([key, value]) => {
      return typeof value === "object"
        ? `${key}:\n${display(value)}`
        : `${key}: ${value}`;
    })
    .join("\n");
}

function displayResult(data: unknown, text?: string) {
  if (data && typeof data === "object" && "recordedPrivately" in data) {
    const { recordedPrivately, ...rest } = data;
    if (
      recordedPrivately &&
      typeof recordedPrivately === "object" &&
      "requestId" in recordedPrivately &&
      typeof recordedPrivately.requestId === "string" &&
      "message" in recordedPrivately &&
      typeof recordedPrivately.message === "string"
    ) {
      return [
        text ?? display(rest),
        `${recordedPrivately.message} (${recordedPrivately.requestId})`,
      ]
        .filter(Boolean)
        .join("\n");
    }
  }
  return text ?? display(data);
}

let quiet = false;
let selection: string[] | undefined;
/** The arguments before "--", the only place zack reads its own flags. */
export function ownFlags(args: string[]) {
  const end = args.indexOf("--");
  return end === -1 ? args : args.slice(0, end);
}

function globals(raw: string[]) {
  const clean: string[] = [];
  for (let i = 0; i < raw.length; i++) {
    const value = raw[i];
    if (value === "--") {
      clean.push(...raw.slice(i));
      break;
    }
    if (value === "--quiet") quiet = true;
    else if (value === "--profile" || value.startsWith("--profile=")) {
      const name = value === "--profile" ? raw[++i] : value.slice(10);
      if (!name || !/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/.test(name))
        throw new Usage(
          "Supply a profile name with letters, numbers, hyphens or underscores.",
        );
      process.env.ZACK_PROFILE = name;
    } else if (value === "--select" || value.startsWith("--select=")) {
      const path = value === "--select" ? raw[++i] : value.slice(9);
      if (!path || !/^\.?[\w-]+(?:\.[\w-]+)*$/.test(path))
        throw new Usage("--select needs a dotted data field, such as 0.title.");
      selection = path.replace(/^\./, "").split(".");
    } else clean.push(value);
  }
  return clean;
}

async function untilStopped<T>(run: (signal: AbortSignal) => Promise<T>) {
  const controller = new AbortController();
  const stop = () => controller.abort();
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
  try {
    return await run(controller.signal);
  } finally {
    process.off("SIGINT", stop);
    process.off("SIGTERM", stop);
  }
}

function print(
  data: unknown,
  summary: string,
  next: string[],
  json: boolean,
  text?: string,
  ok = true,
) {
  if (ok && selection) {
    for (const key of selection) {
      data =
        data && typeof data === "object" && Object.hasOwn(data, key)
          ? (data as Record<string, unknown>)[key]
          : null;
    }
    text = undefined;
  }
  if (ok && quiet && !json) return;
  console.log(
    json
      ? JSON.stringify({ ok, data, summary, next })
      : displayResult(data, text),
  );
}

async function privateToken() {
  if (process.env.ZACK_TOKEN) return process.env.ZACK_TOKEN;
  if (!process.stdin.isTTY) return (await stdin()).trim();
  const silent = new Writable({
    write(_chunk, _encoding, done) {
      done();
    },
  });
  const reader = createInterface({
    input: process.stdin,
    output: silent,
    terminal: true,
  });
  process.stderr.write("Zack token (hidden): ");
  try {
    return (await reader.question("")).trim();
  } finally {
    reader.close();
    process.stderr.write("\n");
  }
}

/** Erasing a key cannot be undone: a person types the name, a script says --yes. */
async function confirmErase(name: string) {
  if (!process.stdin.isTTY)
    throw new Usage(
      `Erasing ${name} deletes every stored version for good. Repeat with --yes to confirm.`,
    );
  const reader = createInterface({
    input: process.stdin,
    output: process.stderr,
  });
  try {
    const answer = await reader.question(
      `Erase ${name} and every stored version for good? Programs that already read it keep working until you change it at the provider.\nType ${name} to confirm: `,
    );
    if (answer.trim() !== name) throw new Usage("Nothing was erased.");
  } finally {
    reader.close();
  }
}

function followUps(name: string, data: unknown) {
  const entry = Array.isArray(data) ? data[0] : data;
  const undo = deletionUndoIds(name, data);
  if (undo) return undo.map((id) => `zack history revert ${id}`);
  if (name === "prime") return ["zack next", "zack inbox list"];
  if (name === "task.next" && !entry)
    return ["zack task list --status todo", "zack inbox list"];
  if (name.startsWith("task.") && entry && typeof entry.num === "number") {
    const id = `Z-${entry.num}`;
    if (name === "task.next")
      return [`zack claim ${id}`, `zack task get ${id}`];
    return [`zack task get ${id}`, `zack comment list ${id}`];
  }
  if (name.startsWith("idea.") && entry && typeof entry.num === "number") {
    const id = `I-${entry.num}`;
    return [
      `zack idea get ${id}`,
      `zack experiment start ${id} markt-wettbewerbscheck`,
    ];
  }
  if (name.startsWith("doc.") && entry && typeof entry.slug === "string")
    return [`zack doc get ${entry.slug}`, `zack doc history ${entry.slug}`];
  return ["zack prime --since last", "zack commands --json"];
}

function dispatchRunCommand(action: string | undefined) {
  return (
    action !== undefined &&
    embeddedManifest.some(({ name }) => name === `run.${action}`)
  );
}

async function main(argv: string[]) {
  if (argv[0] === "__zack-install-connection") {
    globals(argv.slice(2));
    const { identity, harnesses: targets, deadline } = JSON.parse(argv[1]);
    if (!Array.isArray(targets) || targets.some((h) => !harnesses.includes(h)))
      throw new Usage("Unknown harness.");
    const setup = await installConnection(identity, targets, { deadline });
    console.log(JSON.stringify(setup));
    return;
  }
  if (argv[0] === "__zack-idle-claude") {
    globals(argv.slice(1));
    const input = JSON.parse(await stdin(1024 * 1024));
    if (
      !input.agent_id &&
      !process.env.ZACK_AUTOMATIC_WAKE &&
      !process.env.ZACK_MANAGED_RUN &&
      !process.env.T3CODE_THREAD_ID &&
      typeof input.session_id === "string"
    )
      await (await import("./claude-rewake.ts")).claudeWakeHook(
        input.session_id,
      );
    return;
  }
  if (argv[0] === "__zack-refresh-blocks") {
    const flags = globals(argv.slice(1));
    await updateStandingBlocks(flags.includes("--if-outdated"));
    return;
  }
  if (
    argv[0] === "hook" &&
    !["install", "remove", "--help", "-h"].includes(argv[1])
  ) {
    const harness = argv[2] as Harness;
    if (
      !hookEvents.includes(argv[1] as HookEvent) ||
      !harnesses.includes(harness) ||
      shouldSilence(harness)
    )
      return;
    try {
      globals(argv.slice(3));
      void updateStandingBlocks(true, "background").catch(() => undefined);
      let acknowledge: (() => Promise<unknown>) | undefined;
      const result = await runHook(
        argv[1] as HookEvent,
        harness,
        await stdin(1024 * 1024),
        (done) => {
          acknowledge = done;
        },
      );
      if (result !== undefined) {
        const line =
          typeof result === "string" ? result : JSON.stringify(result);
        await new Promise<void>((resolve, reject) =>
          process.stdout.write(`${line}\n`, (error) =>
            error ? reject(error) : resolve(),
          ),
        );
      }
      await acknowledge?.();
    } catch {
      // Hook input, local configuration and network failures are fail-open.
    }
    return;
  }
  const harness = argv[1] ?? "";
  if (argv[0] === "__zack-request-hook" && isHarness(harness)) {
    if (shouldSilence(harness === "claude" ? "claude-code" : harness)) return;
    if (argv[2]) process.env.ZACK_PROFILE = argv[2];
    const output = await stdin()
      .then((raw) => reportHook(harness, raw))
      .catch(() => undefined);
    if (output) console.log(JSON.stringify(output));
    return;
  }
  if (argv[0] === "__run-worker" && argv.length === 2) {
    await worker(argv[1]);
    return;
  }
  const rawArgs = globals(argv);
  const globalJson = rawArgs[0] === "--json";
  const args = globalJson ? rawArgs.slice(1) : rawArgs;
  const [first, ...rest] = args;
  // The installed bridge is also the last check made by older connect clients.
  // Refresh before it answers that check: connect terminates the bridge afterwards.
  if (first === "mcp" || first === "runner")
    await updateStandingBlocks(true, "hooks").catch(() => undefined);
  const detached = first === "__zack-auto-update";
  if (!detached && !["connect", "update", "hook", "logout"].includes(first))
    void updateStandingBlocks(true, "background").catch(() => undefined);
  // Zack's own flags end at "--": after it come a program's arguments
  // (zack keys run PGPASSWORD -- psql -h db) or literal values.
  const own = ownFlags(args);
  const help =
    args.length === 0 || own.includes("--help") || own.includes("-h");
  const json = globalJson || own.includes("--json");
  if (first === "--licenses") {
    process.stdout.write(`${embeddedNotices.trimEnd()}\n`);
    return;
  }
  if (first === "--version" || first === "-V") {
    print(
      zackVersion,
      `Zack ${versionLabel(zackVersion)}`,
      ["zack doctor"],
      json,
      `Zack ${versionLabel(zackVersion)}`,
    );
    return;
  }
  if (
    first === "keys" &&
    ["run", "set", "import", "reveal"].includes(rest[0])
  ) {
    if (help) {
      console.log(keysHelp[rest[0]] ?? keysUsage);
      return;
    }
    const credentials = await getCredentials();
    if (!credentials)
      throw new RemoteError("unauthorized", "Run zack login first.");
    return localKeys(credentials, rest);
  }
  if (first === "secret" && rest[0] === "get") {
    if (rest[1] === "--help" || rest[1] === "-h") {
      console.log(
        "Usage: zack secret get <ref> --file <new path> | --env <VAR> -- <command>",
      );
      return;
    }
    const credential = await getCredentials();
    if (!credential)
      throw new RemoteError(
        "unauthorized",
        "Run zack login before fetching a credential.",
      );
    await getCredential(credential, rest.slice(1));
    return;
  }
  const discovery =
    help ||
    first === "commands" ||
    first === "completions" ||
    first === "import";
  const discoveryCredentials = discovery ? await getCredentials() : null;
  const live = discoveryCredentials
    ? await getManifest(discoveryCredentials, true)
    : embeddedManifest;
  const surface = availableBuiltins(live);
  const builtin = isBuiltin(first, rest[0]) ? surface.items[first] : undefined;
  const importKind = rest[0];
  if (first === "import") {
    if (!importKind || importKind === "--help" || importKind === "-h") {
      if (surface.items.import)
        console.log(`Usage: zack ${surface.items.import.usage}`);
      return;
    }
    const area =
      importKind === "outline"
        ? "wiki"
        : importKind === "clockify"
          ? "time"
          : undefined;
    if (area && !surface.imports.includes(importKind))
      throw new RemoteError("area_disabled", disabledAreaMessage(area, "en"));
  }
  if (help && builtin && (first !== "run" || !dispatchRunCommand(rest[0]))) {
    console.log(`Usage: zack ${builtin.usage}
${builtin.summary}

Example: ${builtin.example}`);
    return;
  }
  if (first === "hook") {
    if (rest.length !== 1 || (rest[0] !== "install" && rest[0] !== "remove"))
      return;
    const files =
      rest[0] === "remove"
        ? [...(await removeConnection(true)), ...(await changeHooks("remove"))]
        : await changeHooks("install");
    if (rest[0] === "remove") await updateStandingBlocks(true);
    console.log(files.length ? files.join("\n") : "No hook files changed.");
    if (rest[0] === "install")
      console.log("Review the Zack hook in Codex /hooks before it can run.");
    return;
  }
  if (first === "login" || first === "connect") {
    const input = rest.filter((value) => value !== "--json");
    if (first === "connect" && input.length === 1 && input[0] === "--remove") {
      const removed = await removeConnection();
      await updateStandingBlocks(true);
      print(
        removed,
        "Zack connection setup removed.",
        [],
        json,
        removed.join("\n") || "No connection setup to remove.",
      );
      return;
    }
    if (first === "login" && input.includes("--token")) {
      const others = input.filter((value) => value !== "--token");
      if (others.length !== 2 || others[0] !== "--url")
        throw new Usage(
          "Use zack login --url <origin> --token and enter the token privately.",
        );
      let url: string;
      try {
        url = normalizeUrl(others[1]);
      } catch {
        throw new Usage("Supply a valid HTTP(S) Zack URL.");
      }
      const token = await privateToken();
      if (!/^zk_[A-Za-z0-9_-]{43}$/.test(token))
        throw new Usage("Enter a Zack API token beginning with zk_.");
      const credentials = { url, token };
      const actor = await invoke(credentials, "me", {});
      await saveCredentials(credentials);
      print(
        actor,
        "Zack credentials saved.",
        ["zack doctor", "zack prime --since last"],
        json,
        `Signed in as ${display(actor)}`,
      );
      return;
    }
    await connectCommand(first, connectFlags(input), json);
    return;
  }
  if (first === "skills") {
    const result = await runSkillsCommand(rest, {
      json,
      onPlan: (planText) => console.log(planText),
    });
    print(
      result.data,
      result.summary,
      result.next,
      json,
      result.text,
      result.ok,
    );
    if (!result.ok) process.exitCode = 1;
    return;
  }
  if (first === "doctor") {
    if (rest.some((flag) => flag !== "--json"))
      throw new Usage("Use zack doctor [--json].");
    const data = await doctor();
    const summary = data.exit ? "Zack needs attention." : "Zack is ready.";
    print(
      data,
      summary,
      [data.exit ? "zack doctor" : "zack prime --since last"],
      json,
      data.checks
        .map(
          ({ ok, name, detail, fix, advisory }) =>
            `${ok ? "OK" : advisory ? "WARN" : "FAIL"} ${name} · ${detail}${fix ? ` ${fix}` : ""}`,
        )
        .join("\n"),
      !data.exit,
    );
    process.exitCode = data.exit;
    return;
  }
  if (first === "import" && (rest[0] === "clockify" || !rest[0])) {
    if (help || !rest[0]) {
      console.log(
        "Usage: zack import clockify --fetch-to <dir> | <dir> [--dry-run] [--map <file>] [--json]",
      );
      return;
    }
    const data = await importClockify(
      rest.slice(1).filter((value) => value !== "--json"),
      getCredentials,
      console.error,
    );
    const summary = data.fetch
      ? `${data.fetch.requests} requests, ${data.fetch.reused} cached responses, ${data.fetch.workspaces} workspaces.`
      : `${data.entries} time entries: ${data.counts?.created} new, ${data.counts?.updated} updated, ${data.counts?.unchanged} unchanged, ${data.counts?.staleRunning} stale timers and ${data.counts?.runningConflict} timer conflicts skipped, ${data.counts?.frozenConflict} frozen conflicts.`;
    const mappings = data.plan
      ? Object.values(data.plan)
          .flat()
          .map(
            (row) =>
              `${row.action === "create" ? "New" : "Match"}: ${row.clockifyName} → ${row.target}`,
          )
      : [];
    print(
      data,
      summary,
      [],
      json,
      [
        summary,
        ...mappings,
        ...(data.events?.length
          ? [`Undo batch event IDs: ${data.events.join(", ")}`]
          : []),
      ].join("\n"),
    );
    return;
  }
  if (first === "import") {
    if (rest[0] !== "outline")
      throw new Usage("Use zack import outline --help.");
    const data = await importOutline(
      rest.slice(1).filter((value) => value !== "--json"),
      getCredentials,
    );
    const summary = `${data.documents} docs, ${data.collections} collection roots, ${data.attachments} attachments (${data.attachmentBytes} bytes), ${data.redactions} redactions, ${data.skippedEmpty} empty skipped.`;
    const details = data.dryRun
      ? data.tree.map(
          ({ depth, title, bytes, project }, index) =>
            `${"  ".repeat(depth)}- #${index + 1} ${title.replace(/\s+/g, " ")} (${bytes} B)${project ? ` → ${project}` : ""}`,
        )
      : [
          `Created ${data.created}, uploaded ${data.uploaded}, already present ${data.alreadyPresent}.`,
        ];
    print(
      data,
      summary,
      [data.dryRun ? "zack import outline --help" : "zack doc list"],
      json,
      [
        summary,
        ...details,
        ...data.uninspected.map(
          ({ name }) => `not inspected · ${name.replace(/\s+/g, " ")}`,
        ),
        ...data.locations.map(
          ({ entry, field, lines }) =>
            `Redacted #${entry} ${field}, lines ${lines.join(", ")}`,
        ),
      ].join("\n"),
    );
    return;
  }

  const prefix = args.filter(
    (arg, i) => i >= own.length || !["--help", "-h", "--json"].includes(arg),
  );
  const offline = commandTree(embeddedManifest);
  if (help) {
    const available = commandTree(live);
    if (!prefix.length) {
      console.log("Built-in commands:");
      for (const item of Object.values(surface.items))
        console.log(`  ${item.usage}  ${item.summary}`);
      console.log(
        "Global options: --profile <name>, --quiet, --select <dotted-field>, --json\n",
      );
    }
    if ((first === "request" || first === "task") && rest[0] === "wait") {
      console.log(`zack ${first} wait <id> --until-answered [--json]`);
      if (first === "task") return;
    }
    printHelp(available, prefix);
    return;
  }
  const inputArgs = rest.filter((value) => value !== "--json");
  if (first === "commands") {
    if (inputArgs.length) throw new Usage("Use zack commands [--json].");
    const available = commandTree(live);
    const entries = Object.entries(surface.items);
    const data = [
      ...entries.map(([command, info]) => ({
        command: `zack ${command}`,
        ...info,
      })),
      ...available.map((command) => ({
        command: `zack ${command.path.join(" ")}`,
        op: command.op.name,
        kind: command.op.kind,
        summary: command.op.summary,
        example: commandExample(command),
        usage: commandUsage(command),
        input: command.op.input,
        positional: command.op.cli.positional ?? [],
        defaults: command.defaults,
      })),
    ];
    print(
      data,
      `${data.length} commands.`,
      ["zack prime --since last"],
      json,
      data.map(({ example, summary }) => `${example}  ${summary}`).join("\n"),
    );
    return;
  }
  if (first === "completions") {
    if (inputArgs.length !== 1)
      throw new Usage("Use zack completions bash|zsh|fish|pwsh.");
    const script = completions(
      inputArgs[0],
      commandTree(live),
      Object.keys(surface.items),
      surface.imports,
    );
    print(script, "Shell completions.", [], json, script);
    return;
  }
  if (first === "types") {
    if (inputArgs.length) throw new Usage("Use zack types.");
    const { url } = await getConfig();
    if (!url) throw new Usage("Set ZACK_URL or sign in with zack login.");
    const response = await fetchApi(normalizeUrl(url), typesPath);
    if (!response.ok)
      throw new Error(`Could not fetch types (HTTP ${response.status}).`);
    const declarations = await response.text();
    if (json) print(declarations, "Zack TypeScript declarations.", [], true);
    else process.stdout.write(declarations);
    return;
  }
  if (first === "logout") {
    if (inputArgs.length) throw new Usage("Use zack logout.");
    await logout();
    await deactivateHooks().catch(() => undefined);
    const env = !!process.env.ZACK_TOKEN;
    const message = env
      ? "Disconnected and removed the saved credential. ZACK_TOKEN is still set."
      : "Disconnected and removed the saved credential.";
    print(
      { profile: profile(), environmentToken: env },
      message,
      [],
      json,
      message,
    );
    return;
  }
  if (first === "open" || first === "update" || detached) {
    const { url } = await getConfig();
    if (!url) throw new Usage("Set ZACK_URL or sign in with zack login.");
    const origin = normalizeUrl(url);
    if (first === "update" || detached) {
      if (inputArgs.length) throw new Usage("Use zack update.");
      const data = await update(origin, undefined, detached);
      if (!data.updated && !detached) await updateStandingBlocks();
      if (
        data.updated &&
        spawnSync(
          process.execPath,
          [process.argv[1], "__zack-refresh-blocks", "--profile", profile()],
          { stdio: "inherit" },
        ).status !== 0
      )
        throw new Error(
          "CLI updated. Run zack update again to refresh the standing block.",
        );
      const message =
        data.note ??
        data.command ??
        (data.updated
          ? `Updated to ${data.version}.`
          : `Already on ${data.version}.`);
      print(data, message, [], json, message);
    } else {
      const refs = inputArgs.filter((value) => value !== "--url");
      if (refs.length > 1) throw new Usage("Use zack open [Z-12] [--url].");
      const link = taskUrl(origin, refs[0]);
      if (!inputArgs.includes("--url") && !json) await openBrowser(link);
      print({ url: link }, "Zack link.", [], json, link);
    }
    return;
  }
  if (first === "runner") {
    const [action, ...flags] = inputArgs;
    if (action === "start" && (!flags.length || flags.join(" ") === "--once")) {
      const credentials = await getCredentials();
      if (!credentials)
        throw new Usage("Sign in as the agent before starting the runner.");
      const data = await untilStopped((signal) =>
        runManaged(
          credentials,
          signal,
          flags.includes("--once"),
          bridgeCredentials(credentials, getCredentials),
        ),
      );
      print(data, `Runner ${data.state}.`, [], json);
      if (data.state === "updated") process.exitCode = 75;
    } else {
      if (!action || flags.length)
        throw new Usage(
          "Use zack runner install, status, remove or start [--once].",
        );
      const data = await manageRunner(action);
      print(data, data ? "Runner service." : "No runner installed.", [], json);
    }
    return;
  }
  if (first === "work" && inputArgs[0] === "map") {
    if (inputArgs.length !== 3)
      throw new Usage("Use zack work map <project> <local-repo>.");
    const data = await mapProject(inputArgs[1], inputArgs[2]);
    print(data, "Project mapped.", [], json);
    return;
  }

  const credentials = await getCredentials();
  if (first === "auth") {
    if (inputArgs.join(" ") !== "status")
      throw new Usage("Use zack auth status.");
    const config = await getConfig();
    const actor = credentials ? await invoke(credentials, "me", {}) : null;
    print(
      {
        profile: profile(),
        url: config.url,
        signedIn: !!actor,
        actor,
        source: process.env.ZACK_TOKEN
          ? "environment"
          : config.token
            ? "profile"
            : config.connected
              ? "connection"
              : null,
      },
      actor ? "Signed in." : "No active credentials.",
      [],
      json,
    );
    return;
  }
  if (!credentials)
    throw new RemoteError(
      "unauthorized",
      "Not connected to Zack.",
      "Run zack connect --url <origin> and send your human the approval link.",
    );
  if (first === "run" && !dispatchRunCommand(inputArgs[0])) {
    const dryRun = inputArgs.includes("--dry-run");
    const files = inputArgs.filter((arg) => arg !== "--dry-run");
    if (files.length > 1 || files[0]?.startsWith("--"))
      throw new Usage("Use zack run [<file>|-] [--dry-run] [--json].");
    const sourceMax = 16 * 1024;
    let code: string;
    if (files.length === 0 || files[0] === "-") {
      code = await stdin(sourceMax);
    } else {
      await using file = await open(files[0], "r");
      if (!(await file.stat()).isFile())
        throw new Usage("Provide a regular source file.");
      const buffer = Buffer.alloc(sourceMax + 1);
      let size = 0;
      while (size < buffer.length) {
        const { bytesRead } = await file.read(
          buffer,
          size,
          buffer.length - size,
        );
        if (!bytesRead) break;
        size += bytesRead;
      }
      if (size > sourceMax) throw new Usage("Program exceeds 16 KiB.");
      code = buffer.toString("utf8", 0, size);
    }
    const result = await request<CodeResult>(credentials, codePath, {
      code,
      dryRun,
    });
    print(
      result,
      result.error?.message ?? "Program finished.",
      [],
      json,
      JSON.stringify(result, null, 2),
      !result.error,
    );
    if (result.error) process.exitCode = 1;
    return;
  }
  if (first === "work") {
    const data = await untilStopped((signal) =>
      work(credentials, inputArgs, signal),
    );
    print(data, "Dispatch pass complete.", [], json);
    return;
  }
  const focused = focusedWaitCommand(first, inputArgs);
  const printListener = (result: unknown, mode: string) =>
    print(
      result,
      `${mode}. ${signalReference}`,
      [],
      json,
      `${mode}\n${signalReference}\n${JSON.stringify(result)}`,
    );
  if (focused) {
    await untilStopped((signal) =>
      waitForFocusedAnswer(
        credentials,
        focused,
        signal,
        (events) =>
          print({ events }, signalReference, [], json, wakeMessage(events)),
        printListener,
      ),
    );
    return;
  }
  if (first === "wait") {
    const resume = sessionResume(inputArgs);
    if (
      inputArgs.length &&
      (inputArgs.length !== 2 ||
        inputArgs[0] !== "--since" ||
        !/^(?:last|\d+)$/.test(inputArgs[1]))
    )
      throw new Usage("Use zack wait [--since last|CURSOR].");
    await untilStopped((signal) =>
      waitForAgent(
        credentials,
        inputArgs[1] ?? "last",
        signal,
        async (data) => {
          print(data, signalReference, [], json, wakeMessage(data.events));
        },
        printListener,
        resume,
      ),
    );
    return;
  }
  if (first === "watch") {
    if (
      inputArgs.length &&
      (inputArgs.length !== 2 || inputArgs[0] !== "--task")
    )
      throw new Usage("Use zack watch [--task Z-12] [--json].");
    await untilStopped((signal) => watch(credentials, signal, inputArgs[1]));
    return;
  }
  if (first === "file" && isFileTransfer(inputArgs[0])) {
    const [action, target, flag, output] = inputArgs;
    if (action === "upload" && target && inputArgs.length === 2) {
      const data = await upload(credentials, target);
      print(data, "File uploaded.", [], json, data.markdown);
    } else if (
      action === "get" &&
      target &&
      (inputArgs.length === 2 ||
        (inputArgs.length === 4 && flag === "--output" && output))
    ) {
      if (json && output === "-")
        throw new Usage("Use either --json or --output - for file downloads.");
      const data = await download(credentials, target, output);
      if (data) print(data, "File saved.", [], json);
    } else
      throw new Usage(
        "Use zack file upload <path> or zack file get <id> [--output <path|->].",
      );
    return;
  }
  if (first === "mcp") {
    if (
      rest.length > 1 ||
      rest.some((flag) => flag !== "--readonly" && flag !== "--code") ||
      globalJson
    )
      throw new Usage("Use zack mcp [--code | --readonly].");
    if (rest.includes("--code")) {
      const { serveCodeBridge } = await import("./code-bridge.ts");
      await serveCodeBridge(bridgeCredentials(credentials));
      return;
    }
    const [{ serveStdio }, { createZackMcp }] = await Promise.all([
      import("@modelcontextprotocol/server/stdio"),
      import("@zack/core/mcp"),
    ]);
    const readonly = rest.includes("--readonly");
    const current = bridgeCredentials(credentials);
    serveStdio(() =>
      createZackMcp(
        embeddedManifest,
        async (name, input, thread) => {
          try {
            return await invoke(
              await current(),
              name,
              input,
              readonly ? "mcp-readonly" : "mcp",
              thread,
            );
          } catch (error) {
            if (error instanceof RemoteError)
              throw new OpError(
                error.code,
                error.message,
                error.hint,
                error.details,
              );
            throw error;
          }
        },
        readonly,
        zackVersion,
        async () => {
          try {
            const areas = (await invoke(await current(), "area.list", {})) as {
              id: Area;
              enabled: boolean;
            }[];
            return Object.fromEntries(
              areas.map(({ id, enabled }) => [id, enabled]),
            ) as AreaState;
          } catch (error) {
            if (error instanceof RemoteError && error.code === "not_found")
              return Object.fromEntries(
                areaIds.map((id) => [id, true]),
              ) as AreaState;
            throw error;
          }
        },
        async () => getManifest(await current(), true),
        (changed) => {
          const controller = new AbortController();
          const watch = async () => {
            while (!controller.signal.aborted) {
              await streamEvents(
                await current(),
                controller.signal,
                (event) => {
                  if (event.entity === "workspace_area") changed();
                },
              ).catch(() => undefined);
              if (!controller.signal.aborted) {
                await sleep(2000, undefined, {
                  signal: controller.signal,
                }).catch(() => undefined);
                if (!controller.signal.aborted) changed();
              }
            }
          };
          void watch();
          return () => controller.abort();
        },
      ),
    );
    return;
  }
  const commands = commandTree(await getManifest(credentials));
  const matches = (cmd: (typeof commands)[number]) =>
    cmd.path.every((part, index) => args[index] === part);
  // A known command missing from the catalog still goes to the server, which
  // names the reason (area off, or the connection's access is too small).
  const command = commands.find(matches) ?? offline.find(matches);
  if (!command)
    throw new Usage("Unknown command. Run zack --help for available commands.");
  const erasing = command.op.name === "key.erase";
  const confirmed = erasing && own.includes("--yes");
  const { input, outputJson, out } = await parseInput(
    command,
    args
      .slice(command.path.length)
      .filter((arg) => !erasing || arg !== "--yes"),
    stdin,
  );
  const name = command.op.name;
  if (
    input.credential !== undefined &&
    !args.some((arg, index) => arg === "--input" && args[index + 1] === "-")
  )
    throw new Usage(
      "Pipe credential JSON through --input - to keep it out of command arguments.",
    );

  if (name === "prime" && input.since === undefined) input.since = "last";
  if (
    name === "key.ssh-register" &&
    typeof input.publicKey === "string" &&
    /PRIVATE KEY/i.test(input.publicKey)
  )
    throw new Usage("Private keys are prohibited. Supply only the public key.");
  if (name === "key.request") input.machine ??= hostname();
  if (name === "key.erase" && !confirmed)
    await confirmErase(String(input.name));
  if (["key.fetch", "key.reveal", "key.set", "key.import"].includes(name))
    throw new Usage(keysUsage);
  const result = await invoke(credentials, name, input);
  if (name === "session.list" && result && !Array.isArray(result)) {
    const view = result as import("@zack/core").OpOutput<"session.list">;
    const text = [...wakeLines(view), display(view.sessions)].join("\n");
    return print(
      view,
      `${view.sessions.length} sessions.`,
      [],
      globalJson || outputJson,
      text,
    );
  }
  if (out !== undefined) {
    if (
      !result ||
      typeof result !== "object" ||
      !("fileId" in result) ||
      typeof result.fileId !== "string"
    )
      throw new Error("The server did not return an export file.");
    await download(credentials, result.fileId, out);
    if (out === "-") return;
  }
  const summary = Array.isArray(result)
    ? `${result.length} results.`
    : command.op.summary;
  print(
    result,
    summary,
    followUps(name, result),
    globalJson || outputJson,
    name === "prime" ||
      name === "key.request" ||
      name === "key.status" ||
      name.startsWith("key.") ||
      name.endsWith(".get") ||
      name === "task.block" ||
      name === "request.list"
      ? ((name === "prime" ? manualText(result) : undefined) ??
          formatResult(name, result))
      : formatDeletion(name, result),
  );
}

try {
  await main(process.argv.slice(2));
} catch (error) {
  const exits: Partial<Record<RemoteError["code"], number>> = {
    unauthorized: 3,
    forbidden: 3,
    area_disabled: 3,
    not_found: 4,
    conflict: 5,
    validation: 2,
  };
  const message = error instanceof Error ? error.message : "Zack failed.";
  const hint = error instanceof RemoteError ? error.hint : undefined;
  const details = error instanceof RemoteError ? error.details : undefined;
  const next = details?.next?.map(
    ({ op, input }) =>
      `zack ${op.split(".").join(" ")} --input '${JSON.stringify(input).replaceAll("'", "'\\''")}'`,
  );
  if (ownFlags(process.argv.slice(2)).includes("--json")) {
    print(
      {
        code:
          error instanceof RemoteError
            ? error.code
            : error instanceof Usage
              ? "validation"
              : error instanceof NetworkError
                ? "network"
                : "internal",
        message,
        hint,
        ...details,
      },
      message,
      next?.length
        ? next
        : [hint ?? (error instanceof Usage ? "zack --help" : "zack doctor")],
      true,
      undefined,
      false,
    );
  } else {
    console.error(message);
    if (next?.length) for (const command of next) console.error(command);
    else if (hint && !message.includes(hint)) console.error(hint);
  }
  process.exitCode =
    error instanceof RemoteError
      ? (exits[error.code] ?? 1)
      : error instanceof Usage
        ? 2
        : error instanceof NetworkError
          ? 6
          : 1;
}
