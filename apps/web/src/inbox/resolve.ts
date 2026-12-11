import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { shellQueries } from "../shell/data";
import type { InboxItem } from "./model";

const inboxKey = shellQueries.inbox.queryKey;

/**
 * Hides inbox rows in the cache (and with them the rail count and the card),
 * or shows them again. This is how a decision is optimistic: the card is gone
 * before the server has answered, and returns if it refuses.
 */
export function useInboxCache() {
  const client = useQueryClient();
  return useCallback(
    (items: InboxItem[], mode: "hide" | "show") => {
      const ids = new Set(items.map((item) => item.id));
      void client.cancelQueries({ queryKey: inboxKey });
      client.setQueryData<InboxItem[]>(inboxKey, (rows = []) => {
        const rest = rows.filter((row) => !ids.has(row.id));
        return mode === "hide" ? rest : [...rest, ...items];
      });
    },
    [client],
  );
}
