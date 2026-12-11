export {
  bundleSlug,
  type EnvBlock,
  isEnvBlock,
  keyName,
  normalizeName,
  parseEnvBlock,
} from "@zack/core/env";

/** Larger files are not `.env` files. */
const maxEnvFileBytes = 256 * 1024;

/** A file that may hold keys: a `.env` (no type in the browser) or any small text file. */
export const mayHoldKeys = (file: File) =>
  (file.type === "" || file.type.startsWith("text/")) &&
  file.size <= maxEnvFileBytes;

/** NUL and other controls, tab and line ends aside. */
function hasControls(text: string) {
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if ((code < 32 && code !== 9 && code !== 10 && code !== 13) || code === 127)
      return true;
  }
  return false;
}

/** The bytes as UTF-8 text, or null when they are not UTF-8. */
function utf8(bytes: ArrayBuffer) {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

/**
 * The text of a dropped file that may hold keys: "" for images, binaries
 * and the like, null when the browser could not read the file.
 */
export async function envFileText(file: File): Promise<string | null> {
  if (!mayHoldKeys(file)) return "";
  const bytes = await file.arrayBuffer().catch(() => null);
  if (!bytes) return null;
  const text = utf8(bytes);
  return text === null || hasControls(text) ? "" : text;
}
