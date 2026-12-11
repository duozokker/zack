import {
  defaultLanguage,
  formatClock,
  formatDate,
  formatDayMonth,
  formatDayMonthYear,
  formatDuration,
  formatMoney,
  formatNumber,
  formatRelative,
  formatWeekday,
  isLanguage,
  type Language,
  translator,
} from "@zack/i18n";
import { createContext, type ReactNode, useContext, useMemo } from "react";

export {
  type Language,
  languageNames,
  languages,
  type MessageKey,
  type PlainKey,
  type Translate,
} from "@zack/i18n";

const LanguageContext = createContext<Language>(defaultLanguage);

/** Gives everything below it one language. The root route chooses it per request. */
export function LanguageProvider({
  language,
  children,
}: {
  language: Language;
  children: ReactNode;
}) {
  return (
    <LanguageContext.Provider value={language}>
      {children}
    </LanguageContext.Provider>
  );
}

export function useLanguage() {
  return useContext(LanguageContext);
}

/**
 * The text for a message key in the person's language:
 * `const t = useT(); t("login.title")`, or with variables
 * `t("tasks.count", { count: 3 })`. A key that does not exist or variables that
 * do not fit are compile errors.
 */
export function useT() {
  const language = useLanguage();
  return useMemo(() => translator(language), [language]);
}

/** Dates, numbers, money and durations written for the person's language. */
export function useFormat() {
  const language = useLanguage();
  return useMemo(() => formatters(language), [language]);
}

export function formatters(language: Language) {
  return {
    language,
    date: (
      value: Date | string | number,
      options: Intl.DateTimeFormatOptions,
    ) => formatDate(language, value, options),
    dayMonth: (value: Date | string | number) =>
      formatDayMonth(language, value),
    dayMonthYear: (value: Date | string | number) =>
      formatDayMonthYear(language, value),
    weekday: (value: Date | string | number) => formatWeekday(language, value),
    clock: (value: Date | string | number) => formatClock(language, value),
    relative: (value: number, unit: Intl.RelativeTimeFormatUnit) =>
      formatRelative(language, value, unit),
    number: (value: number, options?: Intl.NumberFormatOptions) =>
      formatNumber(language, value, options),
    money: (cents: number, currency?: string) =>
      formatMoney(language, cents, currency),
    duration: (minutes: number) => formatDuration(language, minutes),
  };
}

/**
 * A stand-in for a value that gets its own markup: translate with
 * `{ email: slot }`, then split the result at `slot` and put the element between.
 */
export const slot = "\u0000";

/** The language the server rendered the page in. */
export function documentLanguage(): Language {
  const value =
    typeof document === "undefined" ? undefined : document.documentElement.lang;
  return isLanguage(value) ? value : defaultLanguage;
}

export function hasLanguageOverride() {
  return /(?:^|;\s*)zack_lang_force=(en|de)(?:;|$)/.test(document.cookie);
}

/** Remove the screenshot override before applying a person's choice. */
export function clearLanguageOverride() {
  // biome-ignore lint/suspicious/noDocumentCookie: clear the server-readable override cookie
  document.cookie = "zack_lang_force=; path=/; max-age=0; samesite=lax";
  const url = new URL(window.location.href);
  if (url.searchParams.has("lang")) {
    url.searchParams.delete("lang");
    window.history.replaceState(window.history.state, "", url);
  }
}

/** Remembers the signed-out language in this browser. */
export function rememberLanguage(language: Language) {
  clearLanguageOverride();
  const attributes = "; path=/; max-age=31536000; samesite=lax";
  // biome-ignore lint/suspicious/noDocumentCookie: a cookie the server reads
  document.cookie = `zack_lang=${language}${attributes}`;
  document.documentElement.lang = language;
}
