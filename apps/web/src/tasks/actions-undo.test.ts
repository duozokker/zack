import { expect, it, vi } from "vitest";
import { ApiError } from "../lib/api";
import { useTaskActions } from "./actions";

const { send, notify, refresh } = vi.hoisted(() => ({
  send: vi.fn(),
  notify: vi.fn(),
  refresh: vi.fn(),
}));
vi.mock("react", async (original) => ({
  ...(await original<typeof import("react")>()),
  useMemo: (make: () => unknown) => make(),
}));
vi.mock("@tanstack/react-query", () => ({
  useMutation: () => ({ mutateAsync: send }),
  useQueryClient: () => ({
    invalidateQueries: refresh,
    cancelQueries: vi.fn(),
  }),
}));
vi.mock("../shell/data", () => ({ useMe: () => ({ handle: "toni" }) }));
vi.mock("../i18n", () => ({
  useT: () => (key: string) => key,
  useLanguage: () => "en",
}));
vi.mock("../settings/sound", () => ({ playSound: vi.fn() }));
vi.mock("../lib/api", () => ({
  ApiError: class extends Error {
    constructor(
      public code: string,
      message: string,
    ) {
      super(message);
    }
  },
  errorText: String,
  opKey: () => [],
}));
vi.mock("../ui/Toast", () => ({
  undoToast: notify,
  toast: Object.assign(vi.fn(), { dismiss: vi.fn(), error: vi.fn() }),
}));

it("can retry an older toast after undoing an overlapping plan, without reverting a successful event twice", async () => {
  const events = new Map<number, string[]>();
  const reverted: string[] = [];
  let revision = 0;
  send.mockImplementation(async ({ name, input }) => {
    if (name === "todo.plan") {
      const id = String(++revision);
      events.set(input.id, [...(events.get(input.id) ?? []), id]);
      return { events: [id] };
    }
    const task = [...events.values()].find((ids) => ids.includes(input.id));
    if (!task || task.at(-1) !== input.id) throw new Error("superseded");
    task.pop();
    reverted.push(input.id);
    return { events: [] };
  });
  const actions = useTaskActions();
  const plan = (nums: number[], on: string) =>
    actions.batch(
      nums.map((num) => ({
        num,
        step: () => ({ name: "todo.plan", input: { id: num, on } }),
      })),
    );
  await plan([1, 2, 3], "2026-12-10");
  await plan([2, 4], "2026-12-11");
  notify.mock.calls[0][1]();
  await vi.waitFor(() => expect(reverted).toContain("3"));
  await vi.waitFor(() => expect(notify.mock.calls.at(-1)?.[2]).toBe(false));
  notify.mock.calls[1][1]();
  await vi.waitFor(() => expect(reverted).toContain("4"));
  actions.undo();
  await vi.waitFor(() =>
    expect(reverted.toSorted()).toEqual(["1", "2", "3", "4", "5"]),
  );
});

it("keyboard Undo advances past a forbidden receipt", async () => {
  const reverted: string[] = [];
  send.mockImplementation(async ({ name, input }) => {
    if (name !== "history.revert") return { events: [String(input.id)] };
    reverted.push(input.id);
    if (input.id === "2") throw new ApiError("forbidden", "Denied");
    return { events: [] };
  });
  const a = useTaskActions();
  for (const num of [1, 2])
    await a.batch([
      {
        num,
        step: () => ({ name: "todo.plan", input: { id: num, on: null } }),
      },
    ]);
  a.undo();
  await vi.waitFor(() => expect(reverted).toEqual(["2"]));
  a.undo();
  await vi.waitFor(() => expect(reverted).toEqual(["2", "1"]));
});
