import type { z } from "zod";

export type OpKind = "read" | "write" | "destructive";
export type ManifestEntry = {
  name: string;
  summary: string;
  kind: OpKind;
  mcp?: "default" | "code-only";
  input: z.core.JSONSchema.JSONSchema;
  cli: { positional?: string[] };
};
export type ErrorCode =
  | "unauthorized"
  | "forbidden"
  | "area_disabled"
  | "not_found"
  | "conflict"
  | "validation"
  | "internal";
export type NextCall = { op: string; input: Record<string, unknown> };
export type Blocker = { kind: string; count: number; examples: string[] };
export type ErrorDetails = { blockers?: Blocker[]; next?: NextCall[] };
export type Envelope<T> =
  | { ok: true; data: T; events?: string[] }
  | {
      ok: false;
      error: { code: ErrorCode; message: string; hint?: string } & ErrorDetails;
    };
export type LiveEvent = {
  entity: string;
  id: string;
  op: string;
  actorId: string | null;
  taskId?: string;
  accessChanged?: boolean;
  runId?: string;
  /** Only these actors may receive the event (fixed when it was written: a meeting's owner). */
  audience?: string[];
};
