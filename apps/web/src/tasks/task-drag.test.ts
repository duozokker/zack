import { describe, expect, it, vi } from "vitest";
import {
  type DragTask,
  type DropOp,
  dropVerdict,
  hintText,
  liftable,
  type RunDrop,
  runDrop,
  type TaskDrop,
  taskDragData,
  taskTarget,
} from "./task-drag";

const toasts = vi.hoisted(() => [] as string[]);
const sounds = vi.hoisted(() => [] as string[]);
vi.mock("../settings/sound", () => ({
  playSound: (role: string) => sounds.push(role),
}));
vi.mock("../ui/Toast", () => ({
  toast: (text: string) => toasts.push(text),
}));

const today = "2026-12-09";
const who = { handle: "toni", today };
const task = (fields: Partial<DragTask> = {}): DragTask => ({
  num: 7,
  title: "Angebot schreiben",
  status: "todo",
  assignee: "toni",
  project: "produkt",
  plannedOn: null,
  side: null,
  weight: "hard",
  ...fields,
});
const verdict = (fields: Partial<DragTask>, target: TaskDrop) =>
  dropVerdict(task(fields), target, who);
const column = (status: "backlog" | "todo" | "doing" | "review" | "done") =>
  ({ kind: "status", status, label: status }) as const;
const t = ((key: string, values?: Record<string, unknown>) =>
  `${key}${values ? JSON.stringify(values) : ""}`) as never;

describe("drop to operation", () => {
  it("plans for today on Heute", () => {
    expect(verdict({ status: "backlog" }, { kind: "today" })).toEqual({
      op: { op: "plan", on: today },
    });
    // Unassigned work: todo.plan gives it to the one who plans it.
    expect(
      verdict({ assignee: null, plannedOn: "2026-12-12" }, { kind: "today" }),
    ).toEqual({ op: { op: "plan", on: today } });
    // Yesterday's carry-over moves to today.
    expect(verdict({ plannedOn: "2026-12-08" }, { kind: "today" })).toEqual({
      op: { op: "plan", on: today },
    });
  });

  it("moves to the backlog, the pinboard, a project, a person", () => {
    expect(verdict({ status: "doing" }, { kind: "backlog" })).toEqual({
      op: { op: "backlog" },
    });
    // My own task goes back with task.release.
    expect(verdict({}, { kind: "pinboard" })).toEqual({
      op: { op: "release" },
    });
    // Someone else's task: the same as choosing "nobody" in the picker.
    expect(verdict({ assignee: "mara" }, { kind: "pinboard" })).toEqual({
      op: { op: "assign", assignee: null },
    });
    expect(
      verdict({}, { kind: "project", slug: "tonregal", name: "Tonregal" }),
    ).toEqual({ op: { op: "project", slug: "tonregal" } });
    expect(
      verdict(
        {},
        { kind: "person", handle: "mara", name: "Mara", agent: false },
      ),
    ).toEqual({ op: { op: "assign", assignee: "mara" } });
  });

  it("takes drafts and done work into the Backlog, as the B key does", () => {
    // task.status backlog from a person confirms a draft, reopens done work.
    expect(verdict({ status: "draft" }, { kind: "backlog" })).toEqual({
      op: { op: "backlog" },
    });
    expect(verdict({ status: "done" }, { kind: "backlog" })).toEqual({
      op: { op: "backlog" },
    });
  });

  it("follows the board's column rules", () => {
    expect(verdict({}, column("doing"))).toEqual({
      op: { op: "status", status: "doing", label: "doing" },
    });
    // A draft lands in the column it is dropped on: task.status from a
    // person confirms it and moves it in one write.
    expect(verdict({ status: "draft" }, column("doing"))).toEqual({
      op: { op: "status", status: "doing", label: "doing" },
    });
    // Done completes, as X does: it approves work awaiting approval and,
    // from a person, confirms a draft on the way.
    for (const status of ["review", "draft"] as const)
      expect(verdict({ status }, column("done"))).toEqual({
        op: { op: "complete" },
      });
  });

  it("moves between the Sales and Product sides", () => {
    expect(verdict({ side: null }, { kind: "side", side: "sales" })).toEqual({
      op: { op: "side", side: "sales" },
    });
  });
});

describe("the caption says what the drop does", () => {
  const caption = (fields: Partial<DragTask>, target: TaskDrop) =>
    hintText(t, task(fields), target, verdict(fields, target));

  it("confirms a draft, reopens done work, or names the move", () => {
    expect(caption({ status: "draft" }, { kind: "backlog" })).toBe(
      'taskDrag.confirmTo{"name":"labels.statusBacklog"}',
    );
    expect(caption({ status: "done" }, { kind: "backlog" })).toBe(
      'taskDrag.reopenTo{"name":"labels.statusBacklog"}',
    );
    expect(caption({ status: "draft" }, column("doing"))).toBe(
      'taskDrag.confirmTo{"name":"doing"}',
    );
    expect(caption({ status: "done" }, column("todo"))).toBe(
      'taskDrag.reopenTo{"name":"todo"}',
    );
    expect(caption({}, column("doing"))).toBe(
      'taskDrag.moveTo{"name":"doing"}',
    );
  });
});

describe("targets that stay dark: the drop would change nothing", () => {
  it.each<[Partial<DragTask>, TaskDrop]>([
    [{ status: "todo", plannedOn: today }, { kind: "today" }],
    [{ status: "doing", plannedOn: null }, { kind: "today" }],
    [{ status: "backlog" }, { kind: "backlog" }],
    [{ assignee: null }, { kind: "pinboard" }],
    [
      { project: "tonregal" },
      { kind: "project", slug: "tonregal", name: "Tonregal" },
    ],
    [
      { assignee: "mara" },
      { kind: "person", handle: "mara", name: "Mara", agent: false },
    ],
    [{ status: "doing" }, column("doing")],
    [{ side: null }, { kind: "side", side: "produkt" }],
    [{ status: "trash" }, { kind: "backlog" }],
  ])("%o on %o", (fields, target) => {
    expect(verdict(fields, target)).toBeNull();
  });
});

describe("targets that refuse and say why", () => {
  it.each<[Partial<DragTask>, TaskDrop, string]>([
    [{ status: "draft" }, { kind: "today" }, "taskDrag.approveFirst"],
    [{ status: "done" }, { kind: "today" }, "taskDrag.reopenFirst"],
    [{ status: "review" }, { kind: "today" }, "taskDrag.reviewFirst"],
    // todo.plan keeps the assignee: it would land on their day, not mine.
    [{ assignee: "mara" }, { kind: "today" }, "taskDrag.heldBy"],
    [{ status: "review" }, { kind: "pinboard" }, "taskDrag.reviewFirst"],
    [{ status: "done" }, { kind: "pinboard" }, "taskDrag.reopenFirst"],
    // checkAssignee: hard work needs a person.
    [
      { weight: "hard" },
      { kind: "person", handle: "bot", name: "bot", agent: true },
      "taskDrag.hardNeedsPerson",
    ],
    // task.assign: big work on the pinboard must be claimed by a person.
    [
      { weight: "big", assignee: null },
      { kind: "person", handle: "bot", name: "bot", agent: true },
      "taskDrag.bigNeedsPerson",
    ],
  ])("%o on %o", (fields, target, reason) => {
    expect(verdict(fields, target)).toMatchObject({ refused: { key: reason } });
  });

  it("lets an agent take easy work, and big work someone already holds", () => {
    const bot = {
      kind: "person",
      handle: "bot",
      name: "bot",
      agent: true,
    } as const;
    expect(verdict({ weight: "easy" }, bot)).toEqual({
      op: { op: "assign", assignee: "bot" },
    });
    expect(verdict({ weight: "big", assignee: "toni" }, bot)).toEqual({
      op: { op: "assign", assignee: "bot" },
    });
  });
});

/**
 * Registers targets as `useTaskDrop` does and dispatches a drop the way
 * pragmatic-drag-and-drop does: from the element under the pointer outwards,
 * every target whose `canDrop` agrees is in `dropTargets` (innermost first),
 * and each of them gets `onDrop`.
 */
function board(
  batch?: ReturnType<typeof import("./actions").useTaskActions>["batch"],
  placement?: RunDrop,
) {
  const runs: [DragTask, DropOp][] = [];
  let gate: Promise<unknown> | undefined;
  const target = (drop: TaskDrop) => ({
    element: {} as HTMLElement,
    args: taskTarget(() => ({
      target: drop,
      batch,
      who,
      t,
      run:
        placement ??
        ((task, op) => {
          runs.push([task, op]);
          return gate;
        }),
    })),
  });
  const drop = (
    held: DragTask,
    chain: ReturnType<typeof target>[],
    members?: DragTask[],
    current?: (num: number) => DragTask | undefined,
  ) => {
    const source = {
      data: taskDragData(held, members, current),
      element: {} as HTMLElement,
    };
    const input = { clientX: 0, clientY: 0 };
    const dropTargets = chain.flatMap(({ element, args }) =>
      args.canDrop?.({ source, element, input } as never) === false
        ? []
        : [
            {
              element,
              data: args.getData?.({ source, element, input } as never) ?? {},
              dropEffect: "move" as const,
              isActiveDueToStickiness: false,
            },
          ],
    );
    const location = { current: { dropTargets, input } };
    for (const self of dropTargets)
      chain
        .find(({ element }) => element === self.element)
        ?.args.onDrop?.({ source, location, self } as never);
    return dropTargets.length;
  };
  return {
    runs,
    target,
    drop,
    /** Writes wait until the returned function is called. */
    hold: () => {
      const write = Promise.withResolvers<unknown>();
      gate = write.promise;
      return write.resolve;
    },
  };
}
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("a drop, through the targets it was registered on", () => {
  const toni = {
    kind: "person",
    handle: "toni",
    name: "Toni",
    agent: false,
  } as const;
  const bot = {
    kind: "person",
    handle: "claude-toni",
    name: "claude-toni",
    agent: true,
  } as const;

  it("writes nothing when a task goes back on the agent that holds it, not to the owner around it", async () => {
    const { runs, target, drop } = board();
    const owner = target(toni);
    const line = target(bot);
    // The agent line is innermost and stays in the drop, dark.
    expect(
      drop(task({ assignee: "claude-toni", weight: "easy" }), [line, owner]),
    ).toBe(2);
    await flush();
    expect(runs).toEqual([]);
  });

  it("writes the innermost target's operation once", async () => {
    const { runs, target, drop } = board();
    drop(task({ assignee: "mara", weight: "easy" }), [
      target(bot),
      target(toni),
    ]);
    await flush();
    expect(runs.map(([, op]) => op)).toEqual([
      { op: "assign", assignee: "claude-toni" },
    ]);
  });

  it("writes nothing on a refusing target and says why", async () => {
    const { runs, target, drop } = board();
    toasts.length = 0;
    drop(task({ status: "review" }), [target({ kind: "today" })]);
    await flush();
    expect(runs).toEqual([]);
    expect(toasts).toEqual(["taskDrag.reviewFirst"]);
  });

  it("keeps a task whose drop is saving from being lifted until the write settles", async () => {
    const { runs, target, drop, hold } = board();
    const release = hold();
    const held = task({ status: "todo" });
    drop(held, [target(column("doing"))]);
    expect(liftable(held.num)).toBe(false);
    release();
    await flush();
    expect(liftable(held.num)).toBe(true);
    // Lifted again, it carries the saved task: In progress stays dark.
    drop({ ...held, status: "doing" }, [target(column("doing"))]);
    await flush();
    expect(runs.map(([, op]) => op)).toEqual([
      { op: "status", status: "doing", label: "doing" },
    ]);
  });
});

describe("the drop sound is made where a drop lands", () => {
  const saved = { num: 7 };

  it("sounds once the write has saved, not before", async () => {
    const { target, drop, hold } = board();
    sounds.length = 0;
    const release = hold();
    drop(task({ status: "todo" }), [target(column("doing"))]);
    await flush();
    expect(sounds).toEqual([]);
    release(saved);
    await flush();
    expect(sounds).toEqual(["drop"]);
  });

  it("stays silent when the write failed, the drop was refused or inert", async () => {
    const { target, drop, hold } = board();
    sounds.length = 0;
    // A quiet action resolves undefined when its write failed.
    hold()(undefined);
    drop(task({ status: "todo" }), [target(column("doing"))]);
    drop(task({ status: "review" }), [target({ kind: "today" })]);
    drop(task({ status: "todo" }), [target(column("todo"))]);
    await flush();
    expect(sounds).toEqual([]);
  });

  it("leaves a completing drop to the complete sound", async () => {
    const { target, drop, hold } = board();
    sounds.length = 0;
    hold()(saved);
    drop(task({ status: "doing" }), [target(column("done"))]);
    await flush();
    expect(sounds).toEqual([]);
  });

  it("sounds for a side move that saved, not for one that did not start", async () => {
    const { target, drop, hold } = board();
    sounds.length = 0;
    // The side move's promise resolves void on success.
    hold()(undefined);
    drop(task({ side: "produkt" }), [target({ kind: "side", side: "sales" })]);
    await flush();
    expect(sounds).toEqual(["drop"]);
    sounds.length = 0;
    // No promise: the page refused or was busy.
    const idle = board();
    idle.drop(task({ side: "produkt" }), [
      idle.target({ kind: "side", side: "sales" }),
    ]);
    await flush();
    expect(sounds).toEqual([]);
  });
});

describe("runDrop: each operation calls its action with these arguments", () => {
  const actions = () => ({
    plan: vi.fn(async () => undefined),
    toBacklog: vi.fn(async () => undefined),
    release: vi.fn(async () => undefined),
    assign: vi.fn(async () => undefined),
    update: vi.fn(async () => undefined),
    complete: vi.fn(async () => undefined),
    setStatus: vi.fn(async () => undefined),
  });

  it.each<[Exclude<DropOp, { op: "side" }>, string, unknown[]]>([
    [{ op: "plan", on: today }, "plan", [today]],
    [{ op: "assign", assignee: "mara" }, "assign", ["mara"]],
    [{ op: "assign", assignee: null }, "assign", [null]],
    [
      { op: "project", slug: "tonregal" },
      "update",
      [
        { project: "tonregal" },
        { undoLabel: 'taskDrag.movedToProject{"name":"Tonregal"}' },
      ],
    ],
    [
      { op: "status", status: "doing", label: "In progress" },
      "setStatus",
      ["doing", 'webViews.movedTo{"column":"In progress"}'],
    ],
  ])("%o calls %s", async (op, name, args) => {
    const fake = actions();
    const card = task();
    await runDrop(fake, card, op, { t, projectName: () => "Tonregal" });
    const calls = Object.entries(fake).filter(([, fn]) => fn.mock.calls.length);
    expect(calls.map(([key]) => key)).toEqual([name]);
    expect(fake[name as keyof typeof fake].mock.calls[0]).toEqual([
      card,
      ...args,
    ]);
  });
});

it("drops a set as one batch even when its leading task is already there", async () => {
  const send = vi.fn(async (jobs: import("./batch").TaskJob[]) => {
    expect(jobs.map((job) => job.step()).filter(Boolean)).toEqual([
      { name: "task.status", input: { id: 12, status: "doing" } },
    ]);
    return [12];
  });
  const { drop, target, runs } = board(send);
  const lead = task({ status: "doing" });
  drop(lead, [target(column("doing"))], [lead, task({ num: 12 })]);
  await flush();
  expect(send).toHaveBeenCalledOnce();
  expect(runs).toEqual([]);
});

it.each<TaskDrop>([
  column("done"),
  { kind: "side", side: "sales", newestFirst: true },
])(
  "preserves the source order in a newest-first destination %o",
  async (destination) => {
    const source = [15, 9, 12].map((num) => task({ num }));
    const newest: number[] = [];
    const { target, drop } = board(
      async (jobs) => {
        for (const job of jobs) if (job.step()) newest.unshift(job.num);
        return newest;
      },
      (_task, _op, write) => write?.(),
    );
    const before = sounds.length;
    drop(source[1], [target(destination)], source);
    await flush();
    expect(newest).toEqual([15, 9, 12]);
    if (destination.kind === "side")
      expect(sounds.slice(before)).toEqual(["drop"]);
  },
);

it("refuses a member trashed after lift and writes the remaining board move", async () => {
  const members = [7, 12].map((num) => task({ num }));
  const current = [task({ num: 7, status: "trash" }), members[1]];
  const send = vi.fn(async (jobs: import("./batch").TaskJob[]) => {
    expect(jobs[0].step).toThrow("desktopApi.taskChanged");
    expect(jobs[0].num).toBe(7);
    expect(jobs[1].step()).toEqual({
      name: "task.status",
      input: { id: 12, status: "doing" },
    });
    return [12];
  });
  const { target, drop } = board(send);
  drop(members[0], [target(column("doing"))], members, (id) =>
    current.find((t) => t.num === id),
  );
  await flush();
  expect(send).toHaveBeenCalledOnce();
});

it("uses the project placement runner for disjoint sets and checks every member lock", async () => {
  const gate = Promise.withResolvers<number[]>();
  let pending = false;
  const send = vi.fn(() => gate.promise);
  const place = vi.fn((_task, _op, write) => {
    if (pending) return;
    pending = true;
    return write().finally(() => {
      pending = false;
    });
  });
  const { target, drop } = board(send, place);
  const side = target({ kind: "side", side: "sales" });
  const move = (...ids: number[]) => {
    const members = ids.map((num) => task({ num }));
    drop(members[0], [side], members);
  };
  move(7, 9);
  move(10, 9);
  expect(place).toHaveBeenCalledTimes(1);
  move(11, 12);
  expect(place).toHaveBeenCalledTimes(2);
  expect(send).toHaveBeenCalledOnce();
  gate.resolve([7, 9]);
  await flush();
  move(11, 12);
  expect(send).toHaveBeenCalledTimes(2);
  await flush();
});
