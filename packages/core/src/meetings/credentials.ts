import {
  createCipheriv,
  createDecipheriv,
  hkdfSync,
  randomBytes,
} from "node:crypto";

/**
 * Sealed connection secrets (a Google service-account key today). The key is
 * derived from BETTER_AUTH_SECRET, so no extra variable is needed; rotating
 * that secret means connecting again.
 */
function key(env: NodeJS.ProcessEnv) {
  const secret = env.BETTER_AUTH_SECRET;
  if (!secret || secret.length < 16)
    throw new Error("BETTER_AUTH_SECRET is required to store connections.");
  return Buffer.from(
    hkdfSync("sha256", secret, "zack", "zack-connection-v1", 32),
  );
}

export function seal(plain: string, env = process.env) {
  const iv = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", key(env), iv);
  const data = Buffer.concat([cipher.update(plain, "utf8"), cipher.final()]);
  return [
    "v1",
    iv.toString("base64url"),
    cipher.getAuthTag().toString("base64url"),
    data.toString("base64url"),
  ].join(".");
}

export function unseal(sealed: string, env = process.env) {
  const [version, iv, tag, data] = sealed.split(".");
  if (version !== "v1" || !iv || !tag || !data)
    throw new Error("Unknown sealed format.");
  const decipher = createDecipheriv(
    "aes-256-gcm",
    key(env),
    Buffer.from(iv, "base64url"),
  );
  decipher.setAuthTag(Buffer.from(tag, "base64url"));
  return Buffer.concat([
    decipher.update(Buffer.from(data, "base64url")),
    decipher.final(),
  ]).toString("utf8");
}
