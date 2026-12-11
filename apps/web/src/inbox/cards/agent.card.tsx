import { useNavigate } from "@tanstack/react-router";
import { useT } from "../../i18n";
import { useTaskActions } from "../../tasks/actions";
import type { Card, CardType } from "../contract";
import type { InboxItem } from "../model";

/**
 * A new or ended agent connection: to be read, nothing to decide. It sits in
 * the Notiert list; its row opens the agents page or marks it read. Its words are in the webInbox catalogue.
 */

function groupKey(item: InboxItem) {
  return item.kind === "agent_connected" ? item.card : null;
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const actions = useTaskActions();
  const navigate = useNavigate();
  return items
    .filter((item) => item.kind === "agent_connected")
    .map((item) => ({
      key: item.card,
      type: "agent_connected",
      at: item.createdAt,
      eyebrow: t("webInbox.agentEyebrow"),
      title: item.title ?? t("webInbox.agentFallbackTitle"),
      open: () => void navigate({ to: "/agents" }),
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

export const cardType: CardType = {
  id: "agent_connected",
  groupKey,
  useCards,
};
