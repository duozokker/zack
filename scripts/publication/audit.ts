/**
 * Audits a tree before it becomes public.
 *
 *   bun run publish:audit [dir] [--show] [--json <file>]
 *
 * Without a directory: in the private repository it exports HEAD into a
 * temporary directory (see export.ts) and audits that; in the public tree it
 * audits the clean checkout in place. With a directory it audits every file
 * in it (or every tracked file, when it is a Git checkout). The audit never
 * writes into the tree it reads; conversions go to a temporary directory.
 *
 * Checks: secrets (gitleaks); the private list, in text, paths, OCR output,
 * metadata and the raw bytes of every file; OCR of every image, every frame
 * of an animation and every rendered SVG; metadata in images and sound;
 * e-mail addresses and hosts outside the allow-list, in text, OCR output and
 * metadata alike; home paths of real accounts; a manifest that still
 * describes the development repository; mentions of and links to files the
 * export leaves out; files no reader understands unless reviewed by hash;
 * dependency licences; third-party assets without a notice; generated
 * notices that no longer match the lockfiles; large files; and the workflows
 * (actionlint, and GitHub-hosted runners only).
 *
 * Findings name the file, the line and the kind. The matched text is printed
 * only with --show, so the output can be pasted into a pull request.
 *
 * Environment:
 *   ZACK_PUBLICATION_NAMES  private list(s), separated by ":". One entry per
 *                           line: a literal (a person, organisation, place,
 *                           host, slug) or `re:<pattern>` for a marker whose
 *                           spelling would itself reveal something, such as a
 *                           runner label. Never commit them. Without it the
 *                           check is skipped and the report says so.
 *   GITLEAKS, TESSERACT, ACTIONLINT, CARGO, FFMPEG, RESVG
 *                           tool paths when they are not on PATH.
 *   ZACK_OCR_LANG           tesseract languages, default "eng".
 */
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  appendFileSync,
  existsSync,
  lstatSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { isIPv4, isIPv6 } from "node:net";
import { availableParallelism, homedir, tmpdir } from "node:os";
import {
  basename,
  delimiter,
  dirname,
  extname,
  join,
  posix,
  resolve,
  sep,
} from "node:path";
import {
  git,
  globsOf,
  isExport,
  type Manifest,
  manifestPath,
  matcher,
  parseManifest,
  plan,
  repoRoot,
  requireCleanTree,
  writeTree,
} from "./export.ts";
import {
  composedWebpFrames,
  fontStrings,
  iconStreams,
  imageFormat,
  imageMetadata,
  isAnimated,
  wavMetadata,
  webpAnimation,
} from "./media.ts";
import { declaredLicence, javascriptLock, notices } from "./notices.ts";

export type Finding = {
  check: string;
  /** The path, with any private-list entry in it replaced by its number. */
  file: string;
  line?: number;
  detail: string;
  /** The matched text; printed only with --show. */
  match?: string;
  /** Path and detail before redaction; printed only with --show. */
  unredacted?: { file: string; detail: string };
};

export type Report = {
  dir: string;
  /** The directory before redaction; printed only with --show. */
  unredacted?: { dir: string };
  counts: Record<string, number>;
  scanned: Record<string, number>;
  skipped: string[];
  findings: Finding[];
};

export const checks = [
  "files",
  "secrets",
  "names",
  "ocr",
  "metadata",
  "email",
  "hosts",
  "markers",
  "private-only",
  "links",
  "licences",
  "assets",
  "notices",
  "large",
  "workflows",
];

const imageExtensions = new Set([
  ".png",
  ".jpg",
  ".jpeg",
  ".webp",
  ".gif",
  ".bmp",
  ".tif",
  ".tiff",
  ".ico",
  ".apng",
  ".avif",
  ".heic",
]);
const fontExtensions = new Set([".ttf", ".otf"]);
const codeExtensions = new Set([
  ".ts",
  ".tsx",
  ".mts",
  ".cts",
  ".js",
  ".mjs",
  ".cjs",
  ".jsx",
  ".rs",
  ".py",
  ".css",
  ".html",
  ".sql",
]);

/** Files whose host names point at machines a deployment talks to. */
function configFile(file: string) {
  const name = basename(file).toLowerCase();
  return (
    /\.(ya?ml|toml|ini|conf|cfg|env|service|plist)$/.test(name) ||
    /^(\.env(\..*)?|dockerfile.*|compose.*|containerfile.*)$/.test(name)
  );
}

// ---------------------------------------------------------------- names

/**
 * One spelling for every way a name is written: case, accents, umlauts and
 * their transliterations, typographic dashes and apostrophes, and the
 * invisible characters (soft hyphen, zero-width space) that can sit inside a
 * word.
 */
export function canon(s: string) {
  return s
    .normalize("NFKD")
    .replace(/[­​-‍⁠﻿]/g, "")
    .replace(/\p{M}/gu, "")
    .replace(/[‐-―−]/g, "-")
    .replace(/[‘’‛ʼ`]/g, "'")
    .toLowerCase()
    .replace(/ß/g, "ss")
    .replace(/[øœ]/g, "o")
    .replace(/æ/g, "a")
    .replace(/ł/g, "l")
    .replace(/đ/g, "d")
    .replace(/ae/g, "a")
    .replace(/oe/g, "o")
    .replace(/ue/g, "u");
}

/** What may stand between the words of a name, any number of times: `t. hartwig`, `toni-hartwig`, `toni/hartwig`, `o'brien`. */
const joiners = "\\s_.\\-/+'·";
const joinerRun = `[${joiners}]*`;
/** A line break of the text, or an escaped one (`\n` in a string): what a bare initial may not cross. */
const lineBreak = "\u2028";
/** Put after a digit that a capital follows, so the camelCase split keeps `17B` apart from an initial. */
const digitMark = "\u2063";

/** Splits camelCase so `toniHartwig` reads as `toni Hartwig`. */
function splitCamel(line: string) {
  return line
    .replace(/([\p{Ll}\p{N}])(\p{Lu})/gu, "$1 $2")
    .replace(/(\p{Lu})(\p{Lu}\p{Ll})/gu, "$1 $2");
}

/** A piece that reads as words: every run of letters, camelCase split, has two or more. Random base64 has single letters. */
function wordLike(piece: string) {
  return splitCamel(piece)
    .split(/[^\p{L}]+/u)
    .every((run) => run.length !== 1);
}

/**
 * Hashes and base64 cannot hold a name, but would let short entries match by
 * chance; they are blanked. A mixed-case run with digits is cut at `/`, `+`
 * and `=` first, and only its pieces that do not read as words are blanked,
 * so a path such as `Name/Reports2024/x` keeps its segments.
 */
function withoutHashes(line: string) {
  return line
    .replace(/[A-Za-z0-9+/=]{32,}/g, (run) =>
      /\d/.test(run) && /[a-z]/.test(run) && /[A-Z]/.test(run)
        ? run
            .split(/([+/=]+)/)
            .map((piece, i) => (i % 2 === 1 || wordLike(piece) ? piece : " "))
            .join("")
        : run,
    )
    .replace(/\b[0-9a-f]{32,}\b/g, " ");
}

/** Named entities a name may be stored with; separators and quotes by their role only. */
const entities: Record<string, string> = {
  amp: "&",
  lt: "<",
  gt: ">",
  shy: "",
  szlig: "ß",
  aelig: "æ",
};
for (const [names, as] of [
  ["nbsp ensp emsp thinsp ndash mdash hyphen minus middot", " "],
  ["apos lsquo rsquo sbquo", "'"],
  ["quot ldquo rdquo bdquo", '"'],
])
  for (const name of names.split(" ")) entities[name] = as;
const accents: Record<string, string> = {
  uml: "̈",
  acute: "́",
  grave: "̀",
  circ: "̂",
  tilde: "̃",
  ring: "̊",
  cedil: "̧",
  slash: "̸",
  caron: "̌",
};
function codePoint(n: number) {
  return n > 0 && n <= 0x10ffff ? String.fromCodePoint(n) : " ";
}

/** Percent escapes as UTF-8, sequence by sequence: an invalid one stays as it is and the rest still decode. */
function percentDecoded(run: string) {
  const bytes = (run.match(/%[0-9a-f]{2}/gi) ?? []).map((h) =>
    Number.parseInt(h.slice(1), 16),
  );
  let out = "";
  for (let i = 0; i < bytes.length; ) {
    const b = bytes[i];
    const size =
      b < 0x80 ? 1 : b >= 0xf0 ? 4 : b >= 0xe0 ? 3 : b >= 0xc2 ? 2 : 0;
    try {
      if (size === 0) throw new Error();
      out += new TextDecoder("utf-8", { fatal: true }).decode(
        Uint8Array.from(bytes.slice(i, i + size)),
      );
      i += size;
    } catch {
      // An invalid byte becomes a boundary, so the next word starts clean.
      out += " ";
      i++;
    }
  }
  return out;
}

/**
 * Undoes the escapes a name is stored in without being written differently:
 * JSON and JavaScript (`ö`, `\n`, `\/`), HTML entities (`&ouml;`,
 * `&#246;`, `&ndash;`, `&nbsp;`) and percent escapes. An escaped line break
 * becomes `lineBreak`, other control escapes a space, so lines keep their
 * numbers.
 */
export function unescapeText(line: string) {
  return line
    .replace(
      /\\(?:u\{([0-9a-f]{1,6})\}|u([0-9a-f]{4})|x([0-9a-f]{2})|([nrtbfv0])|(["'\\/]))/gi,
      (_, a, b, c, control, literal) =>
        control
          ? /[nr]/i.test(control)
            ? lineBreak
            : " "
          : (literal ?? codePoint(Number.parseInt(a ?? b ?? c, 16))),
    )
    .replace(/&#x([0-9a-f]{1,6});|&#(\d{1,7});/gi, (_, hex, dec) =>
      codePoint(hex ? Number.parseInt(hex, 16) : Number(dec)),
    )
    .replace(/&([a-z]+);/gi, (all, name: string) => {
      const accent =
        /^([a-z])(uml|acute|grave|circ|tilde|ring|cedil|slash|caron)$/i.exec(
          name,
        );
      if (accent) return `${accent[1]}${accents[accent[2].toLowerCase()]}`;
      return entities[name] ?? entities[name.toLowerCase()] ?? all;
    })
    .replace(/(?:%[0-9a-f]{2})+/gi, percentDecoded);
}

/** Comment and quote leaders, so a name broken over two comment lines still reads as one. */
const leader = /^\s*(?:\/\/+!?|\/\*+|\*+\/?|#+!?|<!--|-->|--|;+|>+|%+)?\s*/;

/** The words of a list entry, split the way the text is: `Mara Eck`, `mara-eck` and `MaraEck` are the same two words. */
function entryWords(entry: string) {
  return canon(splitCamel(entry))
    .split(new RegExp(`[${joiners}]+`))
    .filter(Boolean);
}

const escapeRx = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Letters in an entry, the measure of how unlikely it is to turn up by chance. */
function letterCount(words: string[]) {
  return words.join("").replace(/[^\p{L}]/gu, "").length;
}

/** Words joined by any run of separators or by nothing; written together, `a` + `e` folds as in the text (`mara` + `eck` reads `marack`). */
function joinedSource(words: string[]) {
  return words
    .map((word, i) => {
      if (i === 0) return escapeRx(word);
      const folded =
        /[aou]$/.test(words[i - 1]) && word.startsWith("e") && word.length > 1
          ? `|${escapeRx(word.slice(1))}`
          : "";
      return `(?:${joinerRun}${escapeRx(word)}${folded})`;
    })
    .join("");
}

/**
 * The expression for one literal entry: its words joined as above, with a
 * genitive or plural `s` or `es` after it. An entry of two or more words is
 * also found reversed with a comma (`Hartwig, Toni`, `Hartwig, T.`) and
 * with its first word as an initial with a dot (`T. Hartwig`); without the
 * dot (`T Hartwig`) only on one line. An initial that touches a digit is a
 * house number or a code (`17B`). An entry of four or more letters may touch
 * digits (`hartwig93`); a shorter one, or one made of hexadecimal letters
 * only, needs a boundary on both sides.
 */
function literalSource(entry: string) {
  const words = entryWords(entry);
  const forms = [joinedSource(words)];
  // The entry's own words, as written with spaces.
  const spaced = entry
    .trim()
    .split(/\s+/)
    .map(entryWords)
    .filter((w) => w.length);
  if (spaced.length > 1 && /^\p{L}/u.test(spaced[0][0])) {
    const last = joinedSource(spaced[spaced.length - 1]);
    const after = `(?:${joinedSource(spaced.slice(1).flat())}|${last})`;
    const initial = `(?<![\\p{N}${digitMark}])${escapeRx(spaced[0][0][0])}`;
    forms.push(
      `${last}\\s*,\\s*(?:${joinedSource(spaced.slice(0, -1).flat())}|${initial}\\.?)`,
      `${initial}\\.${joinerRun}${after}`,
      `${initial}(?:(?!${lineBreak})[${joiners}])*${after}`,
    );
  }
  const edge =
    letterCount(words) >= 4 && !/^[a-f]+$/.test(words.join(""))
      ? "\\p{L}"
      : "\\p{L}\\p{N}";
  return `(?<![${edge}])(?:${forms.join("|")})(?:e?s)?(?![${edge}])`;
}

/**
 * Where an entry was found; how often on that line; how many letters the
 * found text has; and whether one finding stands on one line of the text,
 * camelCase boundaries counting as word boundaries.
 */
export type NameHit = {
  line: number;
  entry: number;
  count: number;
  letters: number;
  whole: boolean;
};

/**
 * Finds the entries of the private list in a text. The text is read as it is
 * and with its escapes undone (unescapeText), each with camelCase split and
 * unsplit. Literal entries match on normalised text across line breaks,
 * comment leaders and repeated spaces, one expression per entry, so an entry
 * inside a longer one is reported too. An entry of fewer than five letters is
 * not looked for inside runs that look like hashes (withoutHashes), where it
 * would turn up by chance. Entries starting with `re:` are regular
 * expressions, matched line by line on both views without normalising.
 */
export function nameMatcher(entries: string[]) {
  const literal: { n: number; rx: RegExp; letters: number }[] = [];
  const patterns: { n: number; rx: RegExp }[] = [];
  entries.forEach((entry, i) => {
    if (entry.startsWith("re:"))
      patterns.push({ n: i + 1, rx: new RegExp(entry.slice(3), "giu") });
    else if (entryWords(entry).length > 0)
      literal.push({
        n: i + 1,
        rx: new RegExp(literalSource(entry), "gu"),
        letters: letterCount(entryWords(entry)),
      });
  });
  return (text: string): NameHit[] => {
    const hits = new Map<string, NameHit>();
    // Each view and reading finds the same occurrences: the most any finds.
    const found = (n: number) => {
      const lines = new Map<number, Omit<NameHit, "line" | "entry">>();
      return {
        add(line: number, whole: boolean, letters: number) {
          const at = lines.get(line);
          lines.set(line, {
            count: (at?.count ?? 0) + 1,
            letters: Math.max(letters, at?.letters ?? 0),
            whole: whole || (at?.whole ?? false),
          });
        },
        done() {
          for (const [line, h] of lines) {
            const key = `${line}:${n}`;
            const before = hits.get(key);
            hits.set(key, {
              line,
              entry: n,
              count: Math.max(h.count, before?.count ?? 0),
              letters: Math.max(h.letters, before?.letters ?? 0),
              whole: h.whole || (before?.whole ?? false),
            });
          }
        },
      };
    };
    const raw = text.split("\n");
    const unescaped = raw.map(unescapeText);
    const views = unescaped.some((line, i) => line !== raw[i])
      ? [raw, unescaped]
      : [raw];
    for (const lines of views) {
      for (const { n, rx } of patterns) {
        const f = found(n);
        lines.forEach((line, i) => {
          for (const m of line.matchAll(rx)) {
            const end = (m.index ?? 0) + m[0].length;
            f.add(
              i + 1,
              !/\p{L}/u.test(line[(m.index ?? 0) - 1] ?? "") &&
                !/\p{L}/u.test(line[end] ?? ""),
              m[0].replace(/[^\p{L}]/gu, "").length,
            );
          }
        });
        f.done();
      }
      if (literal.length === 0) continue;
      const hashed = lines.map(withoutHashes);
      const shielded = hashed.some((line, i) => line !== lines[i]);
      for (const camel of [true, false])
        for (const shield of shielded ? [false, true] : [false]) {
          const starts: number[] = [];
          let joined = "";
          for (const line of shield ? hashed : lines) {
            starts.push(joined.length);
            const words = canon(
              camel
                ? splitCamel(
                    line.replace(/(\p{N})(?=\p{Lu})/gu, `$1${digitMark}`),
                  )
                : line,
            )
              .replace(leader, "")
              .replace(/[^\S\u2028]+/g, " ")
              .trim();
            // A blank line adds nothing, so a name split around it still reads as one.
            if (words) joined += `${words}${lineBreak}`;
          }
          const lineAt = (at: number) => {
            let lo = 0;
            let hi = starts.length - 1;
            while (lo < hi) {
              const mid = (lo + hi + 1) >> 1;
              if (starts[mid] <= at) lo = mid;
              else hi = mid - 1;
            }
            return lo;
          };
          for (const { n, rx, letters } of literal) {
            // Hash-like runs shield short entries only.
            if (shielded && shield !== letters < 5) continue;
            const f = found(n);
            for (const m of joined.matchAll(rx)) {
              const line = lineAt(m.index ?? 0);
              const end = lineAt((m.index ?? 0) + m[0].length - 1);
              f.add(line + 1, end === line, letters);
            }
            f.done();
          }
        }
    }
    return [...hits.values()].sort(
      (a, b) => a.line - b.line || a.entry - b.entry,
    );
  };
}

/**
 * The net for bytes that are not text (images, fonts, sound, binaries): each
 * `re:` pattern and each literal entry of five or more letters, in its own,
 * folded and transliterated spellings, as single bytes and as UTF-16 in both
 * byte orders, between non-letters. A pattern's match also needs five
 * letters: two letters and a number turn up in compressed data by chance.
 * Text inside a file is read by nameMatcher on its decoded views instead.
 */
export function byteMatcher(entries: string[]) {
  const searches: { n: number; rx: RegExp; letters: number }[] = [];
  entries.forEach((entry, i) => {
    if (entry.startsWith("re:")) {
      searches.push({
        n: i + 1,
        rx: new RegExp(entry.slice(3), "giu"),
        letters: 5,
      });
      return;
    }
    if (letterCount(entryWords(entry)) < 5) return;
    const transliterated = entry
      .replace(/ä/g, "ae")
      .replace(/ö/g, "oe")
      .replace(/ü/g, "ue")
      .replace(/Ä/g, "Ae")
      .replace(/Ö/g, "Oe")
      .replace(/Ü/g, "Ue");
    const spellings = new Set<string>();
    for (const form of [entry, transliterated, canon(entry)])
      for (const cased of [form, form.toLowerCase(), form.toUpperCase()])
        for (const normal of ["NFC", "NFD"] as const)
          spellings.add(cased.normalize(normal));
    // Each spelling as the bytes of one encoding, read as latin1 and lowered
    // byte by byte the way the data is (so a capital beyond ASCII keeps its
    // own bytes), with its boundaries and plural in that encoding.
    const encodings = [
      { bytes: (t: string) => Buffer.from(t, "utf8"), wide: undefined },
      { bytes: (t: string) => Buffer.from(t, "utf16le"), wide: "le" },
      { bytes: (t: string) => Buffer.from(t, "utf16le").swap16(), wide: "be" },
    ] as const;
    const sources = new Set<string>();
    for (const spelling of spellings)
      for (const { bytes, wide } of encodings) {
        const rx = (t: string) =>
          [...bytes(t).toString("latin1").toLowerCase()].map(escapeRx).join("");
        const char = (c: string) =>
          wide === "le" ? `${c}\\x00` : wide === "be" ? `\\x00${c}` : c;
        const words = spelling.split(/[\s_.\-/+']+/).filter(Boolean);
        sources.add(
          `(?<!${char("[a-z]")})${words.map(rx).join(`(?:${char("[\\s_.\\-/+']")})*`)}(?:(?:${char("e")})?${char("s")})?(?!${char("[a-z]")})`,
        );
      }
    searches.push({
      n: i + 1,
      rx: new RegExp(`(?:${[...sources].join("|")})`, "g"),
      letters: 0,
    });
  });
  return (data: Buffer): number[] => {
    const bytes = data.toString("latin1");
    const lower = bytes.toLowerCase();
    const found = new Set<number>();
    for (const { n, rx, letters } of searches) {
      rx.lastIndex = 0;
      if (letters === 0) {
        if (rx.test(lower)) found.add(n);
        continue;
      }
      for (const line of bytes.split("\n"))
        for (const m of line.matchAll(rx))
          if (m[0].replace(/[^\p{L}]/gu, "").length >= letters) found.add(n);
    }
    return [...found].sort((a, b) => a - b);
  };
}

// ---------------------------------------------------------------- hosts

/** Names that can never be a real host (RFC 2606 and 6761). */
export function reservedHost(host: string) {
  const labels = host.split(".");
  return (
    ["test", "example", "invalid", "localhost"].includes(
      labels[labels.length - 1],
    ) ||
    ["example.com", "example.org", "example.net"].some(
      (d) => host === d || host.endsWith(`.${d}`),
    )
  );
}

/** Documentation and loopback addresses (RFC 5737, 3849, 1122). */
function reservedIp(ip: string) {
  return (
    /^(?:192\.0\.2|198\.51\.100|203\.0\.113)\.\d+$/.test(ip) ||
    /^127\.\d+\.\d+\.\d+$/.test(ip) ||
    /^2001:0?db8:/i.test(ip) ||
    ip === "::1"
  );
}

export function hostAllowed(host: string, allowed: string[]) {
  const h = host.toLowerCase().replace(/\.$/, "");
  return reservedHost(h) || allowed.some((a) => a.toLowerCase() === h);
}

function ipAllowed(ip: string, allowed: string[]) {
  const a = ip.toLowerCase();
  return reservedIp(a) || allowed.some((b) => b.toLowerCase() === a);
}

const internalTlds =
  "lan|local|internal|intranet|corp|home|localdomain|private|priv|lokal|svc|cluster";
// The reserved names (`.test`, `.example`) are found like any other and then
// allowed by reservedHost, so the checks can be proven on names nobody owns.
const publicTlds =
  "com|net|org|io|ai|dev|app|co|de|eu|ch|at|uk|fr|nl|se|dk|no|fi|us|cloud|tech|me|xyz|gg|so|info|biz|page|site|online|systems|digital|berlin|hamburg|email|team|tools|studio|works|test|example";
// In code, dotted names such as `users.info` or `nav.team` are method names and
// keys far more often than hosts; a quoted name counts only with these TLDs.
const codeTlds =
  "com|net|org|io|ai|dev|de|eu|ch|at|uk|fr|nl|se|dk|no|fi|us|cloud|test|example";
const label = "[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?";
// Host names are case-insensitive, so `Build-07.LAN` counts as much as `build-07.lan`.
const bareInternal = new RegExp(
  `(?<![\\w@/:.-])((?:${label}\\.)*${label}\\.(?:${internalTlds}))(?![\\w-]|\\.\\w)`,
  "gi",
);
const barePublic = new RegExp(
  `(?<![\\w@/:.-])((?:${label}\\.)+(?:${publicTlds}))(?![\\w-]|\\.\\w)`,
  "gi",
);
/**
 * A configuration key that names a host, and a single-label value:
 * `host: build07`, `DB_HOST=build07`, `server = "build07"`. Dotted values are
 * found by the bare-name patterns already.
 */
const configHost =
  /(?:^|[\s{,"'])["']?[\w.-]*(?:host(?:name)?|server|addr(?:ess)?|endpoint)["']?\s*[:=]\s*["']?([a-z0-9][a-z0-9-]*)["']?\s*(?:$|[,}#;])/gi;
// Keys such as `desktopKeys.private` end in these too; in strings only the
// unambiguous internal suffixes count.
const codeInternalTlds = "lan|local|internal|intranet|corp|localdomain|lokal";
/** A string literal that is nothing but a host, with an optional port and path. */
const quotedHost = new RegExp(
  `["'\`]((?:${label}\\.)+(?:${codeTlds}|${codeInternalTlds})|\\d{1,3}(?:\\.\\d{1,3}){3}|\\[?[0-9a-f:]*:[0-9a-f:]*\\]?)(?::\\d+)?(?:/[^"'\`\\s]*)?["'\`]`,
  "gi",
);
// Only schemes that name a host on a network; zack://, file:// and the like do not.
const networkSchemes =
  "https?|wss?|ftps?|sftp|ssh|git|git\\+ssh|git\\+https|postgres(?:ql)?|mysql|mariadb|redis|rediss|amqps?|mongodb(?:\\+srv)?|smtps?|imaps?|ldaps?|nats|mqtt|tcp|udp";
const urlRx = new RegExp(
  `(?<![\\w+.-])(?:${networkSchemes}):\\/\\/(?:[^\\s/@"'<>\`]+@)?(\\[[0-9a-f:.]+\\]|[a-z0-9.-]+)`,
  "gi",
);
const schemeRelative =
  /(?<![\w:/])\/\/([a-z0-9-]+(?:\.[a-z0-9-]+)+)(?=[/:?#"'`])/gi;
const sshRemote = /\b[\w.-]+@((?:[a-z0-9-]+\.)+[a-z]{2,}):(?!\/\/)/gi;
const emailRx =
  /[A-Za-z0-9._%+-]+@((?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z]{2,})\b(?!:)/g;
const ipv4Rx = /(?<![\w./-])(\d{1,3}(?:\.\d{1,3}){3})(?![\w.-])/g;
const ipv6Rx =
  /(?<![\w:.])(\[?[0-9a-f]{0,4}(?::[0-9a-f]{0,4}){2,7}\]?)(?![\w:])/gi;
const hostName = new RegExp(`^${label}(?:\\.${label})*$`, "i");

export type HostHit = { host: string; kind: string };
/**
 * How a file is read for hosts. Code and data (JSON) only in URLs and whole
 * strings; data and configuration also for single-label URL hosts; text for
 * bare names and addresses anywhere.
 */
export type HostContext = "code" | "data" | "config" | "text";

export function isAddress(host: string) {
  return isIPv4(host) || isIPv6(host);
}

function plausibleIPv6(candidate: string) {
  const bare = candidate.replace(/^\[|\]$/g, "");
  return (
    isIPv6(bare) &&
    bare.length > 2 &&
    (candidate.startsWith("[") || /\d/.test(bare)) &&
    !/^[a-f]+::/i.test(bare)
  );
}

/** Every host-like thing on a line: URLs, scheme-relative and SSH remotes, bare names and addresses. */
export function hostsIn(
  line: string,
  context: HostContext = "text",
): HostHit[] {
  const hits: HostHit[] = [];
  const add = (host: string, kind: string) => {
    const h = host
      .replace(/^\[|\]$/g, "")
      .replace(/\.$/, "")
      .toLowerCase();
    if (!h || !(isAddress(h) || hostName.test(h))) return;
    hits.push({ host: h, kind });
  };
  // A single-label host in code is a placeholder far more often than a machine.
  for (const m of line.matchAll(urlRx))
    if (context !== "code" || m[1].includes(".") || m[1].startsWith("["))
      add(m[1], "url");
  for (const m of line.matchAll(schemeRelative))
    add(m[1], "scheme-relative url");
  for (const m of line.matchAll(sshRemote)) add(m[1], "ssh remote");
  if (context === "config" || context === "data")
    for (const m of line.matchAll(configHost))
      if (
        !/^\d+$|^(?:true|false|yes|no|on|off|null|none|localhost)$/i.test(m[1])
      )
        add(m[1], "single-label host");
  if (context === "code" || context === "data") {
    for (const m of line.matchAll(quotedHost))
      if (!m[1].includes(":") || plausibleIPv6(m[1])) add(m[1], "host name");
  } else {
    for (const rx of [bareInternal, barePublic])
      for (const m of line.matchAll(rx)) add(m[1], "host name");
    for (const m of line.matchAll(ipv4Rx))
      if (isIPv4(m[1])) add(m[1], "IPv4 address");
    for (const m of line.matchAll(ipv6Rx))
      if (plausibleIPv6(m[1])) add(m[1], "IPv6 address");
  }
  // A URL's host also matches the bare patterns; report it once.
  const seen = new Set<string>();
  return hits.filter((h) => {
    if (seen.has(h.host)) return false;
    seen.add(h.host);
    return true;
  });
}

// ---------------------------------------------------------------- SPDX

export type LicenceVerdict = "allowed" | "not-allowed" | "invalid";

/**
 * Parses an SPDX licence expression and says whether at least one way of
 * taking the package is allowed. A malformed expression (an unclosed bracket,
 * a dangling operator, a `WITH` exception that is not on the list) is invalid.
 */
export function licenceVerdict(
  expression: string,
  allowed: string[],
  exceptions: string[] = [],
): LicenceVerdict {
  const ok = new Set(allowed.map((l) => l.toLowerCase()));
  const okExceptions = new Set(exceptions.map((l) => l.toLowerCase()));
  const tokens = expression
    .replace(/\(/g, " ( ")
    .replace(/\)/g, " ) ")
    .split(/\s+/)
    .filter(Boolean);
  let at = 0;
  const id = /^(?:LicenseRef-|DocumentRef-)?[A-Za-z0-9][A-Za-z0-9.-]*\+?$/;
  const invalid = new Error("invalid");
  const parseOr = (): boolean => {
    let value = parseAnd();
    while (tokens[at]?.toUpperCase() === "OR") {
      at++;
      value = parseAnd() || value;
    }
    return value;
  };
  const parseAnd = (): boolean => {
    let value = parseAtom();
    while (tokens[at]?.toUpperCase() === "AND") {
      at++;
      value = parseAtom() && value;
    }
    return value;
  };
  const parseAtom = (): boolean => {
    const token = tokens[at++];
    if (token === "(") {
      const value = parseOr();
      if (tokens[at++] !== ")") throw invalid;
      return value;
    }
    if (
      token === undefined ||
      !id.test(token) ||
      ["AND", "OR", "WITH"].includes(token.toUpperCase())
    )
      throw invalid;
    let value = ok.has(token.replace(/\+$/, "").toLowerCase());
    if (tokens[at]?.toUpperCase() === "WITH") {
      const exception = tokens[at + 1];
      if (!exception || !okExceptions.has(exception.toLowerCase()))
        throw invalid;
      at += 2;
      value = value && true;
    }
    return value;
  };
  try {
    const value = parseOr();
    if (at !== tokens.length) return "invalid";
    return value ? "allowed" : "not-allowed";
  } catch {
    return "invalid";
  }
}

// ---------------------------------------------------------------- files

/** Every file below `dir`: hidden ones, `node_modules` and `target` included. */
/**
 * crates.io still carries the deprecated `MIT/Apache-2.0` form, which it reads
 * as `MIT OR Apache-2.0`; every other separator stays as the crate wrote it.
 */
export function crateLicence(license: string) {
  return license.replace(/\s*\/\s*/g, " OR ");
}

/**
 * A mention of a path: the path itself, not a longer name that starts with it
 * (`docs/drafts` is not mentioned by `docs/drafts.md`).
 */
export function mentionOf(path: string) {
  const escaped = path.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(?<![\\w-])${escaped}(?![\\w-]|\\.\\w)`, "i");
}

export function walk(dir: string, base = ""): string[] {
  const files: string[] = [];
  for (const name of readdirSync(join(dir, base))) {
    const rel = base ? `${base}/${name}` : name;
    const stat = lstatSync(join(dir, rel));
    if (stat.isDirectory()) files.push(...walk(dir, rel));
    else files.push(rel);
  }
  return files;
}

/** Text in UTF-8 or UTF-16 (with or without byte order mark); undefined for binary data. */
/** Text in UTF-8 or UTF-16, decoded strictly: anything that is not valid in its encoding is not text. */
export function decodeText(data: Buffer): string | undefined {
  const strict = (
    encoding: "utf-8" | "utf-16le" | "utf-16be",
    bytes: Buffer,
  ) => {
    try {
      return new TextDecoder(encoding, { fatal: true, ignoreBOM: true }).decode(
        bytes,
      );
    } catch {
      return undefined;
    }
  };
  if (data[0] === 0xff && data[1] === 0xfe)
    return strict("utf-16le", data.subarray(2));
  if (data[0] === 0xfe && data[1] === 0xff)
    return strict("utf-16be", data.subarray(2));
  if (!data.includes(0)) return strict("utf-8", data);
  const n = Math.min(data.length & ~1, 8192);
  let even = 0;
  let odd = 0;
  for (let i = 0; i < n; i++) if (data[i] === 0) i % 2 ? odd++ : even++;
  if (odd > n / 4 && even < n / 100) return strict("utf-16le", data);
  if (even > n / 4 && odd < n / 100) return strict("utf-16be", data);
  return undefined;
}

function sha256(data: Buffer) {
  return createHash("sha256").update(data).digest("hex");
}

function tool(name: string, env: string, fallbacks: string[] = []) {
  const configured = process.env[env];
  if (configured) return existsSync(configured) ? configured : undefined;
  for (const dir of (process.env.PATH ?? "").split(delimiter)) {
    const candidate = join(dir, name);
    if (dir && existsSync(candidate)) return candidate;
  }
  return fallbacks.find((f) => existsSync(f));
}

function run(command: string, args: string[], options: object = {}) {
  return spawnSync(command, args, {
    maxBuffer: 1 << 30,
    encoding: "utf8",
    ...options,
  });
}

async function pool<T>(
  items: T[],
  limit: number,
  work: (item: T) => Promise<void>,
) {
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(limit, items.length) }, async () => {
      while (next < items.length) await work(items[next++]);
    }),
  );
}

function ocr(
  tesseract: string,
  file: string,
  args: string[] = [],
): Promise<string | undefined> {
  return new Promise((done) => {
    const child = spawn(
      tesseract,
      [
        file,
        "stdout",
        "--psm",
        "11",
        "-l",
        process.env.ZACK_OCR_LANG ?? "eng",
        ...args,
      ],
      { env: { ...process.env, OMP_THREAD_LIMIT: "1" } },
    );
    let out = "";
    child.stdout.on("data", (d) => {
      out += d;
    });
    child.stderr.on("data", () => {});
    child.on("close", (code) => done(code === 0 ? out : undefined));
  });
}

// ---------------------------------------------------------------- audit

export type AuditOptions = {
  /** The checkout whose node_modules and lockfiles back the licence and notice checks. */
  root?: string;
  /** The private list; read from ZACK_PUBLICATION_NAMES when absent. */
  names?: string[];
  /** OCR misreadings the private list excuses; read next to the list when the list is. */
  excuses?: Excuse[];
  /** The tree's inventory. Default: tracked files of a Git checkout, else every file. */
  files?: string[];
  /** Skip the external tools (gitleaks, tesseract, actionlint, cargo): for tests only. */
  offline?: boolean;
  /**
   * The private-only paths of the development repository. The public copy of
   * the manifest does not list them; the export and an audit run from the
   * development repository pass them, so their absence and any mention of
   * them are still checked.
   */
  privateOnly?: string[];
};

export async function audit(dir: string, options: AuditOptions = {}) {
  const manifest = parseManifest(readFileSync(join(dir, manifestPath), "utf8"));
  const findings: Finding[] = [];
  const skipped: string[] = [];
  const scanned: Record<string, number> = {};
  const exemptions = Object.entries(manifest.exempt).map(([glob, e]) => ({
    test: matcher([glob]),
    checks: e.checks,
  }));
  const exempt = (check: string, file: string) =>
    exemptions.some((e) => e.checks.includes(check) && e.test(file));
  const narrow = (manifest.allow.paths ?? []).map((a) => ({
    ...a,
    test: matcher([a.path]),
    used: new Set<number>(),
  }));
  const hashes = new Map<string, string>();
  // Taken in the one pass that reads each file.
  const hashOf = (file: string) => hashes.get(file);
  const reported = new Set<string>();
  // The private list and incomplete OCR coverage are never exempt.
  const binding = new Set(["names", "ocr"]);
  const add = (f: Finding) => {
    const file = f.file.replace(/ \(.*\)$/, "");
    if (!binding.has(f.check) && exempt(f.check, file)) return;
    // Several OCR passes over one frame find the same thing once.
    const key = `${f.check}\0${f.file}\0${f.line}\0${f.detail}\0${f.match}`;
    if (reported.has(key)) return;
    reported.add(key);
    // By the text found; a pinned entry also only in its frames of exactly these bytes.
    const frame = frameOf(f.file);
    const exception = narrow.find(
      (a) =>
        !binding.has(f.check) &&
        a.checks.includes(f.check) &&
        a.test(file) &&
        a.match.toLowerCase() === f.match?.toLowerCase() &&
        (!a.sha256 || a.sha256 === hashOf(file)) &&
        (!a.frames || a.frames.includes(frame)),
    );
    if (exception) {
      exception.used.add(frame);
      return;
    }
    findings.push(f);
  };

  // The inventory: what the export wrote, or what the directory holds.
  const onDisk = existsSync(join(dir, ".git"))
    ? git(dir, ["ls-files", "-z"]).toString().split("\0").filter(Boolean)
    : walk(dir);
  const files = (options.files ?? onDisk).slice().sort();
  if (options.files) {
    const listed = new Set(options.files);
    const present = new Set(onDisk);
    for (const f of onDisk)
      if (!listed.has(f))
        add({
          check: "files",
          file: f,
          detail: "in the tree but not in its inventory",
        });
    for (const f of options.files)
      if (!present.has(f))
        add({
          check: "files",
          file: f,
          detail: "in the inventory but not in the tree",
        });
  }
  scanned.files = files.length;
  const fileSet = new Set(files);
  const inside = [dir, options.root];
  const names = options.names ?? loadNames(skipped, false, inside);
  // Never read without the list, so a public audit has nothing to go stale.
  const excuses = (
    options.excuses ??
    (options.names === undefined && names.length > 0
      ? loadExcuses(names, inside)
      : [])
  ).map((e) => ({ ...e, used: false }));
  const findNames = nameMatcher(names);
  const findInBytes = byteMatcher(names);
  const nameFound = new Map<string, NameFound>();
  const privateOnly =
    options.privateOnly ?? (manifest.privateOnly ?? []).map((p) => p.path);
  const isPrivate = matcher(privateOnly);

  // The public copy of the manifest describes nothing private: the export
  // leaves out the private-only list and the variants' private sources.
  if (manifest.privateOnly !== undefined)
    findings.push({
      check: "private-only",
      file: manifestPath,
      detail:
        "the manifest still lists the private-only paths (privateOnly): the public copy must not describe private content; export the tree with bun run publish:export",
    });
  for (const v of manifest.publicVariants ?? [])
    if (v.from !== undefined)
      findings.push({
        check: "private-only",
        file: manifestPath,
        detail: `the manifest still names the development source of ${v.path} (from): the public copy must not describe private content`,
      });
  if ("privateMarkers" in manifest)
    findings.push({
      check: "markers",
      file: manifestPath,
      detail:
        "privateMarkers is no longer read and publishes what it protects: keep each marker as a re: line of the private list",
    });

  /**
   * Every text check, for source lines, OCR text and metadata alike. With
   * `listOnly` (the greyscale OCR passes, which read noise and icons as short
   * words and allowed hosts one letter off), only the private list, and a hit
   * of fewer than five letters only as a whole word on one OCR line.
   */
  const scanText = (
    file: string,
    text: string,
    where?: string,
    listOnly = false,
  ) => {
    const label = where ? `${file} (${where})` : file;
    const at = (i: number) => (where ? undefined : i);
    // Counted, not reported yet: excuses are weighed once every pass is in.
    const kind = !where ? "text" : where.startsWith("OCR") ? "ocr" : "other";
    const here = new Map<string, NameFound>();
    for (const hit of findNames(text)) {
      if (listOnly && hit.letters < 5 && !hit.whole) continue;
      const line = at(hit.line);
      const key = `${label}\0${line ?? ""}\0${hit.entry}`;
      const before = here.get(key);
      here.set(key, {
        file,
        label,
        line,
        entry: hit.entry,
        kind,
        count: (before?.count ?? 0) + hit.count,
      });
    }
    // The passes over one frame read the same occurrences: the most any reads.
    for (const [key, f] of here)
      if (f.count > (nameFound.get(key)?.count ?? 0)) nameFound.set(key, f);
    if (listOnly) return;
    const context: HostContext = where
      ? "text"
      : codeExtensions.has(extname(file).toLowerCase())
        ? "code"
        : /\.jsonc?$/i.test(file)
          ? "data"
          : configFile(file)
            ? "config"
            : "text";
    text.split("\n").forEach((line, i) => {
      const ssh = new Set(
        [...line.matchAll(sshRemote)].map((m) => m.index ?? -1),
      );
      for (const m of line.matchAll(emailRx))
        if (
          !ssh.has(m.index ?? -2) &&
          !hostAllowed(m[1], manifest.allow.emailDomains)
        )
          add({
            check: "email",
            file: label,
            line: at(i + 1),
            detail: "e-mail address outside the allow-list",
            match: m[0],
          });
      // The manifest is the allow-list: it names exactly the hosts it allows.
      if (file !== manifestPath)
        for (const h of hostsIn(line, context)) {
          const ip = isAddress(h.host);
          if (
            ip
              ? ipAllowed(h.host, manifest.allow.ips)
              : hostAllowed(h.host, manifest.allow.hosts)
          )
            continue;
          add({
            check: "hosts",
            file: label,
            line: at(i + 1),
            detail: `${h.kind} outside the allow-list`,
            match: h.host,
          });
        }
      for (const hit of line.matchAll(/(?:\/home\/|\/Users\/)([\w.-]+)/g))
        if (!manifest.allow.homes.includes(hit[1]))
          add({
            check: "markers",
            file: label,
            line: at(i + 1),
            detail: "home directory path of a real account",
            match: hit[0],
          });
    });
  };

  // Private-only paths must be gone, and nothing may point at them.
  for (const file of files.filter((f) => isPrivate(f)))
    add({ check: "private-only", file, detail: "listed as private-only" });
  const privatePaths = privateOnly
    .map((p) => p.replace(/\/$/, ""))
    .filter((p) => !/[*?]/.test(p))
    .map((path) => ({ path, rx: mentionOf(path) }));

  const reviewed = new Map(Object.entries(manifest.reviewedFiles ?? {}));
  const usedReviews = new Set<string>();
  const texts: [string, string][] = [];
  const images: string[] = [];
  const svgs: string[] = [];
  let binaries = 0;
  for (const file of files) {
    const full = join(dir, file);
    if (!existsSync(full) && !lstatSync(full, { throwIfNoEntry: false }))
      continue;
    const stat = lstatSync(full);
    if (stat.isSymbolicLink()) {
      add({
        check: "files",
        file,
        detail: "symbolic link: the public tree holds regular files only",
      });
      continue;
    }
    // One read: every check below works on these bytes.
    const data = readFileSync(full);
    hashes.set(file, sha256(data));
    if (
      stat.size > manifest.largeFiles.maxBytes &&
      !matcher(manifest.largeFiles.allowed)(file)
    )
      add({
        check: "large",
        file,
        detail: `${(stat.size / 1e6).toFixed(1)} MB is above ${(manifest.largeFiles.maxBytes / 1e6).toFixed(1)} MB`,
      });
    // Public workflows run on GitHub-hosted runners only: a fork's pull
    // request must never reach a machine of the maintainer's.
    if (/^\.github\//i.test(file))
      for (const [i, line] of data.toString("latin1").split("\n").entries())
        if (/self-hosted/i.test(line))
          findings.push({
            check: "workflows",
            file,
            line: i + 1,
            detail:
              "asks for a self-hosted runner: public workflows run on GitHub-hosted runners only",
          });
    const ext = extname(file).toLowerCase();
    // A review by hash answers "no reader understands this file", nothing
    // else: every reader that applies still runs.
    const review = reviewed.get(file);
    if (review) {
      usedReviews.add(file);
      if (review.sha256 !== hashes.get(file))
        add({
          check: "files",
          file,
          detail:
            "changed since it was reviewed: check it and update its hash in the manifest",
        });
    }
    const image = imageExtensions.has(ext) || imageFormat(data) !== "other";
    if (image) images.push(file);
    if (ext === ".svg") svgs.push(file);
    const wav = image ? undefined : wavMetadata(data);
    const font =
      image || wav || !fontExtensions.has(ext) ? undefined : fontStrings(data);
    const text =
      image || wav || font !== undefined ? undefined : decodeText(data);
    if (wav) {
      binaries++;
      if (wav.kinds.length > 0) {
        add({
          check: "metadata",
          file,
          detail: `sound carries metadata (${wav.kinds.join(", ")})`,
        });
        scanText(file, wav.text, "metadata");
      }
    }
    if (font !== undefined) {
      binaries++;
      scanText(file, font, "font names");
    }
    if (text !== undefined) {
      texts.push([file, text]);
      continue;
    }
    // Bytes that are not text: the net for the private list, never exempt.
    for (const entry of findInBytes(data))
      add({
        check: "names",
        file,
        detail: `private list entry ${entry} in the file's bytes`,
      });
    if (!image && !wav && font === undefined && !review)
      add({
        check: "files",
        file,
        detail: `no reader for this ${ext || "extensionless"} file: review it and pin its hash in reviewedFiles`,
      });
  }
  for (const path of reviewed.keys())
    if (!usedReviews.has(path))
      add({
        check: "files",
        file: path,
        detail: "reviewedFiles entry matches no file in the tree",
      });
  scanned.textFiles = texts.length;
  scanned.images = images.length;
  scanned.otherReadable = binaries;
  scanned.reviewedByHash = usedReviews.size;
  for (const file of files)
    for (const hit of findNames(file))
      add({
        check: "names",
        file,
        detail: `path contains private list entry ${hit.entry}`,
      });

  for (const [file, text] of texts) {
    scanText(file, text);
    text.split("\n").forEach((line, i) => {
      for (const { path, rx } of privatePaths)
        if (rx.test(line))
          add({
            check: "private-only",
            file,
            line: i + 1,
            detail: `mentions private-only ${path}`,
          });
    });
    if (file.endsWith(".md")) {
      text.split("\n").forEach((line, i) => {
        for (const m of line.matchAll(/\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)) {
          const target = m[1].split("#")[0].split("?")[0];
          if (
            !target ||
            /^[a-z][a-z0-9+.-]*:/i.test(target) ||
            target.startsWith("/") ||
            target.startsWith("<")
          )
            continue;
          const path = posix
            .normalize(posix.join(posix.dirname(file), decodeURI(target)))
            .replace(/\/$/, "");
          const isDir = files.some((f) => f.startsWith(`${path}/`));
          if (!fileSet.has(path) && !isDir)
            add({
              check: "links",
              file,
              line: i + 1,
              detail: `link to a file the tree does not have: ${path}`,
            });
        }
      });
    }
  }

  // Third-party fonts, sounds and binaries need a notice or a reviewed claim of own work.
  const noticeText = fileSet.has(manifest.assets.notices)
    ? readFileSync(join(dir, manifest.assets.notices), "utf8")
    : "";
  const own = matcher(manifest.assets.own);
  for (const file of files)
    if (
      manifest.assets.extensions.includes(extname(file).toLowerCase()) &&
      !own(file) &&
      !noticeText.includes(file) &&
      !noticeText.includes(`${dirname(file)}/`)
    )
      add({
        check: "assets",
        file,
        detail: `third-party asset without an entry in ${manifest.assets.notices}`,
      });

  for (const file of images) {
    const meta = imageMetadata(readFileSync(join(dir, file)));
    if (meta.kinds.length > 0) {
      add({
        check: "metadata",
        file,
        detail: `image carries metadata (${[...new Set(meta.kinds)].join(", ")}): run bun run publish:strip-images`,
      });
      scanText(file, meta.text, "metadata");
    }
  }
  if (options.offline) skipped.push("tools: offline test run");
  else {
    await ocrAll(dir, images, svgs, scanText, add, scanned);
    secrets(dir, add);
    workflows(dir, add);
    licences(dir, options.root, manifest, add, scanned);
    staleNotices(dir, options.root, add);
    // An exception that excuses nothing is stale and would hide the next real find.
    for (const a of narrow)
      for (const frame of a.frames ?? [0])
        if (!a.used.has(frame) && (a.frames || a.used.size === 0))
          findings.push({
            check: "files",
            file: manifestPath,
            detail: `allow.paths entry for ${a.path} (${a.match}${a.frames ? `, frame ${frame}` : ""}) matches nothing`,
          });
  }
  // Each excuse covers one occurrence of its entry on its line or in its
  // frame of exactly these bytes; what is found more often is reported.
  for (const f of nameFound.values()) {
    const sha256 = hashOf(f.file);
    const mine = excuses.filter(
      (e) =>
        !e.used &&
        e.entry === names[f.entry - 1] &&
        e.sha256 === sha256 &&
        (f.kind === "ocr"
          ? e.frame === frameOf(f.label)
          : f.kind === "text" && e.line === f.line),
    );
    const excused = Math.min(mine.length, f.count);
    for (const e of mine.slice(0, excused)) e.used = true;
    if (f.count > excused)
      add({
        check: "names",
        file: f.label,
        line: f.line,
        detail: `private list entry ${f.entry}${excused ? `: found ${f.count} times, excused ${excused}` : ""}`,
      });
  }
  // OCR excuses can only be used when OCR runs.
  for (const e of excuses)
    if (!e.used && (e.line !== undefined || !options.offline))
      findings.push({
        check: "files",
        file: e.source,
        detail:
          "this excuse matches nothing: the file changed or the chance hit is gone",
      });
  // An exception the audit ignores would read as if it worked.
  for (const [what, checks] of [
    ...Object.entries(manifest.exempt).map(
      ([glob, e]) => [`exempt entry ${glob}`, e.checks] as const,
    ),
    ...(manifest.allow.paths ?? []).map(
      (a) => [`allow.paths entry for ${a.path}`, a.checks] as const,
    ),
  ])
    for (const check of checks.filter((c) => binding.has(c)))
      findings.push({
        check: "files",
        file: manifestPath,
        detail: `${what} lists ${check}, which nothing can exempt`,
      });
  for (const [glob, e] of Object.entries(manifest.exempt))
    if (!files.some((f) => matcher([glob])(f)))
      findings.push({
        check: "files",
        file: manifestPath,
        detail: `exempt entry ${glob} (${e.checks.join(", ")}) matches no file`,
      });

  // A path or detail that holds an entry shows the entry's number instead.
  const redact = redactor(names);
  for (const f of findings) {
    const file = redact(f.file);
    const detail = redact(f.detail);
    if (file !== f.file || detail !== f.detail) {
      f.unredacted = { file: f.file, detail: f.detail };
      f.file = file;
      f.detail = detail;
    }
  }
  const counts: Record<string, number> = {};
  for (const f of findings) counts[f.check] = (counts[f.check] ?? 0) + 1;
  const shown = redact(dir);
  return {
    dir: shown,
    ...(shown !== dir ? { unredacted: { dir } } : {}),
    counts,
    scanned,
    skipped,
    findings,
  } satisfies Report;
}

/** A checkout whose lockfiles equal the audited tree's, so its installed packages describe the tree. */
function matchingCheckout(dir: string, root: string | undefined) {
  const locks = ["bun.lock", "apps/desktop/Cargo.lock"];
  return [dir, root].find(
    (candidate): candidate is string =>
      !!candidate &&
      existsSync(join(candidate, "node_modules/.bun")) &&
      locks.every(
        (lock) =>
          existsSync(join(candidate, lock)) &&
          readFileSync(join(candidate, lock)).equals(
            readFileSync(join(dir, lock)),
          ),
      ),
  );
}

/** The generated notices must match what the audited tree's lockfiles resolve to. */
function staleNotices(
  dir: string,
  root: string | undefined,
  add: (f: Finding) => void,
) {
  const checkout = matchingCheckout(dir, root);
  if (!checkout) {
    add({
      check: "notices",
      file: "bun.lock",
      detail:
        "not checked: install the audited commit's dependencies (`bun install --frozen-lockfile` in a checkout of that commit)",
    });
    return;
  }
  let expected: Record<string, string>;
  try {
    expected = notices(checkout);
  } catch (error) {
    add({
      check: "notices",
      file: "bun.lock",
      detail: `could not regenerate: ${(error as Error).message.split("\n")[0]}`,
    });
    return;
  }
  for (const [file, text] of Object.entries(expected)) {
    const path = join(dir, file);
    if (!existsSync(path) || readFileSync(path, "utf8") !== text)
      add({
        check: "notices",
        file,
        detail: "out of date: run bun run publish:notices",
      });
  }
}

/**
 * A private file's text, or undefined when there is none. It is refused when
 * it lies, itself or through a link, inside one of `inside` (the tree being
 * exported or audited, the export target), where it could be published.
 * Messages name the file only, never its directory.
 */
function readPrivate(path: string, inside: (string | undefined)[]) {
  let real: string;
  try {
    real = realpathSync(path);
  } catch {
    return undefined;
  }
  for (const dir of inside) {
    if (!dir) continue;
    // A target that does not exist yet: its nearest existing parent, resolved.
    let at = resolve(dir);
    const rest: string[] = [];
    while (!existsSync(at) && dirname(at) !== at) {
      rest.unshift(basename(at));
      at = dirname(at);
    }
    const tree = join(realpathSync(at), ...rest);
    if (real === tree || real.startsWith(tree + sep))
      throw new Error(
        `The private file ${basename(path)} lies inside the tree being exported or audited; keep it outside.`,
      );
  }
  let data: Buffer;
  try {
    data = readFileSync(real);
  } catch {
    throw new Error(`The private file ${basename(path)} cannot be read.`);
  }
  // Strict UTF-8: a replaced byte would silently change an entry.
  const strict = new TextDecoder("utf-8", { fatal: true });
  try {
    return strict.decode(data);
  } catch {
    let line = 1;
    for (let at = 0; ; line++) {
      const end = data.indexOf(10, at);
      try {
        strict.decode(data.subarray(at, end < 0 ? data.length : end));
      } catch {
        break;
      }
      if (end < 0) break;
      at = end + 1;
    }
    throw new Error(
      `The private file ${basename(path)}, line ${line}, is not valid UTF-8.`,
    );
  }
}

/**
 * The private list's entries. With `required`, a missing, unreadable or empty
 * list is an error; a list inside `inside` always is.
 */
export function loadNames(
  skipped: string[],
  required: boolean,
  inside: (string | undefined)[],
) {
  const lists = (process.env.ZACK_PUBLICATION_NAMES ?? "")
    .split(delimiter)
    .filter(Boolean);
  if (lists.length === 0) {
    if (required)
      throw new Error(
        "ZACK_PUBLICATION_NAMES is not set: this export needs the private list.",
      );
    skipped.push(
      "names: ZACK_PUBLICATION_NAMES is not set, so the private list was not checked.",
    );
    return [];
  }
  return lists.flatMap((list) => {
    const text = readPrivate(list, inside);
    if (text === undefined)
      throw new Error(`The private list ${basename(list)} cannot be read.`);
    const entries: string[] = [];
    text.split("\n").forEach((raw, i) => {
      const entry = raw.trim();
      if (!entry || entry.startsWith("#")) return;
      if (!usableEntry(entry))
        throw new Error(
          `The private list ${basename(list)}, line ${i + 1}, holds no usable entry: a name needs a letter or digit in each word, a re: pattern must compile and must not match empty text.`,
        );
      entries.push(entry);
    });
    if (entries.length === 0)
      throw new Error(`The private list ${basename(list)} has no entries.`);
    return entries;
  });
}

function usableEntry(entry: string) {
  if (entry.startsWith("re:")) {
    try {
      return entry.length > 3 && !new RegExp(entry.slice(3), "u").test("");
    } catch {
      return false;
    }
  }
  const words = entryWords(entry);
  return words.length > 0 && words.every((w) => /[\p{L}\p{N}]/u.test(w));
}

/** A chance hit of one entry, excused once in one frame (OCR) or on one line (text) of one file version. */
export type Excuse = {
  source: string;
  sha256: string;
  frame?: number;
  line?: number;
  entry: string;
};

/** How often an entry was found on one line, in one frame, or in one other text of a file. */
type NameFound = {
  file: string;
  label: string;
  line?: number;
  entry: number;
  kind: "text" | "ocr" | "other";
  count: number;
};

/**
 * Covers every stretch of a text that holds an entry with the entry's
 * number. Each entry's stretches are found on the text as it is, then
 * stretches that overlap are covered together, so no letter of either shows.
 */
function redactor(names: string[]) {
  const findNames = nameMatcher(names);
  const single = names.map((entry) => nameMatcher([entry]));
  return (text: string) => {
    const hits = findNames(text);
    if (hits.length === 0) return text;
    const spans: { from: number; to: number; entry: number }[] = [];
    for (const entry of new Set(hits.map((h) => h.entry))) {
      let masked = text;
      const has = (from: number, to: number) =>
        single[entry - 1](masked.slice(from, to)).length > 0;
      // Each round covers at least one more character.
      for (
        let round = 0;
        round < text.length && has(0, masked.length);
        round++
      ) {
        let from = 0;
        let to = masked.length;
        while (has(from + 1, to)) from++;
        while (has(from, to - 1)) to--;
        spans.push({ from, to, entry });
        masked = `${masked.slice(0, from)}${"\0".repeat(to - from)}${masked.slice(to)}`;
      }
    }
    spans.sort((a, b) => a.from - b.from);
    let out = "";
    let at = 0;
    for (let i = 0; i < spans.length; ) {
      let to = spans[i].to;
      const entries = new Set<number>();
      const from = spans[i].from;
      for (; i < spans.length && spans[i].from <= to; i++) {
        to = Math.max(to, spans[i].to);
        entries.add(spans[i].entry);
      }
      out += `${text.slice(at, from)}[private list entry ${[...entries].sort((a, b) => a - b).join(", ")}]`;
      at = to;
    }
    out += text.slice(at);
    const left = findNames(out);
    return left.length === 0
      ? out
      : `[text with private list entry ${left.map((h) => h.entry).join(", ")}]`;
  };
}

/**
 * Reads `publication-excuses.txt` beside each private list: one excuse per
 * line, `<sha256 of the file> <frame> <the exact list entry>` for OCR (frame
 * 1 for a still image), `<sha256 of the file> line <line> <the exact list
 * entry>` for text. Like the list, it never enters Git.
 */
export function loadExcuses(
  names: string[],
  inside: (string | undefined)[],
): Excuse[] {
  const lists = (process.env.ZACK_PUBLICATION_NAMES ?? "")
    .split(delimiter)
    .filter(Boolean);
  // Two lists in one directory share one file: read once, so a row excuses once.
  const paths = new Set(
    lists.map((list) =>
      join(dirname(resolve(list)), "publication-excuses.txt"),
    ),
  );
  return [...paths].flatMap((path) => {
    const text = readPrivate(path, inside);
    if (text === undefined) return [];
    const excuses: Excuse[] = [];
    text.split("\n").forEach((raw, i) => {
      const line = raw.trim();
      if (!line || line.startsWith("#")) return;
      const m =
        /^([0-9a-f]{64})[ \t]+(?:line[ \t]+([1-9]\d*)|([1-9]\d*))[ \t]+(.+)$/.exec(
          line,
        );
      if (!m || !names.includes(m[4]))
        throw new Error(
          `${basename(path)}, line ${i + 1}: expected "<sha256> <frame> <an exact entry of the private list>" or "<sha256> line <line> <an exact entry of the private list>".`,
        );
      excuses.push({
        source: `${basename(path)}:${i + 1}`,
        sha256: m[1],
        ...(m[2] ? { line: Number(m[2]) } : { frame: Number(m[3]) }),
        entry: m[4],
      });
    });
    return excuses;
  });
}

/** The OCR frame a finding's label names: `x.webp (OCR frame 28/95)` is 28, a still image 1, anything else 0. */
function frameOf(label: string) {
  const where = / \((.*)\)$/.exec(label)?.[1] ?? "";
  if (where === "OCR") return 1;
  return Number(/^OCR frame (\d+)\//.exec(where)?.[1] ?? 0);
}

/**
 * The composed frames of an animated WebP as PNG files in the scratch
 * directory: ffmpeg decodes each frame's still image, the frames are drawn
 * onto the canvas as a viewer would, and ffmpeg writes the results.
 */
function composeWebp(
  ffmpeg: string,
  data: Buffer,
  scratch: (ext: string) => string,
) {
  const raw = scratch(".rgba");
  const animation = webpAnimation(data);
  if (!animation || animation.frames.length === 0) return [];
  const decode = (still: Buffer, width: number, height: number) => {
    const out = spawnSync(
      ffmpeg,
      [
        "-v",
        "error",
        "-f",
        "webp_pipe",
        "-i",
        "-",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-",
      ],
      { input: still, maxBuffer: 1 << 30 },
    );
    if (out.status !== 0 || out.stdout.length !== width * height * 4)
      throw new Error("a frame could not be decoded");
    return out.stdout;
  };
  let count = 0;
  for (const frame of composedWebpFrames(data, decode)) {
    appendFileSync(raw, frame);
    count++;
  }
  const pattern = raw.replace(/\.rgba$/, "-%05d.png");
  const written = run(ffmpeg, [
    "-v",
    "error",
    "-f",
    "rawvideo",
    "-pix_fmt",
    "rgba",
    "-s",
    `${animation.width}x${animation.height}`,
    "-i",
    raw,
    pattern,
  ]);
  rmSync(raw);
  if (written.status !== 0)
    throw new Error("the composed frames could not be written");
  return Array.from({ length: count }, (_, i) =>
    pattern.replace("%05d", String(i + 1).padStart(5, "0")),
  );
}

async function ocrAll(
  dir: string,
  images: string[],
  svgs: string[],
  scanText: (
    file: string,
    text: string,
    where?: string,
    listOnly?: boolean,
  ) => void,
  add: (f: Finding) => void,
  scanned: Record<string, number>,
) {
  const tesseract = tool("tesseract", "TESSERACT");
  const ffmpeg = tool("ffmpeg", "FFMPEG");
  const resvg = tool("resvg", "RESVG");
  const missing = (file: string, what: string) =>
    add({ check: "ocr", file, detail: `not read: ${what}` });
  if (!tesseract) {
    for (const file of [...images, ...svgs])
      missing(file, "tesseract is missing (set TESSERACT)");
    return;
  }
  // The greyscale passes need the local threshold of tesseract 5.
  const version = run(tesseract, ["--version"]);
  const major = Number(
    /tesseract v?(\d+)\./i.exec(`${version.stdout}${version.stderr}`)?.[1] ?? 0,
  );
  if (major < 5) {
    for (const file of [...images, ...svgs])
      missing(file, "tesseract 5 or later is needed (set TESSERACT)");
    return;
  }
  // Every intermediate file lives here, never in the audited tree.
  const work = mkdtempSync(join(tmpdir(), "zack-ocr-"));
  let serial = 0;
  const scratch = (ext: string) => join(work, `${++serial}${ext}`);
  try {
    const jobs: { file: string; path: string; where: string }[] = [];
    const frames = (file: string, paths: string[]) => {
      paths.forEach((path, i) => {
        jobs.push({
          file,
          path,
          where:
            paths.length > 1 ? `OCR frame ${i + 1}/${paths.length}` : "OCR",
        });
      });
    };
    for (const file of images) {
      const full = join(dir, file);
      const data = readFileSync(full);
      const format = imageFormat(data);
      if (format === "webp" && isAnimated(data)) {
        if (!ffmpeg) {
          missing(file, "ffmpeg is missing to decode its frames (set FFMPEG)");
          continue;
        }
        let composed: string[];
        try {
          composed = composeWebp(ffmpeg, data, scratch);
        } catch (error) {
          missing(file, (error as Error).message);
          continue;
        }
        if (composed.length === 0)
          missing(file, "the animation decodes to no frames");
        frames(file, composed);
      } else if (format === "ico") {
        // Every stream of an icon, not only the one a converter would pick.
        const streams = iconStreams(data);
        if (streams.length === 0) missing(file, "the icon has no stream");
        const paths: string[] = [];
        for (const stream of streams)
          if ("problem" in stream) missing(file, stream.problem);
          else {
            paths.push(scratch(stream.ext));
            writeFileSync(paths[paths.length - 1], stream.data);
          }
        frames(file, paths);
      } else if (
        (format === "gif" && isAnimated(data)) ||
        (format === "png" && isAnimated(data)) ||
        !["png", "jpeg", "webp"].includes(format)
      ) {
        if (!ffmpeg) {
          missing(
            file,
            "ffmpeg is missing to split or convert it (set FFMPEG)",
          );
          continue;
        }
        const out = join(work, `${++serial}`);
        const converted = run(ffmpeg, [
          "-v",
          "error",
          ...(format === "png" ? ["-f", "apng"] : []),
          "-i",
          full,
          "-fps_mode",
          "passthrough",
          `${out}-%05d.png`,
        ]);
        const made = readdirSync(work)
          .filter((n) => n.startsWith(`${serial}-`))
          .sort()
          .map((n) => join(work, n));
        if (converted.status !== 0 || made.length === 0)
          add({ check: "ocr", file, detail: "the image could not be decoded" });
        else frames(file, made);
      } else frames(file, [full]);
    }
    for (const file of svgs) {
      if (!resvg) {
        missing(file, "resvg is missing to render it (set RESVG)");
        continue;
      }
      const png = scratch(".png");
      const rendered = run(resvg, ["--width", "2000", join(dir, file), png]);
      if (rendered.status !== 0)
        add({ check: "ocr", file, detail: "the SVG could not be rendered" });
      else frames(file, [png]);
    }
    scanned.ocrFrames = jobs.length;
    // Every frame is read three times. Small type is misread at its own size
    // (an invented name read as a private one, one letter off), so below
    // 1600 px wide each pass reads it at twice its size. The colour pass is
    // tesseract's default. Its global threshold, taken per colour channel,
    // loses grey text on a coloured gradient and dim text in a dark sidebar,
    // so two greyscale passes follow with a local (adaptive Otsu) threshold:
    // one as the image is, for dark text on light ground, one inverted, for
    // light text on dark ground. They read noise and icons as short words and
    // allowed hosts one letter off, so only the private list is checked in
    // them, and a hit of fewer than five letters only as a whole word on one
    // OCR line; hosts and addresses come from the colour pass.
    const scale = "scale=w='if(lt(iw,1600),iw*2,iw)':h=-2:flags=lanczos";
    const adaptive = ["-c", "thresholding_method=1"];
    const passes = [
      { filter: scale, args: [] as string[] },
      { filter: `format=gray,${scale}`, args: adaptive },
      { filter: `format=gray,negate,${scale}`, args: adaptive },
    ];
    const prepare = (path: string, filter: string) => {
      const png = scratch(".png");
      const made = run(ffmpeg as string, [
        "-v",
        "error",
        "-i",
        path,
        "-frames:v",
        "1",
        "-vf",
        filter,
        png,
      ]);
      return made.status === 0 ? png : undefined;
    };
    const threads = Math.max(4, Math.min(16, availableParallelism() - 1));
    await pool(jobs, threads, async (job) => {
      for (const [i, pass] of passes.entries()) {
        const what = `${job.where}, pass ${i + 1} of ${passes.length}`;
        const input = ffmpeg ? prepare(job.path, pass.filter) : job.path;
        let text =
          input === undefined
            ? undefined
            : await ocr(tesseract, input, pass.args);
        if (text === undefined && i === 0 && ffmpeg) {
          // As a plain PNG at its own size: read, but small type less well.
          const png = prepare(job.path, "null");
          if (png) text = await ocr(tesseract, png, pass.args);
          if (text !== undefined)
            add({
              check: "ocr",
              file: job.file,
              detail: `${what}: read only at its own size, the enlarged image could not be made or read`,
            });
        }
        if (text === undefined)
          add({
            check: "ocr",
            file: job.file,
            detail: `${what}: the image could not be read`,
          });
        else scanText(job.file, text, job.where, i > 0);
        // Without ffmpeg only the first pass can run; that is reported below.
        if (!ffmpeg) break;
      }
    });
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  if (!ffmpeg)
    for (const file of [...images, ...svgs])
      missing(
        file,
        "ffmpeg is missing for the enlarged and greyscale passes (set FFMPEG)",
      );
}

function secrets(dir: string, add: (f: Finding) => void) {
  const gitleaks = tool("gitleaks", "GITLEAKS");
  if (!gitleaks) {
    add({
      check: "secrets",
      file: ".",
      detail: "not checked: gitleaks is missing (set GITLEAKS)",
    });
    return;
  }
  const work = mkdtempSync(join(tmpdir(), "zack-gitleaks-"));
  try {
    const report = join(work, "report.json");
    const result = run(gitleaks, [
      "dir",
      dir,
      "--no-banner",
      "--redact=100",
      "--exit-code",
      "0",
      "--report-format",
      "json",
      "--report-path",
      report,
    ]);
    if (result.status !== 0 || !existsSync(report)) {
      add({
        check: "secrets",
        file: ".",
        detail: `gitleaks failed: ${result.stderr.trim().slice(0, 300)}`,
      });
      return;
    }
    for (const leak of JSON.parse(readFileSync(report, "utf8")) as {
      File: string;
      StartLine: number;
      RuleID: string;
    }[])
      add({
        check: "secrets",
        file: leak.File.startsWith(dir)
          ? leak.File.slice(dir.length + 1)
          : leak.File,
        line: leak.StartLine,
        detail: `gitleaks rule ${leak.RuleID}`,
      });
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

function workflows(dir: string, add: (f: Finding) => void) {
  const actionlint = tool("actionlint", "ACTIONLINT");
  if (!existsSync(join(dir, ".github/workflows"))) return;
  if (!actionlint) {
    add({
      check: "workflows",
      file: ".github/workflows",
      detail: "not checked: actionlint is missing (set ACTIONLINT)",
    });
    return;
  }
  // One file at a time on stdin: an export has no .git for actionlint to find.
  for (const name of readdirSync(join(dir, ".github/workflows"))) {
    if (!/\.ya?ml$/.test(name)) continue;
    const file = `.github/workflows/${name}`;
    const result = run(
      actionlint,
      [
        "-no-color",
        "-format",
        "{{range $err := .}}{{$err.Line}}\t{{$err.Message}}\n{{end}}",
        "-stdin-filename",
        file,
        "-",
      ],
      { cwd: dir, input: readFileSync(join(dir, file), "utf8") },
    );
    for (const line of result.stdout.split("\n").filter(Boolean)) {
      const [at, message] = line.split("\t");
      add({
        check: "workflows",
        file,
        line: Number(at),
        detail: `actionlint: ${message}`,
      });
    }
    if (result.status !== 0 && !result.stdout.trim())
      add({
        check: "workflows",
        file,
        detail: `actionlint failed: ${result.stderr.trim().slice(0, 300)}`,
      });
  }
}

function licences(
  dir: string,
  root: string | undefined,
  manifest: Manifest,
  add: (f: Finding) => void,
  scanned: Record<string, number>,
) {
  const { allowed, exceptions, packages: reviewed } = manifest.licenses;
  const platformReviewed = manifest.licenses.platformPackages ?? {};
  const check = (id: string, license: string | undefined, file: string) => {
    if (reviewed[id]) return;
    if (!license) {
      add({ check: "licences", file, detail: `${id} declares no licence` });
      return;
    }
    const verdict = licenceVerdict(license, allowed, exceptions);
    if (verdict === "invalid")
      add({
        check: "licences",
        file,
        detail: `${id} has the malformed licence expression "${license}"`,
      });
    else if (verdict === "not-allowed")
      add({
        check: "licences",
        file,
        detail: `${id} is ${license}, which is not on the allowed list`,
      });
  };

  // JavaScript: every package in the audited tree's bun.lock, read from an installed copy of exactly that lockfile.
  const lockText = readFileSync(join(dir, "bun.lock"), "utf8");
  const checkout = matchingCheckout(dir, root);
  if (!checkout)
    add({
      check: "licences",
      file: "bun.lock",
      detail:
        "not checked: install the audited commit's dependencies (`bun install --frozen-lockfile` in a checkout of that commit)",
    });
  else {
    const { lock, installed } = javascriptLock(dir, checkout);
    let read = 0;
    let platform = 0;
    const usedPlatform = new Set<string>();
    for (const [, entry] of Object.entries(lock.packages)) {
      const [spec, , meta] = entry as [
        string,
        string?,
        Record<string, unknown>?,
      ];
      const at = spec.lastIndexOf("@");
      const name = spec.slice(0, at);
      const version = spec.slice(at + 1);
      if (version.startsWith("workspace:")) continue;
      const pkg = installed(name, version);
      // A build for one platform is absent wherever the audit runs on another,
      // so its licence is reviewed in the manifest whether or not it is installed here.
      const isPlatform = !!meta && ("os" in meta || "cpu" in meta);
      const bundled = meta?.bundled === true;
      const reviewed = platformReviewed[spec];
      if (bundled && reviewed) usedPlatform.add(spec);
      if (isPlatform) {
        if (!reviewed) {
          add({
            check: "licences",
            file: "bun.lock",
            detail: `${spec} is built for one platform and has no reviewed licence in licenses.platformPackages`,
          });
          continue;
        }
        usedPlatform.add(spec);
      }
      if (!pkg) {
        // A bundled package ships inside its parent; when it is not unpacked here, its licence is reviewed too.
        if (isPlatform || (bundled && reviewed)) {
          platform++;
          check(spec, reviewed, "bun.lock");
        } else
          add({
            check: "licences",
            file: "bun.lock",
            detail: `${spec} is missing from the installed packages`,
          });
        continue;
      }
      read++;
      const license = declaredLicence(pkg);
      if (reviewed && license !== reviewed)
        add({
          check: "licences",
          file: manifestPath,
          detail: `licenses.platformPackages says ${reviewed} for ${spec}, the installed package says ${license}`,
        });
      check(spec, license, "bun.lock");
    }
    for (const spec of Object.keys(platformReviewed))
      if (!usedPlatform.has(spec) && !lockText.includes(`"${spec}"`))
        add({
          check: "licences",
          file: manifestPath,
          detail: `licenses.platformPackages lists ${spec}, which bun.lock no longer has`,
        });
    scanned.jsPackages = read;
    scanned.jsPlatformPackagesReviewed = platform;
  }

  // Rust: every package cargo resolves for the desktop app, on every platform, from the audited tree's lockfile.
  const cargoToml = join(dir, "apps/desktop/Cargo.toml");
  if (!existsSync(cargoToml)) return;
  const cargo = tool("cargo", "CARGO", [join(homedir(), ".cargo/bin/cargo")]);
  if (!cargo) {
    add({
      check: "licences",
      file: "apps/desktop/Cargo.lock",
      detail: "not checked: cargo is missing (set CARGO)",
    });
    return;
  }
  const work = mkdtempSync(join(tmpdir(), "zack-audit-cargo-"));
  try {
    const meta = run(
      cargo,
      [
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--manifest-path",
        cargoToml,
      ],
      { env: { ...process.env, CARGO_TARGET_DIR: work } },
    );
    if (meta.status !== 0) {
      add({
        check: "licences",
        file: "apps/desktop/Cargo.lock",
        detail: `cargo metadata failed: ${meta.stderr.trim().slice(-300)}`,
      });
      return;
    }
    const packages = JSON.parse(meta.stdout).packages as {
      name: string;
      version: string;
      license: string | null;
      source: string | null;
    }[];
    let count = 0;
    for (const p of packages) {
      if (!p.source) continue; // the app itself
      count++;
      check(
        `${p.name}@${p.version}`,
        p.license ? crateLicence(p.license) : undefined,
        "apps/desktop/Cargo.lock",
      );
    }
    scanned.rustCrates = count;
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

export function printReport(report: Report, show = false) {
  console.log(
    `\nPublication audit of ${(show && report.unredacted?.dir) || report.dir}`,
  );
  console.log(
    `Scanned: ${Object.entries(report.scanned)
      .map(([k, v]) => `${v} ${k}`)
      .join(", ")}`,
  );
  for (const s of report.skipped) console.log(`Skipped: ${s}`);
  console.log(checks.map((c) => `${c} ${report.counts[c] ?? 0}`).join(" · "));
  for (const f of report.findings) {
    const { file, detail } = (show && f.unredacted) || f;
    console.log(
      `${f.check}\t${file}${f.line ? `:${f.line}` : ""}\t${detail}${show && f.match ? `\t${f.match}` : ""}`,
    );
  }
  console.log(
    report.findings.length === 0
      ? "No findings."
      : `${report.findings.length} findings.`,
  );
}

async function main(argv: string[]) {
  const show = argv.includes("--show");
  const jsonAt = argv.indexOf("--json");
  const json = jsonAt >= 0 ? argv[jsonAt + 1] : undefined;
  const rest = argv.filter(
    (a, i) => !a.startsWith("--") && (jsonAt < 0 || i !== jsonAt + 1),
  );
  let dir = rest[0] ? resolve(rest[0]) : undefined;
  let root: string | undefined;
  let files: string[] | undefined;
  let privateOnly: string[] | undefined;
  let temporary: string | undefined;
  // Any tree that is not an export is never audited without the private
  // list, unless --allow-missing-names says so.
  const privateTree = (d: string) =>
    !isExport(
      parseManifest(readFileSync(join(d, manifestPath), "utf8")),
      walk(d),
      (path) =>
        existsSync(join(d, path)) ? readFileSync(join(d, path)) : undefined,
    );
  // The private list and its excuses are checked against the audited tree and
  // the checkout this runs from, and read, before anything is exported.
  let names: string[] | undefined;
  let excuses: Excuse[] | undefined;
  // --require-names asks for the list for any tree, the public one included.
  const needNames = (isPrivate: boolean, inside: (string | undefined)[]) => {
    if (
      argv.includes("--require-names") ||
      (isPrivate && !argv.includes("--allow-missing-names"))
    ) {
      names = loadNames([], true, inside);
      excuses = loadExcuses(names, inside);
    }
  };
  if (dir) {
    try {
      root = repoRoot();
    } catch {
      root = undefined;
    }
    needNames(privateTree(dir), [dir, root]);
    // Run from the development repository, its private-only list applies.
    const own = root ? join(root, manifestPath) : undefined;
    if (own && existsSync(own)) {
      const list = globsOf(parseManifest(readFileSync(own, "utf8")));
      if (list.length > 0) privateOnly = list;
    }
  } else {
    root = repoRoot();
    requireCleanTree(root);
    const p = plan(root, "HEAD");
    needNames(!p.isPublic, [root]);
    if (p.isPublic) {
      // The public tree: audit the clean checkout itself.
      dir = root;
      files = p.keep.map((k) => k.path);
      console.log(`Auditing the public checkout at ${p.sha} in place.`);
    } else {
      temporary = mkdtempSync(join(tmpdir(), "zack-export-"));
      dir = join(temporary, "tree");
      const result = writeTree(root, "HEAD", dir);
      files = result.written;
      privateOnly = result.privateOnly;
      console.log(
        `Exported ${result.commit} (${result.written.length} files) to audit it.`,
      );
    }
  }
  try {
    if (!statSync(dir).isDirectory())
      throw new Error(`${dir} is not a directory.`);
    const report = await audit(dir, {
      root,
      files,
      names,
      excuses,
      privateOnly,
    });
    printReport(report, show);
    if (json)
      writeFileSync(
        json,
        `${JSON.stringify(report, (k, v) => ((k === "match" || k === "unredacted") && !show ? undefined : v), 2)}\n`,
      );
    process.exitCode = report.findings.length > 0 ? 1 : 0;
  } finally {
    if (temporary) rmSync(temporary, { recursive: true, force: true });
  }
}

if (import.meta.main)
  await main(process.argv.slice(2)).catch((error: Error) => {
    console.error(error.message);
    process.exit(1);
  });
