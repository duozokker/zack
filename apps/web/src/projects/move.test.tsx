import {
  QueryClient,
  QueryClientProvider,
  QueryObserver,
} from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { shellQueries } from "../shell/data";
import type { Project } from "../tasks/model";
import { undoVisibleToast } from "../ui/Toast";
import { useProjectActions } from "./data";
import { canLiftProject, undoWhileSaving } from "./placement";

const { update, revert } = vi.hoisted(() => ({
  update: vi.fn(),
  revert: vi.fn(),
}));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  opWithEvents: update,
  op: revert,
}));

vi.mock("sonner", () => ({
  toast: Object.assign(vi.fn(), { dismiss: vi.fn(), error: vi.fn() }),
}));
const ready = vi.fn<(actions: ReturnType<typeof useProjectActions>) => void>();
function Capture() {
  ready(useProjectActions());
  return null;
}
function setup() {
  update.mockReset();
  revert.mockReset();
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  const key = shellQueries.projects.queryKey;
  const before = ["a", "b", "c"].map(
    (slug) =>
      ({
        id: slug,
        slug,
        name: slug,
        tier: "firma",
        parentId: null,
      }) as Project,
  );
  client.setQueryData(key, before);
  ready.mockClear();
  renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <Capture />
    </QueryClientProvider>,
  );
  return { client, key, before, move: ready.mock.calls[0][0].move };
}

it("restores the snapshot when both the placement write and project list refetch fail", async () => {
  const { client, key, before, move } = setup();
  const refetch = vi.fn().mockRejectedValue(new Error("offline"));
  const observer = new QueryObserver(client, {
    queryKey: key,
    queryFn: refetch,
  });
  const unsubscribe = observer.subscribe(() => {});
  const write = Promise.withResolvers<never>();
  update.mockReturnValue(write.promise);
  const pending = move("a", "b", "inside");
  await vi.waitFor(() =>
    expect(
      client.getQueryData<Project[]>(key)?.find((p) => p.id === "a")?.parentId,
    ).toBe("b"),
  );
  write.reject(new Error("offline"));
  await pending;
  await vi.waitFor(() =>
    expect(observer.getCurrentResult().isError).toBe(true),
  );
  expect(refetch).toHaveBeenCalledOnce();
  expect(client.getQueryData(key)).toEqual(before);
  unsubscribe();
});

it("undo during a successful move waits and reverts its events under the lock", async () => {
  const { move } = setup();
  const write = Promise.withResolvers<{ events: string[] }>();
  const inverse = Promise.withResolvers<void>();
  update.mockReturnValue(write.promise);
  revert.mockReturnValue(inverse.promise);
  const pending = move("a", "b", "inside");
  expect(undoWhileSaving()).toBe(true);
  expect(revert).not.toHaveBeenCalled();
  write.resolve({ events: ["new"] });
  await pending;
  expect(revert).toHaveBeenCalledWith("history.revert", { id: "new" });
  expect(canLiftProject("c")).toBe(false);
  inverse.resolve();
  await vi.waitFor(() => expect(canLiftProject("c")).toBe(true));
});

it("undo during a rejected move leaves the prior successful move available", async () => {
  const { move } = setup();
  update.mockResolvedValueOnce({ events: ["first"] });
  await move("a", "b", "inside");
  update.mockRejectedValueOnce(new Error("offline"));
  const pending = move("c", "b", "inside");
  expect(undoWhileSaving()).toBe(true);
  await pending;
  expect(revert).not.toHaveBeenCalled();
  expect(undoVisibleToast()).toBe(true);
  expect(revert).toHaveBeenCalledWith("history.revert", { id: "first" });
  await vi.waitFor(() => expect(canLiftProject("c")).toBe(true));
});

it("an earlier move's own Undo takes its turn after the move being written", async () => {
  const { move } = setup();
  update.mockResolvedValueOnce({ events: ["first"] });
  await move("a", "b", "inside");
  const write = Promise.withResolvers<{ events: string[] }>();
  update.mockReturnValueOnce(write.promise);
  const pending = move("c", "b", "inside");
  expect(undoVisibleToast()).toBe(true); // the first move's toast
  await Promise.resolve();
  expect(revert).not.toHaveBeenCalled();
  write.resolve({ events: [] });
  await pending;
  await vi.waitFor(() =>
    expect(revert).toHaveBeenCalledWith("history.revert", { id: "first" }),
  );
  await vi.waitFor(() => expect(canLiftProject("c")).toBe(true));
});
