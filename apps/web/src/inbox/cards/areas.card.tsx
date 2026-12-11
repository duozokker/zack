import { useT } from "../../i18n";
import { openSettings } from "../../settings/Settings";
import { useTaskActions } from "../../tasks/actions";
import type { Card, CardType } from "../contract";
import type { InboxItem } from "../model";

/**
 * "Bereiche prüfen": the one-time hint to the owner which areas of Zack stay
 * on. Nobody waits for it, so it is a Notiert row, never a blocker: the row
 * opens the settings, "Erledigt" sets it aside. Its words are in the webInbox catalogue.
 */

function groupKey(item: InboxItem) {
  return item.reviewAreas ? item.card : null;
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const actions = useTaskActions();
  return items
    .filter((item) => item.reviewAreas)
    .map((item) => ({
      key: item.card,
      type: "areas",
      at: item.createdAt,
      eyebrow: t("webInbox.areasEyebrow"),
      title: t("webInbox.areasTitle"),
      open: openSettings,
      options: [
        {
          label: t("webInbox.done"),
          swipe: "right" as const,
          run: () =>
            actions.run({
              name: "inbox.clear",
              input: { id: item.id, action: "seen" },
              undoLabel: t("webInbox.areasDone"),
            }),
        },
      ],
      items: [item],
    }));
}

export const cardType: CardType = { id: "areas", groupKey, useCards };
