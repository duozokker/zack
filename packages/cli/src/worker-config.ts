import { readFile, realpath } from "node:fs/promises";
import { homedir } from "node:os";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { directory, profile, readJson } from "./client.ts";
import { Usage } from "./commands.ts";
import { type DesktopConfig, desktopHarnesses } from "./desktop-runner.ts";
import { parseHarnesses } from "./harness.ts";
import { mkdir } from "./home-fs.ts";
import type { T3Control } from "./t3-runner.ts";
import { trustedHttp } from "./trusted-http.ts";

export const runnerConfigPath = () =>
  process.env.ZACK_RUNNER_CONFIG ?? join(directory, `runner-${profile()}.json`);
export const workerHome = () =>
  join(
    process.env.XDG_STATE_HOME || join(homedir(), ".local", "state"),
    "zack",
    "runner",
    profile(),
  );
export const serviceStatePath = () => join(workerHome(), "status.json");

function limit(value: unknown, fallback: number, max: number, key: string) {
  const number = value ?? fallback;
  if (
    typeof number !== "number" ||
    !Number.isInteger(number) ||
    number < 1 ||
    number > max
  )
    throw new Usage(`${key} must be an integer from 1 to ${max}.`);
  return number;
}

export async function runnerConfig() {
  const path = runnerConfigPath();
  const raw = await readFile(path, "utf8").catch(
    (error: NodeJS.ErrnoException) => {
      if (error.code === "ENOENT") return "{}";
      throw error;
    },
  );
  const config = JSON.parse(raw);
  if (!config || typeof config !== "object" || Array.isArray(config))
    throw new Usage("Runner configuration must be a JSON object.");
  const directories = config.allowedDirectories ?? [];
  if (
    !Array.isArray(directories) ||
    directories.length > 100 ||
    directories.some((dir) => typeof dir !== "string" || !isAbsolute(dir))
  )
    throw new Usage(
      "allowedDirectories must be a list of existing absolute paths.",
    );
  const legacy = await readJson(join(directory, `work-${profile()}.json`));
  const projects = mappings(
    config.projects ?? legacy?.projects ?? {},
    "projects",
    /^[a-z0-9][a-z0-9-]{0,79}$/,
  );
  const tasks = mappings(config.tasks ?? {}, "tasks", /^Z-[1-9][0-9]*$/);
  const desktop = config.desktop as Partial<DesktopConfig> | undefined;
  if (
    desktop !== undefined &&
    (!desktop ||
      typeof desktop.peekaboo !== "string" ||
      !isAbsolute(desktop.peekaboo) ||
      typeof desktop.bridgeSocket !== "string" ||
      !isAbsolute(desktop.bridgeSocket))
  )
    throw new Usage(
      "desktop requires absolute peekaboo and bridgeSocket paths.",
    );
  const desktopConfig =
    desktop &&
    ({
      ...desktop,
      idleSeconds: Math.max(
        60,
        limit(desktop.idleSeconds, 60, 3600, "desktop.idleSeconds"),
      ),
    } as DesktopConfig | undefined);
  const harnesses = {
    ...parseHarnesses(config.harnesses),
    ...(desktopConfig && desktopHarnesses(desktopConfig)),
  };
  if (Object.keys(harnesses).length > 25)
    throw new Usage(
      "Configure at most 25 harnesses including desktop adapters.",
    );
  const harness = config.harness ?? legacy?.executor ?? "claude";
  if (typeof harness !== "string" || !Object.hasOwn(harnesses, harness))
    throw new Usage(
      "Choose a harness from the built-ins or harnesses in runner config.",
    );
  if (harnesses[harness].desktop)
    throw new Usage(
      "Desktop runs require an explicit harness selection in Zack.",
    );
  if (!desktopConfig && Object.values(harnesses).some((item) => item.desktop))
    throw new Usage("Desktop harnesses require a desktop configuration.");
  const control = config.t3;
  if (
    control !== undefined &&
    (!control ||
      typeof control.endpoint !== "string" ||
      !trustedHttp(control.endpoint) ||
      typeof control.tokenFile !== "string" ||
      !isAbsolute(control.tokenFile) ||
      typeof control.projectId !== "string" ||
      !control.projectId)
  )
    throw new Usage(
      "t3 requires a trusted MCP endpoint, an absolute tokenFile and projectId.",
    );
  return {
    desktop: desktopConfig,
    t3: control as T3Control | undefined,
    harnesses,
    harness,
    projects,
    tasks,
    allowedDirectories: await Promise.all(
      directories.map((dir: string) => realpath(dir)),
    ),
    concurrency: limit(config.concurrency, 1, 20, "concurrency"),
    dailyCap: limit(config.dailyCap, 20, 500, "dailyCap"),
    minutes: limit(config.minutes, 45, 45, "minutes"),
    autoUpdate:
      process.env.ZACK_RUNNER_IMMUTABLE !== "1" && config.autoUpdate !== false,
  };
}

function mappings(
  value: unknown,
  key: "projects" | "tasks",
  keys: RegExp,
): Record<string, string> {
  if (
    !value ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.entries(value).some(
      ([ref, dir]) =>
        !keys.test(ref) || typeof dir !== "string" || !isAbsolute(dir),
    )
  )
    throw new Usage(
      `${key} must map ${key === "tasks" ? "Z-n task refs" : "project slugs"} to absolute paths.`,
    );
  return Object.assign(Object.create(null), value);
}

type Config = Awaited<ReturnType<typeof runnerConfig>>;

export async function taskDirectory(
  config: Config,
  task: number,
  project: string | null,
) {
  const mapped =
    config.tasks?.[`Z-${task}`] ??
    (project ? config.projects[project] : undefined);
  const root = workerHome();
  if (!mapped) {
    const folder = join(root, "tasks", `Z-${task}`);
    await mkdir(folder, { recursive: true, mode: 0o700 });
    const cwd = await realpath(folder);
    const parent = await realpath(root);
    if (!within(parent, cwd))
      throw new Error("Task directory leaves the runner folder.");
    return { cwd, mapped: false };
  }
  const cwd = await realpath(resolve(mapped));
  if (!config.allowedDirectories.some((dir) => within(dir, cwd)))
    throw new Error("Mapped task directory is outside allowedDirectories.");
  return { cwd, mapped: true };
}

export function within(parent: string, child: string) {
  const difference = relative(parent, child);
  return (
    difference !== ".." &&
    !difference.startsWith(`..${sep}`) &&
    !isAbsolute(difference)
  );
}
