import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "vitest";
import { zackVersion } from "../packages/core/src/version.ts";
import {
  bump,
  carriers,
  currentVersion,
  read,
  root,
  semver,
} from "./version.ts";

test("the root package.json holds a semantic version", () => {
  expect(currentVersion()).toMatch(semver);
});

test("every package that carries a version agrees with the root", () => {
  // A missing version reads as undefined and fails here.
  const found = carriers.map((c) => `${c.file} ${c.get(read(c.file))}`);
  expect(found).toEqual(carriers.map((c) => `${c.file} ${currentVersion()}`));
});

test("the server and the CLI read the root version", () => {
  expect(zackVersion).toBe(currentVersion());
});

test("the changelog has a section for the current version", () => {
  const changelog = readFileSync(join(root, "CHANGELOG.md"), "utf8");
  expect(changelog).toMatch(
    new RegExp(
      `^## \\[${currentVersion().replaceAll(".", "\\.")}\\] - \\d{4}-\\d{2}-\\d{2}$`,
      "m",
    ),
  );
});

test("bump moves one part and resets the ones after it", () => {
  expect(bump("0.5.3", "patch")).toBe("0.5.4");
  expect(bump("0.5.3", "minor")).toBe("0.6.0");
  expect(bump("0.5.3", "major")).toBe("1.0.0");
  expect(() => bump("0.5.3", "huge")).toThrow();
});
