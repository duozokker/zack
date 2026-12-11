import { randomUUID } from "node:crypto";
import { and, eq, isNotNull, lte } from "drizzle-orm";
import { z } from "zod";
import { request, requestSecret } from "../db/schema.ts";
import { conflict, forbidden, OpError, validation } from "../errors.ts";
import { openServer, seal, serverKey } from "../sealed.ts";
import { fieldLimits } from "../text-limits.ts";
import { defineOp, type RunContext } from "./define.ts";
import { assertRequestTaskVisible } from "./request-access.ts";

type Secret = typeof requestSecret.$inferSelect;
type Scope = Pick<Secret, "id" | "requestId" | "recipientId" | "expiresAt">;
const ttl = 60 * 60 * 1000;
const ref = /^secret:\/\/([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})$/;

function aad(scope: Scope) {
  return Buffer.from(
    [
      scope.id,
      scope.requestId,
      scope.recipientId,
      new Date(scope.expiresAt).toISOString(),
    ].join(":"),
  );
}

export const credentialValue = z
  .string()
  .min(1)
  .max(fieldLimits.credential)
  .describe(
    "Private credential input. Send it through REST or local CLI stdin.",
  );

export function assertPrivateCredentialInput(ctx: RunContext) {
  if (!["api", "cli", "ui"].includes(ctx.via))
    forbidden(
      "Send credentials through the private web form or CLI/REST, outside the transcript.",
    );
}

export async function sealCredential(
  ctx: RunContext,
  row: typeof request.$inferSelect,
  value: string,
) {
  assertPrivateCredentialInput(ctx);
  const scope = {
    id: randomUUID(),
    requestId: row.id,
    recipientId: row.requesterId,
    expiresAt: new Date(+ctx.now + ttl).toISOString(),
  };
  const sealed = seal(serverKey(), aad(scope), Buffer.from(value));
  await ctx.audit.insert("request_secret", { ...scope, sealed });
  return scope.id;
}

export const getSecret = defineOp({
  name: "secret.get",
  kind: "write",
  summary:
    "Fetch a delivered credential once (CLI or REST; MCP gives the command).",
  positional: ["ref"],
  input: z.strictObject({
    ref: z.string().regex(ref).describe("secret:// ref from an outcome."),
  }),
  async handler(ctx, input) {
    const id = ref.exec(input.ref)?.[1];
    if (!id) validation("Copy the secret:// reference from your request.");
    const [row] = await ctx.db
      .select()
      .from(requestSecret)
      .where(eq(requestSecret.id, id));
    if (!row || row.recipientId !== ctx.actor.id)
      throw new OpError("not_found", "Credential not found.");
    if (!row.sealed || Date.parse(row.expiresAt) <= +ctx.now)
      conflict("The credential has expired or was already fetched.");
    const [parent] = await ctx.db
      .select({
        secretRef: request.secretRef,
        taskId: request.taskId,
      })
      .from(request)
      .where(eq(request.id, row.requestId));
    if (parent?.secretRef !== row.id)
      forbidden("This credential is no longer attached to the request.");
    await assertRequestTaskVisible(ctx, parent.taskId);
    if (ctx.via === "mcp")
      return {
        ref: input.ref,
        delivery:
          "Use zack secret get <ref> --file <new private path> or private REST.",
      };
    if (ctx.via !== "api" && ctx.via !== "cli")
      forbidden("Use private REST or CLI to fetch a credential.");
    const value = openServer(aad(row), row.sealed).toString("utf8");
    await ctx.audit.update("request_secret", row, {
      sealed: null,
      fetchedAt: ctx.now.toISOString(),
    });
    return { ref: input.ref, value };
  },
});

export const revokeSecret = defineOp({
  name: "secret.revoke",
  kind: "write",
  summary: "Invalidate an unused credential.",
  positional: ["ref"],
  input: getSecret.input,
  async handler(ctx, { ref: reference }) {
    const id = ref.exec(reference)?.[1];
    if (!id) validation("Copy the secret:// reference from your request.");
    const [row] = await ctx.db
      .select({
        secret: requestSecret,
        ownerId: request.ownerId,
        reviewerId: request.reviewerId,
        targetId: request.targetId,
        taskId: request.taskId,
      })
      .from(requestSecret)
      .innerJoin(request, eq(request.id, requestSecret.requestId))
      .where(eq(requestSecret.id, id));
    if (
      !row ||
      ![
        row.secret.recipientId,
        row.ownerId,
        row.reviewerId,
        row.targetId,
      ].includes(ctx.actor.id)
    )
      throw new OpError("not_found", "Credential not found.");
    await assertRequestTaskVisible(ctx, row.taskId);
    if (row.secret.sealed)
      await ctx.audit.update("request_secret", row.secret, {
        sealed: null,
        expiredAt: ctx.now.toISOString(),
      });
    return { ref: reference };
  },
});

export async function expireCredentials(ctx: RunContext) {
  const expired = await ctx.db
    .select()
    .from(requestSecret)
    .where(
      and(
        lte(requestSecret.expiresAt, ctx.now.toISOString()),
        isNotNull(requestSecret.sealed),
      ),
    )
    .limit(100);
  for (const row of expired) {
    await ctx.audit.update("request_secret", row, {
      sealed: null,
      expiredAt: ctx.now.toISOString(),
    });
    await ctx.audit.flush("Expired a one-use request credential.");
  }
}
