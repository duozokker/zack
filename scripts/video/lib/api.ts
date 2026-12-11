import { captureSignal } from "./lifecycle.ts";
/** Minimal REST client for preparing demo state right before a recording. */

export type Client = { base: string; headers: Record<string, string> };

let apiAuthCounter = 10;

export async function signIn(
  base: string,
  email: string,
  otp: string,
): Promise<Client> {
  const ip = `10.42.1.${apiAuthCounter++}`;
  // Auth endpoints are rate limited; wait as long as the server asks.
  const post = async (path: string, body: unknown): Promise<Response> => {
    const response = await fetch(`${base}/api/auth${path}`, {
      signal: captureSignal(),
      proxy: false,
      redirect: "error",
      method: "POST",
      headers: {
        "content-type": "application/json",
        origin: base,
        "x-forwarded-for": ip,
      },
      body: JSON.stringify(body),
    });
    if (response.status !== 429) return response;
    const wait = Number(response.headers.get("x-retry-after") ?? 10);
    console.log(`[video] Auth rate-limited, waiting ${wait}s …`);
    await Bun.sleep(wait * 1000 + 500);
    return post(path, body);
  };
  const sent = await post("/email-otp/send-verification-otp", {
    email,
    type: "sign-in",
  });
  if (!sent.ok) throw new Error(`Login code for ${email}: ${sent.status}`);
  const signed = await post("/sign-in/email-otp", { email, otp });
  if (!signed.ok) throw new Error(`Sign-in ${email}: ${signed.status}`);
  const cookie = signed.headers
    .getSetCookie()
    .map((line) => line.split(";")[0])
    .join("; ");
  return { base, headers: { cookie, origin: base } };
}

export const bearer = (base: string, token: string): Client => ({
  base,
  headers: { authorization: `Bearer ${token}` },
});

export async function op(
  client: Client,
  name: string,
  input: Record<string, unknown> = {},
  // biome-ignore lint/suspicious/noExplicitAny: loosely typed op results
): Promise<any> {
  const response = await fetch(`${client.base}/api/v1/op/${name}`, {
    signal: captureSignal(),
    proxy: false,
    redirect: "error",
    method: "POST",
    headers: { "content-type": "application/json", ...client.headers },
    body: JSON.stringify(input),
  });
  const result = await response.json();
  if (!result.ok) throw new Error(`${name}: ${result.error.message}`);
  return result.data;
}
