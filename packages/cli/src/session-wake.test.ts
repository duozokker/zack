import { randomUUID } from "node:crypto";
import { mkdtemp, readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, expect, it, vi } from "vitest";
import {
  rememberSession,
  replayDispatches,
  resumeRegistered,
  wakeLocalSessions,
} from "./session-wake.ts";

afterEach(() => vi.unstubAllEnvs());

it.skipIf(process.platform === "win32")(
  "keeps a queue warning reserved and continues after a hanging headless harness",
  async () => {
    const cwd = await mkdtemp(join(tmpdir(), "wake-stubs-"));
    vi.stubEnv("XDG_STATE_HOME", cwd);
    vi.stubEnv("PATH", cwd);
    const sessions = [
      "codex",
      "claude-code",
      "claude-code",
      "claude-code",
      "gemini",
    ] as const;
    const ids = await Promise.all(
      sessions.map(async (harness, index) => {
        const id = randomUUID();
        await rememberSession(id, { harness, session: String(index), cwd });
        return id;
      }),
    );
    await writeFile(
      join(cwd, "codex"),
      `#!/bin/sh
if [ "$1" = app-server ]; then
  echo '{"status":"running"}'
else
  echo 'Warning: message was queued, but could not resume thread 1' >&2
fi
`,
      { mode: 0o700 },
    );
    await writeFile(
      join(cwd, "claude"),
      `#!/bin/sh
if [ "$2" = 3 ]; then /bin/cat >/dev/null; exit 1; fi
if [ "$2" = 1 ]; then exec /bin/sleep 120; fi
`,
      { mode: 0o700 },
    );
    await writeFile(join(cwd, "gemini"), "#!/missing-fixture-interpreter\n", {
      mode: 0o700,
    });
    const receipts: string[] = [];
    const api = vi.fn(async (name, args) => {
      if (name === "session.list")
        return { sessions: ids.map((id) => ({ id, state: "idle" })) };
      if (name === "session.receive") return { id: args.session, events: [] };
      receipts.push(args.status);
      return { accepted: true };
    });
    await wakeLocalSessions(
      api as Parameters<typeof wakeLocalSessions>[0],
      new AbortController().signal,
      1000,
    );
    expect(receipts).toEqual([
      "queueing",
      "queued",
      "handed",
      "uncertain",
      "handed",
      "delivered",
      "handed",
      "uncertain",
      "handed",
      "failed_before_input",
    ]);
  },
);

it
  .skipIf(process.platform === "win32")
  .each(["handed", "input", "delivered"] as const)(
  "continues once after the %s receipt reply is lost",
  async (lost) => {
    const cwd = await mkdtemp(join(tmpdir(), "dispatch-restart-"));
    vi.stubEnv("XDG_STATE_HOME", cwd);
    vi.stubEnv("PATH", cwd);
    const id = randomUUID(),
      batch = randomUUID();
    await rememberSession(id, {
      harness: "claude-code",
      session: "fixture",
      cwd,
    });
    await writeFile(
      join(cwd, "claude"),
      "#!/bin/sh\necho launched >> count\n/bin/cat >/dev/null\n",
      { mode: 0o700 },
    );
    let claimed = false,
      first = true;
    const receipts: string[] = [];
    const api = vi.fn(async (name, args) => {
      if (name === "session.list") return { sessions: [{ id, state: "idle" }] };
      if (name === "session.receive") {
        if (claimed) return { id: null, events: [] };
        claimed = true;
        return { id: batch, events: [{ kind: "task", cursor: 1 }] };
      }
      if (args.status === (lost === "input" ? "delivered" : lost) && first) {
        first = false;
        throw new Error("Committed, reply lost");
      }
      receipts.push(args.status);
      return { accepted: true };
    }) as Parameters<typeof wakeLocalSessions>[0];
    const signal = new AbortController().signal;
    if (lost === "handed") await wakeLocalSessions(api, signal);
    else {
      await expect(wakeLocalSessions(api, signal)).rejects.toThrow(
        "Committed, reply lost",
      );
      if (lost === "input") {
        // Model the durable image if the runner died after the native process
        // consumed input, before it could persist the native exit status.
        const { workerHome } = await import("./worker-config.ts");
        const journal = join(workerHome(), "dispatch", id, batch + ".json");
        const pending = JSON.parse(await readFile(journal, "utf8"));
        delete pending.result;
        await writeFile(journal, JSON.stringify(pending));
      }
    }
    if (lost === "handed")
      await replayDispatches(
        api,
        { harness: "claude-code", session: "fixture", cwd },
        id,
        signal,
      );
    else await wakeLocalSessions(api, signal);
    expect(receipts).toContain(lost === "input" ? "uncertain" : "delivered");
    expect(await readFile(join(cwd, "count"), "utf8")).toBe("launched\n");
  },
);

it.skipIf(process.platform === "win32")(
  "resumes a registered T3 target in its recorded directory and base",
  async () => {
    const cwd = await mkdtemp(join(tmpdir(), "registered-resume-"));
    vi.stubEnv("XDG_STATE_HOME", cwd);
    vi.stubEnv("PATH", cwd);
    const batch = randomUUID(),
      base = join(cwd, "stored base");
    await writeFile(
      join(cwd, "t3"),
      '#!/bin/sh\npwd > where\nprintf "%s\\n" "$@" > argv\n/bin/cat > input\n',
      { mode: 0o700 },
    );
    await resumeRegistered(
      {
        harness: "codex",
        session: "fixture",
        thread: "mcp:fixture",
        t3Base: base,
        cwd,
      },
      batch,
      "fixture data",
      new AbortController().signal,
      async () => {},
    );
    expect((await readFile(join(cwd, "argv"), "utf8")).split("\n")).toEqual([
      "thread",
      "send",
      "--base-dir",
      base,
      "mcp:fixture",
      "-",
      "",
    ]);
    expect((await readFile(join(cwd, "where"), "utf8")).trim()).toBe(cwd);
    expect(await readFile(join(cwd, "input"), "utf8")).toBe("fixture data");
  },
);
