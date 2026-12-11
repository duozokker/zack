import { useEffect, useState } from "react";
import { useT } from "../i18n";
import { playSound } from "../settings/sound";
import { cx } from "../ui/cx";
import { toast } from "../ui/Toast";
import { useAreaOn } from "./areas";
import {
  carriesFiles,
  type FileTaker,
  routeFileDrop,
  takerAt,
} from "./file-places";

/**
 * The window's file drops (see `file-places.ts`): the hint over a place that
 * takes files, and the one-sentence refusal everywhere else.
 */
export function FileDrops() {
  const t = useT();
  const wiki = useAreaOn("wiki");
  const [hint, setHint] = useState<FileTaker["hint"]>();
  const [shown, setShown] = useState<FileTaker["hint"]>();
  if (hint && hint !== shown) setShown(hint);

  useEffect(() => {
    let depth = 0;
    const show = (event: DragEvent) => setHint(takerAt(event.target)?.hint);
    const enter = (event: DragEvent) => {
      if (!carriesFiles(event)) return;
      depth++;
      show(event);
    };
    const over = (event: DragEvent) => {
      if (!carriesFiles(event)) return;
      // Without this the browser would open the dropped file instead.
      event.preventDefault();
      show(event);
    };
    const leave = (event: DragEvent) => {
      if (!carriesFiles(event)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0) setHint(undefined);
    };
    const drop = (event: DragEvent) => {
      depth = 0;
      setHint(undefined);
      routeFileDrop(event, () => {
        playSound("error");
        toast.error(t("fileDrop.refused", { wiki: wiki ? "on" : "off" }));
      });
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, [t, wiki]);

  return (
    <div
      aria-hidden="true"
      className={cx(
        "pointer-events-none fixed inset-0 z-[60] flex items-center justify-center bg-scrim/55 transition-opacity duration-150 ease-[var(--ease-out)]",
        hint ? "opacity-100" : "opacity-0",
      )}
    >
      <div
        className={cx(
          "glass-sheet rim flex max-w-[min(520px,calc(100vw-32px))] flex-col items-center gap-2 rounded-[28px] px-14 py-10 text-center shadow-[0_0_0_2px_var(--color-strom),0_0_60px_rgb(111_157_255/0.35)] transition-transform duration-200 ease-[var(--ease-out)]",
          hint ? "scale-100" : "scale-[0.97]",
        )}
      >
        {shown?.icon}
        <p className="text-panel font-semibold text-text">{shown?.title}</p>
        <p className="text-body text-text-2">{shown?.detail}</p>
      </div>
    </div>
  );
}
