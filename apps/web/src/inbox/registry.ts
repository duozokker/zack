/// <reference types="vite/client" />

import { waitingCount } from "@zack/core/inbox-cards";
import { useT } from "../i18n";
import { useOpenTask } from "../shell/shell-state";
import { useTaskActions } from "../tasks/actions";
import { isRecord } from "./classify";
import type { Card, CardEnv, CardType } from "./contract";
import type { InboxItem } from "./model";

/**
 * Every file `cards/*.card.tsx` that exports a `cardType` is a kind of card
 * in the stack. Adding a kind is adding one file; nothing else is edited.
 */
const modules = import.meta.glob<{ cardType: CardType }>("./cards/*.card.tsx", {
  eager: true,
});

/** In file-name order, so hooks run in the same order on every render. */
export const cardTypes: readonly CardType[] = Object.entries(modules)
  .sort(([a], [b]) => (a < b ? -1 : 1))
  .map(([, module]) => module.cardType);

/** The key of the card an inbox row belongs to; `null` when no type takes it. */
export function cardKeyOf(item: InboxItem) {
  for (const type of cardTypes) {
    const key = type.groupKey(item);
    if (key) return key;
  }
  return null;
}

/** Every card of every type. The registry is constant, so the hooks never change order. */
export function useAllCards(items: InboxItem[], env: CardEnv): Card[] {
  const t = useT();
  const actions = useTaskActions();
  const openTask = useOpenTask();
  const cards: Card[] = [];
  // biome-ignore lint/correctness/useHookAtTopLevel: the list of card types is a constant
  for (const type of cardTypes) cards.push(...type.useCards(items, env));
  // A row no card type knows is still shown, never silently dropped: its
  // title and a way to open its task, and one action to take note of it. It
  // is not a decision (the client cannot read what it would decide).
  for (const item of items) {
    if (cardKeyOf(item)) continue;
    const task = item.task;
    cards.push({
      key: item.card,
      type: "unknown",
      at: item.createdAt,
      eyebrow: item.kind,
      title: item.title ?? item.kind,
      from: item.from
        ? { handle: item.from, kind: item.fromKind ?? null }
        : null,
      open: task == null ? undefined : () => openTask(task),
      options: [
        {
          label: t("webInbox.seen"),
          run: () =>
            actions.run({
              name: "inbox.clear",
              input: { id: item.id, action: "seen" },
              undoLabel: t("webInbox.seen"),
            }),
        },
      ],
      items: [item],
    });
  }
  // Pile or Notiert is the server's role for the card (inbox-cards.ts); a
  // card type does not choose. Only a card without rows (a request opened
  // from a link) keeps its own.
  // The card a link opened (env.focus) is on the pile whatever its role, so
  // an expired or settled request still opens on top and says what happened.
  return cards.map((card) => ({
    ...card,
    group:
      env.focus && card.key === `request:${env.focus}`
        ? "pile"
        : card.items.length
          ? card.items.every(isRecord)
            ? "noted"
            : "pile"
          : (card.group ?? "pile"),
  }));
}

/**
 * How many cards wait for a person: what the header, the rail and the app
 * badge show. Counted by the shared module from the rows, as push and Slack
 * count them.
 */
export function usePileCount(items: InboxItem[]) {
  return waitingCount(items);
}
