import type { request } from "../db/schema.ts";

type Approval = typeof request.$inferSelect.approval;

export function redactKeyReview(approval: Approval): Approval {
  if (approval?.resource !== "key-review") return approval;
  const { payload: _payload, review, ...rest } = approval;
  return {
    ...rest,
    fingerprint: "", // A hash of the frozen values can also reveal whether they changed.
    review: review?.card
      ? {
          ...review,
          card: {
            ...review.card,
            items: review.card.items.map(({ prior: _prior, ...item }) => item),
          },
        }
      : review,
  };
}
