import { type ChildProcess, spawn } from "node:child_process";
import { once } from "node:events";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { type AddressInfo, createServer } from "node:net";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { SQL } from "bun";
import { captureSignal, interruptChild } from "./lifecycle.ts";
import type { Lang } from "./script.ts";

export const REPO_ROOT = resolve(import.meta.dirname, "../../..");

const DEFAULT_LOCAL_PG = "postgres://zack:zack@127.0.0.1:54417/zack";
// Deterministic local-only 32-byte key so encrypted key-store demo fixtures work
// during headless video renders without reading any real credentials.
const DEMO_SECRET_KEY = Buffer.alloc(32, 0x5a).toString("base64");
const DEMO_AUTH_SECRET = "zack-video-demo-auth-secret-32-bytes-minimum-000";

async function isHealthy(baseUrl: string): Promise<boolean> {
  try {
    const res = await fetch(`${baseUrl}/api/health`, {
      proxy: false,
      redirect: "error",
      signal: AbortSignal.timeout(10000),
    });
    return res.ok;
  } catch {
    return false;
  }
}

export type ServerHandle = {
  baseUrl: string;
  otp: string;
  ownerEmail: string;
  databaseUrl: string;
  lang: Lang;
  stop: () => Promise<void>;
};

async function createEphemeralDb(lang: Lang) {
  const parsed = new URL(DEFAULT_LOCAL_PG);
  const dbName = `zack_video_${lang}_${process.pid}_${Date.now().toString(36)}`;
  const adminUrl = new URL(DEFAULT_LOCAL_PG);
  adminUrl.pathname = "/postgres";
  const admin = new SQL(adminUrl.toString());
  try {
    await admin.unsafe(`create database "${dbName}"`);
  } finally {
    await admin.close();
  }
  parsed.pathname = `/${dbName}`;
  return {
    databaseUrl: parsed.toString(),
    dbName,
    async drop() {
      const cleaner = new SQL(adminUrl.toString());
      try {
        await cleaner.unsafe(
          `select pg_terminate_backend(pid) from pg_stat_activity where datname = '${dbName}' and pid <> pg_backend_pid()`,
        );
        await cleaner.unsafe(`drop database if exists "${dbName}"`);
      } finally {
        await cleaner.close();
      }
    },
  };
}

/** The Vite and Nitro dotenv loaders see only this temporary app root. */
export async function ensureDevServer(opts?: {
  lang?: Lang;
  desktopRelease?: boolean;
}): Promise<ServerHandle> {
  const lang = opts?.lang ?? "de";
  if (lang !== "de" && lang !== "en")
    throw new Error("Unsupported render language");
  const signal = captureSignal();
  signal?.throwIfAborted();
  const home = mkdtempSync(resolve(tmpdir(), "zack-video-home-"));
  const app = resolve(home, "apps/web");
  const otp = "424242";
  const ownerEmail = "toni@example.test";
  let db: Awaited<ReturnType<typeof createEphemeralDb>> | undefined;
  const children = new Set<ChildProcess>();
  let closing: Promise<void> | undefined;
  async function cleanup() {
    try {
      await Promise.all(
        [...children].map(async (child) => {
          if (child.exitCode !== null || child.signalCode !== null) return;
          const exited = once(child, "close");
          child.kill("SIGTERM");
          const timer = setTimeout(() => child.kill("SIGKILL"), 4000);
          try {
            await exited;
          } finally {
            clearTimeout(timer);
          }
        }),
      );
      await db?.drop();
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }
  function stop() {
    closing ??= cleanup();
    return closing;
  }
  try {
    mkdirSync(app, { recursive: true });
    for (const entry of [
      "src",
      "public",
      "package.json",
      "vite.config.ts",
      "tsconfig.json",
    ])
      cpSync(resolve(REPO_ROOT, "apps/web", entry), resolve(app, entry), {
        recursive: true,
      });
    for (const entry of [
      "packages",
      "node_modules",
      "docs",
      "tsconfig.base.json",
      "package.json",
      "apps/web/node_modules",
      "apps/web/docs",
    ])
      symlinkSync(resolve(REPO_ROOT, entry), resolve(home, entry));
    db = await createEphemeralDb(lang);
    const socket = createServer();
    socket.listen(0, "127.0.0.1");
    await once(socket, "listening");
    const port = (socket.address() as AddressInfo).port;
    await new Promise<void>((r) => socket.close(() => r()));
    const baseUrl = `http://127.0.0.1:${port}`;
    if (opts?.desktopRelease) {
      const feed = resolve(app, "public/demo-downloads");
      mkdirSync(feed);
      const platforms = Object.fromEntries(
        [
          ["macos-universal", "zip", 32000000],
          ["linux-x64", "tar.gz", 18000000],
          ["windows-x64", "zip", 21000000],
        ].map(([name, extension, size]) => [
          name,
          { file: `zack-${name}.${extension}`, sha256: "0".repeat(64), size },
        ]),
      );
      writeFileSync(
        resolve(feed, "latest.json"),
        JSON.stringify({
          version: "1.4.0",
          date: "2026-11-18T12:00:00Z",
          platforms,
        }),
      );
    }
    const env = {
      PATH: process.env.PATH,
      HOME: home,
      DATABASE_URL: db.databaseUrl,
      BETTER_AUTH_URL: baseUrl,
      BETTER_AUTH_SECRET: DEMO_AUTH_SECRET,
      ZACK_DEV_OTP: otp,
      ZACK_REQUEST_SECRET_KEY: DEMO_SECRET_KEY,
      ZACK_ALLOWED_DOMAINS: "example.test",
      ZACK_DEFAULT_AREAS: "time,ideas,asse,wiki,runner,slack,meetings",
      ZACK_URL: baseUrl,
      NO_COLOR: "1",
      ...(opts?.desktopRelease
        ? { ZACK_DOWNLOADS_URL: `${baseUrl}/demo-downloads/` }
        : {}),
    };
    function start(command: string, args: string[], cwd: string) {
      signal?.throwIfAborted();
      const child = spawn(command, args, {
        cwd,
        env,
        stdio: ["ignore", "pipe", "pipe"],
      });
      children.add(child);
      child.once("close", () => children.delete(child));
      return child;
    }
    const options = {
      envDir: false,
      cacheDir: resolve(home, "vite-cache"),
      server: {
        port,
        host: "127.0.0.1",
        strictPort: true,
        fs: {
          allow: [
            home,
            resolve(REPO_ROOT, "node_modules"),
            resolve(REPO_ROOT, "packages"),
          ],
        },
      },
    };
    const entry = resolve(app, "start-video.mjs");
    writeFileSync(
      entry,
      `import {createServer} from "vite"; const server=await createServer(${JSON.stringify(options)}); await server.listen(); console.log("ZACK_VIDEO_LISTENING");`,
    );
    const vite = start("node", [entry], app);
    let output = "";
    let listening = false;
    vite.on("error", (err) => (output = String(err)));
    vite.stdout.on("data", (chunk) => {
      output = (output + chunk).slice(-16000);
      listening ||= output.includes("ZACK_VIDEO_LISTENING");
    });
    vite.stderr.on(
      "data",
      (chunk) => (output = (output + chunk).slice(-16000)),
    );
    const deadline = Date.now() + 180000;
    while (true) {
      if (signal?.aborted || !children.has(vite) || Date.now() > deadline)
        throw new Error(`Isolated Vite startup failed: ${output}`);
      if (listening && (await isHealthy(baseUrl))) break;
      await Bun.sleep(300);
    }
    const seed = start(
      "bun",
      [
        "--no-env-file",
        resolve(REPO_ROOT, "scripts/seed-demo.ts"),
        "--lang",
        lang,
      ],
      home,
    );
    interruptChild(seed);
    seed.stdout.resume();
    let error = "";
    seed.stderr.on("data", (chunk) => (error = (error + chunk).slice(-4000)));
    const [code] = await once(seed, "close");
    if (code !== 0 || signal?.aborted)
      throw new Error(`Demo seed failed (${code}): ${error}`);
    return {
      baseUrl,
      otp,
      ownerEmail,
      databaseUrl: db.databaseUrl,
      lang,
      stop,
    };
  } catch (error) {
    await stop();
    throw error;
  }
}

/**
 * Restores interactive Inbox cards (agent question and meeting draft) to their
 * pristine unread state so repeated runs always start identically.
 */
export async function resetInteractiveDemoState(
  databaseUrl: string,
  { draftFirst = false }: { draftFirst?: boolean } = {},
) {
  if (!databaseUrl) return;
  const sql = new SQL(databaseUrl);
  try {
    const qRows = await sql`
      select id from task where 'trailer-inbox-question' = any(tags) limit 1
    `;
    const mRows = await sql`
      select id from task where 'trailer-inbox-meeting' = any(tags) limit 1
    `;
    const ownerRows = await sql`
      select id from actor where role = 'owner' and kind = 'human' order by created_at asc limit 1
    `;
    const ownerId = ownerRows[0]?.id as string | undefined;
    if (!ownerId) return;

    const keep = [qRows[0]?.id, mRows[0]?.id].filter(Boolean) as string[];
    const oldest = await sql`
      select least(now() - interval '90 minutes', min(created_at) - interval '2 minutes') as at
      from inbox_item
      where actor_id = ${ownerId} and cleared_at is null
        and (task_id is null or not (task_id = any(${keep}::uuid[])))
    `;
    const earliest = new Date(oldest[0]?.at ?? Date.now() - 90 * 60_000);
    const later = new Date(+earliest + 60_000);
    const firstAt = draftFirst ? later : earliest;
    const secondAt = draftFirst ? earliest : later;

    if (qRows[0]?.id) {
      const qId = qRows[0].id as string;
      await sql`
        update task
        set status = 'todo', answer = null, answer_by = null, done_at = null, updated_at = now()
        where id = ${qId}
      `;
      await sql`
        delete from comment where task_id = ${qId} and kind = 'answer'
      `;
      await sql`
        update inbox_item
        set cleared_at = null, action = null, created_at = ${firstAt.toISOString()}
        where task_id = ${qId} and actor_id = ${ownerId} and kind in ('answer', 'assigned')
      `;
    }

    if (mRows[0]?.id) {
      const mId = mRows[0].id as string;
      await sql`
        update task
        set status = 'draft', approved_by = null, approved_at = null, done_at = null, updated_at = now()
        where id = ${mId}
      `;
      await sql`
        update inbox_item
        set cleared_at = null, action = null, created_at = ${secondAt.toISOString()}
        where task_id = ${mId} and actor_id = ${ownerId} and kind = 'draft'
      `;
    }

    // Clear noise cards so the stack stays cleanly framed.
    await sql`
      update inbox_item
      set cleared_at = now(), action = 'dismissed'
      where actor_id = ${ownerId} and kind = 'time_submitted' and cleared_at is null
    `;
    await sql`
      update inbox_item
      set cleared_at = now()
      where actor_id = ${ownerId} and action = 'review-areas' and cleared_at is null
    `;
  } finally {
    await sql.close();
  }
}

let ctxAuthCounter = 10;

/** Authenticates a Playwright browser context via the dev email-OTP flow. */
export async function signInContext(
  // biome-ignore lint/suspicious/noExplicitAny: playwright BrowserContext
  context: any,
  baseUrl: string,
  email: string,
  otp: string,
) {
  const ip = `10.42.2.${ctxAuthCounter++}`;
  const post = async (path: string, data: Record<string, unknown>) => {
    for (let attempt = 0; attempt < 3; attempt++) {
      const res = await context.request.post(`${baseUrl}${path}`, {
        maxRedirects: 0,
        headers: { origin: baseUrl, "x-forwarded-for": ip },
        data,
      });
      if (res.status() === 429) {
        const wait = Number(res.headers()["x-retry-after"] ?? 10);
        console.log(`[video] Auth rate-limited, waiting ${wait}s …`);
        await Bun.sleep(wait * 1000 + 500);
        continue;
      }
      if (!res.ok()) {
        throw new Error(
          `${path} failed (${res.status()}): ${await res.text()}`,
        );
      }
      return res;
    }
    throw new Error(`${path} exceeded retries`);
  };
  await post("/api/auth/email-otp/send-verification-otp", {
    email,
    type: "sign-in",
  });
  await post("/api/auth/sign-in/email-otp", { email, otp });
}
