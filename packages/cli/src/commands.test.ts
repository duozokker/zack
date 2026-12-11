import { manifest } from "@zack/core";
import { docImportExample } from "@zack/core/rules";
import { expect, it } from "vitest";
import { commandExample, commandTree, parseInput } from "./commands.ts";
import { bringOver } from "./connect-command.ts";

const commands = commandTree(manifest);
const command = (path: string) => {
  const found = commands.find((c) => c.path.join(" ") === path);
  if (!found) throw new Error(`No command ${path}`);
  return found;
};

it("writes a project.create example the parser reads back as a name", async () => {
  const create = command("project create");
  const example = commandExample(create);
  expect(example).toContain("--name");
  const args = (example.match(/"[^"]*"|\S+/g) ?? [])
    .slice(3)
    .map((part) => part.replace(/^"|"$/g, ""));
  const { input } = await parseInput(create, args, async () => "");
  expect(input).toMatchObject({ name: expect.any(String) });
  expect(input).not.toHaveProperty("slug");
  // The explicit form still works: a slug, then a name.
  const explicit = await parseInput(
    create,
    ["team", "Team", "--tier", "firma"],
    async () => "",
  );
  expect(explicit.input).toMatchObject({ slug: "team", name: "Team" });
});

it("reads the doc import example and shows it when --input comes in another form", async () => {
  const docImport = command("doc import");
  const example = docImportExample();
  const json = example.slice(example.indexOf("'") + 1, -1);
  const { input } = await parseInput(
    docImport,
    ["--input", json],
    async () => "",
  );
  expect(input).toMatchObject({
    label: "Lokale Notizen",
    items: [{ doc: expect.any(String), text: expect.any(String) }],
  });
  for (const args of [
    ["--input", json, "--dry-run"],
    ["--input", "{items: []}"],
    ["--input", "[]"],
  ])
    await expect(parseInput(docImport, args, async () => "")).rejects.toThrow(
      `Example: ${example}`,
    );
});

it("tells a connecting agent that a working preference comes over, with the import it runs", () => {
  const lines = bringOver(
    [{ path: "/home/a/.claude/CLAUDE.md", bytes: 900, date: "2026-12-08" }],
    ["doc.import"],
  ).join("\n");
  expect(lines).toContain(
    "A working preference of your person (how they want answers, how they work) is for their other agents too: it comes over.",
  );
  expect(lines).toContain(docImportExample());
});
