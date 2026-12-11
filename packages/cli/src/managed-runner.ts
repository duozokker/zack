import { randomUUID } from "node:crypto";
import { readFile, realpath } from "node:fs/promises";
import { homedir, hostname, userInfo } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import type { OpInput, OpName, OpOutput } from "@zack/core";
import { type Language, t } from "@zack/i18n";
import {
  type Credentials,
  invoke,
  RemoteError,
  readJson,
  saveJson,
} from "./client.ts";
import { Usage } from "./commands.ts";
import {
  desktopChecks,
  desktopIdle,
  desktopPaused,
  notifyDesktop,
} from "./desktop-runner.ts";
import { embeddedVersion } from "./embedded.ts";
import {
  blocked,
  checkoutBase,
  childEnvironment,
  git,
  missingCheckout,
  type RunResult,
  repoRoot,
} from "./executor.ts";
import { executeHarness, resolveExecutable } from "./harness.ts";
import { mkdir, writeFile } from "./home-fs.ts";
import { executableClaim, streamEvents, update } from "./local.ts";
import { redact } from "./outline-markdown.ts";
import { outputTail } from "./output-tail.ts";
import {
  localWakeExecutable,
  managedResumePrompt,
  wakeLocalSessions,
} from "./session-wake.ts";
import { changeSkillSet, inspectSkillSet } from "./skill-set.ts";
import { runT3Turn, stopT3Turn, t3Client } from "./t3-runner.ts";
import { trustedHttp } from "./trusted-http.ts";
import { claimRunner, runnerPrompt } from "./work.ts";
import {
  runnerConfig,
  serviceStatePath,
  taskDirectory,
  within,
  workerHome,
} from "./worker-config.ts";

export type RunnerStatus = {
  pid: number;
  user: string;
  since: string;
  seen: string;
  machine: string;
  workerId: string;
  agent?: string;
  state: string;
  updateProblems?: ("insecure" | "skill" | "cli")[];
};

async function identity() {
  const root = workerHome();
  await mkdir(root, { recursive: true, mode: 0o700 });
  const path = join(root, "id");
  try {
    await writeFile(path, randomUUID(), { flag: "wx", mode: 0o600 });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
  }
  return (await readFile(path, "utf8")).trim();
}

type Api = <N extends OpName>(
  name: N,
  input: OpInput<N>,
) => Promise<OpOutput<N>>;
// Starting the interval before the request charges its full round trip to the lease.
export const localLeaseEnd = (requestStarted: number, remainingMs: number) =>
  requestStarted + remainingMs - 1500;

export const reconnectDelay = (backoff: number, random = Math.random()) =>
  Math.min(30_000, Math.round(backoff * (0.75 + random / 2)));

type Run = OpOutput<"run.start"> | OpOutput<"run.continue">;
type Candidate = OpOutput<"worker.queue">["tasks"][number];
const authFailed = (error: unknown) =>
  error instanceof RemoteError &&
  ["unauthorized", "forbidden"].includes(error.code);
const claimRejected = (error: unknown) =>
  error instanceof RemoteError &&
  ["conflict", "not_found"].includes(error.code);

type Config = Awaited<ReturnType<typeof runnerConfig>>;
type Workspace = { cwd: string; branch?: string; base?: string; repo?: string };
type SessionSettings = {
  workspace: Workspace;
  model?: string;
  effort?: string;
};

async function workspaceInput(
  config: Config,
  task: Candidate,
  signal: AbortSignal,
) {
  const { cwd, mapped } = await taskDirectory(config, task.num, task.project);
  const top = mapped ? await repoRoot(cwd).catch(() => undefined) : undefined;
  if (!top && task.previousRun?.branch)
    throw new Usage("Map the repository that contains the lost branch.");
  if (!top) return { cwd };
  const repo = await realpath(top);
  if (!config.allowedDirectories.some((path) => within(path, repo)))
    throw new Usage("The repository is outside the allowed directories.");
  const baseCommit = await checkoutBase(repo, task.previousRun?.branch, signal);
  return { cwd, checkout: { repo, baseCommit } };
}

async function gitCommonDirectory(cwd: string, signal: AbortSignal) {
  return realpath(
    await git(cwd, signal, [
      "rev-parse",
      "--path-format=absolute",
      "--git-common-dir",
    ]),
  );
}

async function workspace(
  input: Awaited<ReturnType<typeof workspaceInput>>,
  run: OpOutput<"run.start">,
  task: number,
  signal: AbortSignal,
  ownerLanguage: Language,
): Promise<Workspace> {
  const { checkout } = run;
  if (
    checkout?.repo !== input.checkout?.repo ||
    checkout?.baseCommit !== input.checkout?.baseCommit
  )
    throw new Usage(t(ownerLanguage, "runner.checkoutMismatch"));
  if (!checkout) return { cwd: input.cwd };
  const { repo, baseCommit: base } = checkout;
  if ((await realpath(await repoRoot(repo))) !== repo)
    throw new Usage(t(ownerLanguage, "runner.repoUnavailable"));
  const branch = `zack/Z-${task}-${run.id.slice(0, 8)}`;
  const worktree = join(workerHome(), "runs", run.id, "workspace");
  await git(repo, signal, ["worktree", "add", "-b", branch, worktree, base]);
  return { cwd: worktree, branch, repo, base };
}

async function runnerContext(api: Api, project: string | null) {
  // A bounded project status; a full brief would be `prime` with a project.
  const prime = await api("prime", {});
  return (
    prime.projects.find((item) => item.slug === project)?.statusText ?? null
  );
}

function knownSecrets(credentials: Credentials) {
  return [
    credentials.token,
    ...Object.entries(process.env)
      .filter(
        ([name, value]) =>
          value &&
          value.length >= 8 &&
          /token|secret|password|api.?key/i.test(name),
      )
      .map(([, value]) => value as string),
  ].filter(Boolean);
}

function safeReport(result: RunResult, sensitive: string[]): RunResult {
  function clean(line: string) {
    let output = line;
    for (const secret of sensitive)
      output = output.replaceAll(secret, "[entfernt]");
    return redact(output).text;
  }
  const link = result.url ? new URL(result.url) : null;
  return {
    ...result,
    bullets: result.bullets.map(clean),
    evidence: clean(result.evidence),
    url:
      link && !link.search && !link.hash && clean(link.href) === link.href
        ? link.href
        : undefined,
  };
}

/**
 * `current` resolves the credentials for each call: an OAuth access token
 * lasts 15 minutes, a runner and its turns much longer. It stays on the
 * server and connection the runner started with.
 */
export async function runManaged(
  credentials: Credentials,
  signal: AbortSignal,
  once = false,
  current: () => Promise<Credentials> = async () => credentials,
) {
  // Every token this runner held is redacted from reports and output.
  const secrets = knownSecrets(credentials);
  const fresh = async () => {
    const next = await current();
    if (!secrets.includes(next.token)) secrets.push(next.token);
    return { ...next, skipUpdate: true };
  };
  const config = await runnerConfig();
  const workerId = await identity();
  const root = workerHome();
  const lock = await claimRunner(root);
  const api: Api = (name, input) =>
    fresh().then(
      (latest) => invoke(latest, name, input) as Promise<OpOutput<typeof name>>,
    );
  const controller = new AbortController();
  const stopping = AbortSignal.any([signal, controller.signal]);
  const machine = hostname().slice(0, 120);
  const status: RunnerStatus = {
    workerId,
    machine,
    since: new Date().toISOString(),
    seen: new Date().toISOString(),
    pid: process.pid,
    user: userInfo().username,
    state: "connecting",
  };
  const mark = async (state: string) => {
    status.state = state;
    status.seen = new Date().toISOString();
    await saveJson(serviceStatePath(), status);
  };

  const running = new Map<string, { work: Promise<void>; wake: () => void }>();
  let ownerLanguage: OpOutput<"me">["recipientLanguage"];
  let awake: (() => void) | undefined;
  let scan = true;
  let scanAt = 0;
  let connected = false;
  function wake() {
    if (scan) return;
    scan = true;
    scanAt = performance.now() + 200;
    awake?.();
  }
  async function wait(
    ms: number,
    innerSignal: AbortSignal,
    set: (callback?: () => void) => void,
  ) {
    if (innerSignal.aborted) return;
    await new Promise<void>((done) => {
      const timer = setTimeout(finish, ms);
      function finish() {
        clearTimeout(timer);
        innerSignal.removeEventListener("abort", finish);
        set();
        done();
      }
      set(finish);
      innerSignal.addEventListener("abort", finish, { once: true });
    });
  }

  async function supervise(
    run: Run,
    task: number,
    requestStarted: number,
    prepare: (signal: AbortSignal) => Promise<{
      session: SessionSettings;
      prompt: string;
      resume?: string;
    }>,
    setWake: (wake?: () => void) => void,
  ) {
    const id = run.id;
    const folder = join(root, "runs", id);
    const name = run.harness ?? run.executor;
    const active = new AbortController();
    const runSignal = AbortSignal.any([stopping, active.signal]);
    let cancelled = false;
    const tail = outputTail(secrets);
    let leaseEnd = 0;
    const turnLeaseId = run.turnLeaseId ?? undefined;
    let watchdog: ReturnType<typeof setTimeout> | undefined;
    let wakeMonitor: (() => void) | undefined;
    setWake(() => wakeMonitor?.());
    const setLease = (started: number, remainingMs: number) => {
      leaseEnd = localLeaseEnd(started, remainingMs);
      clearTimeout(watchdog);
      watchdog = setTimeout(
        () => active.abort(),
        Math.max(0, leaseEnd - performance.now()),
      );
      watchdog.unref();
    };
    setLease(requestStarted, run.leaseRemainingMs);
    async function heartbeat(launch = false, externalRef?: string) {
      const started = performance.now();
      const next = await api("run.heartbeat", {
        id,
        runner: workerId,
        launch: launch || undefined,
        turnLeaseId,
        externalRef,
        outputTail: tail.text(),
      });
      setLease(started, next.leaseRemainingMs);
      if (next.cancelRequestedAt) {
        cancelled = true;
        active.abort();
      }
    }
    const monitor = new AbortController();
    const watchSignal = AbortSignal.any([runSignal, monitor.signal]);
    const watch = async () => {
      while (!watchSignal.aborted) {
        await wait(5000, watchSignal, (callback) => {
          wakeMonitor = callback;
        });
        if (watchSignal.aborted) return;
        try {
          await heartbeat();
        } catch (error) {
          if (claimRejected(error) || authFailed(error)) active.abort();
        }
      }
    };
    const watching = watch();
    let result: RunResult = blocked(t(ownerLanguage, "runner.launchFailed"));
    let externalRef: string | undefined;
    let providerRunId: string | undefined;
    let started = false;
    let deferred = false;
    let stopConfirmed: boolean | undefined;
    let unknownT3 = false;
    let activity: Awaited<ReturnType<typeof executableClaim>>;
    let desktopLock: Awaited<ReturnType<typeof claimRunner>> | undefined;
    let localStop: ReturnType<typeof setInterval> | undefined;
    let localCancellation: Promise<void> | undefined;
    const deferDesktop = (reason: string): never => {
      deferred = true;
      throw new Usage(reason);
    };
    const requireIdle = async () => {
      if (!config.desktop || !(await desktopIdle(config.desktop, root)))
        deferDesktop(t(ownerLanguage, "desktopChecks.busy"));
    };
    try {
      activity = await executableClaim();
      const harness = config.harnesses[name];
      const executable = harness && (await resolveExecutable(harness.command));
      const t3 = name === "t3" ? config.t3 : undefined;
      if (!harness || (!t3 && !executable))
        throw new Usage(t(ownerLanguage, "runner.harnessUnavailable"));
      await mkdir(folder, { recursive: true, mode: 0o700 }).catch(() => {
        throw new Usage(t(ownerLanguage, "runner.sessionOpenFailed"));
      });
      const prepared = await prepare(runSignal);
      const gitCommonDir =
        harness.format === "codex" && prepared.session.workspace.repo
          ? await gitCommonDirectory(
              prepared.session.workspace.cwd,
              runSignal,
            ).catch(() => {
              throw new Usage(t(ownerLanguage, "runner.commonDirUnavailable"));
            })
          : undefined;
      if (
        gitCommonDir &&
        !config.allowedDirectories.some((path) => within(path, gitCommonDir))
      )
        throw new Usage(t(ownerLanguage, "runner.commonDirOutside"));
      if (harness.desktop) {
        await requireIdle();
        desktopLock = await claimRunner(join(homedir(), ".zack-desktop")).catch(
          (error: unknown) => {
            if (!(error instanceof Usage)) throw error;
            return deferDesktop(t(ownerLanguage, "desktopChecks.otherSession"));
          },
        );
        const unavailable =
          config.desktop &&
          (await desktopChecks(config.desktop, root, ownerLanguage)).find(
            (check) => !check.ok,
          );
        if (unavailable) deferDesktop(unavailable.detail);
        await notifyDesktop(task, ownerLanguage, root, runSignal);
        if (await desktopPaused(root))
          deferDesktop(t(ownerLanguage, "desktopChecks.pausedNow"));
        localStop = setInterval(() => {
          void desktopPaused(root).then((paused) => {
            if (started && paused && !localCancellation) {
              localCancellation = api("run.cancel", { id })
                .then(() => {
                  cancelled = true;
                })
                .catch(() => undefined);
              active.abort();
            }
          });
        }, 500);
      }
      const beforeLaunch = async () => {
        await heartbeat(true);
        if (harness.desktop) await requireIdle();
        if (performance.now() >= leaseEnd) active.abort();
        runSignal.throwIfAborted();
        started = true;
      };
      if (t3) await beforeLaunch();
      const env = childEnvironment(config.autoUpdate);
      env.ZACK_MANAGED_RUN = run.id;
      delete env.ZACK_TOKEN_FILE;
      delete env.ZACK_PROFILE;
      const { session } = prepared;
      const reply =
        t3 && turnLeaseId
          ? await runT3Turn(
              t3Client(t3),
              {
                ownerLanguage,
                projectId: t3.projectId,
                task,
                lease: turnLeaseId,
                prompt: redact(prepared.prompt).text,
                previous: prepared.resume,
                previousRunId: run.providerRunId ?? undefined,
                worktree: session.workspace.branch
                  ? session.workspace.cwd
                  : undefined,
                branch: session.workspace.branch,
              },
              async (thread) => {
                await heartbeat(false, thread);
              },
              runSignal,
            )
          : executable &&
            (await executeHarness(
              harness,
              executable,
              {
                ownerLanguage,
                run: id,
                task,
                folder,
                cwd: session.workspace.cwd,
                branch: session.workspace.branch,
                prompt: redact(prepared.prompt).text,
                session: prepared.resume,
                model: session.model,
                effort: session.effort,
                gitCommonDir,
              },
              runSignal,
              env,
              harness.desktop ? undefined : tail.append,
              beforeLaunch,
            ));
      if (!reply) throw new Error("Harness unavailable");
      if ("stopConfirmed" in reply)
        stopConfirmed = reply.stopConfirmed === true;
      if ("unknown" in reply) unknownT3 = reply.unknown === true;
      if ("providerRunId" in reply && typeof reply.providerRunId === "string")
        providerRunId = reply.providerRunId;
      result = reply.result;
      externalRef = reply.externalRef;
      const { repo, branch, base } = session.workspace;
      if (
        result.outcome === "done" &&
        repo &&
        branch &&
        (await git(repo, runSignal, ["rev-parse", "--verify", branch])) === base
      )
        result = {
          ...blocked(t(ownerLanguage, "runner.missingCommit")),
          branch,
        };
    } catch (error) {
      if (!started && error instanceof Usage) result = blocked(error.message);
      if (started && !runSignal.aborted)
        result = blocked(t(ownerLanguage, "runner.runFailed"));
    } finally {
      clearInterval(localStop);
      desktopLock?.close();
      activity?.close();
      await localCancellation;
      clearTimeout(watchdog);
      monitor.abort();
      await watching;
    }
    if (unknownT3 || (!cancelled && (stopping.aborted || runSignal.aborted)))
      return;
    const report = safeReport(result, secrets);
    while (!stopping.aborted && performance.now() < leaseEnd) {
      try {
        await api("run.finish", {
          id,
          runner: workerId,
          turnLeaseId,
          stopConfirmed,
          deferred: deferred && !cancelled ? true : undefined,
          infrastructureFailure:
            !started && report.outcome === "blocked" ? "launch" : undefined,
          ...report,
          externalRef,
          providerRunId,
          outcome:
            cancelled && !(providerRunId && report.outcome === "needs_input")
              ? "cancelled"
              : report.outcome,
          finalMessage: cancelled
            ? undefined
            : report.bullets.join(" · ").slice(0, 600) || report.evidence,
          outputTail: tail.text(true),
        });
        return;
      } catch (error) {
        if (claimRejected(error) || authFailed(error)) return;
        if (error instanceof RemoteError && error.code === "validation") {
          await api("run.finish", {
            id,
            runner: workerId,
            turnLeaseId,
            outcome: "blocked",
            infrastructureFailure: "invalid-report",
            evidence: t(ownerLanguage, "runner.rejected"),
          }).catch(() => undefined);
          return;
        }
        await sleep(1000, undefined, { signal: stopping }).catch(
          () => undefined,
        );
      }
    }
  }

  function track(
    run: Run,
    task: number,
    requestStarted: number,
    prepare: Parameters<typeof supervise>[3],
  ) {
    const entry = { work: Promise.resolve(), wake: () => {} };
    entry.work = supervise(run, task, requestStarted, prepare, (wake) => {
      entry.wake = wake ?? (() => {});
    })
      .catch(() => undefined)
      .finally(() => {
        running.delete(run.id);
        wake();
      });
    running.set(run.id, entry);
  }

  async function stopSuspended(queue: OpOutput<"worker.queue">) {
    const t3 = config.t3;
    if (!t3) return false;
    const call = t3Client(t3);
    let pending = false;
    for (const turn of queue.waiting) {
      if (
        !turn.cancelRequestedAt ||
        !turn.providerRunId ||
        !turn.externalRef ||
        !turn.turnLeaseId ||
        running.has(turn.id)
      )
        continue;
      if (
        !(await stopT3Turn(
          call,
          {
            threadId: turn.externalRef,
            runId: turn.providerRunId,
            lease: turn.turnLeaseId,
            suspended: true,
          },
          stopping,
        ))
      ) {
        pending = true;
        continue;
      }
      try {
        await api("run.finish", {
          id: turn.id,
          runner: workerId,
          turnLeaseId: turn.turnLeaseId,
          providerRunId: turn.providerRunId,
          outcome: "cancelled",
          stopConfirmed: true,
          evidence: t(ownerLanguage, "runner.waitingEnded"),
        });
      } catch (error) {
        if (!claimRejected(error)) throw error;
      }
    }
    return pending;
  }

  async function fill(queue: OpOutput<"worker.queue">) {
    const capacity = once ? 1 : config.concurrency;
    for (const waiting of queue.waiting) {
      if (stopping.aborted || running.size >= capacity) return;
      if (!waiting.ready || running.has(waiting.id)) continue;
      if (
        config.harnesses[waiting.harness]?.desktop &&
        (!config.desktop || !(await desktopIdle(config.desktop, root)))
      )
        continue;
      const requestStarted = performance.now();
      const run = await api("run.continue", {
        id: waiting.id,
        runner: workerId,
        minutes: config.minutes,
      }).catch((error) => {
        if (claimRejected(error)) return null;
        throw error;
      });
      if (!run?.externalRef || !(run.answer || ("signal" in run && run.signal)))
        continue;
      track(run, waiting.task, requestStarted, async (runSignal) => {
        const saved: SessionSettings | null = await readJson(
          join(root, "runs", run.id, "session.json"),
        ).catch(() => {
          throw new Usage(t(ownerLanguage, "runner.unreadable"));
        });
        if (
          typeof saved?.workspace?.cwd !== "string" ||
          [
            saved.workspace.repo,
            saved.workspace.branch,
            saved.workspace.base,
            saved.model,
            saved.effort,
          ].some((value) => value !== undefined && typeof value !== "string")
        )
          throw new Usage(t(ownerLanguage, "runner.invalidSession"));
        const { workspace } = saved;
        const cwd = await realpath(workspace.cwd).catch(() => {
          throw new Usage(t(ownerLanguage, "runner.cwdUnavailable"));
        });
        const localRoot = await realpath(root).catch(() => {
          throw new Usage(t(ownerLanguage, "runner.runnerDirUnavailable"));
        });
        const roots = [localRoot, ...config.allowedDirectories];
        if (
          !roots.some((path) => within(path, cwd)) ||
          (workspace.repo &&
            !config.allowedDirectories.some((path) =>
              within(path, workspace.repo ?? ""),
            ))
        )
          throw new Usage(t(ownerLanguage, "runner.sessionOutside"));
        const checkout = run.checkout;
        if (
          workspace.repo !== checkout?.repo ||
          workspace.base !== checkout?.baseCommit ||
          (checkout &&
            (await gitCommonDirectory(cwd, runSignal)) !==
              (await gitCommonDirectory(checkout.repo, runSignal)))
        )
          throw new Usage(t(ownerLanguage, "runner.sessionMismatch"));
        if (checkout)
          await git(cwd, runSignal, [
            "merge-base",
            "--is-ancestor",
            checkout.baseCommit,
            "HEAD",
          ]).catch(() => {
            throw new Usage(t(ownerLanguage, "runner.sessionBaseChanged"));
          });
        return {
          session: { ...saved, workspace: { ...workspace, cwd } },
          resume: run.externalRef ?? undefined,
          prompt: managedResumePrompt(run),
        };
      });
    }
    for (const task of queue.tasks) {
      if (stopping.aborted || running.size >= capacity) return;
      const executor = task.preference?.harness ?? config.harness;
      if (!installed.includes(executor)) continue;
      if (
        config.harnesses[executor]?.desktop &&
        (!config.desktop || !(await desktopIdle(config.desktop, root)))
      )
        continue;
      const local = await workspaceInput(config, task, stopping).catch(
        () => null,
      );
      if (stopping.aborted) continue;
      if (!local) {
        if (task.previousRun?.branch)
          await api(
            "request.takeover",
            missingCheckout(ownerLanguage, task.num, task.previousRun),
          ).catch((error) => {
            if (!claimRejected(error)) throw error;
          });
        continue;
      }
      const requestStarted = performance.now();
      const run = await api("run.start", {
        workerId,
        runner: workerId,
        task: task.num,
        project: task.project ?? undefined,
        executor,
        minutes: config.minutes,
        previousRunId: task.previousRun?.id,
        ...local.checkout,
      }).catch((error) => {
        if (claimRejected(error)) return null;
        throw error;
      });
      if (!run) continue;
      track(run, task.num, requestStarted, async (runSignal) => {
        const session = {
          workspace: await workspace(
            local,
            run,
            task.num,
            runSignal,
            ownerLanguage,
          ),
          model: task.preference?.model,
          effort: task.preference?.effort,
        };
        await saveJson(join(root, "runs", run.id, "session.json"), session);
        const context = await runnerContext(api, task.project).catch(
          () => null,
        );
        return {
          session,
          prompt: runnerPrompt(
            task,
            run.instructions,
            credentials.url,
            run.deadline,
            config.minutes,
            !!session.workspace.branch,
            context,
          ),
        };
      });
    }
  }

  let installed: string[] = [];
  const discovered: string[] = [];
  let retry = 1000;
  let pulseTask: Promise<void> | undefined;
  let pulseFatal: unknown;
  let nextScan = 0;
  let nextUpdate = 0;
  let applied: string | undefined;
  const listen = async () => {
    let backoff = 1000;
    while (!stopping.aborted) {
      try {
        await streamEvents(
          await fresh(),
          stopping,
          (event) => {
            if (
              event.entity === "task" ||
              event.entity === "request" ||
              event.entity === "agent_run" ||
              event.op === "run.resume" ||
              event.op === "run.cancel" ||
              (event.entity === "worker" && event.id === workerId)
            )
              wake();
            if (
              [
                "worker.control",
                "run.cancel",
                "task.assign",
                "task.update",
                "actor.update",
              ].includes(event.op)
            )
              for (const run of running.values()) run.wake();
          },
          () => {
            connected = true;
            backoff = 1000;
            wake();
          },
        );
      } catch (error) {
        if (authFailed(error)) controller.abort(error);
      } finally {
        connected = false;
        wake();
      }
      await sleep(reconnectDelay(backoff), undefined, {
        signal: stopping,
      }).catch(() => undefined);
      backoff = Math.min(30_000, backoff * 2);
    }
  };
  let waking: Promise<void> | undefined;
  async function pulse() {
    if (!status.agent) {
      const actor = await api("me", {});
      if (actor.kind !== "agent")
        throw new Usage("Sign in as an agent before starting the runner.");
      ownerLanguage = actor.recipientLanguage ?? "en";
      status.agent = actor.handle;
    }
    const desktopOK =
      config.desktop &&
      (await desktopChecks(config.desktop, root, ownerLanguage)).every(
        (check) => check.ok,
      );
    installed = discovered.filter(
      (name) => !config.harnesses[name].desktop || desktopOK,
    );
    const resume: NonNullable<OpInput<"worker.pulse">["resume"]> = [];
    for (const name of ["cursor", "gemini", "antigravity"] as const)
      if (await localWakeExecutable(name)) resume.push(name);
    const worker = await api("worker.pulse", {
      resume,
      workerId,
      machine,
      platform: process.platform,
      version: embeddedVersion,
      harnesses: installed,
      capabilities: Object.fromEntries(
        installed.map((name) => [
          name,
          config.harnesses[name].capabilities ?? ["shell"],
        ]),
      ),
      updateProblems: status.updateProblems,
      concurrency: config.concurrency,
      dailyCap: config.dailyCap,
      allowedDirectories: config.allowedDirectories.length,
    });
    const changed = status.state !== worker.state;
    await mark(worker.state);
    if (changed) wake();
    if (worker.state === "ready" && !waking) {
      waking = wakeLocalSessions(api, stopping)
        .catch(() => undefined)
        .finally(() => {
          waking = undefined;
        });
    }
  }
  async function pulseLoop() {
    let delay = 1000;
    while (!stopping.aborted && status.state !== "disconnected") {
      try {
        await pulse();
        delay = 15_000;
      } catch (error) {
        if (authFailed(error) || error instanceof Usage) {
          pulseFatal = error;
          controller.abort();
          return;
        }
        await mark("unreachable");
        wake();
        delay = Math.min(delay * 2, 15_000);
      }
      if (status.state === "disconnected") {
        for (const run of running.values()) run.wake();
        return;
      }
      await sleep(delay, undefined, { signal: stopping }).catch(
        () => undefined,
      );
    }
  }

  try {
    await mark("connecting");
    for (const [name, harness] of Object.entries(config.harnesses))
      if (name === "t3" ? config.t3 : await resolveExecutable(harness.command))
        discovered.push(name);
    if (once) {
      await pulse();
      await waking;
    } else {
      pulseTask = pulseLoop();
      void listen();
    }
    while (!stopping.aborted) {
      try {
        if (status.state === "disconnected") {
          await Promise.all([...running.values()].map(({ work }) => work));
          if (
            !(await stopSuspended(await api("worker.queue", { workerId }))) ||
            once
          )
            return { state: "disconnected", workerId };
          await sleep(5000, undefined, { signal: stopping }).catch(
            () => undefined,
          );
          continue;
        }
        if (
          status.state === "ready" &&
          !running.size &&
          !once &&
          config.autoUpdate &&
          Date.now() >= nextUpdate
        ) {
          nextUpdate = Date.now() + 10 * 60_000;
          // Recheck local trust and daemon state on the existing maintenance cadence.
          const { reportHooks } = await import("./connect.ts");
          await fresh()
            .then((c) => reportHooks(c))
            .catch(() => undefined);
          const problems: NonNullable<RunnerStatus["updateProblems"]> = [];
          if (!trustedHttp(credentials.url)) {
            problems.push("insecure");
          } else {
            try {
              // Skills come only from this CLI's own bundle (never from the
              // server); a newer set arrives with the CLI update below.
              const outdated = (await inspectSkillSet(credentials.url))
                .filter((skill) => skill.state === "outdated")
                .map((skill) => skill.client);
              if (
                outdated.length &&
                (
                  await changeSkillSet("update", credentials.url, outdated)
                ).some((item) => item.state === "failed")
              )
                problems.push("skill");
            } catch {
              problems.push("skill");
            }
            try {
              const fresh = await update(credentials.url);
              if (fresh.command) problems.push("cli");
              if (fresh.updated) applied = fresh.version;
            } catch {
              problems.push("cli");
            }
          }
          status.updateProblems = problems;
          await mark(applied ? "updating" : status.state);
          if (applied) break;
        }
        if (
          (scan && performance.now() >= scanAt) ||
          performance.now() >= nextScan
        ) {
          scan = false;
          nextScan =
            performance.now() + (connected && !config.desktop ? 60_000 : 5000);
          if (status.state === "ready" || status.state === "paused") {
            const queue = await api("worker.queue", { workerId });
            if (await stopSuspended(queue))
              nextScan = Math.min(nextScan, performance.now() + 5000);
            if (status.state === "ready") await fill(queue);
          }
        }
        retry = 1000;
        if (once) {
          await Promise.all([...running.values()].map(({ work }) => work));
          return { state: status.state, workerId };
        }
        await wait(
          Math.max(
            0,
            Math.min(5000, (scan ? scanAt : nextScan) - performance.now()),
          ),
          stopping,
          (callback) => {
            awake = callback;
          },
        );
      } catch (error) {
        if (once || authFailed(error) || error instanceof Usage) throw error;
        if (status.state !== "disconnected") await mark("unreachable");
        await sleep(retry, undefined, { signal: stopping }).catch(
          () => undefined,
        );
        retry = Math.min(30_000, retry * 2);
        wake();
      }
    }
    if (pulseFatal) throw pulseFatal;
    return {
      state: applied ? "updated" : "stopped",
      workerId,
      updated: applied,
    };
  } finally {
    controller.abort();
    await pulseTask;
    await waking;
    await Promise.all([...running.values()].map(({ work }) => work));
    lock.close();
  }
}
