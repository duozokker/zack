#!/usr/bin/env bun
import { relative } from "node:path";
import {
  check,
  convertFiles,
  loadConverted,
  renameKey,
  root,
  scan,
  scanScoped,
  writeGenerated,
} from "./tools.ts";

const usage = `bun run i18n <command>

  generate                          Rebuild generated.ts and messages.rs from messages/*.json.
  check                             The catalogue, the generated files and the converted areas.
  extract <path...> [--desktop] [--json]
                                    List user-facing text in web folders (or, with --desktop,
                                    Rust files), with file and line.
  convert <path...> --area <name> [--desktop] [--write]
                                    Web: rewrite those files to message keys and add the German
                                    text to messages/<name>.json. Desktop: add the German text
                                    and print, for each literal, the function to call; Rust is
                                    never rewritten. Without --write: a dry run.
  rename <old.key> <new.key>        Rename a key in the catalogue and in every file that uses it.
  report [--json]                   Count the remaining literals per area (web and desktop).
`;

const [command, ...rest] = process.argv.slice(2);
const flags = new Set(rest.filter((a) => a.startsWith("--")));
const positional: string[] = [];
let area = "";
for (let i = 0; i < rest.length; i++) {
  const a = rest[i] as string;
  if (a === "--area") area = rest[++i] ?? "";
  else if (!a.startsWith("--")) positional.push(a);
}
const platform = flags.has("--desktop") ? "desktop" : "web";

const web = ["apps/web/src"];
const desktop = ["apps/desktop/src"];

if (command === "generate") {
  console.log(`${writeGenerated()} messages generated.`);
} else if (command === "check") {
  const problems = check();
  for (const p of problems) console.error(p);
  if (problems.length) process.exit(1);
  console.log("i18n: catalogue, generated files and converted areas are fine.");
} else if (command === "extract") {
  if (!positional.length) throw new Error(usage);
  const findings = positional.flatMap((path) => scanScoped(path, platform));
  if (flags.has("--json"))
    console.log(
      JSON.stringify(
        findings.map(({ start: _s, end: _e, ...f }) => ({
          ...f,
          component: undefined,
        })),
        null,
        2,
      ),
    );
  else {
    for (const f of findings)
      console.log(
        `${f.file}:${f.line}:${f.column}  ${f.kind.padEnd(18)} ${JSON.stringify(f.message)}${"manual" in f && f.manual ? `   [${f.manual}]` : ""}`,
      );
    console.log(`\n${findings.length} literal(s).`);
  }
} else if (command === "convert") {
  if (!positional.length || !area) throw new Error(usage);
  const { count, notes } = convertFiles(
    positional,
    platform,
    area,
    flags.has("--write"),
  );
  for (const note of notes) console.log(note);
  console.log(
    flags.has("--write")
      ? `${count} message(s) added to messages/${area}.json${platform === "desktop" ? "; replace the literals above by hand" : ""}. Now write the English, then add the paths to packages/i18n/converted.json.`
      : `${count} literal(s) would be converted (dry run; add --write).`,
  );
} else if (command === "rename") {
  const [from, to] = positional;
  if (!from || !to) throw new Error(usage);
  console.log(`${renameKey(from, to)} file(s) updated.`);
} else if (command === "report") {
  const convertedPaths = new Set(
    Object.values(loadConverted().areas).flatMap((a) => [
      ...(a.web ?? []),
      ...(a.desktop ?? []),
    ]),
  );
  const rows = new Map<string, { web: number; desktop: number }>();
  const bump = (key: string, platformName: "web" | "desktop") => {
    const row = rows.get(key) ?? { web: 0, desktop: 0 };
    row[platformName]++;
    rows.set(key, row);
  };
  // `file.rs#function` guards one function of a mixed file.
  const scoped = new Set<string>();
  for (const path of convertedPaths)
    if (path.includes("#"))
      for (const f of scanScoped(path, "desktop"))
        scoped.add(`${f.file}:${f.line}:${f.column}`);
  const isConverted = (file: string, at = "") =>
    scoped.has(`${file}:${at}`) ||
    [...convertedPaths].some((p) => file === p || file.startsWith(`${p}/`));
  for (const f of scan(web, "web")) {
    if (isConverted(f.file, `${f.line}:${f.column}`)) continue;
    const parts = relative("apps/web/src", f.file).split("/");
    bump(
      parts.length > 1
        ? parts.slice(0, parts[0] === "routes" ? 2 : 1).join("/")
        : (parts[0] as string),
      "web",
    );
  }
  for (const f of scan(desktop, "desktop")) {
    if (isConverted(f.file, `${f.line}:${f.column}`)) continue;
    const parts = relative("apps/desktop/src", f.file).split("/");
    bump(
      `desktop/${parts.length > 1 ? parts.slice(0, 2).join("/") : parts[0]}`,
      "desktop",
    );
  }
  const sorted = [...rows.entries()].sort(
    (a, b) => b[1].web + b[1].desktop - (a[1].web + a[1].desktop),
  );
  if (flags.has("--json"))
    console.log(JSON.stringify(Object.fromEntries(sorted), null, 2));
  else {
    let total = 0;
    for (const [name, row] of sorted) {
      total += row.web + row.desktop;
      console.log(`${String(row.web + row.desktop).padStart(5)}  ${name}`);
    }
    console.log(
      `${String(total).padStart(5)}  total (outside converted areas)`,
    );
  }
} else {
  console.log(usage);
  process.exit(command ? 1 : 0);
}
void root;
