/** The languages Zack speaks. English is the default and the fallback. */
export const languages = ["en", "de"] as const;
export type Language = (typeof languages)[number];
export const defaultLanguage: Language = "en";

export function isLanguage(value: unknown): value is Language {
  return (
    typeof value === "string" &&
    (languages as readonly string[]).includes(value)
  );
}

/** How each language names itself, always in its own words. */
export const languageNames: Record<Language, string> = {
  en: "English",
  de: "Deutsch",
};

/**
 * The first supported language in an `Accept-Language` header, or a
 * locale such as `de_DE.UTF-8` or `en-GB`. Undefined when nothing matches.
 */
export function matchLanguage(header: string | null | undefined) {
  if (!header) return;
  const ranked = header
    .split(",")
    .map((part, index) => {
      const [tag = "", ...params] = part.trim().split(";");
      const q = params
        .map((param) => /^\s*q=([\d.]+)\s*$/.exec(param)?.[1])
        .find(Boolean);
      return { tag: tag.trim().toLowerCase(), q: q ? Number(q) : 1, index };
    })
    .filter((entry) => entry.tag && entry.q > 0)
    .sort((a, b) => b.q - a.q || a.index - b.index);
  for (const { tag } of ranked) {
    const primary = tag.split(/[-_.@]/)[0];
    if (isLanguage(primary)) return primary;
  }
}

/**
 * Who gets which language, in this order: a forced language (screenshots and
 * tests), the person's own choice, the workspace default (when it is not
 * "auto"), what the browser or system says, English.
 */
export function resolveLanguage(sources: {
  forced?: string | null;
  own?: string | null;
  workspace?: string | null;
  browser?: string | null;
}): Language {
  if (isLanguage(sources.forced)) return sources.forced;
  if (isLanguage(sources.own)) return sources.own;
  if (isLanguage(sources.workspace)) return sources.workspace;
  return matchLanguage(sources.browser) ?? defaultLanguage;
}
