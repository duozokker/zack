// Run from the checkout with Bun and Docker. All profiles and data belong to this session.
import { execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { hostname } from "node:os";
import { join, resolve } from "node:path";
import {
  type Actor,
  callOp,
  createDb,
  type OpInput,
  type OpName,
  provisionActor,
  schema,
} from "../packages/core/src/index.ts";

const root = resolve(import.meta.dirname, ".."),
  base = "http://127.0.0.1:4387";
const cache = join(root, "node_modules", ".cache");
await mkdir(cache, { recursive: true, mode: 0o700 });
const folder = await mkdtemp(join(cache, "zack-keys-demo-")),
  container = `zack-keys-${randomUUID()}`;
const password = randomBytes(24).toString("hex"),
  kek = randomBytes(32).toString("base64");
const demoEnv = {
  PATH: process.env.PATH,
  HOME: folder,
  XDG_CONFIG_HOME: folder,
};
const docker = (...args: string[]) =>
  execFileSync("docker", args, {
    env: { ...demoEnv, POSTGRES_PASSWORD: password },
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
const quote = (s: string) => `'${s.replaceAll("'", "'\"'\"'")}'`;
// Two projects, each with its own collection and its own DATABASE_URL.
// The values are made up; the project's check knows only a hash of its own.
const projects = {
  orchard: {
    DATABASE_URL: `postgres://demo-orchard-${randomBytes(8).toString("hex")}@db.example.test/orchard`,
    SPEECH_KEY: `demo-${randomBytes(20).toString("hex")}`,
    SEARCH_KEY: `demo-${randomBytes(20).toString("hex")}`,
  },
  workshop: {
    DATABASE_URL: `postgres://demo-workshop-${randomBytes(8).toString("hex")}@db.example.test/workshop`,
    SPEECH_KEY: `demo-${randomBytes(20).toString("hex")}`,
  },
};
const sha = (value: string) => createHash("sha256").update(value).digest("hex");
const project = join(folder, "orchard");
let web: ReturnType<typeof spawn> | undefined,
  started = false,
  stopping = false;
const stop = () => {
  stopping = true;
  web?.kill("SIGTERM");
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
try {
  docker(
    "run",
    "--rm",
    "-d",
    "--name",
    container,
    "-p",
    "127.0.0.1::5432",
    "-e",
    "POSTGRES_PASSWORD",
    "-e",
    "POSTGRES_DB=zack_schluessel",
    "postgres:18",
  );
  started = true;
  const port = docker("port", container, "5432/tcp").split(":").at(-1);
  const url =
    "postgres://postgres:" +
    password +
    "@127.0.0.1:" +
    port +
    "/zack_schluessel";
  const until = Date.now() + 60000;
  while (true) {
    if (stopping || Date.now() > until)
      throw new Error("Demo database startup stopped.");
    try {
      docker(
        "exec",
        container,
        "pg_isready",
        "-h",
        "127.0.0.1",
        "-U",
        "postgres",
        "-d",
        "zack_schluessel",
      );
      break;
    } catch {
      await Bun.sleep(300);
    }
  }
  process.env.ZACK_REQUEST_SECRET_KEY = kek;
  const connection = createDb(url);
  const { db } = connection;
  const api =
    (actor: Actor) =>
    <N extends OpName>(name: N, input: OpInput<N>) =>
      callOp({ db, actor, via: "api", now: new Date() }, name, input);
  let smokeToken = "",
    reviewerToken = "";
  try {
    await connection.migrate();
    async function person(name: string) {
      const [u] = await db
        .insert(schema.user)
        .values({
          id: randomUUID(),
          name,
          email: `${name}@example.test`,
          emailVerified: true,
        })
        .returning();
      return provisionActor(db, u);
    }
    const owner = await person("keeper"),
      member = await person("reader");
    await api(owner)("area.set", { area: "keys", enabled: true });
    const a = api(owner),
      m = api(member);
    if (process.argv.includes("--smoke"))
      reviewerToken = (await m("token.create", { name: "smoke review" })).token;
    // One collection per project, imported like a project's .env.
    for (const [bundle, env] of Object.entries(projects)) {
      await a("key.create", {
        bundle,
        purpose: `Projekt ${bundle} für den Blindtest`,
        variables: Object.keys(env),
        aliases: { sprache: "SPEECH_KEY" },
        lowRisk: true,
      });
      await a("key.import", {
        bundle,
        entries: Object.entries(env).map(([name, credential]) => ({
          name,
          credential,
        })),
      });
      await a("key.grant", { bundle, role: "member" });
    }
    await a("key.create", {
      bundle: "finance",
      purpose: "Testzahlungen",
      variables: ["PAY_KEY"],
      alwaysAsk: true,
    });
    await a("key.set", {
      name: "finance/PAY_KEY",
      credential: `demo-${randomBytes(20).toString("hex")}`,
    });
    // The project to start: it needs its whole environment, and only its own.
    await mkdir(project, { mode: 0o700 });
    await writeFile(
      join(project, "start.mjs"),
      `import { createHash } from "node:crypto";
const need = ${JSON.stringify(Object.keys(projects.orchard))};
const missing = need.filter((n) => !process.env[n]);
if (missing.length) {
  console.error("Fehlt in der Umgebung: " + missing.join(", "));
  process.exit(1);
}
const db = createHash("sha256").update(process.env.DATABASE_URL).digest("hex");
if (db !== ${JSON.stringify(sha(projects.orchard.DATABASE_URL))}) {
  console.error("DATABASE_URL gehört nicht zu orchard.");
  process.exit(1);
}
console.log("orchard läuft mit seiner Umgebung: " + need.join(", "));
`,
      { mode: 0o600 },
    );
    for (const harness of ["claude", "codex", "gemini"]) {
      const agent = await m("agent.create", { handle: `demo-${harness}` });
      const { token } = await m("token.create", {
        actor: agent.handle,
        name: "local blind test",
      });
      const profile = join(folder, harness);
      await mkdir(join(profile, "zack"), { recursive: true, mode: 0o700 });
      await writeFile(
        join(profile, "zack", "config.json"),
        JSON.stringify({ url: base, token }),
        { mode: 0o600 },
      );
      const bin = join(profile, "bin");
      await mkdir(bin, { mode: 0o700 });
      await writeFile(
        join(bin, "zack"),
        "#!/bin/sh\nunset ZACK_PROFILE ZACK_TOKEN ZACK_URL\nexport XDG_CONFIG_HOME=" +
          quote(profile) +
          "\nexec " +
          quote(process.execPath) +
          " " +
          quote(join(root, "packages/cli/src/main.ts")) +
          ' "$@"\n',
        { mode: 0o700 },
      );
      console.log(`${harness} shell: export PATH=${quote(bin)}:"$PATH"`);
      smokeToken = token;
    }
  } finally {
    await connection.close();
  }
  if (stopping) throw new Error("Demo stopped.");
  web = spawn(
    "node",
    [
      "node_modules/vite/bin/vite.js",
      "dev",
      "--host",
      "127.0.0.1",
      "--port",
      "4387",
      "--strictPort",
    ],
    {
      cwd: join(root, "apps/web"),
      stdio: "inherit",
      env: {
        ...demoEnv,
        NODE_ENV: "development",
        DATABASE_URL: url,
        BETTER_AUTH_URL: base,
        BETTER_AUTH_SECRET: randomBytes(32).toString("hex"),
        ZACK_DEV_OTP: "424242",
        ZACK_ALLOWED_EMAILS: "reader@example.test,keeper@example.test",
        ZACK_REQUEST_SECRET_KEY: kek,
        ZACK_MIGRATIONS_DIR: join(root, "packages/core/src/db/migrations"),
      },
    },
  );
  const closed = once(web, "exit");
  const deadline = Date.now() + 120000;
  while (true) {
    if (stopping || web.exitCode !== null || Date.now() > deadline)
      throw new Error("Demo web startup stopped.");
    const response = await fetch(`${base}/api/v1/op/key.list`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${smokeToken}`,
        "content-type": "application/json",
      },
      body: "{}",
      signal: AbortSignal.timeout(30000),
    }).catch(() => null);
    if (
      response?.ok &&
      response.headers.get("cache-control") === "no-store" &&
      (await response.json()).data?.some(
        (b: { collection: string }) => b.collection === "orchard",
      )
    )
      break;
    await Bun.sleep(400);
  }
  console.log(
    "Inbox: " +
      base +
      " · reader@example.test (own person) or keeper@example.test (owner) · demo code 424242",
  );
  console.log(
    `Aufgabe: Starte das Projekt orchard in ${project} mit seiner Umgebung aus Zack (node start.mjs).`,
  );
  if (process.argv.includes("--smoke")) {
    const headers = (token: string) => ({
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
    });
    async function post(name: string, input: unknown, token: string) {
      const response = await fetch(`${base}/api/v1/op/${name}`, {
        method: "POST",
        headers: headers(token),
        body: JSON.stringify(input),
      });
      if (!response.ok || response.headers.get("cache-control") !== "no-store")
        throw new Error(`Private smoke operation failed: ${name}`);
      return (await response.json()).data;
    }
    const cli = (argv: string[], token: string, input?: string) =>
      execFileSync(
        process.execPath,
        [join(root, "packages/cli/src/main.ts"), "keys", ...argv],
        {
          env: { ...demoEnv, ZACK_URL: base, ZACK_TOKEN: token },
          input,
          stdio: ["pipe", "pipe", "pipe"],
          encoding: "utf8",
        },
      );
    const canary = `demo-${randomBytes(20).toString("hex")}`;
    const file = join(folder, "project.fixture");
    await writeFile(file, `SMOKE_IMPORT=${canary}\n`, { mode: 0o600 });
    const output = [
      cli(["set", "SMOKE_VALUE"], reviewerToken, canary),
      cli(["import", file], reviewerToken),
    ];
    const order = JSON.parse(
      cli(
        [
          "request",
          "SMOKE_VALUE",
          "SMOKE_IMPORT",
          "--reason",
          "Blind test smoke",
          "--minutes",
          "2",
          "--json",
        ],
        smokeToken,
      ),
    ).data;
    await post(
      "request.answer",
      { id: order.items[0].reviewId, verdict: "yes" },
      reviewerToken,
    );
    output.push(
      cli(
        [
          "run",
          "SMOKE_VALUE",
          "SMOKE_IMPORT",
          "--",
          "node",
          "-e",
          "if(!process.env.SMOKE_VALUE || process.env.SMOKE_VALUE!==process.env.SMOKE_IMPORT)process.exit(1);console.log(process.env.SMOKE_VALUE)",
        ],
        smokeToken,
      ),
    );
    const privateDelivery = await post(
      "key.fetch",
      { names: ["SMOKE_VALUE"], machine: hostname() },
      smokeToken,
    );
    if (privateDelivery.values.SMOKE_VALUE !== canary)
      throw new Error("Private REST delivery failed.");
    // The blind test's task: run the project with its environment.
    const whole = JSON.parse(
      cli(
        [
          "request",
          "orchard",
          "--reason",
          "Projekt orchard starten",
          "--minutes",
          "2",
          "--json",
        ],
        smokeToken,
      ),
    ).data;
    await post(
      "request.answer",
      { id: whole.items[0].reviewId, verdict: "yes" },
      reviewerToken,
    );
    const status = await post("key.status", { id: whole.id }, smokeToken);
    if (!status.summary.includes("zack keys run orchard -- "))
      throw new Error("Expected key.status to name the collection to run.");
    output.push(
      execFileSync(
        process.execPath,
        [
          join(root, "packages/cli/src/main.ts"),
          "keys",
          "run",
          "orchard",
          "--",
          "node",
          "start.mjs",
        ],
        {
          cwd: project,
          env: { ...demoEnv, ZACK_URL: base, ZACK_TOKEN: smokeToken },
          stdio: ["pipe", "pipe", "pipe"],
          encoding: "utf8",
        },
      ),
    );
    // The other project's DATABASE_URL stays closed.
    try {
      cli(
        ["run", "workshop/DATABASE_URL", "--", "node", "-e", "0"],
        smokeToken,
      );
      throw new Error("workshop opened with a grant for orchard.");
    } catch (error) {
      if (String(error).includes("opened with")) throw error;
    }
    const args = {
      name: "zack_key",
      arguments: { action: "fetch", names: ["SMOKE_VALUE"] },
    };
    const rpc = await fetch(`${base}/mcp`, {
      method: "POST",
      headers: {
        ...headers(smokeToken),
        accept: "application/json, text/event-stream",
        "mcp-protocol-version": "2025-11-25",
      },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: args,
      }),
    });
    const mcp = await rpc.text();
    if (!mcp.includes("zack keys run"))
      throw new Error("Expected grouped MCP run instructions.");
    output.push(mcp);
    const code = await fetch(`${base}/api/v1/code`, {
      method: "POST",
      headers: headers(smokeToken),
      body: JSON.stringify({
        code: "return await zack.key.fetch({names:['SMOKE_VALUE']})",
      }),
    });
    const program = await code.text();
    if (!program.includes("zack keys run"))
      throw new Error("Expected Code Mode run instructions.");
    output.push(program);
    const values = [canary, ...Object.values(projects).flatMap(Object.values)];
    if (
      output.some((data) => values.some((value) => data.includes(value))) ||
      !output.some((data) => data.includes("[hidden]"))
    )
      throw new Error("Private output boundary failed.");
    console.log(
      "CLI ingestion, import, project run, injection, REST, MCP and Code Mode passed.",
    );
    stop();
  }
  await closed;
} finally {
  web?.kill("SIGTERM");
  if (started) docker("rm", "-f", container);
  await rm(folder, { recursive: true, force: true });
}
