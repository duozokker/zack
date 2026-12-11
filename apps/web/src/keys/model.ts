import type { OpOutput } from "@zack/core";
import { KEY_COLLAPSE_THRESHOLD, matchCollection } from "@zack/core/key-search";
import {
  formatDate,
  type Language,
  locales,
  type PlainKey,
  translator,
} from "@zack/i18n";
import { opQuery } from "../lib/api";
import { timeAgo } from "../tasks/model";
import { parseTime } from "../wiki/model";

export { KEY_COLLAPSE_THRESHOLD };

export const overviewQuery = opQuery("key.overview", {});
export type Overview = OpOutput<"key.overview">;
export type Bundle = Overview["bundles"][number];
export type KeyRow = Bundle["keys"][number];
export type Grant = Bundle["grants"][number];
type Who = { id: string; handle: string; name: string; kind: string };

const clock = {
  hour: "2-digit",
  minute: "2-digit",
  timeZone: "Europe/Berlin",
} as const;
const dayClock = {
  weekday: "short",
  day: "numeric",
  month: "short",
  hour: "2-digit",
  minute: "2-digit",
  timeZone: "Europe/Berlin",
} as const;
const berlinDay = new Intl.DateTimeFormat("en-CA", {
  timeZone: "Europe/Berlin",
});

/** "20:39" today, otherwise "Mi., 10. Dez., 20:39". */
export function until(at: string, now = new Date(), language: Language) {
  const date = toDate(at);
  const format =
    berlinDay.format(date) === berlinDay.format(now) ? clock : dayClock;
  return formatDate(language, date, format);
}

/** The display name of a bundle: a person's own bundle has no name of its own. */
export function bundleLabel(
  bundle: Pick<Bundle, "name" | "personal">,
  language: Language,
) {
  return bundle.personal
    ? translator(language)("webKeys.nurFuerDich")
    : bundle.name;
}

/** "SPEECH_KEY", "SPEECH_KEY und SEARCH_KEY", "A, B und C". */
export function listNames(names: string[], language: Language) {
  return new Intl.ListFormat(locales[language]).format(names);
}

/** A person as others read them: "du" for me, otherwise their name. */
export function personName(who: Who, me: string, language: Language) {
  return who.id === me
    ? translator(language)("webKeys.you")
    : who.name || `@${who.handle}`;
}

/** "@funke (Agent von Jonas)" or "Jonas" for a person asking for themselves. */
export function grantee(grant: Grant, me: string, language: Language) {
  const t = translator(language);
  if (grant.to.kind !== "agent") return personName(grant.to, me, language);
  const owner =
    grant.person.id === me
      ? t("webKeys.yourAgent")
      : t("webKeys.agentVon", { name: grant.person.name });
  return `@${grant.to.handle} (${owner})`;
}

const roleKeys: Partial<Record<string, PlainKey>> = {
  member: "webKeys.members",
  owner: "webKeys.workspaceOwners",
};

/** Who may use the keys of a bundle, in words, the responsible person first. */
export function accessWords(bundle: Bundle, me: string, language: Language) {
  const t = translator(language);
  const words = [
    bundle.owner.id === me ? t("webKeys.you") : bundle.owner.name,
    ...bundle.access.people
      .filter((p) => p.id !== bundle.owner.id)
      .map((p) => personName(p, me, language)),
    ...bundle.access.roles.map((role) => roleLabel(role, language)),
    ...bundle.access.groups.map((group) => t("webKeys.gruppe", { group })),
  ];
  return [...new Set(words)];
}

export function roleLabel(role: string, language: Language) {
  const key = roleKeys[role];
  return key ? translator(language)(key) : role;
}

/** Postgres hands times back as "2026-12-08 20:39:22+00". */
export const toDate = (at: string) => new Date(parseTime(at));

export const ago = (at: string, language: Language) =>
  timeAgo(toDate(at).toISOString(), undefined, language);

/** Said under every field that takes a key value, as the hand-over says where its value goes. */
export const storedNote = "webKeys.wirdVerschluesseltGespeichertSichtbar";

const ends = (grant: Grant) => (grant.until ? +toDate(grant.until) : null);

/**
 * Grants whose end has passed are over, even before the server's sweep and
 * the live update reach the page (up to a minute later).
 */
export function liveBundles<B extends Pick<Bundle, "grants">>(
  bundles: B[],
  now: Date,
) {
  return bundles.map((bundle) => ({
    ...bundle,
    grants: bundle.grants.filter((grant) => (ends(grant) ?? Infinity) > +now),
  }));
}

/** Milliseconds until the next live grant ends, to re-render right then. */
export function nextGrantEnd(bundles: Pick<Bundle, "grants">[], now: Date) {
  const next = bundles
    .flatMap((bundle) => bundle.grants.map(ends))
    .filter((end): end is number => end !== null && end > +now)
    .sort((a, b) => a - b)[0];
  return next === undefined ? null : next - +now;
}

export type FilteredBundle = {
  bundle: Bundle;
  keys: KeyRow[];
  /** True when the collection name or purpose itself matched all query terms. */
  headerMatched: boolean;
};

/**
 * Filter collections and their keys by query. Matches collection name (or
 * "personal" / "Nur für dich"), purpose, key name, service alias and
 * `collection/KEY` or `collection/alias`.
 */
export function filterBundles(
  bundles: Bundle[],
  query: string,
): FilteredBundle[] {
  const trimmed = query.trim();
  if (!trimmed) {
    return bundles.map((bundle) => ({
      bundle,
      keys: bundle.keys,
      headerMatched: true,
    }));
  }
  const results: FilteredBundle[] = [];
  for (const bundle of bundles) {
    const names = bundle.personal
      ? ["personal", bundleLabel(bundle, "de"), bundleLabel(bundle, "en")]
      : [bundle.name];
    const match = matchCollection(
      {
        names,
        purpose: bundle.personal ? "" : bundle.purpose,
        keys: bundle.keys.map((k) => ({ name: k.name, aliases: k.services })),
      },
      trimmed,
    );
    if (!match.matched) continue;
    const allowed = new Set(match.keys);
    results.push({
      bundle,
      keys: match.headerMatched
        ? bundle.keys
        : bundle.keys.filter((k) => allowed.has(k.name)),
      headerMatched: match.headerMatched,
    });
  }
  return results;
}
