import { readFile, writeFile } from "node:fs/promises";
import { resolve } from "node:path";
import ts from "typescript";
import { manifest, operations } from "../packages/core/src/ops/index.ts";

const root = resolve(import.meta.dirname, "..");
const registry = resolve(root, "packages/core/src/ops/index.ts");
const config = ts.readConfigFile(
  resolve(root, "tsconfig.base.json"),
  ts.sys.readFile,
);
const { options } = ts.parseJsonConfigFileContent(config.config, ts.sys, root);
const program = ts.createProgram([registry], options);
const checker = program.getTypeChecker();
const source = program.getSourceFile(registry);
const decl = source?.statements
  .filter(ts.isVariableStatement)
  .flatMap((node) => [...node.declarationList.declarations])
  .find((node) => node.name.getText() === "operations");
if (!decl) throw new Error("Cannot find the operation registry.");
const registryDeclaration = decl;
const entries = checker.getTypeArguments(
  checker.getTypeAtLocation(decl) as ts.TypeReference,
);

type Schema = (typeof manifest)[number]["input"];

function inputType(
  schema: Schema | boolean,
  definitions: Record<string, Schema | boolean> = {},
  seen = new Set<string>(),
): string {
  if (typeof schema === "boolean") return schema ? "unknown" : "never";
  const member = (child: Schema | boolean) =>
    inputType(child, definitions, seen);
  if (schema.$ref) {
    const key = schema.$ref.replace(/^#\/\$defs\//, "");
    if (seen.has(key)) return "unknown";
    if (!Object.hasOwn(definitions, key))
      throw new Error(`Unknown input schema reference: ${schema.$ref}`);
    return inputType(definitions[key], definitions, new Set(seen).add(key));
  }
  if ("const" in schema) return JSON.stringify(schema.const);
  if (schema.enum)
    return schema.enum.map((value) => JSON.stringify(value)).join(" | ");
  const choices = schema.anyOf ?? schema.oneOf;
  if (choices) return [...new Set(choices.map(member))].join(" | ");
  if (Array.isArray(schema.type))
    return [
      ...new Set(schema.type.map((type) => member({ ...schema, type }))),
    ].join(" | ");
  switch (schema.type) {
    case "string":
    case "boolean":
    case "null":
      return schema.type;
    case "number":
    case "integer":
      return "number";
    case "array":
      return `Array<${schema.items && !Array.isArray(schema.items) ? member(schema.items) : "unknown"}>`;
    case "object": {
      const fields = Object.entries(schema.properties ?? {}).map(
        ([name, prop]) => {
          const doc =
            typeof prop === "object" && prop.description
              ? `${comment(prop.description)} `
              : "";
          return `${doc}${JSON.stringify(name)}${schema.required?.includes(name) ? "" : "?"}: ${member(prop)};`;
        },
      );
      if (schema.additionalProperties)
        fields.push(`[key: string]: ${member(schema.additionalProperties)};`);
      return `{ ${fields.join(" ")} }`;
    }
    default:
      if (
        !Object.keys(schema).some(
          (key) => !["description", "default"].includes(key),
        )
      )
        return "unknown";
      throw new Error(
        `Unsupported operation input schema: ${JSON.stringify(schema)}`,
      );
  }
}

type WireOutput = { text: string; schema?: Schema | false };

function output(text: string, schema?: Schema | false): WireOutput {
  return { text, schema };
}

// Project the inferred handler output once for both TypeScript and OpenAPI.
function wireOutput(type: ts.Type, seen = new Set<ts.Type>()): WireOutput {
  if (type.isUnion()) {
    const variants = type.types.map((entry) => wireOutput(entry, seen));
    const text = [...new Set(variants.map((entry) => entry.text))].join(" | ");
    const schemas = variants.flatMap(({ schema }) =>
      schema === undefined ? [] : [schema],
    );
    if (schemas.length === 0) return output(text);
    const possible = schemas.filter((schema) => schema !== false);
    if (!possible.length) return output(text, false);
    return output(
      text,
      possible.length === 1 ? possible[0] : { anyOf: possible },
    );
  }
  if (type.isStringLiteral() || type.isNumberLiteral())
    return output(JSON.stringify(type.value), { const: type.value });
  if (type.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown))
    return output("unknown", {});
  if (type.flags & ts.TypeFlags.StringLike)
    return output("string", { type: "string" });
  if (type.flags & ts.TypeFlags.NumberLike)
    return output("number", { type: "number" });
  if (type.flags & ts.TypeFlags.BooleanLiteral) {
    const literal = checker.typeToString(type);
    return output(literal, { const: literal === "true" });
  }
  if (type.flags & ts.TypeFlags.BooleanLike)
    return output("boolean", { type: "boolean" });
  if (type.flags & ts.TypeFlags.Null) return output("null", { type: "null" });
  if (type.flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Void))
    return output("undefined");
  if (type.flags & ts.TypeFlags.Never) return output("never", false);
  if (checker.isArrayType(type) || checker.isTupleType(type)) {
    const members = checker
      .getTypeArguments(type as ts.TypeReference)
      .map((entry) => wireOutput(entry, seen));
    if (checker.isTupleType(type))
      return output(`[${members.map(({ text }) => text).join(", ")}]`, {
        type: "array",
        prefixItems: members.map(({ schema }) => schema ?? { type: "null" }),
        minItems: members.length,
        maxItems: members.length,
      });
    const [item] = members;
    return output(`Array<${item.text}>`, {
      type: "array",
      items: item.schema ?? { type: "null" },
    });
  }
  if (type.getSymbol()?.name === "Date")
    return output("string", { type: "string", format: "date-time" });
  if (type.getSymbol()?.name === "Buffer")
    return output('{ type: "Buffer"; data: number[] }', {
      type: "object",
      required: ["type", "data"],
      properties: {
        type: { const: "Buffer" },
        data: {
          type: "array",
          items: { type: "integer", minimum: 0, maximum: 255 },
        },
      },
    });
  if (seen.has(type)) {
    // Operations with dynamically nested JSON use unknown at the recursive edge.
    return output("unknown", {});
  }
  if (!(type.flags & (ts.TypeFlags.Object | ts.TypeFlags.Intersection)))
    throw new Error(
      `Unsupported operation output: ${checker.typeToString(type)}`,
    );
  const members = new Set(seen).add(type);
  const properties: NonNullable<Schema["properties"]> = {};
  const required: string[] = [];
  const fields = checker.getPropertiesOfType(type).map((property) => {
    const value = checker.getTypeOfSymbolAtLocation(
      property,
      registryDeclaration,
    );
    const projected = wireOutput(value, members);
    const optional =
      Boolean(property.flags & ts.SymbolFlags.Optional) ||
      Boolean(
        value.isUnion() &&
          value.types.some((entry) => entry.flags & ts.TypeFlags.Undefined),
      );
    if (projected.schema !== undefined) {
      properties[property.name] = projected.schema;
      if (!optional) required.push(property.name);
    }
    return `${JSON.stringify(property.name)}${optional ? "?" : ""}: ${projected.text}`;
  });
  const index = checker.getIndexTypeOfType(type, ts.IndexKind.String);
  const additional = index && wireOutput(index, members);
  if (additional) fields.push(`[key: string]: ${additional.text}`);
  return output(`{ ${fields.map((field) => `${field}; `).join("")}}`, {
    type: "object",
    properties,
    ...(required.length ? { required } : {}),
    additionalProperties: additional?.schema,
  });
}

function comment(text: string) {
  return `/** ${text.replaceAll("*/", "* /").replace(/\s+/g, " ")} */`;
}

const isIdentifier = (name: string) => /^[A-Za-z_$][\w$]*$/.test(name);
const propertyKey = (name: string) =>
  isIdentifier(name) ? name : JSON.stringify(name);

type Branch = { [name: string]: Branch | string };
const tree: Branch = {};
const signatures: Record<string, string> = {};
const responseSchemas: Record<string, Schema | false | undefined> = {};
for (const [index, op] of manifest.entries()) {
  const entry = entries[index];
  const name = entry?.getProperty("name");
  const handler = entry?.getProperty("handler");
  if (
    !name ||
    !handler ||
    checker.typeToString(checker.getTypeOfSymbolAtLocation(name, decl)) !==
      JSON.stringify(op.name)
  )
    throw new Error(`Invalid registry type for ${op.name}.`);
  const signature = checker
    .getTypeOfSymbolAtLocation(handler, decl)
    .getCallSignatures()[0];
  const output = checker.getAwaitedType(signature.getReturnType());
  if (!output) throw new Error(`Missing operation output type: ${op.name}`);
  const path = op.name.split(".");
  const parent = path.slice(0, -1).reduce((branch, segment) => {
    branch[segment] ??= {};
    const next = branch[segment];
    if (typeof next === "string")
      throw new Error(`Operation path collision at ${segment}.`);
    return next;
  }, tree);
  const key = path.at(-1) as string;
  const args =
    Object.keys(op.input.properties ?? {}).length === 0
      ? "Record<string, never>"
      : inputType(op.input, op.input.$defs);
  const projected = wireOutput(output);
  responseSchemas[op.name] = projected.schema;
  const declaration = `(input${op.input.required?.length ? "" : "?"}: ${args}): Promise<${projected.text}>;`;
  parent[key] = `${comment(op.summary)}\n${propertyKey(key)}${declaration}`;
  // Preserve the request-by-ID return type for existing clients. Without an
  // ID, the same wait returns a cursor page for the calling agent.
  if (op.name === "request.wait" && output.isUnion()) {
    const byId = output.types.find((type) => type.getProperty("state"));
    const feed = output.types.find((type) => type.getProperty("events"));
    if (!byId || !feed) throw new Error("Missing wait response variant.");
    parent[key] = [
      comment(op.summary),
      `wait(input: { id: string; since?: number; seconds?: number }): Promise<${wireOutput(byId).text}>;`,
      `wait(input?: { since?: number; seconds?: number }): Promise<${wireOutput(feed).text}>;`,
    ].join("\n");
  }
  const access = path
    .map((segment) =>
      isIdentifier(segment) ? `.${segment}` : `[${JSON.stringify(segment)}]`,
    )
    .join("");
  signatures[op.name] = `zack${access}${declaration}`;
}

function render(branch: Branch, depth: number): string {
  const indent = "  ".repeat(depth);
  return Object.entries(branch)
    .map(([name, value]) =>
      typeof value === "string"
        ? value
            .split("\n")
            .map((line) => indent + line)
            .join("\n")
        : `${indent}readonly ${propertyKey(name)}: {\n${render(value, depth + 1)}\n${indent}};`,
    )
    .join("\n");
}

const banner = "// Generated by bun run client:generate. Do not edit.\n";
const files = {
  "api.ts": `${banner}export interface Zack {\n${render(tree, 1)}\n}\n`,
  "responses.ts": `${banner}export const responseSchemas: Readonly<Record<string, object | boolean | undefined>> = {\n${Object.entries(
    responseSchemas,
  )
    .map(
      ([name, schema]) =>
        `  ${JSON.stringify(name)}: ${JSON.stringify(schema)},`,
    )
    .join("\n")}\n};\n`,
  "signatures.ts": `${banner}export const signatures: Readonly<Record<string, string>> = ${JSON.stringify(signatures, null, 2)};\n`,
};

if (operations.length !== entries.length)
  throw new Error("Operation count drift.");
for (const [name, content] of Object.entries(files)) {
  const filename = resolve(root, "packages/client/src", name);
  if (process.argv.includes("--check")) {
    if ((await readFile(filename, "utf8")) !== content)
      throw new Error(`${name} is stale. Run bun run client:generate.`);
  } else {
    await writeFile(filename, content);
  }
}
