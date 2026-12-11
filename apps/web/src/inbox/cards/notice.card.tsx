import { useT } from "../../i18n";
import { openSettings } from "../../settings/Settings";
import { useTaskActions } from "../../tasks/actions";
import type { Card, CardType } from "../contract";
import type { InboxItem } from "../model";

/**
 * A notice from the background AI to the owner: up to three sentences, to be
 * read, nothing to decide. It sits in the Notiert list; its row opens the
 * settings or marks the notice read. Its words are in the webInbox catalogue.
 */

function groupKey(item: InboxItem) {
  return item.kind === "notice" ? item.card : null;
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const actions = useTaskActions();
  return items
    .filter((item) => item.kind === "notice")
    .map((item) => ({
      key: item.card,
      type: "notice",
      at: item.createdAt,
      eyebrow: t("webInbox.noticeEyebrow"),
      title: item.title ?? t("webInbox.noticeFallbackTitle"),
      open: openSettings,
      options: [
        {
          label: t("webInbox.markRead"),
          swipe: "right" as const,
          run: () =>
            actions.run({
              name: "inbox.clear",
              input: { id: item.id, action: "read" },
              undoLabel: t("webInbox.markedRead"),
            }),
        },
      ],
      items: [item],
    }));
}

export const cardType: CardType = { id: "notice", groupKey, useCards };
