import { expect, it } from "vitest";
import type { Card, CardOption } from "../contract";
import type { InboxItem } from "../model";
import { keepOf } from "../Noted";
import { asRecord, linkedRow, rowCardKey } from "./request.card";

type Row = NonNullable<Parameters<typeof linkedRow>[2]>;
const request = (extra: Partial<Row>) =>
  ({
    id: "k1",
    state: "pending",
    createdAt: "2026-12-09T08:00:00Z",
    closedAt: null,
    stoppedAt: null,
    prompt: null,
    asksYou: true,
    question: { question: "Schlüssel für die Zahlungen freigeben?" },
    approval: { review: { batch: "b1", stage: "person", keys: ["LIVE_KEY"] } },
    ...extra,
  }) as unknown as Row;

it("draws an open key request a link points at as its own card, also past the loaded rows", () => {
  // Not among the 200 loaded rows: the card is still the one to answer.
  const row = linkedRow("k1", [], request({}));
  expect(row).toMatchObject({
    card: "request:k1",
    requestId: "k1",
    role: "blocker",
  });
  // Among them: the row the Inbox has is drawn, nothing is added.
  const loaded = { requestId: "k1", card: "request:k1" } as InboxItem;
  expect(linkedRow("k1", [loaded], request({}))).toBeUndefined();
  // Settled, or open but asking someone else (the sending owner of a
  // hand-over reads it): the read-only card, never one to answer.
  expect(
    linkedRow("k1", [], request({ state: "answered", asksYou: false })),
  ).toBeUndefined();
  expect(linkedRow("k1", [], request({ asksYou: false }))).toBeUndefined();
});

it("opens a link that does not ask the viewer read-only, and leaves its row under Notiert", () => {
  const item = { requestId: "k1", card: "request:k1" } as InboxItem;
  // A takeover past its deadline with its row not yet cleared: the link's
  // card is the read-only one (`request:k1`); the row's card is another.
  expect(rowCardKey(item, "k1", request({ asksYou: false }))).toBe(
    "noted:request:k1",
  );
  // One that asks the viewer is answered on its ordinary card.
  expect(rowCardKey(item, "k1", request({}))).toBe("request:k1");
  // Without a link, or before the request is loaded, the row's own card.
  expect(rowCardKey(item, undefined, request({ asksYou: false }))).toBe(
    "request:k1",
  );
  expect(rowCardKey(item, "k1", undefined)).toBe("request:k1");
  expect(rowCardKey(item, "k2", request({ asksYou: false }))).toBe(
    "request:k1",
  );
});

it("gives a request card that does not wait one action, Gesehen, everywhere", () => {
  const sent: string[] = [];
  const answer = (label: string): CardOption => ({
    label,
    tone: "primary",
    swipe: "right",
    run: async () => void sent.push(label),
  });
  const seen: CardOption = { label: "Gesehen", run: async () => void 0 };
  // An expired recovery under Notiert: its recommended answer was still on it.
  const card = {
    key: "request:k1",
    type: "request",
    at: "2026-12-09T08:00:00Z",
    eyebrow: "Verlorener Lauf",
    title: "Lauf verloren",
    waiting: "@claude-toni",
    question: true,
    options: [answer("Selbst übernehmen"), answer("Abbrechen")],
    replies: [{ label: "Antworten", run: async () => void 0 }],
    items: [{ requestId: "k1", card: "request:k1", role: "blocker" }],
  } as unknown as Card;
  const record = asRecord(card, seen);
  expect(record.options).toEqual([seen]);
  expect(record.replies).toBeUndefined();
  expect(record.waiting).toBeUndefined();
  expect(record.items.every((item) => item.role === "record")).toBe(true);
  // "Alle abhaken" and the row's key run the card's one action.
  expect(keepOf(record)).toBe(seen);
  expect(sent).toEqual([]);
});
