import { createHash, randomBytes } from "node:crypto";
import { and, desc, eq, isNull, sql } from "drizzle-orm";
import { alias } from "drizzle-orm/pg-core";
import { z } from "zod";
import { type Db, writeTransaction } from "../db/index.ts";
import * as s from "../db/schema.ts";
import { conflict, found, OpError } from "../errors.ts";
import { languages, recipientLanguage } from "../language.ts";
import { configuredMailer } from "../mail.ts";
import type { Actor, RunContext } from "./define.ts";
import { defineOp } from "./define.ts";
import { Deletion, dryRun } from "./deletion.ts";
import { owner, stamp } from "./fields.ts";
import { availableHandle, loginRemoved } from "./people.ts";
import { actorHistory } from "./remove-actors.ts";

/** How long the mailed link signs the person in. The address stays allowed. */
export const invitationDays = 7;

const email = z
  .string()
  .trim()
  .toLowerCase()
  .max(254)
  .pipe(z.email())
  .describe("E-mail address of the person.");
const language = z
  .enum(languages)
  .describe("Language of the invitation mail (default: the workspace's).");

const hash = (token: string) =>
  createHash("sha256").update(token).digest("hex");

type Invitation = typeof s.invitation.$inferSelect;

/**
 * Whether the current link's mail went out. A delivery that a restart cut
 * short never reports back, so after two minutes it counts as failed.
 */
function delivery(invitation: Invitation, now: Date) {
  if (invitation.sentAt) return "sent" as const;
  if (invitation.failedAt) return "failed" as const;
  return now.getTime() - new Date(invitation.issuedAt).getTime() > 120_000
    ? ("failed" as const)
    : ("sending" as const);
}

function publicInvitation(
  invitation: Invitation,
  person: Actor,
  inviter: Actor | undefined,
  now: Date,
) {
  return {
    id: invitation.id,
    email: invitation.email,
    name: person.name,
    handle: person.handle,
    language: invitation.language,
    invitedBy: inviter?.handle ?? null,
    issuedAt: invitation.issuedAt,
    sentAt: invitation.sentAt,
    delivery: delivery(invitation, now),
    expiresAt: invitation.expiresAt,
    expired: new Date(invitation.expiresAt) <= now,
  };
}

/**
 * Mints a fresh link. Its mail goes out after the commit (deliver), so a slow
 * provider never holds the write lock and a rollback never leaves a mailed
 * link that does not exist.
 */
function issue(ctx: RunContext) {
  if (!configuredMailer(ctx))
    throw new OpError(
      "internal",
      "Zack cannot send mail here. Set RESEND_API_KEY and RESEND_FROM on the server.",
    );
  const token = randomBytes(32).toString("base64url");
  return {
    token,
    link: {
      tokenHash: hash(token),
      issuedAt: stamp(ctx),
      sentAt: null,
      failedAt: null,
      expiresAt: new Date(
        ctx.now.getTime() + invitationDays * 86_400_000,
      ).toISOString(),
    },
  };
}

/** Sends a link's mail once its invitation is committed, and records how it went. */
function deliver(
  ctx: RunContext,
  token: string,
  to: string,
  lang: (typeof languages)[number],
) {
  const mailer = configuredMailer(ctx);
  const tokenHash = hash(token);
  const inviter = ctx.actor.name;
  ctx.afterCommit.push(async (db) => {
    // Withdrawn or sent again meanwhile: this link is dead, so mail nothing.
    const current = await db.query.invitation.findFirst({
      columns: { id: true },
      where: eq(s.invitation.tokenHash, tokenHash),
    });
    if (!current || !mailer) return;
    const outcome = await mailer
      .invitation({
        to,
        language: lang,
        inviter,
        token,
        // Stable for this link, so a retry never sends it twice.
        idempotencyKey: `invitation/${tokenHash.slice(0, 32)}`,
      })
      .then(
        () => ({ sentAt: new Date().toISOString() }),
        () => {
          console.error("Zack could not send an invitation mail.");
          return { failedAt: new Date().toISOString() };
        },
      );
    await writeTransaction(db, (tx) =>
      tx
        .update(s.invitation)
        .set(outcome)
        .where(eq(s.invitation.tokenHash, tokenHash)),
    );
  });
}

/** Open invitations: the person has not signed in yet. */
async function openInvitation(ctx: RunContext, address: string) {
  const [row] = await ctx.db
    .select({ invitation: s.invitation, person: s.actor })
    .from(s.invitation)
    .innerJoin(s.actor, eq(s.actor.id, s.invitation.actorId))
    .where(eq(s.invitation.email, address));
  const { invitation, person } = found(row, "Invitation");
  if (person.userId)
    conflict(
      `@${person.handle} has already signed in.`,
      "Remove their access with person.remove.",
    );
  return { invitation, person };
}

const create = defineOp({
  name: "invite.create",
  // Owner and human only: agents are refused, so their discovery skips it.
  mcp: "code-only",
  summary:
    "Owner only. Invite a person by e-mail: the address may sign in from now on, and the mail's link signs them in once within seven days. The mail goes out right after; invite.list shows its delivery (sent, sending or failed).",
  kind: "write",
  positional: ["email"],
  input: z.strictObject({
    email,
    name: z
      .string()
      .trim()
      .min(1)
      .max(120)
      .optional()
      .describe("Display name (defaults to the address)."),
    language: language.optional(),
  }),
  async handler(ctx, input) {
    owner(ctx);
    const address = input.email;
    if (await loginRemoved(ctx.db, address))
      conflict(
        "This address was removed from the workspace.",
        "Restore the person through history.revert first.",
      );
    const [member] = await ctx.db
      .select({ handle: s.actor.handle })
      .from(s.actor)
      .innerJoin(s.user, eq(s.user.id, s.actor.userId))
      .where(sql`lower(${s.user.email}) = ${address}`);
    if (member) conflict(`@${member.handle} already uses Zack.`);
    if (
      await ctx.db.query.invitation.findFirst({
        where: eq(s.invitation.email, address),
      })
    )
      conflict(
        "This address is already invited.",
        `Send it again with invite.resend {"email":"${address}"}.`,
      );
    const waiting = await ctx.db.query.actor.findFirst({
      where: and(
        eq(s.actor.kind, "human"),
        isNull(s.actor.userId),
        isNull(s.actor.removedAt),
        sql`lower(${s.actor.inviteEmail}) = ${address}`,
      ),
    });
    const person =
      waiting && input.name && input.name !== waiting.name
        ? await ctx.audit.update("actor", waiting, { name: input.name })
        : (waiting ??
          (await ctx.audit.insert("actor", {
            kind: "human",
            role: "member",
            name: input.name ?? address.split("@")[0],
            handle: await availableHandle(
              input.name ?? address.split("@")[0],
              async (handle) =>
                !!(await ctx.db.query.actor.findFirst({
                  where: eq(s.actor.handle, handle),
                })),
            ),
            inviteEmail: address,
          })));
    const lang = input.language ?? (await recipientLanguage(ctx.db, address));
    const { token, link } = issue(ctx);
    const invitation = await ctx.audit.insert("invitation", {
      email: address,
      actorId: person.id,
      invitedBy: ctx.actor.id,
      createdActor: !waiting,
      language: lang,
      ...link,
    });
    deliver(ctx, token, address, lang);
    return publicInvitation(invitation, person, ctx.actor, ctx.now);
  },
});

const list = defineOp({
  name: "invite.list",
  mcp: "code-only",
  summary:
    "Owner only. List open invitations (people invited by e-mail who have not signed in yet) and the language new invitations default to.",
  kind: "read",
  input: z.strictObject({}),
  async handler(ctx) {
    owner(ctx);
    const inviter = alias(s.actor, "inviter");
    const rows = await ctx.db
      .select({ invitation: s.invitation, person: s.actor, inviter })
      .from(s.invitation)
      .innerJoin(s.actor, eq(s.actor.id, s.invitation.actorId))
      .leftJoin(inviter, eq(inviter.id, s.invitation.invitedBy))
      .where(and(isNull(s.actor.userId), isNull(s.actor.removedAt)))
      .orderBy(desc(s.invitation.issuedAt));
    return {
      language: await recipientLanguage(ctx.db),
      invitations: rows.map(({ invitation, person, inviter }) =>
        publicInvitation(invitation, person, inviter ?? undefined, ctx.now),
      ),
    };
  },
});

const resend = defineOp({
  name: "invite.resend",
  mcp: "code-only",
  summary:
    "Owner only. Send an open invitation again with a fresh seven-day link; the previous link stops working.",
  kind: "write",
  positional: ["email"],
  input: z.strictObject({ email, language: language.optional() }),
  async handler(ctx, input) {
    owner(ctx);
    const { invitation, person } = await openInvitation(ctx, input.email);
    const lang = input.language ?? invitation.language;
    const { token, link } = issue(ctx);
    const updated = await ctx.audit.update("invitation", invitation, {
      language: lang,
      ...link,
    });
    deliver(ctx, token, invitation.email, lang);
    return publicInvitation(updated, person, ctx.actor, ctx.now);
  },
});

const withdraw = defineOp({
  name: "invite.withdraw",
  mcp: "code-only",
  summary:
    "Owner only. Withdraw an open invitation: its link stops working and the address may no longer sign in (unless the server's allow list names it). Preview with dryRun.",
  kind: "destructive",
  positional: ["email"],
  input: z.strictObject({ email, dryRun }),
  async handler(ctx, input) {
    owner(ctx);
    const { invitation, person } = await openInvitation(ctx, input.email);
    const plan = new Deletion(ctx, invitation.id, input.dryRun);
    plan.remove("invitation", [invitation], ({ email }) => email);
    if (invitation.createdActor) {
      const history = await actorHistory(ctx, person.id, new Set());
      if (history.some(({ refs }) => refs.length))
        plan.add("kept", "invited person", [person.handle]);
      else plan.remove("actor", [person], ({ handle }) => handle);
    }
    // Members and agents read this summary; the address stays with the owner.
    return plan.finish("Withdrew an invitation.", {
      entity: "invitation",
      id: invitation.id,
    });
  },
});

export const invitationOps = [create, list, resend, withdraw] as const;

/** Whether an invitation allows this address to sign in. */
export async function invited(db: Db, address: string) {
  return !!(await db.query.invitation.findFirst({
    columns: { id: true },
    where: eq(s.invitation.email, address.toLowerCase()),
  }));
}

/**
 * Uses an invitation link once. `expired` still names the address, so the
 * sign-in page can offer the normal way in for it.
 */
export async function redeemInvitation(
  db: Db,
  token: string,
): Promise<
  | { status: "ok"; email: string; name: string }
  | { status: "expired"; email: string }
  | { status: "invalid" }
> {
  if (!/^[A-Za-z0-9_-]{43}$/.test(token)) return { status: "invalid" };
  const tokenHash = hash(token);
  const [used] = await db
    .update(s.invitation)
    .set({ tokenHash: null })
    .where(
      and(
        eq(s.invitation.tokenHash, tokenHash),
        sql`${s.invitation.expiresAt} > now()`,
      ),
    )
    .returning({ email: s.invitation.email, actorId: s.invitation.actorId });
  if (used) {
    const person = await db.query.actor.findFirst({
      where: eq(s.actor.id, used.actorId),
    });
    return { status: "ok", email: used.email, name: person?.name ?? "" };
  }
  const expired = await db.query.invitation.findFirst({
    columns: { email: true },
    where: eq(s.invitation.tokenHash, tokenHash),
  });
  return expired
    ? { status: "expired", email: expired.email }
    : { status: "invalid" };
}

/** Reads an invitation link without using it, for the welcome page. */
export async function peekInvitation(db: Db, token: string) {
  if (!/^[A-Za-z0-9_-]{43}$/.test(token)) return null;
  const [row] = await db
    .select({
      email: s.invitation.email,
      language: s.invitation.language,
      expiresAt: s.invitation.expiresAt,
      inviter: s.actor.name,
    })
    .from(s.invitation)
    .innerJoin(s.actor, eq(s.actor.id, s.invitation.invitedBy))
    .where(eq(s.invitation.tokenHash, hash(token)));
  return row
    ? { ...row, expired: new Date(row.expiresAt) <= new Date() }
    : null;
}
