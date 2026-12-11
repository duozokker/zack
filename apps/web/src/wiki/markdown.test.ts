import { getSchema, type JSONContent } from "@tiptap/core";
import { renderToHTMLString } from "@tiptap/static-renderer/pm/html-string";
import { describe, expect, it } from "vitest";
import { escapeText } from "./editor/escape";
import {
  documentExtensions,
  parseMarkdown,
  serializeMarkdown,
  writeBack,
} from "./editor/extensions";
import { allowedHref, textOf } from "./editor/nodes";

/**
 * Markdown is the truth: agents read and write wiki pages as Markdown, the
 * editor only shows them. Everything the editor can produce must come back
 * unchanged, and Markdown written by hand must survive with its meaning.
 */
const roundTrip = (source: string) => serializeMarkdown(parseMarkdown(source));
const schema = getSchema(documentExtensions());
const same = (a: JSONContent, b: JSONContent) =>
  schema.nodeFromJSON(a).eq(schema.nodeFromJSON(b));

/** Every block and mark, written the way the editor writes it. */
const canonical = {
  paragraph: "Ein Absatz mit Umlauten: Größe, Maß, Übergabe.",
  headings:
    "# Eins\n\n## Zwei\n\n### Drei\n\n#### Vier\n\n##### Fünf\n\n###### Sechs",
  marks:
    "**fett**, *kursiv*, ~~durchgestrichen~~, `code`, ==markiert== und ***fett kursiv***",
  nestedMarks:
    "**fett mit *kursiv* darin** und [**fetter** Link](https://example.com)",
  links:
    "[Seite](/wiki/onboarding), [Projekt](/projekte/tonregal), [Z-12 Login reparieren](/?t=12) und https://example.com/pfad_mit_unterstrich",
  linkTitle: '[Link](https://example.com "Mit Titel")',
  person: "Frag @toni oder @claude-toni.",
  hardBreak: "Zeile eins\\\nZeile zwei",
  bullets: "- eins\n- zwei\n  - zwei a\n    - zwei a i\n- drei",
  ordered: "1. eins\n2. zwei\n   1. zwei a\n3. drei",
  orderedStart: "3. drei\n4. vier",
  tasks: "- [ ] offen\n- [x] erledigt\n  - [ ] Teilaufgabe",
  quote: "> Zitat mit **fett**\n>\n> > verschachtelt",
  callouts: [
    "> [!NOTE]\n> Hinweis",
    "> [!TIP]\n> Tipp",
    "> [!IMPORTANT]\n> Wichtig",
    "> [!WARNING]\n> Warnung mit **fett**\n>\n> - und Liste",
    "> [!CAUTION]\n> Achtung",
  ].join("\n\n"),
  details:
    "<details>\n<summary>Mehr *dazu*</summary>\n\nInhalt mit **fett**\n\n- Punkt\n\n</details>",
  nestedDetails:
    "<details>\n<summary>Außen</summary>\n\n<details>\n<summary>Innen</summary>\n\nTief\n\n</details>\n\n</details>",
  code: "```ts\nconst answer = 2 * 21; // a_b <tag> & `tick`\n```",
  codeNoLanguage: "```\nplain\n```",
  longFence: "````md\n```js\nx\n```\n````",
  mermaid: "```mermaid\ngraph TD\n  A[Start] --> B{Fertig?}\n```",
  artifact:
    '```html artifact\n<button onclick="alert(1)">*nicht* fett</button>\n```',
  table:
    "| Werkzeug | Wer  | Notiz                  |\n| -------- | ---- | ---------------------- |\n| Zack     | alle | Aufgaben \\| Wiki       |\n| Figma    | Mara | erste<br>zweite Zeile |",
  image: "![Büroplan](/api/v1/files/0b7c2a8e-1111-4c4c-9999-123456789abc)",
  imageWidth: '![Architektur](/api/v1/files/abc "=480")',
  imageNoCaption: "![](/api/v1/files/abc)",
  rule: "Oben\n\n---\n\nUnten",
  rawHtml: '<div align="center">\n  <b>Mitte</b>\n</div>',
  rawInline: "Taste <kbd>Strg</kbd> und H<sub>2</sub>O",
  frontMatter: "---\ntitle: Vorne\n---\n\nText",
  footnote: "Mit Fußnote[^1].\n\n[^1]: Die Fußnote.",
  plainSymbols:
    "snake_case, a < b, AT&T, [intern], 3 * 4, 50 % mehr, ca. 5 ~ 6, C# und 1+1=2",
};

describe("wiki markdown: what the editor writes comes back unchanged", () => {
  for (const [name, source] of Object.entries(canonical))
    it(name, () => {
      expect(roundTrip(source)).toBe(source);
    });

  it("a whole document with everything in it", () => {
    const { frontMatter, ...rest } = canonical;
    // Front matter only counts at the very top.
    // A paragraph between fixtures keeps two lists of one kind apart.
    const whole = [frontMatter, ...Object.values(rest)].join("\n\nAbsatz.\n\n");
    expect(roundTrip(whole)).toBe(whole);
  });
});

/** Markdown an agent or person wrote by hand → what is stored after an edit. */
const handWritten: [string, string, string][] = [
  ["setext headings", "Titel\n=====\n\nUnter\n-----", "# Titel\n\n## Unter"],
  [
    "star and plus bullets",
    "* eins\n* zwei\n\n+ drei",
    "- eins\n- zwei\n- drei",
  ],
  ["underscore emphasis", "__fett__ und _kursiv_", "**fett** und *kursiv*"],
  ["paren ordered list", "1) eins\n2) zwei", "1. eins\n2. zwei"],
  [
    "reference links",
    "Ein [Link][r].\n\n[r]: https://example.com",
    "Ein [Link](https://example.com).",
  ],
  ["autolinks", "<https://example.com>", "https://example.com"],
  ["two-space break", "eins  \nzwei", "eins\\\nzwei"],
  ["indented code", "    code", "```\ncode\n```"],
  ["tilde fence", "~~~py\nx = 1\n~~~", "```py\nx = 1\n```"],
  [
    "table without padding",
    "|a|b|\n|-|-|\n|1|2|",
    "| a   | b   |\n| --- | --- |\n| 1   | 2   |",
  ],
  [
    "aligned table",
    "| a | b |\n|:--|--:|\n| 1 | 2 |",
    "| a   | b   |\n| :--- | ---: |\n| 1   | 2   |",
  ],
  ["escaped star", "Ein \\*Stern\\*", "Ein \\*Stern\\*"],
  ["lowercase alert", "> [!note]\n> klein", "> [!NOTE]\n> klein"],
  [
    "details on one line",
    "<details><summary>Kurz</summary>\n\nInhalt\n\n</details>",
    "<details>\n<summary>Kurz</summary>\n\nInhalt\n\n</details>",
  ],
  ["entities", "&copy; und &amp; und &#64;", "&copy; und & und @"],
];

describe("wiki markdown: hand-written Markdown keeps its meaning", () => {
  for (const [name, source, stored] of handWritten)
    it(name, () => {
      const once = roundTrip(source);
      expect(once).toBe(stored);
      expect(roundTrip(once)).toBe(once);
      expect(textOf(parseMarkdown(once)).replace(/\s/g, "")).toBe(
        textOf(parseMarkdown(source)).replace(/\s/g, ""),
      );
    });

  it("an agent's page survives a person's edit elsewhere untouched", () => {
    const agent = [
      "# Release-Notizen",
      "Wir nutzen `snake_case` in der API, also user_id statt userId.",
      "Achtung: a < b && c > d gilt nur für AT&T-Kunden.",
      "<!-- generiert von claude-toni -->",
      "| Feld | Typ |\n| --- | --- |\n| user_id | uuid |",
    ].join("\n\n");
    const stored = roundTrip(agent);
    const edited = parseMarkdown(stored);
    edited.content?.push({
      type: "paragraph",
      content: [{ type: "text", text: "Ergänzt von Hand." }],
    });
    const after = serializeMarkdown(edited);
    expect(after.startsWith(stored)).toBe(true);
    expect(after).toContain("user_id statt userId");
    expect(after).toContain("a < b && c > d gilt nur für AT&T-Kunden.");
    expect(after).toContain("<!-- generiert von claude-toni -->");
  });
});

describe("wiki markdown: an edit rewrites only the blocks it touched", () => {
  const agent = [
    "Titel\n=====",
    "Siehe [die Regeln][regeln] und [Ablauf][].",
    "* eins\n* zwei",
    "Mittlerer Absatz.",
    "[regeln]: /wiki/regeln\n[ablauf]: /wiki/ablauf",
  ].join("\n\n");
  const edit = (change: (blocks: JSONContent[]) => void) => {
    const doc = parseMarkdown(agent);
    change(doc.content ?? []);
    return { doc, stored: writeBack(agent, doc) };
  };

  it("keeps untouched blocks and reference definitions as written", () => {
    const { doc, stored } = edit((blocks) =>
      blocks.splice(3, 1, {
        type: "paragraph",
        content: [{ type: "text", text: "Geändert." }],
      }),
    );
    expect(stored).toBe(
      [
        "Titel\n=====",
        "Siehe [die Regeln][regeln] und [Ablauf][].",
        "* eins\n* zwei",
        "Geändert.",
        "[regeln]: /wiki/regeln\n[ablauf]: /wiki/ablauf",
      ].join("\n\n"),
    );
    expect(same(parseMarkdown(stored), doc)).toBe(true);
  });

  it("ignores the empty last line the editor keeps", () => {
    const doc = parseMarkdown(agent);
    doc.content?.push({ type: "paragraph" });
    expect(writeBack(agent, doc)).toBe(agent);
  });

  it("drops a deleted block and nothing else", () => {
    const { stored } = edit((blocks) => blocks.splice(2, 1));
    expect(stored).not.toContain("eins");
    expect(stored).toContain("[regeln]: /wiki/regeln");
    expect(stored.startsWith("Titel\n=====")).toBe(true);
  });

  it("writes everything fresh when the blocks do not line up", () => {
    const doc = parseMarkdown("a\n\n\n\n\nb");
    expect(writeBack("a\n\n\n\n\nb", doc)).toBe(serializeMarkdown(doc));
  });
});

/** A small deterministic generator, so failures reproduce. */
function random(seed: number) {
  let state = seed;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
}
const alphabet = [
  ..."abcXYZ äöüß 0123456789 ",
  ..."*_~`=[]()<>!#&+-.:|\\/\"'@^{}%$?",
  " ",
  " ",
  "a",
  "e",
];
function words(next: () => number, length: number) {
  let text = "";
  for (let i = 0; i < length; i++)
    text += alphabet[Math.floor(next() * alphabet.length)];
  return text.replace(/\s+/g, " ").trim() || "x";
}
const markSets: JSONContent["marks"][] = [
  [],
  [{ type: "bold" }],
  [{ type: "italic" }],
  [{ type: "strike" }],
  [{ type: "highlight" }],
  [{ type: "code" }],
  [{ type: "bold" }, { type: "italic" }],
  [{ type: "link", attrs: { href: "https://example.com/x" } }],
];

describe("wiki markdown: any text in any mark and block survives", () => {
  it("random text with Markdown characters, 400 documents", () => {
    const next = random(42);
    const failures: string[] = [];
    for (let run = 0; run < 400; run++) {
      const inline = (): JSONContent[] => {
        const parts: JSONContent[] = [];
        const count = 1 + Math.floor(next() * 3);
        for (let i = 0; i < count; i++) {
          const marks = markSets[Math.floor(next() * markSets.length)];
          const text = words(next, 1 + Math.floor(next() * 14));
          parts.push({
            type: "text",
            text,
            ...(marks?.length ? { marks } : {}),
          });
          if (i < count - 1) parts.push({ type: "text", text: " " });
        }
        return parts;
      };
      const kind = Math.floor(next() * 5);
      const block: JSONContent =
        kind === 0
          ? { type: "paragraph", content: inline() }
          : kind === 1
            ? { type: "heading", attrs: { level: 2 }, content: inline() }
            : kind === 2
              ? {
                  type: "bulletList",
                  content: [
                    {
                      type: "listItem",
                      content: [{ type: "paragraph", content: inline() }],
                    },
                  ],
                }
              : kind === 3
                ? {
                    type: "blockquote",
                    content: [{ type: "paragraph", content: inline() }],
                  }
                : {
                    type: "table",
                    content: [
                      {
                        type: "tableRow",
                        content: [
                          {
                            type: "tableHeader",
                            content: [{ type: "paragraph", content: inline() }],
                          },
                        ],
                      },
                      {
                        type: "tableRow",
                        content: [
                          {
                            type: "tableCell",
                            content: [{ type: "paragraph", content: inline() }],
                          },
                        ],
                      },
                    ],
                  };
      // Normalise through the schema first (adjacent equal marks merge).
      const doc = schema
        .nodeFromJSON({ type: "doc", content: [block] })
        .toJSON() as JSONContent;
      const stored = serializeMarkdown(doc);
      const back = parseMarkdown(stored);
      if (!same(back, doc) && textOf(doc).trim())
        failures.push(
          `${JSON.stringify(textOf(doc))} → ${JSON.stringify(stored)}`,
        );
    }
    expect(failures.slice(0, 5)).toEqual([]);
  });
});

describe("minimal escaping", () => {
  it("leaves harmless characters alone", () => {
    expect(escapeText("snake_case a < b AT&T [x] 3 * 4", false)).toBe(
      "snake_case a < b AT&T [x] 3 * 4",
    );
  });
  it("escapes what would format", () => {
    expect(escapeText("*fett* _x_ `c` ==m== ~~s~~", false)).toBe(
      "\\*fett\\* \\_x\\_ \\`c\\` \\=\\=m\\=\\= \\~\\~s\\~\\~",
    );
    expect(escapeText("[a](b) <div> &amp;", false)).toBe(
      "\\[a\\](b) &lt;div> &amp;amp;",
    );
  });
  it("escapes block syntax at the start of a line only", () => {
    expect(escapeText("# nicht Titel", true)).toBe("\\# nicht Titel");
    expect(escapeText("- kein Punkt", true)).toBe("\\- kein Punkt");
    expect(escapeText("1. kein Punkt", true)).toBe("1\\. kein Punkt");
    expect(escapeText("> kein Zitat", true)).toBe("\\> kein Zitat");
    expect(escapeText("[ ] keine Aufgabe", true)).toBe("\\[ \\] keine Aufgabe");
    expect(escapeText("---", true)).toBe("\\---");
    expect(escapeText("Seite 1. Absatz", true)).toBe("Seite 1. Absatz");
  });
});

describe("what a page may load or open", () => {
  const html = (markdown: string) =>
    renderToHTMLString({
      extensions: documentExtensions({}, "de"),
      content: parseMarkdown(markdown),
    });

  it("loads only the workspace's own images; others stay a link", () => {
    expect(html("![Plan](/api/v1/files/0b1c-2d)")).toContain(
      '<img src="/api/v1/files/0b1c-2d"',
    );
    for (const src of [
      "https://tracker.example.test/pixel.png",
      "//tracker.example.test/pixel.png",
      "/api/v1/files/../../logout",
    ]) {
      const page = html(`![Plan](${src})`);
      expect(page).not.toContain("<img");
      expect(page).toContain("Externes Bild");
    }
  });

  it("opens web, mail, phone and addresses here, nothing else", () => {
    for (const href of ["/wiki/a", "#teil", "https://x.test", "mailto:a@b.c"])
      expect(allowedHref(href)).toBe(true);
    for (const href of ["javascript:alert(1)", "java\tscript:x", "data:x,1"])
      expect(allowedHref(href)).toBe(false);
    expect(html("[klick](javascript:alert(1))")).not.toContain("javascript:");
  });
});
