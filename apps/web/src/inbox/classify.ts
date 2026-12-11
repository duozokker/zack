import type { InboxItem } from "./model";

/**
 * Blocker or record. A blocker waits for this person and is a card in the
 * pile. A record ("Notiert") blocks nobody and can only be taken note of.
 *
 * The server decides for each card (packages/core/src/inbox-cards.ts) and
 * sends `role` on every Inbox row, so the pile, its header, the rail and the
 * badges agree with push and Slack. The browser only reads it.
 */
export function isRecord(item: Pick<InboxItem, "role">) {
  return item.role === "record";
}
