// Planted cases for the publication export and audit. Every name and host
// here is invented; the manifest exempts this file from those checks.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { deflateSync } from "node:zlib";
import { afterEach, describe, expect, it } from "vitest";
import {
  audit,
  byteMatcher,
  crateLicence,
  decodeText,
  type HostContext,
  hostAllowed,
  hostsIn,
  licenceVerdict,
  loadExcuses,
  loadNames,
  mentionOf,
  nameMatcher,
  walk,
} from "./audit.ts";
import {
  exportAndAudit,
  formatJson,
  globToRegExp,
  isExport,
  type Manifest,
  manifestPath,
  matcher,
  parseManifest,
  publicManifest,
  writeTree,
} from "./export.ts";
import {
  composedWebpFrames,
  iconStreams,
  imageMetadata,
  isAnimated,
  stripImage,
  wavMetadata,
  webpAnimation,
} from "./media.ts";

describe("globs", () => {
  it("lets ** cross directories and * stay inside one", () => {
    expect(globToRegExp("docs/**").test("docs/a/b.md")).toBe(true);
    expect(globToRegExp("docs/*.md").test("docs/a/b.md")).toBe(false);
    expect(globToRegExp("**/*.png").test("a/b/c.png")).toBe(true);
    expect(globToRegExp("**/*.png").test("c.png")).toBe(true);
  });

  it("treats a trailing slash as the whole directory and ignores case", () => {
    const isPrivate = matcher(["notes/plans/", "docs/mock/**/*.html"]);
    expect(isPrivate("notes/plans/q3.md")).toBe("notes/plans/");
    expect(isPrivate("Notes/Plans/Q3.md")).toBe("notes/plans/");
    expect(isPrivate("notes/plans.md")).toBeUndefined();
    expect(isPrivate("docs/mock/old/index.HTML")).toBe("docs/mock/**/*.html");
  });
});

describe("names", () => {
  const match = nameMatcher([
    "Kasimir Fröhlich",
    "Quux",
    "Hollerbach Werke",
    "re:runner-[0-9]+-blue",
  ]);
  const entries = (text: string) =>
    match(text)
      .map((h) => h.entry)
      .sort();
  const at = (hits: { line: number; entry: number }[]) =>
    hits.map(({ line, entry }) => ({ line, entry }));

  it("finds whole names, ignoring case, accents and umlaut spellings", () => {
    expect(entries("Mail from KASIMIR fröhlich today")).toEqual([1]);
    expect(entries("Kasimir Froehlich")).toEqual([1]);
    expect(entries("Kasimir Frohlich")).toEqual([1]);
    expect(entries("quüx")).toEqual([2]);
    expect(entries("Quuxe")).toEqual([]);
    expect(entries("Quux")).toEqual([2]);
  });

  it("finds a name broken over lines, comment leaders and repeated spaces", () => {
    expect(at(match("// Thanks to Kasimir\n// Fröhlich for this"))).toEqual([
      { line: 1, entry: 1 },
    ]);
    expect(entries("Hollerbach    Werke")).toEqual([3]);
    expect(entries("first line\n  * Hollerbach\n  * Werke")).toEqual([3]);
    expect(entries("Kasimir\n\nFröhlich")).toEqual([1]);
  });

  it("finds slugs, handles and camelCase but not ordinary words", () => {
    expect(entries("slug: hollerbach-werke")).toEqual([3]);
    expect(entries("@kasimirfroehlich")).toEqual([1]);
    expect(entries("const quuxClient = 1")).toEqual([2]);
    expect(entries("quuxly")).toEqual([]);
  });

  it("matches private patterns line by line", () => {
    expect(at(match("a\nruns-on: runner-12-blue"))).toEqual([
      { line: 2, entry: 4 },
    ]);
  });

  it("reports each of two overlapping entries", () => {
    // An excuse names one entry; the shorter one inside it must still be found.
    const overlapping = nameMatcher(["Kasimir Fröhlich", "Fröhlich"]);
    expect(at(overlapping("signed: Kasimir Fröhlich"))).toEqual([
      { line: 1, entry: 1 },
      { line: 1, entry: 2 },
    ]);
    const host = nameMatcher(["kieselhafen.example", "KieselHafen"]);
    expect(at(host("https://kieselhafen.example/"))).toEqual([
      { line: 1, entry: 1 },
      { line: 1, entry: 2 },
    ]);
  });

  // Every shape an entry of the list takes, invented. Each must be found in
  // a text that holds it in its own spelling, wherever and however it stands.
  const shapes = [
    "Quill", // one short word
    "QX", // two capitals
    "QVZ", // an acronym
    "Ilka Brandvoll", // first and last name
    "Ute-Marlene", // hyphenated first name
    "Ute-Marlene Brandvoll", // hyphenated first name and last name
    "DeVarnholt", // capitals inside a name
    "Ilka DeVarnholt", // a first name and capitals inside the last
    "Wolkenbruchhain", // one long word
    "KieselHafen", // a product in camelCase
    "kieselhafen.example", // a domain
    "kiesel-hafen", // a slug
    "Dr. Brandvoll", // a title with its dot and a space
    "J. R. Varnholt", // initials
    "build-07.kieselhafen.intern.example", // a host name
    "Jürgen Ølsted", // umlaut and a Nordic letter
    "Maike O'Varn", // an apostrophe
    "Mara Eck", // a junction that folds (a + e) when written together
    "Strauß Werke", // sharp s
  ];
  const letters = (e: string) => (e.match(/\p{L}/gu) ?? []).length;
  const placements: Record<string, (entry: string) => string> = {
    verbatim: (e) => `Notes about ${e} for later.`,
    "upper case": (e) => `NOTES ABOUT ${e.toUpperCase()} FOR LATER.`,
    "lower case": (e) => `notes about ${e.toLowerCase()} for later.`,
    "doubled separators": (e) =>
      `Notes about ${e.replace(/([\s_.\-']+)/g, "$1$1")} for later.`,
    "line start": (e) => `first line\n${e} starts this line\nlast`,
    "line end": (e) => `first line\nthis line ends with ${e}\nlast`,
    "Markdown table cell": (e) =>
      `| Name | Role |\n| --- | --- |\n| ${e} | lead |`,
    "JSON string": (e) => `{\n  "owner": ${JSON.stringify(e)},\n  "n": 1\n}`,
    "mixed-case URL path beside a year": (e) =>
      `https://x.test/Team/2024/${e
        .split(" ")
        .map((w) => w[0].toUpperCase() + w.slice(1))
        .join("")}/Q3Report9/`,
    "JSON with \\n between words": (e) =>
      `{"owner": ${JSON.stringify(e.replaceAll(" ", "\n"))}}`,
    "JSON with \\/ between words": (e) =>
      `{"owner": "${e.replaceAll(" ", "\\/").replaceAll("'", "\\'")}"}`,
    "&ndash; between words": (e) => `<p>${e.replaceAll(" ", "&ndash;")}</p>`,
    "&nbsp; between words": (e) => `<p>${e.replaceAll(" ", "&nbsp;")}</p>`,
    "percent-encoded right after an invalid escape": (e) =>
      `https://x.test/q?n=%E2%FF${encodeURIComponent(e)}%E2`,
    // Hash-like runs hide nothing of five letters or more.
    "path segment with a year and a capital": (e) =>
      letters(e) < 5
        ? `Notes about ${e}.`
        : `https://x.test/Team9q/${e.replaceAll(" ", "")}2026X/Q3Report9z/Final`,
    "with s": (e) => `Notes about ${e}s for later.`,
    "with es": (e) => `Notes about ${e}es for later.`,
    "UTF-16LE text": (e) =>
      decodeText(Buffer.from(`Notes about ${e} for later.`, "utf16le")) ?? "",
    "UTF-16BE text": (e) =>
      decodeText(
        Buffer.from(`Notes about ${e} for later.`, "utf16le").swap16(),
      ) ?? "",
  };

  it("finds every shape of entry in its own spelling, wherever it stands", () => {
    const find = nameMatcher(shapes);
    const missed: string[] = [];
    shapes.forEach((entry, i) => {
      for (const [where, place] of Object.entries(placements))
        if (!find(place(entry)).some((h) => h.entry === i + 1))
          missed.push(`${entry} (${where})`);
    });
    expect(missed).toEqual([]);
  });

  it("finds a name stored escaped, with a number, written together or in camelCase", () => {
    const find = nameMatcher(shapes);
    const found = (text: string) => find(text).map((h) => shapes[h.entry - 1]);
    expect(found('{"by": "J\\u00fcrgen \\u00d8lsted"}')).toContain(
      "Jürgen Ølsted",
    );
    expect(found("<p>J&uuml;rgen &Oslash;lsted</p>")).toContain(
      "Jürgen Ølsted",
    );
    expect(found("<p>J&#252;rgen &#xD8;lsted</p>")).toContain("Jürgen Ølsted");
    expect(found("https://x.test/u/Ilka%20Brandvoll")).toContain(
      "Ilka Brandvoll",
    );
    expect(found("@brandvoll93 and ilkabrandvoll2")).toEqual([
      "Ilka Brandvoll",
    ]);
    expect(found("const ilkaBrandvollProfile = 1")).toContain("Ilka Brandvoll");
    expect(found("kieselHafenClient, KIESELHAFEN")).toContain("KieselHafen");
    expect(found("maraeck@x.test")).toContain("Mara Eck");
    expect(found("Ilka\u00a0Brandvoll and Ilka\u2011Brandvoll")).toContain(
      "Ilka Brandvoll",
    );
    expect(found("Brand\u00advoll")).toEqual([]);
    expect(found("Ilka Brand\u00advoll")).toContain("Ilka Brandvoll");
    // Inside a run that looks like a hash, a long entry is still found.
    expect(found("path/IlkaBrandvoll2024Reports/Quarterly9Final/x")).toContain(
      "Ilka Brandvoll",
    );
    // Short entries are not found inside other words or hex.
    expect(found("qxz 3qvz1 squill")).toEqual([]);
  });

  it("finds an entry of five letters or more in bytes that are not text", () => {
    const find = byteMatcher(shapes);
    const noise = Buffer.from(Array.from({ length: 96 }, (_, i) => i + 1));
    const encodings: Record<string, (t: string) => Buffer> = {
      "UTF-8": (t) => Buffer.from(t),
      "UTF-16LE": (t) => Buffer.from(t, "utf16le"),
      "UTF-16BE": (t) => Buffer.from(t, "utf16le").swap16(),
    };
    const missed: string[] = [];
    shapes.forEach((entry, i) => {
      if ((entry.match(/\p{L}/gu) ?? []).length < 5) return;
      for (const [name, encode] of Object.entries(encodings))
        for (const form of [
          entry,
          entry.toUpperCase(),
          `${entry}s`,
          `${entry}es`,
        ])
          if (
            !find(Buffer.concat([noise, encode(` ${form} `), noise])).includes(
              i + 1,
            )
          )
            missed.push(`${form} (${name})`);
    });
    expect(missed).toEqual([]);
    // Inside a longer word it is not the entry.
    expect(
      find(Buffer.concat([noise, Buffer.from("xquillx", "utf16le"), noise])),
    ).toEqual([]);
  });

  it("finds an entry of two or more words by its initial and reversed with a comma", () => {
    const entries = [
      "Ilka Brandvoll",
      "Ute-Marlene Brandvoll",
      "Jürgen Ølsted",
      "Maike O'Varnholt",
    ];
    const find = nameMatcher(entries);
    const missed: string[] = [];
    entries.forEach((entry, i) => {
      const words = entry.split(" ");
      const first = words[0];
      const last = words[words.length - 1];
      for (const form of [
        `${first[0]}. ${last}`,
        `${first[0]} ${last}`,
        `${first[0]}.${last}`,
        `${last}, ${first}`,
        `${last}, ${first[0]}.`,
        `${last},${first[0]}`,
      ])
        if (!find(`by ${form} today`).some((h) => h.entry === i + 1))
          missed.push(form);
    });
    expect(missed).toEqual([]);
    // A word that only begins like the entry is not one of its forms.
    expect(find("I. Brandvollmer and Brandvoll, Ilkamara")).toEqual([]);
    // An initial touching a digit is a house number, before or after the
    // camelCase split; a bare initial does not reach over a line break,
    // escaped or not; with its dot it does.
    expect(find("Weg 17I Brandvoll, Weg 17IBrandvoll")).toEqual([]);
    expect(find('signed I\nBrandvoll, {"by": "I\\nBRANDVOLL"}')).toEqual([]);
    expect(at(find('{"by": "I.\\nBRANDVOLL"}\nI.\nBrandvoll'))).toEqual([
      { line: 1, entry: 1 },
      { line: 2, entry: 1 },
    ]);
    expect(find("const IBrandvoll = 1")).not.toEqual([]);
    // A camelCase boundary is a word boundary, also for a short entry.
    expect(nameMatcher(["QX"])("seeQXToday")[0]?.whole).toBe(true);
    // Short entries and short last words have every form too.
    const short = nameMatcher(["Ilka Wern", "Odka"]);
    for (const form of ["I. Wern", "I Wern", "Wern, I.", "Wern, Ilka", "Odkas"])
      expect(short(`by ${form} today`)).not.toEqual([]);
  });

  it("matches nothing without a list", () => {
    expect(nameMatcher([])("Kasimir Fröhlich")).toEqual([]);
  });

  it("refuses a missing, unreadable, empty or unusable list", () => {
    const before = process.env.ZACK_PUBLICATION_NAMES;
    const dir = mkdtempSync(join(tmpdir(), "zack-names-"));
    try {
      delete process.env.ZACK_PUBLICATION_NAMES;
      const skipped: string[] = [];
      expect(loadNames(skipped, false, [])).toEqual([]);
      expect(skipped).toHaveLength(1);
      expect(() => loadNames([], true, [])).toThrow(/not set/);
      writeFileSync(join(dir, "empty.txt"), "# nothing yet\n");
      process.env.ZACK_PUBLICATION_NAMES = join(dir, "empty.txt");
      expect(() => loadNames([], true, [])).toThrow(/no entries/);
      process.env.ZACK_PUBLICATION_NAMES = join(dir, "missing.txt");
      expect(() => loadNames([], true, [])).toThrow();
      // Separators only, or a pattern that matches everything, are no entry.
      for (const unusable of [
        "- -\n___\n",
        "Kasimir\n...\n",
        "re:\n",
        "re:.*\n",
      ]) {
        writeFileSync(join(dir, "bad.txt"), unusable);
        process.env.ZACK_PUBLICATION_NAMES = join(dir, "bad.txt");
        expect(() => loadNames([], false, [])).toThrow(/no usable entry/);
      }
      // Invalid UTF-8 is refused by line number, without the line's text.
      writeFileSync(
        join(dir, "latin1.txt"),
        Buffer.concat([
          Buffer.from("Kasimir Fröhlich\nWolken"),
          Buffer.from([0xe4]),
          Buffer.from("bruchhain\n"),
        ]),
      );
      process.env.ZACK_PUBLICATION_NAMES = join(dir, "latin1.txt");
      let message = "";
      try {
        loadNames([], false, []);
      } catch (error) {
        message = (error as Error).message;
      }
      expect(message).toBe(
        "The private file latin1.txt, line 2, is not valid UTF-8.",
      );
      writeFileSync(join(dir, "list.txt"), "Kasimir Fröhlich\n");
      process.env.ZACK_PUBLICATION_NAMES = join(dir, "list.txt");
      expect(loadNames([], true, [])).toEqual(["Kasimir Fröhlich"]);
    } finally {
      if (before === undefined) delete process.env.ZACK_PUBLICATION_NAMES;
      else process.env.ZACK_PUBLICATION_NAMES = before;
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("hosts", () => {
  const hosts = (line: string, context: HostContext = "text") =>
    hostsIn(line, context).map((h) => h.host);

  it("accepts reserved names and exact allow-list entries only", () => {
    expect(hostAllowed("zack.example", [])).toBe(true);
    expect(hostAllowed("a.b.test", [])).toBe(true);
    expect(hostAllowed("github.com", ["github.com"])).toBe(true);
    expect(hostAllowed("api.github.com", ["github.com"])).toBe(false);
    expect(hostAllowed("docs.github.com", [])).toBe(false);
    expect(hostAllowed("intranet.hollerbach-fixture.test", [])).toBe(true);
  });

  it("finds bare, single-label, scheme-relative and SSH hosts", () => {
    expect(hosts("deploy to build-07.lan tonight")).toEqual(["build-07.lan"]);
    expect(hosts("DATABASE_URL=postgres://u:p@dbbox:5432/x")).toEqual([
      "dbbox",
    ]);
    expect(
      hosts('<script src="//cdn.hollerbach-fixture.test/x.js">', "code"),
    ).toEqual(["cdn.hollerbach-fixture.test"]);
    expect(hosts("git@git.hollerbach-fixture.test:team/app.git")).toEqual([
      "git.hollerbach-fixture.test",
    ]);
    expect(hosts("see docs.hollerbach-fixture.test")).toEqual([
      "docs.hollerbach-fixture.test",
    ]);
    expect(hosts("logs on Build-07.LAN")).toEqual(["build-07.lan"]);
    expect(hosts("logs on BuildBox.LAN")).toEqual(["buildbox.lan"]);
  });

  it("finds single-label hosts behind host keys in configuration", () => {
    expect(hosts("host: buildbox", "config")).toEqual(["buildbox"]);
    expect(hosts("DB_HOST=buildbox", "config")).toEqual(["buildbox"]);
    expect(hosts('  "server": "buildbox",', "config")).toEqual(["buildbox"]);
    expect(hosts('  "host": "buildbox",', "data")).toEqual(["buildbox"]);
    expect(hosts("host: localhost\nport: 5432", "config")).toEqual([]);
    expect(hosts("host: buildbox", "text")).toEqual([]);
  });

  it("finds IPv4 and IPv6 literals, not times or Rust paths", () => {
    expect(hosts("server 10.20.30.40 and fd00:12:34::5")).toEqual([
      "10.20.30.40",
      "fd00:12:34::5",
    ]);
    expect(hosts("at 12:30:45 use std::io::Read", "code")).toEqual([]);
  });

  it("reads only network URLs, and single-label hosts outside code", () => {
    expect(hosts("open zack://ideen and file://x/y")).toEqual([]);
    expect(hosts("url: postgres://u:p@dbbox:5432/x", "config")).toEqual([
      "dbbox",
    ]);
    expect(hosts('const u = "http://fixture/x";', "code")).toEqual([]);
    expect(hosts("http://127.0.0.1:3000 and http://[::1]:3000")).toEqual([
      "127.0.0.1",
      "::1",
    ]);
    expect(hosts("see feed::tests and Chrome/140.0.0.0")).toEqual([]);
  });

  it("checks code only in strings, so property access is not a host", () => {
    expect(
      hosts('t("nav.team"); slack("users.info"); a.local', "code"),
    ).toEqual([]);
    expect(hosts('connect("10.1.2.3"); bind("[fd00::5]")', "code")).toEqual([
      "10.1.2.3",
      "fd00::5",
    ]);
    expect(hosts("const at = entry.at; ctx.app.run()", "code")).toEqual([]);
    expect(hosts('fetch("api.hollerbach-fixture.test")', "code")).toEqual([
      "api.hollerbach-fixture.test",
    ]);
  });
});

describe("private-only mentions", () => {
  it("finds the path, not a longer name that starts with it", () => {
    const drafts = mentionOf("docs/drafts");
    expect(drafts.test("see docs/drafts/plan.md")).toBe(true);
    expect(drafts.test("lives in docs/drafts.")).toBe(true);
    expect(drafts.test("bun docs/drafts.ts")).toBe(false);
    expect(drafts.test("docs/draftsman")).toBe(false);
  });
});

describe("licences", () => {
  const allowed = ["MIT", "Apache-2.0", "OFL-1.1"];

  it("reads the deprecated crates.io slash as OR", () => {
    expect(crateLicence("MIT/Apache-2.0")).toBe("MIT OR Apache-2.0");
    expect(licenceVerdict(crateLicence("Unlicense/MIT"), allowed)).toBe(
      "allowed",
    );
    expect(licenceVerdict(crateLicence("GPL-3.0/LGPL-3.0"), allowed)).toBe(
      "not-allowed",
    );
  });
  const verdict = (e: string) => licenceVerdict(e, allowed, ["LLVM-exception"]);

  it("needs one allowed side of OR and both sides of AND", () => {
    expect(verdict("MIT")).toBe("allowed");
    expect(verdict("(MIT OR GPL-3.0-only)")).toBe("allowed");
    expect(verdict("MIT AND GPL-3.0-only")).toBe("not-allowed");
    expect(verdict("Apache-2.0 WITH LLVM-exception")).toBe("allowed");
    expect(verdict("GPL-3.0-only")).toBe("not-allowed");
    expect(verdict("UNLICENSED")).toBe("not-allowed");
  });

  it("rejects malformed expressions and unknown exceptions", () => {
    expect(verdict("MIT WITH Sneaky-exception")).toBe("invalid");
    expect(verdict("(MIT OR Apache-2.0")).toBe("invalid");
    expect(verdict("MIT OR")).toBe("invalid");
    expect(verdict("MIT/Apache-2.0")).toBe("invalid");
    expect(verdict("")).toBe("invalid");
  });
});

const pngSignature = Buffer.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
]);
function pngChunk(type: string, data: Buffer) {
  const head = Buffer.alloc(8);
  head.writeUInt32BE(data.length, 0);
  head.write(type, 4, "ascii");
  return Buffer.concat([head, data, Buffer.alloc(4)]);
}

/** A RIFF container with the given chunks. */
function riff(kind: string, chunks: [string, Buffer][]) {
  const body = Buffer.concat(
    chunks.map(([id, data]) => {
      const head = Buffer.alloc(8);
      head.write(id, 0, "ascii");
      head.writeUInt32LE(data.length, 4);
      return Buffer.concat([head, data, Buffer.alloc(data.length % 2)]);
    }),
  );
  const head = Buffer.alloc(12);
  head.write("RIFF", 0, "ascii");
  head.writeUInt32LE(body.length + 4, 4);
  head.write(kind, 8, "ascii");
  return Buffer.concat([head, body]);
}

/** A GIF with the given number of 1×1 images and an optional comment. */
function gif(images: number, comment?: string) {
  const parts = [Buffer.from("GIF89a"), Buffer.from([1, 0, 1, 0, 0, 0, 0])];
  if (comment)
    parts.push(
      Buffer.from([0x21, 0xfe, comment.length]),
      Buffer.from(comment),
      Buffer.from([0]),
    );
  for (let i = 0; i < images; i++)
    parts.push(
      Buffer.from([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0]),
      Buffer.from([2, 2, 0x44, 0x01, 0]),
    );
  parts.push(Buffer.from([0x3b]));
  return Buffer.concat(parts);
}

describe("media", () => {
  it("composes an animated WebP's partial frames as a viewer shows them", () => {
    // A 4×2 canvas; frame 1 fills it, frame 2 covers the right half and is
    // disposed, frame 3 replaces one pixel without blending.
    const frame = (fill: number, x: number, w: number, flags: number) => {
      const anmf = Buffer.alloc(16);
      anmf.writeUIntLE(x / 2, 0, 3);
      anmf.writeUIntLE(w - 1, 6, 3);
      anmf.writeUIntLE(1, 9, 3); // height - 1
      anmf[15] = flags;
      const sub = Buffer.alloc(9);
      sub.write("VP8L", 0, "ascii");
      sub.writeUInt32LE(1, 4);
      sub[8] = fill;
      return Buffer.concat([anmf, sub]);
    };
    const vp8x = Buffer.alloc(10);
    vp8x.writeUIntLE(3, 4, 3);
    vp8x.writeUIntLE(1, 7, 3);
    const anim = riff("WEBP", [
      ["VP8X", vp8x],
      ["ANIM", Buffer.alloc(6)],
      ["ANMF", frame(10, 0, 4, 0)],
      ["ANMF", frame(20, 2, 2, 0x01)],
      ["ANMF", frame(30, 2, 1, 0x02)],
    ]);
    expect(isAnimated(anim)).toBe(true);
    const animation = webpAnimation(anim);
    expect(
      animation?.frames.map((f) => [f.x, f.width, f.blend, f.dispose]),
    ).toEqual([
      [0, 4, true, false],
      [2, 2, true, true],
      [2, 1, false, false],
    ]);
    for (const f of animation?.frames ?? []) {
      expect(f.still.subarray(0, 4).toString("ascii")).toBe("RIFF");
      expect(f.still.includes(Buffer.from("ANMF"))).toBe(false);
    }
    // The stand-in decoder paints every pixel opaque in the frame's fill byte.
    const decode = (still: Buffer, w: number, h: number) =>
      Buffer.from(
        Array.from({ length: w * h * 4 }, (_, i) =>
          i % 4 === 3 ? 255 : still[still.length - 1],
        ),
      );
    const red = (canvas: Buffer) =>
      [0, 1, 2, 3, 4, 5, 6, 7].map((p) => canvas[p * 4]);
    expect([...composedWebpFrames(anim, decode)].map(red)).toEqual([
      [10, 10, 10, 10, 10, 10, 10, 10],
      [10, 10, 20, 20, 10, 10, 20, 20],
      [10, 10, 30, 0, 10, 10, 30, 0],
    ]);
  });

  it("knows animated PNGs and GIFs from still ones", () => {
    const still = Buffer.concat([
      pngSignature,
      pngChunk("IHDR", Buffer.alloc(13)),
      pngChunk("IEND", Buffer.alloc(0)),
    ]);
    const apng = Buffer.concat([
      pngSignature,
      pngChunk("IHDR", Buffer.alloc(13)),
      pngChunk("acTL", Buffer.alloc(8)),
      pngChunk("IEND", Buffer.alloc(0)),
    ]);
    expect(isAnimated(still)).toBe(false);
    expect(isAnimated(apng)).toBe(true);
    expect(isAnimated(gif(1))).toBe(false);
    expect(isAnimated(gif(3))).toBe(true);
  });

  it("finds PNG text metadata, compressed too, and strips it without touching pixels", () => {
    const idat = pngChunk("IDAT", Buffer.from("pixels"));
    const ztxt = Buffer.concat([
      Buffer.from("Comment\0\0"),
      deflateSync(Buffer.from("by Kasimir Fröhlich")),
    ]);
    const png = Buffer.concat([
      pngSignature,
      pngChunk("IHDR", Buffer.alloc(13)),
      pngChunk("sRGB", Buffer.from([0])),
      pngChunk("tEXt", Buffer.from("Author\0Hollerbach Werke")),
      pngChunk("zTXt", ztxt),
      idat,
      pngChunk("IEND", Buffer.alloc(0)),
    ]);
    const meta = imageMetadata(png);
    expect(meta.kinds).toEqual(["tEXt", "zTXt"]);
    expect(meta.text).toContain("Hollerbach Werke");
    expect(meta.text).toContain("Kasimir Fröhlich");
    const clean = stripImage(png);
    expect(imageMetadata(clean).kinds).toEqual([]);
    expect(clean.includes(idat)).toBe(true);
    expect(clean.includes(Buffer.from("sRGB"))).toBe(true);
  });

  it("finds JPEG comments, GIF comments and WAV text chunks", () => {
    const jpeg = Buffer.from([
      0xff, 0xd8, 0xff, 0xfe, 0x00, 0x07, 0x4b, 0x61, 0x73, 0x69, 0x6d, 0xff,
      0xd9,
    ]);
    expect(imageMetadata(jpeg).kinds).toEqual(["COM"]);
    expect(imageMetadata(stripImage(jpeg)).kinds).toEqual([]);
    expect(imageMetadata(gif(2, "Kasimir")).kinds).toEqual(["comment"]);
    const wav = riff("WAVE", [
      ["fmt ", Buffer.alloc(16)],
      ["LIST", Buffer.from("INFOIART\x08\0\0\0Kasimir\0")],
      ["data", Buffer.alloc(4)],
    ]);
    expect(wavMetadata(wav)?.kinds).toEqual(["LIST"]);
    expect(
      wavMetadata(riff("WAVE", [["fmt ", Buffer.alloc(16)]]))?.kinds,
    ).toEqual([]);
  });

  it("decodes UTF-16 text and refuses other binary data", () => {
    const text = "Kasimir Fröhlich";
    const le = Buffer.concat([
      Buffer.from([0xff, 0xfe]),
      Buffer.from(text, "utf16le"),
    ]);
    const be = Buffer.concat([
      Buffer.from([0xfe, 0xff]),
      Buffer.from(text, "utf16le").swap16(),
    ]);
    expect(decodeText(le)).toBe(text);
    expect(decodeText(be)).toBe(text);
    expect(decodeText(Buffer.from(text.repeat(20), "utf16le"))).toBe(
      text.repeat(20),
    );
    expect(decodeText(Buffer.from([1, 0, 2, 0, 0, 0, 7, 9, 0, 0]))).toBe(
      undefined,
    );
    // Invalid UTF-8 without NUL bytes is not text either.
    expect(decodeText(Buffer.from([0x4b, 0x61, 0xff, 0xfe, 0x73]))).toBe(
      undefined,
    );
  });

  it("splits an icon into every stream it holds", () => {
    const png = Buffer.concat([
      pngSignature,
      pngChunk("IEND", Buffer.alloc(0)),
    ]);
    const dib = Buffer.alloc(40 + 2 * 2 * 4 * 2);
    dib.writeUInt32LE(40, 0);
    dib.writeInt32LE(2, 4);
    dib.writeInt32LE(4, 8); // colour and mask rows
    dib.writeUInt16LE(1, 12);
    dib.writeUInt16LE(32, 14);
    const head = Buffer.alloc(6 + 32);
    head.writeUInt16LE(1, 2);
    head.writeUInt16LE(2, 4);
    head.writeUInt32LE(png.length, 6 + 8);
    head.writeUInt32LE(38, 6 + 12);
    head.writeUInt32LE(dib.length, 22 + 8);
    head.writeUInt32LE(38 + png.length, 22 + 12);
    const icon = Buffer.concat([head, png, dib]);
    const read = (data: Buffer) =>
      iconStreams(data).map((s) => ("problem" in s ? s.problem : s));
    const [first, second] = read(icon) as { ext: string; data: Buffer }[];
    expect([first.ext, second.ext]).toEqual([".png", ".bmp"]);
    expect(first.data.equals(png)).toBe(true);
    expect(second.data.toString("latin1", 0, 2)).toBe("BM");
    expect(second.data.readInt32LE(14 + 8)).toBe(2);
    // A cut-off file or a short bitmap header is reported, not skipped.
    expect(read(icon.subarray(0, 38 + png.length + 20))[1]).toBe(
      "icon entry 2/2 points outside the file",
    );
    const short = Buffer.from(icon);
    short.writeUInt32LE(12, 38 + png.length);
    expect(read(short)[1]).toBe("icon entry 2/2 has no complete bitmap header");
    expect(read(icon.subarray(0, 30))[1]).toBe("icon entry 2/2 is cut off");
  });
});

const minimalManifest = {
  privateOnly: [{ path: "docs/internal/", why: "planning" }],
  publicVariants: [
    {
      path: ".github/workflows/ci.yml",
      from: "scripts/publication/workflows/ci.yml",
      why: "hosted runners",
    },
  ],
  allow: { emailDomains: [], hosts: [], ips: [], homes: [] },
  exempt: {},
  reviewedFiles: {},
  licenses: { allowed: [], exceptions: [], packages: {}, platformPackages: {} },
  largeFiles: { maxBytes: 1_000_000, allowed: [] },
  assets: { extensions: [], notices: "THIRD_PARTY_NOTICES.md", own: [] },
};

/** The manifest as the export writes it into the public tree. */
const publicShape = {
  ...minimalManifest,
  privateOnly: undefined,
  publicVariants: [{ path: ".github/workflows/ci.yml", why: "hosted runners" }],
};

describe("export and audit", () => {
  let dir: string;
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  function git(cwd: string, ...args: string[]) {
    const run = spawnSync("git", args, {
      cwd,
      env: {
        ...process.env,
        GIT_CONFIG_GLOBAL: "/dev/null",
        GIT_CONFIG_NOSYSTEM: "1",
        GIT_AUTHOR_NAME: "Test",
        GIT_AUTHOR_EMAIL: "test@example.test",
        GIT_COMMITTER_NAME: "Test",
        GIT_COMMITTER_EMAIL: "test@example.test",
      },
    });
    if (run.status !== 0) throw new Error(run.stderr.toString());
    return run.stdout.toString().trim();
  }

  function write(root: string, path: string, data: string | Buffer) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), data);
  }

  function repository(manifest: object = minimalManifest) {
    dir = mkdtempSync(join(tmpdir(), "publication-"));
    const repo = join(dir, "repo");
    mkdirSync(repo);
    git(repo, "init", "-q", "-b", "main");
    write(repo, manifestPath, JSON.stringify(manifest));
    write(repo, ".github/workflows/ci.yml", "runs-on: [build-box]\n");
    write(repo, "scripts/publication/workflows/ci.yml", publicCi);
    write(repo, "docs/internal/plan.md", "private\n");
    write(repo, "Docs/Internal/Renamed.md", "private, other capitals\n");
    write(repo, "docs/guide.md", "public\n");
    write(repo, "run.sh", "#!/bin/sh\n");
    chmodSync(join(repo, "run.sh"), 0o755);
    return repo;
  }

  const publicCi =
    "# Public variant of .github/workflows/ci.yml.\nruns-on: ubuntu-24.04\n";

  function commit(repo: string) {
    git(repo, "add", "-A");
    git(repo, "commit", "-q", "-m", "change");
  }

  it("writes the committed tree without private paths and with the public workflows", () => {
    const repo = repository();
    commit(repo);
    write(repo, "untracked.txt", "not committed\n");

    const out = join(dir, "out");
    const result = writeTree(repo, "HEAD", out);

    expect(result.public).toBe(false);
    expect(result.leftOut).toEqual([
      "Docs/Internal/Renamed.md",
      "docs/internal/plan.md",
      "scripts/publication/workflows/ci.yml",
    ]);
    expect(result.swapped).toEqual([
      ".github/workflows/ci.yml ← scripts/publication/workflows/ci.yml",
    ]);
    expect(
      readFileSync(join(out, ".github/workflows/ci.yml"), "utf8"),
    ).toContain("ubuntu-24.04");
    expect(existsSync(join(out, "untracked.txt"))).toBe(false);
    expect(readFileSync(join(out, "docs/guide.md"), "utf8")).toBe("public\n");
    expect(statSync(join(out, "run.sh")).mode & 0o111).not.toBe(0);
    expect(() => writeTree(repo, "HEAD", out)).toThrow(/already exists/);
  });

  it("exports a tree whose variants are already in place as it is", () => {
    const repo = repository();
    rmSync(join(repo, "scripts/publication/workflows"), { recursive: true });
    rmSync(join(repo, "docs/internal"), { recursive: true });
    rmSync(join(repo, "Docs"), { recursive: true });
    write(repo, ".github/workflows/ci.yml", publicCi);
    commit(repo);
    const result = writeTree(repo, "HEAD", join(dir, "out"));
    expect(result.public).toBe(true);
    expect(result.swapped).toEqual([]);
    expect(result.written).toContain(".github/workflows/ci.yml");
  });

  it("treats a tree as public only on the export's own evidence", () => {
    // The private workflow in place and its source gone: not an export.
    let repo = repository();
    rmSync(join(repo, "scripts/publication/workflows"), { recursive: true });
    rmSync(join(repo, "docs/internal"), { recursive: true });
    rmSync(join(repo, "Docs"), { recursive: true });
    commit(repo);
    expect(() => writeTree(repo, "HEAD", join(dir, "a"))).toThrow(
      /not an export/,
    );
    rmSync(dir, { recursive: true, force: true });
    // The public workflow in place, but a private-only path still there.
    repo = repository();
    rmSync(join(repo, "scripts/publication/workflows"), { recursive: true });
    write(repo, ".github/workflows/ci.yml", publicCi);
    commit(repo);
    expect(() => writeTree(repo, "HEAD", join(dir, "b"))).toThrow(
      /not an export/,
    );
    // On disk the same rule: the export is one, the private checkout is not.
    rmSync(dir, { recursive: true, force: true });
    repo = repository();
    commit(repo);
    const out = join(dir, "out");
    writeTree(repo, "HEAD", out);
    const onDisk = (root: string) =>
      isExport(minimalManifest as Manifest, walk(root), (path) =>
        existsSync(join(root, path))
          ? readFileSync(join(root, path))
          : undefined,
      );
    expect(onDisk(out)).toBe(true);
    expect(onDisk(repo)).toBe(false);
  });

  it("refuses symlinks, variants that add files and exclusions that match nothing", () => {
    let repo = repository();
    symlinkSync("guide.md", join(repo, "docs/link.md"));
    commit(repo);
    expect(() => writeTree(repo, "HEAD", join(dir, "a"))).toThrow(
      /symbolic link/,
    );
    rmSync(dir, { recursive: true, force: true });

    repo = repository({
      ...minimalManifest,
      publicVariants: [
        ...minimalManifest.publicVariants,
        { path: "new.yml", from: "docs/guide.md", why: "adds a file" },
      ],
    });
    commit(repo);
    expect(() => writeTree(repo, "HEAD", join(dir, "b"))).toThrow(
      /does not replace a tracked file/,
    );
    rmSync(dir, { recursive: true, force: true });

    repo = repository({
      ...minimalManifest,
      publicVariants: [
        { path: "../escape.yml", from: "docs/guide.md", why: "escapes" },
      ],
    });
    commit(repo);
    expect(() => writeTree(repo, "HEAD", join(dir, "c"))).toThrow(
      /leaves the tree/,
    );
    rmSync(dir, { recursive: true, force: true });

    repo = repository({
      ...minimalManifest,
      privateOnly: [
        ...minimalManifest.privateOnly,
        { path: "docs/gone/", why: "was removed" },
      ],
    });
    commit(repo);
    expect(() => writeTree(repo, "HEAD", join(dir, "d"))).toThrow(
      /match nothing[\s\S]*docs\/gone\//,
    );
  });

  it("leaves nothing at the target when the audit finds something", async () => {
    const repo = repository();
    write(repo, "docs/guide.md", "Ask Kasimir\nFröhlich about it.\n");
    commit(repo);
    const out = join(dir, "out");
    const { report } = await exportAndAudit(repo, "HEAD", out, () => {}, {
      names: ["Kasimir Fröhlich"],
      offline: true,
    });
    expect(
      report.findings.map((f) => `${f.check} ${f.file}:${f.line}`),
    ).toEqual(["names docs/guide.md:1"]);
    expect(existsSync(out)).toBe(false);
    expect(readdirSync(dir).sort()).toEqual(["repo"]);
  });

  it("moves a passing export into place, and twice gives the same tree", async () => {
    const repo = repository();
    commit(repo);
    const trees = [join(dir, "one"), join(dir, "two")];
    for (const out of trees) {
      const { report } = await exportAndAudit(repo, "HEAD", out, () => {}, {
        names: ["Kasimir Fröhlich"],
        offline: true,
      });
      expect(report.findings).toEqual([]);
    }
    const listing = (root: string) =>
      readdirSync(root, { recursive: true })
        .map(String)
        .sort()
        .map((f) =>
          statSync(join(root, f)).isFile()
            ? `${f} ${readFileSync(join(root, f)).toString("base64")}`
            : f,
        );
    expect(listing(trees[0])).toEqual(listing(trees[1]));
    expect(readdirSync(dir).sort()).toEqual(["one", "repo", "two"]);
  });

  it("audits every file: under target/, UTF-16, metadata, unknown binaries, stray files", async () => {
    dir = mkdtempSync(join(tmpdir(), "publication-"));
    const tree = join(dir, "tree");
    write(tree, manifestPath, JSON.stringify(publicShape));
    write(tree, "target/notes.md", "Kasimir Fröhlich was here\n");
    write(
      tree,
      "notes/utf16.txt",
      Buffer.concat([
        Buffer.from([0xff, 0xfe]),
        Buffer.from("written by Kasimir Froehlich", "utf16le"),
      ]),
    );
    write(tree, "data.bin", Buffer.from([1, 2, 0, 0, 3, 4, 0, 9, 9, 9]));
    write(
      tree,
      "pic.png",
      Buffer.concat([
        pngSignature,
        pngChunk("IHDR", Buffer.alloc(13)),
        pngChunk("tEXt", Buffer.from("Author\0someone")),
        pngChunk("IEND", Buffer.alloc(0)),
      ]),
    );
    write(tree, "docs/hosts.md", "Deploys go to build-07.lan.\n");
    write(tree, "stray.txt", "not in the inventory\n");
    const files = [
      manifestPath,
      "target/notes.md",
      "notes/utf16.txt",
      "data.bin",
      "pic.png",
      "docs/hosts.md",
    ];
    const report = await audit(tree, {
      names: ["Kasimir Fröhlich"],
      files,
      offline: true,
    });
    expect(report.findings.map((f) => `${f.check} ${f.file}`).sort()).toEqual([
      "files data.bin",
      "files stray.txt",
      "hosts docs/hosts.md",
      "metadata pic.png",
      "names notes/utf16.txt",
      "names target/notes.md",
    ]);
  });

  it("searches the list in every file's bytes: binaries, reviewed files, UTF-16, paths, never exempt", async () => {
    dir = mkdtempSync(join(tmpdir(), "publication-"));
    const tree = join(dir, "tree");
    const pinned = Buffer.from("ok\0\0 runs on runner-7-blue\n");
    // A review by hash answers "nothing reads this file", not the list.
    const reviewedText = Buffer.from("A note for Wolkenbruchhain.\n");
    write(
      tree,
      manifestPath,
      JSON.stringify({
        ...publicShape,
        exempt: { "docs/exempt.md": { checks: ["names"], why: "test" } },
        reviewedFiles: {
          "fonts/pinned.woff2": {
            sha256: createHash("sha256").update(pinned).digest("hex"),
            why: "reviewed",
          },
          "docs/reviewed.md": {
            sha256: createHash("sha256").update(reviewedText).digest("hex"),
            why: "reviewed",
          },
        },
      }),
    );
    write(tree, "fonts/pinned.woff2", pinned);
    write(tree, "docs/reviewed.md", reviewedText);
    write(
      tree,
      "wide-be.bin",
      Buffer.concat([
        Buffer.from(Array.from({ length: 96 }, (_, i) => i + 1)),
        Buffer.from("Wolkenbruchhain", "utf16le").swap16(),
      ]),
    );
    write(
      tree,
      "data.bin",
      Buffer.from([0, 1, ...Buffer.from("WOLKENBRUCHHAIN"), 0, 2]),
    );
    write(
      tree,
      "wide.bin",
      Buffer.concat([
        Buffer.from([0, 7, 0]),
        Buffer.from("wolkenbruchhain", "utf16le"),
      ]),
    );
    write(
      tree,
      "notes/utf16.txt",
      Buffer.concat([
        Buffer.from([0xff, 0xfe]),
        Buffer.from("label runner-3-blue", "utf16le"),
      ]),
    );
    write(tree, "docs/exempt.md", "Wolkenbruchhain\n");
    write(tree, "docs/runner-9-blue.md", "nothing\n");
    const report = await audit(tree, {
      names: ["Kasimir Fröhlich", "Wolkenbruchhain", "re:runner-[0-9]+-blue"],
      offline: true,
    });
    expect(
      report.findings
        .filter((f) => f.check === "names")
        .map((f) => `${f.file}: ${f.detail}`)
        .sort(),
    ).toEqual([
      "data.bin: private list entry 2 in the file's bytes",
      "docs/[private list entry 3].md: path contains private list entry 3",
      "docs/exempt.md: private list entry 2",
      "docs/reviewed.md: private list entry 2",
      "fonts/pinned.woff2: private list entry 3 in the file's bytes",
      "notes/utf16.txt: private list entry 3",
      "wide-be.bin: private list entry 2 in the file's bytes",
      "wide.bin: private list entry 2 in the file's bytes",
    ]);
  });

  it("names an entry in a path or a detail only by its number", async () => {
    dir = mkdtempSync(join(tmpdir(), "publication-"));
    const tree = join(dir, "tree-brandvoll");
    write(tree, manifestPath, JSON.stringify(publicShape));
    write(tree, "docs/notes-ilka-brandvoll.md", "nothing\n");
    write(tree, "docs/Ilka Brandvoll.md", "nothing\n");
    write(tree, "docs/hosts.md", "see https://brandvoll.lan/x\n");
    const report = await audit(tree, {
      names: ["Ilka Brandvoll", "Brandvoll"],
      offline: true,
    });
    // The report as printed and written without --show: no match, no original,
    // and no letter of either of two overlapping entries.
    const { unredacted, ...rest } = report;
    const shown = JSON.stringify({
      ...rest,
      findings: report.findings.map(({ unredacted: _, match: __, ...f }) => f),
    });
    expect(shown).not.toMatch(/brandvoll|ilka/i);
    expect(shown).toContain("docs/notes-[private list entry 1, 2].md");
    expect(shown).toContain("docs/[private list entry 1, 2].md");
    expect(report.dir).toMatch(/tree-\[private list entry 2\]$/);
    // What --show prints is kept beside the finding and the report.
    expect(unredacted?.dir).toBe(tree);
    expect(
      report.findings.some((f) => /brandvoll/i.test(f.unredacted?.file ?? "")),
    ).toBe(true);
  });

  it("excuses a chance hit once, on its line of its file version, for its entry", async () => {
    dir = mkdtempSync(join(tmpdir(), "publication-"));
    const tree = join(dir, "tree");
    write(tree, manifestPath, JSON.stringify(publicShape));
    const a = "Brandvoll here\nBrandvoll and Brandvoll\nOdka\n";
    write(tree, "docs/a.md", a);
    write(tree, "docs/b.md", "Brandvoll here\n");
    const sha = createHash("sha256").update(a).digest("hex");
    const excuse = (n: number, line: number, entry: string, sha256 = sha) => ({
      source: `excuses:${n}`,
      sha256,
      line,
      entry,
    });
    const report = await audit(tree, {
      names: ["Brandvoll", "Odka"],
      offline: true,
      excuses: [
        excuse(1, 1, "Brandvoll"),
        excuse(2, 2, "Brandvoll"),
        excuse(3, 3, "Brandvoll"),
        excuse(4, 1, "Brandvoll", "0".repeat(64)),
      ],
    });
    expect(
      report.findings.map((f) => `${f.file}:${f.line ?? ""} ${f.detail}`),
    ).toEqual([
      "docs/a.md:2 private list entry 1: found 2 times, excused 1",
      "docs/a.md:3 private list entry 2",
      "docs/b.md:1 private list entry 1",
      "excuses:3: this excuse matches nothing: the file changed or the chance hit is gone",
      "excuses:4: this excuse matches nothing: the file changed or the chance hit is gone",
    ]);
  });

  it("reads OCR and text excuses beside the list", () => {
    const before = process.env.ZACK_PUBLICATION_NAMES;
    const at = mkdtempSync(join(tmpdir(), "zack-names-"));
    try {
      writeFileSync(join(at, "names.txt"), "Brandvoll\n");
      const sha = "a".repeat(64);
      writeFileSync(
        join(at, "publication-excuses.txt"),
        `# looked at by a person\n${sha} 3 Brandvoll\n${sha} line 12 Brandvoll\n`,
      );
      process.env.ZACK_PUBLICATION_NAMES = join(at, "names.txt");
      expect(loadExcuses(["Brandvoll"], [])).toEqual([
        {
          source: "publication-excuses.txt:2",
          sha256: sha,
          frame: 3,
          entry: "Brandvoll",
        },
        {
          source: "publication-excuses.txt:3",
          sha256: sha,
          line: 12,
          entry: "Brandvoll",
        },
      ]);
      writeFileSync(
        join(at, "publication-excuses.txt"),
        `${sha} line x Brandvoll\n`,
      );
      expect(() => loadExcuses(["Brandvoll"], [])).toThrow(/line 1: expected/);
    } finally {
      if (before === undefined) delete process.env.ZACK_PUBLICATION_NAMES;
      else process.env.ZACK_PUBLICATION_NAMES = before;
      rmSync(at, { recursive: true, force: true });
    }
  });

  it("refuses a manifest with a key twice in one object", () => {
    // By position only: the key itself may be private.
    expect(() =>
      parseManifest('{"exempt": {}, "allow": {"paths": []}, "exempt": {}}'),
    ).toThrow(/^[^"]*the second at line 1, column 40\.$/);
    expect(() =>
      parseManifest(
        '{\n  "a": {"x": 1, "y": {"x": 2}, "x\\u0020": 3,\n  "x": 4}}',
      ),
    ).toThrow(/the second at line 3, column 3\.$/);
    // The same key in different objects, or a key-like string in a value, is fine.
    expect(
      parseManifest('{"a": {"x": 1}, "b": [{"x": 2}, {"x": 3}], "c": "x:"}'),
    ).toEqual({ a: { x: 1 }, b: [{ x: 2 }, { x: 3 }], c: "x:" });
  });

  it("writes the manifest into the public tree without what describes the development repository", async () => {
    const out = publicManifest(minimalManifest);
    expect(JSON.parse(out)).toEqual({ ...publicShape, privateOnly: undefined });
    expect(out).not.toMatch(/privateOnly|"from"|docs\/internal/);
    // The repository's own manifest comes out in the formatting it is kept in.
    const own = readFileSync(new URL("manifest.json", import.meta.url), "utf8");
    expect(formatJson(JSON.parse(own))).toBe(own.trimEnd());

    const repo = repository();
    commit(repo);
    const tree = join(dir, "out");
    const { report } = await exportAndAudit(repo, "HEAD", tree, () => {}, {
      names: ["Kasimir Fröhlich"],
      offline: true,
    });
    expect(report.findings).toEqual([]);
    const written = readFileSync(join(tree, manifestPath), "utf8");
    expect(written).not.toMatch(/privateOnly|"from"|docs\/internal/);
    // The public tree still knows itself as the public one, and exports as it is.
    const onDisk = (path: string) =>
      existsSync(join(tree, path)) ? readFileSync(join(tree, path)) : undefined;
    expect(isExport(JSON.parse(written), walk(tree), onDisk)).toBe(true);

    // A public tree whose manifest still describes the development repository is reported.
    write(tree, manifestPath, JSON.stringify(minimalManifest));
    const again = await audit(tree, {
      names: ["Kasimir Fröhlich"],
      offline: true,
    });
    expect(
      again.findings.map(
        (f) => `${f.check} ${f.file}: ${f.detail.split(":")[0]}`,
      ),
    ).toEqual([
      `private-only ${manifestPath}: the manifest still lists the private-only paths (privateOnly)`,
      `private-only ${manifestPath}: the manifest still names the development source of .github/workflows/ci.yml (from)`,
      `private-only ${manifestPath}: mentions private-only docs/internal`,
    ]);
  });

  it("reports a public workflow that asks for a self-hosted runner", async () => {
    dir = mkdtempSync(join(tmpdir(), "publication-"));
    const tree = join(dir, "tree");
    write(tree, manifestPath, JSON.stringify(publicShape));
    const label = ["self", "hosted"].join("-");
    write(
      tree,
      ".github/workflows/ci.yml",
      `# Public variant of .github/workflows/ci.yml.\njobs:\n  a:\n    runs-on: [${label.toUpperCase()}, linux]\n`,
    );
    const report = await audit(tree, {
      names: ["Kasimir Fröhlich"],
      offline: true,
    });
    expect(
      report.findings.map((f) => `${f.check} ${f.file}:${f.line}`),
    ).toEqual(["workflows .github/workflows/ci.yml:4"]);
  });
});
