import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { voiceFailureText } from "@zack/core/voice-failure";
import { type CSSProperties, useRef, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { useMe } from "../shell/data";
import { Button, Orb } from "../ui/Button";
import { cx } from "../ui/cx";
import { FieldMessage } from "../ui/Input";
import { IconChevron, IconPause, IconPlay } from "../ui/icons";

const clock = (seconds: number) =>
  `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, "0")}`;

/**
 * A voice memo as one glass capsule: play, a line that fills in Strom, the
 * time. The audio element itself stays out of sight (and out of the tab
 * order); the transcript next to it is the text alternative.
 */
export function AudioPlayer({
  src,
  fileId,
  label,
  glass = false,
  className,
}: ({ src: string; fileId?: never } | { src?: never; fileId: string }) & {
  label?: string;
  glass?: boolean;
  className?: string;
}) {
  const t = useT();
  const playLabel = label ?? t("webTasks.playVoiceMemo");
  const audio = useRef<HTMLAudioElement>(null);
  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [length, setLength] = useState(0);
  const [failed, setFailed] = useState(false);
  const known = Number.isFinite(length) && length > 0;
  return (
    <div
      className={cx(
        "well flex h-12 w-full max-w-[400px] items-center gap-3 rounded-full pr-4 pl-[5px]",
        className,
      )}
    >
      {/* biome-ignore lint/a11y/useMediaCaption: the detail panel renders the full transcript as adjacent text */}
      <audio
        ref={audio}
        preload="none"
        src={src ?? `/api/v1/files/${fileId}?play=1`}
        onPlay={() => setPlaying(true)}
        onPause={() => setPlaying(false)}
        onEnded={() => setPlaying(false)}
        onTimeUpdate={(event) => setTime(event.currentTarget.currentTime)}
        onDurationChange={(event) => setLength(event.currentTarget.duration)}
        onError={() => setFailed(true)}
      />
      <Orb
        glass={glass}
        size="md"
        aria-label={playing ? t("webTasks.pause") : playLabel}
        disabled={failed}
        onClick={() => {
          const element = audio.current;
          if (!element) return;
          if (element.paused) void element.play().catch(() => setFailed(true));
          else element.pause();
        }}
      >
        {playing ? <IconPause size={15} /> : <IconPlay size={15} />}
      </Orb>
      <input
        type="range"
        aria-label={t("webTasks.position")}
        min={0}
        max={known ? length : 1}
        step={0.1}
        value={known ? Math.min(time, length) : 0}
        disabled={!known}
        onChange={(event) => {
          const next = Number(event.target.value);
          if (audio.current) audio.current.currentTime = next;
          setTime(next);
        }}
        className="scrub min-w-0 flex-1"
        style={
          {
            "--p": known ? `${(Math.min(time, length) / length) * 100}%` : "0%",
          } as CSSProperties
        }
      />
      <span className="tabular shrink-0 font-mono text-[12.5px] text-text-2">
        {failed
          ? t("webTasks.unplayable")
          : known
            ? `${clock(time)} / ${clock(length)}`
            : clock(time)}
      </span>
    </div>
  );
}

export function VoiceMemo({
  fileId,
  sourceId,
  num,
}: {
  fileId: string;
  sourceId: string;
  num: number;
}) {
  const t = useT();
  const language = useLanguage();
  const me = useMe();
  const client = useQueryClient();
  const source = useQuery({
    ...opQuery("source.get", { id: sourceId, text: true }),
    refetchInterval: (query) =>
      query.state.data?.status === "processing" ? 2_000 : false,
  });
  const retry = useMutation({
    mutationFn: () => op("source.retry", { id: sourceId }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: opKey("source.get") });
      void client.invalidateQueries({
        queryKey: opKey("task.get", { id: num }),
      });
    },
  });
  const memo = source.data;
  const canRetry =
    memo &&
    (memo.status === "failed" || memo.status === "untranscribed") &&
    (memo.createdBy === me.id || me.role === "owner");
  return (
    <section
      className="glass-tile grid gap-3 rounded-[18px] p-3"
      aria-label={t("webTasks.voiceMemo")}
    >
      <AudioPlayer fileId={fileId} />
      {memo?.text && (
        <details open className="group px-2">
          <summary className="flex cursor-pointer list-none items-center gap-1.5 rounded-key text-meta font-semibold text-text-2 outline-none focus-visible:outline-solid [&::-webkit-details-marker]:hidden">
            <IconChevron
              size={12}
              className="transition-transform duration-150 group-open:rotate-90"
            />
            {t("webTasks.transcript")}
          </summary>
          <p className="mt-1.5 border-l border-line-strong pl-3 whitespace-pre-wrap break-words text-body text-text-2">
            {memo.text}
          </p>
        </details>
      )}
      <p role="status" className="px-2 text-meta text-text-3 empty:hidden">
        {memo?.status === "processing" &&
          (memo.text
            ? t("webTasks.creatingTaskText")
            : t("webTasks.transcribingVoiceMemo"))}
        {memo?.status === "untranscribed" &&
          t("webTasks.transcriptionNotSetUp")}
        {memo?.status === "failed" &&
          (memo.voiceFailure
            ? voiceFailureText(memo.voiceFailure, language)
            : t("webTasks.transcriptLoadFailed"))}
        {memo?.status === "ready" && t("webTasks.editTitleBodyHint")}
        {source.isError && t("webTasks.transcriptLoadFailed")}
      </p>
      {canRetry && (
        <Button
          variant="ghost"
          size="sm"
          className="justify-self-start"
          disabled={retry.isPending}
          onClick={() => retry.mutate()}
        >
          {t("webTasks.retry")}
        </Button>
      )}
      {retry.error && (
        <FieldMessage>{errorText(retry.error, language)}</FieldMessage>
      )}
    </section>
  );
}
