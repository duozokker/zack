import { createHash } from "node:crypto";
import { lstat, readdir, readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fetchApi } from "./client.ts";
import { mkdir, mkdtemp, rename, rm, writeFile } from "./home-fs.ts";

const roots = {
  "claude-code": ".claude/skills",
  codex: ".codex/skills",
  cursor: ".cursor/skills",
  gemini: ".gemini/skills",
};
export const skillClients = Object.keys(roots) as (keyof typeof roots)[];
const marker = ".zack-skill.json";
const fileName = /^(?:SKILL\.md|references\/[a-z][a-z0-9-]*\.md)$/;
const versionPattern = /^[a-zA-Z0-9.+-]+\.[a-f0-9]{64}$/;
type Bundle = { version: string; files: Record<string, string> };

function digest(files: Bundle["files"]) {
  const sorted = Object.fromEntries(
    Object.keys(files)
      .sort()
      .map((file) => [file, files[file]]),
  );
  return createHash("sha256").update(JSON.stringify(sorted)).digest("hex");
}

async function remoteBundle(url: string): Promise<Bundle> {
  const response = await fetchApi(url, "/skills/zack/manifest.json");
  if (!response.ok)
    throw new Error(
      `The Zack skill bundle is unavailable (HTTP ${response.status}).`,
    );
  const bundle = await response.json();
  if (
    !bundle ||
    typeof bundle.version !== "string" ||
    !versionPattern.test(bundle.version) ||
    !bundle.files ||
    typeof bundle.files["SKILL.md"] !== "string" ||
    Object.entries(bundle.files).some(
      ([file, contents]) =>
        !fileName.test(file) || typeof contents !== "string",
    ) ||
    !bundle.version.endsWith(`.${digest(bundle.files)}`)
  )
    throw new Error("The server returned an invalid Zack skill bundle.");
  return bundle;
}

async function entries(path: string) {
  try {
    if (!(await lstat(path)).isDirectory()) return null;
    return await readdir(path, { withFileTypes: true });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
}
async function installed(path: string) {
  const found = await entries(path);
  if (found === undefined) return { state: "missing" } as const;
  const unmanaged = { state: "unmanaged" } as const;
  if (!found?.some((entry) => entry.name === marker && entry.isFile()))
    return unmanaged;
  const markerText = await readFile(join(path, marker), "utf8");
  let metadata: { origin?: string; version?: string };
  try {
    metadata = JSON.parse(markerText);
  } catch {
    return unmanaged;
  }
  if (
    !metadata?.origin ||
    typeof metadata.version !== "string" ||
    !versionPattern.test(metadata.version)
  )
    return unmanaged;
  const files: Bundle["files"] = {};
  for (const entry of found) {
    if (entry.name === marker) continue;
    if (entry.name === "references" && entry.isDirectory()) {
      const refs = await entries(join(path, "references"));
      if (!refs?.length) return unmanaged;
      for (const ref of refs) {
        const name = `references/${ref.name}`;
        if (!ref.isFile() || !fileName.test(name)) return unmanaged;
        files[name] = await readFile(join(path, name), "utf8");
      }
    } else if (entry.name === "SKILL.md" && entry.isFile()) {
      files[entry.name] = await readFile(join(path, entry.name), "utf8");
    } else return unmanaged;
  }
  if (!files["SKILL.md"] || !metadata.version.endsWith(`.${digest(files)}`))
    return unmanaged;
  return {
    state: "managed",
    origin: metadata.origin,
    version: metadata.version,
  } as const;
}
async function location(client: keyof typeof roots) {
  const preferred = join(homedir(), roots[client], "zack");
  if (client !== "codex" || (await entries(preferred)) !== undefined)
    return preferred;
  const legacy = join(homedir(), ".agents", "skills", "zack");
  return (await installed(legacy)).state !== "missing" ||
    (await installed(join(dirname(legacy), ".zack-skill.backup"))).state ===
      "managed"
    ? legacy
    : preferred;
}

export async function inspectSkills(url: string) {
  const bundle = await remoteBundle(url);
  return Promise.all(
    skillClients.map(async (client) => {
      const local = await installed(await location(client));
      const state =
        local.state !== "managed"
          ? local.state
          : local.origin !== url
            ? "other host"
            : local.version === bundle.version
              ? "current"
              : "outdated";
      return { client, state };
    }),
  );
}

export async function changeSkills(
  action: "install" | "update" | "remove",
  url: string | undefined,
  clients: readonly (keyof typeof roots)[],
) {
  const bundleRequest =
    action === "remove" || !url ? Promise.resolve(null) : remoteBundle(url);
  return Promise.all(
    clients.map(async (client) => {
      let path = join(homedir(), roots[client], "zack");
      try {
        const bundle = await bundleRequest;
        path = await location(client);
        const parent = dirname(path);
        if (!bundle && action !== "remove")
          throw new Error("Set ZACK_URL or sign in first.");
        if (action === "remove" && (await entries(parent)) === undefined)
          return { client, path, state: "missing" };
        await mkdir(parent, { recursive: true });
        const lock = join(parent, ".zack-skill.lock");
        try {
          await mkdir(lock);
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code === "EEXIST")
            throw new Error(
              `Another skill command holds ${lock}. If it stopped, remove that empty lock directory and retry.`,
            );
          throw error;
        }
        const backup = join(parent, ".zack-skill.backup");
        try {
          const previous = await installed(backup);
          if (previous.state === "unmanaged")
            throw new Error(
              `Move the unrecognized skill backup at ${backup} before retrying.`,
            );
          if (previous.state === "managed") {
            if ((await installed(path)).state === "missing")
              await rename(backup, path);
            else await rm(backup, { recursive: true });
          }
          const local = await installed(path);
          if (local.state === "unmanaged")
            throw new Error(
              `${path} contains a local or edited skill. Move it before managing Zack skills.`,
            );
          if (local.state === "managed" && url && local.origin !== url)
            throw new Error(
              `${path} belongs to ${local.origin}. Run ZACK_URL=${local.origin} zack skills remove --client ${client} before switching hosts.`,
            );
          if (!bundle) {
            if (local.state === "managed") await rm(path, { recursive: true });
            return {
              client,
              path,
              state: local.state === "managed" ? "removed" : "missing",
            };
          }
          if (local.state === "managed" && local.version === bundle.version)
            return { client, path, state: "current" };
          const stage = await mkdtemp(join(parent, ".zack-stage-"));
          try {
            for (const [file, contents] of Object.entries(bundle.files)) {
              const target = join(stage, file);
              await mkdir(dirname(target), { recursive: true });
              await writeFile(target, contents, { flag: "wx" });
            }
            await writeFile(
              join(stage, marker),
              JSON.stringify({ origin: url, version: bundle.version }),
            );
            if (local.state === "managed") await rename(path, backup);
            try {
              await rename(stage, path);
            } catch (error) {
              if (local.state === "managed") await rename(backup, path);
              throw error;
            }
            await rm(backup, { recursive: true, force: true });
          } finally {
            await rm(stage, { recursive: true, force: true });
          }
          return {
            client,
            path,
            state: local.state === "managed" ? "updated" : "installed",
            files: [...Object.keys(bundle.files), marker].map((file) =>
              join(path, file),
            ),
          };
        } finally {
          await rm(lock, { recursive: true });
        }
      } catch (error) {
        return {
          client,
          path,
          state: "failed",
          error: error instanceof Error ? error.message : String(error),
        };
      }
    }),
  );
}

export type SkillClient = keyof typeof roots;
/**
 * Installs or refreshes Zack's skill for the given clients from `url`. The one
 * entry point for `zack connect`, `zack skills install` and local services.
 */
export const refreshSkills = (
  url: string,
  clients: readonly SkillClient[] = skillClients,
) => changeSkills("install", url, clients);
