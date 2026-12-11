import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { Button, Orb } from "../ui/Button";
import { cx } from "../ui/cx";
import { FieldMessage } from "../ui/Input";
import { IconMic } from "../ui/icons";
import { usePhone } from "../ui/media";
import { AudioPlayer } from "./VoiceMemo";

const maxDuration = 300_000;
const recordingTypes = [
  "audio/webm;codecs=opus",
  "audio/mp4;codecs=mp4a.40.2",
  "audio/mp4",
];

export type VoiceRecorderState = ReturnType<typeof useVoiceRecorder>;

/**
 * Manages microphone capture up to 5 minutes and object-URL previews for an
 * attached audio file. Used by the composer so the audio row can sit cleanly
 * above the footer without colliding with actions or hints.
 */
export function useVoiceRecorder({
  file,
  onFile,
  onActive,
}: {
  file: File | null;
  onFile: (file: File | null) => void;
  onActive: (recording: boolean) => void;
}) {
  const t = useT();
  const [stage, setStage] = useState<
    "idle" | "requesting" | "recording" | "stopping"
  >("idle");
  const [elapsed, setElapsed] = useState(0);
  const [level, setLevel] = useState(0);
  const [preview, setPreview] = useState("");
  const [error, setError] = useState("");
  const recorder = useRef<MediaRecorder | null>(null);
  const monitoring = useRef<{
    started: number;
    analyser?: AnalyserNode;
  } | null>(null);
  const dispose = useRef<(() => void) | null>(null);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      dispose.current?.();
    };
  }, []);

  useEffect(() => {
    if (!file) {
      setPreview("");
      return;
    }
    const url = URL.createObjectURL(file);
    setPreview(url);
    return () => URL.revokeObjectURL(url);
  }, [file]);

  const stop = useCallback(() => {
    if (recorder.current?.state !== "recording") return;
    setStage("stopping");
    recorder.current.stop();
  }, []);

  useEffect(() => {
    const current = monitoring.current;
    if (stage !== "recording" || !current) return;
    const { started, analyser } = current;
    const samples = new Float32Array(analyser?.fftSize ?? 0);
    const tick = setInterval(() => {
      setElapsed(Math.min(maxDuration, performance.now() - started));
      if (analyser) {
        analyser.getFloatTimeDomainData(samples);
        const power = samples.reduce((sum, sample) => sum + sample * sample, 0);
        setLevel(Math.min(1, Math.sqrt(power / samples.length) * 4));
      }
    }, 100);
    const deadline = setTimeout(
      stop,
      Math.max(0, maxDuration - (performance.now() - started)),
    );
    return () => {
      clearInterval(tick);
      clearTimeout(deadline);
    };
  }, [stage, stop]);

  const start = async () => {
    setError("");
    if (
      !navigator.mediaDevices?.getUserMedia ||
      typeof MediaRecorder === "undefined"
    ) {
      setError(t("capture.recordUnavailable"));
      return;
    }
    const mimeType = recordingTypes.find((type) =>
      MediaRecorder.isTypeSupported(type),
    );
    if (!mimeType) {
      setError(t("capture.recordFormat"));
      return;
    }

    setStage("requesting");
    onActive(true);
    let stream: MediaStream | undefined;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          channelCount: 1,
          echoCancellation: true,
          noiseSuppression: true,
        },
      });
      if (!mounted.current) {
        for (const track of stream.getTracks()) track.stop();
        return;
      }

      const capture = new MediaRecorder(stream, {
        mimeType,
        audioBitsPerSecond: 32_000,
      });
      const chunks: Blob[] = [];
      const started = performance.now();
      let audioContext: AudioContext | undefined;
      let analyser: AnalyserNode | undefined;
      try {
        audioContext = new AudioContext();
        void audioContext.resume().catch(() => undefined);
        analyser = audioContext.createAnalyser();
        audioContext.createMediaStreamSource(stream).connect(analyser);
      } catch {
        // The level meter is optional if Web Audio cannot initialize.
      }
      const clean = () => {
        monitoring.current = null;
        capture.onstop = null;
        capture.onerror = null;
        capture.ondataavailable = null;
        if (capture.state !== "inactive") capture.stop();
        for (const track of stream?.getTracks() ?? []) track.stop();
        void audioContext?.close().catch(() => undefined);
        dispose.current = null;
        recorder.current = null;
      };
      dispose.current = clean;
      recorder.current = capture;
      monitoring.current = { started, analyser };
      capture.ondataavailable = ({ data }) => {
        if (data.size) chunks.push(data);
        if (performance.now() - started >= maxDuration) stop();
      };
      capture.onstop = () => {
        const type = capture.mimeType || mimeType;
        const recorded = new File(
          chunks,
          type.startsWith("audio/mp4") ? "Sprachnotiz.mp4" : "Sprachnotiz.webm",
          { type },
        );
        clean();
        setStage("idle");
        onActive(false);
        if (recorded.size) onFile(recorded);
        else setError(t("capture.recordEmpty"));
      };
      capture.onerror = () => {
        clean();
        setStage("idle");
        onActive(false);
        setError(t("capture.recordFailed"));
      };
      capture.start(1_000);
      setElapsed(0);
      setLevel(0);
      setStage("recording");
    } catch (failure) {
      dispose.current?.();
      for (const track of stream?.getTracks() ?? []) track.stop();
      if (!mounted.current) return;
      setStage("idle");
      onActive(false);
      setError(
        failure instanceof DOMException && failure.name === "NotAllowedError"
          ? t("capture.micDenied")
          : t("capture.micFailed"),
      );
    }
  };

  return {
    stage,
    elapsed,
    level,
    preview,
    error,
    live: stage === "recording" || stage === "stopping",
    active: stage !== "idle",
    start,
    stop,
  };
}

/**
 * Dedicated audio row inside the composer: plays back an attached memo (using
 * a glass play button so only the primary submit button wears chrome) or shows
 * the active recording timer and stop control.
 */
export function VoiceRow({
  file,
  onFile,
  busy,
  voice,
}: {
  file: File | null;
  onFile: (file: File | null) => void;
  busy: boolean;
  voice: VoiceRecorderState;
}) {
  const t = useT();
  const { stage, elapsed, level, preview, error, live, stop } = voice;
  if (!file && stage === "idle" && !error) return null;

  if (file) {
    return (
      <div className="flex items-center gap-2.5 px-6 pt-3 max-sm:px-5">
        {preview && (
          <AudioPlayer
            glass
            src={preview}
            label={t("capture.voicePreview")}
            className="min-w-0 max-w-none flex-1"
          />
        )}
        <Button
          variant="ghost"
          size="sm"
          disabled={busy}
          onClick={() => onFile(null)}
          className="shrink-0"
        >
          {t("capture.discard")}
        </Button>
      </div>
    );
  }

  const seconds = Math.floor(elapsed / 1_000);
  return (
    <div className="px-6 pt-3 max-sm:px-5">
      {stage !== "idle" && (
        <div className="well flex items-center gap-3 rounded-full py-1.5 pr-3 pl-1.5">
          <span className="relative grid shrink-0 place-items-center">
            {live && (
              <span
                aria-hidden="true"
                className="pointer-events-none absolute inset-0 scale-(--halo) rounded-full bg-glut/35 transition-[scale] duration-100 ease-out motion-reduce:scale-[1.12] motion-reduce:transition-none"
                style={{ ["--halo" as string]: 1.12 + level * 0.5 }}
              />
            )}
            <Orb
              glass
              size="md"
              aria-label={t("capture.stopRecording")}
              aria-pressed={live}
              disabled={busy || stage === "requesting" || stage === "stopping"}
              onClick={stop}
              className="bg-glut-deep shadow-[inset_0_1px_0_rgb(255_255_255/0.2),0_0_0_2px_var(--color-glut),0_0_22px_rgb(255_111_74/0.6)]"
            >
              <span className="size-[30%] rounded-[3px] bg-glut" />
            </Orb>
          </span>
          <div className="min-w-0 flex-1 text-meta leading-[18px]">
            <p className="font-semibold text-text">
              {stage === "requesting"
                ? t("capture.waitingForMic")
                : t("capture.recording")}
            </p>
            {live && (
              <p className="tabular font-mono text-[12.5px] text-text-2">
                {Math.floor(seconds / 60)}:
                {String(seconds % 60).padStart(2, "0")} / 5:00
              </p>
            )}
            {live && (
              <meter
                min={0}
                max={1}
                value={level}
                aria-label={t("capture.micLevel")}
                className="sr-only"
              />
            )}
          </div>
          {stage === "recording" && (
            <Button variant="secondary" size="sm" onClick={stop}>
              {t("capture.stop")}
            </Button>
          )}
        </div>
      )}
      <FieldMessage>{error}</FieldMessage>
    </div>
  );
}

/** Quiet microphone trigger in the composer footer when no audio is active. */
export function VoiceTrigger({
  busy,
  voice,
}: {
  busy: boolean;
  voice: VoiceRecorderState;
}) {
  const t = useT();
  const phone = usePhone();
  if (voice.active) return null;
  return (
    <button
      type="button"
      aria-label={t("capture.recordVoice")}
      disabled={busy}
      onClick={() => void voice.start()}
      className={cx(
        "press inline-flex shrink-0 items-center gap-2 rounded-full bg-fill-1 text-meta font-medium text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)] outline-none transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid disabled:opacity-45",
        phone
          ? "h-11 px-3.5"
          : "h-9 pr-3.5 pl-2.5 pointer-coarse:h-11 pointer-coarse:px-4",
      )}
    >
      <IconMic size={15} className="shrink-0" />
      <span>{t("capture.voiceNote")}</span>
    </button>
  );
}

/** Backwards-compatible wrapper for callers that expect a single component. */
export function VoiceRecorder({
  file,
  onFile,
  busy,
  onActive,
}: {
  file: File | null;
  onFile: (file: File | null) => void;
  busy: boolean;
  onActive: (recording: boolean) => void;
}) {
  const voice = useVoiceRecorder({ file, onFile, onActive });
  if (file || voice.active)
    return <VoiceRow file={file} onFile={onFile} busy={busy} voice={voice} />;
  return <VoiceTrigger busy={busy} voice={voice} />;
}
