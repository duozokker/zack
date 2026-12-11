import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { type Language, t } from "@zack/i18n";
import { readJson, saveJson } from "./client.ts";

export type ExecutorName = "t3" | "claude" | "codex";
export type RunResult = {
  outcome: "done" | "blocked" | "needs_input" | "cancelled";
  waitingRequestId?: string;
  infrastructureFailure?: "launch" | "waiter-lost" | "invalid-report";
  bullets: string[];
  evidence: string;
  branch?: string;
  url?: string;
};

export const resultSchema = {
  type: "object",
  additionalProperties: false,
  required: [
    "outcome",
    "bullets",
    "evidence",
    "branch",
    "pr",
    "waitingRequestId",
  ],
  properties: {
    outcome: { type: "string", enum: ["done", "blocked", "needs_input"] },
    bullets: { type: "array", items: { type: "string" }, maxItems: 5 },
    evidence: { type: "string" },
    branch: { type: "string" },
    waitingRequestId: { type: ["string", "null"] },
    pr: { type: ["string", "null"] },
  },
};

export type Job = {
  id: string;
  task: number;
  repo: string;
  baseCommit: string;
  executor: ExecutorName;
  prompt: string;
  branch: string;
  leaseUntil: string;
  deadline: string;
  allowBroaderPermissions?: boolean;
};

export const blocked = (evidence: string): RunResult => ({
  outcome: "blocked",
  bullets: [],
  evidence,
});

export function command(
  executable: string,
  args: string[],
  cwd: string,
  signal: AbortSignal,
  input = "",
  env: NodeJS.ProcessEnv = process.env,
  onRunning?: (running: boolean) => void,
  onOutput?: (stream: "stdout" | "stderr", chunk: string) => void,
) {
  signal.throwIfAborted();
  return new Promise<{ code: number | null; stdout: string; stderr: string }>(
    (resolve, reject) => {
      const group = process.platform !== "win32";
      const child = spawn(executable, args, {
        cwd,
        env,
        detached: group,
        stdio: "pipe",
      });
      let stdout = "";
      let stderr = "";
      let killTimer: ReturnType<typeof setTimeout>;
      const terminate = (how: NodeJS.Signals) => {
        if (!child.pid) return;
        try {
          if (group) process.kill(-child.pid, how);
          else {
            const killer = spawn(
              "taskkill.exe",
              ["/PID", String(child.pid), "/T", "/F"],
              {
                stdio: "ignore",
                windowsHide: true,
              },
            );
            killer.once("error", () => child.kill(how));
          }
        } catch {
          // The process has already exited.
        }
      };
      const stop = () => {
        onRunning?.(false);
        terminate("SIGTERM");
        killTimer = setTimeout(() => terminate("SIGKILL"), 3000);
      };
      signal.addEventListener("abort", stop, { once: true });
      child.stdin.on("error", () => {});
      child.stdin.end(input);
      child.stdout.setEncoding("utf8").on("data", (chunk: string) => {
        onOutput?.("stdout", chunk);
        stdout = (stdout + chunk).slice(-1024 * 1024);
      });
      child.stderr.setEncoding("utf8").on("data", (chunk: string) => {
        onOutput?.("stderr", chunk);
        stderr = (stderr + chunk).slice(-8192);
      });
      child.once("spawn", () => onRunning?.(true));
      child.once("error", reject);
      child.once("exit", () => onRunning?.(false));
      child.once("close", async (code) => {
        signal.removeEventListener("abort", stop);
        if (signal.aborted) {
          // Terminate descendants even if the agent process exits before them.
          terminate("SIGKILL");
          clearTimeout(killTimer);
          reject(signal.reason);
          return;
        }
        resolve({ code, stdout, stderr });
      });
    },
  );
}

const line = (value: string, size: number) =>
  value.replace(/\s+/g, " ").trim().slice(0, size);
export function readResult(raw: unknown, branch?: string): RunResult {
  const segments =
    typeof raw === "string"
      ? JSON.parse(raw.trim().replace(/^```(?:json)?\s*|\s*```$/g, ""))
      : raw;
  if (
    !segments ||
    !["done", "blocked", "needs_input"].includes(segments.outcome) ||
    !Array.isArray(segments.bullets) ||
    typeof segments.evidence !== "string" ||
    !segments.evidence.trim()
  )
    return blocked(
      "The executor did not provide a valid result with evidence.",
    );
  const url = typeof segments.pr === "string" ? URL.parse(segments.pr) : null;
  return {
    outcome: segments.outcome,
    ...(segments.outcome === "needs_input" &&
    typeof segments.waitingRequestId === "string"
      ? { waitingRequestId: segments.waitingRequestId }
      : {}),
    bullets: segments.bullets
      .filter((item: unknown) => typeof item === "string")
      .map((item: string) => line(item, 120))
      .filter(Boolean)
      .slice(0, 5),
    evidence: line(segments.evidence, 450),
    branch,
    ...(url &&
    ["https:", "http:"].includes(url.protocol) &&
    !url.username &&
    !url.password &&
    url.href.length <= 400
      ? { url: url.href }
      : {}),
  };
}

export function childEnvironment(autoUpdate = true) {
  const env = { ...process.env };
  if (!autoUpdate) env.ZACK_RUNNER_IMMUTABLE = "1";
  // The runner owns Zack writes. Don't expose a token from the runner's environment.
  delete env.ZACK_TOKEN;
  delete env.CLAUDECODE;
  return env;
}

export async function git(repo: string, signal: AbortSignal, args: string[]) {
  const child = await command("git", args, repo, signal);
  if (child.code !== 0)
    throw new Error(`Git could not ${args[0]} in the mapped repository.`);
  return child.stdout.trim();
}

export async function repoRoot(repo: string) {
  return git(repo, AbortSignal.timeout(10_000), [
    "rev-parse",
    "--show-toplevel",
  ]);
}

export async function checkoutBase(
  repo: string,
  branch: string | null | undefined,
  signal: AbortSignal,
) {
  if (branch) {
    // A branch ref omits dirty files in the old worktree. Keep that receipt actionable.
    const trees = await git(repo, signal, [
      "worktree",
      "list",
      "--porcelain",
      "-z",
    ]);
    for (const entry of trees.split("\0\0")) {
      const fields = entry.split("\0");
      if (fields.includes(`branch refs/heads/${branch}`)) {
        const path = fields
          .find((field) => field.startsWith("worktree "))
          ?.slice(9);
        if (path && (await git(path, signal, ["status", "--porcelain"])))
          throw new Error("Commit the changes in the previous worktree first.");
      }
    }
  }
  return git(repo, signal, [
    "rev-parse",
    "--verify",
    branch ? `refs/heads/${branch}^{commit}` : "HEAD^{commit}",
  ]);
}

export function missingCheckout(
  language: Language,
  task: number,
  previous: { id: string; branch: string | null },
) {
  return {
    task,
    previousRunId: previous.id,
    where: previous.branch ?? "Repository",
    instruction: t(language, "runner.takeover"),
    deadline: new Date(Date.now() + 86400000).toISOString(),
  };
}

export async function resolveCheckout(path: string, branch?: string | null) {
  const repo = await repoRoot(path);
  const baseCommit = await checkoutBase(
    repo,
    branch,
    AbortSignal.timeout(10000),
  );
  return { repo, baseCommit };
}

function approvedBase(job: Job) {
  if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(job.baseCommit))
    throw new Error("The job has no approved base commit.");
  return job.baseCommit;
}

export function t3Blocked(
  language: Language,
  reason:
    | "runner.t3Waiting"
    | "runner.t3MissingCommit"
    | "runner.t3WaitTimeout"
    | "runner.t3NoReceipt"
    | "runner.t3WaiterLost",
  thread?: string,
  branch?: string,
) {
  const target = thread
    ? t(language, "serverErrors.runT3Thread", { ref: thread })
    : branch
      ? t(language, "serverErrors.runT3Task", { name: branch })
      : t(language, "runner.t3Run");
  return blocked(t(language, reason, { target }));
}

export async function waitForT3(
  job: Job,
  folder: string,
  signal: AbortSignal,
  language: Language,
  onRunning?: (running: boolean) => void,
): Promise<RunResult> {
  const timeout = AbortSignal.timeout(
    Math.max(1, Date.parse(job.deadline) - Date.now() - 10_000),
  );
  const deadline = AbortSignal.any([signal, timeout]);
  let thread: string | undefined;
  try {
    const schema = join(folder, "schema.json");
    await saveJson(schema, resultSchema);
    const base = approvedBase(job);
    const waiter = await command(
      "t3",
      [
        "thread",
        "start",
        "--worktree",
        base,
        "--branch",
        job.branch,
        "--title",
        `${job.branch} · Zack dispatch`,
        "--output-schema",
        schema,
        "--wait",
        "--json",
        job.repo,
        "-",
      ],
      job.repo,
      deadline,
      job.prompt,
      childEnvironment(),
      onRunning,
    );
    const response = waiter.stdout.trim() ? JSON.parse(waiter.stdout) : null;
    thread =
      typeof response?.threadId === "string"
        ? line(response.threadId, 200)
        : undefined;
    if (thread) await saveJson(join(folder, "external.json"), { id: thread });
    if (response?.status === "waiting" || waiter.code === 2)
      return t3Blocked(language, "runner.t3Waiting", thread, job.branch);
    if (
      waiter.code === 0 &&
      response?.status === "completed" &&
      thread &&
      typeof response.runId === "string" &&
      response.output &&
      typeof response.output === "object"
    ) {
      const result = readResult(response.output, job.branch);
      if (result.branch) {
        const verified = await verifyCommit(result, job, base, deadline);
        return verified.outcome === result.outcome
          ? verified
          : t3Blocked(language, "runner.t3MissingCommit", thread);
      }
    }
  } catch {
    // The local waiter cannot establish the outcome of a disconnected turn.
  }
  return t3Blocked(
    language,
    timeout.aborted ? "runner.t3WaitTimeout" : "runner.t3NoReceipt",
    thread,
    job.branch,
  );
}

async function execute(
  job: Job,
  folder: string,
  signal: AbortSignal,
): Promise<RunResult> {
  const schema = join(folder, "schema.json");
  await saveJson(schema, resultSchema);
  const cwd = join(folder, "checkout");
  let base: string;
  try {
    base = approvedBase(job);
    await git(job.repo, signal, [
      "worktree",
      "add",
      "-b",
      job.branch,
      cwd,
      base,
    ]);
  } catch {
    return {
      ...blocked("Could not check out the approved repository and commit."),
      infrastructureFailure: "launch",
    };
  }
  const env = childEnvironment();
  const prompt =
    job.prompt +
    "\nYou are already in the disposable worktree on branch " +
    job.branch +
    ".";
  let result: RunResult;
  if (job.executor === "claude") {
    await saveJson(join(folder, "external.json"), { id: job.id });
    const response = await command(
      "claude",
      [
        "-p",
        "--output-format",
        "json",
        "--json-schema",
        JSON.stringify(resultSchema),
        "--permission-mode",
        job.allowBroaderPermissions ? "acceptEdits" : "dontAsk",
        ...(job.allowBroaderPermissions
          ? []
          : [
              "--safe-mode",
              "--strict-mcp-config",
              "--tools",
              "Read,Glob,Grep,Edit,Write,Bash",
            ]),
        "--permission-prompts",
        "none",
        "--session-id",
        job.id,
        "--max-budget-usd",
        "5",
        "--allowedTools",
        ...(!job.allowBroaderPermissions
          ? ["Read", "Glob", "Grep", "Edit", "Write"]
          : []),
        "Bash(git status *)",
        "Bash(git diff *)",
        "Bash(git add *)",
        "Bash(git commit *)",
        "Bash(git rev-parse *)",
      ],
      cwd,
      signal,
      prompt,
      env,
    );
    if (response.code !== 0)
      return blocked(
        "Claude exited before reporting a result. Check Claude Code authentication and permissions.",
      );
    const reply = JSON.parse(response.stdout);
    result = reply.is_error
      ? blocked(
          "Claude did not complete the run. Check the saved Claude session.",
        )
      : readResult(reply.structured_output ?? reply.result, job.branch);
  } else {
    const output = join(folder, "last.json");
    const common = await git(cwd, signal, [
      "rev-parse",
      "--path-format=absolute",
      "--git-common-dir",
    ]);
    const response = await command(
      "codex",
      [
        "exec",
        "-C",
        cwd,
        "--sandbox",
        "workspace-write",
        "--add-dir",
        common,
        "--json",
        "--output-schema",
        schema,
        "-o",
        output,
        "-",
      ],
      cwd,
      signal,
      prompt,
      env,
    );
    const started = response.stdout
      .split("\n")
      .find((line) => line.includes('"thread.started"'));
    if (started)
      await saveJson(join(folder, "external.json"), {
        id: JSON.parse(started).thread_id,
      });
    if (response.code !== 0)
      return blocked(
        "Codex exited before reporting a result. Check Codex authentication and sandbox permissions.",
      );
    result = readResult(await readFile(output, "utf8"), job.branch);
  }
  return verifyCommit(result, job, base, signal);
}

async function verifyCommit(
  result: RunResult,
  job: Job,
  base: string,
  signal: AbortSignal,
) {
  if (result.outcome !== "done") return result;
  const commit = await git(job.repo, signal, [
    "rev-parse",
    "--verify",
    job.branch,
  ]).catch(() => null);
  if (commit && commit !== base) return result;
  return {
    ...blocked(
      "No commit was found on the run branch. The worktree was kept for inspection.",
    ),
    branch: job.branch,
  };
}

export async function worker(folder: string) {
  const job: Job = await readJson(join(folder, "job.json"));
  if (!job || job.executor === "t3")
    throw new Error("Local worker state is missing or invalid.");
  const controller = new AbortController();
  const check = async () => {
    const control = await readJson(join(folder, "control.json"));
    if (control?.cancelled) controller.abort(new Error("Run cancelled."));
    else if (
      Date.now() >=
      Math.min(
        Date.parse(control?.leaseUntil ?? job.leaseUntil),
        Date.parse(job.deadline) - 12_000,
      )
    )
      controller.abort(new Error("The run lease or time limit ended."));
  };
  const timer = setInterval(() => {
    void check().catch(() =>
      controller.abort(new Error("Cannot read the run lease.")),
    );
  }, 1000);
  try {
    await check();
    let result: RunResult;
    try {
      result = await execute(job, folder, controller.signal);
    } catch (error) {
      const missing = (error as NodeJS.ErrnoException).code === "ENOENT";
      result = blocked(
        controller.signal.aborted
          ? controller.signal.reason.message
          : missing
            ? "The executor or a required executable could not be found."
            : "The executor failed or returned invalid JSON. Inspect the worktree and agent session.",
      );
    }
    await saveJson(join(folder, "result.json"), result);
  } finally {
    clearInterval(timer);
  }
}

export async function launchWorker(job: Job, folder: string) {
  await saveJson(join(folder, "job.json"), job);
  const child = spawn(
    process.execPath,
    [process.argv[1], "__run-worker", folder],
    {
      detached: true,
      stdio: "ignore",
      env: childEnvironment(),
    },
  );
  await new Promise<void>((resolve, reject) => {
    child.once("spawn", resolve);
    child.once("error", reject);
  });
  child.unref();
}
