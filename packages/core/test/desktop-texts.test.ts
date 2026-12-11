import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { parseEnvBlock } from "../src/env.ts";

// The desktop app (apps/desktop, Rust) keeps its own copies of a few server
// texts, for when the server sends none. Its cargo tests compare them byte for
// byte, but CI runs no cargo tests: this test runs those comparisons in the
// normal test run, so changing a text here without the desktop fails here.

const repo = new URL("../../../", import.meta.url);
const desktop = new URL("apps/desktop/src/", repo);
const read = (path: string) => readFileSync(new URL(path, repo), "utf8");

/**
 * Every server text the desktop copies: the server source it follows and a
 * comparison of the two. A new copy guarded by a cargo test belongs here.
 */
const copies = [
  {
    name: "the shared .env cases (parseEnvBlock)",
    server: "packages/core/test/env-cases.json",
    check() {
      const cases = JSON.parse(read("packages/core/test/env-cases.json")) as {
        name: string;
        input: string;
        entries: [string, string][];
        empty: string[];
        invalid: string[];
      }[];
      expect(cases.length).toBeGreaterThan(0);
      for (const fixture of cases) {
        const parsed = parseEnvBlock(fixture.input);
        expect(
          parsed.entries.map((e) => [e.name, e.value]),
          fixture.name,
        ).toEqual(fixture.entries);
        expect(parsed.empty, fixture.name).toEqual(fixture.empty);
        expect(parsed.invalid, fixture.name).toEqual(fixture.invalid);
      }
    },
  },
];

describe("the desktop's copies of server texts", () => {
  for (const copy of copies)
    it(`match the server: ${copy.name}`, () => copy.check());

  it("are all listed here", () => {
    // A desktop file that embeds a server source compares a copy against it;
    // that comparison has to run here too.
    const files: string[] = [];
    const walk = (dir: string) => {
      for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) walk(path);
        else if (path.endsWith(".rs")) files.push(path);
      }
    };
    walk(desktop.pathname);
    const embedded = new Set<string>();
    for (const file of files)
      for (const [, path] of readFileSync(file, "utf8").matchAll(
        /include_str!\("(?:\.\.\/)+((?:packages|apps\/web)\/[^"]+)"\)/g,
      ))
        embedded.add(path);
    const listed = new Set(copies.map((copy) => copy.server));
    expect(
      [...embedded].filter((path) => !listed.has(path)),
      "server sources the desktop embeds but this test does not compare",
    ).toEqual([]);
  });
});
