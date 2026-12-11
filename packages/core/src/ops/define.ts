import type { Language } from "@zack/i18n";
import { z } from "zod";
import type { Extractor } from "../ai/index.ts";
import type { MemoryModel } from "../ai/memory.ts";
import type { Transcriber } from "../ai/transcribe.ts";
import type { ManifestEntry, OpKind } from "../contract.ts";
import type { Db } from "../db/index.ts";
import type { actor, via } from "../db/schema.ts";
import type { DispatchDeadline } from "../deadline.ts";
import type { Audit, EventBus } from "../events.ts";

import type { Mailer } from "../mail.ts";
import type { PushService } from "../push.ts";

export type Actor = typeof actor.$inferSelect;
export type OpContext = {
  db: Db;
  actor: Actor;
  via: (typeof via.enumValues)[number];
  /** Original text from a verified Slack request reply, alongside its structured answer. */
  slackAnswerText?: string;
  distributionVersion?: string;
  cliVersion?: string;
  now: Date;
  clock?: () => Date;
  signal?: AbortSignal;
  revalidate?: () => Promise<void>;
  readonly?: boolean;
  /**
   * The request carries the desktop app's own sign-in (an app-session
   * token minted from a browser session). It counts as the signed-in app
   * for the browser-only operations; `via` still says "api".
   */
  app?: boolean;
  /**
   * The scopes of the agent connection a request came through (OAuth).
   * Undefined means the actor's full rights: a browser session or a classic
   * `zk_` token. Checked by `permits` in access.ts.
   */
  scopes?: readonly string[];
  /** The agent connection a request came through, if any. */
  connectionId?: string;
  harnessSession?: string;
  /**
   * The connection's scopes now, read under the write lock; null when it
   * ended. Writes check these, not the ones read at authentication.
   */
  currentScopes?: (db: Db) => Promise<readonly string[] | null>;
  /** Approves and revokes OAuth grants; set by the web server. */
  grants?: GrantService;
  deadline?: DispatchDeadline;
  /** Check credential validity using the transaction that holds the write lock. */
  revalidateCredential?: (db: Db) => Promise<Actor | null>;
  origin?: string;
  readerLanguage?: Language;
  /**
   * Set when a person approves a change an agent prepared. The event records
   * it, so the content never counts as the person's own words.
   */
  proposed?: boolean;
  tz?: string;
  bus?: EventBus;
  extractor?: Extractor;
  /** Test double for memory upkeep model jobs; null disables them. */
  memoryModel?: MemoryModel | null;
  push?: PushService;
  mailer?: Mailer;
  transcriber?: Transcriber | null;
  background?: (job: Promise<void>) => void;
  /**
   * Set when the operation runs inside a caller's transaction: live events and
   * background jobs are handed to the caller, which runs them after its own
   * commit (with its own database handle) and drops them on rollback.
   */
  deferred?: ((db: Db) => void)[];
  /**
   * Idempotency key sent by the transport (REST `Idempotency-Key` header);
   * used by idempotent operations when the input carries none.
   */
  idempotencyKey?: string;
};

/**
 * The authorization server side of agent connections. The web server
 * implements it with Better Auth; tests use a fake.
 */
export type GrantService = {
  /** Claim a pending device request for the signed-in person and describe it. */
  deviceRequest(userCode: string): Promise<DeviceRequest>;
  /**
   * Approve (with the chosen scope) or deny a device request. Approving
   * returns its device code, the exact grant the approval is bound to.
   * `tx` is the operation's transaction: the desktop app's decision is
   * written there, so it commits or rolls back with its connection.
   */
  decideDevice(
    userCode: string,
    decision: { approve: true; scope: string } | { approve: false },
    tx: Db,
  ): Promise<string | null>;
  /** Describe the OAuth client behind a signed authorization query. */
  authorizationRequest(query: string): Promise<DeviceRequest>;
  /** Finish or refuse a browser authorization; returns where to go next. */
  decideAuthorization(
    query: string,
    decision: { approve: true; scope: string } | { approve: false },
  ): Promise<string>;
  /** Drop every token and stored consent of this client for this person. */
  revoke(clientId: string, userId: string): Promise<void>;
};
export type DeviceRequest = {
  clientId: string;
  replacement?: { connectionId?: string };
  /** The client's own name, unverified unless `verifiedHost` is set. */
  clientName: string | null;
  /** Host of a Client ID Metadata Document URL, which proves the origin. */
  verifiedHost: string | null;
  requestedScopes: string[];
  requestedAt: string | null;
  expiresAt: string | null;
  ip: string | null;
  userAgent: string | null;
  status: "pending" | "approved" | "denied";
};

export type RunContext = OpContext & {
  audit: Audit;
  deletion?: { operation: string; parameters: Record<string, unknown> };
  afterCommit: ((db: Db) => Promise<void>)[];
};
// Described once in the MCP server instructions and the docs rather than on
// every tool, so grouped discovery stays small; idempotency.ts checks it.
export const idempotencyKey = z.string();

/**
 * An operation that accepts the shared optional `idempotencyKey` replays its
 * first result. An operation with its own key field (request.handoff returns
 * the existing hand-over for a reused key) keeps that behaviour.
 */
export const idempotent = (op: { input: z.ZodObject }) => {
  const field = op.input.shape.idempotencyKey;
  return field instanceof z.ZodOptional && field.unwrap() === idempotencyKey;
};

export function defineOp<const N extends string, S extends z.ZodObject, O>(op: {
  name: N;
  summary: string;
  kind: OpKind;
  /** Discovery in grouped MCP. Other adapters always include the operation. */
  mcp?: ManifestEntry["mcp"];
  input: S;
  positional?: string[];
  prepare?: (ctx: RunContext, input: z.output<S>) => Promise<void>;
  handler: (ctx: RunContext, input: z.output<S>) => Promise<O>;
}) {
  const input = op.input;
  return {
    ...op,
    prepareWrite:
      op.prepare &&
      ((ctx: RunContext, raw: unknown) => {
        const parsed = input.parse(raw);
        if (idempotent(op))
          delete (parsed as Record<string, unknown>).idempotencyKey;
        return op.prepare?.(ctx, parsed);
      }),
    run: (ctx: RunContext, raw: unknown) => {
      const parsed = input.parse(raw);
      // The registry consumes the key (see idempotent); handlers never see it.
      if (idempotent(op))
        delete (parsed as Record<string, unknown>).idempotencyKey;
      if (op.kind !== "destructive" || ctx.actor.kind !== "agent")
        return op.handler(ctx, parsed);
      const { dryRun: _dryRun, ...parameters } = parsed;
      return op.handler(
        { ...ctx, deletion: { operation: op.name, parameters } },
        parsed,
      );
    },
  };
}
