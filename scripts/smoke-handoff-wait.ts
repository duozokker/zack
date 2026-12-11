import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtemp, readdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { promisify } from "node:util";
import {
  callOp,
  createDb,
  type OpInput,
  type OpName,
  type OpOutput,
  schema,
} from "../packages/core/src/index.ts";

const exec = promisify(execFile);
const url = process.env.ZACK_SMOKE_URL ?? "http://127.0.0.1:4392";
assert.ok(["localhost", "127.0.0.1"].includes(new URL(url).hostname));
const dbUrl = new URL(process.env.DATABASE_URL ?? "");
assert.ok(["localhost", "127.0.0.1"].includes(dbUrl.hostname));
assert.equal(dbUrl.pathname, "/zack_uebergaben");
const conn = createDb(dbUrl.toString());
const dir = await mkdtemp(join(process.cwd(), ".handoff-proof-"));
const suffix = crypto.randomUUID().slice(0, 8);
const handle = `wait-${suffix}`;
const [owner] = await conn.db
  .insert(schema.actor)
  .values({
    kind: "human",
    name: "Testperson",
    handle: `person-${suffix}`,
    role: "owner",
  })
  .returning();
const ctx = {
  db: conn.db,
  actor: owner,
  now: new Date(),
  via: "system" as const,
};
const tokens: string[] = [];
try {
  await callOp(ctx, "agent.create", { handle });
  const human = await callOp(ctx, "token.create", { name: "Smoke" });
  const agent = await callOp(ctx, "token.create", {
    name: "Smoke",
    actor: handle,
  });
  tokens.push(human.id, agent.id);
  async function api<N extends OpName>(
    op: N,
    input: OpInput<N>,
    token = human.token,
  ): Promise<OpOutput<N>> {
    const reply = await fetch(`${url}/api/v1/op/${op}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${token}`,
      },
      body: JSON.stringify(input),
    });
    const result = await reply.json();
    if (!result.ok) throw Error(`${op} ${JSON.stringify(result.error)}`);
    return result.data;
  }
  async function cli<T>(...args: string[]): Promise<T> {
    const { stdout } = await exec(
      process.execPath,
      ["packages/cli/src/main.ts", ...args, "--json"],
      {
        timeout: 45000,
        env: {
          ...process.env,
          ZACK_TOKEN: agent.token,
          ZACK_URL: url,
          XDG_CONFIG_HOME: dir,
          PATH: `${dir}:${process.env.PATH}`,
          ZACK_FIXTURE_DIR: dir,
        },
      },
    );
    return JSON.parse(stdout).data;
  }
  const task = await api("task.create", {
    title: "Auswahl prüfen",
    assignee: handle,
    options: ["Text", "PDF"],
    multiple: true,
  });
  const batch =
    await cli<Extract<OpOutput<"request.wait">, { events: unknown[] }>>("wait");
  assert.ok(
    batch.events.some((e) => e.kind === "assignment" && e.task === task.num),
  );
  const next = cli<Extract<OpOutput<"request.wait">, { events: unknown[] }>>(
    "wait",
    "--since",
    "last",
  );
  const locks = join(dir, "zack");
  const lockFile = (await readdir(locks)).find((name) =>
    name.endsWith(".lock"),
  );
  assert.ok(lockFile);
  const probe = new DatabaseSync(join(locks, lockFile));
  const timeout = Date.now() + 15000;
  try {
    for (;;) {
      try {
        probe.exec("PRAGMA busy_timeout=0; BEGIN IMMEDIATE; ROLLBACK");
      } catch (error) {
        if (
          error instanceof Error &&
          /database is locked|database is busy/i.test(error.message)
        )
          break;
        throw error;
      }
      assert.ok(
        Date.now() < timeout,
        "First listener did not acquire the checkpoint",
      );
      await sleep(50);
    }
    await assert.rejects(
      cli("wait", "--since", "last"),
      (error: Error & { stdout?: string }) =>
        !!error.stdout?.includes("listener is using this checkpoint"),
    );
  } finally {
    probe.close();
  }
  await api("comment.add", { id: task.num, text: "Beide Formate prüfen." });
  assert.ok(
    (await next).events.some(
      (e) => e.cursor > batch.cursor && e.message.includes("Beide Formate"),
    ),
  );
  if (process.platform !== "win32") {
    const binary = join(dir, "t3");
    await writeFile(
      binary,
      '#!/bin/sh\ncat > "$ZACK_FIXTURE_DIR/attempt"\nexit 1\n',
      { mode: 0o700 },
    );
    await api("comment.add", {
      id: task.num,
      text: "Bitte im gleichen Thread weiterlesen.",
    });
    await assert.rejects(cli("wait", "--resume", "t3", "fixture-thread"));
    await api("comment.add", {
      id: task.num,
      text: "Ein neuer Eintrag nach dem ersten Versuch.",
    });
    await writeFile(
      binary,
      '#!/bin/sh\n[ "$1" = thread ] && [ "$2" = send ] && [ "$3" = fixture-thread ] && [ "$4" = - ] || exit 1\ncat > "$ZACK_FIXTURE_DIR/delivered"\n',
    );
    await cli("wait", "--resume", "t3", "fixture-thread");
    const delivered = await readFile(join(dir, "delivered"), "utf8");
    assert.equal(delivered, await readFile(join(dir, "attempt"), "utf8"));
    assert.match(delivered, /"batchId":"[a-f0-9]{64}"/);
    assert.match(delivered, /im gleichen Thread/);
  }
  const taskAnswer = cli<{ answer: string[] }>(
    "task",
    "wait",
    `Z-${task.num}`,
    "--until-answered",
  );
  await sleep(600);
  await api(
    "task.answer",
    { id: task.num, selections: ["PDF", "Text"] },
    agent.token,
  );
  assert.deepEqual((await taskAnswer).answer, ["Text", "PDF"]);
  const q = {
    activity: "Ich prüfe die Vorlage.",
    blocker: "Die Auswahl fehlt.",
    question: "Welche Formate?",
    options: ["Text", "PDF"],
    recommended: "Text",
    reason: "Das ist lesbar.",
    fallback: "Ich nutze Text.",
    multiple: true,
    deadline: new Date(Date.now() + 60_000).toISOString(),
  };
  const ask = await api("request.ask", q, agent.token);
  const wait = cli<{ answer: string[] }>(
    "request",
    "wait",
    ask.id,
    "--until-answered",
  );
  await sleep(600);
  await api("request.answer", { id: ask.id, selections: ["PDF", "Text"] });
  assert.deepEqual((await wait).answer, ["Text", "PDF"]);
  const late = await api(
    "request.ask",
    { ...q, deadline: new Date(Date.now() + 2500).toISOString() },
    agent.token,
  );
  assert.equal(
    (
      await cli<{ answer: string }>(
        "request",
        "wait",
        late.id,
        "--until-answered",
      )
    ).answer,
    q.fallback,
  );
  console.log(
    "CLI/HTTP passed: assignment, saved cursor, human comment, task selections, request selections and deadline fallback.",
  );
} finally {
  for (const id of tokens) await callOp(ctx, "token.revoke", { id });
  await conn.close();
  await rm(dir, { recursive: true, force: true });
}
