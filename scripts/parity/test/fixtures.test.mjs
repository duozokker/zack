import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { componentKeys } from "../component-keys.mjs";
import { desktopKeyEvidence, desktopKeyTable } from "../desktop-keys.mjs";
import { desktopOperations } from "../operations.mjs";
import { placementErrors } from "../placement.mjs";
import { screenOptions } from "../routes.mjs";
import { scanWeb, webProgram } from "../web.mjs";
import { paletteEntries, paletteRecords } from "../web-palette.mjs";

const root = resolve("scripts/parity/test/app");
const path = (name) => resolve(root, name);
const read = (name) => readFileSync(path(name), "utf8");
const program = webProgram(
  readdirSync(root, { recursive: true })
    .filter((f) => /\.tsx?$/.test(f))
    .map(path),
);
function operations(file) {
  const found = [];
  scanWeb(program, [path(file)], root, (_, id) => found.push(id));
  return found;
}
describe("parity source fixtures", () => {
  it("rejects a typed alias of an operation sender", () =>
    expect(() => operations("typed-sender.ts")).toThrow(
      "keep the inferred type",
    ));
  it("checks entries returned by imported render helpers", () =>
    expect(() =>
      paletteEntries(program, path("render-list.tsx"), () => {}),
    ).toThrow("explicit palette value"));
  it("checks named component handlers but allows typing and widget navigation", () => {
    expect(() => componentKeys(program, path("component-keys.tsx"))).toThrow(
      /component-keys.tsx:5 unregistered printable key/,
    );
    componentKeys(program, path("editable.tsx"));
  });
  it("diagnoses an indirect Rust HTTP URL at the call", () => {
    expect(() =>
      desktopOperations(
        [["apps/desktop/src/api.rs", read("desktop/url.rs")]],
        () => {},
      ),
    ).toThrow(
      "build the operation URL inside the call; see scripts/parity/README",
    );
  });
  it("counts the mutation behind a destructured alias", () =>
    expect(operations("destructure.ts")).toEqual(["task.delete"]));
  it("reads a renamed generated method from the Zack interface", () =>
    expect(operations("generated.ts")).toEqual(["task.list"]));
  it("preserves route options moved into a local constant", () =>
    expect(screenOptions("route-refactor.ts", read("route-refactor.ts"))).toBe(
      true,
    ));
  it("rejects unknown names and transport bypasses", () => {
    expect(() => operations("unknown.ts")).toThrow("literal operation name");
    expect(() => operations("bypass.ts")).toThrow("use lib/api.ts");
  });
  it("preserves literal unions through renamed imports and a multiline helper", () =>
    expect(operations("refactors.ts").sort()).toEqual([
      "task.first",
      "task.second",
    ]));
  it("counts a .ts screen with both a server handler and pending component", () =>
    expect(screenOptions("routes/nested.ts", read("routes/nested.ts"))).toBe(
      true,
    ));
  it("rejects a cmdk entry without a value", () => {
    expect(() =>
      paletteEntries(program, path("missing-value.tsx"), () => {}),
    ).toThrow("explicit palette value");
  });
  it.each(["direct.tsx", "wrapper.tsx"])(
    "counts only the concrete cmdk entry in %s",
    (file) => {
      const values = [];
      paletteEntries(program, path(file), (node) =>
        values.push(node.attributes.properties[0].initializer.text),
      );
      expect(values).toEqual(["review-command"]);
    },
  );
  it("reads every record of a data-driven palette, through spreads and nullable returns", () => {
    const ids = [];
    paletteEntries(program, path("records.tsx"), (_, checker, value) => {
      for (const record of paletteRecords(checker, value.expression))
        ids.push(record.id.getText());
    });
    expect(ids).toEqual([
      '"verb:done"',
      '"verb:later"',
      expect.stringMatching(/^`task:/),
    ]);
  });
  it("rejects a palette record without its own id and label", () =>
    expect(() =>
      paletteEntries(program, path("record-without-id.tsx"), (_, c, v) =>
        paletteRecords(c, v.expression),
      ),
    ).toThrow("own id and label"));
  it("requires every desktop table row to be dispatched and every dispatch declared", () => {
    const rows = desktopKeyTable("desktop/keys.rs", read("desktop/keys.rs"));
    expect(rows.map((r) => r.id)).toEqual(["undo", "nav.heute"]);
    const files = (...names) => names.map((n) => [n, read(n)]);
    expect(() =>
      desktopKeyEvidence(rows, files("desktop/keys.rs", "desktop/handler.rs")),
    ).not.toThrow();
    const noUndo = files("desktop/keys.rs", "desktop/handler.rs").map(
      ([n, s]) => [n, s.replace('"undo"', '"nav.heute"')],
    );
    expect(() => desktopKeyEvidence(rows, noUndo)).toThrow(
      "shortcut undo needs a handler",
    );
    expect(() =>
      desktopKeyEvidence(rows, files("desktop/keys.rs", "desktop/stray.rs")),
    ).toThrow(
      "dispatches task.delete, which the shortcut table does not declare",
    );
  });
  it("holds an operation used somewhere but missing from the named place", () => {
    const entry = {
      side: "desktop",
      items: ["operation project.restore"],
      where: {
        web: "apps/web/src/projects/",
        desktop: "apps/desktop/src/api/projects.rs",
      },
    };
    const placed = (desktop) => ({
      web: new Map([
        [
          "operation project.restore",
          new Set(["apps/web/src/projects/data.ts"]),
        ],
      ]),
      desktop: new Map(
        desktop.length ? [["operation project.restore", new Set(desktop)]] : [],
      ),
    });
    const wiki = "apps/desktop/src/wiki/memory.rs";
    expect(placementErrors("gaps", [entry], placed([wiki]))).toEqual([]);
    expect(
      placementErrors(
        "gaps",
        [entry],
        placed([wiki, "apps/desktop/src/api/projects.rs"]),
      ),
    ).toEqual([
      "Remove stale placement from gaps: desktop operation project.restore is in apps/desktop/src/api/projects.rs",
    ]);
    expect(placementErrors("gaps", [entry], placed([]))[0]).toContain(
      "record it as a plain gap",
    );
    expect(() =>
      placementErrors("gaps", [{ ...entry, where: { web: "x" } }], placed([])),
    ).toThrow("names where both sides keep it");
  });
});
