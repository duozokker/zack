import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { readdir, realpath, stat } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, isAbsolute, join } from "node:path";
import { promisify } from "node:util";
import { saveJson } from "./client.ts";
import { rm } from "./home-fs.ts";

const git = promisify(execFile);
const maxAge = 90 * 24 * 60 * 60_000;
const maxFolders = 200;
const marker = (dir: string, folder: string) =>
  join(dir, createHash("sha256").update(folder).digest("hex"));

async function localFolder(cwd: string | undefined) {
  if (cwd && isAbsolute(cwd)) return realpath(cwd).catch(() => undefined);
}

export async function rememberWorkspace(dir: string, cwd: string | undefined) {
  const folder = await localFolder(cwd);
  if (!folder) return;
  const home = await realpath(homedir()).catch(() => homedir());
  if (folder === home || dirname(folder) === folder) return;
  const root = await git("git", ["rev-parse", "--show-toplevel"], {
    cwd: folder,
    timeout: 750,
  }).then(
    ({ stdout }) => stdout.replace(/\r?\n$/u, ""),
    () => folder,
  );
  const workspace = await localFolder(root);
  if (!workspace || workspace === home || dirname(workspace) === workspace)
    return;

  // Separate markers let concurrent sessions remember distinct folders without
  // overwriting each other. Only the hash and last-use time are kept locally.
  await saveJson(marker(dir, workspace), null);
  const entries = await Promise.all(
    (await readdir(dir))
      .filter((name) => /^[a-f0-9]{64}$/u.test(name))
      .map(async (name) => {
        const path = join(dir, name);
        const info = await stat(path).catch(() => undefined);
        return { path, at: info?.mtimeMs ?? 0 };
      }),
  );
  const cutoff = Date.now() - maxAge;
  entries.sort((a, b) => b.at - a.at);
  await Promise.all(
    entries
      .filter(({ at }, index) => at <= cutoff || index >= maxFolders)
      .map(({ path }) => rm(path, { force: true })),
  );
}

export async function rememberedWorkspace(
  dir: string,
  cwd: string | undefined,
) {
  let folder = await localFolder(cwd);
  const cutoff = Date.now() - maxAge;
  while (folder && dirname(folder) !== folder) {
    const info = await stat(marker(dir, folder)).catch(() => undefined);
    if (info && info.mtimeMs > cutoff) return true;
    folder = dirname(folder);
  }
  return false;
}
