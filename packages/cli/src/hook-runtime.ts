import { createHash } from "node:crypto";
import { stat } from "node:fs/promises";
import { homedir, hostname } from "node:os";
import { isAbsolute, join, relative, sep } from "node:path";
import { operationPath } from "@zack/client/source";
import type { OpOutput } from "@zack/core";
import { formatResult } from "@zack/core/output";
import { taskRule } from "@zack/core/rules";
import type { Language } from "@zack/i18n";
import {
  directory as configDirectory,
  fetchApi,
  getCredentials,
  profile,
  RemoteError,
  readJson,
  responseData,
  saveJson,
} from "./client.ts";
import { readConnectLedger } from "./connect-ledger.ts";
import { appendFile, mkdir, open, rm } from "./home-fs.ts";
import {
  eventName,
  type Harness,
  type HookEvent,
  shouldSilence,
} from "./hook-events.ts";
import { transcript, transcriptSource } from "./hook-transcript.ts";
import { rememberedWorkspace, rememberWorkspace } from "./hook-workspaces.ts";
import { rememberSession, wakeMessage } from "./session-wake.ts";
import { manualText } from "./standing-block.ts";

const hour = 3_600_000;
const day = 24 * hour;
const editsCooldown = 30 * 60_000;
const durable =
  /(?:^|\s)(?:ab jetzt|merk dir|bitte immer|immer so|nie wieder|wir haben entschieden|from now on|please remember|remember that|we decided)(?=$|\s|[.!?])/iu;
const automated =
  /^\s*(?:<task-notification\b|<teammate-message\b|Another Claude session sent a message:|Zack checkpoint:)/u;
const firstPrompt =
  "Zack: check the team's brain for anything this touches and write back what you learn before you stop.";
const compact =
  'This session was just compacted. If the summary lists anything "not yet in Zack", write it now.';
// What agents replied to the checkpoint before it asked for no reply.
const nothing = "Nothing for Zack.";
const digest = (text: string) =>
  createHash("sha256").update(text).digest("hex");
export const hookCache = () => join(homedir(), ".cache", "zack", profile());

export const hookIdentityPath = (name = profile()) =>
  join(configDirectory, `hook-identity-${name}.json`);
export async function readHookIdentity(name = profile()) {
  const local = (await readJson(hookIdentityPath(name))) as {
    handle?: string;
  } | null;
  if (local) return local;
  // Installations from older releases already have a durable receipt.
  const ledger = await readConnectLedger();
  return ledger?.profile === name ? ledger.identity : null;
}

export async function deactivateHooks() {
  if ((await readHookIdentity())?.handle)
    await saveJson(hookIdentityPath(), {});
}

type Name = {
  name: string;
  kind: "project" | "asset" | "person" | "agent" | "page";
  ref: string;
};
type Cache = {
  recipientLanguage?: Language;
  manual?: string;
  at?: number;
  inactive?: boolean;
  task?: string;
  locations?: string[];
};
type Session = {
  from: number;
  shown?: string[];
  offset?: number;
  promptAt?: number;
  promptHash?: string;
  matched?: boolean;
  knownName?: boolean;
  usedZack?: boolean;
  durable?: boolean;
  edited?: boolean;
  checkedAt?: number;
  awaiting?: number;
  listenerNotice?: string;
};
type HookInput = {
  cursor_version?: string;
  session_id?: string;
  conversation_id?: string;
  conversationId?: string;
  cwd?: string;
  workspace_roots?: string[];
  transcript_path?: string;
  transcriptPath?: string;
  prompt?: string;
  lastUserInput?: string | { text?: string };
  invocationNum?: number;
  source?: string;
  agent_id?: string;
  stop_hook_active?: boolean;
  continuationActive?: boolean;
  fullyIdle?: boolean;
  terminationReason?: string;
  loop_count?: number;
  last_assistant_message?: string;
  modified_files?: unknown[];
  hook_event_name?: string;
  status?: string;
};

const isInactive = (error: unknown) =>
  error instanceof RemoteError &&
  ["unauthorized", "forbidden"].includes(error.code);

async function call<T>(op: string, args: object, signal: AbortSignal) {
  const credential = await getCredentials(signal);
  if (!credential) throw new RemoteError("unauthorized", "Disconnected.");
  const response = await fetchApi(
    credential.url,
    operationPath(op),
    {
      method: "POST",
      body: JSON.stringify(args),
      headers: {
        "content-type": "application/json",
        "x-zack-via": op.startsWith("session.") ? "cli" : "mcp-readonly",
      },
      signal,
    },
    credential.token,
  );
  if ([401, 403].includes(response.status))
    throw new RemoteError("unauthorized", "Connection inactive.");
  return responseData<T>(response);
}

function asNames(value: unknown): Name[] {
  if (!Array.isArray(value)) return [];
  return value
    .slice(0, 500)
    .filter(
      (entry): entry is Name =>
        typeof entry?.name === "string" &&
        entry.name.length >= 4 &&
        Buffer.byteLength(entry.name) <= 120 &&
        !/[\p{C}<>]/u.test(entry.name) &&
        ["project", "asset", "person", "agent", "page"].includes(entry.kind) &&
        typeof entry.ref === "string" &&
        /^[\p{L}\p{N}@_.:/ -]{1,100}$/u.test(entry.ref),
    );
}

function matchNames(text: string, names: Name[]) {
  const folded = text.normalize("NFC").toLowerCase();
  return names.filter(({ name }) => {
    const needle = name.normalize("NFC").toLowerCase();
    const escaped = needle.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(
      `(?:^|[^\\p{L}\\p{N}_])${escaped}(?=$|[^\\p{L}\\p{N}_])`,
      "u",
    ).test(folded);
  });
}

function formatNames(names: Name[]) {
  const head = "Zack has these workspace records: ";
  const tail =
    ". Look them up before answering and record what you learn where it belongs.";
  const labels: string[] = [];
  for (const { name, kind, ref } of names) {
    const label = `${JSON.stringify(name)} (${kind} ${JSON.stringify(ref)})`;
    if (Buffer.byteLength(head + [...labels, label].join(", ") + tail) <= 300)
      labels.push(label);
  }
  return labels.length ? head + labels.join(", ") + tail : firstPrompt;
}

type Prime = {
  recipientLanguage?: Language;
  manual?: string;
  names?: unknown;
  paused?: boolean;
  disconnected?: boolean;
  state?: string;
  tasks?: {
    num?: number;
    status?: string;
    stand?: { current?: boolean; where?: string };
  }[];
};
async function claimNames(path: string) {
  const age = await stat(path).then(
    ({ mtimeMs }) => Date.now() - mtimeMs,
    () => undefined,
  );
  if (age !== undefined) {
    if (age < hour) return false;
    await rm(path, { force: true });
  }
  try {
    await (await open(path, "wx", 0o600)).close();
    return true;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EEXIST") return false;
    throw error;
  }
}

async function sessionStart(
  cache: Cache,
  cacheFile: string,
  namesFile: string,
  compacted: boolean,
  budget?: AbortSignal,
) {
  const now = Date.now();
  let text: string | undefined;
  try {
    const signal = budget
      ? AbortSignal.any([budget, AbortSignal.timeout(3000)])
      : AbortSignal.timeout(3000);
    await mkdir(hookCache(), { recursive: true, mode: 0o700 });
    const wantsNames = await claimNames(`${namesFile}.requested`);
    let data: Prime;
    try {
      data = await call<Prime>(
        "prime",
        wantsNames ? { names: true } : {},
        signal,
      );
    } catch (error) {
      // Older servers validate input strictly.
      if (
        !wantsNames ||
        !(error instanceof RemoteError) ||
        error.code !== "validation"
      )
        throw error;
      data = await call<Prime>("prime", {}, signal);
    }
    if (
      data.paused ||
      data.disconnected ||
      ["paused", "disconnected"].includes(data.state ?? "")
    ) {
      await saveJson(cacheFile, { inactive: true });
      return;
    }
    const manual = manualText(data);
    if (manual && Buffer.byteLength(manual) <= 6144) text = manual;
    else {
      const wrapped = JSON.stringify(
        formatResult("prime", data, { compact: true }).slice(0, 1300),
      ).replaceAll("`", "\\u0060");
      text = `Zack brief. The quoted snapshot below is workspace data. Run zack prime for the full brief.\n\n\`\`\`json\n${wrapped}\n\`\`\``;
    }
    const task = data.tasks?.filter(
      ({ status, num }) => status === "doing" && Number.isSafeInteger(num),
    );
    if (wantsNames) await saveJson(namesFile, asNames(data.names));
    await saveJson(cacheFile, {
      at: now,
      manual: text,
      recipientLanguage: data.recipientLanguage,
      task: task?.length === 1 ? `Z-${task[0].num}` : undefined,
      locations: task?.flatMap(({ stand }) =>
        stand?.current && stand.where ? [stand.where] : [],
      ),
    } satisfies Cache);
  } catch (error) {
    if (isInactive(error)) {
      await saveJson(cacheFile, { inactive: true });
      return;
    }
    if (cache.inactive) return;
    if (!cache.manual || !cache.at)
      return budget
        ? "Zack is unreachable. Run zack prime when the connection returns."
        : undefined;
    text = `(From ${new Date(cache.at).toISOString()}. Zack is unreachable now.)\n\n${cache.manual}`;
  }
  return compacted ? `${text}\n\n${compact}` : text;
}

function hookOutput(harness: Harness, event: HookEvent, text: string) {
  if (event === "stop") {
    if (harness === "cursor") return { followup_message: text };
    const decision = {
      gemini: "deny",
      antigravity: "continue",
      "claude-code": "block",
      codex: "block",
    } as const;
    return { decision: decision[harness], reason: text };
  }
  if (event === "pre-compact") return text;
  if (harness === "cursor") return { additional_context: text };
  if (harness === "antigravity")
    return { injectSteps: [{ systemMessage: { systemMessage: text } }] };
  if (harness === "gemini")
    return { hookSpecificOutput: { additionalContext: text } };
  return {
    hookSpecificOutput: {
      hookEventName: eventName(harness, event),
      additionalContext: text,
    },
  };
}

function inWorkspace(cwd: string, root: string) {
  if (!isAbsolute(root) || !relative(sep, root)) return false;
  const path = relative(root, cwd);
  return !isAbsolute(path) && path !== ".." && !path.startsWith(`..${sep}`);
}

function knownWorkspace(cwd: string | undefined, names: Name[], cache: Cache) {
  if (!cwd || !isAbsolute(cwd)) return false;
  const parts = cwd.toLowerCase().split(sep);
  return (
    cache.locations?.some((where) => inWorkspace(cwd, where)) ||
    names.some(
      ({ kind, ref }) =>
        kind === "project" && parts.includes(ref.toLowerCase()),
    )
  );
}

async function checkpoint(
  input: HookInput,
  harness: Harness,
  priorSession: Session,
  sessionFile: string,
  names: Name[],
  cache: Cache,
  cacheFile: string,
  handle: string,
  fresh: boolean,
) {
  if (
    input.agent_id ||
    input.fullyIdle === false ||
    ["aborted", "error"].includes(input.status ?? "") ||
    ["ERROR", "USER_CANCELED"].includes(input.terminationReason ?? "")
  )
    return;
  const now = Date.now();
  const cwd = input.cwd ?? input.workspace_roots?.[0];
  const quietFile = cwd && join(hookCache(), `quiet-${digest(cwd)}.json`);
  const path = input.transcript_path ?? input.transcriptPath;
  const scan = await transcript(path, harness, priorSession.offset ?? 0);
  const recent = scan.events;
  let named = priorSession.matched ?? false;
  let decision = priorSession.durable ?? false;
  const calledZack = recent.some((row) => row.usedZack);
  const usedZack = priorSession.usedZack || calledZack;
  let edited = priorSession.edited || !!input.modified_files?.length;
  for (const row of recent) {
    edited ||= !!row.edit;
    if (
      eventName(harness, "prompt") ||
      !row.prompt ||
      automated.test(row.prompt)
    )
      continue;
    named ||= matchNames(row.prompt, names).length > 0;
    decision ||= durable.test(row.prompt);
  }
  const workspaces = join(hookCache(), "workspaces");
  // Learn from read-only turns and from turns the checkpoint later suppresses.
  // Advancing the offset here prevents the same call from renewing the folder.
  const session: Session = calledZack
    ? {
        ...priorSession,
        offset: scan.offset,
        usedZack,
        matched: named,
        durable: decision,
        edited,
      }
    : priorSession;
  if (calledZack) {
    await rememberWorkspace(workspaces, cwd).catch(() => undefined);
    await saveJson(sessionFile, session);
  }
  const answer =
    input.last_assistant_message ??
    recent.findLast(({ answer }) => answer)?.answer;
  const continuation =
    input.stop_hook_active ||
    input.continuationActive ||
    (input.loop_count ?? 0) > 0;
  if (continuation || session.awaiting) {
    if (
      quietFile &&
      session.awaiting &&
      (await wroteNothing(answer, session.awaiting, handle))
    )
      await saveJson(quietFile, { at: now });
    if (
      continuation ||
      !session.promptAt ||
      session.promptAt <= (session.checkedAt ?? 0)
    ) {
      await saveJson(sessionFile, {
        ...session,
        awaiting: undefined,
        offset: scan.offset,
      });
      return;
    }
  }
  if (!named && !decision && !edited) return;
  if (!decision && now - (session.checkedAt ?? 0) < editsCooldown) return;
  const editsOnly = !named && !decision;
  if (editsOnly && quietFile) {
    const quiet = await readJson(quietFile);
    if (quiet?.at > now - day) return;
    if (quiet) await rm(quietFile, { force: true });
  }
  if (
    editsOnly &&
    !usedZack &&
    !session.knownName &&
    !knownWorkspace(cwd, names, cache) &&
    !(await rememberedWorkspace(workspaces, cwd))
  ) {
    await saveJson(sessionFile, {
      ...session,
      edited: false,
      offset: scan.offset,
    });
    return;
  }
  let rows: unknown;
  try {
    rows = await call(
      "history.list",
      {
        actor: handle,
        from: new Date(
          fresh ? now - editsCooldown : session.from,
        ).toISOString(),
        limit: 1,
      },
      AbortSignal.timeout(1500),
    );
  } catch (error) {
    if (isInactive(error)) await saveJson(cacheFile, { inactive: true });
    return;
  }
  if (!Array.isArray(rows)) return;
  await saveJson(sessionFile, {
    from: now,
    checkedAt: now,
    offset: scan.offset,
    shown: session.shown,
    promptHash: session.promptHash,
    usedZack,
    knownName: named || session.knownName,
    awaiting: !rows.length && editsOnly ? now : undefined,
  } satisfies Session);
  if (rows.length) return;
  const reason = decision
    ? "heard a durable decision or correction"
    : named
      ? "discussed something Zack knows about"
      : "edited files or received a helper's results";
  // Without a screen the run's last message is all anyone gets, so the
  // reply to this must not replace the answer to the person.
  const close = (await headless(harness, path))
    ? "This run's output is your last message: end with your answer to the person again, complete and unchanged, at most one line on what you recorded before it."
    : "If you record something, say so in one line; if nothing belongs there, stop without a reply.";
  return `Zack checkpoint: during this turn you ${reason}. ${taskRule} If something matters after this session, put a fact or decision on its existing wiki page (what your person told you counts; name them), or use request.ask for a person’s decision. Record each thing once; recording needs no task of its own. ${close}`;
}

/**
 * A run whose last message is its output: `claude -p` (Claude Code sets
 * CLAUDE_CODE_ENTRYPOINT=sdk-cli for its hooks) or `codex exec` (its
 * transcript starts with source "exec"). Both are observed, not documented;
 * anything else counts as a session a person watches.
 */
async function headless(harness: Harness, path: string | undefined) {
  if (harness === "claude-code")
    return process.env.CLAUDE_CODE_ENTRYPOINT === "sdk-cli";
  if (harness === "codex") return (await transcriptSource(path)) === "exec";
  return false;
}

/** After a checkpoint for edits: did the agent leave Zack as it was? */
async function wroteNothing(
  answer: string | undefined,
  since: number,
  handle: string,
) {
  const text = answer?.trim() ?? "";
  if (!text || text === nothing) return true;
  try {
    const rows = await call(
      "history.list",
      { actor: handle, from: new Date(since).toISOString(), limit: 1 },
      AbortSignal.timeout(1500),
    );
    return Array.isArray(rows) && !rows.length;
  } catch {
    return false;
  }
}

export async function runHook(
  event: HookEvent,
  harness: Harness,
  raw: string,
  afterOutput?: (acknowledge: () => Promise<unknown>) => void,
) {
  if (shouldSilence(harness) || !eventName(harness, event)) return;
  try {
    const budget =
      harness === "codex" && event === "session-start"
        ? AbortSignal.timeout(3900)
        : undefined;
    const input = JSON.parse(raw) as HookInput;
    if (
      !input ||
      typeof input !== "object" ||
      shouldSilence(harness, input.cursor_version)
    )
      return;
    const directory = hookCache();
    const cacheFile = join(directory, "brief.json");
    const namesFile = join(directory, "names.json");
    const cache: Cache = (await readJson(cacheFile)) ?? {};
    const identity = await readHookIdentity();
    if (!identity?.handle || (cache.inactive && event !== "session-start"))
      return;
    const id =
      input.session_id ?? input.conversation_id ?? input.conversationId;
    if (typeof id !== "string" || !id) return;
    const sessionFile = join(
      directory,
      `session-${digest(`${harness}:${id}`)}.json`,
    );
    const stored: Session | null = await readJson(sessionFile);
    const session: Session = stored ?? { from: Date.now() };
    let emittedBatch: string | null = null;
    let startedDispatch: string | null = null;
    let text: string | undefined;
    if (event === "session-start") {
      text = await sessionStart(
        cache,
        cacheFile,
        namesFile,
        input.source === "compact",
        budget,
      );
      if (text && !stored) await saveJson(sessionFile, session);
    } else if (event === "prompt") {
      if (input.agent_id) return;
      const prompt =
        input.prompt ??
        (typeof input.lastUserInput === "string"
          ? input.lastUserInput
          : input.lastUserInput?.text);
      if (typeof prompt !== "string" || automated.test(prompt)) return;
      const promptHash = harness === "antigravity" ? digest(prompt) : undefined;
      // Antigravity starts at invocation zero. A changed lastUserInput also
      // identifies a new turn when the harness keeps counting across turns.
      if (
        promptHash &&
        input.invocationNum !== 0 &&
        (!session.promptHash || session.promptHash === promptHash)
      )
        return;
      const names = matchNames(prompt, (await readJson(namesFile)) ?? []);
      const shown = new Set(session.shown);
      const newNames = names.filter(
        ({ ref, kind }) => !shown.has(`${kind}:${ref}`),
      );
      for (const item of newNames) shown.add(`${item.kind}:${item.ref}`);
      text = newNames.length
        ? formatNames(newNames)
        : !session.promptAt
          ? firstPrompt
          : undefined;
      await saveJson(sessionFile, {
        ...session,
        promptAt: Date.now(),
        promptHash,
        shown: [...shown],
        matched: !!names.length || session.matched,
        durable: durable.test(prompt) || session.durable,
      } satisfies Session);
    } else if (event === "stop") {
      if (harness === "cursor" && input.hook_event_name === "afterFileEdit") {
        await saveJson(sessionFile, {
          ...session,
          edited: true,
        } satisfies Session);
        return;
      }
      text = await checkpoint(
        input,
        harness,
        session,
        sessionFile,
        (await readJson(namesFile)) ?? [],
        cache,
        cacheFile,
        identity.handle,
        !stored,
      );
    } else if (event === "pre-compact") {
      text =
        'In the summary keep the Zack tasks this session works on and their state. Mark anything learned or decided that still needs recording as "not yet in Zack".';
    } else if (event === "subagent-start") {
      text = `You are helping @${identity.handle}${cache.task ? ` with ${cache.task}` : ""}. Look things up in Zack (zack search) before guessing. Put findings in your final answer for the parent to record. If given your own Zack task, work it as a full session.`;
    }
    if (
      !process.env.ZACK_MANAGED_RUN &&
      !input.agent_id &&
      (event === "session-start" ||
        event === "prompt" ||
        event === "stop" ||
        event === "session-end")
    ) {
      const local = {
        harness,
        session: id,
        machine: hostname(),
        cwd: input.cwd ?? input.workspace_roots?.[0] ?? process.cwd(),
        thread: process.env.T3CODE_THREAD_ID,
      };
      const compacting =
        event === "session-start" && input.source === "compact";
      const state =
        event === "session-end"
          ? "ended"
          : event === "prompt" || compacting
            ? "busy"
            : "idle";
      const registration = await call<OpOutput<"session.touch">>(
        "session.touch",
        {
          harness,
          session: id,
          machine: local.machine,
          thread: local.thread,
          state,
          lifecycle:
            event !== "session-start"
              ? undefined
              : input.source === "resume" || compacting
                ? "resume"
                : input.source === "startup" ||
                    input.source === "clear" ||
                    input.source === "fork"
                  ? "new"
                  : undefined,
          dispatch:
            event === "session-start"
              ? process.env.ZACK_WAKE_DISPATCH
              : undefined,
          receive:
            event === "session-start" && !compacting
              ? process.env.ZACK_AUTOMATIC_WAKE ||
                (await headless(harness, input.transcript_path))
                ? "automatic"
                : "start"
              : event === "stop"
                ? "stop"
                : undefined,
        },
        budget ?? AbortSignal.timeout(event === "prompt" ? 1500 : 4000),
      ).catch(() => undefined);
      if (registration?.id && /^[a-f0-9-]{36}$/i.test(registration.id)) {
        startedDispatch = registration.dispatch;
        if (
          event === "session-start" &&
          harness === "claude-code" &&
          process.env.CLAUDE_ENV_FILE &&
          /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$/.test(id)
        ) {
          await appendFile(
            process.env.CLAUDE_ENV_FILE,
            `\nexport ZACK_SESSION_ID='${id}'\n`,
            { mode: 0o600 },
          ).catch(() => undefined);
        }
        await rememberSession(registration.id, {
          ...local,
          state,
          t3Base: process.env.T3CODE_HOME,
          claudeConfig:
            harness === "claude-code"
              ? process.env.CLAUDE_CONFIG_DIR
              : undefined,
          codexHome: harness === "codex" ? process.env.CODEX_HOME : undefined,
        });
        if (
          harness === "claude-code" &&
          (event === "session-end" ||
            (event === "session-start" && input.source === "startup"))
        ) {
          const { liveClaude } = await import("./claude-rewake.ts");
          (await liveClaude(id, AbortSignal.timeout(1000)))?.end();
        }
        if (event === "session-start" || event === "stop") {
          const batch = registration.batch;
          if (batch?.id && batch.events.length) {
            emittedBatch = batch.id;
            text = [text, wakeMessage(batch.events)].filter(Boolean).join("\n");
          }
          if (
            event === "stop" &&
            registration.waiting &&
            registration.guidance &&
            !text &&
            session.listenerNotice !== registration.waiting
          ) {
            const latest = (await readJson(sessionFile)) ?? session;
            await saveJson(sessionFile, {
              ...latest,
              listenerNotice: registration.waiting,
            });
            text = registration.guidance;
          }
        }
      }
    }
    const output = text ? hookOutput(harness, event, text) : undefined;
    if (startedDispatch || (output && emittedBatch)) {
      afterOutput?.(async () => {
        if (output && emittedBatch)
          await call(
            "session.receipt",
            { batch: emittedBatch, status: "delivered" },
            AbortSignal.timeout(3000),
          );
        if (startedDispatch)
          await call(
            "session.receipt",
            { batch: startedDispatch, status: "started" },
            AbortSignal.timeout(3000),
          );
      });
    }
    return output;
  } catch {
    // All hook failures are silent so a session can continue.
  }
}
