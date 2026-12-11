/**
 * Writes the licence notices for what Zack ships.
 *
 *   bun run publish:notices          write both files
 *   bun run publish:notices --check  fail when either file is out of date
 *
 * apps/web/public/third-party-notices.txt covers the JavaScript packages the
 * web app, the server, the CLI and the client depend on at run time (the
 * `dependencies` of each workspace, followed through bun.lock). The web app
 * serves it at /third-party-notices.txt. apps/desktop/THIRD_PARTY_NOTICES.txt
 * covers every crate the desktop app links on any platform (normal
 * dependencies in `cargo metadata`). Both include the licence files the
 * packages ship, grouped when the text is identical.
 *
 * Needs `bun install` in this checkout and cargo (set CARGO when it is not on
 * PATH). Fonts, sounds and other assets are listed by hand in
 * THIRD_PARTY_NOTICES.md.
 */
import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { repoRoot } from "./export.ts";

export const jsNotices = "apps/web/public/third-party-notices.txt";
export const rustNotices = "apps/desktop/THIRD_PARTY_NOTICES.txt";

export type Package = {
  name: string;
  version: string;
  license: string;
  texts: string[];
};

const licenseFile =
  /^(licen[cs]e|copying|notice|unlicense|third[-_]party[-_]notices)([-._].*)?$/i;

function licenseTexts(dir: string, extra?: string | null) {
  const names = existsSync(dir)
    ? readdirSync(dir).filter((n) => licenseFile.test(n))
    : [];
  if (extra && !names.includes(extra)) names.push(extra);
  return names
    .sort()
    .map((n) => join(dir, n))
    .filter((f) => existsSync(f))
    .map((f) => readFileSync(f, "utf8").replace(/\r\n/g, "\n").trim())
    .filter((text) => text !== "");
}

export type LockEntry = [
  string,
  string?,
  Record<string, Record<string, string>>?,
];
type Lock = {
  workspaces: Record<
    string,
    { name: string; dependencies?: Record<string, string> }
  >;
  packages: Record<string, LockEntry>;
};

/**
 * bun.lock of `root` and the packages installed in `checkout` (by default the
 * same directory): where name@version is installed, if it is. The notices and
 * the audit read packages through this one lookup.
 */
export function javascriptLock(root: string, checkout = root) {
  const lock = JSON.parse(
    readFileSync(join(root, "bun.lock"), "utf8").replace(/,(\s*[}\]])/g, "$1"),
  ) as Lock;
  const store = join(checkout, "node_modules/.bun");
  // Bun's store names a package name@version, plus +hash with peers.
  const folders = new Map(
    existsSync(store)
      ? readdirSync(store).map((n) => [n.replace(/\+[0-9a-f]{16}$/, ""), n])
      : [],
  );
  const installed = (name: string, version: string) => {
    const folder = folders.get(`${name.replace("/", "+")}@${version}`);
    const dir = folder && join(store, folder, "node_modules", name);
    return dir && existsSync(join(dir, "package.json")) ? dir : undefined;
  };
  return { lock, installed, hasStore: existsSync(store) };
}

/** The licence a package.json declares, in any of its historical spellings. */
export function declaredLicence(dir: string): string | undefined {
  const json = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  return typeof json.license === "string"
    ? json.license
    : (json.license?.type ??
        json.licenses?.map((l: { type: string }) => l.type).join(" OR "));
}

/** An installed package as the notices list it. */
export function installedPackage(dir: string): Package {
  const json = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  return {
    name: json.name,
    version: json.version,
    license: declaredLicence(dir) ?? "see licence text",
    texts: licenseTexts(dir),
  };
}

const platformBuild = "platform build, same terms as the package it belongs to";

/** Run-time JavaScript packages, read from bun.lock and the installed store. */
export function javascriptPackages(root: string): Package[] {
  const { lock, installed, hasStore } = javascriptLock(root);
  if (!hasStore) throw new Error("Run `bun install --frozen-lockfile` first.");
  const workspaceByName = new Map(
    Object.values(lock.workspaces).map((w) => [w.name, w]),
  );

  // bun.lock keys nest a package under the one that needs another version: "a/b".
  const resolveKey = (from: string, dep: string) => {
    // Split "a/@s/b/c" into the package names a, @s/b and c.
    const parts: string[] = [];
    for (const segment of from ? from.split("/") : [])
      if (
        parts.length > 0 &&
        parts[parts.length - 1].startsWith("@") &&
        !parts[parts.length - 1].includes("/")
      )
        parts[parts.length - 1] += `/${segment}`;
      else parts.push(segment);
    for (let i = parts.length; i > 0; i--) {
      const key = `${parts.slice(0, i).join("/")}/${dep}`;
      if (lock.packages[key]) return key;
    }
    return lock.packages[dep] ? dep : undefined;
  };

  const seen = new Set<string>();
  const queue: [string, string][] = [];
  for (const [path, workspace] of Object.entries(lock.workspaces))
    if (path)
      for (const dep of Object.keys(workspace.dependencies ?? {}))
        queue.push(["", dep]);
  const packages = new Map<string, Package>();
  while (queue.length > 0) {
    const [from, dep] = queue.shift() as [string, string];
    const key = resolveKey(from, dep);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    const [spec, , meta] = lock.packages[key];
    const at = spec.lastIndexOf("@");
    const name = spec.slice(0, at);
    const version = spec.slice(at + 1);
    if (version.startsWith("workspace:")) {
      for (const d of Object.keys(
        workspaceByName.get(name)?.dependencies ?? {},
      ))
        queue.push(["", d]);
      continue;
    }
    for (const d of Object.keys({
      ...meta?.dependencies,
      ...meta?.optionalDependencies,
    }))
      queue.push([key, d]);
    // Builds for one operating system or CPU are installed only there; list
    // them the same way everywhere so the file does not depend on the machine.
    if (meta && ("os" in meta || "cpu" in meta)) {
      packages.set(spec, { name, version, license: platformBuild, texts: [] });
      continue;
    }
    const dir = installed(name, version);
    if (!dir) throw new Error(`${spec} is not installed. Run bun install.`);
    packages.set(spec, installedPackage(dir));
  }
  return [...packages.values()];
}

/** A crate from a Git checkout also carries the notices at the repository root. */
function checkoutTexts(dir: string) {
  const root = dir.match(/^(.*\/git\/checkouts\/[^/]+\/[^/]+)\/./)?.[1];
  return root ? licenseTexts(root) : [];
}

export function cargoPath() {
  if (process.env.CARGO) return process.env.CARGO;
  for (const dir of (process.env.PATH ?? "").split(delimiter))
    if (dir && existsSync(join(dir, "cargo"))) return join(dir, "cargo");
  return join(homedir(), ".cargo/bin/cargo");
}

/** Crates the desktop app links on any platform. */
export function rustPackages(root: string): Package[] {
  const run = spawnSync(
    cargoPath(),
    [
      "metadata",
      "--format-version",
      "1",
      "--locked",
      "--manifest-path",
      join(root, "apps/desktop/Cargo.toml"),
    ],
    { encoding: "utf8", maxBuffer: 1 << 30 },
  );
  if (run.status !== 0) throw new Error(`cargo metadata: ${run.stderr}`);
  const meta = JSON.parse(run.stdout) as {
    packages: {
      id: string;
      name: string;
      version: string;
      license: string | null;
      license_file: string | null;
      manifest_path: string;
      source: string | null;
    }[];
    resolve: {
      root: string;
      nodes: {
        id: string;
        deps: { pkg: string; dep_kinds: { kind: string | null }[] }[];
      }[];
    };
  };
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const linked = new Set<string>();
  const queue = [meta.resolve.root];
  while (queue.length > 0) {
    const id = queue.shift() as string;
    if (linked.has(id)) continue;
    linked.add(id);
    for (const dep of nodes.get(id)?.deps ?? [])
      if (dep.dep_kinds.some((k) => k.kind === null)) queue.push(dep.pkg);
  }
  return [...linked]
    .map((id) => byId.get(id))
    .filter((p): p is NonNullable<typeof p> => !!p?.source)
    .map((p) => ({
      name: p.name,
      version: p.version,
      license: p.license ?? "see licence text",
      texts: [
        ...licenseTexts(dirname(p.manifest_path), p.license_file),
        ...checkoutTexts(dirname(p.manifest_path)),
      ],
    }));
}

export function render(title: string, source: string, packages: Package[]) {
  const sorted = [...packages].sort(
    (a, b) =>
      a.name.localeCompare(b.name) || a.version.localeCompare(b.version),
  );
  const groups = new Map<string, { text: string; members: Package[] }>();
  const bare: Package[] = [];
  for (const p of sorted) {
    if (p.texts.length === 0) {
      bare.push(p);
      continue;
    }
    // Group texts that differ only in whitespace; print the first one.
    const text = p.texts.join("\n\n-----\n\n");
    const key = text.replace(/\s+/g, " ");
    const group = groups.get(key) ?? { text, members: [] };
    group.members.push(p);
    groups.set(key, group);
  }
  const line = "=".repeat(78);
  const out = [
    title,
    `Generated by scripts/publication/notices.ts from ${source}. Do not edit by hand.`,
    "",
    `${sorted.length} packages. Each is listed with its declared licence, followed by the`,
    "licence files it ships. Packages that ship no licence file are listed at the end",
    "with their declared licence.",
    "",
    "Packages:",
    ...sorted.map((p) => `  ${p.name} ${p.version} (${p.license})`),
  ];
  for (const { text, members } of groups.values())
    out.push(
      "",
      line,
      ...members.map((p) => `${p.name} ${p.version} (${p.license})`),
      line,
      "",
      text,
    );
  if (bare.length > 0)
    out.push(
      "",
      line,
      "No licence file shipped; terms as declared by the package:",
      line,
      ...bare.map((p) => `${p.name} ${p.version}: ${p.license}`),
    );
  return `${out.join("\n")}\n`;
}

export function notices(root: string) {
  return {
    [jsNotices]: render(
      "Third-party notices: JavaScript packages in the Zack web app, server, CLI and client",
      "bun.lock",
      javascriptPackages(root),
    ),
    [rustNotices]: render(
      "Third-party notices: Rust crates in the Zack desktop app",
      "apps/desktop/Cargo.lock",
      rustPackages(root),
    ),
  };
}

if (import.meta.main) {
  const root = repoRoot();
  const check = process.argv.includes("--check");
  let stale = 0;
  for (const [file, text] of Object.entries(notices(root))) {
    const path = join(root, file);
    const current = existsSync(path) ? readFileSync(path, "utf8") : "";
    if (current === text) continue;
    if (check) {
      console.error(`${file} is out of date. Run bun run publish:notices.`);
      stale++;
    } else {
      writeFileSync(path, text);
      console.log(`Wrote ${file}`);
    }
  }
  process.exitCode = stale > 0 ? 1 : 0;
}
