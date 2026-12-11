import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { conflict } from "./errors.ts";

function decode(value: string, setting = "ZACK_REQUEST_SECRET_KEY") {
  const bytes = Buffer.from(value, "base64");
  if (
    bytes.length !== 32 ||
    bytes.toString("base64").replace(/=+$/, "") !==
      value.replace(/-/g, "+").replace(/_/g, "/").replace(/=+$/, "")
  )
    conflict(
      `Configure ${setting} with 32 random bytes encoded as base64 to enable secure storage.`,
    );
  return bytes;
}
export function serverKey() {
  return decode(process.env.ZACK_REQUEST_SECRET_KEY ?? "");
}
export function seal(key: Buffer, aad: Buffer, plaintext: Buffer) {
  const nonce = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", key, nonce);
  cipher.setAAD(aad);
  const encrypted = Buffer.concat([cipher.update(plaintext), cipher.final()]);
  return Buffer.concat([nonce, cipher.getAuthTag(), encrypted]).toString(
    "base64",
  );
}
export function unseal(key: Buffer, aad: Buffer, sealed: string) {
  const bytes = Buffer.from(sealed, "base64");
  const cipher = createDecipheriv("aes-256-gcm", key, bytes.subarray(0, 12));
  cipher.setAAD(aad);
  cipher.setAuthTag(bytes.subarray(12, 28));
  return Buffer.concat([cipher.update(bytes.subarray(28)), cipher.final()]);
}
export function openServer(aad: Buffer, sealed: string) {
  const current = serverKey();
  try {
    return unseal(current, aad, sealed);
  } catch {
    const old = process.env.ZACK_PREVIOUS_REQUEST_SECRET_KEY;
    if (old) {
      const previous = decode(old, "ZACK_PREVIOUS_REQUEST_SECRET_KEY");
      try {
        return unseal(previous, aad, sealed);
      } catch {
        /* fail closed */
      }
    }
    conflict("The server could not authenticate this encrypted record.");
  }
}
