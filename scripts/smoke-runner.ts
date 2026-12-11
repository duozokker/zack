import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { promisify } from "node:util";

const exec = promisify(execFile);
const cli = resolve("packages/cli/src/main.ts");
const origin = process.env.ZACK_SMOKE_URL ?? "http://localhost:4348";
if (!["localhost", "127.0.0.1"].includes(new URL(origin).hostname))
  throw new Error("Runner smoke may only target localhost.");
const email = process.env.ZACK_SMOKE_EMAIL ?? "toni@example.test";
const fixture = await mkdtemp(join(tmpdir(), "zack-runner-proof-"));
const profile = `test-${randomUUID().slice(0, 8)}`;
const container = process.env.ZACK_RUNNER_IMAGE;
const foreground = process.env.ZACK_RUNNER_FOREGROUND === "1";
let foregroundWorker: ReturnType<typeof spawn> | undefined;
let foregroundExit: Promise<unknown> | undefined;
const fixtureHarness = join(fixture, "fixture.mjs");
const agent = `runner-${profile}`;
const configHome = join(fixture, "config");
const env = {
  ...process.env,
  XDG_CONFIG_HOME: configHome,
  XDG_STATE_HOME: join(fixture, "state"),
  ZACK_PROFILE: profile,
  ZACK_RUNNER_CONFIG: join(fixture, "runner.json"),
};
for (const key of ["ZACK_URL", "ZACK_TOKEN", "ZACK_TOKEN_FILE"])
  delete env[key as keyof typeof env];

const command = async (...args: string[]) => {
  const { stdout } = await exec(process.execPath, [cli, ...args, "--json"], {
    env,
    timeout: 45_000,
  });
  return JSON.parse(stdout).data;
};
let cookie = "";
let ownerToken: string;
async function api(name: string, input: unknown, token?: string) {
  const res = await fetch(`${origin}/api/v1/op/${name}`, {
    method: "POST",
    headers: token
      ? { "content-type": "application/json", authorization: `Bearer ${token}` }
      : { "content-type": "application/json", cookie },
    body: JSON.stringify(input),
  });
  const result = await res.json();
  if (!result.ok) throw new Error(`${name} failed: ${result.error?.code}`);
  return result.data;
}

async function until<T>(
  check: () => Promise<T | undefined>,
  seconds = 30,
): Promise<T> {
  const deadline = Date.now() + seconds * 1000;
  while (Date.now() < deadline) {
    const found = await check();
    if (found) return found;
    await sleep(350);
  }
  throw new Error("Timed out waiting for runner smoke fixture.");
}

async function authorize() {
  const post = (path: string, input: unknown) =>
    fetch(`${origin}/api/auth/${path}`, {
      method: "POST",
      headers: { "content-type": "application/json", origin },
      body: JSON.stringify(input),
    });
  await until(
    () =>
      fetch(`${origin}/api/health`)
        .then((res) => res.ok || undefined)
        .catch(() => undefined),
    60,
  );
  assert(
    (await post("email-otp/send-verification-otp", { email, type: "sign-in" }))
      .ok,
  );
  const login = await post("sign-in/email-otp", {
    email,
    otp: process.env.ZACK_DEV_OTP ?? "424242",
  });
  assert(login.ok);
  cookie = login.headers
    .getSetCookie()
    .map((entry) => entry.split(";")[0])
    .join("; ");
  ownerToken = (await api("token.create", { name: profile })).token;
}

async function mcp(name: string, args: Record<string, unknown>) {
  const response = await fetch(`${origin}/mcp`, {
    method: "POST",
    headers: {
      authorization: `Bearer ${ownerToken}`,
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      "mcp-protocol-version": "2025-11-25",
    },
    body: JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name, arguments: args },
    }),
  });
  const body = await response.text();
  const reply = JSON.parse(
    body.startsWith("{") ? body : (/^data: (.*)$/m.exec(body)?.[1] ?? "{}"),
  );
  assert.equal(reply.result?.isError, undefined);
  return reply.result?.structuredContent?.data;
}

await authorize();
await mkdir(join(configHome, "zack"), { recursive: true, mode: 0o700 });
await api("agent.create", { handle: agent });
const credentials = {
  url: origin,
  token: (await api("token.create", { name: profile, actor: agent })).token,
};
await writeFile(
  join(configHome, "zack", `profile-${profile}.json`),
  JSON.stringify(credentials),
  { mode: 0o600 },
);
await writeFile(
  fixtureHarness,
  `
  import { execFileSync } from "node:child_process";
  import { writeFileSync } from "node:fs";
  let prompt = "";
  for await (const chunk of process.stdin) prompt += chunk;
  if (process.env.ZACK_TOKEN || process.env.ZACK_TOKEN_FILE) throw Error("Runner credential reached harness");
  const waiting = prompt.includes("Fixture wartet") && process.argv[2] !== "resume";
  if (prompt.includes("Fixture Code")) {
    writeFileSync("proof.txt", "Zack worktree proof");
    execFileSync("git", ["add", "proof.txt"]);
    execFileSync("git", ["-c", "user.name=Zack Fixture", "-c", "user.email=fixture@example.test", "commit", "-m", "Record proof"]);
  }
  if (prompt.includes("Fixture läuft lange")) await new Promise(resolve => setTimeout(resolve,30000));
  if (prompt.includes("Fixture Parallel")) await new Promise(resolve => setTimeout(resolve,4500));
  const evidence = waiting ? "Welches Format soll ich nehmen?" :
    process.argv[2] === "resume" ? "Format übernommen: " + (prompt.includes("PDF") ? "PDF" : "unbekannt") :
    "Testausgabe geprüft";
  console.error("Lokale Harness-Ausgabe");
  console.log(JSON.stringify({ outcome: waiting ? "needs_input" : "done", bullets: ["Ausgabe geprüft"], evidence,
    sessionId: process.argv[2] === "resume" ? process.argv[3] : "fixture-session" }));
`,
);
const repository = join(fixture, "repo");
if (!container) {
  await exec("git", ["init", "-q", "-b", "main", repository]);
  await exec("git", [
    "-C",
    repository,
    "-c",
    "user.name=Zack Fixture",
    "-c",
    "user.email=fixture@example.test",
    "commit",
    "--allow-empty",
    "-m",
    "Initialize proof",
  ]);
}
await writeFile(
  env.ZACK_RUNNER_CONFIG,
  JSON.stringify({
    harness: "fixture",
    autoUpdate: false,
    concurrency: 2,
    ...(!container
      ? {
          allowedDirectories: [repository],
          projects: { [`runner-${profile}`]: repository },
        }
      : {}),
    harnesses: {
      fixture: {
        command: container ? "/usr/local/bin/node" : process.execPath,
        start: [container ? "/worker/fixture.mjs" : fixtureHarness, "start"],
        resume: [
          container ? "/worker/fixture.mjs" : fixtureHarness,
          "resume",
          "{session}",
        ],
      },
    },
  }),
);

const worker = async () =>
  (await api("worker.list", {})).find(
    (row: { handle: string; online: boolean }) =>
      row.handle === agent && row.online,
  );
const run = async (task: number, state: string) =>
  (await api("run.list", { task })).find(
    (row: { state: string }) => row.state === state,
  );
const create = async (title: string, assignee?: string) =>
  (await api("task.create", { title, assignee, weight: "easy" })).num as number;
try {
  if (container) {
    await writeFile(join(fixture, "zack-token"), credentials.token, {
      mode: 0o600,
    });
    await exec("docker", ["volume", "create", profile]);
    await exec("docker", [
      "run",
      "--rm",
      "--user",
      "0:0",
      "--entrypoint",
      "sh",
      "--volume",
      `${fixture}:/input:ro`,
      "--volume",
      `${profile}:/worker`,
      container,
      "-c",
      "cp /input/runner.json /input/fixture.mjs /input/zack-token /worker && chown -R node:node /worker",
    ]);
    await exec("docker", [
      "run",
      "--detach",
      "--name",
      profile,
      "--network",
      process.env.ZACK_RUNNER_DOCKER_NETWORK ?? "host",
      "--env",
      `ZACK_URL=${process.env.ZACK_RUNNER_DOCKER_URL ?? origin}`,
      "--env",
      "ZACK_TOKEN_FILE=/worker/zack-token",
      "--env",
      "HOME=/worker",
      "--volume",
      `${profile}:/worker`,
      container,
    ]);
  } else if (foreground) {
    foregroundWorker = spawn(process.execPath, [cli, "runner", "start"], {
      env,
      stdio: "inherit",
    });
    foregroundExit = once(foregroundWorker, "close").catch(() => undefined);
    await once(foregroundWorker, "spawn");
  } else {
    await command("runner", "install");
    await command("runner", "install");
  }
  const registered = await until(worker, 90);
  assert(registered.harnesses.includes("fixture"));
  if (process.platform === "linux" && !container && !foreground) {
    const unit = `zack-runner-${profile}.service`;
    const before = (await command("runner", "status")).local.pid;
    await exec("systemctl", ["--user", "stop", unit]);
    await exec("systemctl", ["--user", "start", unit]);
    await until(async () => {
      const current = (await command("runner", "status")).local;
      return current?.state === "ready" && current.pid !== before
        ? current.pid
        : undefined;
    });
    console.log("Linux stop/start restarted the installed user service.");
  }
  const selected = { agent, harness: "fixture" };
  await api("worker.set-default", { scope: "personal", selection: selected });
  const task = await create("Fixture ohne Repo");
  await mcp("zack_worker", { action: "assign", task });
  const successful = await until(() => run(task, "succeeded"));
  assert.equal(successful.evidence, "Testausgabe geprüft");
  assert(
    (await api("run.output", { id: successful.id })).output.includes(
      "Lokale Harness-Ausgabe",
    ),
  );
  assert.equal((await api("task.get", { id: task })).status, "review");
  assert(
    (await mcp("zack_run", { action: "list", task }))[0].id === successful.id,
  );
  if (!container) {
    const status = await command("runner", "status");
    assert(status.running);
    const runs = await exec(
      process.execPath,
      [cli, "run", "list", String(task), "--json"],
      {
        env: { ...env, ZACK_TOKEN: ownerToken, ZACK_URL: origin },
        timeout: 30_000,
      },
    );
    assert.equal(JSON.parse(runs.stdout).data[0].state, "succeeded");
  }
  console.log(
    container
      ? "The worker container completed its task. REST and MCP agreed on the evidence."
      : "REST, MCP and CLI agreed on the machine, successful run and evidence.",
  );
  if (!container && process.env.ZACK_RUNNER_INSTALL_ONLY !== "1") {
    const project = `runner-${profile}`;
    await api("project.create", {
      slug: project,
      name: `Runner proof ${profile}`,
      tier: "firma",
    });
    const coding = await api("task.create", {
      title: "Fixture Code",
      project,
      assignee: agent,
    });
    const code = await until(() => run(coding.num, "succeeded"));
    assert(code.branch);
    const file = await exec("git", [
      "-C",
      repository,
      "show",
      `${code.branch}:proof.txt`,
    ]);
    assert.equal(file.stdout, "Zack worktree proof");
    await assert.rejects(
      exec("git", ["-C", repository, "show", "main:proof.txt"]),
    );
    console.log("The mapped code task committed in its own worktree.");
    const waitTask = await create("Fixture wartet", agent);
    const waiting = await until(() => run(waitTask, "needs_input"));
    await api("run.resume", { id: waiting.id, answer: "PDF" });
    const resumed = await until(() => run(waitTask, "succeeded"));
    assert.equal(resumed.id, waiting.id);
    assert.equal(resumed.externalRef, waiting.externalRef);
    assert.equal(resumed.evidence, "Format übernommen: PDF");

    const simultaneous = await Promise.all(
      [1, 2, 3].map((n) => create(`Fixture Parallel ${n}`, agent)),
    );
    await until(async () => {
      const active = await api("run.list", { active: true });
      const ours = active.filter((row: { task: number }) =>
        simultaneous.includes(row.task),
      );
      assert(ours.length <= 2);
      return ours.length === 2 || undefined;
    });
    await Promise.all(
      simultaneous.map((id) => until(() => run(id, "succeeded"))),
    );
    console.log(
      "Wait and resume kept the session ID. Three assignments respected the limit of two.",
    );

    const slow = await create("Fixture läuft lange", agent);
    const active = await until(() => run(slow, "running"));
    await api("run.cancel", { id: active.id });
    await until(() => run(slow, "cancelled"));
    await api("worker.control", { workerId: registered.id, state: "paused" });
    const paused = await create("Fixture pausiert", agent);
    await sleep(1500);
    assert(
      !(await run(paused, "running")) && !(await run(paused, "succeeded")),
    );
    await api("worker.control", { workerId: registered.id, state: "ready" });
    await until(() => run(paused, "succeeded"));
    await api("worker.control", {
      workerId: registered.id,
      state: "disconnected",
    });
    await until(async () => !(await worker()) || undefined);
    console.log("Stop, pause, recovery and disconnect passed.");
  }
} finally {
  if (container) await exec("docker", ["stop", profile]).catch(() => undefined);
  else if (foreground) {
    foregroundWorker?.kill();
    await foregroundExit;
  } else {
    await command("runner", "remove");
    console.log("User service removed.");
  }
  await rm(fixture, { recursive: true, force: true });
}
