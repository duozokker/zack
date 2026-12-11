export type PaletteCategory =
  | "destination"
  | "id-match"
  | "person"
  | "person-task"
  | "history-range"
  | "task-verb"
  | "project"
  | "action"
  | "result";

export type RankableItem = {
  id: string;
  label: string;
  keywords?: string[];
  category: PaletteCategory;
  /** Server-side hits already matched by backend search (e.g. body/comment text). */
  serverMatched?: boolean;
  /** Optional tie-breaker order within the same score (lower wins). */
  order?: number;
};

const categoryBase: Record<PaletteCategory, number> = {
  destination: 600,
  "id-match": 980,
  person: 580,
  // Below people and destinations: "Jan" is Janne before January.
  "history-range": 480,
  "task-verb": 570,
  project: 560,
  "person-task": 550,
  action: 520,
  result: 480,
};

function normalize(value: string): string {
  return value
    .trim()
    .toLowerCase()
    .replaceAll("ä", "ae")
    .replaceAll("ö", "oe")
    .replaceAll("ü", "ue")
    .replaceAll("ß", "ss");
}

function rawLower(value: string): string {
  return value.trim().toLowerCase();
}

function textMatchBonus(
  candidate: string,
  queryRaw: string,
  queryNorm: string,
  exactBonus: number,
  prefixBonus: number,
  wordPrefixBonus: number,
  substringBonus: number,
): number {
  const cRaw = rawLower(candidate);
  const cNorm = normalize(candidate);
  if (!cRaw) return 0;
  if (cRaw === queryRaw || cNorm === queryNorm) return exactBonus;
  if (cRaw.startsWith(queryRaw) || cNorm.startsWith(queryNorm))
    return prefixBonus;
  const wordsRaw = cRaw.split(/[\s\-_/:.,]+/);
  const wordsNorm = cNorm.split(/[\s\-_/:.,]+/);
  if (
    wordsRaw.some((w) => w.startsWith(queryRaw)) ||
    wordsNorm.some((w) => w.startsWith(queryNorm))
  )
    return wordPrefixBonus;
  if (cRaw.includes(queryRaw) || cNorm.includes(queryNorm))
    return substringBonus;
  return 0;
}

/**
 * Scores one palette entry against a non-empty query.
 * Deliberately rejects loose non-contiguous subsequence matches (e.g. "team"
 * never matches "Transkript hier ablegen"), and guarantees exact destination
 * names outrank fuzzy/substring results even after async search results arrive.
 */
export function scorePaletteItem(item: RankableItem, query: string): number {
  const queryRaw = rawLower(query);
  if (!queryRaw) return categoryBase[item.category];
  const queryNorm = normalize(query);
  const base = categoryBase[item.category];

  // Multi-word queries must match every token somewhere across label + keywords
  // (unless already matched by the server or a structured history range / person task).
  const tokens = queryRaw.split(/\s+/).filter(Boolean);
  if (tokens.length > 1 && !item.serverMatched) {
    const haystackRaw = [item.label, ...(item.keywords ?? [])]
      .map(rawLower)
      .join(" ");
    const haystackNorm = normalize(haystackRaw);
    const allPresent = tokens.every((tok) => {
      const tokNorm = normalize(tok);
      return haystackRaw.includes(tok) || haystackNorm.includes(tokNorm);
    });
    if (!allPresent) {
      if (item.category === "history-range" || item.category === "person-task")
        return base;
      return 0;
    }
  }

  let bonus = textMatchBonus(
    item.label,
    queryRaw,
    queryNorm,
    400,
    260,
    180,
    120,
  );

  for (const kw of item.keywords ?? []) {
    const kwBonus = textMatchBonus(kw, queryRaw, queryNorm, 340, 210, 140, 70);
    if (kwBonus > bonus) bonus = kwBonus;
  }

  if (bonus === 0) {
    if (
      item.serverMatched ||
      item.category === "history-range" ||
      item.category === "person-task" ||
      item.category === "id-match"
    ) {
      return base;
    }
    return 0;
  }

  return base + bonus;
}

/**
 * Keeps selection rock-solid:
 * - On query change, picks the highest-ranked match immediately.
 * - When async results arrive later for the same query, NEVER steals selection
 *   away from a visible item the user already sees or moved to! Only selects
 *   an arriving result when nothing was selected yet.
 */
export function chooseSelectedId({
  visibleIds,
  currentId,
  queryChanged,
  userMoved,
}: {
  visibleIds: readonly string[];
  currentId: string | null;
  queryChanged: boolean;
  userMoved: boolean;
}): string | null {
  if (!visibleIds.length) return null;
  if (queryChanged) return visibleIds[0];
  if (currentId && visibleIds.includes(currentId)) {
    if (userMoved) return currentId;
    return currentId;
  }
  return visibleIds[0];
}

export function quickAssignQuery(raw: string): string {
  return raw
    .trim()
    .replace(
      /^(?:(?:an|für|zuweisen(?:\s+an)?|to|for|assign(?:\s+to)?)\s+|@\s*)/i,
      "",
    )
    .trim()
    .toLowerCase();
}
