import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  bundleSlug,
  envFileText,
  isEnvBlock,
  normalizeName,
  parseEnvBlock,
} from "./env";

type EnvCase = {
  name: string;
  input: string;
  entries: [string, string][];
  empty: string[];
  invalid: string[];
};

const sharedCases: EnvCase[] = JSON.parse(
  readFileSync(
    new URL("../../../../packages/core/test/env-cases.json", import.meta.url),
    "utf8",
  ),
);

describe("parseEnvBlock", () => {
  for (const fixture of sharedCases) {
    it(fixture.name, () => {
      const parsed = parseEnvBlock(fixture.input);
      expect(parsed.entries.map((e) => [e.name, e.value])).toEqual(
        fixture.entries,
      );
      expect(parsed.empty).toEqual(fixture.empty);
      expect(parsed.invalid).toEqual(fixture.invalid);
    });
  }

  it("tells a block from a single value", () => {
    expect(isEnvBlock("sk-canary-value")).toBe(false);
    expect(isEnvBlock("A=1\nB=2")).toBe(true);
    expect(isEnvBlock("SPEECH_KEY=abc")).toBe(true);
    expect(isEnvBlock("STRIPE_KEY=   # add before launch")).toBe(true);
    expect(isEnvBlock("abc=def==")).toBe(false);
  });

  it("normalizes typed names and bundle names", () => {
    expect(normalizeName(" speech api-key ")).toBe("SPEECH_API_KEY");
    expect(bundleSlug("Staging Server Ü")).toBe("staging-server-ue");
  });

  it("keeps a collection's name as long as the server's slug", () => {
    const slug = bundleSlug("Übergabe ".repeat(12));
    expect(slug).toHaveLength(80);
    expect(slug).toMatch(/^[a-z0-9][a-z0-9-]{0,79}$/);
  });
});

describe("a file dropped on Keys", () => {
  const text = (parts: BlobPart[], name = ".env", type = "") =>
    envFileText(new File(parts, name, { type }));

  it("reads a .env or text file like pasted text", async () => {
    expect(await text(["FIXTURE_KEY=example\n"])).toBe("FIXTURE_KEY=example\n");
    expect(await text(["FIXTURE_KEY=example"], "k.txt", "text/plain")).toBe(
      "FIXTURE_KEY=example",
    );
  });

  it("keeps a replacement character that was written into the file", async () => {
    expect(await text(["FIXTURE_KEY=ex\uFFFDample\n"])).toBe(
      "FIXTURE_KEY=ex\uFFFDample\n",
    );
  });

  it("gives nothing for images and binaries, even with KEY=value inside", async () => {
    expect(
      await text([new Uint8Array([137, 80, 78, 71])], "a.png", "image/png"),
    ).toBe("");
    expect(await text(["FIXTURE_KEY=example\u0000\u0001"])).toBe("");
    expect(
      await text([new Uint8Array([0xff, 0xfe]), "FIXTURE_KEY=example"]),
    ).toBe("");
  });

  it("says when the browser cannot read the file", async () => {
    const gone = Object.assign(new File([""], ".env"), {
      arrayBuffer: () => Promise.reject(new Error("NotReadableError")),
    });
    expect(await envFileText(gone)).toBeNull();
  });
});
