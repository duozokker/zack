import { infiniteQueryOptions } from "@tanstack/react-query";
import { op, opKey } from "../lib/api";

const PAGE = 100;
export type HistoryFilters = {
  query?: string;
  lastWeek?: boolean;
  actor?: string;
  project?: string;
  agentsOnly?: boolean;
  from?: string;
  to?: string;
};

export function historyQuery(filters: HistoryFilters) {
  return infiniteQueryOptions({
    queryKey: opKey("history.list", { ...filters, limit: PAGE }),
    initialPageParam: null as string | null,
    queryFn: ({ pageParam }) =>
      op("history.list", {
        ...filters,
        limit: PAGE,
        before: pageParam ?? undefined,
      }),
    getNextPageParam: (last) =>
      last.length === PAGE ? last.at(-1)?.id : undefined,
  });
}
