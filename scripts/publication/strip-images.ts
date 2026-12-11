/**
 * Removes metadata from every tracked image: text chunks, EXIF, XMP, ICC
 * profiles and comments. Pixel data stays byte for byte. The audit fails on
 * any image that still carries metadata.
 *
 *   bun run publish:strip-images           rewrite the images that carry metadata
 *   bun run publish:strip-images --check   only list them; exit 1 if any
 *
 * Every image in the repository is sRGB, so dropping its ICC profile does not
 * change how it looks: browsers and the desktop app treat untagged images as
 * sRGB.
 */
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { git, repoRoot } from "./export.ts";
import { imageFormat, imageMetadata, stripImage } from "./media.ts";

const root = repoRoot();
const check = process.argv.includes("--check");
const files = git(root, ["ls-files", "-z"])
  .toString()
  .split("\0")
  .filter(Boolean);
let changed = 0;
for (const file of files) {
  const path = join(root, file);
  let data: Buffer;
  try {
    data = readFileSync(path);
  } catch {
    continue;
  }
  if (imageFormat(data) === "other") continue;
  const { kinds } = imageMetadata(data);
  if (kinds.length === 0) continue;
  changed++;
  console.log(`${file}: ${[...new Set(kinds)].join(", ")}`);
  if (!check) {
    const stripped = stripImage(data);
    if (imageMetadata(stripped).kinds.length > 0)
      throw new Error(`${file}: metadata left after stripping`);
    writeFileSync(path, stripped);
  }
}
console.log(
  changed === 0
    ? "No image carries metadata."
    : `${changed} images ${check ? "carry metadata" : "stripped"}.`,
);
if (check && changed > 0) process.exitCode = 1;
