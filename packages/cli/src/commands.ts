import { readFile } from "node:fs/promises";
import type { ManifestEntry } from "@zack/core/contract";
import { docImportExample } from "@zack/core/rules";

export type Command = {
  path: string[];
  op: ManifestEntry;
  defaults?: Record<string, unknown>;
};

const shortcuts: Record<
  string,
  { name: string; defaults?: Record<string, unknown> }
> = {
  claim: { name: "task.claim" },
  next: { name: "task.next" },
  whoami: { name: "me" },
  add: { name: "task.create" },
  ls: { name: "task.list", defaults: { mine: true } },
  start: { name: "task.status", defaults: { status: "doing" } },
  done: { name: "task.status", defaults: { status: "done" } },
  todo: { name: "task.status", defaults: { status: "todo" } },
  backlog: { name: "task.status", defaults: { status: "backlog" } },
  trash: { name: "task.status", defaults: { status: "trash" } },
  comment: { name: "comment.add" },
  inbox: { name: "inbox.list" },
  "idea add": { name: "idea.create" },
};

export function commandTree(manifest: ManifestEntry[]): Command[] {
  const commands: Command[] = manifest.map((op) => ({
    path: op.name.replace(/^key\./, "keys.").split("."),
    op,
  }));
  for (const [command, { name, defaults }] of Object.entries(shortcuts)) {
    const op = manifest.find((entry) => entry.name === name);
    if (op) commands.push({ path: command.split(" "), op, defaults });
  }
  return commands.sort(
    (a, b) =>
      b.path.length - a.path.length ||
      a.path.join(" ").localeCompare(b.path.join(" ")),
  );
}

type Field = {
  type?: string;
  description?: string;
  format?: string;
  pattern?: string;
  enum?: string[];
  anyOf?: Field[];
  items?: Field;
};

export class Usage extends Error {}

/** Names that match a pattern may come as one list, A,B, as well as one flag each. */
function listValue(pattern: string | undefined, value: string) {
  if (!pattern || !value.includes(",")) return [value];
  const re = new RegExp(pattern, "u");
  const parts = value.split(",").map((part) => part.trim());
  return !re.test(value) && parts.every((part) => re.test(part))
    ? parts
    : [value];
}
const flags = (op: ManifestEntry) =>
  Object.entries((op.input.properties ?? {}) as Record<string, Field>).map(
    ([key, schema]) => ({
      key,
      schema,
      flag: key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`),
    }),
  );
export function commandFlags(command: Command) {
  return flags(command.op)
    .filter(({ key }) => !Object.hasOwn(command.defaults ?? {}, key))
    .map(({ flag }) => `--${flag}`)
    .concat(command.op.name === "time.export" ? ["--out"] : []);
}
function hasType(schema: Field, type: string): boolean {
  return (
    schema.type === type ||
    !!schema.anyOf?.some((variant) => hasType(variant, type))
  );
}
function fieldType(schema: Field): Field {
  return schema.type
    ? schema
    : (schema.anyOf?.find((value) => value.type === "array") ?? schema);
}
function decode(schema: Field, value: string) {
  if (value === "null" && hasType(schema, "null")) return null;
  if (hasType(schema, "boolean")) {
    if (value !== "true" && value !== "false")
      throw new Usage("Boolean flags take true or false.");
    return value === "true";
  }
  if (hasType(schema, "number") || hasType(schema, "integer")) {
    if (value.trim() && Number.isFinite(Number(value))) return Number(value);
    if (!hasType(schema, "string"))
      throw new Usage(`Expected a number, got "${value}".`);
  }
  return value;
}

const fileFields = ["bodyMd", "body", "text", "new", "statusText", "note"];
function fileField(op: ManifestEntry) {
  return fileFields.find((key) =>
    Object.hasOwn(op.input.properties ?? {}, key),
  );
}

const keyExamples: Record<string, string> = {
  bundle: "staging",
  name: "SPEECH_KEY",
  names: "SPEECH_KEY",
  variables: "SPEECH_KEY",
  purpose: '"Speech tests"',
  query: "orchard",
  person: "jonas",
  reason: '"Run the speech tests"',
  minutes: "30",
  maxMinutes: "30",
  to: "staging",
  members: "jonas",
  publicKey: '"ssh-ed25519 AAAA… jonas@laptop"',
};

function exampleValue(key: string, field: Field, op?: string): string {
  if (op?.startsWith("key.") && keyExamples[key]) return keyExamples[key];
  const example: Record<string, string> = {
    assignee: "alex",
    body: '"Check the tests"',
    baseCommit: "a".repeat(40),
    repo: "/path/to/repository",
    bodyMd: '"# Notes"',
    id: "Z-12",
    handle: "alex",
    client: '"Example Client"',
    tag: "release",
    name: '"Team wiki"',
    new: '"updated text"',
    note: '"bun run test passed"',
    old: '"original text"',
    project: "team",
    query: '"release notes"',
    reason: '"Still needed"',
    slug: "team",
    text: '"Run the checks"',
    title: '"Run the checks"',
    to: "Z-13",
  };
  const variant = field.anyOf?.find((value) => value.type !== "null") ?? field;
  if (variant.pattern?.includes("asset|project|idea"))
    return key === "to" ? "project:partner" : "project:team";
  if (variant.pattern?.includes("[01]")) return "09:30";
  if (variant.format === "uuid") return "730c3964-72e8-47d7-af09-6d506f6e8dde";
  if (variant.format === "date-time") return "2026-12-07T10:00:00Z";
  if (variant.format === "date") return "2026-12-08";
  const sample =
    variant.enum?.[0] ??
    (variant.type === "integer" ? "1" : example[key]) ??
    '"value"';
  return variant.type === "boolean" ? "true" : sample;
}

export function commandExample(command: Command) {
  const values = flags(command.op);
  const positionals = (command.op.cli.positional ?? []).filter(
    (key) => !Object.hasOwn(command.defaults ?? {}, key),
  );
  const required = values.filter(
    ({ key }) =>
      !Object.hasOwn(command.defaults ?? {}, key) &&
      command.op.input.required?.includes(key),
  );
  // Positions fill in order: once an optional one is left out (the slug of
  // project.create), later required values go in as flags, or the parser
  // would read them into the earlier position.
  const gap = positionals.findIndex(
    (key) => !required.some((field) => field.key === key),
  );
  const placed = gap === -1 ? positionals : positionals.slice(0, gap);
  const positionValues = placed.flatMap((key) => {
    const position = required.find((field) => field.key === key);
    return position
      ? [exampleValue(key, position.schema, command.op.name)]
      : [];
  });
  const flagValues = required
    .filter(({ key }) => !placed.includes(key))
    .flatMap(({ key, flag, schema }) => [
      `--${flag}`,
      exampleValue(key, schema, command.op.name),
    ]);
  const preview =
    command.op.kind === "destructive" &&
    values.some(({ key }) => key === "dryRun");
  return [
    "zack",
    ...command.path,
    ...positionValues,
    ...flagValues,
    ...(preview ? ["--dry-run"] : []),
  ].join(" ");
}

export function commandUsage(command: Command) {
  const name = command.path.join(" ");
  const positionals = new Set(command.op.cli.positional);
  const fields = flags(command.op).filter(
    ({ key }) => !Object.hasOwn(command.defaults ?? {}, key),
  );
  const parts = [
    ...[...positionals].flatMap((key) =>
      fields.filter((field) => field.key === key),
    ),
    ...fields.filter(({ key }) => !positionals.has(key)),
  ].map(({ key, flag, schema }) => {
    const arg = positionals.has(key)
      ? `<${key}>`
      : `--${flag}${hasType(schema, "boolean") ? "" : ` <${key}>`}`;
    return command.op.input.required?.includes(key) ? arg : `[${arg}]`;
  });
  return [
    name,
    ...parts,
    ...(command.op.name === "time.export" ? ["[--out <file|->]"] : []),
    "[--json]",
  ].join(" ");
}

export function printHelp(commands: Command[], prefix: string[] = []) {
  const listing = commands.filter((cmd) =>
    prefix.every((part, index) => part === cmd.path[index]),
  );
  const exact = listing.find((cmd) => cmd.path.length === prefix.length);
  const descendants = listing.filter((cmd) => cmd.path.length > prefix.length);
  if (exact) {
    const fields = flags(exact.op).filter(
      ({ key }) => !Object.hasOwn(exact.defaults ?? {}, key),
    );
    const positional =
      exact.op.cli.positional?.filter((key) =>
        fields.some((field) => field.key === key),
      ) ?? [];
    const suffix = positional
      .map((key) =>
        exact.op.input.required?.includes(key) ? ` <${key}>` : ` [${key}]`,
      )
      .join("");
    console.log(`Usage: zack ${prefix.join(" ")}${suffix} [flags]
${exact.op.summary}
`);
    for (const { key, schema, flag } of fields) {
      console.log(
        `  --${flag}${hasType(schema, "boolean") ? "" : " <value>"}  ${schema.description ?? ""}${exact.op.input.required?.includes(key) ? " (required)" : ""}`,
      );
    }
    if (exact.op.name === "time.export")
      console.log("  --out <file|->  Download the generated file.");
    const field = fileField(exact.op);
    if (field)
      console.log(`  -F <file|->  Read ${field} from a file or stdin.`);
    console.log(`  --input <json|->  Send a JSON object; - reads stdin.
  --json  Print the JSON envelope.`);
    const example =
      exact.path.join(" ") === "done"
        ? 'zack done Z-12 --note "bun run test passed"'
        : commandExample(exact);
    console.log(`
Example: ${example}`);
  } else
    console.log(
      `Usage: zack ${prefix.length ? `${prefix.join(" ")} ` : ""}<command> [flags]`,
    );
  for (const command of descendants)
    console.log(`  ${command.path.join(" ")}  ${command.op.summary}`);
  if (!exact && !descendants.length)
    throw new Usage("Unknown command. Run zack --help.");
}

export function parseInput(
  command: Command,
  args: string[],
  stdin: () => Promise<string>,
) {
  const fields = flags(command.op);
  const positionals = command.op.cli.positional ?? [];
  const input: Record<string, unknown> = Object.assign(
    Object.create(null),
    command.defaults,
  );
  const positionalValues: string[] = [];
  let outputJson = false;
  let out: string | undefined;
  let json: string | undefined;
  let file: string | undefined;
  let flagsEnded = false;
  let providedFlags = false;
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (!flagsEnded && arg === "--") {
      flagsEnded = true;
      continue;
    }
    if (!flagsEnded && arg === "-F") {
      file = args[++i];
      if (!file || file.startsWith("--"))
        throw new Usage("-F needs a file or - for stdin.");
      providedFlags = true;
      continue;
    }
    if (flagsEnded || !arg.startsWith("--")) {
      positionalValues.push(arg);
      continue;
    }
    const equals = arg.indexOf("=");
    const token = equals < 0 ? arg.slice(2) : arg.slice(2, equals);
    const attached = equals < 0 ? undefined : arg.slice(equals + 1);
    const next = () => {
      if (attached !== undefined) return attached;
      if (args[i + 1] === undefined || args[i + 1].startsWith("--"))
        throw new Usage(`--${token} needs a value.`);
      return args[++i];
    };
    if (token === "out" && command.op.name === "time.export") {
      out = next();
      if (out === "") throw new Usage("--out needs a file or - for stdout.");
      continue;
    }
    if (token === "json") {
      outputJson = true;
      continue;
    }
    if (token === "input") {
      json = next();
      continue;
    }

    const negate = token.startsWith("no-");
    const field = fields.find(
      ({ flag }) => flag === (negate ? token.slice(3) : token),
    );
    if (!field || Object.hasOwn(command.defaults ?? {}, field.key))
      throw new Usage(`Unknown flag --${token}.`);
    const { key, schema } = field;
    if (hasType(schema, "boolean")) {
      if (attached !== undefined) input[key] = decode(schema, attached);
      else if (!negate && /^(true|false)$/.test(args[i + 1] ?? ""))
        input[key] = decode(schema, next());
      else input[key] = !negate;
    } else {
      if (negate) throw new Usage(`Unknown flag --${token}.`);
      const array = fieldType(schema);
      if (array.type === "array") {
        const value = next();
        if (value === "null" && hasType(schema, "null")) input[key] = null;
        else
          input[key] = [
            ...(Array.isArray(input[key]) ? input[key] : []),
            ...listValue(array.items?.pattern, value).map((item) =>
              decode(array.items ?? {}, item),
            ),
          ];
      } else input[key] = decode(schema, next());
    }
    providedFlags = true;
  }
  return (async () => {
    if (json !== undefined) {
      // doc import takes --input only: each refusal shows the form it takes.
      const form =
        command.op.name === "doc.import"
          ? ` Example: ${docImportExample()}`
          : "";
      if (providedFlags || positionalValues.length)
        throw new Usage(
          `Supply --input by itself or use flags and positionals.${form}`,
        );
      const text = json === "-" ? await stdin() : json;
      let data: unknown;
      try {
        data = JSON.parse(text);
      } catch {
        throw new Usage(`Invalid JSON input.${form}`);
      }
      if (!data || typeof data !== "object" || Array.isArray(data))
        throw new Usage(`JSON input must be an object.${form}`);
      return { input: { ...data, ...command.defaults }, outputJson, out };
    }
    if (command.op.name === "key.request" && positionalValues.length > 1) {
      if (input.name !== undefined || input.names !== undefined)
        throw new Usage(
          "Supply key names together as positionals or with --names.",
        );
      input.names = positionalValues.splice(0);
    }
    const available = positionals.filter((key) => !Object.hasOwn(input, key));
    for (const [i, value] of positionalValues.entries()) {
      const field = fields.find(({ key }) => key === available[i]);
      if (!field) throw new Usage(`Unexpected argument "${value}".`);
      input[field.key] = decode(field.schema, value);
    }
    const target = fileField(command.op);
    if (file !== undefined) {
      if (!target) throw new Usage("This command has no text field for -F.");
      if (Object.hasOwn(input, target))
        throw new Usage(`Use -F or supply ${target} directly.`);
      try {
        input[target] =
          file === "-" ? await stdin() : await readFile(file, "utf8");
      } catch {
        throw new Usage("Cannot read the text file. Check its path and size.");
      }
    } else if (target && input[target] === "-") input[target] = await stdin();
    const missing = (command.op.cli.positional ?? []).find(
      (key) =>
        command.op.input.required?.includes(key) &&
        !Object.hasOwn(input, key) &&
        !Object.hasOwn(command.defaults ?? {}, key),
    );
    if (missing)
      throw new Usage(
        `Missing <${missing}>. Usage: zack ${commandUsage(command)}`,
      );
    return { input, outputJson, out };
  })();
}
