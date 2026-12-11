import type { Priority, Side } from "./model";

/** Inline composer tokens: `@jonas`, `#planning`, `!hoch`, `/sales`. */
export type TokenField = "assignee" | "project" | "priority" | "side";

export const tokenField: Record<string, TokenField> = {
  "@": "assignee",
  "#": "project",
  "!": "priority",
  "/": "side",
};

const priorityWords: Record<string, Priority> = {
  hoch: "high",
  high: "high",
  mittel: "mid",
  mid: "mid",
  medium: "mid",
  niedrig: "low",
  low: "low",
};
const sideWords: Record<string, Side> = {
  sales: "sales",
  marketing: "sales",
  produkt: "produkt",
  product: "produkt",
};

/** The token being typed right before the caret, if any. */
export function activeToken(text: string, caret: number) {
  const match = /(^|\s)([@#!/])([\p{L}\d-]*)$/u.exec(text.slice(0, caret));
  if (!match) return null;
  const start = caret - match[2].length - match[3].length;
  return {
    field: tokenField[match[2]],
    query: match[3].toLowerCase(),
    start,
    end: caret,
  };
}

/**
 * Removes `[start, end)` and tidies the spaces around it. Returns the new
 * text and where the caret goes: right where the token was.
 */
export function cutToken(text: string, start: number, end: number) {
  const before = text.slice(0, start).replace(/\s+$/, "");
  const after = text.slice(end).replace(/^\s+/, "");
  if (!before) return { text: after, caret: 0 };
  return { text: `${before} ${after}`, caret: before.length + 1 };
}

/**
 * Resolves a typed token word to a field value. Handles and slugs must match
 * exactly; priority and side accept German and English words.
 */
export function resolveToken(
  field: TokenField,
  word: string,
  known: { handles: string[]; projects: string[] },
) {
  const value = word.toLowerCase();
  if (field === "priority") return priorityWords[value] ?? null;
  if (field === "side") return sideWords[value] ?? null;
  if (field === "assignee") return known.handles.includes(value) ? value : null;
  return known.projects.includes(value) ? value : null;
}

/** Finds every complete token in a title; returns the clean title and values. */
export function extractTokens(
  text: string,
  known: { handles: string[]; projects: string[] },
) {
  const values: Partial<Record<TokenField, string>> = {};
  const title = text
    .replace(
      /(^|\s)([@#!/])([\p{L}\d-]+)(?=\s|$)/gu,
      (whole, space: string, sign: string, word: string) => {
        const field = tokenField[sign];
        const value = resolveToken(field, word, known);
        if (!value) return whole;
        values[field] = value;
        return space;
      },
    )
    .replace(/\s+/g, " ")
    .trim();
  return { title, values };
}
