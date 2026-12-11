/**
 * Workspaces with more than a handful of collections show each collection as
 * one collapsed row; smaller workspaces stay expanded as before.
 */
export const KEY_COLLAPSE_THRESHOLD = 5;

export type SearchableKey = {
  name: string;
  aliases: readonly string[];
};

export type SearchableCollection = {
  /** Names that identify this collection (e.g. ["orchard-dev"] or ["personal", "Nur für dich"]). */
  names: readonly string[];
  purpose: string;
  keys: readonly SearchableKey[];
};

export function queryTerms(query: string): string[] {
  return query.trim().toLowerCase().split(/\s+/).filter(Boolean);
}

/**
 * Filter a collection and its keys by query.
 * - Matches collection name(s), purpose, key name, service alias, and `collection/KEY` or `collection/alias`.
 * - Every whitespace-separated term must match either the collection header or a key.
 * - When every term matches the collection header, the whole collection matches and keeps all its keys.
 * - Otherwise only keys matching the remaining terms are kept, and the collection matches iff at least one key does.
 */
export function matchCollection(
  collection: SearchableCollection,
  query: string,
): { matched: boolean; headerMatched: boolean; keys: string[] } {
  const terms = queryTerms(query);
  if (!terms.length) {
    return {
      matched: true,
      headerMatched: true,
      keys: collection.keys.map((k) => k.name),
    };
  }
  const names = collection.names.map((n) => n.toLowerCase());
  const purpose = collection.purpose.toLowerCase();
  const headerMatches = (term: string) =>
    purpose.includes(term) || names.some((n) => n.includes(term));

  if (terms.every(headerMatches)) {
    return {
      matched: true,
      headerMatched: true,
      keys: collection.keys.map((k) => k.name),
    };
  }

  const keys: string[] = [];
  for (const key of collection.keys) {
    const keyLower = key.name.toLowerCase();
    const aliasesLower = key.aliases.map((a) => a.toLowerCase());
    const keyMatches = (term: string) =>
      keyLower.includes(term) ||
      aliasesLower.some((a) => a.includes(term)) ||
      names.some(
        (n) =>
          `${n}/${keyLower}`.includes(term) ||
          aliasesLower.some((a) => `${n}/${a}`.includes(term)),
      );
    if (terms.every((t) => headerMatches(t) || keyMatches(t))) {
      keys.push(key.name);
    }
  }
  return { matched: keys.length > 0, headerMatched: false, keys };
}
