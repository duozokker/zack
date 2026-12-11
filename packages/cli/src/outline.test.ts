import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { strToU8, zipSync } from "fflate";
import { expect, it } from "vitest";
import { importOutline, planImport } from "./outline.ts";
import { type Node, redact, toMarkdown } from "./outline-markdown.ts";

const value = (text: string): Node => ({ type: "text", text });
const para = (text: string): Node => ({
  type: "paragraph",
  content: [value(text)],
});
const doc = (...content: Node[]): Node => ({ type: "doc", content });

it("converts nested lists, tables, mentions, attachments and code", () => {
  expect(
    toMarkdown(
      doc(
        { type: "heading", attrs: { level: 2 }, content: [value("Notes")] },
        {
          type: "ordered_list",
          attrs: { order: 4 },
          content: [
            {
              type: "list_item",
              content: [
                para("Parent"),
                {
                  type: "checkbox_list",
                  content: [
                    {
                      type: "checkbox_item",
                      attrs: { checked: true },
                      content: [para("Nested")],
                    },
                  ],
                },
              ],
            },
          ],
        },
        {
          type: "table",
          content: ["A", "B | C"].map((text) => ({
            type: "tr",
            content: [{ type: "td", content: [para(text)] }],
          })),
        },
        {
          type: "code_block",
          attrs: { language: "sh" },
          content: [value("echo hi")],
        },
        {
          type: "paragraph",
          content: [
            {
              type: "text",
              text: "Docs",
              marks: [
                { type: "link", attrs: { href: "https://example.test/guide" } },
              ],
            },
            value(" "),
            { type: "mention", attrs: { label: "@alex" } },
          ],
        },
        { type: "hr" },
        {
          type: "attachment",
          attrs: { title: "Graph", href: "/uploads/graph.png" },
        },
        { type: "image", attrs: { alt: "Chart", src: "/uploads/chart.png" } },
      ),
      (url) => url.replace("/uploads/", "/files/"),
    ),
  ).toBe(
    [
      "## Notes",
      "",
      "4. Parent",
      "   - [x] Nested",
      "",
      "| A |",
      "| --- |",
      "| B \\| C |",
      "",
      "```sh",
      "echo hi",
      "```",
      "",
      "[Docs](https://example.test/guide) @alex",
      "",
      "---",
      "",
      "[Graph](/files/graph.png)",
      "",
      "![Chart](/files/chart.png)",
    ].join("\n"),
  );
});

it("redacts credential lines and reports locations without retaining values", () => {
  const result = redact(
    [
      "- Client Secret: demo",
      "**API\\_KEY**: abcdef",
      "Passwort: kurzeswort",
      "value: Dummy0Wert1Kein2Geheimnis3",
      "Password:",
      "shortword",
      "-----BEGIN PRIVATE KEY-----",
      "fakeMaterial",
      "-----END PRIVATE KEY-----",
      "[Link](https://example.test?a=ok&token=demo)",
      "Use passwords in the login form.",
    ].join("\n"),
  );
  expect(result.lines).toEqual([1, 2, 3, 4, 6, 7, 8, 9, 10]);
  expect(result.text).not.toContain("shortword");
  expect(result.text).toContain("Use passwords in the login form.");
});

it("recognizes Markdown credential rows and values after a blank line", () => {
  const values = redact(
    "API key:\n\n```text\nshortkey\n```\n| Passwort | passphrase |",
  );
  expect(values.lines).toEqual([4, 6]);
  expect(values.text).not.toContain("shortkey");
});

it("redacts generic and unlabeled text attachments, and reports binary attachments in dry runs", async () => {
  const temp = await mkdtemp(join(tmpdir(), "zack-outline-test-"));
  try {
    const input = JSON.stringify({
      collection: {
        name: "Handbook",
        documentStructure: [{ id: "empty", children: [{ id: "child" }] }],
      },
      documents: {
        empty: { id: "empty", title: "Empty", data: doc() },
        child: {
          id: "child",
          title: "Child",
          createdAt: "2020-04-04",
          data: doc(
            para("API key: abc"),
            ...["asset", "unlabeled", "binary", "invalid", "legacy"].map(
              (id) => ({
                type: "attachment",
                attrs: { href: `/api/attachments.redirect?id=${id}` },
              }),
            ),
          ),
        },
      },
      attachments: {
        asset: {
          id: "asset",
          key: "uploads/readme.txt",
          name: "readme.txt",
          contentType: "application/octet-stream",
        },
        unlabeled: {
          id: "unlabeled",
          key: "uploads/unlabeled.txt",
          name: "unlabeled.txt",
        },
        binary: {
          id: "binary",
          key: "uploads/binary.png",
          name: "binary.png",
          contentType: "image/png",
        },
        invalid: {
          id: "invalid",
          key: "uploads/invalid.bin",
          name: "invalid.bin",
        },
        legacy: {
          id: "legacy",
          key: "uploads/legacy.txt",
          name: "legacy.txt",
          contentType: "Text/Plain; charset=windows-1252",
        },
      },
    });
    const attachment = "password: textcredential\nSafe paragraph";
    const files = {
      "uploads/readme.txt": strToU8(attachment),
      "uploads/unlabeled.txt": strToU8(attachment),
      "uploads/binary.png": new Uint8Array([0, 1, 2]),
      "uploads/invalid.bin": new Uint8Array([255]),
      // Windows-1252 text: not valid UTF-8, but declared as text.
      "uploads/legacy.txt": new Uint8Array(
        Buffer.from("passwort: geheim\nGrüße", "latin1"),
      ),
    };
    const dir = join(temp, "export");
    const zip = join(temp, "export.zip");
    await mkdir(join(dir, "uploads"), { recursive: true });
    await writeFile(join(dir, "handbook.json"), input);
    for (const [name, bytes] of Object.entries(files))
      await writeFile(join(dir, name), bytes);
    await writeFile(
      zip,
      zipSync({
        "export/handbook.json": strToU8(input),
        ...Object.fromEntries(
          Object.entries(files).map(([name, bytes]) => [
            `export/${name}`,
            bytes,
          ]),
        ),
      }),
    );
    const plan = await planImport(zip);
    expect(await planImport(dir)).toEqual(plan);
    expect(plan.skipped).toBe(1);
    expect(plan.entries).toHaveLength(2);
    expect(plan.entries[1]).toMatchObject({
      parent: plan.entries[0].slug,
      depth: 1,
      bodyMd: expect.stringContaining("2020-04-04"),
    });
    expect(plan.redactions).toHaveLength(4);
    expect(Buffer.from(plan.assets[4].bytes).toString("latin1")).toBe(
      "[entfernt: Zugangsdaten]\nGrüße",
    );
    for (const asset of plan.assets.slice(0, 2))
      expect(new TextDecoder().decode(asset.bytes)).toBe(
        "[entfernt: Zugangsdaten]\nSafe paragraph",
      );
    const report = await importOutline([zip, "--dry-run"], async () => null);
    expect(report.uninspected).toEqual([
      { name: "binary.png", status: "nicht geprüft" },
      { name: "invalid.bin", status: "nicht geprüft" },
    ]);
  } finally {
    await rm(temp, { recursive: true, force: true });
  }
});
