import { useEffect, useState } from "react";
import { type AlleSearch, parseAlleSearch } from "./filters";

const key = (person: string, list: string) => `zack.filters.${person}.${list}`;

/** What this person last chose in this list; nothing if storage is blocked. */
export function readFilters(person: string, list: string): AlleSearch {
  try {
    const raw = localStorage.getItem(key(person, list));
    return raw ? parseAlleSearch(JSON.parse(raw)) : {};
  } catch {
    return {};
  }
}

export function writeFilters(person: string, list: string, search: AlleSearch) {
  try {
    if (Object.keys(search).length)
      localStorage.setItem(key(person, list), JSON.stringify(search));
    else localStorage.removeItem(key(person, list));
  } catch {
    // Not remembered this time.
  }
}

/**
 * The filters of one list for one person, remembered in this browser: read
 * once after the page is up (so the server and the first paint agree), saved
 * on every change. For lists whose filters are not in the address.
 */
export function useRememberedFilters(person: string, list: string) {
  const [search, setSearch] = useState<AlleSearch>({});
  useEffect(() => {
    setSearch(readFilters(person, list));
  }, [person, list]);
  const update = (patch: Partial<AlleSearch>) => {
    const next = parseAlleSearch({ ...search, ...patch });
    setSearch(next);
    writeFilters(person, list, next);
  };
  return [search, update] as const;
}
