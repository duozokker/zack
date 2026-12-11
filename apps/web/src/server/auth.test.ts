import { createHash } from "node:crypto";
import { callOp, EventBus, type InvitationMail, schema as s } from "@zack/core";
import { createTestDb } from "@zack/core/testing";
import { eq, sql } from "drizzle-orm";
import { afterAll, beforeAll, beforeEach, expect, it, vi } from "vitest";

/** Mails the server would have sent, newest last. */
const mails: { to: string; code: string; url?: string }[] = [];
const runtime = vi.hoisted(() => ({}) as { db?: unknown; bus?: unknown });

/** Runs once, right before the next sign-in creates the person (a race). */
const race = vi.hoisted(
  () => ({}) as { beforeProvision?: () => Promise<unknown> },
);

vi.mock("./runtime.server", () => ({ getRuntime: async () => runtime }));
vi.mock("@zack/core", async (importOriginal) => {
  const core = await importOriginal<typeof import("@zack/core")>();
  return {
    ...core,
    provisionActor: async (...args: Parameters<typeof core.provisionActor>) => {
      const step = race.beforeProvision;
      race.beforeProvision = undefined;
      await step?.();
      return core.provisionActor(...args);
    },
  };
});
vi.mock("./mail.server", () => ({
  MailError: class extends Error {},
  sendSignIn: async (_db: unknown, mail: (typeof mails)[number]) => {
    mails.push(mail);
  },
}));
// Outside a TanStack Start request there is no response to put cookies on.
vi.mock("better-auth/tanstack-start", () => ({
  tanstackStartCookies: () => ({ id: "tanstack-start-cookies" }),
}));
/** Headers the server set on the current page response. */
const pageHeaders = vi.hoisted(() => [] as Headers[]);
vi.mock("@tanstack/react-start/server", () => ({
  setResponseHeaders: (headers: Headers) => void pageHeaders.push(headers),
}));

const origin = "http://localhost:4310";
let database: Awaited<ReturnType<typeof createTestDb>>;
let auth: typeof import("./auth.server");
let ip = 0;

beforeAll(async () => {
  vi.stubEnv("BETTER_AUTH_URL", origin);
  vi.stubEnv("BETTER_AUTH_SECRET", "test-secret-test-secret-test-secret");
  vi.stubEnv("ZACK_ALLOWED_EMAILS", "allowed@example.test");
  vi.stubEnv("ZACK_ALLOWED_DOMAINS", "");
  vi.stubEnv("ZACK_DEV_OTP", "");
  database = await createTestDb();
  runtime.db = database.db;
  runtime.bus = new EventBus();
  auth = await import("./auth.server");
}, 30_000);
afterAll(async () => {
  vi.unstubAllEnvs();
  await database.close();
});
beforeEach(() => {
  mails.length = 0;
  vi.useRealTimers();
});

/** Sends a request through Better Auth's handler, as /api/auth/* does. */
async function api(path: string, body?: unknown, cookie = "") {
  return (await auth.getAuth()).handler(
    new Request(`${origin}/api/auth${path}`, {
      method: body ? "POST" : "GET",
      headers: {
        "content-type": "application/json",
        origin,
        "x-forwarded-for": `10.0.0.${++ip % 250}`,
        ...(cookie ? { cookie } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
    }),
  );
}
const cookies = (response: Response) =>
  response.headers
    .getSetCookie()
    .map((line) => line.split(";")[0])
    .filter((pair) => !pair.endsWith("="))
    .join("; ");
const session = (response: Response | null | undefined) =>
  !!response &&
  response.headers
    .getSetCookie()
    .some((line) => /session_token=[^;]+/.test(line));

/** Asks for a sign-in mail in a browser; returns the browser's cookies and the mail. */
async function askForLink(
  email = "allowed@example.test",
  callbackURL = "/team",
) {
  const response = await api("/sign-in/magic-link", { email, callbackURL });
  expect(response.status).toBe(200);
  const mail = mails.at(-1);
  if (!mail?.url) throw new Error("No link was mailed.");
  return { browser: cookies(response), mail, url: mail.url };
}
const tokenOf = (url: string) => new URL(url).searchParams.get("token") ?? "";
/** What a mail scanner or a link preview does: fetch the mailed address. */
const fetchLink = (url: string, cookie = "") =>
  auth.linkSignIn(new Request(url, { headers: cookie ? { cookie } : {} }));
/** The landing page's button: a POST of the token back to the page. */
const click = (url: string, cookie = "", from: string | null = origin) =>
  auth.linkSignIn(
    new Request(`${origin}/login/link`, {
      method: "POST",
      headers: {
        ...(from ? { origin: from } : {}),
        ...(cookie ? { cookie } : {}),
      },
      body: new URLSearchParams({
        token: tokenOf(url),
        next: new URL(url).searchParams.get("next") ?? "/",
      }),
    }),
  );
const bound = async (url: string, cookie = "") =>
  (
    await auth.linkState(
      new Request(url, { headers: cookie ? { cookie } : {} }),
      tokenOf(url),
    )
  ).bound;

/** The owner's invitations, as the mailer would have sent them. */
const invitations: InvitationMail[] = [];
let owner: typeof s.actor.$inferSelect | undefined;
async function asOwner() {
  owner ??= (
    await database.db
      .insert(s.actor)
      .values({ kind: "human", role: "owner", name: "Owner", handle: "owner" })
      .returning()
  )[0];
  return {
    db: database.db,
    actor: owner,
    now: new Date(),
    via: "api" as const,
    mailer: {
      invitation: async (mail: InvitationMail) => void invitations.push(mail),
    },
    background: (job: Promise<void>) => void jobs.push(job),
  };
}
/** The invitation mails, which go out after the commit. */
const jobs: Promise<void>[] = [];
/** Invites an address and returns the mailed link's token. */
async function invite(email: string) {
  await callOp(await asOwner(), "invite.create", { email });
  await Promise.all(jobs.splice(0));
  return invitations.at(-1)?.token ?? "";
}
const withdraw = async (email: string) =>
  callOp(await asOwner(), "invite.withdraw", { email });
/** The welcome page's button. */
const welcome = (token: string, from: string | null = origin) =>
  auth.invitationSignIn(
    new Request(`${origin}/willkommen`, {
      method: "POST",
      headers: from ? { origin: from } : {},
      body: new URLSearchParams({ token }),
    }),
  );
/** Asks for a code the way the desktop app does and returns it. */
async function askForCode(email: string) {
  const sent = await api("/email-otp/send-verification-otp", {
    email,
    type: "sign-in",
  });
  expect(sent.status).toBe(200);
  return mails.findLast((mail) => mail.to === email)?.code ?? "";
}
const personOf = async (email: string) => {
  const user = await database.db.query.user.findFirst({
    where: eq(s.user.email, email),
  });
  return user
    ? database.db.query.actor.findFirst({ where: eq(s.actor.userId, user.id) })
    : undefined;
};

it("mails one link and the code, and the page's button signs in once, in the asking browser", async () => {
  const { browser, mail, url } = await askForLink();
  expect(mail).toMatchObject({ to: "allowed@example.test" });
  expect(mail.code).toMatch(/^\d{6}$/);
  expect(url).toMatch(
    /^http:\/\/localhost:4310\/login\/link\?token=[^&]+&next=%2Fteam$/,
  );
  expect(browser).toMatch(/zack-link=/);
  expect(await bound(url, browser)).toBe(true);

  const signedIn = await click(url, browser);
  expect(signedIn?.status).toBe(303);
  expect(signedIn?.headers.get("location")).toBe(`${origin}/team`);
  expect(signedIn?.headers.get("referrer-policy")).toBe("same-origin");
  expect(session(signedIn)).toBe(true);

  const again = await click(url, browser);
  expect(again?.headers.get("location")).toMatch(/\/login\?link=abgelaufen/);
  expect(session(again)).toBe(false);
});

it("uses nothing when the link is only fetched, even in the asking browser", async () => {
  const { browser, url } = await askForLink();
  // A preview in the same browser sends its cookies, but it does not click.
  expect(await fetchLink(url, browser)).toBeNull();
  expect(await fetchLink(url)).toBeNull();
  const signedIn = await click(url, browser);
  expect(session(signedIn)).toBe(true);
});

it("leaves a forwarded link useless in any other browser", async () => {
  const { browser, url } = await askForLink();
  const token = tokenOf(url);
  // Whatever can be computed from the mail alone does not count.
  const derived = `zack-link=${createHash("sha256").update(`zack-link:${token}`).digest("base64url")}`;
  for (const cookie of ["", "zack-link=forged", derived]) {
    expect(await bound(url, cookie)).toBe(false);
    const attempt =
      (await fetchLink(url, cookie)) ?? (await click(url, cookie));
    expect(session(attempt)).toBe(false);
  }
  // Better Auth's own verify endpoint is closed to HTTP.
  const direct = await api(
    `/magic-link/verify?token=${encodeURIComponent(token)}&callbackURL=/`,
  );
  expect(direct.status).toBe(404);
  expect(session(direct)).toBe(false);
  // The person's own click still works afterwards.
  const signedIn = await click(url, browser);
  expect(session(signedIn)).toBe(true);
});

it("lets the browser name the page's origin on the button's post", async () => {
  // Under no-referrer a browser sends `Origin: null` with a form POST, and
  // the origin check would refuse the person's own click.
  const { browser, url } = await askForLink();
  pageHeaders.length = 0;
  expect(await bound(url, browser)).toBe(true);
  expect(pageHeaders.at(-1)?.get("referrer-policy")).toBe("same-origin");
  expect((await click(url, browser, "null"))?.status).toBe(403);
});

it("takes the click only from the page's own origin", async () => {
  const { browser, url } = await askForLink();
  for (const from of ["https://elsewhere.example", null]) {
    const refused = await click(url, browser, from);
    expect(refused?.status).toBe(403);
  }
  const signedIn = await click(url, browser);
  expect(session(signedIn)).toBe(true);
});

it("binds the browser to the newest link only", async () => {
  const first = await askForLink();
  const second = await askForLink();
  const old = await click(first.url, second.browser);
  expect(session(old)).toBe(false);
  const signedIn = await click(second.url, second.browser);
  expect(session(signedIn)).toBe(true);
});

it("expires the link after five minutes", async () => {
  const { browser, url } = await askForLink();
  vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 6 * 60_000 });
  expect(await bound(url, browser)).toBe(false);
  const late = await click(url, browser);
  expect(late?.headers.get("location")).toMatch(/\/login\?link=abgelaufen/);
  expect(session(late)).toBe(false);
});

it("keeps only same-site destinations", async () => {
  const response = await api("/sign-in/magic-link", {
    email: "allowed@example.test",
    callbackURL: "https://elsewhere.example/steal",
  });
  expect(response.status).toBe(200);
  expect(mails.at(-1)?.url).not.toContain("elsewhere");
  expect(mails.at(-1)?.url).not.toContain("next=");
  expect(auth.safeNext("//elsewhere.example")).toBe("/");
  expect(auth.safeNext("/\\elsewhere.example")).toBe("/");
  expect(auth.safeNext("/zeit?woche=2")).toBe("/zeit?woche=2");
});

it("still signs in with the code from the same mail", async () => {
  const { mail } = await askForLink();
  const response = await api("/sign-in/email-otp", {
    email: "allowed@example.test",
    otp: mail.code,
  });
  expect(response.status).toBe(200);
  expect(session(response)).toBe(true);
});

it("leaves the desktop app's code sign-in as it was", async () => {
  const sent = await api("/email-otp/send-verification-otp", {
    email: "allowed@example.test",
    type: "sign-in",
  });
  expect(sent.status).toBe(200);
  const mail = mails.at(-1);
  expect(mail?.url).toBeUndefined();
  const response = await api("/sign-in/email-otp", {
    email: "allowed@example.test",
    otp: mail?.code,
  });
  expect(session(response)).toBe(true);
});

it("answers a refused address exactly like an allowed one, and mails it nothing", async () => {
  /** Everything a caller can observe, with the random values masked. */
  async function observe(email: string) {
    const link = await api("/sign-in/magic-link", {
      email,
      callbackURL: "/team",
    });
    const code = await api("/email-otp/send-verification-otp", {
      email,
      type: "sign-in",
    });
    const guess = await api("/sign-in/email-otp", { email, otp: "000000" });
    return [link, code, guess].map(async (response) => ({
      status: response.status,
      body: await response.text(),
      cookies: response.headers
        .getSetCookie()
        .map((line) => line.replace(/=[^;]*/, "=*")),
    }));
  }
  const allowed = await Promise.all(await observe("allowed@example.test"));
  mails.length = 0;
  const stranger = await Promise.all(await observe("stranger@example.test"));
  expect(stranger).toEqual(allowed);
  expect(mails).toHaveLength(0);
  // Even a correct code, which a refused address never receives, opens nothing.
  const otp = await (await auth.getAuth()).api.createVerificationOTP({
    body: { email: "stranger@example.test", type: "sign-in" },
  });
  const forced = await api("/sign-in/email-otp", {
    email: "stranger@example.test",
    otp,
  });
  expect(session(forced)).toBe(false);
  expect(await personOf("stranger@example.test")).toBeUndefined();
});

it("lets an invited address in, once through the link and then as usual, until withdrawn", async () => {
  const token = await invite("guest@example.test");
  // Only the welcome page's own form: another site, or a post that does not
  // say where it comes from, uses nothing.
  for (const from of ["https://elsewhere.example", null]) {
    const refused = await welcome(token, from);
    expect(refused.status).toBe(403);
    expect(session(refused)).toBe(false);
  }
  const signedIn = await welcome(token);
  expect(signedIn.status).toBe(303);
  expect(signedIn.headers.get("location")).toBe(`${origin}/`);
  expect(session(signedIn)).toBe(true);
  const user = await database.db.query.user.findFirst({
    where: eq(s.user.email, "guest@example.test"),
  });
  const person = await database.db.query.actor.findFirst({
    where: eq(s.actor.userId, user?.id ?? ""),
  });
  // The invited person is the one who signed in.
  const invitation = await database.db.query.invitation.findFirst({
    where: eq(s.invitation.email, "guest@example.test"),
  });
  expect(person?.id).toBe(invitation?.actorId);
  const used = await welcome(token);
  expect(used.headers.get("location")).toBe("/login?einladung=ungueltig");
  expect(session(used)).toBe(false);
  // The address keeps signing in the normal way.
  expect(
    (await api("/sign-in/magic-link", { email: "guest@example.test" })).status,
  ).toBe(200);

  const late = await invite("late@example.test");
  await database.db
    .update(s.invitation)
    .set({ expiresAt: sql`now() - interval '1 second'` })
    .where(eq(s.invitation.email, "late@example.test"));
  const expired = await welcome(late);
  expect(expired.headers.get("location")).toBe(
    "/login?einladung=abgelaufen&email=late%40example.test",
  );
  expect(session(expired)).toBe(false);
  expect(
    (await api("/sign-in/magic-link", { email: "late@example.test" })).status,
  ).toBe(200);

  await withdraw("late@example.test");
  mails.length = 0;
  expect(
    (await api("/sign-in/magic-link", { email: "late@example.test" })).status,
  ).toBe(200);
  expect(mails).toHaveLength(0);
});

it("admits nobody whose invitation is withdrawn while the sign-in is under way", async () => {
  await invite("racer@example.test");
  const otp = await askForCode("racer@example.test");
  // The owner withdraws after the address was checked, before the person
  // is created.
  race.beforeProvision = () => withdraw("racer@example.test");
  const response = await api("/sign-in/email-otp", {
    email: "racer@example.test",
    otp,
  });
  expect(race.beforeProvision).toBeUndefined();
  expect(session(response)).toBe(false);
  expect(await personOf("racer@example.test")).toBeUndefined();
});

it("retires the invitation link once the person signs in with the code", async () => {
  const token = await invite("coder@example.test");
  const otp = await askForCode("coder@example.test");
  const signedIn = await api("/sign-in/email-otp", {
    email: "coder@example.test",
    otp,
  });
  expect(session(signedIn)).toBe(true);
  // The mail's link would otherwise sign in for another week, and the owner
  // no longer sees an open invitation to withdraw.
  const reused = await welcome(token);
  expect(reused.headers.get("location")).toBe("/login?einladung=ungueltig");
  expect(session(reused)).toBe(false);
});

it("keeps the welcome page's lookup out of caches and referrers", async () => {
  const token = await invite("lookup@example.test");
  pageHeaders.length = 0;
  // The page's own server function, callable on its own.
  expect(await auth.welcomeInvitation(token)).toMatchObject({
    email: "lookup@example.test",
    expired: false,
  });
  expect(pageHeaders.at(-1)?.get("cache-control")).toBe("no-store");
  expect(pageHeaders.at(-1)?.get("referrer-policy")).toBe("same-origin");
});
