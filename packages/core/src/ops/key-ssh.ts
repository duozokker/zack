import { createHash } from "node:crypto";
import { t } from "@zack/i18n";
import { and, eq, isNull } from "drizzle-orm";
import { z } from "zod";
import { actor, request, sshRegistration } from "../db/schema.ts";
import { forbidden, found, validation } from "../errors.ts";
import { defineOp } from "./define.ts";
import { actorRef } from "./fields.ts";
import { keyApproval } from "./key-approvals.ts";

function publicEd25519(value: string) {
  if (/PRIVATE KEY/i.test(value))
    validation(
      "Private keys are prohibited. Supply the ssh-ed25519 public key.",
    );
  const match = /^ssh-ed25519 ([A-Za-z0-9+/]{68})(?: [^\r\n]*)?$/.exec(
    value.trim(),
  );
  if (!match) validation("Provide one OpenSSH ssh-ed25519 public key.");
  const blob = Buffer.from(match[1], "base64");
  if (
    blob.readUInt32BE(0) !== 11 ||
    blob.subarray(4, 15).toString() !== "ssh-ed25519" ||
    blob.readUInt32BE(15) !== 32
  )
    validation("Invalid OpenSSH Ed25519 public key.");
  return {
    publicKey: `ssh-ed25519 ${match[1]}`,
    fingerprint: `SHA256:${createHash("sha256").update(blob).digest("base64").replace(/=+$/, "")}`,
  };
}
// Stored as on every earlier row; the apps word it for the reader
// (`renderSshApproval`), agents read it as it is.
const storedCheck = t("de", "serverInbox.sshFingerprintCheck");
const register = defineOp({
  name: "key.ssh-register",
  mcp: "code-only",
  kind: "write",
  summary:
    "Submit your own public Ed25519 key for workspace-owner fingerprint confirmation.",
  input: z.strictObject({ publicKey: z.string().max(8192) }),
  async handler(ctx, input) {
    if (ctx.actor.kind !== "human")
      forbidden("Sign in as the person who owns this public key.");
    const data = publicEd25519(input.publicKey);
    const owner = found(
      await ctx.db.query.actor.findFirst({
        where: and(
          eq(actor.kind, "human"),
          eq(actor.role, "owner"),
          isNull(actor.disabledAt),
        ),
      }),
      "Workspace owner",
    );
    const row = await keyApproval(
      ctx,
      owner.id,
      `SSH @${ctx.actor.handle}`,
      {
        person: ctx.actor.handle,
        fingerprint: data.fingerprint,
        pruefung: storedCheck,
      },
      storedCheck,
    );
    const prev = await ctx.db.query.sshRegistration.findFirst({
      where: eq(sshRegistration.id, ctx.actor.id),
    });
    if (prev)
      await ctx.audit.update("ssh_registration", prev, {
        ...data,
        requestId: row.id,
      });
    else
      await ctx.audit.insert("ssh_registration", {
        id: ctx.actor.id,
        ...data,
        requestId: row.id,
      });
    return { requestId: row.id, fingerprint: data.fingerprint };
  },
});
const confirmed = defineOp({
  name: "key.ssh-confirmed",
  kind: "read",
  summary: "Read only a person's currently confirmed SSH public key.",
  input: z.strictObject({ person: actorRef }),
  positional: ["person"],
  async handler(ctx, { person }) {
    const rows = await ctx.db
      .select({ publicKey: sshRegistration.publicKey })
      .from(sshRegistration)
      .innerJoin(actor, eq(actor.id, sshRegistration.id))
      .innerJoin(request, eq(request.id, sshRegistration.requestId))
      .where(
        and(
          eq(actor.handle, person),
          isNull(actor.disabledAt),
          eq(request.verdict, "yes"),
          isNull(request.stoppedAt),
          isNull(request.closedAt),
        ),
      );
    return rows.map((row) => row.publicKey);
  },
});
export const sshOps = [register, confirmed] as const;
