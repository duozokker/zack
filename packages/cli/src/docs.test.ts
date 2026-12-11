import { fromJsonSchema } from "@modelcontextprotocol/server";
import { manifest, operations } from "@zack/core";
import { groupedMcpManifest } from "@zack/core/mcp";
import { describe, expect, it } from "vitest";
import { bundledDocs, readSetupPage } from "../../core/src/docs.ts";
import { groupedTools } from "../../core/src/tools.ts";
import { builtins, isBuiltin } from "./builtins.ts";
import { commandTree, parseInput } from "./commands.ts";
import { upcomingSkillOperations } from "./skill-set-allowlist.ts";
import { focusedWaitCommand } from "./wait.ts";

const docs = bundledDocs();
const commands = commandTree(manifest);
const ops = new Map(operations.map((op) => [op.name as string, op]));
const tools = new Map(
  groupedTools(groupedMcpManifest(manifest)).map((tool) => [tool.name, tool]),
);
const words = (value: string) =>
  [...value.matchAll(/"([^"]*)"|'([^']*)'|([^\s]+)/g)].map(
    ([, double, single, plain]) => double ?? single ?? plain,
  );

function checkGuideName(op: string, input: unknown) {
  if (
    op !== "docs.get" ||
    !input ||
    typeof input !== "object" ||
    !("name" in input)
  )
    return;
  const guide = String(input.name).replace(/\.md$/, "");
  expect(
    guide === "operations" || docs.has(guide),
    `Unknown docs.get guide ${guide}.`,
  ).toBe(true);
}

async function checkMcp(
  toolName: string,
  input: Record<string, unknown>,
  context: string,
) {
  const tool = tools.get(toolName);
  expect(tool, `${context}: Unknown MCP tool ${toolName}.`).toBeDefined();
  if (!tool) return;
  const advertised = await fromJsonSchema(tool.inputSchema)[
    "~standard"
  ].validate(input);
  expect(
    advertised.issues,
    `${context}: rejected by advertised schema: ${toolName}`,
  ).toBeUndefined();
  const resolved = await tool.resolve(input);
  checkGuideName(resolved.op.name, resolved.input);
}

function checkRest(opName: string, input: unknown, context: string) {
  const op = ops.get(opName);
  expect(
    op?.input.safeParse(input).success,
    `${context}: invalid REST operation or input for ${opName}.`,
  ).toBe(true);
  checkGuideName(opName, input);
}

it("validates the fenced setup requests", async () => {
  // The curl paths live on their own page, served at /setup/http.md.
  const setup = readSetupPage("http") ?? "";
  const restBlock = setup.split("## REST path")[1] ?? "";
  const requests = [
    ...restBlock.matchAll(
      /--data '([^']+)'[^\n]*\n[^\n]+\/api\/v1\/op\/([^\s'"]+)/g,
    ),
  ];
  expect(requests, "Expected the fenced REST request.").toHaveLength(1);
  for (const [, json, name] of requests)
    checkRest(name, JSON.parse(json), "setup REST");
  const calls = [...setup.matchAll(/^rpc '([^']+)'$/gm)].map(([, json]) =>
    JSON.parse(json),
  );
  expect(calls.map(({ method }) => method)).toEqual([
    "initialize",
    "notifications/initialized",
    "tools/list",
    "tools/call",
  ]);
  expect(calls.every(({ jsonrpc }) => jsonrpc === "2.0")).toBe(true);
  expect(calls[0].params.protocolVersion).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  expect(setup).toContain(
    `-H 'MCP-Protocol-Version: ${calls[0].params.protocolVersion}'`,
  );
  expect(setup).toContain("-H 'Accept: application/json, text/event-stream'");
  expect(setup).toMatch(/--data-binary "\$1" https?:\/\/[^\s]+\/mcp\n/);
  expect(calls[0].params.clientInfo).toMatchObject({
    name: expect.any(String),
    version: expect.any(String),
  });
  await checkMcp(calls[3].params.name, calls[3].params.arguments, "setup MCP");
});

it("requires a bundled guide for each registry area", () => {
  const covered = new Set(
    [...docs.values()].flatMap(({ markdown }) =>
      [...markdown.matchAll(/<!-- operations: ([\w. -]+) -->/g)].flatMap(
        ([, groups]) => groups.split(/\s+/),
      ),
    ),
  );
  for (const area of new Set(manifest.map(({ name }) => name.split(".")[0]))) {
    expect(
      covered,
      `Add a bundled guide with <!-- operations: ${area} --> for the ${area} area.`,
    ).toContain(area);
  }
  const references = new Set(
    [
      ...(docs
        .get("skill")
        ?.markdown.matchAll(/\]\(references\/([a-z-]+)\.md\)/g) ?? []),
    ].map(([, file]) => file),
  );
  for (const file of references)
    expect(docs.has(`skill/${file}`), `Missing skill reference ${file}.`).toBe(
      true,
    );
  for (const { name, markdown } of docs.values()) {
    if (
      name === "setup" ||
      name === "extraction" ||
      !markdown.includes("<!-- operations:")
    )
      continue;
    expect(
      references.has(name),
      `Link references/${name}.md from SKILL.md for the ${name} guide.`,
    ).toBe(true);
  }
});

describe.each([...docs.values()])(
  "bundled guide $name",
  ({ name, markdown }) => {
    it("uses registered CLI commands and arguments", async () => {
      for (const [, example] of markdown.matchAll(
        /`(?:ZACK_URL=\S+ )?zack ([^`\n]+)`/g,
      )) {
        const parts = words(example);
        if (focusedWaitCommand(parts[0], parts.slice(1))) continue;
        if (parts[0] === "--help" || parts[0] === "--version") continue;
        if (
          isBuiltin(parts[0], parts[1]) &&
          (parts[0] === "keys" ||
            !commands.some(
              ({ path }) =>
                path.length > 1 && path.every((part, i) => parts[i] === part),
            ))
        ) {
          const { usage } = builtins[parts[0]];
          const flags = new Set(usage.match(/--[a-z][a-z-]*/g));
          for (const flag of parts
            .slice(0, parts.includes("--") ? parts.indexOf("--") : parts.length)
            .filter((part) => part.startsWith("--")))
            expect(
              flags.has(flag),
              `${name}: Unknown CLI flag in zack ${example}.`,
            ).toBe(true);
          if (parts[0] === "skills" && parts[1] !== "--list")
            expect(
              usage.split(" ")[1].split("|"),
              `${name}: Unknown skills subcommand.`,
            ).toContain(parts[1]);
          continue;
        }
        const command = commands.find(({ path }) =>
          path.every((part, i) => parts[i] === part),
        );
        expect(
          command,
          `${name}: Unknown CLI command zack ${example}`,
        ).toBeDefined();
        if (!command) continue;
        const { input } = await parseInput(
          command,
          parts.slice(command.path.length),
          async () => "",
        );
        const op = ops.get(command.op.name);
        const idSchema = command.op.input.properties?.id;
        const values =
          input.id === "<id>" &&
          typeof idSchema === "object" &&
          idSchema.format === "uuid"
            ? { ...input, id: "00000000-0000-4000-8000-000000000001" }
            : input;
        const parsed = op?.input.safeParse(values);
        checkGuideName(command.op.name, input);
        if (parsed && !parsed.success)
          throw new Error(`${name}: zack ${example}: ${parsed.error.message}`);
      }
    });

    it("uses registered REST operations and MCP actions with valid fields", async () => {
      for (const [, toolName] of markdown.matchAll(/`(zack_[a-z][a-z0-9_]*)`/g))
        expect(
          tools.has(toolName),
          `${name}: Unknown MCP tool ${toolName}.`,
        ).toBe(true);

      for (const [, toolName, json] of markdown.matchAll(
        /`(zack_[a-z][a-z0-9_]*)` with `(\{[^`\n]+\})`/g,
      )) {
        await checkMcp(toolName, JSON.parse(json), name);
      }
      for (const [, opName, json] of markdown.matchAll(
        /POST `?\/api\/v1\/op\/([\w.]+)`?(?: with `(\{[^`\n]+\})`)?/g,
      )) {
        const op = ops.get(opName);
        expect(op, `${name}: Unknown REST operation ${opName}.`).toBeDefined();
        if (json) checkRest(opName, JSON.parse(json), name);
      }
      if (
        !name.includes("/") &&
        !["slack", "extraction", "setup"].includes(name)
      ) {
        for (const [, opName] of markdown.matchAll(/`([a-z]+\.[a-z_]+)`/g))
          expect(
            ops.has(opName) ||
              (name === "skill" && upcomingSkillOperations.has(opName)),
            `${name}: Unknown operation ${opName}.`,
          ).toBe(true);
      }
    });
  },
);
