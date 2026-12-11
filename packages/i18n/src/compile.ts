import { type Language, languages } from "./languages.ts";
import {
  MessageError,
  type Node,
  type ParamKind,
  params,
  parse,
} from "./message.ts";

/** `{ "login.title": { en: "Sign in", de: "Anmelden" } }`, one file per area. */
export type Entry = Partial<Record<Language, string>>;
export type Catalogue = Map<string, Entry>;

const keyPattern = /^[a-z][a-zA-Z0-9]*(\.[a-zA-Z0-9]+)+$/;

export type Compiled = {
  key: string;
  area: string;
  texts: Record<Language, string>;
  nodes: Record<Language, Node[]>;
  params: Map<string, ParamKind>;
};

export function rustName(key: string) {
  return key
    .replace(/\./g, "_")
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .toLowerCase();
}

/** The distinct selector sets used by each select argument, including nested selects. */
function selectBranches(nodes: Node[]) {
  const signatures = new Set<string>();
  function visit(parts: Node[]) {
    for (const node of parts) {
      if (node.type !== "plural" && node.type !== "select") continue;
      if (node.type === "select")
        signatures.add(
          JSON.stringify([
            node.name,
            node.branches.map(({ selector }) => selector).sort(),
          ]),
        );
      for (const branch of node.branches) visit(branch.body);
    }
  }
  visit(nodes);
  return [...signatures].sort();
}

/** Parse and check every message; throws one error naming every problem. */
export function compile(areas: Record<string, Record<string, Entry>>) {
  const problems: string[] = [];
  const out = new Map<string, Compiled>();
  const rust = new Map<string, string>();
  for (const [area, entries] of Object.entries(areas)) {
    for (const [key, entry] of Object.entries(entries)) {
      const where = `messages/${area}.json "${key}"`;
      if (!keyPattern.test(key)) {
        problems.push(`${where}: keys look like area.camelCaseName`);
        continue;
      }
      if (key.split(".")[0] !== area) {
        problems.push(`${where}: key must start with "${area}."`);
        continue;
      }
      if (out.has(key)) {
        problems.push(`${where}: defined twice`);
        continue;
      }
      const name = rustName(key);
      const explicitLanguageName = `${name}_in`;
      const clash = rust.get(name) ?? rust.get(explicitLanguageName);
      if (clash) {
        problems.push(`${where}: Rust name clashes with "${clash}"`);
        continue;
      }
      rust.set(name, key);
      rust.set(explicitLanguageName, key);
      const missing = languages.filter(
        (language) =>
          typeof entry[language] !== "string" || !entry[language]?.trim(),
      );
      for (const language of missing)
        problems.push(`${where}: no text for ${language}`);
      for (const extra of Object.keys(entry))
        if (!(languages as readonly string[]).includes(extra))
          problems.push(`${where}: unknown language "${extra}"`);
      if (missing.length) continue;
      const texts = entry as Record<Language, string>;
      const nodes = {} as Record<Language, Node[]>;
      let baseline: Map<string, ParamKind> | undefined;
      let baselineBranches: string[] | undefined;
      let ok = true;
      for (const language of languages) {
        try {
          nodes[language] = parse(texts[language]);
          const signature = params(nodes[language]);
          const branches = selectBranches(nodes[language]);
          if (baseline) {
            for (const name of new Set([
              ...baseline.keys(),
              ...signature.keys(),
            ]))
              if (baseline.get(name) !== signature.get(name))
                throw new MessageError(
                  `placeholder "${name}" differs between languages`,
                );
            if (JSON.stringify(baselineBranches) !== JSON.stringify(branches))
              throw new MessageError(
                "select branches differ between languages",
              );
          } else {
            baseline = signature;
            baselineBranches = branches;
          }
        } catch (error) {
          ok = false;
          problems.push(
            `${where} (${language}): ${error instanceof Error ? error.message : error}`,
          );
        }
      }
      if (ok && baseline)
        out.set(key, { key, area, texts, nodes, params: baseline });
    }
  }
  if (problems.length) throw new MessageError(problems.join("\n"));
  return [...out.values()].sort((a, b) => (a.key < b.key ? -1 : 1));
}

/** The text of a message without variables, with its escapes decoded. */
function plainText(nodes: Node[]) {
  return nodes.map((node) => (node.type === "text" ? node.value : "")).join("");
}

/** A Rust-safe name for a variable: never a keyword, `l` or `int`. */
const rustVar = (name: string) => `v_${name}`;

// TypeScript ---------------------------------------------------------------

const tsText = (value: string) => value.replace(/[`\\$]/g, "\\$&");

function tsExpr(nodes: Node[], plural?: string): string {
  const parts = nodes.map((node) => {
    switch (node.type) {
      case "text":
        return tsText(node.value);
      case "arg":
        return `\${p.${node.name}}`;
      case "number":
        return `\${h.num(p.${plural})}`;
      default: {
        const fn = node.type === "plural" ? "plural" : "select";
        const branches = node.branches
          .map(
            (b) =>
              `${JSON.stringify(b.selector)}: \`${tsExpr(b.body, node.type === "plural" ? node.name : plural)}\``,
          )
          .join(", ");
        return `\${h.${fn}(p.${node.name}, { ${branches} })}`;
      }
    }
  });
  return parts.join("");
}

function tsType(compiled: Compiled) {
  return `{ ${[...compiled.params]
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .map(
      ([name, kind]) =>
        `${name}: ${kind === "number" ? "number" : kind === "select" ? "string" : "string | number"}`,
    )
    .join("; ")} }`;
}

export function emitTypeScript(messages: Compiled[]) {
  const lines = [
    "// Generated by `bun run i18n:generate` from packages/i18n/messages. Do not edit.",
    'import type { Helpers } from "./runtime.ts";',
    "",
  ];
  for (const language of languages) {
    lines.push(`export const ${language} = (h: Helpers) => ({`);
    for (const m of messages) {
      const text = m.nodes[language];
      if (!m.params.size) {
        lines.push(
          `  ${JSON.stringify(m.key)}: ${JSON.stringify(plainText(text))},`,
        );
      } else {
        lines.push(
          `  ${JSON.stringify(m.key)}: (p: ${tsType(m)}) => \`${tsExpr(text)}\`,`,
        );
      }
    }
    lines.push("});", "");
  }
  return lines.join("\n");
}

// Rust ----------------------------------------------------------------------

const rustText = (value: string) => JSON.stringify(value);

function rustParts(nodes: Node[], plural?: string): string[] {
  if (!nodes.length) return ["String::new()"];
  return nodes.map((node) => {
    switch (node.type) {
      case "text":
        return `${rustText(node.value)}.to_string()`;
      case "arg":
        return `${rustVar(node.name)}.to_string()`;
      case "number":
        return `int(l, ${rustVar(plural as string)})`;
      case "plural": {
        const arms: string[] = [];
        const exact = node.branches.filter((b) => b.selector.startsWith("="));
        const one = node.branches.find((b) => b.selector === "one");
        const other = node.branches.find((b) => b.selector === "other");
        const body = (b: { body: Node[] } | undefined) =>
          `[${rustParts(b?.body ?? [], node.name).join(", ")}].concat()`;
        for (const b of exact)
          arms.push(
            `if ${rustVar(node.name)} == ${b.selector.slice(1)} { ${body(b)} }`,
          );
        // 1 and -1, as `Intl.PluralRules` has it for English and German.
        if (one)
          arms.push(`if ${rustVar(node.name)}.abs() == 1 { ${body(one)} }`);
        // Only `other`: the body itself, as `{ { … } }` is an unused-braces warning.
        if (!arms.length) return body(other);
        return `{ ${arms.join(" else ")} else { ${body(other)} } }`;
      }
      default: {
        const arms = node.branches
          .filter((b) => b.selector !== "other")
          .map(
            (b) =>
              `${rustText(b.selector)} => [${rustParts(b.body, plural).join(", ")}].concat(),`,
          );
        const other = node.branches.find((b) => b.selector === "other");
        return `match ${rustVar(node.name)} { ${arms.join(" ")} _ => [${rustParts(other?.body ?? [], plural).join(", ")}].concat() }`;
      }
    }
  });
}

export function emitRust(messages: Compiled[]) {
  const lines = [
    "// Generated by `bun run i18n:generate` from packages/i18n/messages. Do not edit.",
    "// `name()` answers in the current language, `name_in(lang)` in a given one.",
    "use super::{Lang, int, lang};",
    "",
  ];
  for (const m of messages) {
    const name = rustName(m.key);
    if (!m.params.size) {
      const arms = languages
        .map(
          (l) =>
            `Lang::${l[0]?.toUpperCase()}${l.slice(1)} => ${rustText(plainText(m.nodes[l]))}`,
        )
        .join(", ");
      lines.push(
        `pub fn ${name}_in(l: Lang) -> &'static str { match l { ${arms} } }`,
        `pub fn ${name}() -> &'static str { ${name}_in(lang()) }`,
      );
    } else {
      const sorted = [...m.params].sort(([a], [b]) => (a < b ? -1 : 1));
      const generics = sorted
        .filter(([, k]) => k === "plain")
        .map((_, i) => `T${i}`);
      let g = 0;
      const argTypes = sorted.map(([n, k]) => {
        const type =
          k === "number" ? "i64" : k === "select" ? "&str" : `T${g++}`;
        return `${rustVar(n)}: ${type}`;
      });
      const bound = generics.length
        ? `<${generics.map((t) => `${t}: std::fmt::Display`).join(", ")}>`
        : "";
      const call = sorted.map(([n]) => rustVar(n)).join(", ");
      const arms = languages
        .map(
          (l) =>
            `Lang::${l[0]?.toUpperCase()}${l.slice(1)} => [${rustParts(m.nodes[l]).join(", ")}].concat()`,
        )
        .join(", ");
      lines.push(
        `#[allow(unused_variables)]`,
        `pub fn ${name}_in${bound}(l: Lang, ${argTypes.join(", ")}) -> String { match l { ${arms} } }`,
        `pub fn ${name}${bound}(${argTypes.join(", ")}) -> String { ${name}_in(lang(), ${call}) }`,
      );
    }
  }
  return `${lines.join("\n")}\n`;
}
