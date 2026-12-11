import {
  existsSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, relative } from "node:path";
import {
  compile,
  type Entry,
  emitRust,
  emitTypeScript,
  rustName,
} from "../src/compile.ts";
import { extractRust } from "./extract-rust.ts";
import { extractWeb, type Finding } from "./extract-web.ts";

export const root = join(import.meta.dirname, "../../..");
export const messagesDir = join(root, "packages/i18n/messages");
export const generatedTs = join(root, "packages/i18n/src/generated.ts");
export const generatedRs = join(root, "apps/desktop/src/i18n/messages.rs");
export const convertedFile = join(root, "packages/i18n/converted.json");

export type Converted = {
  areas: Record<string, { web?: string[]; desktop?: string[] }>;
};

export function loadAreas() {
  const areas: Record<string, Record<string, Entry>> = {};
  for (const file of readdirSync(messagesDir).sort()) {
    if (!file.endsWith(".json")) continue;
    areas[file.slice(0, -5)] = JSON.parse(
      readFileSync(join(messagesDir, file), "utf8"),
    );
  }
  return areas;
}

export function loadConverted(): Converted {
  return JSON.parse(readFileSync(convertedFile, "utf8"));
}

export function generate() {
  const messages = compile(loadAreas());
  return { ts: emitTypeScript(messages), rs: emitRust(messages), messages };
}

export function writeGenerated() {
  const { ts, rs, messages } = generate();
  writeFileSync(generatedTs, ts);
  writeFileSync(generatedRs, rs);
  return messages.length;
}

// Scanning -----------------------------------------------------------------

const skipDirs = new Set([
  "node_modules",
  "dist",
  ".output",
  ".tanstack",
  "target",
  "docs",
]);
const webFile = /\.(tsx?)$/;
const ignoredWeb = /(\.test\.tsx?|\.d\.ts|routeTree\.gen\.ts|\.gen\.ts)$/;

export function filesUnder(path: string, kind: "web" | "desktop"): string[] {
  const absolute = join(root, path);
  if (!existsSync(absolute)) return [];
  if (statSync(absolute).isFile()) return [path];
  const out: string[] = [];
  for (const entry of readdirSync(absolute).sort()) {
    if (skipDirs.has(entry)) continue;
    const child = join(path, entry);
    if (statSync(join(root, child)).isDirectory())
      out.push(...filesUnder(child, kind));
    else if (
      kind === "web"
        ? webFile.test(entry) && !ignoredWeb.test(entry)
        : entry.endsWith(".rs") &&
          !/(^|\/)(mock|test)/.test(child) &&
          !/messages\.rs$/.test(entry)
    )
      out.push(child);
  }
  return out;
}

export type Located = (Finding | ReturnType<typeof extractRust>[number]) & {
  platform: "web" | "desktop";
};

/**
 * Where a Rust function's body starts and ends. Skips strings, characters
 * and comments, so a brace inside one does not count.
 */
export function rustFnSpan(source: string, name: string) {
  const match = new RegExp(`\\bfn\\s+${name}\\b`).exec(source);
  if (!match) return undefined;
  let i = source.indexOf("{", match.index);
  if (i === -1) return undefined;
  const start = i;
  let depth = 0;
  for (; i < source.length; i++) {
    const c = source[i];
    const next = source[i + 1];
    if (c === "/" && next === "/") i = source.indexOf("\n", i) - 1;
    else if (c === "/" && next === "*") i = source.indexOf("*/", i) + 1;
    else if (c === '"') {
      for (i++; i < source.length && source[i] !== '"'; i++)
        if (source[i] === "\\") i++;
    } else if (c === "'") {
      // A character literal ('x', '\n'), not a lifetime ('a).
      if (next === "\\") i = source.indexOf("'", i + 3);
      else if (source[i + 2] === "'") i += 2;
    } else if (c === "{") depth++;
    else if (c === "}" && --depth === 0) return { start, end: i + 1 };
    if (i < 0) return undefined;
  }
  return undefined;
}

/**
 * Like `scan`, for a path that may be `file.rs#function`: only that
 * function counts. A mixed file can then guard the part that is converted.
 */
export function scanScoped(path: string, platform: "web" | "desktop") {
  const [file, fn] = path.split("#") as [string, string | undefined];
  const found = scan([file], platform);
  if (!fn) return found;
  const source = readFileSync(join(root, file), "utf8");
  const span = rustFnSpan(source, fn);
  if (!span) throw new Error(`${path}: no function ${fn}`);
  return found.filter((f) => f.start >= span.start && f.start < span.end);
}

export function scan(paths: string[], platform: "web" | "desktop") {
  const out: Located[] = [];
  for (const path of paths) {
    for (const file of filesUnder(path, platform)) {
      const text = readFileSync(join(root, file), "utf8");
      const found =
        platform === "web" ? extractWeb(file, text) : extractRust(file, text);
      for (const item of found) out.push({ ...item, platform });
    }
  }
  return out;
}

// The check -----------------------------------------------------------------

/** Everything wrong with the catalogue and the converted areas. */
export function check() {
  const problems: string[] = [];
  let built: ReturnType<typeof generate> | undefined;
  try {
    built = generate();
  } catch (error) {
    problems.push(error instanceof Error ? error.message : String(error));
    return problems;
  }
  if (
    !existsSync(generatedTs) ||
    readFileSync(generatedTs, "utf8") !== built.ts
  )
    problems.push(
      "packages/i18n/src/generated.ts is stale: run `bun run i18n:generate`.",
    );
  if (
    !existsSync(generatedRs) ||
    readFileSync(generatedRs, "utf8") !== built.rs
  )
    problems.push(
      "apps/desktop/src/i18n/messages.rs is stale: run `bun run i18n:generate`.",
    );

  const converted = loadConverted();
  const areas = loadAreas();
  for (const [area, where] of Object.entries(converted.areas)) {
    const entries = areas[area];
    if (!entries) {
      problems.push(`Converted area "${area}" has no messages/${area}.json.`);
      continue;
    }
    for (const [platform, paths] of [
      ["web", where.web ?? []],
      ["desktop", where.desktop ?? []],
    ] as const) {
      for (const path of paths) {
        if (!existsSync(join(root, path.split("#")[0] as string))) {
          problems.push(`Converted path ${path} does not exist.`);
          continue;
        }
        let found: ReturnType<typeof scan>;
        try {
          found = scanScoped(path, platform);
        } catch (error) {
          problems.push(error instanceof Error ? error.message : String(error));
          continue;
        }
        for (const finding of found)
          problems.push(
            `${finding.file}:${finding.line}:${finding.column} hard-coded text "${finding.message}" in converted area "${area}": use a message key (bun run i18n extract ${path}).`,
          );
      }
    }
  }
  return problems;
}

// Rewriting -----------------------------------------------------------------

const umlauts: Record<string, string> = {
  ä: "ae",
  ö: "oe",
  ü: "ue",
  Ä: "Ae",
  Ö: "Oe",
  Ü: "Ue",
  ß: "ss",
};

export function keyFor(
  area: string,
  message: string,
  taken: Map<string, string>,
) {
  const words = message
    .replace(/\{\w+\}/g, " ")
    .replace(/[äöüÄÖÜß]/g, (c) => umlauts[c] ?? c)
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .split(/[^A-Za-z0-9]+/)
    .filter(Boolean)
    .slice(0, 4);
  let base = words
    .map((w, i) =>
      i ? w[0]?.toUpperCase() + w.slice(1).toLowerCase() : w.toLowerCase(),
    )
    .join("");
  if (!base || /^\d/.test(base)) base = `text${base}`;
  let key = `${area}.${base}`;
  for (let n = 2; taken.has(key) && taken.get(key) !== message; n++)
    key = `${area}.${base}${n}`;
  taken.set(key, message);
  return key;
}

export function convertFiles(
  paths: string[],
  platform: "web" | "desktop",
  area: string,
  write: boolean,
) {
  const catalogueFile = join(messagesDir, `${area}.json`);
  const catalogue: Record<string, Entry> = existsSync(catalogueFile)
    ? JSON.parse(readFileSync(catalogueFile, "utf8"))
    : {};
  const taken = new Map<string, string>(
    Object.entries(catalogue).map(([k, v]) => [k, v.de ?? v.en ?? ""]),
  );
  const notes: string[] = [];
  let count = 0;
  for (const path of paths) {
    for (const file of filesUnder(path, platform)) {
      const absolute = join(root, file);
      let text = readFileSync(absolute, "utf8");
      const found = (
        platform === "web" ? extractWeb(file, text) : extractRust(file, text)
      ) as (Finding & { manual?: string })[];
      const edits: { start: number; end: number; text: string }[] = [];
      const components = new Map<number, boolean>();
      let usesT = false;
      for (const item of found) {
        if (item.manual) {
          notes.push(
            `${file}:${item.line}: left as is (${item.manual}): "${item.message}"`,
          );
          continue;
        }
        const key = keyFor(area, item.message, taken);
        // A reused key keeps the entry it has, English included.
        catalogue[key] ??= { de: item.message };
        count++;
        if (platform === "web") {
          const call = Object.keys(item.values).length
            ? `t("${key}", { ${Object.entries(item.values)
                .map(([n, v]) => (n === v ? n : `${n}: ${v}`))
                .join(", ")} })`
            : `t("${key}")`;
          const replacement =
            item.wrap === "child" || item.wrap === "attribute"
              ? `{${call}}`
              : call;
          edits.push({ start: item.start, end: item.end, text: replacement });
          usesT = true;
          if (item.component && !item.component.hasT)
            components.set(item.component.bodyStart, true);
          else if (!item.component)
            notes.push(
              `${file}:${item.line}: \`t\` is not in scope here (module level or not a component): pass it in or turn the constant into a function.`,
            );
        } else {
          // Rust is not rewritten: a literal inside format!, println! or a
          // pattern must stay a literal, and only a person can tell which.
          notes.push(
            `${file}:${item.line}:${item.column}: "${item.message}" -> crate::i18n::messages::${rustName(key)}()`,
          );
        }
      }
      for (const bodyStart of components.keys())
        edits.push({
          start: bodyStart,
          end: bodyStart,
          text: "\n  const t = useT();",
        });
      if (platform === "web" && usesT && !/from "(\.\.?\/)+i18n"/.test(text)) {
        const importPath = relative(
          dirname(absolute),
          join(root, "apps/web/src/i18n"),
        ).replace(/\\/g, "/");
        const lastImport = [...text.matchAll(/^import[\s\S]*?;\n/gm)].pop();
        const at = lastImport
          ? (lastImport.index ?? 0) + lastImport[0].length
          : 0;
        edits.push({
          start: at,
          end: at,
          text: `import { useT } from "${importPath.startsWith(".") ? importPath : `./${importPath}`}";\n`,
        });
      }
      if (!edits.length) continue;
      edits.sort((a, b) => b.start - a.start || b.end - a.end);
      for (const e of edits)
        text = text.slice(0, e.start) + e.text + text.slice(e.end);
      if (write) writeFileSync(absolute, text);
    }
  }
  if (write && count) {
    writeFileSync(catalogueFile, `${JSON.stringify(catalogue, null, 2)}\n`);
    writeGenerated();
  }
  return { count, notes };
}

/** Rename a key in its catalogue and in every file that uses it. */
export function renameKey(from: string, to: string) {
  const area = from.split(".")[0] as string;
  if (to.split(".")[0] !== area) throw new Error("Keep the area prefix.");
  const file = join(messagesDir, `${area}.json`);
  const catalogue: Record<string, Entry> = JSON.parse(
    readFileSync(file, "utf8"),
  );
  if (!catalogue[from]) throw new Error(`No key ${from}.`);
  if (catalogue[to]) throw new Error(`${to} exists already.`);
  const renamed: Record<string, Entry> = {};
  for (const [key, value] of Object.entries(catalogue))
    renamed[key === from ? to : key] = value;
  writeFileSync(file, `${JSON.stringify(renamed, null, 2)}\n`);
  let files = 0;
  for (const [path, kind] of [
    ["apps/web/src", "web"],
    ["packages", "web"],
    ["apps/desktop/src", "desktop"],
  ] as const) {
    for (const source of filesUnder(path, kind)) {
      const absolute = join(root, source);
      const text = readFileSync(absolute, "utf8");
      const next =
        kind === "web"
          ? text.replaceAll(`"${from}"`, `"${to}"`)
          : text.replaceAll(
              `messages::${rustName(from)}(`,
              `messages::${rustName(to)}(`,
            );
      if (next !== text) {
        writeFileSync(absolute, next);
        files++;
      }
    }
  }
  writeGenerated();
  return files;
}
