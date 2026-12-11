import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync } from "node:fs";
import {
  chmod,
  mkdir,
  mkdtemp,
  readFile,
  rename,
  rm,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { manifest, skillSetBundle } from "@zack/core";
import validatePackageName from "validate-npm-package-name";
import { installedPackage, render } from "../../scripts/publication/notices.ts";
import pkg from "./package.json";

const dist = fileURLToPath(new URL("./dist/", import.meta.url));
const sha =
  process.env.ZACK_GIT_SHA ||
  process.env.RAILWAY_GIT_COMMIT_SHA ||
  execFileSync("git", ["rev-parse", "HEAD"], {
    cwd: import.meta.dirname,
    encoding: "utf8",
  }).trim();
if (!/^[a-f0-9]{7,64}$/i.test(sha))
  throw new Error("Set ZACK_GIT_SHA to a commit hash.");
// An empty build argument counts as unset.
const packageName = process.env.ZACK_CLI_PACKAGE_NAME || pkg.name;
if (!validatePackageName(packageName).validForNewPackages)
  throw new Error("ZACK_CLI_PACKAGE_NAME must be a valid npm package name.");
const version = `${pkg.version}+git.${sha.slice(0, 12)}`;
const bundle = `zack-${version}.mjs`;
const tarball = `zack-${version}.tgz`;
await mkdir(dist, { recursive: true });

// The bundled agent skills adapt MIT-licensed passages; their copyright and
// permission notices travel inside the executable that install.sh downloads.
const credits = await readFile(
  new URL("../../docs/agents/CREDITS.md", import.meta.url),
  "utf8",
);
const notice = credits.slice(credits.indexOf("## MIT License"));
if (!notice.startsWith("## MIT License") || notice.includes("*/"))
  throw new Error("docs/agents/CREDITS.md lacks a usable MIT notice block.");
// The package tarball carries Zack's licence and the notices of the
// JavaScript packages; zack.mjs itself carries the licence and the notices of
// the packages bundled into it, printed by `zack --licenses`.
const packageNotices = {
  LICENSE: new URL("../../LICENSE", import.meta.url),
  "THIRD_PARTY_NOTICES.txt": new URL(
    "../../apps/web/public/third-party-notices.txt",
    import.meta.url,
  ),
};

const noticesPlaceholder = "__ZACK_EMBEDDED_NOTICES__";

/**
 * The whole Apache-2.0 licence: its terms, every section in order, their end,
 * and the length of the text between (about 9,000 characters in the copies
 * packages ship, which differ in a few characters; headings alone are not it).
 */
function fullApache(text: string) {
  const flat = text.replace(/\s+/g, " ");
  const start = flat.indexOf("TERMS AND CONDITIONS FOR USE");
  let at = 0;
  for (const part of [
    "TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION",
    "1. Definitions.",
    "2. Grant of Copyright License.",
    "3. Grant of Patent License.",
    "4. Redistribution.",
    "5. Submission of Contributions.",
    "6. Trademarks.",
    "7. Disclaimer of Warranty.",
    "8. Limitation of Liability.",
    "9. Accepting Warranty or Additional Liability.",
    "END OF TERMS AND CONDITIONS",
  ]) {
    at = flat.indexOf(part, at);
    if (at < 0) return false;
  }
  return at - start > 8500;
}

/** Zack's licence, the notices of the packages the bundle contains, and the skills' notices. */
async function bundledNotices(inputs: string[]) {
  const dirs = new Set<string>();
  for (const input of inputs) {
    // Inputs are relative to where the build started; resolve them first.
    const m = resolve(input).match(
      /^(.*[/\\]node_modules[/\\]\.bun[/\\][^/\\]+[/\\]node_modules[/\\](?:@[^/\\]+[/\\])?[^/\\]+)[/\\]/,
    );
    if (m) dirs.add(m[1]);
  }
  if (dirs.size === 0)
    throw new Error(
      "The CLI bundle lists no packages: its notices would be empty.",
    );
  // Every package needs a licence file with text; a NOTICE file is printed
  // next to it but is not one. Apache-2.0's text names no copyright holder,
  // so a package that ships none may point to the full Apache-2.0 text
  // another bundled package ships; any other gap stops the build.
  const withLicence = [...dirs].map((dir) => ({
    p: installedPackage(dir),
    licensed: readdirSync(dir).some(
      (n) =>
        /^(licen[cs]e|copying|unlicense)([-._].*)?$/i.test(n) &&
        statSync(join(dir, n)).isFile() &&
        readFileSync(join(dir, n), "utf8").trim() !== "",
    ),
  }));
  const donor = withLicence.find(
    ({ p, licensed }) =>
      licensed && p.license === "Apache-2.0" && p.texts.some(fullApache),
  );
  for (const { p, licensed } of withLicence)
    if (!licensed) {
      if (p.license !== "Apache-2.0" || !donor)
        throw new Error(
          `${p.name} ${p.version} is bundled into the CLI but ships no licence text.`,
        );
      p.texts.unshift(
        `${p.name} ships no licence file; it declares Apache-2.0, whose full text is printed with ${donor.p.name}.`,
      );
    }
  const packages = withLicence.map(({ p }) => p);
  return [
    (await readFile(packageNotices.LICENSE, "utf8")).trim(),
    render(
      "Third-party notices: JavaScript packages bundled into the Zack CLI",
      "the CLI build",
      packages,
    ).trim(),
    `Third-party notices for Zack's bundled agent skills\n\n${notice.trim()}`,
  ].join(`\n\n${"=".repeat(78)}\n\n`);
}

const stage = await mkdtemp(join(tmpdir(), "zack-package-"));
try {
  const built = await Bun.build({
    entrypoints: [new URL("./src/main.ts", import.meta.url).pathname],
    target: "node",
    outdir: stage,
    naming: "zack.mjs",
    metafile: true,
    banner: `/*! Zack is MIT-licensed. \`zack --licenses\` prints the licence and the notices of the packages bundled into this file. */`,
    plugins: [
      {
        name: "embed-zack-catalog",
        setup(build) {
          // Bundle JSONC's ESM entry. The UMD wrapper calls require through
          // a factory parameter, hiding the internal imports from the bundler.
          build.onResolve({ filter: /^jsonc-parser$/ }, () => ({
            path: Bun.resolveSync(
              "jsonc-parser/lib/esm/main.js",
              import.meta.dir,
            ),
          }));
          build.onLoad({ filter: /[/\\]embedded\.ts$/ }, () => ({
            contents: `export const embeddedManifest = ${JSON.stringify(manifest)};
export const embeddedVersion = ${JSON.stringify(version)};`,
            loader: "js",
          }));
          build.onLoad({ filter: /[/\\]embedded-notices\.ts$/ }, () => ({
            contents: `export const embeddedNotices = ${JSON.stringify(noticesPlaceholder)};`,
            loader: "js",
          }));
          build.onLoad({ filter: /[/\\]embedded-skills\.ts$/ }, () => ({
            contents: `export const embeddedSkillSet = ${JSON.stringify(skillSetBundle(version))};`,
            loader: "js",
          }));
        },
      },
    ],
  });
  if (!built.success)
    throw new AggregateError(built.logs, "The Zack CLI build failed.");
  const executable = join(stage, "zack.mjs");
  const output = await readFile(executable, "utf8");
  const placeholder = JSON.stringify(noticesPlaceholder);
  if (output.split(placeholder).length !== 2)
    throw new Error(
      "The notices placeholder must appear exactly once in zack.mjs.",
    );
  const inputs = Object.keys(built.metafile?.inputs ?? {});
  if (inputs.length === 0) throw new Error("The CLI build reported no inputs.");
  const embedded = JSON.stringify(await bundledNotices(inputs));
  const bytes = Buffer.from(output.replace(placeholder, () => embedded));
  await writeFile(executable, bytes);
  await chmod(executable, 0o755);
  for (const [name, source] of Object.entries(packageNotices))
    await writeFile(join(stage, name), await readFile(source));
  await writeFile(
    join(stage, "package.json"),
    JSON.stringify({
      name: packageName,
      version,
      engines: pkg.engines,
      bin: { zack: "./zack.mjs" },
      files: ["zack.mjs", ...Object.keys(packageNotices)],
    }),
  );
  const [pack] = JSON.parse(
    execFileSync("npm", ["pack", "--ignore-scripts", "--json"], {
      cwd: stage,
      encoding: "utf8",
    }),
  );
  for (const [file, contents] of [
    [bundle, bytes],
    [tarball, await readFile(join(stage, pack.filename))],
    [
      "manifest.json",
      JSON.stringify({
        version,
        sha256: createHash("sha256").update(bytes).digest("hex"),
        bundle: `/cli/${bundle}`,
        tarball: `/cli/${tarball}`,
      }),
    ],
  ] as const) {
    await writeFile(join(dist, `${file}.tmp`), contents);
    await rename(join(dist, `${file}.tmp`), join(dist, file));
  }
} finally {
  await rm(stage, { recursive: true, force: true });
}
