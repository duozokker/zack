import { translator } from "@zack/i18n";
import { describe, expect, it } from "vitest";
import { parseMarkdown, serializeMarkdown } from "./editor/extensions";
import {
  buildSections,
  freeSlug,
  matchesTitle,
  outline,
  slugify,
  tidyMarkdown,
  visibleRows,
} from "./model";

const roundTrip = (source: string) => serializeMarkdown(parseMarkdown(source));

/** Shaped like the Outline importer's output (packages/cli/src/outline-markdown.ts). */
const imported = `# Onboarding für neue Mitarbeitende

Kurzer Absatz mit **fett**, *kursiv*, \`code\` und einem [Link](https://example.com).

## Zugänge

- Slack
  - Kanal #allgemein
  - Kanal #produkt
    - nur lesen
- Google Workspace

1. Laptop abholen
2. Konten anlegen
   1. Mail
   2. Zack

- [ ] Vertrag unterschreiben
- [x] Schlüssel abgeholt

| Werkzeug | Wer | Notiz |
| --- | --- | --- |
| Zack | alle | Aufgaben \\| Wiki |
| Figma | Mara | Design |

![Büroplan](/api/v1/files/0b7c2a8e-1111-4c4c-9999-123456789abc)

---

\`\`\`ts
const answer = 2 * 21; // a_b
\`\`\`

\`\`\`mermaid
graph TD
  A[Start] --> B{Fertig?}
\`\`\`

\`\`\`html artifact
<button onclick="alert(1)">*nicht* fett</button>
\`\`\`

> Fragen an Toni.`;

describe("wiki markdown", () => {
  it("is stable after one normalisation", () => {
    const once = roundTrip(imported);
    expect(roundTrip(once)).toBe(once);
  });

  it("keeps tables, nested lists, task lists, images and blocks", () => {
    const out = roundTrip(imported);
    expect(out).toContain(
      "- Slack\n  - Kanal #allgemein\n  - Kanal #produkt\n    - nur lesen\n- Google Workspace",
    );
    expect(out).toContain("2. Konten anlegen\n   1. Mail\n   2. Zack");
    expect(out).toContain(
      "- [ ] Vertrag unterschreiben\n- [x] Schlüssel abgeholt",
    );
    expect(out).toMatch(/\| Zack +\| alle +\| Aufgaben \\\| Wiki \|/);
    expect(out).toContain(
      "![Büroplan](/api/v1/files/0b7c2a8e-1111-4c4c-9999-123456789abc)",
    );
    expect(out).toContain("```ts\nconst answer = 2 * 21; // a_b\n```");
    expect(out).toContain(
      "```mermaid\ngraph TD\n  A[Start] --> B{Fertig?}\n```",
    );
    expect(out).toContain(
      '```html artifact\n<button onclick="alert(1)">*nicht* fett</button>\n```',
    );
    expect(out).not.toMatch(/\n{3,}/);
  });

  it("uses a longer fence when the code contains one", () => {
    const source = "````md\n```js\nx\n```\n````";
    expect(roundTrip(source)).toBe(source);
  });
});

describe("wiki tree", () => {
  const doc = (
    id: string,
    parentId: string | null,
    project: string | null,
  ) => ({
    id,
    slug: id,
    title: id,
    kind: "note" as const,
    entityType: null,
    draft: false,
    ownerId: null,
    parentId,
    project,
    sort: 0,
    standUpdatedAt: null,
    verifiedAt: null,
    verifyEveryDays: null,
    staleFlaggedAt: null,
    fadedAt: null,
    createdAt: "2026-12-07 18:10:50.17+00",
    updatedAt: "2026-12-07 18:10:50.17+00",
    editor: null,
    pinnedAt: null,
    archivedAt: null,
    stale: false,
    faded: false,
  });

  it("groups by project and nests children, orphans at the top", () => {
    const sections = buildSections(
      [
        doc("a", null, null),
        doc("b", "a", null),
        doc("c", "gone", null),
        doc("d", null, "tonregal"),
      ],
      [{ slug: "tonregal", name: "Tonregal" }],
      "de",
    );
    expect(sections.map((s) => s.label)).toEqual(["Allgemein", "Tonregal"]);
    expect(sections[0].nodes.map((n) => n.slug)).toEqual(["a", "c"]);
    expect(
      visibleRows(sections, new Set(["a"])).map((r) => r.node.slug),
    ).toEqual(["a", "c", "d"]);
  });

  it("matches titles by word starts, umlauts spelled either way", () => {
    expect(matchesTitle("Release-Prozess für Q4", "rel pro")).toBe(true);
    expect(matchesTitle("Übergabe an den Kunden", "uebergabe")).toBe(true);
    expect(matchesTitle("Übergabe an den Kunden", "über kun")).toBe(true);
    expect(matchesTitle("Onboarding", "board")).toBe(true);
    expect(matchesTitle("Onboarding", "x")).toBe(false);
  });

  it("lists headings 1-3 for the page outline", () => {
    const doc = parseMarkdown(
      "# Eins\n\nText\n\n## Zwei **fett**\n\n#### Vier\n\n### Drei",
    );
    expect(outline(doc)).toEqual([
      { level: 1, text: "Eins", index: 0 },
      { level: 2, text: "Zwei fett", index: 1 },
      { level: 3, text: "Drei", index: 3 },
    ]);
  });

  it("makes German slugs", () => {
    expect(slugify("Übergabe für Größen & Maße")).toBe(
      "uebergabe-fuer-groessen-masse",
    );
    expect(slugify("!!!")).toBe("dokument");
    expect(
      freeSlug("Onboarding", new Set(["onboarding", "onboarding-2"])),
    ).toBe("onboarding-3");
  });

  it("collapses blank lines outside fences only", () => {
    expect(tidyMarkdown("a\n\n\n\nb\n```\n\n\n```")).toBe(
      "a\n\nb\n```\n\n\n```",
    );
  });
});

describe("line breaks in table cells", () => {
  const table = `| Beleg | Notiz |
| --- | --- |
| A-1 | erste Zeile<br>zweite Zeile |`;

  it("parses <br> as a hard break without a DOM", () => {
    const text = JSON.stringify(parseMarkdown(table));
    expect(text).toContain('"type":"hardBreak"');
    expect(text).not.toContain("<br>");
  });

  it("writes the break back as <br> and is stable", () => {
    const once = roundTrip(table);
    expect(once).toContain("| erste Zeile<br>zweite Zeile |");
    expect(roundTrip(once)).toBe(once);
  });
});

describe("block menu and shortcuts", () => {
  it("finds blocks by German and English words, in design order", async () => {
    const { filterItems, slashItems } = await import("./editor/SlashMenu");
    const items = slashItems(
      { upload: () => {}, newSubpage: () => {} },
      translator("de"),
      () => "de",
    );
    expect(items.map((item) => item.group)).toEqual(
      [...items.map((item) => item.group)].sort(
        (a, b) =>
          ["Grundlagen", "Hervorheben", "Einfügen", "Verlinken"].indexOf(a) -
          ["Grundlagen", "Hervorheben", "Einfügen", "Verlinken"].indexOf(b),
      ),
    );
    const titles = (query: string) =>
      filterItems(items, query).map((item) => item.title);
    expect(titles("tab")).toContain("Tabelle");
    expect(titles("table")).toContain("Tabelle");
    expect(titles("heading")).toContain("Überschrift 2");
    expect(titles("hinweis")).toContain("Hinweis");
    expect(titles("unterseite")).toContain("Neue Unterseite");
    expect(titles("xyz")).toEqual([]);
  });

  it("shows shortcuts as key caps for the platform", async () => {
    const { blockTypes, keyCaps } = await import("./editor/blocks");
    expect(keyCaps("Mod-Shift-8", true)).toEqual(["⌘", "⇧", "8"]);
    expect(keyCaps("Mod-Alt-1", false)).toEqual(["Ctrl", "Alt", "1"]);
    // Every block type of the Formatleiste names its shortcut.
    expect(blockTypes.every((type) => type.keys)).toBe(true);
  });
});
