import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import type { OpInput, OpOutput } from "@zack/core";
import { type Credentials, invoke } from "./client.ts";
import { Usage } from "./commands.ts";
import { mkdir, rename, writeFile } from "./home-fs.ts";

type Batch = OpInput<"time.import">;
type Outcome = OpOutput<"time.import">;
type Json = Record<string, unknown>;
const idPattern = /^[A-Za-z0-9_-]{1,120}$/;
const pageSize = 5000;
function record(value: unknown): Json {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw new Usage("Clockify returned an invalid object.");
  return value as Json;
}
function records(value: unknown) {
  if (!Array.isArray(value))
    throw new Usage("Clockify returned an invalid list.");
  return value.map(record);
}
function upstream(value: unknown) {
  if (typeof value !== "string" || !idPattern.test(value))
    throw new Usage("Clockify returned an invalid record ID.");
  return value;
}
const string = (value: unknown) => (typeof value === "string" ? value : "");
const optional = (value: unknown) => string(value) || null;
async function json(path: string) {
  const raw = await readFile(path, "utf8").catch(
    (error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return undefined;
      throw error;
    },
  );
  if (raw === undefined) return undefined;
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    throw new Usage(
      "A Clockify JSON file is invalid. Check the recording or fetch it again.",
    );
  }
}
async function atomicJson(path: string, value: unknown) {
  const tmp = `${path}.${process.pid}.tmp`;
  await writeFile(tmp, JSON.stringify(value), { mode: 0o600 });
  await rename(tmp, path);
}
function retryAfter(value: string | null, fallback: number) {
  if (value === null || !value.trim()) return fallback;
  const seconds = Number(value);
  if (Number.isFinite(seconds)) return Math.max(0, seconds * 1000);
  const at = Date.parse(value);
  return Number.isNaN(at) ? fallback : Math.max(0, at - Date.now());
}
function clockifyUrl(base: string) {
  let url: URL;
  try {
    url = new URL(base);
  } catch {
    throw new Usage("CLOCKIFY_API_URL must be an absolute URL.");
  }
  const local = ["127.0.0.1", "localhost", "[::1]"].includes(url.hostname);
  if (
    !(url.protocol === "https:" || (url.protocol === "http:" && local)) ||
    url.username ||
    url.password ||
    url.search ||
    url.hash
  )
    throw new Usage("Use an HTTPS Clockify URL or a local test endpoint.");
  return url.href.replace(/\/+$/, "");
}
type FetchOptions = {
  directory: string;
  key: string;
  base: string;
  report: (progress: string) => void;
  wait?: (ms: number) => Promise<void>;
};
export async function fetchClockify({
  directory,
  key,
  base,
  report,
  wait = sleep,
}: FetchOptions) {
  if (!key.trim())
    throw new Usage("Set CLOCKIFY_API_KEY to fetch Clockify data.");
  const url = clockifyUrl(base);
  await mkdir(directory, { recursive: true, mode: 0o700 });
  const stateDir = join(directory, ".clockify-fetch");
  await mkdir(stateDir, { mode: 0o700, recursive: true });
  const ledgerPath = join(stateDir, "requests.json");
  const ledger = ((await json(ledgerPath)) ?? {}) as Record<string, number[]>;
  let requests = 0;
  let reused = 0;
  async function get(
    file: string,
    path: string,
    scope: string,
    paid = false,
    paged = false,
  ) {
    const target = join(directory, file);
    const checkpoint = join(stateDir, file);
    const stored = (await json(checkpoint)) as
      | { data: unknown; last: boolean }
      | undefined;
    if (stored) {
      if ((await json(target)) === undefined)
        await atomicJson(target, stored.data);
      reused++;
      return stored;
    }
    const cached = await json(target);
    if (cached !== undefined) {
      reused++;
      return {
        data: cached,
        last: !Array.isArray(cached) || cached.length < pageSize,
      };
    }
    while (true) {
      const window = paid ? 1000 : 3600_000;
      const limit = paid ? 20 : 30;
      const recent = (ledger[scope] ?? []).filter(
        (at) => Date.now() - at < window,
      );
      if (recent.length >= limit) {
        const delay = Math.max(1, recent[0] + window - Date.now());
        report(
          `Request budget reached after ${requests} calls. Resuming in ${Math.ceil(delay / 1000)} seconds.`,
        );
        await wait(delay);
        continue;
      }
      ledger[scope] = [...recent, Date.now()];
      await atomicJson(ledgerPath, ledger);
      requests++;
      const response = await fetch(url + path, {
        headers: { "X-Api-Key": key },
        redirect: "error",
        signal: AbortSignal.timeout(60000),
      }).catch(() => {
        throw new Usage(
          "Clockify could not be reached. Run the fetch again to resume.",
        );
      });
      if (response.status === 429) {
        const delay = retryAfter(response.headers.get("Retry-After"), window);
        report(
          `Clockify limited request ${requests}. Resuming in ${Math.ceil(delay / 1000)} seconds.`,
        );
        await response.body?.cancel();
        await wait(delay);
        continue;
      }
      if (!response.ok)
        throw new Usage(
          `Clockify returned HTTP ${response.status}. Check the key and workspace access, then resume.`,
        );
      const data: unknown = await response.json().catch(() => {
        throw new Usage("Clockify returned invalid JSON.");
      });
      const page = Number(new URL(url + path).searchParams.get("page") ?? 1);
      const header = response.headers.get("Last-Page")?.trim().toLowerCase();
      const last =
        !paged ||
        header === "true" ||
        (header && /^\d+$/.test(header)
          ? page >= Number(header)
          : header !== "false" && records(data).length < pageSize);
      await atomicJson(checkpoint, { data, last });
      await atomicJson(target, data);
      return { data, last };
    }
  }

  await get("user.json", "/user", "account");
  const workspaces = records(
    (await get("workspaces.json", "/workspaces", "account")).data,
  );
  for (const workspace of workspaces) {
    const id = upstream(workspace.id);
    const scope = `/workspaces/${id}`;
    const paid = ["BASIC", "STANDARD", "PRO", "ENTERPRISE"].includes(
      string(workspace.featureSubscriptionType).toUpperCase(),
    );
    const raw = (suffix: string, route: string, page = 1, paged = false) =>
      get(
        `${id}-${suffix}${page === 1 ? "" : `-page-${page}`}.json`,
        `${scope}${route}${paged ? `&page=${page}` : ""}`,
        id,
        paid,
        paged,
      );
    const users = records(
      (
        await raw(
          "users",
          `/users?status=ALL&memberships=ALL&page-size=${pageSize}`,
        )
      ).data,
    );
    const minimum = 4 + users.length;
    report(
      `At least ${minimum} workspace calls before cache hits, extra pages and task lookups. ${paid ? "Paid limit is 20 per second." : `Free limit is 30 per hour. Budget wait is at least ${Math.floor((minimum - 1) / 30)} hours with an empty quota window.`}`,
    );
    await raw("clients", `/clients?page-size=${pageSize}`);
    const projects = records(
      (await raw("projects", `/projects?page-size=${pageSize}&hydrated=true`))
        .data,
    );
    await raw("tags", `/tags?page-size=${pageSize}`);
    const taskIds = new Map<string, Set<string>>();
    for (const user of users) {
      const userId = upstream(user.id);
      for (let page = 1; ; page++) {
        const result = await raw(
          `entries-${userId}`,
          `/user/${userId}/time-entries?page-size=${pageSize}`,
          page,
          true,
        );
        for (const entry of records(result.data)) {
          if (!entry.projectId || !entry.taskId) continue;
          const projectId = upstream(entry.projectId);
          const tasks = taskIds.get(projectId) ?? new Set<string>();
          tasks.add(upstream(entry.taskId));
          taskIds.set(projectId, tasks);
        }
        if (result.last) break;
      }
    }
    for (const [projectId, needed] of taskIds) {
      const project = projects.find((row) => row.id === projectId);
      const embedded = Array.isArray(project?.tasks)
        ? records(project.tasks)
        : [];
      if (
        embedded.length &&
        [...needed].every((id) => embedded.some((row) => row.id === id))
      )
        continue;
      await raw(
        `tasks-${projectId}`,
        `/projects/${projectId}/tasks?page-size=${pageSize}`,
      );
    }
  }
  return { requests, reused, workspaces: workspaces.length };
}

const rates = (input: unknown) => {
  if (!input) return null;
  const row = record(input);
  if (typeof row.amount !== "number") return null;
  return { amount: row.amount, currency: string(row.currency) || "EUR" };
};
async function loadBatch(directory: string, mapFile?: string): Promise<Batch> {
  const files = await readdir(directory);
  const clients = new Map<string, NonNullable<Batch["clients"]>[number]>();
  const projects = new Map<string, NonNullable<Batch["projects"]>[number]>();
  const people = new Map<string, NonNullable<Batch["people"]>[number]>();
  const entries = new Map<string, Json>();
  const labels = new Map<string, string>();
  for (const file of files.sort()) {
    const kind =
      /-(users|clients|projects(?:_archived)?|tasks|tags|entries)(?:-[A-Za-z0-9_-]+)?\.json$/.exec(
        file,
      )?.[1];
    if (!kind) continue;
    for (const row of records(await json(join(directory, file)))) {
      const id = upstream(row.id);
      const name = string(row.name);
      if (kind === "users")
        people.set(id, { id, name, email: string(row.email) });
      else if (kind === "clients")
        clients.set(id, {
          id,
          name,
          archived: row.archived === true,
          address: optional(row.address),
          note: optional(row.note),
        });
      else if (kind.startsWith("projects")) {
        projects.set(id, {
          id,
          name,
          clientId: optional(row.clientId),
          color: optional(row.color),
          note: optional(row.note),
          archived: row.archived === true || kind === "projects_archived",
          billable: row.billable === true,
          rate: rates(row.hourlyRate),
        });
        if (Array.isArray(row.tasks))
          for (const task of records(row.tasks))
            labels.set(upstream(task.id), string(task.name));
      } else if (kind === "entries") entries.set(id, row);
      else labels.set(id, name);
    }
  }
  if (!people.size)
    throw new Usage(
      "No Clockify workspace users found. Fetch the raw workspace first.",
    );
  const fileMap = mapFile ? await json(mapFile) : undefined;
  if (mapFile && !fileMap)
    throw new Usage("The Clockify mapping file could not be read.");
  return {
    clients: [...clients.values()],
    projects: [...projects.values()],
    people: [...people.values()],
    map: fileMap as Batch["map"],
    entries: [...entries.values()]
      .map((row) => {
        const interval = record(row.timeInterval);
        const tags = Array.isArray(row.tagIds)
          ? row.tagIds.map(
              (id) =>
                labels.get(upstream(id)) || `clockify-tag:${upstream(id)}`,
            )
          : [];
        if (row.taskId)
          tags.push(
            labels.get(upstream(row.taskId)) ||
              `clockify-task:${upstream(row.taskId)}`,
          );
        if (row.type && row.type !== "REGULAR") tags.push(string(row.type));
        return {
          id: upstream(row.id),
          actorId: upstream(row.userId),
          projectId: optional(row.projectId),
          description: string(row.description),
          start: string(interval.start),
          end: optional(interval.end),
          billable: row.billable === true,
          tags,
          rate: rates(row.hourlyRate),
          cost: rates(row.costRate),
        };
      })
      .sort(
        (a, b) =>
          Number(!a.end) - Number(!b.end) ||
          Date.parse(b.start) - Date.parse(a.start),
      ),
  };
}

export async function importClockify(
  args: string[],
  credentials: () => Promise<Credentials | null>,
  report: (message: string) => void,
) {
  let directory: string | undefined;
  let fetchTo: string | undefined;
  let map: string | undefined;
  let dryRun = false;
  for (let index = 0; index < args.length; index++) {
    const arg = args[index];
    if (arg === "--dry-run") dryRun = true;
    else if (arg === "--fetch-to" || arg === "--map") {
      const value = args[++index];
      if (!value || value.startsWith("--"))
        throw new Usage(`${arg} needs a path.`);
      if (arg === "--fetch-to") fetchTo = value;
      else map = value;
    } else if (!arg.startsWith("--") && !directory) directory = arg;
    else throw new Usage("Use zack import clockify --help.");
  }
  if (fetchTo) {
    if (directory || dryRun || map)
      throw new Usage("Use --fetch-to on its own.");
    return {
      fetch: await fetchClockify({
        directory: fetchTo,
        key: process.env.CLOCKIFY_API_KEY ?? "",
        base: process.env.CLOCKIFY_API_URL ?? "https://api.clockify.me/api/v1",
        report,
      }),
    };
  }
  if (!directory) throw new Usage("Pass a Clockify directory or --fetch-to.");
  const { entries = [], ...master } = await loadBatch(directory, map);
  const auth = await credentials();
  if (!auth)
    throw new Usage("Set ZACK_URL and ZACK_TOKEN or sign in with zack login.");
  const totals: Outcome["counts"] = {
    created: 0,
    skipped: 0,
    updated: 0,
    unchanged: 0,
    staleRunning: 0,
    runningConflict: 0,
    frozenConflict: 0,
  };
  const events: string[] = [];
  const conflicts: Outcome["conflicts"] = [];
  let plan: Outcome["plan"] | undefined;
  const inventory: NonNullable<Batch["inventory"]> = {
    people: Object.create(null),
    projects: Object.create(null),
  };
  for (const { actorId, projectId } of entries) {
    inventory.people[actorId] = (inventory.people[actorId] ?? 0) + 1;
    if (projectId)
      inventory.projects[projectId] = (inventory.projects[projectId] ?? 0) + 1;
  }
  const batches = Math.max(1, Math.ceil(entries.length / 250));
  for (let i = 0; i < batches; i++) {
    const batch = {
      ...master,
      entries: entries.slice(i * 250, (i + 1) * 250),
      dryRun,
      inventory,
    };
    try {
      const result = (await invoke(auth, "time.import", batch)) as Outcome;
      plan ??= result.plan;
      conflicts.push(...result.conflicts);
      for (const key of Object.keys(totals) as (keyof typeof totals)[])
        totals[key] += result.counts[key] ?? 0;
      if (result.eventId) events.push(result.eventId);
      if (batches > 1) report(`Processed batch ${i + 1} of ${batches}.`);
    } catch (error) {
      if (events.length)
        report(
          `Completed batch events for time.import_revert: ${events.join(", ")}`,
        );
      throw error;
    }
  }
  return {
    dryRun,
    plan,
    counts: totals,
    conflicts,
    events,
    entries: entries.length,
  };
}
