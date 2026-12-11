import { createHash, randomUUID } from "node:crypto";
import { lstat, readdir, readFile, realpath } from "node:fs/promises";
import { homedir } from "node:os";
import { join, sep } from "node:path";
import { fetchApi } from "./client.ts";
import { embeddedSkillSet } from "./embedded-skills.ts";
import { cp, mkdir, mkdtemp, rename, rm, rmdir, writeFile } from "./home-fs.ts";

export type SkillSetClient = "claude-code" | "codex" | "cursor" | "gemini";

export const skillSetClients: readonly SkillSetClient[] = [
  "claude-code",
  "codex",
  "cursor",
  "gemini",
];

const ledgerFile = ".zack-skills-ledger.json";
const legacyMarker = ".zack-skill.json";
const skillNamePattern = /^[a-z][a-z0-9-]*$/;
const fileNamePattern = /^(?:SKILL\.md|references\/[a-z][a-z0-9-]*\.md)$/;
const versionPattern = /^[a-zA-Z0-9.+-]+\.[a-f0-9]{64}$/;

export type BundledSkillEntry = {
  name: string;
  description: string;
  files: Record<string, string>;
};

export type BundledPromptEntry = {
  name: string;
  title: string;
  whenToUse: string;
  markdown: string;
};

export type BundledSkillSet = {
  version: string;
  skills: Record<string, BundledSkillEntry>;
  prompts: Record<string, BundledPromptEntry>;
};

export type SkillLedger = {
  schema: 1;
  origin: string;
  version: string;
  only: string[] | null;
  skills: Record<string, Record<string, string>>;
};

export type SkillSetOptions = {
  root?: string;
  all?: boolean;
  only?: readonly string[];
  /** Override the bundled set (used by tests to simulate CLI upgrades). */
  bundle?: BundledSkillSet;
  /** Skip the optional server version advisory check. */
  checkServer?: boolean;
};

export type SkillSetClientResult = {
  client: SkillSetClient;
  path: string;
  state:
    | "installed"
    | "updated"
    | "current"
    | "removed"
    | "missing"
    | "modified"
    | "failed";
  skills?: string[];
  installed?: string[];
  updated?: string[];
  removed?: string[];
  modified?: string[];
  files?: string[];
  advisory?: string;
  error?: string;
};

export type ServerSkillAdvisory = {
  serverVersion: string;
  updateAvailable: boolean;
  message?: string;
};

function sha256(text: string) {
  return createHash("sha256").update(text).digest("hex");
}

function legacyDigest(files: Record<string, string>) {
  const sorted = Object.fromEntries(
    Object.keys(files)
      .sort()
      .map((file) => [file, files[file]]),
  );
  return sha256(JSON.stringify(sorted));
}

export function computeSkillSetDigest(
  skills: Record<string, { files: Record<string, string> }>,
  prompts: Record<string, { markdown: string }> = {},
) {
  const flat: Record<string, string> = {};
  for (const name of Object.keys(skills).sort()) {
    const files = skills[name].files;
    for (const file of Object.keys(files).sort()) {
      flat[`skills/${name}/${file}`] = files[file];
    }
  }
  for (const name of Object.keys(prompts).sort()) {
    flat[`prompts/${name}.md`] = prompts[name].markdown;
  }
  return sha256(JSON.stringify(flat));
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateSkillFiles(files: unknown): files is Record<string, string> {
  if (!isPlainObject(files) || typeof files["SKILL.md"] !== "string")
    return false;
  return Object.entries(files).every(
    ([file, contents]) =>
      fileNamePattern.test(file) && typeof contents === "string",
  );
}

function digestPart(version: string) {
  const dot = version.lastIndexOf(".");
  return dot >= 0 ? version.slice(dot + 1) : "";
}

/**
 * Checks whether the configured Zack server advertises a different skill bundle
 * version. Never downloads or returns server skill files: executable skill text
 * always comes solely from the CLI's own build-time bundle.
 */
export async function checkServerSkillVersion(
  url: string | undefined,
  localBundle: BundledSkillSet = embeddedSkillSet,
): Promise<ServerSkillAdvisory | undefined> {
  if (!url) return undefined;
  try {
    let response = await fetchApi(url, "/skills/manifest.json");
    if (response.status === 404) {
      response = await fetchApi(url, "/skills/zack/manifest.json");
    }
    if (!response.ok) return undefined;
    const body = await response.json();
    if (
      !isPlainObject(body) ||
      typeof body.version !== "string" ||
      !versionPattern.test(body.version)
    )
      return undefined;
    const updateAvailable =
      digestPart(body.version) !== digestPart(localBundle.version);
    return {
      serverVersion: body.version,
      updateAvailable,
      message: updateAvailable
        ? `Server advertises a different skill set (${body.version}); run zack update to upgrade the CLI.`
        : undefined,
    };
  } catch {
    return undefined;
  }
}

export function bundledSkillSet(override?: BundledSkillSet): BundledSkillSet {
  const bundle = override ?? embeddedSkillSet;
  if (
    !isPlainObject(bundle) ||
    typeof bundle.version !== "string" ||
    !versionPattern.test(bundle.version) ||
    !isPlainObject(bundle.skills) ||
    !isPlainObject(bundle.skills.zack)
  )
    throw new Error("The bundled Zack skill set is invalid.");
  for (const [name, entry] of Object.entries(bundle.skills)) {
    if (!skillNamePattern.test(name) || !validateSkillFiles(entry.files))
      throw new Error("The bundled Zack skill set is invalid.");
  }
  const expected = computeSkillSetDigest(bundle.skills, bundle.prompts ?? {});
  if (!bundle.version.endsWith(`.${expected}`))
    throw new Error("The bundled Zack skill set digest is invalid.");
  return bundle;
}

async function statOrNull(path: string) {
  try {
    return await lstat(path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw error;
  }
}

/**
 * Resolves the client's skill root once. A symlinked root (for example a
 * dotfiles checkout) is followed here, deliberately and only here; every
 * path beneath the resolved root is then checked for symlinks on its own.
 */
async function resolveRoot(
  root: string,
  createIfMissing: boolean,
): Promise<string | null> {
  let resolved: string;
  try {
    resolved = await realpath(root);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    if (await statOrNull(root))
      throw new Error(`Repair the dangling symlink at ${root} first.`);
    if (!createIfMissing) return null;
    await mkdir(root, { recursive: true });
    resolved = await realpath(root);
  }
  const info = await statOrNull(resolved);
  if (!info?.isDirectory())
    throw new Error(`${root} exists and is not a directory.`);
  return resolved;
}

/**
 * Verifies that every existing path component beneath `realRoot` is a real
 * directory/file (never a symlink) and resolves strictly inside `realRoot`.
 */
async function assertSafeDescendant(
  realRoot: string,
  relParts: readonly string[],
): Promise<
  | { ok: true; fullPath: string }
  | { ok: false; unsafePath: string; reason: string }
> {
  let current = realRoot;
  const prefix = realRoot.endsWith(sep) ? realRoot : `${realRoot}${sep}`;
  for (let i = 0; i < relParts.length; i += 1) {
    const part = relParts[i];
    if (
      !part ||
      part === "." ||
      part === ".." ||
      part.includes("/") ||
      part.includes("\\")
    ) {
      return {
        ok: false,
        unsafePath: join(current, part),
        reason: "invalid segment",
      };
    }
    current = join(current, part);
    const info = await statOrNull(current);
    if (!info) {
      // Remaining path segments do not exist yet; safe as long as everything above did not escape.
      const fullPath = join(realRoot, ...relParts);
      return { ok: true, fullPath };
    }
    if (info.isSymbolicLink()) {
      return { ok: false, unsafePath: current, reason: "symlinked descendant" };
    }
    const isLast = i === relParts.length - 1;
    if (!isLast && !info.isDirectory()) {
      return {
        ok: false,
        unsafePath: current,
        reason: "non-directory ancestor",
      };
    }
    const resolved = await realpath(current);
    if (resolved !== realRoot && !resolved.startsWith(prefix)) {
      return { ok: false, unsafePath: current, reason: "escapes skill root" };
    }
  }
  return { ok: true, fullPath: current };
}

async function readSafeFile(
  realRoot: string,
  relParts: readonly string[],
): Promise<
  | { kind: "missing"; fullPath: string }
  | { kind: "unsafe"; path: string; reason: string }
  | { kind: "other"; fullPath: string }
  | { kind: "file"; fullPath: string; text: string; hash: string }
> {
  const checked = await assertSafeDescendant(realRoot, relParts);
  if (!checked.ok) {
    return { kind: "unsafe", path: checked.unsafePath, reason: checked.reason };
  }
  const info = await statOrNull(checked.fullPath);
  if (!info) return { kind: "missing", fullPath: checked.fullPath };
  if (info.isSymbolicLink()) {
    return { kind: "unsafe", path: checked.fullPath, reason: "symlinked file" };
  }
  if (!info.isFile()) return { kind: "other", fullPath: checked.fullPath };
  const text = await readFile(checked.fullPath, "utf8");
  return {
    kind: "file",
    fullPath: checked.fullPath,
    text,
    hash: sha256(text),
  };
}

async function writeAtomicSafe(
  realRoot: string,
  relParts: readonly string[],
  contents: string,
) {
  const checked = await assertSafeDescendant(realRoot, relParts);
  if (!checked.ok) {
    throw new Error(
      `Refusing to write through ${checked.reason} at ${checked.unsafePath}.`,
    );
  }
  const parentParts = relParts.slice(0, -1);
  let cur = realRoot;
  for (const part of parentParts) {
    cur = join(cur, part);
    const info = await statOrNull(cur);
    if (info?.isSymbolicLink()) {
      throw new Error(`Refusing to write through symlinked directory ${cur}.`);
    }
    if (!info) await mkdir(cur);
    else if (!info.isDirectory()) {
      throw new Error(`Refusing to write through non-directory ${cur}.`);
    }
  }
  const target = checked.fullPath;
  const temp = `${target}.${randomUUID()}.tmp`;
  try {
    await writeFile(temp, contents, { flag: "wx" });
    // Re-check target immediately before rename.
    const targetInfo = await statOrNull(target);
    if (targetInfo?.isSymbolicLink()) {
      throw new Error(`Refusing to overwrite symlink ${target}.`);
    }
    await rename(temp, target);
  } finally {
    await rm(temp, { force: true });
  }
}

async function pruneEmptyDirsSafe(
  realRoot: string,
  relDirParts: readonly string[],
) {
  const prefix = realRoot.endsWith(sep) ? realRoot : `${realRoot}${sep}`;
  for (let len = relDirParts.length; len >= 1; len -= 1) {
    const slice = relDirParts.slice(0, len);
    const checked = await assertSafeDescendant(realRoot, slice);
    if (!checked.ok) break;
    const current = checked.fullPath;
    if (!current.startsWith(prefix)) break;
    const info = await statOrNull(current);
    if (!info || info.isSymbolicLink() || !info.isDirectory()) break;
    const items = await readdir(current);
    if (items.length > 0) break;
    await rmdir(current);
  }
}

export async function skillsRootFor(client: SkillSetClient): Promise<string> {
  const home = homedir();
  if (client === "claude-code") {
    return join(
      process.env.CLAUDE_CONFIG_DIR || join(home, ".claude"),
      "skills",
    );
  }
  if (client === "codex") {
    if (process.env.CODEX_HOME) return join(process.env.CODEX_HOME, "skills");
    const preferred = join(home, ".codex", "skills");
    if (
      (await statOrNull(join(preferred, ledgerFile))) ||
      (await statOrNull(join(preferred, "zack")))
    )
      return preferred;
    const legacy = join(home, ".agents", "skills");
    if (
      (await statOrNull(join(legacy, ledgerFile))) ||
      (await statOrNull(join(legacy, "zack")))
    )
      return legacy;
    return preferred;
  }
  if (client === "gemini") {
    return join(process.env.GEMINI_CLI_HOME || home, ".gemini", "skills");
  }
  return join(home, ".cursor", "skills");
}

async function readLedger(realRoot: string): Promise<SkillLedger | null> {
  const root = await readLedgerAt(realRoot, [ledgerFile]);
  const published = await readLedgerAt(realRoot, ["zack", ledgerFile]);
  if (!published?.skills.zack) return root;
  return root
    ? { ...root, skills: { ...root.skills, zack: published.skills.zack } }
    : published;
}

async function removePublishedLedger(root: string) {
  const marker = await assertSafeDescendant(root, ["zack", ledgerFile]);
  if (marker.ok) await rm(marker.fullPath, { force: true });
}

async function readLedgerAt(
  realRoot: string,
  parts: string[],
): Promise<SkillLedger | null> {
  const entry = await readSafeFile(realRoot, parts);
  if (entry.kind === "unsafe") {
    throw new Error(`Refusing to read symlinked ledger at ${entry.path}.`);
  }
  if (entry.kind !== "file") return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(entry.text);
  } catch {
    throw new Error(
      `The Zack skill ledger at ${join(realRoot, ledgerFile)} is corrupted. Fix or remove it before retrying.`,
    );
  }
  if (
    !isPlainObject(parsed) ||
    parsed.schema !== 1 ||
    typeof parsed.origin !== "string" ||
    typeof parsed.version !== "string" ||
    !isPlainObject(parsed.skills)
  )
    throw new Error(
      `The Zack skill ledger at ${join(realRoot, ledgerFile)} is invalid. Fix or remove it before retrying.`,
    );
  const skills: Record<string, Record<string, string>> = {};
  for (const [name, files] of Object.entries(parsed.skills)) {
    if (!skillNamePattern.test(name) || !isPlainObject(files))
      throw new Error(
        `The Zack skill ledger at ${join(realRoot, ledgerFile)} has an invalid entry.`,
      );
    const hashes: Record<string, string> = {};
    for (const [file, hash] of Object.entries(files)) {
      if (!fileNamePattern.test(file) || typeof hash !== "string")
        throw new Error(
          `The Zack skill ledger at ${join(realRoot, ledgerFile)} has an invalid file hash.`,
        );
      hashes[file] = hash;
    }
    skills[name] = hashes;
  }
  const only = Array.isArray(parsed.only)
    ? parsed.only.filter((item): item is string => typeof item === "string")
    : null;
  return {
    schema: 1,
    origin: parsed.origin,
    version: parsed.version,
    only,
    skills,
  };
}

async function readLegacyInstall(realRoot: string): Promise<{
  state: "missing" | "unmanaged" | "managed";
  ledger?: SkillLedger;
}> {
  const zackCheck = await assertSafeDescendant(realRoot, ["zack"]);
  if (!zackCheck.ok) return { state: "unmanaged" };
  const dirInfo = await statOrNull(zackCheck.fullPath);
  if (!dirInfo) return { state: "missing" };
  if (dirInfo.isSymbolicLink() || !dirInfo.isDirectory())
    return { state: "unmanaged" };
  const marker = await readSafeFile(realRoot, ["zack", legacyMarker]);
  if (marker.kind !== "file") return { state: "unmanaged" };
  let meta: { origin?: string; version?: string };
  try {
    meta = JSON.parse(marker.text);
  } catch {
    return { state: "unmanaged" };
  }
  if (
    typeof meta?.origin !== "string" ||
    typeof meta?.version !== "string" ||
    !versionPattern.test(meta.version)
  )
    return { state: "unmanaged" };

  const files: Record<string, string> = {};
  const hashes: Record<string, string> = {};
  const entries = await readdir(zackCheck.fullPath, { withFileTypes: true });
  for (const entry of entries) {
    if (entry.name === legacyMarker) continue;
    if (entry.isSymbolicLink()) return { state: "unmanaged" };
    if (entry.name === "SKILL.md" && entry.isFile()) {
      const text = await readFile(join(zackCheck.fullPath, entry.name), "utf8");
      files[entry.name] = text;
      hashes[entry.name] = sha256(text);
    } else if (entry.name === "references" && entry.isDirectory()) {
      const refsCheck = await assertSafeDescendant(realRoot, [
        "zack",
        "references",
      ]);
      if (!refsCheck.ok) return { state: "unmanaged" };
      const refs = await readdir(refsCheck.fullPath, { withFileTypes: true });
      for (const ref of refs) {
        const rel = `references/${ref.name}`;
        if (ref.isSymbolicLink() || !ref.isFile() || !fileNamePattern.test(rel))
          return { state: "unmanaged" };
        const text = await readFile(join(zackCheck.fullPath, rel), "utf8");
        files[rel] = text;
        hashes[rel] = sha256(text);
      }
    } else {
      return { state: "unmanaged" };
    }
  }
  if (!files["SKILL.md"] || !meta.version.endsWith(`.${legacyDigest(files)}`))
    return { state: "unmanaged" };
  return {
    state: "managed",
    ledger: {
      schema: 1,
      origin: meta.origin,
      version: meta.version,
      only: ["zack"],
      skills: { zack: hashes },
    },
  };
}

/** Publish the automatic connect install as a complete, self-describing directory. */
export async function installConnectSkill(
  client: SkillSetClient,
  path: string,
  owned = false,
) {
  const root = await resolveRoot(path, true);
  if (!root) throw new Error("Cannot open the skill directory.");
  const target = await assertSafeDescendant(root, ["zack"]);
  const backup = await assertSafeDescendant(root, [".zack-previous"]);
  if (!target.ok || !backup.ok)
    throw new Error(`Cannot safely install Zack at ${path}.`);
  // A directory rename cannot overwrite a nonempty directory. Keep the old
  // complete bundle until publication, and restore it if a prior run stopped.
  if (await statOrNull(backup.fullPath)) {
    if (await statOrNull(target.fullPath))
      await rm(backup.fullPath, { recursive: true });
    else await rename(backup.fullPath, target.fullPath);
  }
  const exists = !!(await statOrNull(target.fullPath));
  const published = await readLedgerAt(root, ["zack", ledgerFile]);
  const tracked = published ?? (owned ? await readLedger(root) : null);
  if (exists && !tracked?.skills.zack)
    return { client, path, state: "modified" as const, managed: false };

  const stage = await mkdtemp(join(root, ".zack-stage-"));
  const stagedSkill = join(stage, "zack");
  try {
    if (exists) {
      await cp(target.fullPath, stagedSkill, {
        recursive: true,
        verbatimSymlinks: true,
      });
      if (!published)
        await writeAtomicSafe(stage, [ledgerFile], JSON.stringify(tracked));
    }
    const [result] = await changeSkillSet("install", undefined, [client], {
      only: ["zack"],
      checkServer: false,
      root: stage,
    });
    if (result.state === "failed") throw new Error(result.error);
    const changed =
      !exists || !!result.files?.length || !!result.removed?.length;
    if (changed || tracked?.version !== bundledSkillSet().version) {
      await rename(join(stage, ledgerFile), join(stagedSkill, ledgerFile));
      if (exists) await rename(target.fullPath, backup.fullPath);
      try {
        await rename(stagedSkill, target.fullPath);
      } catch (error) {
        if (exists) await rename(backup.fullPath, target.fullPath);
        throw error;
      }
      if (exists) await rm(backup.fullPath, { recursive: true });
    }
    const state = result.modified?.length
      ? "modified"
      : changed && exists
        ? "updated"
        : result.state;
    return { client, path, state, managed: true };
  } finally {
    await rm(stage, { recursive: true, force: true });
  }
}

function resolveSelection(
  action: "install" | "update",
  bundle: BundledSkillSet,
  existing: SkillLedger | null,
  options: SkillSetOptions,
): { targetSkills: string[]; savedOnly: string[] | null } {
  const available = Object.keys(bundle.skills).sort();
  if (options.all) {
    return { targetSkills: available, savedOnly: null };
  }
  if (options.only && options.only.length > 0) {
    const requested = [...new Set(options.only)];
    const unknown = requested.filter(
      (name) => !Object.hasOwn(bundle.skills, name),
    );
    if (unknown.length > 0)
      throw new Error(
        `Unknown skill(s): ${unknown.join(", ")}. Available skills: ${available.join(", ")}.`,
      );
    if (action === "update" && existing) {
      return { targetSkills: requested, savedOnly: existing.only };
    }
    return { targetSkills: requested, savedOnly: requested };
  }
  // A plain install or update keeps what this client already chose, so
  // re-running the paste-in `zack skills install` never drops opted-in skills.
  if (existing) {
    if (existing.only && existing.only.length > 0) {
      const kept = existing.only.filter((name) =>
        Object.hasOwn(bundle.skills, name),
      );
      return { targetSkills: kept, savedOnly: kept };
    }
    return { targetSkills: available, savedOnly: null };
  }
  // Default install: base skill `zack` only (workflow skills are opt-in via --all or --only).
  return { targetSkills: ["zack"], savedOnly: ["zack"] };
}

export async function inspectSkillSet(
  url?: string,
  clients: readonly SkillSetClient[] = skillSetClients,
  options: Pick<SkillSetOptions, "bundle" | "checkServer"> = {},
) {
  const bundle = bundledSkillSet(options.bundle);
  const serverAdvisory =
    options.checkServer === false
      ? undefined
      : await checkServerSkillVersion(url, bundle);

  return Promise.all(
    clients.map(async (client) => {
      const configuredRoot = await skillsRootFor(client);
      let realRoot: string | null;
      try {
        realRoot = await resolveRoot(configuredRoot, false);
      } catch {
        return {
          client,
          state: "unmanaged" as const,
          advisory: serverAdvisory?.message,
        };
      }
      if (!realRoot)
        return {
          client,
          state: "missing" as const,
          advisory: serverAdvisory?.message,
        };

      let ledger: SkillLedger | null;
      try {
        ledger = await readLedger(realRoot);
      } catch {
        return {
          client,
          state: "unmanaged" as const,
          advisory: serverAdvisory?.message,
        };
      }
      if (!ledger) {
        const legacy = await readLegacyInstall(realRoot);
        if (legacy.state === "missing")
          return {
            client,
            state: "missing" as const,
            advisory: serverAdvisory?.message,
          };
        if (legacy.state === "unmanaged")
          return {
            client,
            state: "unmanaged" as const,
            advisory: serverAdvisory?.message,
          };
        ledger = legacy.ledger ?? null;
      }
      if (!ledger)
        return {
          client,
          state: "missing" as const,
          advisory: serverAdvisory?.message,
        };

      const desiredNames =
        ledger.only && ledger.only.length > 0
          ? ledger.only.filter((name) => Object.hasOwn(bundle.skills, name))
          : Object.keys(bundle.skills).sort();

      let modified = false;
      let outdated = false;

      for (const [skillName, files] of Object.entries(ledger.skills)) {
        const inSet = Object.hasOwn(bundle.skills, skillName);
        if (!inSet) outdated = true;
        for (const [rel, trackedHash] of Object.entries(files)) {
          const onDisk = await readSafeFile(realRoot, [
            skillName,
            ...rel.split("/"),
          ]);
          if (onDisk.kind === "missing") {
            if (inSet) outdated = true;
          } else if (
            onDisk.kind === "unsafe" ||
            onDisk.kind === "other" ||
            onDisk.hash !== trackedHash
          ) {
            modified = true;
          } else if (
            inSet &&
            (!Object.hasOwn(bundle.skills[skillName].files, rel) ||
              sha256(bundle.skills[skillName].files[rel]) !== trackedHash)
          ) {
            outdated = true;
          }
        }
      }

      for (const skillName of desiredNames) {
        const expectedFiles = bundle.skills[skillName].files;
        for (const [rel, contents] of Object.entries(expectedFiles)) {
          const tracked = ledger.skills[skillName]?.[rel];
          const expectedHash = sha256(contents);
          const onDisk = await readSafeFile(realRoot, [
            skillName,
            ...rel.split("/"),
          ]);
          if (!tracked) {
            if (onDisk.kind === "missing") outdated = true;
            else modified = true;
          } else if (tracked !== expectedHash) {
            if (
              onDisk.kind === "missing" ||
              (onDisk.kind === "file" && onDisk.hash === tracked)
            )
              outdated = true;
            else modified = true;
          }
        }
      }

      const state = outdated
        ? ("outdated" as const)
        : modified
          ? ("modified" as const)
          : ("current" as const);
      return { client, state, advisory: serverAdvisory?.message };
    }),
  );
}

export async function listSkillSet(
  url?: string,
  clients: readonly SkillSetClient[] = skillSetClients,
  options: Pick<SkillSetOptions, "bundle" | "checkServer"> = {},
) {
  const bundle = bundledSkillSet(options.bundle);
  const serverAdvisory =
    options.checkServer === false
      ? undefined
      : await checkServerSkillVersion(url, bundle);
  const clientStates = await inspectSkillSet(url, clients, {
    bundle,
    checkServer: false,
  });
  return {
    version: bundle.version,
    advisory: serverAdvisory?.message,
    skills: Object.values(bundle.skills)
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((entry) => ({
        name: entry.name,
        default: entry.name === "zack",
        description: entry.description,
        bytes: Buffer.byteLength(entry.files["SKILL.md"], "utf8"),
        files: Object.keys(entry.files).sort(),
      })),
    prompts: Object.values(bundle.prompts)
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((entry) => ({
        name: entry.name,
        title: entry.title,
        whenToUse: entry.whenToUse,
        bytes: Buffer.byteLength(entry.markdown, "utf8"),
      })),
    clients: clientStates,
  };
}

export async function planSkillSet(
  action: "install" | "update" | "remove" | "uninstall",
  clients: readonly SkillSetClient[],
  options: SkillSetOptions = {},
) {
  const removing = action === "remove" || action === "uninstall";
  const bundle = removing ? null : bundledSkillSet(options.bundle);
  return Promise.all(
    clients.map(async (client) => {
      const configuredRoot = await skillsRootFor(client);
      const realRoot = await resolveRoot(configuredRoot, false).catch(
        () => null,
      );
      const existing = realRoot
        ? await readLedger(realRoot).catch(() => null)
        : null;
      if (removing) {
        const skills = existing
          ? options.only && options.only.length > 0
            ? [...new Set(options.only)].filter((n) =>
                Object.hasOwn(existing.skills, n),
              )
            : Object.keys(existing.skills).sort()
          : [];
        return { client, path: configuredRoot, action, skills };
      }
      if (!bundle) {
        return { client, path: configuredRoot, action, skills: [] };
      }
      const { targetSkills } = resolveSelection(
        action === "update" ? "update" : "install",
        bundle,
        existing,
        options,
      );
      return {
        client,
        path: configuredRoot,
        action,
        skills: targetSkills,
      };
    }),
  );
}

export async function changeSkillSet(
  action: "install" | "update" | "remove" | "uninstall",
  url: string | undefined,
  clients: readonly SkillSetClient[],
  options: SkillSetOptions = {},
): Promise<SkillSetClientResult[]> {
  const removing = action === "remove" || action === "uninstall";
  const bundle = removing ? null : bundledSkillSet(options.bundle);
  const serverAdvisory =
    removing || options.checkServer === false
      ? undefined
      : await checkServerSkillVersion(url, bundle ?? undefined);

  return Promise.all(
    clients.map(async (client): Promise<SkillSetClientResult> => {
      const configuredRoot = options.root ?? (await skillsRootFor(client));
      try {
        const realRoot = await resolveRoot(configuredRoot, !removing);
        if (!realRoot)
          return { client, path: configuredRoot, state: "missing" };

        const lock = join(realRoot, ".zack-skill.lock");
        try {
          await mkdir(lock);
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code === "EEXIST")
            throw new Error(
              `Another skill command holds ${lock}. If it stopped, remove that empty lock directory and retry.`,
            );
          throw error;
        }

        try {
          let existing = await readLedger(realRoot);
          let migratedLegacy = false;
          if (!existing?.skills.zack) {
            const legacy = await readLegacyInstall(realRoot);
            if (legacy.state === "managed" && legacy.ledger) {
              existing = existing
                ? {
                    ...existing,
                    skills: { ...existing.skills, ...legacy.ledger.skills },
                  }
                : legacy.ledger;
              migratedLegacy = true;
            }
          }

          const installedPaths: string[] = [];
          const updatedPaths: string[] = [];
          const removedPaths: string[] = [];
          const modifiedPaths: string[] = [];

          if (removing) {
            if (!existing) {
              return { client, path: realRoot, state: "missing" };
            }
            const targets =
              options.only && options.only.length > 0
                ? [...new Set(options.only)]
                : Object.keys(existing.skills);
            const nextSkills: Record<string, Record<string, string>> = {};
            for (const [skillName, files] of Object.entries(existing.skills)) {
              if (!targets.includes(skillName)) {
                nextSkills[skillName] = { ...files };
                continue;
              }
              for (const [rel, trackedHash] of Object.entries(files)) {
                const relParts = [skillName, ...rel.split("/")];
                const onDisk = await readSafeFile(realRoot, relParts);
                if (onDisk.kind === "missing") continue;
                if (onDisk.kind === "unsafe") {
                  throw new Error(
                    `Refusing to remove through ${onDisk.reason} at ${onDisk.path}.`,
                  );
                }
                if (onDisk.kind === "file" && onDisk.hash === trackedHash) {
                  await rm(onDisk.fullPath, { force: true });
                  removedPaths.push(onDisk.fullPath);
                } else {
                  modifiedPaths.push(onDisk.fullPath);
                }
              }
              if (migratedLegacy && skillName === "zack") {
                const markerCheck = await assertSafeDescendant(realRoot, [
                  "zack",
                  legacyMarker,
                ]);
                if (markerCheck.ok) {
                  await rm(markerCheck.fullPath, { force: true });
                }
              }
              if (skillName === "zack") await removePublishedLedger(realRoot);
              await pruneEmptyDirsSafe(realRoot, [skillName, "references"]);
              await pruneEmptyDirsSafe(realRoot, [skillName]);
            }
            const remainingNames = Object.keys(nextSkills);
            if (remainingNames.length === 0) {
              await rm(join(realRoot, ledgerFile), { force: true });
            } else {
              const nextOnly = existing.only
                ? existing.only.filter((name) => remainingNames.includes(name))
                : null;
              await writeAtomicSafe(
                realRoot,
                [ledgerFile],
                `${JSON.stringify(
                  {
                    schema: 1,
                    origin: existing.origin,
                    version: existing.version,
                    only: nextOnly && nextOnly.length > 0 ? nextOnly : null,
                    skills: nextSkills,
                  } satisfies SkillLedger,
                  null,
                  2,
                )}\n`,
              );
            }
            return {
              client,
              path: realRoot,
              state:
                removedPaths.length > 0
                  ? "removed"
                  : modifiedPaths.length > 0
                    ? "modified"
                    : "missing",
              removed: removedPaths,
              modified: modifiedPaths,
            };
          }

          if (!bundle)
            throw new Error("The bundled Zack skill set is missing.");

          const { targetSkills, savedOnly } = resolveSelection(
            action === "update" ? "update" : "install",
            bundle,
            existing,
            options,
          );

          const nextSkills: Record<string, Record<string, string>> = {};
          const preserveUntargeted =
            action === "update" &&
            !options.all &&
            options.only &&
            options.only.length > 0;

          if (preserveUntargeted && existing) {
            for (const [skillName, files] of Object.entries(existing.skills)) {
              if (!targetSkills.includes(skillName)) {
                nextSkills[skillName] = { ...files };
              }
            }
          }

          for (const skillName of targetSkills) {
            const entry = bundle.skills[skillName];
            const prevFiles = existing?.skills[skillName] ?? {};
            const nextFiles: Record<string, string> = {};

            for (const [rel, contents] of Object.entries(entry.files)) {
              const relParts = [skillName, ...rel.split("/")];
              const nextHash = sha256(contents);
              const trackedHash = prevFiles[rel];
              const onDisk = await readSafeFile(realRoot, relParts);

              if (onDisk.kind === "unsafe") {
                throw new Error(
                  `Refusing to access ${onDisk.reason} at ${onDisk.path}.`,
                );
              }
              if (onDisk.kind === "missing") {
                await writeAtomicSafe(realRoot, relParts, contents);
                nextFiles[rel] = nextHash;
                if (trackedHash) updatedPaths.push(onDisk.fullPath);
                else installedPaths.push(onDisk.fullPath);
              } else if (onDisk.kind === "other") {
                modifiedPaths.push(onDisk.fullPath);
                if (trackedHash !== undefined) nextFiles[rel] = trackedHash;
              } else if (trackedHash === undefined) {
                // Pre-existing file Zack never wrote: never adopt or overwrite it,
                // even if its contents happen to match the bundle.
                modifiedPaths.push(onDisk.fullPath);
              } else if (onDisk.hash === nextHash) {
                nextFiles[rel] = nextHash;
              } else if (onDisk.hash === trackedHash) {
                await writeAtomicSafe(realRoot, relParts, contents);
                nextFiles[rel] = nextHash;
                updatedPaths.push(onDisk.fullPath);
              } else {
                // User-modified tracked file: preserve it and report it.
                modifiedPaths.push(onDisk.fullPath);
                nextFiles[rel] = trackedHash;
              }
            }

            // Remove reference files that left this skill.
            for (const [rel, trackedHash] of Object.entries(prevFiles)) {
              if (Object.hasOwn(entry.files, rel)) continue;
              const relParts = [skillName, ...rel.split("/")];
              const onDisk = await readSafeFile(realRoot, relParts);
              if (onDisk.kind === "missing") continue;
              if (onDisk.kind === "unsafe") {
                throw new Error(
                  `Refusing to remove through ${onDisk.reason} at ${onDisk.path}.`,
                );
              }
              if (onDisk.kind === "file" && onDisk.hash === trackedHash) {
                await rm(onDisk.fullPath, { force: true });
                removedPaths.push(onDisk.fullPath);
              } else {
                modifiedPaths.push(onDisk.fullPath);
              }
            }
            await pruneEmptyDirsSafe(realRoot, [skillName, "references"]);

            if (Object.keys(nextFiles).length > 0) {
              nextSkills[skillName] = nextFiles;
            }
          }

          // Remove tracked skills that left the bundle or were dropped by an explicit narrowing.
          if (existing && !preserveUntargeted) {
            for (const [skillName, prevFiles] of Object.entries(
              existing.skills,
            )) {
              if (targetSkills.includes(skillName)) continue;
              const leftSet = !Object.hasOwn(bundle.skills, skillName);
              const narrowed =
                action === "install" &&
                options.only !== undefined &&
                options.only.length > 0;
              if (!leftSet && !narrowed) {
                nextSkills[skillName] = { ...prevFiles };
                continue;
              }
              for (const [rel, trackedHash] of Object.entries(prevFiles)) {
                const relParts = [skillName, ...rel.split("/")];
                const onDisk = await readSafeFile(realRoot, relParts);
                if (onDisk.kind === "missing") continue;
                if (onDisk.kind === "unsafe") {
                  throw new Error(
                    `Refusing to remove through ${onDisk.reason} at ${onDisk.path}.`,
                  );
                }
                if (onDisk.kind === "file" && onDisk.hash === trackedHash) {
                  await rm(onDisk.fullPath, { force: true });
                  removedPaths.push(onDisk.fullPath);
                } else {
                  modifiedPaths.push(onDisk.fullPath);
                }
              }
              await pruneEmptyDirsSafe(realRoot, [skillName, "references"]);
              await pruneEmptyDirsSafe(realRoot, [skillName]);
            }
          }

          const nextLedger: SkillLedger = {
            schema: 1,
            origin: url ?? existing?.origin ?? "bundled",
            version: bundle.version,
            only: savedOnly,
            skills: nextSkills,
          };
          await writeAtomicSafe(
            realRoot,
            [ledgerFile],
            `${JSON.stringify(nextLedger, null, 2)}\n`,
          );

          if (migratedLegacy) {
            const markerCheck = await assertSafeDescendant(realRoot, [
              "zack",
              legacyMarker,
            ]);
            if (markerCheck.ok) {
              await rm(markerCheck.fullPath, { force: true });
            }
          }

          if (nextSkills.zack) await removePublishedLedger(realRoot);

          const state: SkillSetClientResult["state"] =
            !existing && installedPaths.length > 0
              ? "installed"
              : installedPaths.length > 0 ||
                  updatedPaths.length > 0 ||
                  removedPaths.length > 0
                ? "updated"
                : modifiedPaths.length > 0
                  ? "modified"
                  : "current";

          return {
            client,
            path: realRoot,
            state,
            skills: Object.keys(nextSkills).sort(),
            installed: installedPaths,
            updated: updatedPaths,
            removed: removedPaths,
            modified: modifiedPaths,
            files: [...installedPaths, ...updatedPaths],
            advisory: serverAdvisory?.message,
          };
        } finally {
          await rm(lock, { recursive: true, force: true });
        }
      } catch (error) {
        return {
          client,
          path: configuredRoot,
          state: "failed",
          error: error instanceof Error ? error.message : String(error),
        };
      }
    }),
  );
}
