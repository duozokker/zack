import { z } from "zod";
import { acceptsThinking } from "../ai/models.ts";
import { aiProvider } from "../ai/provider.ts";
import { type AiContext, callModel } from "../ai/run.ts";
import type { Db } from "../db/index.ts";

/**
 * What the requester explicitly told Zack to change in this turn. It is read
 * from the requester's own message and nothing else: no thread, no files, no
 * task or wiki text, no tool results. Code verifies every entry against that
 * message and builds the operation input from it (policy.ts `verifyEntry`).
 *
 * The closed list of operations a request can run directly. Everything else is
 * inferred or confirmed, whatever an entry says.
 */
export const directOps = [
  "task.create",
  "task.assign",
  "task.status",
  "task.update",
  "task.claim",
  "task.decline",
  "task.block",
  "task.unblock",
  "task.link",
  "comment.add",
] as const;
export type DirectOp = (typeof directOps)[number];

const text = z.string().nullable();
// Strict: an unknown field makes the whole answer invalid.
const authorizedWrite = z.strictObject({
  op: z.enum(directOps),
  task: z.number().int().positive().nullable(),
  title: text,
  body: text,
  text: text,
  note: text,
  reason: text,
  assignee: text,
  status: z
    .enum(["backlog", "todo", "doing", "review", "done", "trash"])
    .nullable(),
  priority: z.enum(["low", "mid", "high"]).nullable(),
  weight: z.enum(["big", "hard", "easy"]).nullable(),
  dueOn: z
    .string()
    .regex(/^\d{4}-\d{2}-\d{2}$/)
    .nullable(),
  project: text,
  to: z.number().int().positive().nullable(),
  kind: z.enum(["blocks", "relates"]).nullable(),
});
export type AuthorizedWrite = z.infer<typeof authorizedWrite>;
const authorizationSchema = z.strictObject({
  writes: z.array(authorizedWrite).max(20),
});
export type Authorization = z.infer<typeof authorizationSchema>;
export const nothingAuthorized: Authorization = { writes: [] };

export type AuthorizeInput = {
  /** The requester's own message of this turn, nothing else. */
  request: string;
  /** YYYY-MM-DD, to resolve "morgen" or "Freitag". */
  today: string;
};
export interface Authorizer {
  authorize(
    input: AuthorizeInput,
    signal?: AbortSignal,
  ): Promise<Authorization>;
}

/**
 * The core boundary for every authoriser (the model call, a test, a caller's
 * own): anything that is not exactly the schema authorises nothing.
 */
export function parseAuthorization(raw: unknown): Authorization {
  const result = authorizationSchema.safeParse(raw);
  return result.success ? result.data : nothingAuthorized;
}

const nullable = (schema: Record<string, unknown>) => ({
  anyOf: [schema, { type: "null" }],
});
const str = nullable({ type: "string" });
const fields: Record<string, unknown> = {
  op: { type: "string", enum: directOps },
  task: nullable({ type: "integer" }),
  title: str,
  body: str,
  text: str,
  note: str,
  reason: str,
  assignee: str,
  status: nullable({
    type: "string",
    enum: ["backlog", "todo", "doing", "review", "done", "trash"],
  }),
  priority: nullable({ type: "string", enum: ["low", "mid", "high"] }),
  weight: nullable({ type: "string", enum: ["big", "hard", "easy"] }),
  dueOn: nullable({ type: "string", format: "date" }),
  project: str,
  to: nullable({ type: "integer" }),
  kind: nullable({ type: "string", enum: ["blocks", "relates"] }),
};
export const authorizationJsonSchema = {
  type: "object",
  additionalProperties: false,
  required: ["writes"],
  properties: {
    writes: {
      type: "array",
      items: {
        type: "object",
        additionalProperties: false,
        required: Object.keys(fields),
        properties: fields,
      },
    },
  },
};

export const authorizerPrompt = `You read one chat message a person wrote to Zack, the task tool of a small team. List only the changes this person explicitly instructs Zack to make now. You see nothing but this message.

No entry for: questions ("Was blockiert Z-12?"), wishes or plans ("Z-12 sollte bald fertig sein"), hypotheticals, quoted text, requests to look something up, and anything that refers to content you cannot see ("mach aus dem Thread Aufgaben", "die erste", "die von oben", "wie im Transkript"). When in doubt, leave it out; a missing entry only costs the person one click.

One entry per change, with op:
- task.create: new task. title, and body only if the person dictates one.
- task.assign (assignee), task.status (status; note only when closing), task.update (only priority, weight, dueOn or project), task.claim (the person takes it), task.decline (gives it back; reason), task.block (text: what blocks), task.unblock, task.link (to, kind), comment.add (text).
Anything else (renaming, rewording, approving, answering, extending, wiki, projects): no entry.

task and to: the number from "Z-12" or a Zack task link "…/?t=12", else null.
title, body, text, reason, note: copied from the message character for character. Never rephrase, correct, translate or complete.
assignee: a person named in the message, exactly as written there (an @handle like @jonas, or a name). null when nobody is named or the person means themselves. Never "me".
project: the project name or slug exactly as written.
status: erledigt/fertig → done, in Arbeit/anfangen → doing, to-do → todo, Backlog → backlog, zur Freigabe → review, Papierkorb/löschen/weg → trash.
priority: hoch/dringend → high, mittel/normal → mid, niedrig → low. weight: groß → big, schwer → hard, leicht/klein → easy. kind: blockiert → blocks, verknüpfen → relates.
dueOn: YYYY-MM-DD, resolved against today, only from a date or day the message names.
Every field the person did not give is null.`;

/** The authorizer as job "agent.authorize" of the AI module (fast tier). */
export class AiAuthorizer implements Authorizer {
  constructor(private ai: AiContext) {}

  async authorize(input: AuthorizeInput, signal?: AbortSignal) {
    try {
      const { reply } = await callModel(
        { ...this.ai, signal },
        "agent.authorize",
        (model) => ({
          system: [
            {
              type: "text",
              text: authorizerPrompt,
              cache_control: { type: "ephemeral" },
            },
          ],
          ...(acceptsThinking(model, "between_tools")
            ? { thinking: { type: "between_tools" as const } }
            : {}),
          output_config: {
            format: { type: "json_schema", schema: authorizationJsonSchema },
          },
          messages: [
            {
              role: "user",
              // The message and the date: nothing anyone else can edit.
              content: `Heute: ${input.today}\n\nNachricht:\n${input.request}`,
            },
          ],
        }),
      );
      if (reply.stop_reason !== "end_turn") return nothingAuthorized;
      const json = reply.content
        .flatMap((block) => (block.type === "text" ? [block.text] : []))
        .join("");
      return parseAuthorization(JSON.parse(json));
    } catch {
      // No authorisation without a clean answer (or without budget):
      // everything takes the click path.
      return nothingAuthorized;
    }
  }
}

export function createAuthorizer(db: Db, env: NodeJS.ProcessEnv = process.env) {
  const provider = aiProvider(env);
  return provider ? new AiAuthorizer({ db, provider }) : undefined;
}

/** Builds an authorised write with every unspecified field null (tests, replay). */
export function write(
  op: AuthorizedWrite["op"],
  values: Partial<Omit<AuthorizedWrite, "op">> = {},
): AuthorizedWrite {
  return {
    op,
    task: null,
    title: null,
    body: null,
    text: null,
    note: null,
    reason: null,
    assignee: null,
    status: null,
    priority: null,
    weight: null,
    dueOn: null,
    project: null,
    to: null,
    kind: null,
    ...values,
  };
}
