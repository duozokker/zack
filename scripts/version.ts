// Every place that carries the product version, shared by `bun run release`
// and the consistency test. The root package.json is the source of truth.
import { readFileSync } from "node:fs";
import { join } from "node:path";

export const root = join(import.meta.dirname, "..");
export const semver = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

export const read = (file: string) => readFileSync(join(root, file), "utf8");

/** A file with one version in it: how to read it and how to replace it. */
export type Carrier = {
  file: string;
  /** The version in this text, or undefined when there is none. */
  get: (text: string) => string | undefined;
  /** The text with the version replaced. */
  set: (text: string, version: string) => string;
};

// Each pattern has three groups: text up to the opening quote, the version,
// and the closing quote.
const pattern = (file: string, regex: RegExp): Carrier => ({
  file,
  get: (text) => regex.exec(text)?.[2],
  set: (text, version) =>
    text.replace(regex, (_, before, __, after) => before + version + after),
});

const jsonVersion = /^(\s*"version": ")([^"]*)(")/m;
const cargoToml = /^(version = ")([^"]*)(")/m;
const cargoLock = /(name = "zack-desktop"\nversion = ")([^"]*)(")/;
const lockWorkspace = (name: string) =>
  new RegExp(`("name": "${name}",\\n\\s*"version": ")([^"]*)(")`);

/** The files that must carry the version. Listed, not discovered, so a file
 * that loses its version fails the check instead of dropping out of it. */
export const carriers: Carrier[] = [
  pattern("package.json", jsonVersion),
  pattern("packages/cli/package.json", jsonVersion),
  pattern("packages/client/package.json", jsonVersion),
  pattern("apps/desktop/Cargo.toml", cargoToml),
  pattern("apps/desktop/Cargo.lock", cargoLock),
  pattern("bun.lock", lockWorkspace("@zack/cli")),
  pattern("bun.lock", lockWorkspace("@zack/client")),
];

export const currentVersion = (): string =>
  JSON.parse(read("package.json")).version;

export function bump(version: string, kind: string) {
  const [major, minor, patch] = version.split(".").map(Number) as [
    number,
    number,
    number,
  ];
  if (kind === "major") return `${major + 1}.0.0`;
  if (kind === "minor") return `${major}.${minor + 1}.0`;
  if (kind === "patch") return `${major}.${minor}.${patch + 1}`;
  throw new Error("Use bun run release <patch|minor|major>.");
}
