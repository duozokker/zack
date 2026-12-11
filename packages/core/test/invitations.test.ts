import { eq, sql } from "drizzle-orm";
import { afterAll, beforeAll, expect, it } from "vitest";
import { createTestDb } from "../src/db/testing.ts";
import {
  type Actor,
  callOp,
  type InvitationMail,
  invited,
  type OpInput,
  type OpName,
  peekInvitation,
  provisionActor,
  recipientLanguage,
  redeemInvitation,
  schema as s,
} from "../src/index.ts";

let database: Awaited<ReturnType<typeof createTestDb>>;
let owner: Actor;
let member: Actor;
let agent: Actor;
/** Every invitation the fake mailer was asked to send, newest last. */
const sent: InvitationMail[] = [];
let failMail = false;
/** Runs inside the provider call, e.g. to look at the database meanwhile. */
let whileSending: ((mail: InvitationMail) => Promise<void>) | undefined;
const mailer = {
  async invitation(mail: InvitationMail) {
    await whileSending?.(mail);
    if (failMail) throw new Error("provider down");
    sent.push(mail);
  },
};
const now = new Date("2026-12-10T09:00:00Z");
/** Work an operation left to run after its commit, such as sending mail. */
const jobs: Promise<void>[] = [];
const ctx = (actor = owner) => ({
  db: database.db,
  actor,
  now,
  via: "api" as const,
  mailer,
  background: (job: Promise<void>) => void jobs.push(job),
});
async function op<N extends OpName>(name: N, input: OpInput<N>, actor = owner) {
  try {
    return await callOp(ctx(actor), name, input);
  } finally {
    await Promise.all(jobs.splice(0));
  }
}
const lastToken = () => sent.at(-1)?.token ?? "";

beforeAll(async () => {
  database = await createTestDb();
  await database.db
    .insert(s.workspaceSettings)
    .values({ defaultLanguage: "de" });
  [owner, member] = await database.db
    .insert(s.actor)
    .values([
      {
        kind: "human",
        role: "owner",
        name: "Owner",
        handle: "owner",
        createdAt: "2026-11-01T00:00:00Z",
      },
      { kind: "human", role: "member", name: "Member", handle: "member" },
    ])
    .returning();
  [agent] = await database.db
    .insert(s.actor)
    .values({ kind: "agent", name: "Bot", handle: "bot", ownerId: owner.id })
    .returning();
}, 30_000);
afterAll(async () => database.close());

it("lets only a human owner invite, list, resend and withdraw", async () => {
  for (const actor of [member, agent]) {
    await expect(
      op("invite.create", { email: "nope@example.test" }, actor),
    ).rejects.toMatchObject({ code: "forbidden" });
    await expect(op("invite.list", {}, actor)).rejects.toMatchObject({
      code: "forbidden",
    });
  }
  expect(await invited(database.db, "nope@example.test")).toBe(false);
  expect(sent).toHaveLength(0);
});

it("invites an address, mails it once and allows it to sign in", async () => {
  const invitation = await op("invite.create", {
    email: " New.Person@Example.test ",
    name: "New Person",
  });
  expect(invitation).toMatchObject({
    email: "new.person@example.test",
    name: "New Person",
    handle: "new-person",
    // The migration preserved this workspace’s German default.
    language: "de",
    invitedBy: "owner",
    expired: false,
  });
  expect(new Date(invitation.expiresAt).getTime() - now.getTime()).toBe(
    7 * 86_400_000,
  );
  expect(sent.at(-1)).toMatchObject({
    to: "new.person@example.test",
    language: "de",
    inviter: "Owner",
  });
  expect(await invited(database.db, "NEW.PERSON@example.test")).toBe(true);
  // Only a hash is stored.
  const [row] = await database.db
    .select()
    .from(s.invitation)
    .where(eq(s.invitation.email, "new.person@example.test"));
  expect(row.tokenHash).not.toContain(lastToken());
  expect((await op("invite.list", {})).invitations).toMatchObject([
    { email: "new.person@example.test" },
  ]);
  await expect(
    op("invite.create", { email: "new.person@example.test" }),
  ).rejects.toMatchObject({ code: "conflict" });
});

it("sends in the language the owner chose", async () => {
  await op("invite.create", { email: "english@example.test", language: "en" });
  expect(sent.at(-1)).toMatchObject({ language: "en" });
  await op("invite.resend", { email: "english@example.test" });
  expect(sent.at(-1)).toMatchObject({ language: "en" });
});

it("uses the link once, and a resend ends the previous link", async () => {
  await op("invite.create", { email: "once@example.test" });
  const first = lastToken();
  expect(await peekInvitation(database.db, first)).toMatchObject({
    email: "once@example.test",
    inviter: "Owner",
    expired: false,
  });
  // Reading the page (a scanner's GET) changes nothing.
  expect(await peekInvitation(database.db, first)).not.toBeNull();
  await op("invite.resend", { email: "once@example.test" });
  const second = lastToken();
  expect(second).not.toBe(first);
  expect(await redeemInvitation(database.db, first)).toEqual({
    status: "invalid",
  });
  expect(await redeemInvitation(database.db, second)).toEqual({
    status: "ok",
    email: "once@example.test",
    name: "once",
  });
  expect(await redeemInvitation(database.db, second)).toEqual({
    status: "invalid",
  });
  // The address stays allowed after the link is used.
  expect(await invited(database.db, "once@example.test")).toBe(true);
  expect(await redeemInvitation(database.db, "not a token")).toEqual({
    status: "invalid",
  });
});

it("expires the link after seven days but keeps the address allowed", async () => {
  await op("invite.create", { email: "late@example.test" });
  const token = lastToken();
  await database.db
    .update(s.invitation)
    .set({ expiresAt: sql`now() - interval '1 minute'` })
    .where(eq(s.invitation.email, "late@example.test"));
  expect(await peekInvitation(database.db, token)).toMatchObject({
    expired: true,
  });
  expect(await redeemInvitation(database.db, token)).toEqual({
    status: "expired",
    email: "late@example.test",
  });
  expect(await invited(database.db, "late@example.test")).toBe(true);
});

it("withdraws an invitation: the link and the address stop working", async () => {
  await op("invite.create", { email: "gone@example.test" });
  const token = lastToken();
  const preview = await op("invite.withdraw", {
    email: "gone@example.test",
    dryRun: true,
  });
  expect(preview).toMatchObject({
    dryRun: true,
    deleted: [
      { kind: "invitation", count: 1 },
      { kind: "actor", count: 1 },
    ],
  });
  expect(await invited(database.db, "gone@example.test")).toBe(true);
  const result = await op("invite.withdraw", { email: "gone@example.test" });
  expect(result.eventId).toEqual(expect.any(String));
  expect(await invited(database.db, "gone@example.test")).toBe(false);
  expect(await redeemInvitation(database.db, token)).toEqual({
    status: "invalid",
  });
  expect(
    await database.db.query.actor.findFirst({
      where: eq(s.actor.inviteEmail, "gone@example.test"),
    }),
  ).toBeUndefined();
  // Undo brings the invitation back, but never the mailed link.
  await op("history.revert", { id: result.eventId ?? "" });
  expect(await invited(database.db, "gone@example.test")).toBe(true);
  expect(await redeemInvitation(database.db, token)).toEqual({
    status: "invalid",
  });
  await expect(
    op("history.revert", { id: result.eventId ?? "" }, agent),
  ).rejects.toMatchObject({ code: "forbidden" });
});

it("reuses a person who was added without a login, and keeps them on withdraw", async () => {
  const [waiting] = await database.db
    .insert(s.actor)
    .values({
      kind: "human",
      name: "Waiting",
      handle: "waiting",
      inviteEmail: "waiting@example.test",
    })
    .returning();
  const invitation = await op("invite.create", {
    email: "waiting@example.test",
  });
  expect(invitation.handle).toBe("waiting");
  const result = await op("invite.withdraw", { email: "waiting@example.test" });
  expect(result.deleted).toEqual([
    { kind: "invitation", count: 1, examples: ["waiting@example.test"] },
  ]);
  expect(
    await database.db.query.actor.findFirst({
      where: eq(s.actor.id, waiting.id),
    }),
  ).toMatchObject({ removedAt: null });
});

it("sends the mail after the invitation is saved, without holding the write lock", async () => {
  const seen: unknown[] = [];
  const blocked = () =>
    new Promise((done) => setTimeout(done, 2_000, "blocked"));
  whileSending = async (mail) => {
    // The invitation is visible, and another write gets through while the
    // provider takes its time.
    seen.push(await Promise.race([invited(database.db, mail.to), blocked()]));
    const write = callOp(
      { db: database.db, actor: member, now, via: "api" },
      "task.create",
      { title: "Meanwhile" },
    ).then(() => "written");
    seen.push(await Promise.race([write, blocked()]));
  };
  const invitation = await op("invite.create", {
    email: "slow@example.test",
  }).finally(() => {
    whileSending = undefined;
  });
  expect(seen).toEqual([true, "written"]);
  expect(invitation).toMatchObject({ delivery: "sending" });
  expect(sent.at(-1)).toMatchObject({
    to: "slow@example.test",
    idempotencyKey: expect.stringMatching(/^invitation\/[0-9a-f]{32}$/),
  });
  const { invitations } = await op("invite.list", {});
  expect(
    invitations.find(({ email }) => email === "slow@example.test"),
  ).toMatchObject({
    delivery: "sent",
  });
});

it("keeps an invitation whose mail failed and shows it, until a resend gets through", async () => {
  failMail = true;
  try {
    await op("invite.create", { email: "unsent@example.test" });
  } finally {
    failMail = false;
  }
  const delivery = async () =>
    (await op("invite.list", {})).invitations.find(
      ({ email }) => email === "unsent@example.test",
    )?.delivery;
  expect(await delivery()).toBe("failed");
  await op("invite.resend", { email: "unsent@example.test" });
  expect(await delivery()).toBe("sent");
  expect(sent.at(-1)).toMatchObject({ to: "unsent@example.test" });
});

it("leaves the open list on sign-in and ends access with person.remove", async () => {
  await op("invite.create", { email: "joins@example.test" });
  const [user] = await database.db
    .insert(s.user)
    .values({
      id: "joins-user",
      email: "joins@example.test",
      name: "joins",
      emailVerified: true,
    })
    .returning();
  const person = await provisionActor(database.db, user);
  expect(person.handle).toBe("joins");
  const open = (await op("invite.list", {})).invitations.map((i) => i.email);
  expect(open).not.toContain("joins@example.test");
  await expect(
    op("invite.withdraw", { email: "joins@example.test" }),
  ).rejects.toMatchObject({ code: "conflict" });
  await expect(
    op("invite.create", { email: "joins@example.test" }),
  ).rejects.toMatchObject({ code: "conflict" });
  const removal = await op("person.remove", { handle: "joins" });
  expect(removal.deleted).toEqual(
    expect.arrayContaining([
      { kind: "invitation", count: 1, examples: ["joins@example.test"] },
    ]),
  );
  expect(await invited(database.db, "joins@example.test")).toBe(false);
  await expect(
    op("invite.create", { email: "joins@example.test" }),
  ).rejects.toMatchObject({ code: "conflict" });
});

it("removes a person who never signed in together with their invitation", async () => {
  const { handle } = await op("invite.create", {
    email: "pending@example.test",
  });
  const removal = await op("person.remove", { handle });
  expect(removal.deleted).toEqual(
    expect.arrayContaining([
      { kind: "invitation", count: 1, examples: ["pending@example.test"] },
      { kind: "actor", count: 1, examples: [handle] },
    ]),
  );
  expect(await invited(database.db, "pending@example.test")).toBe(false);
});

it("uses the workspace default and falls back to English", async () => {
  expect(await recipientLanguage(database.db)).toBe("de");
  const fresh = await createTestDb();
  try {
    await fresh.db.insert(s.actor).values({
      kind: "human",
      role: "owner",
      name: "New",
      handle: "new",
      createdAt: "2026-12-20T00:00:00Z",
    });
    expect(await recipientLanguage(fresh.db)).toBe("en");
  } finally {
    await fresh.close();
  }
  // A second database migrates from scratch, which takes long under load.
}, 30_000);

it("keeps the invited address out of the history members and agents read", async () => {
  await op("invite.create", { email: "quiet@example.test", name: "Quiet" });
  await op("invite.resend", { email: "quiet@example.test" });
  await op("invite.withdraw", { email: "quiet@example.test" });
  // The owner's own agents read what the owner reads; a member's do not.
  const [helper] = await database.db
    .insert(s.actor)
    .values({
      kind: "agent",
      name: "Helper",
      handle: "helper",
      ownerId: member.id,
    })
    .returning();
  for (const actor of [member, helper]) {
    const history = await op("history.list", { limit: 100 }, actor);
    expect(JSON.stringify(history)).not.toContain("quiet@example.test");
  }
});
