import { fieldLimits } from "./text-limits.ts";

/** A name as the server stores it: SPEECH_KEY. */
export const keyName = /^[A-Z][A-Z0-9_]{0,79}$/;

export type EnvBlock = {
  entries: { name: string; value: string }[];
  /** Lines that look like NAME=… but whose name the server would refuse. */
  invalid: string[];
  /** Valid names whose value ended up empty (blank or comment-only). */
  empty: string[];
};

function stripUnquotedComment(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("#")) return "";
  // An unquoted value ends at a `#` preceded by whitespace; `#` inside a token stays.
  return trimmed.replace(/\s+#.*$/, "");
}

function unquoteClosing(body: string, quote: string): string | null {
  for (let idx = 0; idx < body.length; idx++) {
    if (quote === '"' && body[idx] === "\\") {
      idx++;
      continue;
    }
    if (body[idx] === quote) {
      const rest = body.slice(idx + 1).trim();
      if (!rest || rest.startsWith("#")) return body.slice(0, idx);
    }
  }
  return null;
}

/**
 * Reads an `.env` block: `NAME=value` lines, optional `export`, quotes
 * (single, double or backtick; may span lines), comments and blank lines.
 * An unquoted value starting with `#` or followed by whitespace + `#` ends
 * there; `#` inside a token (`abc#def`) or inside quotes stays part of the
 * value. Lines whose value ends up empty are recorded in `empty` and never
 * returned in `entries`. Later lines for the same name win.
 */
export function parseEnvBlock(text: string): EnvBlock {
  const entries: EnvBlock["entries"] = [];
  const invalid: string[] = [];
  const empty: string[] = [];
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line || line.startsWith("#")) continue;
    const match = /^(?:export\s+)?([A-Za-z_][A-Za-z0-9_.-]*)\s*=(.*)$/.exec(
      line,
    );
    if (!match) continue;
    const [, name, rawRest] = match;
    const rest = rawRest.trimStart();
    let value: string;
    const quote = rest[0];
    if (quote === '"' || quote === "'" || quote === "`") {
      let body = rest.slice(1);
      let closed = unquoteClosing(body, quote);
      while (closed === null && i + 1 < lines.length) {
        body += `\n${lines[++i]}`;
        closed = unquoteClosing(body, quote);
      }
      value = closed ?? body;
      if (quote === '"') value = value.replace(/\\n/g, "\n");
    } else {
      value = stripUnquotedComment(rest);
    }
    if (!keyName.test(name)) {
      if (!invalid.includes(name)) invalid.push(name);
      continue;
    }
    const existing = entries.findIndex((entry) => entry.name === name);
    if (existing >= 0) entries.splice(existing, 1);
    const prevEmpty = empty.indexOf(name);
    if (prevEmpty >= 0) empty.splice(prevEmpty, 1);
    if (!value.length) empty.push(name);
    else entries.push({ name, value });
  }
  return { entries, invalid, empty };
}

/** Whether pasted text is a block of several variables rather than one value. */
export function isEnvBlock(text: string) {
  const { entries, invalid, empty } = parseEnvBlock(text);
  const found = entries.length + invalid.length + empty.length;
  return found > 1 || /\n/.test(text.trim())
    ? found > 0
    : /^(?:export\s+)?[A-Z][A-Z0-9_]*=/.test(text.trim());
}

/** What a person types as a name, the way it is stored: "speech api key" → SPEECH_API_KEY. */
export function normalizeName(text: string) {
  return text
    .trim()
    .toUpperCase()
    .replace(/[^A-Z0-9_]+/g, "_")
    .replace(/^_+/, "")
    .slice(0, 80);
}

/** A bundle name from words: "Staging Server" → staging-server. */
export function bundleSlug(text: string) {
  return text
    .trim()
    .toLowerCase()
    .replace(/ä/g, "ae")
    .replace(/ö/g, "oe")
    .replace(/ü/g, "ue")
    .replace(/ß/g, "ss")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, fieldLimits.slug);
}
