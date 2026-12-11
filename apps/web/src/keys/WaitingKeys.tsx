import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useT } from "../i18n";
import { CardFrame } from "../inbox/CardFrame";
import type { CardOption, CardReply } from "../inbox/contract";
import { useKeyReviewCard, waitingKeyReview } from "../inbox/KeyReview";
import { opQuery } from "../lib/api";
import { useMe } from "../shell/data";

/**
 * Key requests that wait for this person, on top of the Keys page: the same
 * card as in the Inbox (`useKeyReviewCard`), the same release and decline,
 * the same `request.answer`. Nothing shows while nothing waits.
 */
export function WaitingKeys() {
  const t = useT();
  const me = useMe();
  const build = useKeyReviewCard();
  // A card whose answer is on its way is hidden until the list says it is gone.
  const [sent, setSent] = useState<ReadonlySet<string>>(new Set());
  const open = useQuery({
    ...opQuery("request.list", { open: true, limit: 50 }),
    refetchInterval: 30_000,
  });
  const cards = (open.data?.requests ?? [])
    .filter((row) => waitingKeyReview(row, me.id) && !sent.has(row.id))
    .toSorted((a, b) => (a.deadline < b.deadline ? -1 : 1))
    .flatMap((row) => {
      const card = build(row, {
        key: `request:${row.id}`,
        type: "request",
        waiting: `@${row.from}`,
        due: row.deadline,
        at: row.createdAt,
        from: { handle: row.from, kind: "agent" },
        project: undefined,
        items: [],
      });
      return card ? [{ id: row.id, card }] : [];
    });
  if (!cards.length) return null;

  const decide = (id: string, run: () => Promise<unknown>) => {
    setSent((all) => new Set(all).add(id));
    void run()
      .catch(() =>
        setSent((all) => {
          const next = new Set(all);
          next.delete(id);
          return next;
        }),
      )
      .finally(() => void open.refetch());
  };

  return (
    <section aria-labelledby="waiting-keys" className="mb-6 grid gap-3">
      <h2
        id="waiting-keys"
        className="px-1 text-meta font-semibold text-text-2"
      >
        {t("webKeys.waitingForYou", { count: cards.length })}
      </h2>
      {cards.map(({ id, card }) => (
        <div
          key={card.key}
          className="rim relative overflow-hidden rounded-stack [background:var(--card-face)] shadow-[var(--card-shadow)]"
        >
          <CardFrame
            card={card}
            active
            detailOpen={false}
            onChoose={(option: CardOption) => {
              // Ticking a box is a step inside the card, not a decision.
              if (option.step) void option.run();
              else decide(id, () => option.run());
            }}
            onReply={(reply: CardReply, value: string) =>
              decide(id, () => reply.run(value))
            }
            onToggleDetail={() => undefined}
          />
        </div>
      ))}
    </section>
  );
}
