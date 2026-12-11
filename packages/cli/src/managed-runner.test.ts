import { execFileSync } from "node:child_process";
import { access, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { isAbsolute, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { expect, it, vi } from "vitest";
import { desktopChecks, desktopIdle, desktopPaused } from "./desktop-runner.ts";
import { localLeaseEnd, reconnectDelay, runManaged } from "./managed-runner.ts";
import { trustedHttp } from "./trusted-http.ts";

// These tests configure an absolute fixture executable. Built-in providers
// must never be discovered from the developer's or CI worker's PATH.
vi.mock(import("./harness.ts"), async (load) => {
  const harness = await load();
  return {
    ...harness,
    resolveExecutable: async (command: string) =>
      isAbsolute(command) ? harness.resolveExecutable(command) : null,
  };
});

vi.mock(import("node:os"), async (load) => {
  const os = await load();
  return { ...os, homedir: vi.fn(os.homedir) };
});

vi.mock(import("./desktop-runner.ts"), async (original) => ({
  ...(await original()),
  desktopChecks: vi.fn(async () => [{ ok: true, detail: "fixture" }]),
  desktopIdle: vi.fn(),
  desktopPaused: vi.fn(async () => false),
  notifyDesktop: async () => {},
}));

it("charges elapsed request time to the lease without using wall-clock time", () => {
  const skew = vi.spyOn(Date, "now").mockReturnValue(9_000_000_000);
  try {
    expect(localLeaseEnd(1000, 40_000) - 4600).toBe(34_900);
    expect(localLeaseEnd(1000, 1000) - 2200).toBeLessThan(0);
    skew.mockReturnValue(-9_000_000_000);
    expect(localLeaseEnd(1000, 40_000) - 4600).toBe(34_900);
  } finally {
    skew.mockRestore();
  }
});

it("spreads reconnect attempts around the base delay and keeps the upper bound", () => {
  expect(reconnectDelay(4000, 0)).toBe(3000);
  expect(reconnectDelay(4000, 1)).toBe(5000);
  expect(reconnectDelay(30_000, 1)).toBe(30_000);
});

it.each([
  ["http://localhost:3000", true],
  ["http://127.0.0.1:3000", true],
  ["http://[::1]:3000", true],
  ["https://zack.example.test", true],
  ["http://zack.example.test", false],
  ["http://localhost.example.test", false],
])(
  "accepts only authenticated update transport or loopback at %s",
  (url, expected) => {
    expect(trustedHttp(url)).toBe(expected);
  },
);

it("coalesces a task-event burst while keeping pulses off the queue wake path", async () => {
  const root = await mkdtemp(join(tmpdir(), "zack-pulse-test-"));
  const stop = new AbortController();
  const encoder = new TextEncoder();
  const config = join(root, "runner.json");
  let stream: ReadableStreamDefaultController<Uint8Array> | undefined;
  const versionReads = vi.fn();
  let pulses = 0;
  let scans = 0;
  await writeFile(config, JSON.stringify({ autoUpdate: false }));
  vi.stubEnv("ZACK_RUNNER_CONFIG", config);
  vi.stubEnv("XDG_STATE_HOME", root);
  vi.stubEnv("ZACK_PROFILE", "burst-test");
  vi.stubGlobal("fetch", async (input: string) => {
    const path = new URL(input).pathname;
    if (path.endsWith("/stream"))
      return new Response(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
          },
        }),
        { headers: { "content-type": "text/event-stream" } },
      );
    if (path.endsWith("/worker.pulse")) pulses++;
    if (path.endsWith("/worker.queue")) scans++;
    const data = path.endsWith("/me")
      ? { kind: "agent", handle: "fixture" }
      : path.endsWith("/worker.queue")
        ? { tasks: [], waiting: [] }
        : { state: "ready" };
    const response = Response.json({ ok: true, data });
    vi.spyOn(response.headers, "get").mockImplementation(versionReads);
    return response;
  });
  const worker = runManaged(
    { url: "http://localhost", token: "fixture" },
    stop.signal,
  );
  try {
    await vi.waitFor(() => expect(scans).toBeGreaterThan(0));
    await sleep(350);
    const prior = scans;
    const event = 'data: {"entity":"task","op":"task.update","id":"fixture"}\n';
    stream?.enqueue(encoder.encode(event.repeat(100)));
    await vi.waitFor(() => expect(scans).toBe(prior + 1));
    expect(pulses).toBe(1);
    expect(versionReads).not.toHaveBeenCalledWith("x-zack-version");
  } finally {
    stop.abort();
    stream?.close();
    await worker;
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    await rm(root, { recursive: true, force: true });
  }
});

it("asks for current credentials on every call instead of keeping the first token", async () => {
  const root = await mkdtemp(join(tmpdir(), "zack-token-test-"));
  const stop = new AbortController();
  const config = join(root, "runner.json");
  const used = new Set<string>();
  let calls = 0;
  await writeFile(config, JSON.stringify({ autoUpdate: false }));
  vi.stubEnv("ZACK_RUNNER_CONFIG", config);
  vi.stubEnv("XDG_STATE_HOME", root);
  vi.stubEnv("ZACK_PROFILE", "token-test");
  vi.stubGlobal(
    "fetch",
    async (input: string, init?: { headers?: Record<string, string> }) => {
      const path = new URL(input).pathname;
      used.add(new Headers(init?.headers).get("authorization") ?? "");
      if (path.endsWith("/stream"))
        return new Response(new ReadableStream(), {
          headers: { "content-type": "text/event-stream" },
        });
      const data = path.endsWith("/me")
        ? { kind: "agent", handle: "fixture" }
        : path.endsWith("/worker.queue")
          ? { tasks: [], waiting: [] }
          : { state: "ready" };
      return Response.json({ ok: true, data });
    },
  );
  // A refresh every call: what a 15-minute access token does over hours.
  const current = async () => ({
    url: "http://localhost",
    token: `fresh-${++calls}`,
  });
  const worker = runManaged(
    { url: "http://localhost", token: "first" },
    stop.signal,
    false,
    current,
  );
  try {
    await vi.waitFor(() => expect(calls).toBeGreaterThan(2));
    expect([...used].some((value) => value.startsWith("Bearer fresh-"))).toBe(
      true,
    );
    expect(used.has("Bearer first")).toBe(false);
  } finally {
    stop.abort();
    await worker;
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    await rm(root, { recursive: true, force: true });
  }
});

it.each(["launch heartbeat", "desktop setup", "pause during final check"])(
  "defers a desktop claim if the console becomes unavailable during %s",
  async (phase) => {
    const root = await mkdtemp(join(tmpdir(), "zack-desktop-race-"));
    // Give this simulated console its own real runner lock across concurrent checkouts.
    vi.mocked(homedir).mockReturnValue(root);
    const launched = join(root, "spawned");
    const stop = new AbortController();
    const config = join(root, "runner.json");
    const script = join(root, "launch.mjs");
    const receipts: unknown[] = [];
    let launchAuthorised = false;
    let cancelRequests = 0;
    await writeFile(
      script,
      `import { writeFileSync } from "node:fs"; writeFileSync(${JSON.stringify(launched)}, "yes");`,
    );
    await writeFile(
      config,
      JSON.stringify({
        desktop: { peekaboo: script, bridgeSocket: script },
        harnesses: {
          desktop: {
            command: process.execPath,
            desktop: true,
            start: [script],
          },
        },
      }),
    );
    vi.stubEnv("ZACK_RUNNER_CONFIG", config);
    vi.stubEnv("XDG_STATE_HOME", root);
    vi.stubEnv("ZACK_PROFILE", "desktop-test");
    vi.mocked(desktopPaused).mockImplementation(
      async () => phase === "pause during final check" && launchAuthorised,
    );
    vi.mocked(desktopIdle).mockImplementation(async () => {
      if (phase === "pause during final check" && launchAuthorised)
        await sleep(650);
      return !launchAuthorised;
    });
    vi.mocked(desktopChecks).mockResolvedValue([
      { ok: true, detail: "fixture" },
    ]);
    if (phase === "desktop setup")
      vi.mocked(desktopChecks)
        .mockResolvedValueOnce([{ ok: true, detail: "fixture" }])
        .mockResolvedValueOnce([
          { ok: false, detail: "Grafische Sitzung verloren." },
        ]);
    vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
      const op = new URL(input).pathname.split("/").at(-1);
      const body = JSON.parse(String(init?.body ?? "{}"));
      const lease = {
        id: "run",
        leaseRemainingMs: 40_000,
        turnLeaseId: "turn",
      };
      const data = {
        me: { kind: "agent", handle: "fixture", recipientLanguage: "de" },
        "worker.queue": {
          tasks: [
            { num: 1, project: null, preference: { harness: "desktop" } },
          ],
          waiting: [],
        },
        "worker.pulse": { state: "ready" },
        "run.start": {
          ...lease,
          harness: "desktop",
          instructions: { title: "Test", comments: [] },
        },
        "run.heartbeat": lease,
        prime: { projects: [] },
      }[op ?? ""];
      if (op === "run.heartbeat" && body.launch) launchAuthorised = true;
      if (op === "run.cancel") cancelRequests++;
      if (op === "run.finish") receipts.push(body);
      return Response.json({ ok: true, data: data ?? {} });
    });
    try {
      await runManaged(
        { url: "http://localhost", token: "fixture" },
        stop.signal,
        true,
      );
      expect(launchAuthorised).toBe(phase !== "desktop setup");
      expect(cancelRequests).toBe(0);
      await expect(access(launched)).rejects.toMatchObject({ code: "ENOENT" });
      expect(receipts).toEqual([
        expect.objectContaining({
          deferred: true,
          outcome: "blocked",
          evidence:
            phase === "desktop setup"
              ? "Grafische Sitzung verloren."
              : "Der Mac ist gerade nicht frei.",
        }),
      ]);
    } finally {
      stop.abort();
      vi.resetAllMocks();
      vi.unstubAllEnvs();
      vi.unstubAllGlobals();
      await rm(root, { recursive: true, force: true });
    }
  },
);

it.each(["other-turn", "provider-turn-1"])(
  "a disconnected worker checks the suspended T3 receipt for %s",
  async (receiptId) => {
    const root = await mkdtemp(join(tmpdir(), "zack-t3-stop-"));
    const config = join(root, "runner.json");
    const tokenFile = join(root, "t3-token");
    const calls: string[] = [];
    const finishes: unknown[] = [];
    await writeFile(tokenFile, "fixture");
    await writeFile(
      config,
      JSON.stringify({
        t3: {
          endpoint: "http://localhost/t3",
          tokenFile,
          projectId: "project",
        },
      }),
    );
    vi.stubEnv("ZACK_RUNNER_CONFIG", config);
    vi.stubEnv("XDG_STATE_HOME", root);
    vi.stubEnv("ZACK_PROFILE", "t3-test");
    vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
      const op = new URL(input).pathname.split("/").at(-1);
      const body = JSON.parse(String(init?.body ?? "{}"));
      if (op === "t3") {
        if (body.method === "initialize")
          return Response.json({ result: { protocolVersion: "2025-11-25" } });
        if (body.method === "notifications/initialized")
          return new Response(null, { status: 202 });
        const { name, arguments: args } = body.params;
        calls.push(name);
        expect(args).toMatchObject({
          threadId: "thread-1",
          runId: "provider-turn-1",
        });
        return Response.json({
          result: {
            structuredContent:
              name === "t3_thread_interrupt"
                ? { status: "interrupt_requested" }
                : { status: "interrupted", runId: receiptId },
          },
        });
      }
      if (op === "run.finish") finishes.push(body);
      const data = {
        me: { kind: "agent", handle: "fixture" },
        "worker.pulse": { state: "disconnected" },
        "worker.queue": {
          tasks: [],
          waiting: [
            {
              id: "run",
              task: 1,
              harness: "t3",
              cancelRequestedAt: "now",
              externalRef: "thread-1",
              providerRunId: "provider-turn-1",
              turnLeaseId: "turn",
            },
          ],
        },
      }[op ?? ""];
      return Response.json({ ok: true, data: data ?? {} });
    });
    try {
      await runManaged(
        { url: "http://localhost", token: "fixture" },
        AbortSignal.timeout(6000),
        true,
      );
      expect(calls).toEqual(["t3_thread_interrupt", "t3_thread_wait"]);
      expect(finishes).toEqual(
        receiptId === "provider-turn-1"
          ? [
              expect.objectContaining({
                id: "run",
                providerRunId: "provider-turn-1",
                turnLeaseId: "turn",
                stopConfirmed: true,
                outcome: "cancelled",
              }),
            ]
          : [],
      );
    } finally {
      vi.unstubAllEnvs();
      vi.unstubAllGlobals();
      await rm(root, { recursive: true, force: true });
    }
  },
);

it.each([
  ["missing", "Die Sitzungsdatei fehlt oder ist ungültig.", "de"],
  ["missing", "The session file is missing or invalid.", "en"],
  ["malformed", "Die Sitzungsdatei fehlt oder ist ungültig.", "de"],
  ["unreadable", "Die Sitzungsdatei ist nicht lesbar.", "de"],
  [
    "missing desktop executable",
    "Der konfigurierte Harness ist nicht verfügbar.",
    "de",
  ],
  [
    "unwritable launch files",
    "Die Startdatei des Harness konnte nicht gespeichert werden.",
    "de",
  ],
])(
  "reports %s during resumed preparation without marking it launched",
  async (failure, evidence, recipientLanguage) => {
    const root = await mkdtemp(join(tmpdir(), "zack-resume-prep-"));
    const config = join(root, "runner.json");
    const folder = join(root, "zack", "runner", "resume-test", "runs", "run");
    const session = join(folder, "session.json");
    const missingHarness = failure === "missing desktop executable";
    await mkdir(folder, { recursive: true });
    if (failure === "unreadable") await mkdir(session);
    if (failure === "malformed") await writeFile(session, "{");
    if (missingHarness || failure === "unwritable launch files")
      await writeFile(session, JSON.stringify({ workspace: { cwd: root } }));
    if (failure === "unwritable launch files")
      await mkdir(join(folder, "schema.json"));
    if (missingHarness) vi.mocked(desktopIdle).mockResolvedValue(true);
    await writeFile(
      config,
      JSON.stringify({
        allowedDirectories: [root],
        desktop: missingHarness
          ? { peekaboo: root, bridgeSocket: root }
          : undefined,
        harnesses: {
          fixture: {
            command: missingHarness
              ? join(root, "missing-harness")
              : process.execPath,
            desktop: missingHarness,
            start: [],
            resume: ["{session}"],
          },
        },
      }),
    );
    vi.stubEnv("ZACK_RUNNER_CONFIG", config);
    vi.stubEnv("XDG_STATE_HOME", root);
    vi.stubEnv("ZACK_PROFILE", "resume-test");
    const calls: string[] = [];
    const finishes: unknown[] = [];
    vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
      const op = new URL(input).pathname.split("/").at(-1) ?? "";
      calls.push(op);
      if (op === "run.finish") finishes.push(JSON.parse(String(init?.body)));
      const data = {
        me: { kind: "agent", handle: "fixture", recipientLanguage },
        "worker.pulse": { state: "ready" },
        "worker.queue": {
          tasks: [],
          waiting: [{ id: "run", task: 1, harness: "fixture", ready: true }],
        },
        "run.continue": {
          id: "run",
          harness: "fixture",
          externalRef: "previous",
          answer: "PDF",
          turnLeaseId: "turn",
          leaseRemainingMs: 40_000,
        },
        "run.heartbeat": { leaseRemainingMs: 40_000 },
      }[op];
      return Response.json({ ok: true, data: data ?? {} });
    });
    try {
      await runManaged(
        { url: "http://localhost", token: "fixture" },
        AbortSignal.timeout(6000),
        true,
      );
      expect(calls).toContain("run.continue");
      expect(calls).not.toContain("run.heartbeat");
      expect(finishes).toEqual([
        expect.objectContaining({ id: "run", outcome: "blocked", evidence }),
      ]);
    } finally {
      vi.unstubAllEnvs();
      vi.unstubAllGlobals();
      await rm(root, { recursive: true, force: true });
    }
  },
);

it("starts the managed worktree at the approved commit when the mapped HEAD moves", async () => {
  const root = await mkdtemp(join(tmpdir(), "zack-approved-worktree-"));
  const repo = join(root, "repo");
  const config = join(root, "runner.json");
  const script = join(root, "fixture.mjs");
  const git = (...args: string[]) =>
    execFileSync("git", args, {
      cwd: repo,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  await mkdir(repo);
  git("init");
  const commit = (title: string) =>
    git(
      "-c",
      "user.name=Fixture",
      "-c",
      "user.email=fixture@example.test",
      "commit",
      "--allow-empty",
      "-m",
      title,
    );
  commit("Approved");
  const approved = git("rev-parse", "HEAD");
  await writeFile(
    script,
    `
    import { execFileSync } from "node:child_process";
    if (execFileSync(process.execPath, ["-p", "process.env.ZACK_RUNNER_IMMUTABLE"], {encoding:"utf8"}).trim() !== "1") process.exit(1);
    const head = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
    console.log(JSON.stringify({ outcome: "blocked", bullets: [], evidence: head }));
  `,
  );
  await writeFile(
    config,
    JSON.stringify({
      allowedDirectories: [root],
      autoUpdate: false,
      projects: { fixture: repo },
      harness: "fixture",
      harnesses: { fixture: { command: process.execPath, start: [script] } },
    }),
  );
  vi.stubEnv("ZACK_RUNNER_CONFIG", config);
  vi.stubEnv("XDG_STATE_HOME", root);
  vi.stubEnv("ZACK_PROFILE", "approved-test");
  const finishes: unknown[] = [];
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    const op = new URL(input).pathname.split("/").at(-1) ?? "";
    const body = JSON.parse(String(init?.body ?? "{}"));
    const lease = { id: "run", leaseRemainingMs: 40_000, turnLeaseId: "turn" };
    if (op === "run.start") {
      expect(body).toMatchObject({ repo, baseCommit: approved });
      commit("Moved");
    }
    if (op === "run.finish") finishes.push(body);
    const data = {
      me: { kind: "agent", handle: "fixture" },
      "worker.queue": {
        tasks: [{ num: 1, project: "fixture", preference: null }],
        waiting: [],
      },
      "worker.pulse": { state: "ready" },
      "run.start": {
        ...lease,
        harness: "fixture",
        checkout: { repo, baseCommit: approved },
        instructions: { title: "Test", comments: [] },
      },
      "run.heartbeat": lease,
      prime: { projects: [] },
    }[op];
    return Response.json({ ok: true, data: data ?? {} });
  });
  try {
    await runManaged(
      { url: "http://localhost", token: "fixture" },
      AbortSignal.timeout(6000),
      true,
    );
    expect(git("rev-parse", "HEAD")).not.toBe(approved);
    expect(finishes).toEqual([expect.objectContaining({ evidence: approved })]);
  } finally {
    vi.unstubAllEnvs();
    vi.unstubAllGlobals();
    await rm(root, { recursive: true, force: true });
  }
});
