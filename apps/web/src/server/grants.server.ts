import { verifyOAuthQueryParams } from "@better-auth/oauth-provider";
import {
  type Db,
  type DeviceRequest,
  type GrantService,
  OpError,
  schema as s,
} from "@zack/core";
import { t } from "@zack/i18n";
import { and, eq, gt, isNull, sql } from "drizzle-orm";
import { deviceHolder, getAuth } from "./auth.server";
import { getRuntime } from "./runtime.server";

// Keep the historical wire messages recognized by clients. The web error view localizes them.
function authError(error: unknown): never {
  const body =
    error && typeof error === "object" && "body" in error
      ? (error.body as { error?: string; error_description?: string })
      : undefined;
  const code = body?.error;
  if (code === "expired_token")
    throw new OpError("conflict", t("de", "errors.grantExpired"));
  if (code === "invalid_request" || code === "invalid_signature")
    throw new OpError("not_found", t("de", "errors.grantGone"));
  if (code === "access_denied")
    throw new OpError("forbidden", t("de", "errors.grantForeign"));
  throw error;
}

function clientName(
  client: { name: string | null; clientId: string } | undefined,
) {
  return client?.name?.trim().slice(0, 80) || null;
}

const taken = t("de", "errors.grantTaken");
const gone = () => new OpError("not_found", t("de", "errors.grantGone"));
const expired = () => new OpError("conflict", t("de", "errors.grantExpired"));

export async function dropClientGrants(
  db: Db,
  clientId: string,
  ownerUserId: string,
) {
  // Approved but unredeemed codes belong to this approval and die with
  // it; a later redemption must not mint tokens for its successor.
  await db
    .delete(s.deviceCode)
    .where(
      and(
        eq(s.deviceCode.oauthClientId, clientId),
        eq(s.deviceCode.userId, ownerUserId),
        eq(s.deviceCode.status, "approved"),
      ),
    );
  // Authorization codes: other verification values are not JSON.
  const value = s.verification.value;
  await db
    .delete(s.verification)
    .where(
      sql`case when ${value} like '{"type":"authorization_code"%' then ${value}::jsonb->'query'->>'client_id' = ${clientId} and ${value}::jsonb->>'userId' = ${ownerUserId} else false end`,
    );
  await db
    .delete(s.oauthAccessToken)
    .where(
      and(
        eq(s.oauthAccessToken.clientId, clientId),
        eq(s.oauthAccessToken.userId, ownerUserId),
      ),
    );
  await db
    .delete(s.oauthRefreshToken)
    .where(
      and(
        eq(s.oauthRefreshToken.clientId, clientId),
        eq(s.oauthRefreshToken.userId, ownerUserId),
      ),
    );
  await db
    .delete(s.oauthConsent)
    .where(
      and(
        eq(s.oauthConsent.clientId, clientId),
        eq(s.oauthConsent.userId, ownerUserId),
      ),
    );
}

/**
 * Better Auth's side of agent connections, bound to the signed-in person of
 * one request: the browser session in `headers`, or the desktop app's app
 * session for `appUser`. Better Auth reads a person only from a session
 * cookie, and the app has none: for it the device request is claimed and
 * decided on its row under Better Auth's own rules (unexpired, pending,
 * claimed by this person), so no session is borrowed, refreshed or sent
 * back. A browser authorization is the browser's alone.
 */
export async function createGrants(
  request: Headers,
  appUser?: string | null,
): Promise<GrantService> {
  const auth = await getAuth();
  const { db } = await getRuntime();
  const client = async (clientId: string) => {
    const [row] = await db
      .select({ name: s.oauthClient.name, clientId: s.oauthClient.clientId })
      .from(s.oauthClient)
      .where(eq(s.oauthClient.clientId, clientId));
    return row;
  };
  const deviceRow = async (
    userCode: string,
    on: Pick<typeof db, "select"> = db,
  ) => {
    const normalized = userCode.replace(/[^a-zA-Z0-9]/g, "").toUpperCase();
    const [row] = await on
      .select()
      .from(s.deviceCode)
      .where(eq(s.deviceCode.userCode, normalized));
    return row;
  };
  const describe = async (row: typeof s.deviceCode.$inferSelect) => {
    if (!row.oauthClientId)
      throw new OpError("not_found", t("de", "errors.grantMissing"));
    const found = await client(row.oauthClientId);
    return {
      clientId: row.oauthClientId,
      replacement: row.replacement ?? undefined,
      clientName: clientName(found),
      verifiedHost: null,
      requestedScopes: (row.scope ?? "").split(/\s+/).filter(Boolean),
      requestedAt: new Date(
        row.expiresAt.getTime() - 10 * 60_000,
      ).toISOString(),
      expiresAt: row.expiresAt.toISOString(),
      ip: row.requestIp,
      userAgent: row.requestAgent,
      status: row.status as "pending" | "approved" | "denied",
    };
  };
  /** Better Auth's checks before a decision, on the row as it is now. */
  const decidable = (
    row: typeof s.deviceCode.$inferSelect | undefined,
    userId: string,
  ) => {
    if (!row) throw gone();
    if (row.expiresAt < new Date()) throw expired();
    if (row.status !== "pending" || !row.userId) throw gone();
    if (row.userId !== userId)
      throw new OpError("forbidden", t("de", "errors.grantForeign"));
    return row;
  };
  async function authorizationRequest(query: string): Promise<DeviceRequest> {
    const raw = query.replace(/^\?/, "");
    const { secret } = await auth.$context;
    if (!(await verifyOAuthQueryParams(raw, secret)))
      throw new OpError("not_found", t("de", "errors.grantInvalid"));
    const params = new URLSearchParams(raw);
    const clientId = params.get("client_id") ?? "";
    const found = await client(clientId);
    if (!found)
      throw new OpError("not_found", t("de", "errors.grantUnknownClient"));
    const exp = Number(params.get("exp"));
    const verified = URL.parse(clientId);
    return {
      clientId,
      clientName: clientName(found),
      verifiedHost: verified?.protocol === "https:" ? verified.hostname : null,
      requestedScopes: (params.get("scope") ?? "").split(/\s+/).filter(Boolean),
      requestedAt: null,
      expiresAt:
        Number.isFinite(exp) && exp > 0
          ? new Date(exp * 1000).toISOString()
          : null,
      ip: null,
      userAgent: null,
      status: "pending",
    };
  }
  const revoke = (clientId: string, ownerUserId: string) =>
    dropClientGrants(db, clientId, ownerUserId);
  if (appUser) {
    const [person] = await db
      .select({ email: s.user.email })
      .from(s.user)
      .where(eq(s.user.id, appUser));
    return {
      async deviceRequest(userCode) {
        const holder = await deviceHolder(db, userCode);
        if (holder && holder !== person?.email.toLowerCase())
          throw new OpError("forbidden", taken);
        let row = await deviceRow(userCode);
        if (!row) throw gone();
        if (row.expiresAt < new Date()) throw expired();
        // The first signed-in person to look at it claims it, as in Better Auth.
        if (!row.userId && row.status === "pending") {
          await db
            .update(s.deviceCode)
            .set({ userId: appUser })
            .where(
              and(
                eq(s.deviceCode.id, row.id),
                eq(s.deviceCode.status, "pending"),
                isNull(s.deviceCode.userId),
              ),
            );
          row = await deviceRow(userCode);
        }
        if (!row || row.userId !== appUser)
          throw new OpError("forbidden", taken);
        return describe(row);
      },
      // In the operation's transaction: an agent polling meanwhile sees the
      // request pending until its connection and grant binding commit, and a
      // rollback leaves it pending. Owner, pending and unexpired are checked
      // in the one statement that decides.
      async decideDevice(userCode, decision, tx) {
        const row = decidable(await deviceRow(userCode, tx), appUser);
        const now = new Date();
        const [done] = await tx
          .update(s.deviceCode)
          .set(
            decision.approve
              ? { status: "approved", scope: decision.scope }
              : { status: "denied" },
          )
          .where(
            and(
              eq(s.deviceCode.id, row.id),
              eq(s.deviceCode.status, "pending"),
              eq(s.deviceCode.userId, appUser),
              gt(s.deviceCode.expiresAt, now),
            ),
          )
          .returning({ id: s.deviceCode.id });
        if (!done) {
          const again = await deviceRow(userCode, tx);
          if (again && again.expiresAt <= now) throw expired();
          throw gone();
        }
        return decision.approve ? row.deviceCode : null;
      },
      authorizationRequest,
      async decideAuthorization() {
        throw new OpError("forbidden", t("de", "errors.grantConfirmInBrowser"));
      },
      revoke,
    };
  }
  return {
    async deviceRequest(userCode) {
      // A sign-in started for this request holds it for that address;
      // otherwise Better Auth binds it to the first signed-in person here.
      const holder = await deviceHolder(db, userCode);
      const me = await auth.api.getSession({ headers: request });
      if (holder && holder !== me?.user.email.toLowerCase())
        throw new OpError("forbidden", taken);
      await auth.api
        .deviceVerify({ query: { user_code: userCode }, headers: request })
        .catch(authError);
      const row = await deviceRow(userCode);
      if (!row?.oauthClientId)
        throw new OpError("not_found", t("de", "errors.grantMissing"));
      if (row.userId !== me?.user.id) throw new OpError("forbidden", taken);
      return describe(row);
    },
    async decideDevice(userCode, decision) {
      const row = await deviceRow(userCode);
      if (!row) throw new OpError("not_found", t("de", "errors.grantMissing"));
      if (decision.approve) {
        // The person's choice replaces what the agent asked for.
        await db
          .update(s.deviceCode)
          .set({ scope: decision.scope })
          .where(
            and(
              eq(s.deviceCode.id, row.id),
              eq(s.deviceCode.status, "pending"),
            ),
          );
        await auth.api
          .deviceApprove({ body: { userCode: row.userCode }, headers: request })
          .catch(authError);
        return row.deviceCode;
      }
      await auth.api
        .deviceDeny({ body: { userCode: row.userCode }, headers: request })
        .catch(authError);
      return null;
    },
    authorizationRequest,
    async decideAuthorization(query, decision) {
      const raw = query.replace(/^\?/, "");
      const requested = new Set(
        (new URLSearchParams(raw).get("scope") ?? "").split(/\s+/),
      );
      // Better Auth accepts only a subset of what was asked; the connection
      // row holds the person's real choice either way.
      const subset = decision.approve
        ? decision.scope.split(" ").filter((scope) => requested.has(scope))
        : [];
      const result = await auth.api
        .oauth2Consent({
          body: {
            accept: decision.approve,
            oauth_query: raw,
            ...(subset.some((scope) => scope.startsWith("zack:"))
              ? { scope: subset.join(" ") }
              : {}),
          },
          headers: request,
        })
        .catch(authError);
      return (result as { url: string }).url;
    },
    revoke,
  };
}
