import { readdirSync, readFileSync } from "node:fs";
import { fieldLimits, textLimits } from "@zack/core/text-limits";
import { describe, expect, it } from "vitest";
import { fitTo, inputLimit } from "./limits";

// Every form follows the server's table (packages/core/src/text-limits.ts):
// a person's own text has no cap, a cap every writer has is read from the
// table, and only formats (a code, a date, a currency) keep a number.

const web = new URL("../", import.meta.url);
const desktop = new URL("../../../desktop/src/", import.meta.url);
const read = (root: URL, file: string) =>
  readFileSync(new URL(file, root), "utf8");

/** The cap set inside the element or builder chain around `anchor`. */
function capAround(
  source: string,
  anchor: string,
  from: string,
  to: string,
): string | null {
  const at = source.indexOf(anchor);
  expect(at, anchor).toBeGreaterThanOrEqual(0);
  expect(source.indexOf(anchor, at + 1), `${anchor} is unique`).toBe(-1);
  const start = source.lastIndexOf(from, at);
  const end = source.indexOf(to, at);
  const part = source.slice(start, end);
  const cap =
    /maxLength=\{([^}\n]+)\}/.exec(part) ??
    /maxLength:\s*([^\n]+?),?\n/.exec(part) ??
    /\.max_len\(([^()\n]*(?:\([^()]*\))?[^()\n]*)\)/.exec(part);
  return cap ? cap[1].trim() : null;
}

type Place = {
  field: string;
  file: string;
  anchor: string;
  /** What the cap reads, or null: no cap at all. */
  cap: string | null;
  from?: string;
  to?: string;
};

const jsx = { from: "<", to: "/>" };
const reply = { from: "{", to: "run:" };
const rust = { from: "input(", to: ".on_edit(" };

const webPlaces: Place[] = [
  {
    field: "routine title",
    file: "asse/Routines.tsx",
    anchor: 'name="title"',
    cap: 'inputLimit("title", me.kind)',
  },
  {
    field: "routine description",
    file: "asse/Routines.tsx",
    anchor: 'name="body"',
    cap: 'inputLimit("body", me.kind)',
  },
  {
    field: "imported fact in review",
    file: "wiki/ImportReview.tsx",
    anchor: "value={editingEntry.text}",
    cap: null,
  },
  {
    field: "wiki memory note",
    file: "wiki/DocMemory.tsx",
    anchor: 'placeholder={t("webWiki.wasHatSichErgeben")}',
    cap: 'inputLimit("fact", me.kind)',
  },
  {
    field: "wiki Stand",
    file: "wiki/DocMemory.tsx",
    anchor: "value={standDraft}",
    cap: null,
  },
  {
    field: "wiki agent notes",
    file: "wiki/DocMemory.tsx",
    anchor: "value={notesDraft}",
    cap: null,
  },
  {
    field: "Inbox: reason for giving a task back",
    file: "inbox/cards/task.card.tsx",
    anchor: 'placeholder: t("webInbox.reasonOptional")',
    cap: 'inputLimit("declineReason", me.kind)',
    ...reply,
  },
  {
    field: "Inbox: any reply field",
    file: "inbox/CardFrame.tsx",
    anchor: "maxLength={reply.maxLength",
    cap: "reply.maxLength",
  },
  {
    field: "project Stand on the project page",
    file: "projects/ProjectHeader.tsx",
    anchor: 'aria-label={t("webProjects.statusAria")}',
    cap: 'inputLimit("status", me.kind)',
  },
  {
    field: "project Stand in the list",
    file: "projects/Stand.tsx",
    anchor: 'placeholder={t("webProjects.statusPlaceholderShort")}',
    cap: 'inputLimit("status", me.kind)',
  },
  {
    field: "transcript title",
    file: "sources/TranscriptDrop.tsx",
    anchor: "value={title}",
    cap: null,
  },
  {
    field: "transcript instruction",
    file: "sources/TranscriptDrop.tsx",
    anchor: "value={instruction}",
    cap: "fieldLimits.sourceInstruction",
  },
  {
    field: "new key collection name",
    file: "keys/AddKeys.tsx",
    anchor: 'aria-label={t("webKeys.nameDerNeuenSammlung")}',
    cap: "fieldLimits.slug",
  },
  {
    field: "playbook step title",
    file: "ideas/PlaybooksView.tsx",
    anchor: 'placeholder={t("webIdeas.aufgabentitel")}',
    cap: 'inputLimit("title", me.kind)',
  },
];

const desktopPlaces: Place[] = [
  {
    field: "comment",
    file: "views/compose_fields.rs",
    anchor: "pub fn message(",
    cap: null,
    from: "pub fn message(",
    to: "\n}\n",
  },
  {
    field: "reason for restoring a task",
    file: "views/list_tools.rs",
    anchor: '"restore-reason",\n',
    cap: null,
    ...rust,
  },
  {
    field: "transcript title",
    file: "views/capture.rs",
    anchor: '"transcript-title"',
    cap: null,
    ...rust,
  },
  {
    field: "transcript instruction",
    file: "views/capture.rs",
    anchor: '"transcript-instruction"',
    cap: "crate::text_limits::SOURCE_INSTRUCTION",
    ...rust,
  },
  {
    field: "timeline entry title",
    file: "views/timeline.rs",
    anchor: '"timeline-title",\n',
    cap: null,
    ...rust,
  },
  {
    field: "wiki Stand, agent notes, memory note and imported fact",
    file: "views/wiki_memory.rs",
    anchor: "fn area(",
    cap: null,
    from: "fn area(",
    to: "\n}\n",
  },
  {
    field: "wiki memory note's source",
    file: "views/wiki_memory.rs",
    anchor: 'input(&form.source, "wiki-entry-source"',
    cap: "crate::text_limits::FACT_SOURCE",
    ...rust,
  },
];

describe("form limits", () => {
  it.each(webPlaces)("web: $field", (place) => {
    const { from, to } = { ...jsx, ...place };
    expect(
      capAround(read(web, place.file), place.anchor, from, to),
      place.file,
    ).toBe(place.cap);
  });

  it.each(desktopPlaces)("desktop: $field", (place) => {
    const { from, to } = { ...rust, ...place };
    expect(
      capAround(read(desktop, place.file), place.anchor, from, to),
      place.file,
    ).toBe(place.cap);
  });

  it("names the favourite after the task as far as the server takes it", () => {
    const source = read(web, "time/Favourites.tsx");
    expect(source).toContain(
      "label: fitTo(task.title, fieldLimits.favouriteLabel)",
    );
  });

  it("cuts a task's Stand lines and a history search at the server's caps", () => {
    const stand = read(web, "tasks/panel/Stand.tsx");
    expect(stand).toContain("value.slice(0, fieldLimits.standLine)");
    expect(stand).toContain("maxLength={fieldLimits.standLine}");
    const history = read(web, "routes/_app/verlauf.tsx");
    expect(history).toContain(
      "search.suche.slice(0, fieldLimits.historyQuery)",
    );
    expect(history).toContain("maxLength={fieldLimits.historyQuery}");
  });

  it("sends a playbook step's title as typed", () => {
    expect(read(web, "ideas/PlaybooksView.tsx")).toContain(
      "title: s.title.trim(),",
    );
  });
});

// A number left in a cap is a format; everything else reads the table.
const formats: Record<string, string[]> = {
  "routes/login.tsx": ["6"], // the six-digit sign-in code
  "time/TimeSettings.tsx": ["3"], // a currency code, ^[A-Z]{3}$
  "keys/AddKeys.tsx": ["80"], // a key name, ^[A-Z][A-Z0-9_]{0,79}$
  "views/asse_detail.rs": ["10", "10"], // dates, YYYY-MM-DD
  "views/asse_routines.rs": ["5", "2"], // a time, HH:MM; weeks, 1 to 52
  "views/asse_wins.rs": ["10"], // a date, YYYY-MM-DD
  "views/capture.rs": ["10"], // a date, YYYY-MM-DD
  "views/compose_fields.rs": ["10"],
  "views/task_detail.rs": ["10"],
  "views/time_admin.rs": ["3"],
  "views/wiki_memory.rs": ["3"], // days, 1 to 730
};

const numbersIn = (source: string) =>
  [
    ...source.matchAll(/maxLength[=:]\s*\{?\s*(\d+)/g),
    ...source.matchAll(/\.max_len\((\d+)\)/g),
  ].map((match) => match[1]);

const sources = (root: URL, dir: string, ext: RegExp): string[] =>
  readdirSync(new URL(dir, root), { withFileTypes: true }).flatMap((entry) => {
    const path = dir ? `${dir}/${entry.name}` : entry.name;
    if (entry.isDirectory())
      return entry.name === "server" ? [] : sources(root, path, ext);
    return ext.test(entry.name) && !/\.test\./.test(entry.name) ? [path] : [];
  });

const capped = (root: URL, files: string[]) =>
  files.filter((file) => numbersIn(read(root, file)).length > 0);

describe("caps with a number", () => {
  const webFiles = capped(web, sources(web, "", /\.tsx?$/));
  const desktopFiles = capped(desktop, sources(desktop, "views", /\.rs$/));
  it.each([...webFiles, ...desktopFiles])("%s keeps only formats", (file) => {
    const root = file.endsWith(".rs") ? desktop : web;
    expect(numbersIn(read(root, file)), file).toEqual(formats[file] ?? []);
  });
});

describe("the desktop's copy of the table", () => {
  it("matches fieldLimits and a person's textLimits", () => {
    const source = read(desktop, "text_limits.rs");
    const constants = [
      ...source.matchAll(/pub const ([A-Z_]+): usize = (\d+);/g),
    ];
    expect(constants.length).toBeGreaterThan(0);
    for (const [, name, value] of constants) {
      const key = name
        .toLowerCase()
        .replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
      const cap =
        key in fieldLimits
          ? fieldLimits[key as keyof typeof fieldLimits]
          : textLimits[key as keyof typeof textLimits]?.[0];
      expect(cap, name).toBe(Number(value));
    }
  });
});

describe("inputLimit and fitTo", () => {
  it("gives a person no cap where the server takes any length", () => {
    expect(inputLimit("title", "human")).toBeUndefined();
    expect(inputLimit("title", "agent")).toBe(120);
    expect(inputLimit("projectName", "human")).toBe(fieldLimits.projectName);
  });

  it("cuts derived text at UTF-16 units without splitting a character", () => {
    expect(fitTo("Rückruf", 3)).toBe("Rüc");
    expect(fitTo("ab😀", 3)).toBe("ab");
    expect(fitTo("ab😀", 4)).toBe("ab😀");
  });
});
