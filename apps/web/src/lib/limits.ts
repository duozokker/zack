import { type LimitedField, textLimit } from "@zack/core/text-limits";

/**
 * A form field's `maxLength`: what the server takes from this actor
 * (packages/core/src/text-limits.ts), or none when it takes any length.
 */
export function inputLimit(field: LimitedField, kind: "human" | "agent") {
  const limit = textLimit(field, kind);
  return Number.isFinite(limit) ? limit : undefined;
}

/**
 * `text` cut to `max` UTF-16 units, as a schema's `.max` counts them, never
 * inside a character. For text the app derives, not text a person types.
 */
export function fitTo(text: string, max: number) {
  let out = "";
  for (const char of text) {
    if (out.length + char.length > max) break;
    out += char;
  }
  return out;
}
