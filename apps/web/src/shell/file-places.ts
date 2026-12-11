import { type ReactNode, useEffect, useRef } from "react";

/**
 * Where a file dropped from the desktop goes. A place is an element marked
 * `data-file-drop="<name>"`; a mounted component claims the name with
 * `useFileTaker`. The page area is `<main data-file-drop="page">` and belongs
 * to whichever page claims "page" (Today and Meetings take transcripts, Keys
 * takes `.env` files). The wiki editor takes its files itself and never lets
 * the drop through. A file dropped anywhere else is refused with one
 * sentence: nothing opens or closes, so text typed there stays as it is.
 */
export type FileTaker = {
  take: (files: File[]) => void;
  /** Shown over the page while files hover the place; a place with its own drop zone leaves it out. */
  hint?: { icon: ReactNode; title: string; detail: string };
};

const takers = new Map<string, FileTaker>();

/** Claims `place` until the returned release runs. */
export function claimFiles(place: string, taker: FileTaker) {
  takers.set(place, taker);
  return () => {
    if (takers.get(place) === taker) takers.delete(place);
  };
}

/**
 * Claims `place` while the calling component is mounted and `taker` is
 * given; without one (a dialog that is saving), drops there are refused.
 */
export function useFileTaker(place: string, taker: FileTaker | null) {
  const latest = useRef(taker);
  useEffect(() => {
    latest.current = taker;
  });
  const claimed = taker !== null;
  useEffect(
    () =>
      claimed
        ? claimFiles(place, {
            take: (files) => latest.current?.take(files),
            get hint() {
              return latest.current?.hint;
            },
          })
        : undefined,
    [place, claimed],
  );
}

/**
 * The nearest marked place around a drop target. A dialog whose body is a
 * place is that place as a whole, its title and description included.
 */
export function placeOf(target: EventTarget | null): string | null {
  const element = target as Partial<Element> | null;
  const marked =
    element?.closest?.("[data-file-drop]") ??
    element?.closest?.('[role="dialog"]')?.querySelector("[data-file-drop]");
  return marked?.getAttribute("data-file-drop") ?? null;
}

/**
 * The text of a dropped file, or null when the browser cannot read it (the
 * file was moved or is unreadable). Nothing of the failure is shown.
 */
export const readDropped = (file: File) =>
  file.text().catch(() => null as string | null);

/** Who takes files dropped on `target`, if anyone. */
export function takerAt(target: EventTarget | null) {
  const place = placeOf(target);
  return place ? takers.get(place) : undefined;
}

export const carriesFiles = (event: Pick<DragEvent, "dataTransfer">) =>
  event.dataTransfer?.types.includes("Files") ?? false;

/**
 * A drop that reached the window: the browser must not open the file, and
 * the files go to the place under the pointer or are refused.
 */
export function routeFileDrop(
  event: Pick<DragEvent, "target" | "dataTransfer" | "preventDefault">,
  refuse: () => void,
) {
  if (!carriesFiles(event)) return;
  event.preventDefault();
  const files = Array.from(event.dataTransfer?.files ?? []);
  if (!files.length) return;
  const taker = takerAt(event.target);
  if (taker) taker.take(files);
  else refuse();
}
