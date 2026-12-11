import { AsyncLocalStorage } from "node:async_hooks";
import {
  createHash,
  randomBytes,
  randomUUID,
  timingSafeEqual,
} from "node:crypto";
import { cimd } from "@better-auth/cimd";
import { fetchClientMetadataResource } from "@better-auth/cimd/node";
import { mcp } from "@better-auth/mcp";
import {
  oauthDeviceAuthorization,
  verifyOAuthQueryParams,
} from "@better-auth/oauth-provider";
import { setResponseHeaders } from "@tanstack/react-start/server";
import {
  Audit,
  actorForUser,
  type Db,
  grantDigest,
  invited,
  type LiveEvent,
  loginRemoved,
  mintAppSession,
  OpError,
  peekInvitation,
  provisionActor,
  redeemInvitation,
  reopenInstallationHandoffs,
  schema,
  startJobs,
  writeTransaction,
} from "@zack/core";
import { accessLevels, levelScope } from "@zack/core/access";
import { APIError, betterAuth } from "better-auth";
import { drizzleAdapter } from "better-auth/adapters/drizzle";
import { createAuthMiddleware } from "better-auth/api";
import { jwt } from "better-auth/plugins";
import { emailOTP } from "better-auth/plugins/email-otp";
import { magicLink } from "better-auth/plugins/magic-link";
import { tanstackStartCookies } from "better-auth/tanstack-start";
import {
  and,
  desc,
  eq,
  gt,
  isNotNull,
  isNull,
  like,
  lt,
  lte,
  or,
  sql,
} from "drizzle-orm";
import { dropClientGrants } from "./grants.server";
import { MailError, sendSignIn } from "./mail.server";
import { getRuntime } from "./runtime.server";

const allowed = (env: string | undefined) =>
  new Set(
    (env ?? "")
      .toLowerCase()
      .split(/[\s,]+/)
      .filter(Boolean),
  );
/**
 * Who may sign in: the server's allow list or an owner's invitation
 * (invite.create), and never a person who was removed.
 */
async function admitted(db: Db, email: string) {
  const address = email.toLowerCase();
  const domain = address.split("@").at(-1) ?? "";
  return (
    (allowed(process.env.ZACK_ALLOWED_EMAILS).has(address) ||
      allowed(process.env.ZACK_ALLOWED_DOMAINS).has(domain) ||
      (await invited(db, address))) &&
    !(await loginRemoved(db, address))
  );
}
/** Zack's scopes, lowest first, plus refresh tokens. */
export const zackScopes = accessLevels.map((level) => levelScope[level]);
const scopes = [...zackScopes, "offline_access"];

/** The one protected resource: tokens are audience-bound to `<origin>/mcp`. */
export const mcpResource = (baseURL: string) =>
  `${baseURL.replace(/\/+$/, "")}/mcp`;

function requestIp(headers: Headers | undefined) {
  const forwarded = headers?.get("x-forwarded-for")?.split(",")[0]?.trim();
  return forwarded || headers?.get("x-real-ip") || null;
}

const refused = () =>
  new APIError("FORBIDDEN", {
    code: "ZACK_LOGIN_NOT_ALLOWED",
    // Clients word it by the code (apps/web/src/lib/errors.ts, the desktop by status).
    // i18n-ignore: stable agent or HTTP protocol text
    message: "This email address is not allowed.",
  });
/** provisionActor's refusal, as Better Auth reports it. */
const refuse = (error: unknown): never => {
  throw error instanceof OpError && error.code === "forbidden"
    ? refused()
    : error;
};

/** Link sign-in lives five minutes, like the code beside it. */
const linkSeconds = 300;
const secureCookies = () =>
  (process.env.BETTER_AUTH_URL ?? "").startsWith("https:");
/**
 * The browser that asks for a sign-in link gets a random secret in a cookie;
 * the server keeps only its hash, next to the link's token. Nothing in the
 * mail reveals the secret, so a forwarded link or a mail scanner signs in
 * nobody, and only that browser's click on the landing page uses the link.
 */
export const linkCookie = () =>
  secureCookies() ? "__Host-zack-link" : "zack-link";
const digest = (value: string) =>
  createHash("sha256").update(value).digest("base64url");
/** Where the hash of the browser secret lives, beside Better Auth's own rows. */
const linkKey = (token: string) => `zack-link:${digest(token)}`;
/** Only same-site paths: an open redirect would hand the session elsewhere. */
export const safeNext = (next: string | null | undefined) =>
  next?.startsWith("/") && !next.startsWith("//") && !next.includes("\\")
    ? next
    : "/";
/** Mailed links never carry an agent's request: the server keeps it. */
const plainNext = (next: string | null | undefined) => {
  const path = safeNext(next);
  return /^\/(verbinden|api)\b/.test(path) ? "/" : path;
};
/**
 * An agent's request that waits on a sign-in, kept with the challenge and
 * not in the mail or the browser (see resumeAfterSignIn). The device request
 * is held for the address that asked, so nobody else who sees its link can
 * claim it meanwhile.
 */
const resumeKey = (email: string) => `zack-resume:${email.toLowerCase()}`;
const holdKey = (userCode: string) => `zack-hold:${userCode}`;
const userCodeOf = (code: string | null) =>
  (code ?? "").replace(/[^a-zA-Z0-9]/g, "").toUpperCase();

/** The pending request `/verbinden?…` names, verified, or null. */
async function agentRequest(db: Db, secret: string, path: string | null) {
  if (!path?.startsWith("/verbinden?")) return null;
  const query = path.slice("/verbinden?".length);
  const params = new URLSearchParams(query);
  if (params.has("sig"))
    return (await verifyOAuthQueryParams(query, secret))
      ? { path, expiresAt: new Date(Number(params.get("exp")) * 1000) }
      : null;
  const userCode = userCodeOf(params.get("user_code"));
  const [device] = userCode
    ? await db
        .select({ expiresAt: schema.deviceCode.expiresAt })
        .from(schema.deviceCode)
        .where(
          and(
            eq(schema.deviceCode.userCode, userCode),
            eq(schema.deviceCode.status, "pending"),
            isNull(schema.deviceCode.userId),
            gt(schema.deviceCode.expiresAt, new Date()),
          ),
        )
    : [];
  return device
    ? {
        path: `/verbinden?user_code=${userCode}`,
        expiresAt: device.expiresAt,
        userCode,
      }
    : null;
}

/** Keeps the request for whoever completes this address's challenge. */
async function rememberRequest(
  db: Db,
  email: string,
  request: NonNullable<Awaited<ReturnType<typeof agentRequest>>>,
) {
  const address = email.toLowerCase();
  const now = new Date();
  await writeTransaction(db, async (tx) => {
    await tx
      .delete(schema.verification)
      .where(
        or(
          eq(schema.verification.identifier, resumeKey(address)),
          and(
            or(
              like(schema.verification.identifier, "zack-resume:%"),
              like(schema.verification.identifier, "zack-hold:%"),
            ),
            lt(schema.verification.expiresAt, now),
          ),
        ),
      );
    if (request.userCode) {
      const [held] = await tx
        .select({ value: schema.verification.value })
        .from(schema.verification)
        .where(eq(schema.verification.identifier, holdKey(request.userCode)));
      // Whoever asked first keeps it.
      if (held && held.value !== address) return;
      if (!held)
        await tx.insert(schema.verification).values({
          id: randomUUID(),
          identifier: holdKey(request.userCode),
          value: address,
          expiresAt: request.expiresAt,
        });
    }
    await tx.insert(schema.verification).values({
      id: randomUUID(),
      identifier: resumeKey(address),
      value: request.path,
      expiresAt: request.expiresAt,
    });
  });
}

/**
 * The header by which the desktop app marks its own email-code sign-in. The
 * value names the device, URL-encoded.
 */
export const appDeviceHeader = "x-zack-app-device";

function appDevice(headers: Headers | undefined) {
  const value = headers?.get(appDeviceHeader);
  if (value == null) return null;
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

/** The address a device request waits for, if a sign-in holds it. */
export async function deviceHolder(db: Db, userCode: string) {
  const [held] = await db
    .select({ value: schema.verification.value })
    .from(schema.verification)
    .where(
      and(
        eq(schema.verification.identifier, holdKey(userCodeOf(userCode))),
        gt(schema.verification.expiresAt, new Date()),
      ),
    );
  return held?.value ?? null;
}

/**
 * After a sign-in by link or code, in any browser: where the agent's request
 * this person asked about continues. A device request is bound to this
 * account here; a browser authorization must still carry a valid signature.
 */
export async function resumeAfterSignIn(
  db: Db,
  user: { id: string; email: string },
) {
  const secret = process.env.BETTER_AUTH_SECRET ?? "";
  const address = user.email.toLowerCase();
  return writeTransaction(db, async (tx) => {
    const [row] = await tx
      .delete(schema.verification)
      .where(eq(schema.verification.identifier, resumeKey(address)))
      .returning({
        path: schema.verification.value,
        expiresAt: schema.verification.expiresAt,
      });
    if (!row || row.expiresAt <= new Date()) return null;
    const query = row.path.slice("/verbinden?".length);
    const params = new URLSearchParams(query);
    if (params.has("sig"))
      return (await verifyOAuthQueryParams(query, secret)) ? row.path : null;
    const userCode = userCodeOf(params.get("user_code"));
    await tx
      .delete(schema.verification)
      .where(
        and(
          eq(schema.verification.identifier, holdKey(userCode)),
          eq(schema.verification.value, address),
        ),
      );
    await tx
      .update(schema.deviceCode)
      .set({ userId: user.id })
      .where(
        and(
          eq(schema.deviceCode.userCode, userCode),
          eq(schema.deviceCode.status, "pending"),
          isNull(schema.deviceCode.userId),
          gt(schema.deviceCode.expiresAt, new Date()),
        ),
      );
    return row.path;
  });
}

/** The code path's continuation, asked by the login page once signed in. */
export async function resumeSignIn(request: Request) {
  const session = await (await getAuth()).api.getSession({
    headers: request.headers,
  });
  if (!session) return null;
  const { db } = await getRuntime();
  return resumeAfterSignIn(db, session.user);
}

/**
 * Tokens minted on the server for an invitation are handed back here instead
 * of being mailed (see signInAs).
 */
const captures = new Map<string, (token: string) => void>();
const tokenTransaction = new AsyncLocalStorage<{
  db: Db;
  replacing: boolean;
  events: LiveEvent[];
  afterCommit: ((db: Db) => Promise<void>)[];
}>();

const deviceReplacement = new AsyncLocalStorage<{ connectionId: string }>();

export async function handleAuth(
  request: Request,
  readDeviceBody: () => Promise<Uint8Array<ArrayBuffer>>,
) {
  const auth = await getAuth();
  const path = new URL(request.url).pathname;
  if (
    path === "/api/auth/device/code" &&
    request.headers.get("x-zack-device-installation") === "1"
  ) {
    const headers = new Headers(request.headers);
    const bearer = headers.get("authorization")?.startsWith("Bearer ");
    const current = bearer
      ? await (await import("./oauth.server")).oauthActor(
          request,
          undefined,
          false,
        )
      : null;
    // The device endpoint treats Authorization as OAuth client authentication.
    if (!bearer) return auth.handler(request);
    headers.delete("authorization");
    const clientRequest = new Request(request.url, {
      method: request.method,
      headers,
      body: await readDeviceBody(),
      signal: request.signal,
    });
    return current
      ? deviceReplacement.run({ connectionId: current.connectionId }, () =>
          auth.handler(clientRequest),
        )
      : auth.handler(clientRequest);
  }
  if (path !== "/api/auth/oauth2/token") return auth.handler(request);
  const { db, bus } = await getRuntime();
  const events: LiveEvent[] = [];
  const afterCommit: ((db: Db) => Promise<void>)[] = [];
  try {
    const result = await writeTransaction(db, (tx) => {
      const state = { db: tx, replacing: false, events, afterCommit };
      return tokenTransaction.run(state, async () => {
        const response = await auth.handler(request);
        if (state.replacing && !response.ok) throw response;
        return response;
      });
    });
    bus.publish(events);
    startJobs(afterCommit, { db });
    return result;
  } catch (error) {
    if (error instanceof Response) return error;
    throw error;
  }
}

/** Run replacement as part of the device token endpoint, independent of token format. */
async function replaceDeviceGrant(
  body: { device_code?: unknown; resource?: unknown },
  resource: string,
) {
  const transaction = tokenTransaction.getStore();
  if (!transaction || typeof body.device_code !== "string") return;
  const { db } = transaction;
  const row = await db.query.agentConnection.findFirst({
    where: and(
      eq(schema.agentConnection.grantHash, grantDigest(body.device_code)),
      isNotNull(schema.agentConnection.replacesConnection),
      isNull(schema.agentConnection.issuedAt),
      isNull(schema.agentConnection.revokedAt),
    ),
  });
  if (!row?.replacesConnection) return;
  requireReplacementResource(body.resource, resource);
  transaction.replacing = true;
  const old = await db.query.agentConnection.findFirst({
    where: and(
      eq(schema.agentConnection.id, row.replacesConnection),
      eq(schema.agentConnection.ownerId, row.ownerId),
      eq(schema.agentConnection.agentId, row.agentId),
      isNotNull(schema.agentConnection.issuedAt),
    ),
  });
  if (!old || old.clientId === row.clientId)
    throw new APIError("BAD_REQUEST", { error: "invalid_grant" });
  if (!old.revokedAt) {
    const owner = await db.query.actor.findFirst({
      where: eq(schema.actor.id, row.ownerId),
    });
    if (!owner?.userId)
      throw new APIError("BAD_REQUEST", { error: "invalid_grant" });
    const at = new Date().toISOString();
    const audit = new Audit(db, {
      at,
      op: "connection.revoke",
      actorId: row.agentId,
      via: "cli",
    });
    await audit.update("agent_connection", old, { revokedAt: at });
    await reopenInstallationHandoffs(
      {
        db,
        actor: owner,
        now: new Date(at),
        via: "cli",
        audit,
        afterCommit: transaction.afterCommit,
      },
      old.id,
    );
    // i18n-ignore: stable agent or HTTP protocol text
    await audit.flush("Disconnect the replaced agent connection.");
    transaction.events.push(...audit.events);
    await dropClientGrants(db, old.clientId, owner.userId);
  }
  // Keep the original credentials and bindings usable until token exchange commits.
  await db
    .update(schema.harnessSession)
    .set({ connectionId: row.id, state: "replacing" })
    .where(eq(schema.harnessSession.connectionId, old.id));
  await db
    .update(schema.agentConnection)
    .set({ issuedAt: new Date().toISOString(), wakeEnabled: old.wakeEnabled })
    .where(eq(schema.agentConnection.id, row.id));
}

function requireReplacementResource(value: unknown, resource: string) {
  if (value !== resource)
    throw new APIError("BAD_REQUEST", {
      error: "invalid_target",
      // i18n-ignore: stable agent or HTTP protocol text
      error_description: "A replacement requires the Zack MCP resource.",
    });
}

function createAuth(
  runtime: Awaited<ReturnType<typeof getRuntime>>,
  readOnly = false,
) {
  const { bus } = runtime;
  // Better Auth and our token claims use the same transaction during issuance.
  const db = new Proxy(runtime.db, {
    get(base, key) {
      const active = tokenTransaction.getStore()?.db ?? base;
      const member = Reflect.get(active, key);
      return typeof member === "function" ? member.bind(active) : member;
    },
  });
  const checkLogin = async (email: string) => {
    if (!(await admitted(db, email))) throw refused();
  };
  const development = process.env.NODE_ENV !== "production";
  const fixedCode = development ? process.env.ZACK_DEV_OTP : undefined;
  if (fixedCode && !/^\d{6}$/.test(fixedCode))
    throw new Error("ZACK_DEV_OTP must have six digits.");
  const secret = process.env.BETTER_AUTH_SECRET;
  const baseURL =
    process.env.BETTER_AUTH_URL ??
    (development ? "http://localhost:4310" : undefined);
  if (!secret || !baseURL)
    throw new Error("BETTER_AUTH_SECRET and BETTER_AUTH_URL are required.");
  if (!development && !(process.env.RESEND_API_KEY && process.env.RESEND_FROM))
    console.warn(
      "Zack cannot send login codes: set RESEND_API_KEY and RESEND_FROM.",
    );
  const auth = betterAuth({
    appName: "Zack",
    secret,
    baseURL,
    database: drizzleAdapter(db, { provider: "pg", schema }),
    // With deferred refresh enabled, even expired GET sessions are read-only.
    ...(readOnly ? { session: { deferSessionRefresh: true } } : {}),
    rateLimit: {
      enabled: true,
      customRules: {
        // Unauthenticated entry points of agent connections.
        "/device/code": { window: 60, max: 6 },
        "/oauth2/register": { window: 60, max: 10 },
        "/oauth2/token": { window: 60, max: 60 },
        "/device": { window: 60, max: 30 },
      },
    },
    // Session JWTs would share the access-token signing key; agents use OAuth.
    disabledPaths: ["/token"],
    logger: { disabled: true },
    hooks: {
      after: createAuthMiddleware(async (ctx) => {
        // The desktop app's own code sign-in ends in an app session, never
        // a cookie: the session Better Auth just issued is gone before the
        // response, its cookie too. No other sign-in can mint one.
        const device =
          ctx.path === "/sign-in/email-otp"
            ? appDevice(ctx.request?.headers ?? ctx.headers)
            : null;
        const signed = ctx.context.newSession;
        if (device !== null && signed) {
          await ctx.context.internalAdapter.deleteSession(signed.session.token);
          ctx.context.responseHeaders?.delete("set-cookie");
          const app = await mintAppSession(db, signed.user.id, device).catch(
            (error: unknown) => {
              if (!(error instanceof OpError)) throw error;
              throw new APIError("FORBIDDEN", {
                // i18n-ignore: stable agent or HTTP protocol text
                message: "This email address is not allowed.",
              });
            },
          );
          return ctx.json({ appSession: app });
        }
        // Remember where a device request came from, for the consent page.
        if (ctx.path !== "/device/code") return;
        const returned = ctx.context.returned as { user_code?: unknown } | null;
        if (!returned || typeof returned.user_code !== "string") return;
        await db
          .update(schema.deviceCode)
          .set({
            replacement: deviceReplacement.getStore(),
            requestIp: requestIp(ctx.request?.headers ?? ctx.headers),
            requestAgent:
              (ctx.request?.headers ?? ctx.headers)
                ?.get("user-agent")
                ?.slice(0, 200) ?? null,
          })
          .where(eq(schema.deviceCode.userCode, returned.user_code));
      }),
      before: createAuthMiddleware(async (ctx) => {
        if (ctx.path === "/device/code" && deviceReplacement.getStore())
          requireReplacementResource(ctx.body?.resource, mcpResource(baseURL));
        if (
          ctx.path === "/oauth2/token" &&
          ctx.body?.grant_type ===
            "urn:ietf:params:oauth:grant-type:device_code"
        )
          await replaceDeviceGrant(ctx.body, mcpResource(baseURL));
        if (
          ctx.path === "/email-otp/send-verification-otp" &&
          ctx.body?.type !== "sign-in"
        ) {
          throw new APIError("FORBIDDEN", {
            code: "ZACK_LOGIN_CODES_ONLY",
            // i18n-ignore: stable agent or HTTP protocol text
            message: "Only sign-in codes are available.",
          });
        }
        // The link is used only by linkSignIn, which checks the browser.
        if (ctx.path === "/magic-link/verify" && ctx.request)
          throw new APIError("NOT_FOUND");
        // Device requests are claimed and decided only through the consent
        // page's operations, which respect a sign-in's hold.
        if (/^\/device(\/approve|\/deny)?$/.test(ctx.path) && ctx.request)
          throw new APIError("NOT_FOUND");
        // No admission check here: asking for a mail and trying a code answer
        // the same for every address, so nobody learns who is invited or
        // allowed. A refused address simply gets no mail (see the senders),
        // and creating its user or session is refused below.
      }),
    },
    databaseHooks: {
      session: {
        create: {
          // Asked again under the write lock as the session is issued: a
          // removal or withdrawal since the address was checked wins.
          after: async (session) => {
            const removed = await writeTransaction(db, async (tx) => {
              const person = await tx.query.user.findFirst({
                where: eq(schema.user.id, session.userId),
              });
              if (person && (await admitted(tx, person.email))) return false;
              await tx
                .delete(schema.session)
                .where(eq(schema.session.id, session.id));
              return true;
            });
            if (removed) throw refused();
          },
        },
      },
      user: {
        create: {
          before: async (user) => {
            await checkLogin(user.email);
          },
          after: async (user) => {
            await provisionActor(db, user, bus, (tx) =>
              admitted(tx, user.email),
            ).catch(refuse);
          },
        },
      },
    },
    plugins: [
      emailOTP({
        otpLength: 6,
        expiresIn: 300,
        allowedAttempts: 3,
        storeOTP: "hashed",
        ...(fixedCode ? { generateOTP: () => fixedCode } : {}),
        async sendVerificationOTP({ email, otp, type }, context) {
          if (type !== "sign-in") return;
          if (!(await admitted(db, email))) return;
          if (fixedCode) return;
          // The desktop app asks for the code alone.
          await sendSignIn(
            db,
            { to: email, code: otp },
            context?.request?.headers ?? context?.headers,
          ).catch(mailFailure);
        },
      }),
      magicLink({
        expiresIn: linkSeconds,
        storeToken: "hashed",
        async sendMagicLink({ email, token, url, metadata }, ctx) {
          const capture =
            typeof metadata?.capture === "string"
              ? captures.get(metadata.capture)
              : undefined;
          if (capture) return capture(token);
          // Every address gets the same cookie and the same answer; only an
          // admitted one gets a mail and a link that can be used.
          const browser = randomBytes(32).toString("base64url");
          ctx?.setCookie(linkCookie(), browser, {
            httpOnly: true,
            secure: secureCookies(),
            sameSite: "lax",
            path: "/",
            maxAge: linkSeconds,
          });
          if (!(await admitted(db, email))) return;
          // One mail, both ways in: the link for this browser, the code for
          // the desktop app and other devices.
          const code = await auth.api.createVerificationOTP({
            body: { email, type: "sign-in" },
          });
          await db
            .delete(schema.verification)
            .where(
              and(
                like(schema.verification.identifier, "zack-link:%"),
                lt(schema.verification.expiresAt, new Date()),
              ),
            );
          await db.insert(schema.verification).values({
            id: randomUUID(),
            identifier: linkKey(token),
            value: digest(browser),
            expiresAt: new Date(Date.now() + linkSeconds * 1000),
          });
          const callback = new URL(url).searchParams.get("callbackURL");
          const request = await agentRequest(db, secret, callback);
          if (request) await rememberRequest(db, email, request);
          const next = plainNext(callback);
          const link = new URL("/login/link", baseURL);
          link.searchParams.set("token", token);
          if (next !== "/") link.searchParams.set("next", next);
          if (fixedCode) {
            console.info(`Zack sign-in link for ${email}: ${link}`);
            return;
          }
          await sendSignIn(
            db,
            {
              to: email,
              code,
              url: link.toString(),
            },
            ctx?.request?.headers ?? ctx?.headers,
          ).catch(mailFailure);
        },
      }),
      jwt({ disableSettingJwtHeader: true }),
      mcp({
        resource: mcpResource(baseURL),
        loginPage: "/login",
        consentPage: "/verbinden",
        scopes,
        // No client_credentials: every token stands for a person's approval.
        grantTypes: ["authorization_code", "refresh_token"],
        accessTokenExpiresIn: 15 * 60,
        refreshTokenExpiresIn: 30 * 24 * 60 * 60,
        // Rotating refresh tokens; a replayed one is refused, not re-served.
        refreshTokenReuseInterval: 0,
        // Registration alone grants nothing: every client still needs a
        // signed-in person's approval on the consent page. Today's MCP
        // clients and the CLI (one client per installation) register openly.
        allowDynamicClientRegistration: true,
        allowUnauthenticatedClientRegistration: true,
        clientRegistrationDefaultApplicationType: "infer",
        clientRegistrationDefaultScopes: scopes,
        advertisedMetadata: { scopes_supported: scopes },
        extensions: [
          {
            // Every access token names the one approval it was minted for;
            // see oauthActor.
            claims: {
              accessToken: async ({
                ctx: endpoint,
                client,
                user,
                scopes,
                grantType,
              }) => {
                // Re-derived at introspection: no grant is presented there.
                if (!user || !grantType) return {};
                const id = await boundConnection(
                  db,
                  endpoint.body as Record<string, unknown> | undefined,
                  client.clientId,
                  user.id,
                );
                // Its approval was replaced or ended after the grant was
                // made: no tokens at all, rather than tokens for another.
                if (!id)
                  throw new APIError("BAD_REQUEST", {
                    error: "invalid_grant",
                    error_description:
                      // i18n-ignore: stable agent or HTTP protocol text
                      "This approval was replaced or ended. Connect again.",
                  });
                // Minted from or with a refresh family: lives only as long
                // as that family, whatever scope it was narrowed to.
                const family =
                  grantType === "refresh_token" ||
                  scopes.includes("offline_access");
                return {
                  [connectionClaim]: id,
                  ...(family ? { [familyClaim]: true } : {}),
                };
              },
            },
          },
        ],
      }),
      cimd({ fetchClientMetadataResource, metadataProfile: "mcp-2026-07-28" }),
      oauthDeviceAuthorization({
        expiresIn: "10m",
        interval: "5s",
        userCodeLength: 8,
        verificationUri: "/verbinden",
      }),
      ...(readOnly ? [] : [tanstackStartCookies()]),
    ],
  });
  return auth;
}
function mailFailure(error: unknown): never {
  throw new APIError("INTERNAL_SERVER_ERROR", {
    code: error instanceof MailError ? error.code : "ZACK_MAIL_DELIVERY_FAILED",
    message:
      error instanceof MailError
        ? error.message
        : // i18n-ignore: stable agent or HTTP protocol text
          "The email could not be sent.",
  });
}
/** The access-token claim that binds a token to one agent connection. */
export const connectionClaim = "zcn";
/** Set on access tokens that belong to a refresh family. */
export const familyClaim = "zfam";

/**
 * The one connection a token request may be minted for. A device code or an
 * authorization code names its approval exactly (bound when approved); a
 * refresh token belongs to the approval that was current when it was made.
 * That connection must still be live: a replacement approval never inherits
 * an older grant. A connection whose first tokens these are becomes issued,
 * except a pairing, which its exchange finishes itself.
 */
export async function boundConnection(
  db: Awaited<ReturnType<typeof getRuntime>>["db"],
  body: Record<string, unknown> | undefined,
  clientId: string,
  userId: string,
) {
  const value = (key: string) =>
    typeof body?.[key] === "string" ? (body[key] as string) : null;
  const grant = value("device_code") ?? value("code");
  const refresh = value("refresh_token");
  const owned = and(
    eq(schema.agentConnection.clientId, clientId),
    eq(schema.actor.userId, userId),
  );
  let row: typeof schema.agentConnection.$inferSelect | undefined;
  if (value("grant_type") === "refresh_token" && refresh) {
    const [family] = await db
      .select({ createdAt: schema.oauthRefreshToken.createdAt })
      .from(schema.oauthRefreshToken)
      .where(eq(schema.oauthRefreshToken.token, grantDigest(refresh)));
    if (!family?.createdAt) return null;
    [{ connection: row } = { connection: undefined }] = await db
      .select({ connection: schema.agentConnection })
      .from(schema.agentConnection)
      .innerJoin(
        schema.actor,
        eq(schema.actor.id, schema.agentConnection.ownerId),
      )
      .where(
        and(
          owned,
          lte(
            schema.agentConnection.createdAt,
            // Better Auth stores whole seconds: the family's first second.
            new Date(family.createdAt.getTime() + 1000).toISOString(),
          ),
        ),
      )
      .orderBy(desc(schema.agentConnection.createdAt))
      .limit(1);
    if (!row?.issuedAt) return null;
  } else if (grant) {
    [{ connection: row } = { connection: undefined }] = await db
      .select({ connection: schema.agentConnection })
      .from(schema.agentConnection)
      .innerJoin(
        schema.actor,
        eq(schema.actor.id, schema.agentConnection.ownerId),
      )
      .where(
        and(owned, eq(schema.agentConnection.grantHash, grantDigest(grant))),
      );
  }
  if (!row || row.revokedAt) return null;
  if (!row.issuedAt) {
    const [pairing] = await db
      .select({ id: schema.pairingCode.id })
      .from(schema.pairingCode)
      .where(eq(schema.pairingCode.connectionId, row.id));
    if (!pairing)
      await db
        .update(schema.agentConnection)
        .set({ issuedAt: new Date().toISOString() })
        .where(
          and(
            eq(schema.agentConnection.id, row.id),
            isNull(schema.agentConnection.revokedAt),
          ),
        );
  }
  return row.id;
}

let auth: ReturnType<typeof createAuth> | undefined;
let readOnlyAuth: ReturnType<typeof createAuth> | undefined;
export async function getAuth(readOnly = false) {
  const runtime = await getRuntime();
  if (readOnly) {
    readOnlyAuth ??= createAuth(runtime, true);
    return readOnlyAuth;
  }
  auth ??= createAuth(runtime);
  return auth;
}
export async function sessionIdentity(
  headers: Headers,
  revalidate = false,
  readOnly = false,
) {
  const runtime = await getRuntime();
  const auth = await getAuth(readOnly);
  const session = await auth.api.getSession({
    headers,
    query:
      revalidate || readOnly
        ? { disableCookieCache: true, disableRefresh: true }
        : undefined,
  });
  if (!session) return null;
  const { db, bus } = runtime;
  if (await loginRemoved(db, session.user.email)) return null;
  const actor = readOnly
    ? await actorForUser(db, session.user.id)
    : await provisionActor(db, session.user, bus, (tx) =>
        admitted(tx, session.user.email),
      ).catch((error: unknown) => {
        if (error instanceof OpError && error.code === "forbidden") return null;
        throw error;
      });
  if (!actor) return null;
  const { id, token } = session.session;
  return {
    actor,
    async revalidateCredential(tx: Db) {
      const [current] = await tx
        .select({ actor: schema.actor })
        .from(schema.session)
        .innerJoin(schema.actor, eq(schema.actor.userId, schema.session.userId))
        .where(
          and(
            eq(schema.session.id, id),
            eq(schema.session.token, token),
            gt(schema.session.expiresAt, sql`clock_timestamp()`),
          ),
        )
        .for("share", { of: schema.session });
      return current?.actor ?? null;
    },
  };
}

/**
 * The referrer policy of pages whose address carries a token: the address
 * never leaves Zack's origin. Not no-referrer: under that policy a browser
 * sends `Origin: null` with the page's form POST, and the origin check would
 * refuse the person's own click.
 */
export const tokenReferrer = "same-origin";
const privateHeaders = {
  "referrer-policy": tokenReferrer,
  "cache-control": "no-store",
};
/** For pages whose address carries a token: never sent on, never cached. */
export function privatePage() {
  setResponseHeaders(new Headers(privateHeaders));
}

/**
 * What the welcome page shows about an invitation link. Its server function
 * can be called on its own, so the answer carries the private headers too.
 */
export async function welcomeInvitation(token: string) {
  privatePage();
  const { db } = await getRuntime();
  const invitation = await peekInvitation(db, token);
  return (
    invitation && {
      inviter: invitation.inviter,
      language: invitation.language,
      expired: invitation.expired,
      email: invitation.email,
    }
  );
}
function readCookie(request: Request, name: string) {
  for (const part of (request.headers.get("cookie") ?? "").split(";")) {
    const [key, ...value] = part.trim().split("=");
    if (key === name) return value.join("=");
  }
}
const sameValue = (a: string, b: string) =>
  a.length === b.length && timingSafeEqual(Buffer.from(a), Buffer.from(b));

/** Form posts count only from Zack's own pages. */
function sameOrigin(request: Request) {
  const site = new URL(process.env.BETTER_AUTH_URL ?? request.url).origin;
  return request.headers.get("origin") === site;
}

/** Whether this browser asked for this link, within the last five minutes. */
async function linkBound(request: Request, token: string) {
  const secret = readCookie(request, linkCookie());
  if (!token || !secret) return false;
  const { db } = await getRuntime();
  const row = await db.query.verification.findFirst({
    where: and(
      eq(schema.verification.identifier, linkKey(token)),
      gt(schema.verification.expiresAt, new Date()),
    ),
  });
  return !!row && sameValue(row.value, digest(secret));
}

/**
 * GET /login/link only shows a page: a button for the browser that asked,
 * a pointer to the code anywhere else. Reading it uses nothing.
 */
export async function linkState(request: Request, token: string) {
  privatePage();
  return { bound: await linkBound(request, token) };
}

/**
 * POST /login/link from the landing page's button: signs in once, and only
 * the browser that asked. A fetch of the mailed address (a scanner, a
 * preview, even in that browser) is a GET and returns null here.
 */
export async function linkSignIn(request: Request) {
  if (request.method !== "POST") return null;
  if (!sameOrigin(request)) return new Response("Forbidden", { status: 403 });
  const form = await request.formData().catch(() => null);
  const token = String(form?.get("token") ?? "");
  const next = plainNext(String(form?.get("next") ?? "/"));
  const expired = `/login?link=abgelaufen${next === "/" ? "" : `&next=${encodeURIComponent(next)}`}`;
  const clear = `${linkCookie()}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax${secureCookies() ? "; Secure" : ""}`;
  const headers = new Headers(privateHeaders);
  headers.append("set-cookie", clear);
  // Claiming the binding and checking it is one statement, so two clicks
  // racing each other cannot both get through.
  const secret = readCookie(request, linkCookie());
  const { db } = await getRuntime();
  const claimed =
    token && secret
      ? await db
          .delete(schema.verification)
          .where(
            and(
              eq(schema.verification.identifier, linkKey(token)),
              eq(schema.verification.value, digest(secret)),
              gt(schema.verification.expiresAt, new Date()),
            ),
          )
          .returning({ id: schema.verification.id })
      : [];
  if (!claimed.length) {
    headers.set("location", expired);
    return new Response(null, { status: 303, headers });
  }
  const response = await (await getAuth()).api.magicLinkVerify({
    query: { token, callbackURL: next, errorCallbackURL: expired },
    headers: request.headers,
    asResponse: true,
  });
  for (const [key, value] of response.headers)
    if (key === "set-cookie") continue;
    else headers.set(key, value);
  for (const cookie of response.headers.getSetCookie())
    headers.append("set-cookie", cookie);
  for (const [key, value] of Object.entries(privateHeaders))
    headers.set(key, value);
  // Signed in: an agent's request this address asked about goes first.
  const signedIn = response.headers
    .getSetCookie()
    .map((line) => line.split(";")[0])
    .filter((pair) => !pair.endsWith("="))
    .join("; ");
  const session = signedIn
    ? await (await getAuth()).api.getSession({
        headers: new Headers({ cookie: signedIn }),
      })
    : null;
  const resumed = session && (await resumeAfterSignIn(db, session.user));
  if (resumed) headers.set("location", resumed);
  return new Response(null, { status: 303, headers });
}

/**
 * Signs in as an allowed address without a mail: mints a link token through
 * the magic-link plugin, captures it and uses it at once.
 */
async function signInAs(
  email: string,
  name: string,
  headers: Headers,
  next: string,
) {
  const auth = await getAuth();
  const id = randomUUID();
  let token = "";
  captures.set(id, (value) => {
    token = value;
  });
  try {
    await auth.api.signInMagicLink({
      body: { email, name, callbackURL: next, metadata: { capture: id } },
      headers,
    });
  } finally {
    captures.delete(id);
  }
  return auth.api.magicLinkVerify({
    query: { token, callbackURL: next, errorCallbackURL: "/login" },
    headers,
    asResponse: true,
  });
}

/**
 * POST /willkommen from the welcome page's button: uses the invitation link
 * once and signs the person in. A scanner's GET of the mailed link only reads
 * the page. Expired links fall back to the normal sign-in for that address.
 */
export async function invitationSignIn(request: Request) {
  // Browsers send Origin on every form POST; a post without one is not the
  // welcome page's button.
  if (!sameOrigin(request)) return new Response("Forbidden", { status: 403 });
  const form = await request.formData().catch(() => null);
  const token = String(form?.get("token") ?? "");
  const { db } = await getRuntime();
  const invitation = await redeemInvitation(db, token);
  const redirect = (location: string) =>
    new Response(null, {
      status: 303,
      headers: { location, ...privateHeaders },
    });
  if (invitation.status === "expired")
    return redirect(
      `/login?einladung=abgelaufen&email=${encodeURIComponent(invitation.email)}`,
    );
  if (invitation.status === "invalid")
    return redirect("/login?einladung=ungueltig");
  try {
    const response = await signInAs(
      invitation.email,
      invitation.name,
      request.headers,
      "/",
    );
    const headers = new Headers(response.headers);
    for (const [key, value] of Object.entries(privateHeaders))
      headers.set(key, value);
    return new Response(null, { status: 303, headers });
  } catch {
    return redirect("/login?einladung=ungueltig");
  }
}
