import { de, en } from "./generated.ts";
import { defaultLanguage, type Language } from "./languages.ts";
import { helpers } from "./runtime.ts";

export {
  defaultLanguage,
  isLanguage,
  type Language,
  languageNames,
  languages,
  matchLanguage,
  resolveLanguage,
} from "./languages.ts";

const tables = { en: en(helpers("en")), de: de(helpers("de")) } as const;
type Table = typeof tables.en;

export type MessageKey = keyof Table;
/** Keys whose message has no variables: what a table of labels holds. */
export type PlainKey = Plain;
type Plain = {
  [K in MessageKey]: Table[K] extends string ? K : never;
}[MessageKey];
type WithParams = Exclude<MessageKey, Plain>;
export type MessageParams<K extends WithParams> = Table[K] extends (
  p: infer P,
) => string
  ? P
  : never;

/** A translator bound to one language. */
export type Translate = {
  <K extends Plain>(key: K): string;
  <K extends WithParams>(key: K, params: MessageParams<K>): string;
};

/**
 * The text for a key in a language. A key that does not exist, or variables
 * that do not fit the message, are compile errors.
 */
export function t<K extends Plain>(language: Language, key: K): string;
export function t<K extends WithParams>(
  language: Language,
  key: K,
  params: MessageParams<K>,
): string;
export function t(language: Language, key: string, params?: unknown): string {
  const entry = (tables[language] ?? tables[defaultLanguage])[
    key as MessageKey
  ] as string | ((p: unknown) => string);
  return typeof entry === "function" ? entry(params) : entry;
}

/** `t` with the language filled in, for a component or one request. */
export function translator(language: Language): Translate {
  return ((key: string, params?: unknown) =>
    (t as (l: Language, k: string, p?: unknown) => string)(
      language,
      key,
      params,
    )) as Translate;
}

/** Every key, for tools and tests. */
export const messageKeys = Object.keys(tables.en) as MessageKey[];

export * from "./format.ts";
