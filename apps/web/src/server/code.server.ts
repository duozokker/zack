import { McpServer } from "@modelcontextprotocol/server";
import { responseSchemas } from "@zack/client/responses";
import { signatures } from "@zack/client/signatures";
import { codePath, operationPath, typesPath } from "@zack/client/source";
import {
  type AreaState,
  areaDisabled,
  manifest,
  namespaceArea,
  type OpContext,
  readAreas,
  visibleManifest,
} from "@zack/core";
import { codeInput } from "@zack/core/code";
import { zackProvider } from "@zack/core/code/zack";
import { mcpThread } from "@zack/core/mcp";
import { zackLine } from "@zack/core/rules";
import { z } from "zod";
import declarations from "../../../../packages/client/src/api.ts?raw";

export function typesResponse(areas: AreaState) {
  // The generator emits one top-level block per namespace and one method per line.
  let namespace: string | undefined;
  const filtered = declarations
    .split("\n")
    .filter((line) => {
      const match = /^ {2}readonly (\w+): \{/.exec(line);
      if (match) namespace = match[1];
      if (!namespace) return true;
      const method = /^ {4}(\w+)\(/.exec(line)?.[1];
      const area = namespaceArea(method ? `${namespace}.${method}` : namespace);
      if (line === "  };") namespace = undefined;
      return area === "core" || (area !== undefined && areas[area]);
    })
    .join("\n");
  return new Response(`${filtered}\ndeclare global { const zack: Zack; }\n`, {
    headers: {
      "content-type": "text/plain; charset=utf-8",
      "x-content-type-options": "nosniff",
      "cache-control": "no-store",
    },
  });
}

const searchInput = z.object({
  query: z
    .string()
    .trim()
    .min(1)
    .max(160)
    // i18n-ignore: stable agent or HTTP protocol text
    .describe("Names or intent, e.g. task.move or weekly time report."),
});

function searchOperations(
  query: string,
  areas: AreaState,
  allowed: (op: (typeof manifest)[number]) => boolean,
) {
  const lower = query.toLowerCase();
  const tokens = lower.match(/[\p{L}\p{N}]+/gu) ?? [];
  const matches = visibleManifest(manifest, areas)
    .filter(allowed)
    .map(({ name, summary }) => {
      const words = new Set(summary.toLowerCase().match(/[\p{L}\p{N}]+/gu));
      const segments = name.toLowerCase().split(".");
      return {
        name,
        summary,
        score:
          name === lower
            ? 1000
            : name.startsWith(lower)
              ? 100
              : tokens.reduce(
                  (score, token) =>
                    score +
                    (segments.includes(token) ? 5 : words.has(token) ? 1 : 0),
                  0,
                ),
      };
    })
    .filter(({ score }) => score > 0)
    .sort((a, b) => b.score - a.score);
  const hits = [];
  let size = 0;
  const count = matches[0]?.name === lower ? 1 : 5;
  for (const { name, summary } of matches.slice(0, count)) {
    const signature = signatures[name];
    size += Buffer.byteLength(signature) + Buffer.byteLength(summary);
    // The cap limits further hits; the best match always comes back, even
    // when its signature alone is larger (prime's is).
    if (hits.length && size > 10 * 1024) break;
    hits.push(`/** ${summary} */\n${signature}`);
  }
  return (
    hits.join("\n\n") ||
    // i18n-ignore: stable agent or HTTP protocol text
    `No matching operations. Try a namespace or read ${typesPath}.`
  );
}

export function prepareExecution(
  actorId: string,
  currentContext: (dryRun: boolean) => Promise<OpContext>,
) {
  return async (
    { code, dryRun = false }: z.infer<typeof codeInput>,
    thread?: string,
  ) => {
    const { executeInWorker } = await import("./code-worker.server");
    const context = async () => {
      const ctx = await currentContext(dryRun);
      return thread ? { ...ctx, harnessSession: thread } : ctx;
    };
    const result = await executeInWorker(
      code,
      [zackProvider(actorId, context, dryRun)],
      dryRun,
    );
    if (result.nextWrite) {
      const area = namespaceArea(
        result.nextWrite.operation.replace(/^zack\./, ""),
      );
      if (
        area &&
        area !== "core" &&
        !(await readAreas((await currentContext(true)).db))[area]
      ) {
        const { nextWrite, ...rest } = result;
        return {
          ...rest,
          error: {
            code: "area_disabled" as const,
            message: areaDisabled(area).message,
            operation: nextWrite.operation,
          },
        };
      }
    }
    return result;
  };
}

export function createCodeMcp(
  execute: ReturnType<typeof prepareExecution>,
  version: string,
  recordUse: () => Promise<unknown>,
  areas: () => Promise<AreaState>,
  /** What this connection may call; search shows nothing else. */
  allowed: (op: (typeof manifest)[number]) => boolean = () => true,
) {
  const server = new McpServer(
    { name: "zack-code", version },
    {
      instructions: `${zackLine} Here: execute \`return await zack.prime({ since: "last" })\`.`,
    },
  );
  server.registerTool(
    "search",
    {
      description:
        // i18n-ignore: stable agent or HTTP protocol text
        "Find Zack operations and TypeScript signatures by name or intent.",
      inputSchema: searchInput,
      annotations: { readOnlyHint: true },
    },
    async ({ query }) => {
      await recordUse();
      return {
        content: [
          {
            type: "text",
            text: searchOperations(query, await areas(), allowed),
          },
        ],
      };
    },
  );
  server.registerTool(
    "execute",
    {
      description:
        // i18n-ignore: stable agent or HTTP protocol text
        "Run an async JavaScript or erasable TypeScript function body with await, return, console.log and zack.*. Use search for signatures. Up to 64 calls. dryRun stops at the first write and previews its input.",
      inputSchema: codeInput,
      annotations: { readOnlyHint: false, destructiveHint: true },
    },
    async (input, { mcpReq }) => {
      if (!input.dryRun) await recordUse();
      const data = await execute(input, mcpThread(mcpReq._meta));
      return {
        isError: data.error ? true : undefined,
        content: [{ type: "text", text: JSON.stringify(data) }],
      };
    },
  );
  return server;
}

const bearer = [{ bearer: [] }];
const errors = Object.fromEntries(
  [401, 403, 404, 409, 422, 500].map((status) => [
    status,
    {
      // i18n-ignore: stable agent or HTTP protocol text
      description: "Zack error",
      content: {
        "application/json": {
          schema: { $ref: "#/components/schemas/Error" },
        },
      },
    },
  ]),
);
const jsonResponse = (description: string, schema: object, status = 200) => ({
  [status]: { description, content: { "application/json": { schema } } },
});
const textResponse = (media: string) => ({
  200: {
    // i18n-ignore: stable agent or HTTP protocol text
    description: "Text response",
    content: { [media]: { schema: { type: "string" } } },
  },
});
const success = (data: object | boolean = {}) => ({
  type: "object",
  required: ["ok", "data"],
  properties: {
    ok: { const: true },
    data,
    events: { type: "array", items: { type: "string" } },
  },
});
const id = {
  in: "path",
  name: "id",
  required: true,
  schema: { type: "string" },
};
const query = (name: string) => ({
  in: "query",
  name,
  schema: { type: "string" },
});
function post(summary: string, schema: object, data?: object | boolean) {
  return {
    summary,
    security: bearer,
    requestBody: {
      required: true,
      content: { "application/json": { schema } },
    },
    // i18n-ignore: stable agent or HTTP protocol text
    responses: { ...jsonResponse("Zack result", success(data)), ...errors },
  };
}

function openApiInput(input: (typeof manifest)[number]["input"], path: string) {
  const pointer = path.replaceAll("~", "~0").replaceAll("/", "~1");
  const prefix = `#/paths/${pointer}/post/requestBody/content/application~1json/schema`;
  return JSON.parse(
    JSON.stringify(input, (key, value) =>
      key === "$ref" &&
      typeof value === "string" &&
      value.startsWith("#/$defs/")
        ? prefix + value.slice(1)
        : value,
    ),
  );
}

export function openApi(version: string, entries: typeof manifest) {
  return Response.json({
    openapi: "3.1.0",
    // i18n-ignore: stable agent or HTTP protocol text
    info: { title: "Zack HTTP API", version },
    paths: {
      ...Object.fromEntries(
        entries.map(({ name, summary, input }) => [
          operationPath(name),
          {
            post: {
              ...post(
                summary,
                openApiInput(input, operationPath(name)),
                responseSchemas[name],
              ),
              operationId: name,
              "x-zack-typescript": signatures[name],
            },
          },
        ]),
      ),
      [codePath]: {
        post: post(
          // i18n-ignore: stable agent or HTTP protocol text
          "Execute an authenticated, bounded Zack program",
          z.toJSONSchema(codeInput, { io: "input" }),
          {
            type: "object",
            required: ["output"],
            properties: {
              output: { type: "array", items: {} },
              result: {},
              error: { type: "object" },
              completed: { type: "array", items: { type: "object" } },
              nextWrite: { type: "object" },
            },
          },
        ),
      },
      [typesPath]: { get: { responses: textResponse("text/plain") } },
      "/api/health": { get: { responses: jsonResponse("Ready", success()) } },
      "/api/v1/openapi.json": {
        get: {
          // i18n-ignore: stable agent or HTTP protocol text
          responses: jsonResponse("OpenAPI document", { type: "object" }),
        },
      },
      "/api/v1/onboarding.prompt": {
        // i18n-ignore: stable agent or HTTP protocol text
        get: { responses: jsonResponse("Setup prompt", success()) },
      },
      "/api/v1/ops": {
        get: {
          parameters: [query("name"), query("prefix")],
          security: bearer,
          responses: {
            ...jsonResponse(
              // i18n-ignore: stable agent or HTTP protocol text
              "Operation catalog",
              success({ type: "array", items: { type: "object" } }),
            ),
            ...errors,
          },
        },
      },
      "/api/v1/stream": {
        get: {
          security: bearer,
          responses: { ...textResponse("text/event-stream"), ...errors },
        },
      },
      "/api/v1/files": {
        post: {
          security: bearer,
          requestBody: {
            required: true,
            content: {
              "multipart/form-data": {
                schema: {
                  type: "object",
                  required: ["file"],
                  properties: { file: { type: "string", format: "binary" } },
                },
              },
            },
          },
          responses: {
            // i18n-ignore: stable agent or HTTP protocol text
            ...jsonResponse("Uploaded file metadata", success(), 201),
            ...errors,
          },
        },
      },
      "/api/v1/files/{id}": {
        get: {
          security: bearer,
          parameters: [id, query("play")],
          responses: {
            200: {
              // i18n-ignore: stable agent or HTTP protocol text
              description: "File bytes",
              content: {
                "application/octet-stream": {
                  schema: { type: "string", format: "binary" },
                },
              },
            },
            // i18n-ignore: stable agent or HTTP protocol text
            206: { description: "Audio byte range" },
            // i18n-ignore: stable agent or HTTP protocol text
            416: { description: "Invalid byte range" },
            ...errors,
          },
        },
      },
    },
    components: {
      securitySchemes: { bearer: { type: "http", scheme: "bearer" } },
      schemas: {
        Error: {
          type: "object",
          required: ["ok", "error"],
          properties: {
            ok: { const: false },
            error: {
              type: "object",
              required: ["code", "message"],
              properties: {
                code: { type: "string" },
                message: { type: "string" },
                hint: { type: "string" },
              },
            },
          },
        },
      },
    },
  });
}
