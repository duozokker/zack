// bun run release <patch|minor|major> [--dry-run]
// Bumps every place that carries the version and adds a dated CHANGELOG
// section. It does not commit, tag, push or publish.
import { renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  bump,
  carriers,
  currentVersion,
  read,
  root,
  semver,
} from "./version.ts";

const args = process.argv.slice(2);
const dry = args.includes("--dry-run");
const kind = args.find((arg) => !arg.startsWith("--")) ?? "";
if (!["patch", "minor", "major"].includes(kind) || args.length > 1 + +dry) {
  console.error("Use bun run release <patch|minor|major> [--dry-run].");
  process.exit(2);
}

const before = currentVersion();
const stale = carriers.filter(
  (place) => place.get(read(place.file)) !== before,
);
if (stale.length) {
  console.error(
    `Versions disagree with ${before}: ${[...new Set(stale.map((p) => p.file))].join(", ")}.`,
  );
  process.exit(1);
}
const next = bump(before, kind);
if (!semver.test(next)) throw new Error(`Bad version ${next}.`);

// Keep a Changelog: whatever is under "Unreleased" becomes the new section.
const changelog = read("CHANGELOG.md");
const unreleased = /^## \[Unreleased\]\n([\s\S]*?)(?=^## \[)/m.exec(changelog);
if (!unreleased) {
  console.error(
    "CHANGELOG.md needs a '## [Unreleased]' heading above the releases.",
  );
  process.exit(1);
}
const notes = unreleased[1]?.trim() || "- No notable changes recorded.";
const date = new Date().toLocaleDateString("sv-SE", {
  timeZone: "Europe/Berlin",
});

// Compute and check every output before touching a file. The changelog uses a
// callback so notes containing "$&" are not read as replacement syntax.
const outputs = new Map<string, string>();
for (const place of carriers) {
  const result = place.set(outputs.get(place.file) ?? read(place.file), next);
  if (place.get(result) !== next) {
    console.error(`Could not set the version in ${place.file}.`);
    process.exit(1);
  }
  outputs.set(place.file, result);
}
outputs.set(
  "CHANGELOG.md",
  changelog.replace(
    unreleased[0],
    () => `## [Unreleased]\n\n## [${next}] - ${date}\n\n${notes}\n\n`,
  ),
);

if (!dry) {
  // Replace each file whole; on a failure put back the ones already replaced.
  const originals = new Map([...outputs.keys()].map((f) => [f, read(f)]));
  const done: string[] = [];
  try {
    for (const [file, text] of outputs) {
      const temp = join(root, `${file}.release-tmp`);
      writeFileSync(temp, text);
      renameSync(temp, join(root, file));
      done.push(file);
    }
  } catch (error) {
    for (const file of done)
      writeFileSync(join(root, file), originals.get(file) as string);
    console.error(`Release failed, nothing was changed: ${error}`);
    process.exit(1);
  }
}

console.log(`${dry ? "Dry run: nothing written. " : ""}${before} -> ${next}`);
for (const file of outputs.keys()) console.log(`  ${file}`);
console.log("Merging to main triggers the automated desktop builds.");
