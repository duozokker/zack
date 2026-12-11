import { describe, expect, it } from "vitest";
import { groupBursts, type InboxRole } from "../src/inbox-cards.ts";

type Row = {
  id: string;
  kind: string;
  task: number;
  from: string;
  sourceId: string | null;
  createdAt: string;
  card: string;
  role: InboxRole;
};
const at = (minutes: number) =>
  new Date(Date.UTC(2026, 11, 8, 18, 0) + minutes * 60_000).toISOString();
let n = 0;
const draft = (minutes: number, over: Partial<Row> = {}): Row => {
  n += 1;
  return {
    id: `row-${n}`,
    kind: "draft",
    task: n,
    from: "agent-a",
    sourceId: null,
    createdAt: at(minutes),
    card: `task:${n}`,
    role: "blocker",
    ...over,
  };
};
const cards = (rows: Row[]) => new Set(groupBursts(rows).map((r) => r.card));

describe("burst grouping", () => {
  it("makes one card of drafts one agent made in one stream", () => {
    const rows = Array.from({ length: 47 }, (_, i) => draft(i));
    expect(cards(rows).size).toBe(1);
  });
  it("keeps a single draft an ordinary card", () => {
    const [row] = [draft(0)];
    expect(groupBursts([row])[0].card).toBe(row.card);
  });
  it("splits at a pause and at a stream of hours", () => {
    const pause = [draft(0), draft(5), draft(60), draft(65)];
    expect(cards(pause).size).toBe(2);
    const long = Array.from({ length: 30 }, (_, i) => draft(i * 10));
    expect(cards(long).size).toBe(3);
  });
  it("never glues two agents or records together", () => {
    const rows = [
      draft(0),
      draft(1),
      draft(2, { from: "agent-b" }),
      draft(3, { from: "agent-b" }),
      draft(4, { role: "record" }),
      draft(5, { role: "record" }),
    ];
    const out = groupBursts(rows);
    expect(new Set(out.slice(0, 2).map((r) => r.card)).size).toBe(1);
    expect(out[0].card).not.toBe(out[2].card);
    expect(out[4].card).toBe(rows[4].card);
  });
  it("groups the rows of one source however far apart", () => {
    const rows = [
      draft(0, { sourceId: "s1" }),
      draft(600, { sourceId: "s1" }),
      draft(1, { sourceId: "s2" }),
    ];
    const out = groupBursts(rows);
    expect(out[0].card).toBe(out[1].card);
    expect(out[0].card).toBe("burst:agent-a:source:s1");
    expect(out[2].card).toBe(rows[2].card);
  });
  it("keeps a stream's card key when its latest drafts join", () => {
    const rows = [draft(0), draft(2), draft(4)];
    const key = groupBursts(rows)[0].card;
    const more = [...rows, draft(6), draft(8)];
    expect(groupBursts(more)[0].card).toBe(key);
  });
});
