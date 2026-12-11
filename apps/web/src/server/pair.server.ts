import { pairingState, redeemPairing } from "@zack/core";
import {
  isPairingCode,
  pairingFailure,
  pairingRelayFallback,
} from "@zack/core/pairing";
import { t } from "@zack/i18n";
import { getAuth } from "./auth.server";
import { createGrants } from "./grants.server";
import { boundedBody } from "./http.server";
import { getRuntime } from "./runtime.server";

/**
 * Exchanges per address and in all, per minute, counted before any database
 * work. A code has 192 bits; this only stops floods. Fixed one-minute
 * windows keep the bookkeeping bounded: the map is dropped each minute and
 * never holds more addresses than the overall limit allows.
 */
const perAddress = 10;
const overall = 600;
let window = 0;
let total = 0;
const counts = new Map<string, number>();

function allowed(address: string, now = Date.now()) {
  const current = Math.floor(now / 60_000);
  if (current !== window) {
    window = current;
    total = 0;
    counts.clear();
  }
  const used = counts.get(address) ?? 0;
  if (total >= overall || used >= perAddress) return false;
  total += 1;
  counts.set(address, used + 1);
  return true;
}

/**
 * The caller as the platform's proxy saw it: the last X-Forwarded-For entry
 * is the one the proxy appended; entries before it are whatever the client
 * sent. Without the header, all direct callers share one bucket.
 */
function caller(request: Request) {
  const forwarded = request.headers.get("x-forwarded-for") ?? "";
  return forwarded.split(",").at(-1)?.trim() || "direct";
}

const reply = (status: number, body: Record<string, unknown>) =>
  Response.json(body, {
    status,
    headers: { "cache-control": "no-store" },
  });

async function input(request: Request) {
  const type = request.headers.get("content-type") ?? "";
  let raw: string;
  try {
    raw = (await boundedBody(request, 4_000)).toString("utf8");
  } catch {
    return {};
  }
  if (type.includes("application/json")) {
    try {
      const body = JSON.parse(raw);
      return body && typeof body === "object" ? body : {};
    } catch {
      return {};
    }
  }
  return Object.fromEntries(new URLSearchParams(raw));
}

const text = (value: unknown, max: number) =>
  typeof value === "string" ? value.trim().slice(0, max) : "";

/**
 * `POST /api/v1/pair`: a pairing code (from a copied prompt) for a
 * connection, in one call and without a browser. Fields: `code`,
 * `client_name` ("Codex auf toni-mbp"), optionally `client_id` of this
 * installation's earlier OAuth client. Answers like a token response plus
 * `client_id`; refresh it at `/api/auth/oauth2/token` like any other.
 */
export async function pairExchange(request: Request, origin: string) {
  const forwarded = request.headers.get("x-forwarded-for") ?? "";
  if (!allowed(caller(request)))
    return reply(429, {
      error: "slow_down",
      tellHuman: pairingRelayFallback,
      // i18n-ignore: stable agent or HTTP protocol text
      message: "Too many attempts. Wait a minute.",
    });
  const body = await input(request);
  const code = text(body.code, 64);
  const invalid = () =>
    reply(400, { error: "invalid_code", message: pairingFailure });
  if (!isPairingCode(code)) return invalid();
  const { db, bus } = await getRuntime();
  const { state, language } = await pairingState(db, code);
  if (!language) return invalid();
  const refused = (status: number, error: string) =>
    reply(status, {
      error,
      message: pairingFailure,
      tellHuman: t(language, "connect.pairingExpired"),
    });
  const signInFailure = t(language, "connect.signInFailed");
  const unavailable = (status: 429 | 503) =>
    reply(status, {
      error: status === 429 ? "slow_down" : "temporarily_unavailable",
      tellHuman:
        status === 429 ? t(language, "connect.rateLimited") : signInFailure,
      message:
        // i18n-ignore: stable agent or HTTP protocol text
        "Zack couldn't sign in the agent right now. Try again in a moment.",
    });
  if (state === "expired") return refused(410, "expired_code");
  const grants = await createGrants(new Headers());
  const runtime = { db, bus, grants, origin };
  if (state === "used") {
    // A second use ends what the first one made and tells its owner.
    await redeemPairing(runtime, code, "");
    return refused(409, "used_code");
  }
  const auth = await getAuth();
  const call = (path: string, init: RequestInit) =>
    auth.handler(
      new Request(`${origin}/api/auth${path}`, {
        ...init,
        headers: {
          ...(init.headers as Record<string, string>),
          ...(forwarded ? { "x-forwarded-for": forwarded } : {}),
          "user-agent": request.headers.get("user-agent") ?? "zack-pair",
        },
      }),
    );
  const form = (values: Record<string, string>) => ({
    method: "POST",
    headers: { "content-type": "application/x-www-form-urlencoded" },
    body: new URLSearchParams(values),
  });
  const resource = `${origin}/mcp`;
  const scope = "zack:work offline_access";
  const startDevice = (clientId: string) =>
    call("/device/code", form({ client_id: clientId, scope, resource }));
  let clientId = text(body.client_id, 200);
  let device = clientId ? await startDevice(clientId) : null;
  if (!device?.ok) {
    const registered = await call("/oauth2/register", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        client_name: text(body.client_name, 80) || "Agent",
        grant_types: [
          "urn:ietf:params:oauth:grant-type:device_code",
          "refresh_token",
        ],
        token_endpoint_auth_method: "none",
        software_id: "zack-pair",
      }),
    });
    const client = await registered.json().catch(() => null);
    if (!registered.ok || typeof client?.client_id !== "string")
      return unavailable(503);
    clientId = client.client_id;
    device = await startDevice(clientId);
  }
  const started = await device.json().catch(() => null);
  if (!device.ok || typeof started?.device_code !== "string")
    return unavailable(device.status === 429 ? 429 : 503);
  const result = await redeemPairing(runtime, code, started.user_code);
  if (result.state !== "connected")
    return refused(
      result.state === "expired" ? 410 : result.state === "reused" ? 409 : 400,
      `${result.state === "reused" ? "used" : result.state === "expired" ? "expired" : "invalid"}_code`,
    );
  const tokens = await call(
    "/oauth2/token",
    form({
      grant_type: "urn:ietf:params:oauth:grant-type:device_code",
      device_code: started.device_code,
      client_id: clientId,
      resource,
    }),
  )
    .then((token) => (token.ok ? token.json() : null))
    .catch(() => null);
  // The same connection must still be eligible when the exchange finishes:
  // a replay or a revocation in between ends it, and nothing is handed out.
  const finished = await result.finish(
    typeof tokens?.access_token === "string",
  );
  if (!finished) return unavailable(503);
  return reply(200, {
    ...tokens,
    verificationFailure: signInFailure,
    client_id: clientId,
    url: origin,
    agent: result.agent.handle,
    access: result.level,
  });
}
