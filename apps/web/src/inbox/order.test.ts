import { expect, it } from "vitest";
import type { Card } from "./contract";
import {
  compareCards,
  pile,
  rearrange,
  reconcile,
  type Session,
  waitingBehind,
} from "./order";

const card = (
  key: string,
  at: string,
  due?: string,
  kind: "human" | "agent" = "human",
) =>
  ({
    key,
    from: { handle: key, kind },
    at,
    due,
    type: "t",
    options: [],
    items: [],
  }) as unknown as Card;

const keys = (cards: Card[]) => cards.toSorted(compareCards).map((c) => c.key);

it("puts what people want before what agents want", () => {
  expect(
    keys([
      card("agent-early", "2026-12-08T07:00:00Z", "2026-12-08", "agent"),
      card("person-late", "2026-12-08T10:00:00Z"),
    ]),
  ).toEqual(["person-late", "agent-early"]);
});

it("orders inside a sender kind by deadline, then arrival", () => {
  expect(
    keys([
      card("late", "2026-12-08T08:00:00Z", "2026-12-09T10:00:00Z"),
      card("none", "2026-12-08T07:00:00Z"),
      card("soon", "2026-12-08T09:00:00Z", "2026-12-08T12:00:00Z"),
      card("none-newer", "2026-12-08T09:30:00Z"),
    ]),
  ).toEqual(["soon", "late", "none", "none-newer"]);
});

it("keeps a colleague's earlier deadline above a later approval", () => {
  expect(
    keys([
      card("approval", "2026-12-08T10:00:00Z", "2026-12-10"),
      card("task", "2026-12-08T08:00:00Z", "2026-12-09"),
    ]),
  ).toEqual(["task", "approval"]);
});

it("lets new cards join the end and drops removed ones", () => {
  const a = card("a", "2026-12-08T08:00:00Z");
  const b = card("b", "2026-12-08T09:00:00Z");
  const c = card("c", "2026-12-08T07:00:00Z");
  expect(reconcile(["b", "a", "gone"], [a, b, c]).map((x) => x.key)).toEqual([
    "b",
    "a",
    "c",
  ]);
});

it("never puts an agent's drafts between what agents are blocked on", () => {
  const draft = {
    ...card("burst", "2026-12-08T06:00:00Z", "2026-12-08", "agent"),
    draft: true,
  } as Card;
  expect(
    keys([
      draft,
      card("takeover", "2026-12-08T09:00:00Z", "2026-12-10T09:00:00Z", "agent"),
      card("key", "2026-12-08T09:05:00Z", "2026-12-10T09:05:00Z", "agent"),
      card("person", "2026-12-08T10:00:00Z"),
    ]),
  ).toEqual(["person", "takeover", "key", "burst"]);
});

const waiting = (key: string, at: string, due: string) =>
  ({ ...card(key, at, due, "agent"), waiting: `@${key}` }) as Card;

it("puts what an agent waits on first, by deadline, above people and records", () => {
  expect(
    keys([
      card("digest", "2026-12-08T06:00:00Z"),
      card("colleague", "2026-12-08T07:00:00Z", "2026-12-08"),
      waiting("keys-late", "2026-12-08T08:00:00Z", "2026-12-09T10:00:00Z"),
      card(
        "agent-question",
        "2026-12-08T05:00:00Z",
        "2026-12-08T09:00:00Z",
        "agent",
      ),
      waiting("keys-soon", "2026-12-08T09:00:00Z", "2026-12-08T12:00:00Z"),
    ]),
  ).toEqual([
    "keys-soon",
    "keys-late",
    "colleague",
    "digest",
    "agent-question",
  ]);
});

/** Runs refetches through one Inbox session, as the stack does. */
const session = () => {
  let kept: Session | null = null;
  return (cards: Card[], first?: string) => {
    const { queue, next } = pile(kept, cards, first);
    kept = next ?? kept;
    return { keys: queue.map((c) => c.key), late: kept?.late ?? [], queue };
  };
};

it("keeps one order for the session: refetches drop gone cards and append new ones", () => {
  const digest = card("digest", "2026-12-08T06:00:00Z");
  const a = waiting("a", "2026-12-08T09:00:00Z", "2026-12-08T12:00:00Z");
  const b = waiting("b", "2026-12-08T10:00:00Z", "2026-12-08T11:00:00Z");
  const refetch = session();
  expect(refetch([digest]).keys).toEqual(["digest"]);
  expect(refetch([digest, a]).keys).toEqual(["digest", "a"]);
  // The digest leaves and a sooner request arrives: it still joins the end.
  const now = refetch([a, b]);
  expect(now.keys).toEqual(["a", "b"]);
  expect(now.late).toEqual(["a", "b"]);
  // A request link leads once its card is there, also a link changed later.
  expect(refetch([a, b], "b").keys).toEqual(["b", "a"]);
  expect(refetch([a, b]).keys).toEqual(["b", "a"]);
});

it("names a late waiting arrival behind a card it sorts before, and only that", () => {
  const digest = card("digest", "2026-12-08T06:00:00Z");
  const soon = waiting("soon", "2026-12-08T07:00:00Z", "2026-12-08T10:00:00Z");
  const later = waiting(
    "later",
    "2026-12-08T07:30:00Z",
    "2026-12-08T20:00:00Z",
  );
  const urgent = waiting(
    "urgent",
    "2026-12-08T09:00:00Z",
    "2026-12-08T11:00:00Z",
  );
  const refetch = session();
  // Sorted from the start: nothing to say, also after the person brings the
  // later card up (Up) ahead of the sooner one.
  const start = refetch([digest, soon, later]);
  expect(waitingBehind(start.queue, start.late)).toBe(undefined);
  expect(
    waitingBehind(
      reconcile(["later", "soon", "digest"], [digest, soon, later]),
      start.late,
      new Set(),
      "later",
    ),
  ).toBe(undefined);
  // Arrived while the person works, every card already waiting or not: it
  // joins the end, nothing moves, the line names it.
  const now = refetch([digest, soon, later, urgent]);
  expect(now.keys).toEqual(["soon", "later", "digest", "urgent"]);
  expect(waitingBehind(now.queue, now.late)?.key).toBe("urgent");
  // Not the card the person is on, not one they put back.
  expect(waitingBehind(now.queue, now.late, new Set(), "urgent")).toBe(
    undefined,
  );
  expect(waitingBehind(now.queue, now.late, new Set(["urgent"]))).toBe(
    undefined,
  );
});

it("keeps a card whose write is in flight in its place, not late when it comes back", () => {
  const a = card("a", "2026-12-08T06:00:00Z");
  const b = card("b", "2026-12-08T07:00:00Z");
  const c = card("c", "2026-12-08T08:00:00Z");
  const first = pile(null, [a, b, c]);
  const start = first.next as Session;
  // B is decided: its rows are hidden while the write runs.
  const hidden = pile(start, [a, c], undefined, new Set(["b"]));
  expect(hidden.queue.map((x) => x.key)).toEqual(["a", "c"]);
  const during = hidden.next ?? start;
  expect(during.keys).toEqual(["a", "b", "c"]);
  // The write fails: B is back where it was, and not a late arrival.
  const back = pile(during, [a, b, c]);
  expect(back.queue.map((x) => x.key)).toEqual(["a", "b", "c"]);
  expect((back.next ?? during).late).toEqual([]);
  // A's write in flight, then B decided (B on top if it comes back): the
  // held A keeps its slot instead of going behind C.
  const both = rearrange(start.keys, ["b", "c"], new Set(["a"]));
  expect(both).toEqual(["a", "b", "c"]);
  // B went through, A failed: A is back first, as before.
  const failed = pile({ keys: both, late: [] }, [a, c]);
  expect(failed.queue.map((x) => x.key)).toEqual(["a", "c"]);
});
