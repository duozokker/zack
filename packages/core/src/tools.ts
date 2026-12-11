import {
  fromJsonSchema,
  type JsonSchemaType,
  type Tool,
} from "@modelcontextprotocol/server";
import type { ManifestEntry } from "./contract.ts";
import { maxLengthMessage, OpError, operationHint } from "./errors.ts";
import { formatDeletion } from "./output.ts";
import { agentBodyRule, agentCommentRule } from "./rules.ts";

// The grouped tool surface shared by MCP and the agent loop: one tool per
// namespace with an `action` enum, generated from the operation registry.
const groups = {
  prime: "Briefing",
  search: "Search",
  task: "Tasks",
  comment: "Comments",
  inbox: "Inbox cards",
  project: "Projects",
  doc: "Wiki",
  timeline: "Timeline",
  source: "Sources",
  file: "Attachments",
  tag: "Tags",
  history: "History",
  people: "People and access",
  connection: "Agent connections (Code Mode and CLI only)",
  push: "Web Push devices",
  worker: "Workers",
  run: "Agent runs",
  client: "Time tracking clients",
  time: "Timers, timesheets, reports and billing",
  docs: "Guides and reference",
  idea: "Ideas and voting",
  experiment: "Experiments and evidence",
  playbook: "Validation experiment playbooks",
  asset: "Portfolio assets",
  link: "Portfolio connections",
  win: "Portfolio proof points",
  request: "Questions and handovers",
  key: "Request keys by name, reason and minutes. Use zack keys run locally.",
  routine: "Recurring tasks",
  meeting: "Meetings",
};

export function groupedAddress(name: string) {
  const [namespace, ...parts] = name.split(".");
  if (namespace === "secret") return ["request", name];
  if (namespace === "suggestion") return ["comment", name];
  if (
    ["actor", "agent", "token", "person", "invite", "language"].includes(
      namespace,
    )
  )
    return ["people", name];
  if (name === "me") return ["people", "me"];
  if (name === "sweep") return ["task", "sweep"];
  if (namespace === "assumption" || (namespace === "idea" && parts.length > 1))
    return ["idea", name];
  if (namespace === "evidence") return ["experiment", name];
  return [namespace, parts.join(".") || name];
}

type Field = {
  type?: string;
  description?: string;
  maxLength?: number;
  enum?: unknown[];
  items?: Field;
  properties?: Fields;
  required?: string[];
  additionalProperties?: boolean | Field;
  anyOf?: Field[];
};
type Fields = Record<string, Field>;

// The inbox operation already uses "action" for its dismissal reason.
const wireKey = (name: string) => (name === "action" ? "resolution" : name);
const opKey = (name: string) => (name === "resolution" ? "action" : name);

export function resultText(data: unknown, summary: string, name = "") {
  const deletion = formatDeletion(name, data, true);
  if (deletion) return deletion;
  const serialized = JSON.stringify(data ?? null);
  if (serialized.length <= 240) return serialized;
  if (Array.isArray(data)) return `${data.length} records.`;
  if (data && typeof data === "object") {
    const item = data as Record<string, unknown>;
    if (typeof item.num === "number")
      return `${"stage" in item ? "I" : "Z"}-${item.num} · ${item.stage ?? item.status ?? ""} · ${item.title ?? ""}`;
    if (typeof item.slug === "string")
      return `${item.slug} · ${item.title ?? item.name ?? ""}`;
    if (
      item.actor &&
      typeof item.actor === "object" &&
      "handle" in item.actor &&
      Array.isArray(item.tasks) &&
      Array.isArray(item.projects)
    )
      return `@${item.actor.handle} · ${item.tasks.length} open tasks · ${item.projects.length} projects`;
  }
  return summary;
}

export function errorText(error: unknown) {
  const message = error instanceof Error ? error.message : "Operation failed.";
  if (error instanceof OpError && error.details?.next?.length)
    return [
      message,
      ...error.details.next.map(
        ({ op, input }) => `- Next: ${op} ${JSON.stringify(input)}`,
      ),
    ].join("\n");
  const hint =
    error && typeof error === "object" && "hint" in error
      ? error.hint
      : undefined;
  return hint && !message.includes(String(hint))
    ? `${message} ${hint}`
    : message;
}

function properties(op: ManifestEntry) {
  const { credential: _credential, ...fields } = (op.input.properties ??
    {}) as Fields;
  if (op.name === "key.import") delete fields.entries;
  return fields;
}

function publicField(field: Field): Field {
  const variants = field.anyOf?.filter(({ type }) => type !== "null");
  if (
    variants &&
    variants.length > 1 &&
    (variants.some(({ type }) => type === "array") ||
      (variants.some(({ type }) => type === "integer") &&
        variants.some(({ type }) => type === "string")))
  )
    return { description: field.description, anyOf: variants.map(publicField) };
  const variant =
    field.anyOf?.find((item) => item.type === "string") ??
    field.anyOf?.find((item) => item.type !== "null") ??
    field;
  const {
    type,
    enum: values,
    items,
    properties,
    required,
    additionalProperties,
  } = variant;
  return {
    type,
    enum: values,
    items: items ? publicField(items) : undefined,
    properties,
    required,
    additionalProperties,
    description: field.description ?? variant.description,
  };
}

function mergeFields(previous: Field, next: Field): Field {
  if (previous.anyOf || next.anyOf) {
    const variants: Field[] = [];
    for (const field of [
      ...(previous.anyOf ?? [previous]),
      ...(next.anyOf ?? [next]),
    ]) {
      const arrayIndex =
        field.type === "array"
          ? variants.findIndex((item) => item.type === "array")
          : -1;
      if (arrayIndex >= 0)
        variants[arrayIndex] = mergeFields(variants[arrayIndex], field);
      else if (
        !variants.some((item) => JSON.stringify(item) === JSON.stringify(field))
      )
        variants.push(field);
    }
    return {
      description: previous.description ?? next.description,
      anyOf: variants,
    };
  }
  if (
    previous.type === "array" &&
    next.type === "array" &&
    previous.items &&
    next.items
  )
    return { ...previous, items: mergeFields(previous.items, next.items) };
  if (
    previous.type !== next.type ||
    (previous.type === "object" &&
      JSON.stringify(previous.properties) !== JSON.stringify(next.properties))
  ) {
    const variants = [
      ...(previous.anyOf ?? [previous]),
      ...(next.anyOf ?? [next]),
    ];
    return {
      anyOf: [
        ...new Map(
          variants.map((variant) => [JSON.stringify(variant), variant]),
        ).values(),
      ],
      description:
        [
          ...new Set(
            variants.flatMap(({ description }) =>
              description ? [description] : [],
            ),
          ),
        ].join(" ") || undefined,
    };
  }
  return {
    ...previous,
    enum:
      previous.enum && next.enum
        ? [...new Set([...previous.enum, ...next.enum])]
        : undefined,
  };
}

// Keep field guidance at the tool level. The operation guide has the full
// nested descriptions; preserve their types, enum values and constraints here.
function withoutDescriptions(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(withoutDescriptions);
  if (!value || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value)
      .filter(
        ([key, item]) => key !== "description" || typeof item !== "string",
      )
      .map(([key, item]) => [key, withoutDescriptions(item)]),
  );
}
const sharedFieldHelp = [
  "Maximum items to return (default 100).",
  "Nullable fields to reset.",
  "Short, actionable title. Agents: at most 100 characters and no emoji.",
  agentBodyRule,
  agentCommentRule,
] as const;
const sharedDescriptions = new Set<string>(sharedFieldHelp);

export const mcpFieldInstructions = `Common fields: limit caps results (normally 100); clear lists nullable fields to reset without sending them. Agent task titles are actionable, up to 100 characters, and emoji-free. ${agentBodyRule} ${agentCommentRule} Creating actions take an optional idempotencyKey: one random key per intended write; a retry with the same key within a day returns the first result.`;

function advertisedFields(fields: Fields) {
  return Object.fromEntries(
    Object.entries(fields).map(([key, field]) => [
      key,
      {
        ...(withoutDescriptions(field) as Field),
        description:
          field.description && !sharedDescriptions.has(field.description)
            ? field.description
            : undefined,
      },
    ]),
  );
}

export type GroupedTool = {
  name: string;
  description: string;
  /** Flat JSON Schema advertised to clients; validated per action on resolve. */
  inputSchema: Tool["inputSchema"] & JsonSchemaType;
  readOnly: boolean;
  destructive: boolean;
  /** Maps tool arguments to one operation and its input, or throws a fix-it message. */
  resolve(
    args: Record<string, unknown>,
  ): Promise<{ op: ManifestEntry; input: Record<string, unknown> }>;
};

export function groupedTools(
  manifest: ManifestEntry[],
  include: (op: ManifestEntry) => boolean = () => true,
): GroupedTool[] {
  const ordered = [...manifest].sort((a, b) =>
    a.name < b.name ? -1 : a.name > b.name ? 1 : 0,
  );
  const tools: GroupedTool[] = [];
  const descriptions = new Map<string, string>(Object.entries(groups));
  for (const op of ordered) {
    const [group] = groupedAddress(op.name);
    if (!descriptions.has(group)) descriptions.set(group, group);
  }
  for (const [group, description] of descriptions) {
    const actions = new Map(
      ordered.flatMap((op) => {
        const [family, action] = groupedAddress(op.name);
        return family === group && include(op) ? [[action, op] as const] : [];
      }),
    );
    if (!actions.size) continue;
    const valid = [...actions.keys()];
    const fields: Fields = { action: { type: "string", enum: valid } };
    let nullable = false;
    const usage = [];
    for (const [action, op] of actions) {
      const required = op.input.required?.map(wireKey).join(", ");
      usage.push(`${action}${required ? `(${required})` : ""}: ${op.summary}`);
      for (const [key, schema] of Object.entries(properties(op))) {
        nullable ||= !!schema.anyOf?.some((variant) => variant.type === "null");
        const field = publicField(schema);
        const fieldKey = wireKey(key);
        const previous = fields[fieldKey];
        fields[fieldKey] = previous ? mergeFields(previous, field) : field;
      }
    }
    if (nullable)
      fields.clear = {
        type: "array",
        items: { type: "string" },
        description: "Nullable fields to reset.",
      };

    const validators = new Map<Field, ReturnType<typeof fromJsonSchema>>();
    tools.push({
      name: `zack_${group}`,
      description: usage.length
        ? `${description}.\n${usage.join("\n")}`
        : `${description}.`,
      inputSchema: {
        type: "object",
        properties: advertisedFields(fields),
        required: ["action"],
      } as GroupedTool["inputSchema"],
      readOnly: [...actions.values()].every((op) => op.kind === "read"),
      destructive: [...actions.values()].some(
        (op) => op.kind === "destructive",
      ),
      async resolve(args) {
        const { action, clear, ...input } = args;
        const op = typeof action === "string" ? actions.get(action) : undefined;
        if (!op)
          throw new OpError(
            "validation",
            `action: Choose ${valid.join(", ")}.`,
          );
        const allowed = properties(op);
        if (clear !== undefined) {
          if (
            !nullable ||
            !Array.isArray(clear) ||
            clear.some((key) => typeof key !== "string")
          )
            throw new OpError(
              "validation",
              "clear: Pass an array of nullable field names.",
            );
          for (const key of clear) {
            if (
              !Object.hasOwn(allowed, key) ||
              !allowed[key].anyOf?.some((item) => item.type === "null")
            )
              throw new OpError(
                "validation",
                `clear: ${key} cannot be reset for ${action}.`,
              );
            if (Object.hasOwn(input, key))
              throw new OpError(
                "validation",
                `${key}: Remove the value when resetting this field.`,
              );
            Object.defineProperty(input, key, {
              value: null,
              enumerable: true,
            });
          }
        }
        const unexpected = Object.keys(input).filter((key) =>
          key === "resolution"
            ? !Object.hasOwn(allowed, "action")
            : !Object.hasOwn(allowed, key),
        );
        const missing = (op.input.required ?? [])
          .map(wireKey)
          .filter((key) => !Object.hasOwn(input, key));
        const invalid: string[] = [];
        for (const [key, value] of Object.entries(input)) {
          if (unexpected.includes(key)) continue;
          const field = allowed[opKey(key)];
          let schema = validators.get(field);
          if (!schema) {
            schema = fromJsonSchema(field as JsonSchemaType);
            validators.set(field, schema);
          }
          const result = await schema["~standard"].validate(value);
          if (result.issues) {
            if (
              typeof value === "string" &&
              field.maxLength !== undefined &&
              value.length > field.maxLength
            ) {
              invalid.push(
                `${key}: ${maxLengthMessage(field.maxLength, value.length)}`,
              );
              continue;
            }
            const descriptor = publicField(field);
            const expected =
              descriptor.enum?.join(" | ") ??
              descriptor.description ??
              descriptor.type;
            invalid.push(expected ? `${key} (${expected})` : key);
          }
        }
        const errors = [
          missing.length ? `Missing: ${missing.join(", ")}.` : "",
          unexpected.length
            ? `Fields unavailable for ${action}: ${unexpected.join(", ")}.`
            : "",
          invalid.length ? `Invalid: ${invalid.join("; ")}.` : "",
        ].filter(Boolean);
        if (errors.length)
          throw new OpError(
            "validation",
            errors.join(" "),
            operationHint(op.name),
          );
        return {
          op,
          input: Object.fromEntries(
            Object.entries(input).map(([key, value]) => [opKey(key), value]),
          ),
        };
      },
    });
  }
  return tools;
}
