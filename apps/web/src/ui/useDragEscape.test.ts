import { describe, expect, it, vi } from "vitest";
import { watchDragEscape } from "./useDragEscape";

type Fake = Record<string, unknown> & {
  type: string;
  prevented?: boolean;
  stopped?: boolean;
};
type Listener = (event: Fake) => void;
/**
 * A window stand-in. Node's EventTarget does not remove capture listeners
 * the way browsers do.
 */
class View {
  listeners: [string, Listener][] = [];
  addEventListener(type: string, fn: Listener) {
    this.listeners.push([type, fn]);
  }
  removeEventListener(type: string, fn: Listener) {
    this.listeners = this.listeners.filter(([t, f]) => t !== type || f !== fn);
  }
  send(type: string, extra: Record<string, unknown> = {}) {
    const event: Fake = {
      type,
      ...extra,
      preventDefault: () => (event.prevented = true),
      stopImmediatePropagation: () => (event.stopped = true),
    };
    for (const entry of [...this.listeners]) {
      if (entry[0] !== type || !this.listeners.includes(entry)) continue;
      entry[1](event);
      if (event.stopped) break;
    }
    return event;
  }
}

function setup() {
  const view = new View();
  const captured = new Set([7]);
  const target = {
    hasPointerCapture: (id: number) => captured.has(id),
    releasePointerCapture: vi.fn((id: number) => captured.delete(id)),
  };
  const cancel = vi.fn();
  const stop = watchDragEscape(
    view as unknown as EventTarget,
    target,
    7,
    cancel,
  );
  return { view, target, cancel, stop };
}

describe("watchDragEscape", () => {
  it("cancels the drag once on Escape, releases the pointer and stops the key there", () => {
    const { view, target, cancel } = setup();
    const other = vi.fn();
    view.addEventListener("keydown", other);
    const first = view.send("keydown", { key: "Escape" });
    view.send("keydown", { key: "Escape" });
    expect(cancel).toHaveBeenCalledOnce();
    expect(target.releasePointerCapture).toHaveBeenCalledWith(7);
    expect(first.prevented).toBe(true);
    expect(other).toHaveBeenCalledOnce(); // only the second Escape
  });

  it("swallows only the cancelled pointer's own release click", () => {
    const { view } = setup();
    view.send("keydown", { key: "Escape" });
    expect(view.send("click", { pointerId: -1 }).prevented).toBeUndefined(); // keyboard
    view.send("pointerup", { pointerId: 7 });
    expect(view.send("click", { pointerId: 9 }).prevented).toBeUndefined(); // another pointer
    expect(view.send("click", { detail: 0 }).prevented).toBeUndefined(); // Enter, no pointer id
    expect(view.send("click", { pointerId: 7 }).prevented).toBe(true);
    expect(view.send("click", { pointerId: 7 }).prevented).toBeUndefined();
    expect(view.listeners).toEqual([]);
  });

  it("drops the click guard on the next press", () => {
    const { view } = setup();
    view.send("keydown", { key: "Escape" });
    view.send("pointerup", { pointerId: 7 });
    view.send("pointerdown", { pointerId: 7 });
    expect(view.listeners).toEqual([]);
  });

  it("ignores other keys and ends on a release without Escape", () => {
    const { view, cancel } = setup();
    view.send("keydown", { key: "Enter" });
    view.send("pointerup", { pointerId: 9 });
    view.send("pointerup", { pointerId: 7 });
    expect(view.listeners).toEqual([]);
    expect(cancel).not.toHaveBeenCalled();
  });

  type Setup = ReturnType<typeof setup>;
  it.each([
    [
      "the window loses focus",
      (s: Setup) => s.view.send("blur", { target: s.view }),
    ],
    [
      "the pointer is cancelled",
      (s: Setup) => s.view.send("pointercancel", { pointerId: 7 }),
    ],
    ["its owner stops it", (s: Setup) => s.stop()],
  ])("leaves nothing behind when %s", (_, end) => {
    const s = setup();
    s.view.send("keydown", { key: "Escape" });
    s.view.send("blur", { target: {} }); // a field's blur is not the window's
    expect(s.view.listeners).not.toEqual([]);
    end(s);
    expect(s.view.listeners).toEqual([]);
  });
});
