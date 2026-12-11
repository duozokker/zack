import { useEffect, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, op } from "../lib/api";
import { uploadFile } from "../lib/upload";
import { cx } from "../ui/cx";
import { IconMic } from "../ui/icons";
import { toast } from "../ui/Toast";
import { useVoiceRecorder } from "./VoiceRecorder";

/**
 * Puts dictated text where the caret is (or over the selection), with one
 * space on each side where words would otherwise run together.
 */
export function insertDictation(
  value: string,
  text: string,
  start = value.length,
  end = start,
) {
  const words = text.trim();
  if (!words) return { value, caret: start };
  const before = value.slice(0, start);
  const after = value.slice(end);
  const left = before && !/\s$/.test(before) ? " " : "";
  const right = after && !/^[\s.,;:!?)]/.test(after) ? " " : "";
  const inserted = `${left}${words}${right}`;
  return {
    value: `${before}${inserted}${after}`,
    caret: before.length + left.length + words.length,
  };
}

/**
 * A microphone any text field can carry: tap, speak, tap again, and the words
 * land at the caret. The server turns the recording into text
 * (`source.transcribe`) and keeps no audio. Same footprint in every state, so
 * nothing around it moves.
 *
 * Usage: `<DictateButton field={ref} onText={(next) => setValue(next)} />`
 * where `ref` points at the input or textarea; `onText` gets the whole new value.
 */
export function DictateButton({
  field,
  onText,
  disabled,
  className,
}: {
  field: { current: HTMLInputElement | HTMLTextAreaElement | null };
  onText: (value: string) => void;
  disabled?: boolean;
  className?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const [writing, setWriting] = useState(false);
  // Where the caret was when recording started: focus moves to the button.
  const selection = useRef<[number, number] | null>(null);
  const voice = useVoiceRecorder({
    file: null,
    onActive: () => undefined,
    onFile: (file) => {
      if (!file) return;
      setWriting(true);
      void (async () => {
        try {
          const { id } = await uploadFile(file);
          const { text } = await op("source.transcribe", { fileId: id });
          const element = field.current;
          if (!text.trim()) {
            toast(t("webTasks.dictateNothingHeard"));
            return;
          }
          if (!element) return;
          const [start, end] = selection.current ?? [
            element.value.length,
            element.value.length,
          ];
          const next = insertDictation(element.value, text, start, end);
          onText(next.value);
          requestAnimationFrame(() => {
            element.focus();
            element.setSelectionRange(next.caret, next.caret);
          });
        } catch (failure) {
          toast(errorText(failure, language));
        } finally {
          setWriting(false);
        }
      })();
    },
  });

  // Microphone refused or missing: say so where the person looks next.
  useEffect(() => {
    if (voice.error) toast(voice.error);
  }, [voice.error]);

  const live = voice.stage === "recording" || voice.stage === "stopping";
  const seconds = Math.floor(voice.elapsed / 1_000);
  const label = writing
    ? t("webTasks.dictateTranscribing")
    : live
      ? t("webTasks.dictateStop", { seconds })
      : t("webTasks.dictate");

  return (
    <span className={cx("relative inline-grid shrink-0", className)}>
      {live && (
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 scale-(--halo) rounded-full bg-glut/30 transition-[scale] duration-100 ease-out motion-reduce:scale-110 motion-reduce:transition-none"
          style={{ ["--halo" as string]: 1.05 + voice.level * 0.4 }}
        />
      )}
      <button
        type="button"
        aria-label={label}
        title={label}
        aria-pressed={live}
        disabled={disabled || writing || voice.stage === "requesting"}
        onPointerDown={() => {
          const element = field.current;
          if (element && document.activeElement === element)
            selection.current = [
              element.selectionStart ?? element.value.length,
              element.selectionEnd ?? element.value.length,
            ];
        }}
        onClick={() => {
          if (live) return voice.stop();
          void voice.start();
        }}
        className={cx(
          "press relative grid size-8 place-items-center rounded-full outline-none transition-colors duration-150 focus-visible:outline-solid disabled:opacity-45 pointer-coarse:size-11",
          live
            ? "bg-glut-deep shadow-[0_0_0_1.5px_var(--color-glut)]"
            : "text-text-3 hover-fine:bg-fill-2 hover-fine:text-text",
        )}
      >
        {live ? (
          <span className="size-2.5 rounded-[2px] bg-glut" />
        ) : writing ? (
          <span className="text-[13px] leading-none text-text-2">…</span>
        ) : (
          <IconMic size={15} />
        )}
      </button>
    </span>
  );
}
