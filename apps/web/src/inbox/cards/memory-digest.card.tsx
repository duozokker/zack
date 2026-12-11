import { digestLineWaits } from "@zack/core/inbox-cards";
import { useT } from "../../i18n";
import { useTaskActions } from "../../tasks/actions";
import type { Card, CardType } from "../contract";
import { DigestBody } from "../InboxDigest";
import type { InboxItem } from "../model";

/**
 * The daily wiki digest: suggestions to apply, drafts to publish, pages to
 * confirm and projects that went to sleep, each line settled in place. It
 * waits in the pile while a line is open and sits under Notiert once all are
 * settled (inbox-cards.ts decides). Its words are in the webInbox catalogue.
 */

function groupKey(item: InboxItem) {
  return item.kind === "memory_digest" && item.memoryDigestId
    ? item.card
    : null;
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const actions = useTaskActions();
  return items
    .filter((item) => groupKey(item))
    .map((item) => {
      const lines = item.digestLines ?? [];
      const open = lines.filter(digestLineWaits).length;
      const hints = lines.filter(
        (line) => !line.resolved && line.kind !== "more",
      ).length;
      return {
        key: item.card,
        type: "memory_digest",
        at: item.createdAt,
        eyebrow: t("webInbox.memoryEyebrow"),
        title: open
          ? t("webInbox.memoryTitle", { count: open })
          : hints
            ? t("webInbox.memoryNotes", { count: hints })
            : t("webInbox.memorySettled"),
        body: item.digestSummary ?? undefined,
        rowSwipe: false,
        ask: open ? t("webInbox.memoryAsk") : undefined,
        detail: <DigestBody item={item} />,
        options: [
          {
            label: t("webInbox.done"),
            swipe: "right" as const,
            run: () =>
              actions.run({
                name: "inbox.clear",
                input: { id: item.id, action: "done" },
                undoLabel: t("webInbox.memoryDone"),
              }),
          },
        ],
        items: [item],
      };
    });
}

export const cardType: CardType = {
  id: "memory_digest",
  groupKey,
  useCards,
};
