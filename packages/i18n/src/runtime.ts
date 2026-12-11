import type { Language } from "./languages.ts";

/** What the generated message functions call; one set per language. */
export type Helpers = {
  /** A number written for the language: 1,200 in English, 1.200 in German. */
  num: (value: number) => string;
  /** The branch for a count: an exact `=N` first, then `one`, else `other`. */
  plural: (count: number, branches: Record<string, string>) => string;
  select: (value: string, branches: Record<string, string>) => string;
};

export function helpers(language: Language): Helpers {
  const numbers = new Intl.NumberFormat(language);
  const rules = new Intl.PluralRules(language);
  return {
    num: (value) => numbers.format(value),
    plural(count, branches) {
      const exact = branches[`=${count}`];
      if (exact !== undefined) return exact;
      // 1 and -1 are `one` in both languages, as in the Rust generator.
      const category = rules.select(count);
      return (branches[category] ?? branches.other) as string;
    },
    // Own branches only: a value like "toString" must not find a method.
    select: (value, branches) =>
      (Object.hasOwn(branches, value)
        ? branches[value]
        : branches.other) as string,
  };
}
