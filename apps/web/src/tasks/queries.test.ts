import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { opKey } from "../lib/api";
import type { TaskCard } from "./model";
import { patchTaskCache } from "./queries";

const card = (num: number, fields: Partial<TaskCard> = {}) =>
  ({
    num,
    title: `Z-${num}`,
    status: "todo",
    assignee: "toni",
    project: null,
    priority: "normal",
    weight: "easy",
    tags: [],
    blocker: null,
    creatorKind: "human",
    trashedAt: null,
    ...fields,
  }) as unknown as TaskCard;

const board = () => {
  const client = new QueryClient();
  const all = opKey("task.list", {});
  const doing = opKey("task.list", { status: "doing" });
  client.setQueryData(all, [card(1), card(2), card(3)]);
  client.setQueryData(doing, [] as TaskCard[]);
  const rows = (key: typeof all) =>
    (client.getQueryData<TaskCard[]>(key) ?? []).map(
      (row) => `${row.num}:${row.status}`,
    );
  return { client, all, doing, rows };
};

describe("patchTaskCache: a failed write takes back its change only while it is the latest", () => {
  it("keeps another card's change made while the first write was out", () => {
    const { client, all, doing, rows } = board();
    const undoFirst = patchTaskCache(client, 1, { status: "doing" }, "toni");
    patchTaskCache(client, 2, { status: "doing" }, "toni");
    expect(rows(all)).toEqual(["1:doing", "2:doing", "3:todo"]);
    // The first write failed.
    undoFirst();
    expect(rows(all)).toEqual(["1:todo", "2:doing", "3:todo"]);
    // The list the first card had not entered keeps the second card only.
    expect(rows(doing)).toEqual([]);
  });

  it("with no later patch, restores the status and puts the row back in its place", () => {
    const { client, all, rows } = board();
    const open = opKey("task.list", { statuses: ["todo"] });
    client.setQueryData(open, [card(1), card(2), card(3)]);
    const undo = patchTaskCache(client, 2, { status: "backlog" }, "toni");
    patchTaskCache(client, 3, { status: "backlog" }, "toni");
    expect(rows(open)).toEqual(["1:todo"]);
    undo();
    expect(rows(open)).toEqual(["1:todo", "2:todo"]);
    expect(rows(all)).toEqual(["1:todo", "2:todo", "3:backlog"]);
  });

  it("after a later title edit, leaves the cache alone and refetches the lists", () => {
    const { client, all } = board();
    const undo = patchTaskCache(client, 1, { status: "doing" }, "toni");
    patchTaskCache(client, 1, { title: "Renamed" }, "toni");
    undo();
    expect(client.getQueryData<TaskCard[]>(all)?.[0]).toMatchObject({
      status: "doing",
      title: "Renamed",
    });
    expect(client.getQueryState(all)?.isInvalidated).toBe(true);
  });

  it("after a later completion, does not bring the card back", () => {
    const { client, rows } = board();
    const open = opKey("task.list", { statuses: ["todo", "doing"] });
    client.setQueryData(open, [card(1), card(2)]);
    const undo = patchTaskCache(client, 1, { status: "doing" }, "toni");
    patchTaskCache(client, 1, { status: "done" }, "toni");
    undo();
    expect(rows(open)).toEqual(["2:todo"]);
  });

  it("takes back the detail's patched fields only", () => {
    const { client } = board();
    const key = opKey("task.get", { id: 1 });
    client.setQueryData(key, { ...card(1), body: "before" });
    const undo = patchTaskCache(client, 1, { status: "doing" }, "toni");
    client.setQueryData(key, (detail: object) => ({
      ...detail,
      body: "edited",
    }));
    undo();
    expect(client.getQueryData(key)).toMatchObject({
      status: "todo",
      body: "edited",
    });
  });
});
