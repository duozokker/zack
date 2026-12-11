import { looksLikeText } from "./extract-web.ts";

/**
 * Finds the text people read in the desktop app's Rust code: string literals
 * that look like words. Skips test modules, comments, attributes, logging and
 * assertion macros, `const`/`static` items (those cannot call a message
 * function: change them to a function) and anything marked `i18n-ignore`.
 */
export type RustFinding = {
  file: string;
  line: number;
  column: number;
  kind: string;
  message: string;
  start: number;
  end: number;
  /** A `{}` format string, a `const`, a pattern: report only, never rewritten. */
  manual?: string;
};

const skipMacros = new Set([
  "println",
  "eprintln",
  "print",
  "eprint",
  "assert",
  "assert_eq",
  "assert_ne",
  "debug_assert",
  "debug_assert_eq",
  "panic",
  "unreachable",
  "todo",
  "unimplemented",
  "include_str",
  "include_bytes",
  "env",
  "concat",
  "stringify",
  "write",
  "writeln",
  "debug",
  "trace",
  "info",
  "warn",
  "error",
  "expect",
  "matches",
]);

type Token = {
  text: string;
  start: number;
  end: number;
  kind: "str" | "word" | "punct";
};

function lex(source: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  const n = source.length;
  while (i < n) {
    const c = source[i] as string;
    if (/\s/.test(c)) {
      i++;
    } else if (c === "/" && source[i + 1] === "/") {
      while (i < n && source[i] !== "\n") i++;
    } else if (c === "/" && source[i + 1] === "*") {
      let depth = 1;
      i += 2;
      while (i < n && depth) {
        if (source[i] === "/" && source[i + 1] === "*") {
          depth++;
          i += 2;
        } else if (source[i] === "*" && source[i + 1] === "/") {
          depth--;
          i += 2;
        } else i++;
      }
    } else if (
      c === "r" &&
      /^r#*"/.test(source.slice(i, i + 12)) &&
      !/\w/.test(source[i - 1] ?? " ")
    ) {
      const hashes = /^r(#*)"/.exec(source.slice(i, i + 12))?.[1] ?? "";
      const open = i + 2 + hashes.length - 1;
      const close = source.indexOf(`"${hashes}`, open + 1);
      const end = close === -1 ? n : close + 1 + hashes.length;
      tokens.push({
        text: source.slice(open + 1, close),
        start: i,
        end,
        kind: "str",
      });
      i = end;
    } else if (c === '"') {
      const start = i;
      i++;
      let text = "";
      while (i < n && source[i] !== '"') {
        if (source[i] === "\\") {
          const next = source[i + 1] as string;
          if (next === "\n") {
            i += 2;
            while (/\s/.test(source[i] ?? "x")) i++;
            continue;
          }
          const map: Record<string, string> = {
            n: "\n",
            t: "\t",
            '"': '"',
            "\\": "\\",
            "'": "'",
            r: "\r",
            "0": "\0",
          };
          if (next === "u") {
            const close = source.indexOf("}", i);
            text += String.fromCodePoint(
              Number.parseInt(source.slice(i + 3, close), 16),
            );
            i = close + 1;
            continue;
          }
          text += map[next] ?? next;
          i += 2;
        } else text += source[i++];
      }
      i++;
      tokens.push({ text, start, end: i, kind: "str" });
    } else if (c === "'") {
      // A char literal 'x' or '\n', otherwise a lifetime 'a.
      const m = /^'(\\.[^']*|[^\\'])'/.exec(source.slice(i, i + 12));
      if (m) i += m[0].length;
      else i++;
    } else if (/[A-Za-z_]/.test(c)) {
      const start = i;
      while (i < n && /\w/.test(source[i] as string)) i++;
      tokens.push({
        text: source.slice(start, i),
        start,
        end: i,
        kind: "word",
      });
    } else {
      tokens.push({ text: c, start: i, end: i + 1, kind: "punct" });
      i++;
    }
  }
  return tokens;
}

export function extractRust(file: string, source: string): RustFinding[] {
  const tokens = lex(source);
  const lines = source.split("\n");
  const lineStarts: number[] = [];
  let offset = 0;
  for (const line of lines) {
    lineStarts.push(offset);
    offset += line.length + 1;
  }
  const where = (pos: number) => {
    let low = 0;
    let high = lineStarts.length - 1;
    while (low < high) {
      const mid = (low + high + 1) >> 1;
      if ((lineStarts[mid] as number) <= pos) low = mid;
      else high = mid - 1;
    }
    return { line: low + 1, column: pos - (lineStarts[low] as number) + 1 };
  };

  // Ranges of `#[cfg(test)] mod ... { }`, `#[test] fn ... { }` and of attributes `#[...]`.
  const skip: [number, number][] = [];
  for (let i = 0; i < tokens.length; i++) {
    const tk = tokens[i] as Token;
    if (tk.text === "#") {
      let j = i + 1;
      if (tokens[j]?.text === "!") j++;
      if (tokens[j]?.text === "[") {
        let depth = 0;
        let k = j;
        for (; k < tokens.length; k++) {
          if (tokens[k]?.text === "[") depth++;
          if (tokens[k]?.text === "]" && --depth === 0) break;
        }
        const attr = source.slice(tk.start, tokens[k]?.end ?? tk.end);
        skip.push([tk.start, tokens[k]?.end ?? tk.end]);
        if (/cfg\s*\(\s*test\s*\)|^#\[\s*test\s*\]$/.test(attr)) {
          let m = k + 1;
          while (
            m < tokens.length &&
            tokens[m]?.text !== "{" &&
            tokens[m]?.text !== ";"
          )
            m++;
          if (tokens[m]?.text === "{") {
            let d = 0;
            for (; m < tokens.length; m++) {
              if (tokens[m]?.text === "{") d++;
              if (tokens[m]?.text === "}" && --d === 0) break;
            }
            skip.push([tk.start, tokens[m]?.end ?? source.length]);
          }
        }
        i = k;
      }
    }
  }
  const skipped = (pos: number) => skip.some(([a, b]) => pos >= a && pos < b);

  // Macro argument ranges that never reach a person.
  const quiet: [number, number][] = [];
  for (let i = 0; i < tokens.length - 2; i++) {
    const tk = tokens[i] as Token;
    if (
      tk.kind === "word" &&
      tokens[i + 1]?.text === "!" &&
      skipMacros.has(tk.text)
    ) {
      const open = tokens[i + 2];
      if (open && "([{".includes(open.text)) {
        let d = 0;
        for (let k = i + 2; k < tokens.length; k++) {
          if ("([{".includes(tokens[k]?.text ?? "x")) d++;
          if (")]}".includes(tokens[k]?.text ?? "x") && --d === 0) {
            quiet.push([tk.start, tokens[k]?.end ?? tk.end]);
            break;
          }
        }
      }
    }
    // .expect("...") messages are for developers.
    if (tk.text === "." && tokens[i + 1]?.text === "expect") {
      const open = tokens[i + 2];
      if (open?.text === "(" && tokens[i + 3])
        quiet.push([
          open.start,
          (tokens[i + 4] ?? (tokens[i + 3] as Token)).end,
        ]);
    }
  }
  const isQuiet = (pos: number) => quiet.some(([a, b]) => pos >= a && pos < b);

  const out: RustFinding[] = [];
  for (let i = 0; i < tokens.length; i++) {
    const tk = tokens[i] as Token;
    if (tk.kind !== "str" || skipped(tk.start) || isQuiet(tk.start)) continue;
    const { line, column } = where(tk.start);
    const text = tk.text;
    if (!looksLikeText(text.replace(/\{[^}]*\}/g, " "))) continue;
    // Strings in the middle of code, not words: paths, file names, ids.
    if (!/[\s]|^[A-ZÄÖÜ]|[äöüß]/.test(text.trim())) continue;
    if (/\.(png|jpg|svg|json|toml|txt|md|ttf|otf|woff2?)$/i.test(text))
      continue;
    // SVG markup (icons): tags and path data, never words.
    if (/^\s*<(g|path|svg|circle|rect)\b/.test(text)) continue;
    const before = `${lines[line - 1] ?? ""}`;
    if (/i18n-ignore/.test(before) || /i18n-ignore/.test(lines[line - 2] ?? ""))
      continue;
    // A `const NAME: &str = "..."` or a match pattern cannot call a function.
    let manual: string | undefined;
    const statement = source.slice(
      source.lastIndexOf("\n", tk.start - 1) + 1,
      tk.start,
    );
    if (/\b(const|static)\b[^=]*=\s*(&?\[?\s*\(?\s*)?$/.test(statement))
      manual = "const or static: make it a function";
    if (/\{[^}]*\}/.test(text))
      manual = "format string: write it with variables";
    if (
      /\|\s*$/.test(statement) ||
      /^\s*(=>|\|)/.test(source.slice(tk.end, tk.end + 8))
    )
      manual = "match pattern";
    out.push({
      file,
      line,
      column,
      kind: "string",
      message: text.replace(/[{}\\#]/g, "\\$&"),
      start: tk.start,
      end: tk.end,
      manual,
    });
  }
  return out;
}
