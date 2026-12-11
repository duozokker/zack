import { afterEach, expect, it, vi } from "vitest";
import { claimFiles, routeFileDrop } from "./file-places";

/** A drop target: `marked` is its nearest `data-file-drop`, `dialog` the place inside its dialog. */
function target(marked: string | null, dialog: string | null = null) {
  const place = (name: string | null) => name && { getAttribute: () => name };
  return {
    closest: (selector: string) =>
      selector === "[data-file-drop]"
        ? place(marked)
        : dialog && { querySelector: () => place(dialog) },
  } as unknown as EventTarget;
}

const file = new File(["notes"], "notes.txt", { type: "text/plain" });
const drop = (on: EventTarget) => ({
  target: on,
  dataTransfer: { types: ["Files"], files: [file] } as unknown as DataTransfer,
  preventDefault: vi.fn(),
});

const releases: (() => void)[] = [];
const claim = (place: string) => {
  const take = vi.fn();
  releases.push(claimFiles(place, { take }));
  return take;
};
afterEach(() => {
  for (const release of releases.splice(0)) release();
});

it("gives a drop to the place under it, a dialog's title included", () => {
  const page = claim("page");
  const keys = claim("add-keys");
  const refuse = vi.fn();
  routeFileDrop(drop(target("page")), refuse);
  routeFileDrop(drop(target(null, "add-keys")), refuse);
  expect(page).toHaveBeenCalledExactlyOnceWith([file]);
  expect(keys).toHaveBeenCalledExactlyOnceWith([file]);
  expect(refuse).not.toHaveBeenCalled();
});

it("refuses a drop outside every place, such as on the task panel", () => {
  const page = claim("page");
  const refuse = vi.fn();
  const event = drop(target(null));
  routeFileDrop(event, refuse);
  expect(refuse).toHaveBeenCalledOnce();
  expect(event.preventDefault).toHaveBeenCalled();
  expect(page).not.toHaveBeenCalled();
});

it("refuses a place nobody claims", () => {
  const refuse = vi.fn();
  claimFiles("page", { take: vi.fn() })();
  routeFileDrop(drop(target("page")), refuse);
  expect(refuse).toHaveBeenCalledOnce();
});
