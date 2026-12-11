/**
 * Writes the public tree of one commit into a new directory, audits it, and
 * only then moves it into place.
 *
 *   bun run publish:export <new-or-empty-dir> [--commit <rev>] [--require-names]
 *
 * Only tracked files of that commit are written. Paths listed as private-only
 * in scripts/publication/manifest.json are left out, and every public variant
 * replaces the tracked file the development repository uses (its workflows,
 * for example). The manifest is read from the exported commit itself, so what
 * was reviewed is what is exported. The public tree gets the manifest without
 * the parts that describe the development repository: the private-only list
 * and the variants' sources (see publicManifest). A dirty working tree is
 * refused, so the commit is the whole story.
 *
 * The tree is written to a temporary directory next to the target and audited
 * there. On any finding or error the temporary directory is removed and the
 * target is left as it was; only a tree that passed is renamed into place.
 *
 * In a tree that already is the public one (see isExport), the same command
 * exports the commit as it is and audits it.
 */
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  renameSync,
  rmdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname, join, posix, resolve } from "node:path";
import type { AuditOptions } from "./audit.ts";

export const manifestPath = "scripts/publication/manifest.json";

export type Manifest = {
  /** Only in the development repository: the public copy leaves it out. */
  privateOnly?: { path: string; why: string }[];
  /** `from` only in the development repository: the public copy leaves it out. */
  publicVariants: { path: string; from?: string; why: string }[];
  allow: {
    emailDomains: string[];
    hosts: string[];
    ips: string[];
    homes: string[];
    paths?: {
      path: string;
      checks: string[];
      match: string;
      /** Pinned to these bytes and, for an animation, these OCR frames. */
      sha256?: string;
      frames?: number[];
      why: string;
    }[];
  };
  exempt: Record<string, { checks: string[]; why: string }>;
  reviewedFiles: Record<string, { sha256: string; why: string }>;
  licenses: {
    allowed: string[];
    exceptions: string[];
    packages: Record<string, string>;
    platformPackages: Record<string, string>;
  };
  largeFiles: { maxBytes: number; allowed: string[] };
  assets: { extensions: string[]; notices: string; own: string[] };
};

export type ExportResult = {
  commit: string;
  /** True when the commit already is the public tree. */
  public: boolean;
  /** The private-only paths of the exported commit's manifest, for the audit. */
  privateOnly: string[];
  written: string[];
  leftOut: string[];
  swapped: string[];
};

/**
 * A small glob: `**` crosses directories, `*` and `?` do not, a trailing `/`
 * means everything below that directory. Matching ignores case, so a path
 * renamed to other capitals is still caught.
 */
export function globToRegExp(glob: string) {
  if (glob.endsWith("/")) glob += "**";
  let source = "";
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === "*" && glob[i + 1] === "*") {
      const slash = glob[i + 2] === "/";
      source += slash ? "(?:.*/)?" : ".*";
      i += slash ? 2 : 1;
    } else if (c === "*") source += "[^/]*";
    else if (c === "?") source += "[^/]";
    else source += c.replace(/[.+^${}()|[\]\\]/g, "\\$&");
  }
  return new RegExp(`^${source}$`, "i");
}

export function matcher(globs: string[]) {
  const compiled = globs.map((glob) => ({ glob, rx: globToRegExp(glob) }));
  return (path: string) => compiled.find(({ rx }) => rx.test(path))?.glob;
}

/**
 * Whether a tree already is the public one, decided from what only the export
 * writes: every variant target begins with the variant's own header, and no
 * variant source and no private-only path is there. Any other tree, a mixed
 * one included, is the development tree.
 */
export function isExport(
  manifest: Manifest,
  paths: string[],
  read: (path: string) => Buffer | undefined,
) {
  const variants = manifest.publicVariants;
  const sources = new Set(
    variants.flatMap((v) => (v.from ? [v.from.toLowerCase()] : [])),
  );
  const privateOnly = matcher((manifest.privateOnly ?? []).map((p) => p.path));
  return (
    variants.length > 0 &&
    !paths.some((p) => sources.has(p.toLowerCase()) || privateOnly(p)) &&
    variants.every((v) =>
      read(v.path)
        ?.toString("utf8")
        .startsWith(`# Public variant of ${v.path}.`),
    )
  );
}

export function git(cwd: string, args: string[], input?: string) {
  const run = spawnSync("git", args, { cwd, input, maxBuffer: 1 << 30 });
  if (run.status !== 0)
    throw new Error(`git ${args.join(" ")}: ${run.stderr.toString().trim()}`);
  return run.stdout;
}

export function repoRoot(cwd = process.cwd()) {
  return git(cwd, ["rev-parse", "--show-toplevel"]).toString().trim();
}

/**
 * Refuses a working tree with changed, staged or untracked files. The flags
 * are explicit so a local `status.showUntrackedFiles=no` cannot hide a file.
 */
export function requireCleanTree(root: string) {
  const status = git(root, [
    "-c",
    "status.showUntrackedFiles=all",
    "status",
    "--porcelain=v1",
    "--untracked-files=all",
    "--ignore-submodules=none",
  ])
    .toString()
    .trim();
  if (status)
    throw new Error(
      `The working tree is not clean. Commit or remove these first:\n${status}`,
    );
}

export function readManifest(root: string, commit: string): Manifest {
  return parseManifest(
    git(root, ["show", `${commit}:${manifestPath}`]).toString(),
  );
}

type Entry = { mode: string; oid: string; path: string };

export function listTree(root: string, commit: string): Entry[] {
  return git(root, ["ls-tree", "-r", "-z", "--full-tree", commit])
    .toString()
    .split("\0")
    .filter(Boolean)
    .map((row) => {
      const tab = row.indexOf("\t");
      const [mode, kind, oid] = row.slice(0, tab).split(" ");
      const path = row.slice(tab + 1);
      if (kind !== "blob") throw new Error(`${path} is a ${kind}, not a file.`);
      if (mode === "120000")
        throw new Error(
          `${path} is a symbolic link. The public tree holds regular files only.`,
        );
      if (mode !== "100644" && mode !== "100755")
        throw new Error(`${path} has the unexpected mode ${mode}.`);
      return { mode, oid, path };
    });
}

function readBlobs(root: string, oids: string[]) {
  const out = git(root, ["cat-file", "--batch"], `${oids.join("\n")}\n`);
  const blobs = new Map<string, Buffer>();
  let at = 0;
  for (const oid of oids) {
    const end = out.indexOf(10, at);
    const header = out.subarray(at, end).toString().split(" ");
    const size = Number(header[2]);
    blobs.set(oid, out.subarray(end + 1, end + 1 + size));
    at = end + 1 + size + 1;
  }
  return blobs;
}

/** A relative path that stays inside the tree: no `..`, no `./`, no leading `/`, no backslash. */
function insideTree(path: string) {
  return (
    !!path &&
    !path.startsWith("/") &&
    !path.includes("\\") &&
    posix.normalize(path) === path &&
    !path.split("/").some((part) => part === ".." || part === ".")
  );
}

/** What the commit's public tree is: the paths to write, what is left out, what is swapped. */
export function plan(root: string, commit: string) {
  const sha = git(root, ["rev-parse", "--verify", `${commit}^{commit}`])
    .toString()
    .trim();
  const manifest = readManifest(root, sha);
  const entries = listTree(root, sha);
  const byPath = new Map(entries.map((e) => [e.path, e]));

  const variants = manifest.publicVariants;
  for (const v of variants)
    if (!insideTree(v.path) || (v.from !== undefined && !insideTree(v.from)))
      throw new Error(`Public variant ${v.from} → ${v.path} leaves the tree.`);
  const isPublic = isExport(manifest, [...byPath.keys()], (path) => {
    const entry = byPath.get(path);
    return entry && git(root, ["cat-file", "blob", entry.oid]);
  });
  const missing = variants.filter((v) => !v.from || !byPath.has(v.from));
  if (!isPublic && missing.length > 0)
    throw new Error(
      `${sha.slice(0, 8)} is not an export (its variant targets lack the public-variant header, or private paths are present), and it lacks the source of: ${missing.map((v) => v.from).join(", ")}.`,
    );
  for (const v of variants)
    if (!byPath.has(v.path))
      throw new Error(
        `Public variant ${v.path} does not replace a tracked file of the commit.`,
      );

  const globs = (manifest.privateOnly ?? []).map((p) => p.path);
  const compiled = globs.map((glob) => ({ glob, rx: globToRegExp(glob) }));
  const used = new Set<string>();
  const sources = new Set(variants.flatMap((v) => (v.from ? [v.from] : [])));
  const targets = new Map(variants.map((v) => [v.path, v]));

  const leftOut: string[] = [];
  const keep: { path: string; entry: Entry }[] = [];
  for (const entry of entries) {
    const hits = compiled.filter(({ rx }) => rx.test(entry.path));
    for (const { glob } of hits) used.add(glob);
    if (hits.length > 0 || sources.has(entry.path)) {
      leftOut.push(entry.path);
      continue;
    }
    const variant = isPublic ? undefined : targets.get(entry.path);
    keep.push({
      path: entry.path,
      entry: variant ? (byPath.get(variant.from as string) as Entry) : entry,
    });
  }
  const unused = globs.filter((g) => !used.has(g));
  if (!isPublic && unused.length > 0)
    throw new Error(
      `These private-only entries in ${manifestPath} match nothing in ${sha.slice(0, 8)}; fix or remove them:\n  ${unused.join("\n  ")}`,
    );
  for (const k of keep)
    if (!insideTree(k.path)) throw new Error(`${k.path} leaves the tree.`);

  return {
    sha,
    manifest,
    isPublic,
    keep,
    leftOut: leftOut.sort(),
    swapped: isPublic ? [] : variants.map((v) => `${v.path} ← ${v.from}`),
  };
}

export function globsOf(manifest: Manifest) {
  return (manifest.privateOnly ?? []).map((p) => p.path);
}

/**
 * Reads a manifest. A key that appears twice in one object is refused: JSON
 * readers keep the last one, so a duplicate could make the tree look public
 * while an earlier copy still carries what the export removes.
 */
export function parseManifest(text: string): Manifest {
  const value = JSON.parse(text) as Manifest;
  const keys: (Set<string> | undefined)[] = [];
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === "{") keys.push(new Set());
    else if (c === "[") keys.push(undefined);
    else if (c === "}" || c === "]") keys.pop();
    else if (c === '"') {
      const start = i;
      for (i++; text[i] !== '"'; i++) if (text[i] === "\\") i++;
      const colon = /\s*:/y;
      colon.lastIndex = i + 1;
      const own = keys[keys.length - 1];
      if (own && colon.test(text)) {
        const key = JSON.parse(text.slice(start, i + 1)) as string;
        // By position: the key itself may be what must not be printed.
        if (own.has(key)) {
          const lines = text.slice(0, start).split("\n");
          throw new Error(
            `${manifestPath} has a key twice in one object, the second at line ${lines.length}, column ${lines[lines.length - 1].length + 1}.`,
          );
        }
        own.add(key);
      }
    }
  }
  return value;
}

/**
 * JSON as Biome formats it: objects expanded, arrays of plain values on one
 * line when they fit in 80 columns.
 */
export function formatJson(value: unknown, indent = "", column = 0): string {
  const inner = `${indent}  `;
  if (Array.isArray(value)) {
    if (value.length === 0) return "[]";
    const flat = `[${value.map((v) => JSON.stringify(v)).join(", ")}]`;
    if (value.every((v) => v === null || typeof v !== "object"))
      if (column + flat.length <= 80) return flat;
    return `[\n${value.map((v) => inner + formatJson(v, inner, inner.length + 1)).join(",\n")}\n${indent}]`;
  }
  if (value !== null && typeof value === "object") {
    const members = Object.entries(value).filter(([, v]) => v !== undefined);
    if (members.length === 0) return "{}";
    return `{\n${members
      .map(([k, v]) => {
        const head = `${inner}${JSON.stringify(k)}: `;
        return head + formatJson(v, inner, head.length + 1);
      })
      .join(",\n")}\n${indent}}`;
  }
  return JSON.stringify(value);
}

/**
 * The manifest as the public tree gets it: without the private-only list and
 * without the variants' sources, which describe the development repository.
 */
export function publicManifest(manifest: Manifest): string {
  const { privateOnly: _, ...rest } = manifest;
  return `${formatJson({
    ...rest,
    publicVariants: manifest.publicVariants.map(({ from: __, ...v }) => v),
  })}\n`;
}

/** Writes the public tree of `commit` into `out`, which must not exist yet. */
export function writeTree(
  root: string,
  commit: string,
  out: string,
): ExportResult {
  if (existsSync(out)) throw new Error(`${out} already exists.`);
  const p = plan(root, commit);
  const blobs = readBlobs(
    root,
    p.keep.map((k) => k.entry.oid),
  );
  mkdirSync(out);
  for (const { path, entry } of p.keep) {
    const file = join(out, path);
    mkdirSync(dirname(file), { recursive: true });
    let data = blobs.get(entry.oid) as Buffer;
    // On every export, from the public tree too.
    if (path === manifestPath)
      data = Buffer.from(publicManifest(parseManifest(data.toString("utf8"))));
    // "wx": never write through or over anything that is already there.
    writeFileSync(file, data, { flag: "wx" });
    chmodSync(file, entry.mode === "100755" ? 0o755 : 0o644);
  }
  return {
    commit: p.sha,
    public: p.isPublic,
    privateOnly: globsOf(p.manifest),
    written: p.keep.map((k) => k.path).sort(),
    leftOut: p.leftOut,
    swapped: p.swapped,
  };
}

/**
 * Exports, audits, and moves the tree into `out` only when the audit passed.
 * Returns the report; on failure `out` is untouched.
 */
export async function exportAndAudit(
  root: string,
  commit: string,
  out: string,
  log: (line: string) => void = console.log,
  auditOptions: Pick<AuditOptions, "names" | "excuses" | "offline"> = {},
) {
  if (existsSync(out) && readdirSync(out).length > 0)
    throw new Error(`${out} is not empty.`);
  mkdirSync(dirname(out), { recursive: true });
  const staging = mkdtempSync(join(dirname(out), `.${basename(out)}.partial-`));
  const tree = join(staging, "tree");
  try {
    const result = writeTree(root, commit, tree);
    log(
      `Wrote ${result.commit}${result.public ? " (already the public tree)" : ""}: ${result.written.length} files, ${result.leftOut.length} left out, ${result.swapped.length} swapped.`,
    );
    for (const line of result.swapped) log(`  ${line}`);
    const { audit } = await import("./audit.ts");
    const report = await audit(tree, {
      ...auditOptions,
      root,
      files: result.written,
      privateOnly: result.privateOnly,
    });
    if (report.findings.length === 0) {
      if (existsSync(out)) rmdirSync(out);
      renameSync(tree, out);
    }
    return { result, report };
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}

async function main(argv: string[]) {
  const commitAt = argv.indexOf("--commit");
  const commit = commitAt >= 0 ? argv[commitAt + 1] : "HEAD";
  const flags = ["--require-names", "--allow-missing-names"];
  const rest = argv.filter(
    (a, i) =>
      !flags.includes(a) &&
      (commitAt < 0 || (i !== commitAt && i !== commitAt + 1)),
  );
  if (rest.length !== 1 || rest[0].startsWith("-") || !commit) {
    console.error(
      "Usage: bun run publish:export <new-or-empty-dir> [--commit <rev>] [--require-names | --allow-missing-names]",
    );
    process.exit(2);
  }
  const { loadExcuses, loadNames, printReport } = await import("./audit.ts");
  const root = repoRoot();
  requireCleanTree(root);
  // The private tree needs the private list unless --allow-missing-names says
  // otherwise; --require-names needs it for any tree. A missing, unreadable,
  // empty or unusable list stops the export before anything is written.
  const required =
    argv.includes("--require-names") ||
    (!argv.includes("--allow-missing-names") && !plan(root, commit).isPublic);
  const out = resolve(rest[0]);
  const names = required ? loadNames([], true, [root, out]) : undefined;
  const excuses = names && loadExcuses(names, [root, out]);
  const { result, report } = await exportAndAudit(
    root,
    commit,
    out,
    console.log,
    { names, excuses },
  );
  printReport(report);
  if (report.findings.length > 0) {
    console.error(
      `\nNothing was written to ${out}: the export is not publishable until every finding is fixed.`,
    );
    process.exit(1);
  }
  console.log(`\nExported ${result.commit} to ${out}`);
}

if (import.meta.main)
  await main(process.argv.slice(2)).catch((error: Error) => {
    console.error(error.message);
    process.exit(1);
  });
