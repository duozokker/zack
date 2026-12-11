import { t } from "@zack/i18n";
import { and, desc, eq } from "drizzle-orm";
import { z } from "zod";
import { pushSubscription as devices } from "../db/schema.ts";
import { conflict, found } from "../errors.ts";
import {
  configuredPush,
  endpointFingerprint,
  isPushEndpoint,
  sendPush,
} from "../push.ts";
import { defineOp, type RunContext } from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import { human, recordId } from "./fields.ts";

type Device = typeof devices.$inferSelect;
function publicDevice({ id, device, endpoint, createdAt }: Device) {
  return { id, device, fingerprint: endpointFingerprint(endpoint), createdAt };
}

const deviceId = z.strictObject({ id: recordId.describe("Push device ID.") });
function ownedDevice(ctx: RunContext, id: string) {
  return ctx.db
    .select()
    .from(devices)
    .where(and(eq(devices.id, id), eq(devices.actorId, ctx.actor.id)));
}

const list = defineOp({
  name: "push.list",
  mcp: "code-only",
  summary: "List my registered Web Push devices and the public VAPID key.",
  kind: "read",
  input: z.strictObject({}),
  async handler(ctx) {
    human(ctx);
    const rows = await ctx.db
      .select()
      .from(devices)
      .where(eq(devices.actorId, ctx.actor.id))
      .orderBy(desc(devices.createdAt));
    return {
      publicKey: (ctx.push ?? configuredPush)?.publicKey ?? null,
      devices: rows.map(publicDevice),
    };
  },
});

const subscribe = defineOp({
  name: "push.subscribe",
  mcp: "code-only",
  summary: "Register a Web Push subscription for my browser.",
  kind: "write",
  input: z.strictObject({
    endpoint: z
      .url()
      .max(2048)
      .refine(isPushEndpoint, "Unsupported push relay.")
      .describe("Browser push endpoint."),
    p256dh: z
      .string()
      .regex(/^[A-Za-z0-9_-]{87}$/)
      .describe("Browser subscription public key."),
    auth: z
      .string()
      .regex(/^[A-Za-z0-9_-]{22}$/)
      .describe("Browser subscription authentication secret."),
    device: z
      .string()
      .trim()
      .min(1)
      .max(80)
      .describe("Browser or device label."),
  }),
  async handler(ctx, input) {
    human(ctx);
    if (!(ctx.push ?? configuredPush))
      conflict("Web Push is disabled on this server.");
    const [existing] = await ctx.db
      .select()
      .from(devices)
      .where(eq(devices.endpoint, input.endpoint));
    if (existing && existing.actorId !== ctx.actor.id)
      conflict("This push registration already belongs to another account.");
    const row = existing
      ? existing.auth === input.auth &&
        existing.p256dh === input.p256dh &&
        existing.device === input.device
        ? existing
        : await ctx.audit.update("push_subscription", existing, input)
      : await ctx.audit.insert("push_subscription", {
          ...input,
          actorId: ctx.actor.id,
        });
    return publicDevice(row);
  },
});

const unsubscribe = defineOp({
  name: "push.unsubscribe",
  mcp: "code-only",
  summary: "Remove one of my Web Push devices.",
  kind: "destructive",
  positional: ["id"],
  input: deviceId.extend({ dryRun }),
  async handler(ctx, { id, dryRun }) {
    human(ctx);
    const [row] = await ownedDevice(ctx, id);
    const plan = new Deletion(ctx, id, dryRun);
    if (row) {
      plan.remove("push_subscription", [row], ({ device }) => device, true);
      plan.irreversible(
        "Register the push device again to receive notifications.",
      );
    }
    return {
      ...(await plan.finish("Removed push device.")),
      removed: Boolean(row) && !dryRun,
    };
  },
});

const test = defineOp({
  name: "push.test",
  mcp: "code-only",
  summary: "Queue a test notification for one of my Web Push devices.",
  kind: "write",
  positional: ["id"],
  input: deviceId,
  async handler(ctx, { id }) {
    human(ctx);
    const push = ctx.push ?? configuredPush;
    if (!push) conflict("Web Push is disabled on this server.");
    const [row] = await ownedDevice(ctx, id);
    found(row, "Push device");
    ctx.afterCommit.push((db) =>
      sendPush(
        db,
        push,
        ctx.actor.id,
        (language) => ({
          title: t(language, "push.testTitle"),
          body: t(language, "push.testBody"),
          path: "/inbox",
          tag: "zack-push-test",
        }),
        id,
      ),
    );
    return { queued: true };
  },
});

export const pushOps = [list, subscribe, unsubscribe, test] as const;
