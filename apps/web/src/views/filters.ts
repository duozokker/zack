import type { PlainKey } from "../i18n";
import {
  openStatuses,
  type Priority,
  type Status,
  type TaskFilter,
  type Tier,
  tiers,
  type Weight,
} from "../tasks/model";

/** Status filter: one status, or everything including done. Absent = open. */
export type StatusFilter = Status | "alle";

/** The filters of /alle, as they appear in the URL (shareable links). */
export type AlleSearch = {
  wer?: string;
  projekt?: string;
  ebene?: Tier;
  gewicht?: Weight;
  prio?: Priority;
  status?: StatusFilter;
  tag?: string;
  /** Made by a person, or noted by an agent. */
  urheber?: Origin;
  /** Only tasks with a blocker. */
  blockiert?: true;
  /** Order of the list; absent = by priority. */
  ordnung?: Sort;
};

export type Origin = "mensch" | "agent";
export type Sort = "prio" | "faellig" | "geaendert";
export const origins: Origin[] = ["mensch", "agent"];
export const sorts: Sort[] = ["prio", "faellig", "geaendert"];
export const sortKey: Record<Sort, PlainKey> = {
  prio: "webViews.sortPriority",
  faellig: "webViews.sortDue",
  geaendert: "webViews.sortChanged",
};
export const originKey: Record<Origin, PlainKey> = {
  mensch: "webViews.originHuman",
  agent: "webViews.originAgent",
};

/** Person filter value for "nobody assigned". */
export const NOBODY = "niemand";

const slug = /^[a-z0-9][a-z0-9-]{0,79}$/;
const weights: Weight[] = ["big", "hard", "easy"];
const priorities: Priority[] = ["high", "mid", "low"];
const statuses: StatusFilter[] = [...openStatuses, "done", "trash", "alle"];

const pick = <T extends string>(value: unknown, allowed: readonly T[]) =>
  allowed.includes(value as T) ? (value as T) : undefined;
const text = (value: unknown, pattern: RegExp) =>
  typeof value === "string" && pattern.test(value) ? value : undefined;

/** Keeps only valid filters; anything else in the URL is dropped. */
export function parseAlleSearch(search: Record<string, unknown>): AlleSearch {
  const result: AlleSearch = {
    wer: text(search.wer, slug),
    projekt: text(search.projekt, slug),
    ebene: pick(search.ebene, tiers),
    gewicht: pick(search.gewicht, weights),
    prio: pick(search.prio, priorities),
    status: pick(search.status, statuses),
    tag: text(search.tag, /^.{1,60}$/),
    urheber: pick(search.urheber, origins),
    blockiert:
      search.blockiert === true || search.blockiert === "1" ? true : undefined,
    ordnung: pick(search.ordnung, sorts),
  };
  if (result.projekt) result.ebene = undefined;
  return Object.fromEntries(
    Object.entries(result).filter(([, value]) => value !== undefined),
  ) as AlleSearch;
}

export const filterKeys = [
  "wer",
  "projekt",
  "ebene",
  "gewicht",
  "prio",
  "status",
  "tag",
  "urheber",
  "blockiert",
  "ordnung",
] as const satisfies readonly (keyof AlleSearch)[];

/** The `task.list` input for a set of filters. */
export function toTaskFilter(search: AlleSearch): TaskFilter {
  return {
    ...(search.wer
      ? { assignee: search.wer === NOBODY ? null : search.wer }
      : {}),
    ...(search.projekt ? { project: search.projekt } : {}),
    ...(search.ebene ? { tier: search.ebene } : {}),
    ...(search.gewicht ? { weight: search.gewicht } : {}),
    ...(search.prio ? { priority: search.prio } : {}),
    ...(search.tag ? { tag: search.tag } : {}),
    ...(search.urheber
      ? { creatorKind: search.urheber === "agent" ? "agent" : "human" }
      : {}),
    ...(search.blockiert ? { blocked: true } : {}),
    ...(search.ordnung
      ? {
          sort:
            search.ordnung === "faellig"
              ? "due"
              : search.ordnung === "geaendert"
                ? "changed"
                : "priority",
        }
      : {}),
    statuses:
      search.status === "alle"
        ? [...openStatuses, "done"]
        : search.status
          ? [search.status]
          : openStatuses,
    limit: 500,
  };
}
