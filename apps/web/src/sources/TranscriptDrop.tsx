import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { audioAccept, audioFormat } from "@zack/core/audio";
import { fieldLimits } from "@zack/core/text-limits";
import {
  type FormEvent,
  useEffect,
  useId,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  type Language,
  type Translate,
  useFormat,
  useLanguage,
  useT,
} from "../i18n";
import { useShortcut } from "../keyboard/registry";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { translateError } from "../lib/errors";
import { playSound } from "../settings/sound";
import { useAreaOn } from "../shell/areas";
import { useMe, useProjects } from "../shell/data";
import { readDropped, useFileTaker } from "../shell/file-places";
import { useShell } from "../shell/shell-state";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, field, Input, Textarea } from "../ui/Input";
import { IconTranscript } from "../ui/icons";
import { toast } from "../ui/Toast";
import { parseTime } from "../wiki/model";
import {
  isTranscriptFile,
  maxTranscriptLength,
  plainTranscript,
  titleFromFile,
  transcriptAccept,
} from "./transcript";

type Picked = { name: string; title: string; text: string; words: number };

let state: { open: boolean; file: Picked | null } = { open: false, file: null };
const listeners = new Set<() => void>();
function setState(next: typeof state) {
  state = next;
  for (const listener of listeners) listener();
}
function useDropState() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
    () => state,
  );
}

/** Opens the transcript dialog (palette, Heute, `T`). */
export const openTranscript = () => setState({ open: true, file: null });

async function readTranscript(
  file: File,
  t: Translate,
): Promise<Picked | string> {
  if (!isTranscriptFile(file.name)) return t("webSources.nurTxtMdVtt");
  const read = await readDropped(file);
  if (read === null) return t("fileDrop.unreadable");
  const text = plainTranscript(file.name, read);
  if (!text.trim()) return t("webSources.dieDateiIstLeer");
  if (text.length > maxTranscriptLength) return t("webSources.dieDateiIstZu");
  return {
    name: file.name,
    title: titleFromFile(file.name, t("webSources.transkript")),
    text,
    words: text.split(/\s+/).filter(Boolean).length,
  };
}

const sourcesQuery = opQuery("source.list", { limit: 5 });

/**
 * Takes a transcript or audio file dropped on a page that means "import a
 * transcript" (Today, Meetings): audio goes to the composer as a voice note,
 * a transcript opens the dialog, anything else is refused with the reason.
 */
export function useTranscriptPage() {
  const t = useT();
  const { openComposer } = useShell();
  useFileTaker("page", {
    hint: {
      icon: <IconTranscript size={26} className="text-strom" />,
      title: t("webSources.transkriptOderAudioAblegen"),
      detail: t("webSources.txtMdVttSrt"),
    },
    take: async ([dropped]) => {
      if (audioFormat({ name: dropped.name, mime: dropped.type })) {
        playSound("drop");
        setState({ open: false, file: null });
        openComposer({ audio: dropped });
        return;
      }
      const picked = await readTranscript(dropped, t);
      if (typeof picked === "string") {
        playSound("error");
        toast.error(picked);
      } else {
        playSound("drop");
        setState({ open: true, file: picked });
      }
    },
  });
}

/**
 * The transcript dialog (palette, Today, `T`, or a file dropped on a page
 * that takes transcripts), then `source.ingest`. A quiet toast follows the
 * source until drafts exist or the extraction failed.
 */
export function TranscriptDrop() {
  const t = useT();
  const dialog = useDropState();
  const { open, file } = dialog;
  const { openComposer } = useShell();
  const [watching, setWatching] = useState<string[]>([]);
  useShortcut("transcript", openTranscript);

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={(next) =>
          setState({ open: next, file: next ? file : null })
        }
        title={t("webSources.transkriptOderAudioAblegen")}
        description={t("webSources.transkripteLiefernEntwuerfeUnd")}
        className="max-h-[calc(100dvh-var(--keyboard)-24px)] w-[min(520px,calc(100vw-32px))] overflow-y-auto"
      >
        {open && (
          <TranscriptForm
            file={file}
            onAudio={(audio) => {
              setState({ open: false, file: null });
              openComposer({ audio });
            }}
            onFile={(picked) => setState({ open: true, file: picked })}
            onStarted={(id) => {
              if (state === dialog) setState({ open: false, file: null });
              setWatching((ids) => [...ids, id]);
            }}
            onWatch={(id) => setWatching((ids) => [...ids, id])}
          />
        )}
      </Dialog>
      <SourceToasts
        ids={watching}
        onDone={(id) => setWatching((ids) => ids.filter((i) => i !== id))}
        onWatch={(id) => setWatching((ids) => [...ids, id])}
      />
    </>
  );
}

function TranscriptForm({
  file,
  onFile,
  onAudio,
  onStarted,
  onWatch,
}: {
  file: Picked | null;
  onFile: (file: Picked) => void;
  onAudio: (file: File) => void;
  onStarted: (id: string) => void;
  onWatch: (id: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  // With Meetings on, a transcript is a meeting: one intake, one card.
  const asMeeting = useAreaOn("meetings");
  const { list: projects } = useProjects();
  const [pasting, setPasting] = useState(false);
  const [transcript, setTranscript] = useState("");
  const paste = pasting && !file;
  const [title, setTitle] = useState(file?.title ?? "");
  const [project, setProject] = useState("");
  const [date, setDate] = useState("");
  const [instruction, setInstruction] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const ids = {
    title: useId(),
    transcript: useId(),
    project: useId(),
    date: useId(),
    note: useId(),
  };

  // biome-ignore lint/correctness/useExhaustiveDependencies: a newly picked file brings its own title
  useEffect(() => {
    if (file) setTitle(file.title);
  }, [file?.name]);

  // A file dropped anywhere on the open dialog replaces the one picked.
  useFileTaker("transcript", { take: ([dropped]) => void pick(dropped, true) });

  const pick = async (chosen: File | undefined, dropped = false) => {
    if (!chosen || busy) return;
    if (audioFormat({ name: chosen.name, mime: chosen.type })) {
      if (dropped) playSound("drop");
      onAudio(chosen);
      return;
    }
    const picked = await readTranscript(chosen, t);
    if (typeof picked === "string") {
      if (dropped) playSound("error");
      setError(picked);
    } else {
      if (dropped) playSound("drop");
      setError(null);
      onFile(picked);
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if ((!file && !paste) || busy) return;
    const text = file?.text ?? transcript.trim();
    if (!text) {
      setError(t("webSources.gibEinTranskriptEin"));
      return;
    }
    if (text.length > maxTranscriptLength) {
      setError(t("webSources.derTextIstZu"));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      if (asMeeting) {
        const meeting = await op("meeting.add", {
          title: title.trim() || file?.title || t("webSources.transkript"),
          text,
          ...(project ? { project } : {}),
          // Noon local time, so the date survives every time zone.
          ...(date
            ? { startedAt: new Date(`${date}T12:00`).toISOString() }
            : {}),
        });
        void client.invalidateQueries({ queryKey: opKey("meeting.list") });
        setState({ open: false, file: null });
        toast(t("webSources.alsMeetingAngelegtNur"));
        void navigate({ to: "/meetings/$id", params: { id: meeting.id } });
        return;
      }
      const source = await op("source.ingest", {
        kind: "transcript",
        title: title.trim() || file?.title || t("webSources.transkript"),
        text,
        ...(project ? { project } : {}),
        // Noon local time, so the date survives every time zone.
        ...(date
          ? { occurredAt: new Date(`${date}T12:00`).toISOString() }
          : {}),
        ...(instruction.trim() ? { instruction: instruction.trim() } : {}),
        meta: file ? { fileName: file.name } : {},
      });
      void client.invalidateQueries({ queryKey: opKey("source.list") });
      onStarted(source.id);
    } catch (failure) {
      setError(sourceError(errorText(failure), t, language));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      onSubmit={submit}
      data-file-drop="transcript"
      className="flex flex-col gap-4 px-6 pt-5 pb-6"
    >
      <input
        ref={picker}
        type="file"
        accept={`${transcriptAccept},${audioAccept}`}
        className="hidden"
        disabled={busy}
        onChange={(event) => {
          void pick(event.target.files?.[0]);
          event.target.value = "";
        }}
      />
      {file ? (
        <div className="glass-tile flex items-center gap-3 rounded-[16px] py-3 pr-2 pl-4">
          <IconTranscript size={18} className="shrink-0 text-text-2" />
          <div className="min-w-0 flex-1">
            <p className="truncate text-meta font-medium text-text">
              {file.name}
            </p>
            <p className="tabular text-[12.5px] text-text-2">
              {t("webSources.woerter", { count: file.words })}
            </p>
          </div>
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
            onClick={() => picker.current?.click()}
          >
            {t("webSources.andereDatei")}
          </Button>
        </div>
      ) : (
        <button
          type="button"
          disabled={busy}
          onClick={() => picker.current?.click()}
          className="press flex h-32 flex-col items-center justify-center gap-1 rounded-[18px] border border-dashed border-contrast/25 bg-well text-meta text-text-2 outline-none transition-colors duration-150 hover-fine:border-strom hover-fine:bg-[rgb(111_157_255/0.08)] focus-visible:outline-solid"
        >
          <IconTranscript size={22} className="mb-1 text-text-2" />
          <span className="text-body font-medium text-text pointer-coarse:hidden">
            {t("webSources.transkriptOderAudioAblegen")}
          </span>
          <span className="text-text-2 pointer-coarse:hidden">
            {t("webSources.oderKlickenUmEine")}
          </span>
          <span className="hidden text-body font-medium text-text pointer-coarse:inline">
            {t("webSources.transkriptOderAudioWaehlen")}
          </span>
          <span className="hidden text-text-2 pointer-coarse:inline">
            {t("webSources.txtMdVttSrt")}
          </span>
        </button>
      )}

      {!file && (
        <Button
          variant="secondary"
          disabled={busy}
          aria-expanded={paste}
          aria-controls={paste ? ids.transcript : undefined}
          onClick={() => {
            setPasting(!paste);
            setError(null);
          }}
        >
          {paste
            ? t("webSources.texteingabeSchliessen")
            : t("webSources.textEinfuegen")}
        </Button>
      )}

      {paste && (
        <div className="flex flex-col gap-1.5">
          <label
            htmlFor={ids.transcript}
            className="text-meta font-medium text-text-2"
          >
            {t("webSources.transkript")}
          </label>
          <Textarea
            id={ids.transcript}
            disabled={busy}
            value={transcript}
            onChange={(event) => setTranscript(event.target.value)}
            className="max-h-44 min-h-24 overflow-y-auto"
          />
        </div>
      )}

      {(file || paste) && (
        <>
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor={ids.title}
              className="text-meta font-medium text-text-2"
            >
              {t("errors.fieldTitle")}
            </label>
            <Input
              id={ids.title}
              disabled={busy}
              value={title}
              onChange={(event) => setTitle(event.target.value)}
            />
          </div>
          <div className="grid grid-cols-2 gap-3 max-sm:grid-cols-1">
            <div className="flex flex-col gap-1.5">
              <label
                htmlFor={ids.project}
                className="text-meta font-medium text-text-2"
              >
                {t("labels.fieldProject")}{" "}
                <span className="text-text-3">{t("webSources.optional")}</span>
              </label>
              <select
                id={ids.project}
                disabled={busy}
                value={project}
                onChange={(event) => setProject(event.target.value)}
                className={cx(field, "select-field h-11")}
              >
                <option value="">{t("webSources.keinProjekt")}</option>
                {projects.map((p) => (
                  <option key={p.id} value={p.slug}>
                    {p.name}
                  </option>
                ))}
              </select>
            </div>
            <div className="flex flex-col gap-1.5">
              <label
                htmlFor={ids.date}
                className="text-meta font-medium text-text-2"
              >
                {t("webSources.datumDesTreffens")}{" "}
                <span className="text-text-3">{t("webSources.optional")}</span>
              </label>
              <Input
                id={ids.date}
                disabled={busy}
                type="date"
                value={date}
                onChange={(event) => setDate(event.target.value)}
                className="tabular [color-scheme:dark]"
              />
            </div>
          </div>
          {!asMeeting && (
            <div className="flex flex-col gap-1.5">
              <label
                htmlFor={ids.note}
                className="text-meta font-medium text-text-2"
              >
                {t("webSources.hinweisAnDieKi")}{" "}
                <span className="text-text-3">{t("webSources.optional")}</span>
              </label>
              <Input
                id={ids.note}
                disabled={busy}
                value={instruction}
                maxLength={fieldLimits.sourceInstruction}
                placeholder={t("webSources.zBNurAufgaben")}
                onChange={(event) => setInstruction(event.target.value)}
              />
            </div>
          )}
        </>
      )}

      <FieldMessage>{error}</FieldMessage>

      {(file || paste) && (
        <div className="flex justify-end">
          <Button type="submit" variant="primary" disabled={busy}>
            {busy ? t("webSources.wirdGesendet") : t("webSources.auswerten")}
          </Button>
        </div>
      )}

      <RecentSources onWatch={onWatch} />
    </form>
  );
}

const stateLabel = {
  processing: "webSources.wirdAusgewertet",
  ready: "settings.areasDone",
  failed: "webSources.failed",
  untranscribed: "webSources.transkriptionNichtEingerichtet",
  held: "labels.statusReview",
} as const;

/** A failed source's reason for people; the technical detail stays with the owner. */
function sourceError(
  error: string | null,
  t: Translate,
  language: Language,
  owner = false,
) {
  if (!error) return t("webSources.auswertungFehlgeschlagen");
  if (error.includes("ANTHROPIC_API_KEY"))
    return owner
      ? t("webSources.kiIstNochNicht")
      : t("webSources.kiIstNochNicht2");
  // Stored as the server or the model said it; shown in German.
  return translateError("internal", error, undefined, language);
}

/** The last few sources with their state; failed ones can be retried. */
function RecentSources({ onWatch }: { onWatch: (id: string) => void }) {
  const language = useLanguage();
  const { dayMonth } = useFormat();
  const t = useT();
  const me = useMe();
  const { data: sources } = useQuery({
    ...sourcesQuery,
    refetchInterval: (query) =>
      query.state.data?.some((s) => s.status === "processing") ? 2000 : false,
  });
  const retry = useRetry();
  if (!sources?.length) return null;
  return (
    <section
      aria-labelledby="recent-sources"
      className="border-t border-line pt-4"
    >
      <h3
        id="recent-sources"
        className="pb-1.5 text-meta font-semibold text-text-2"
      >
        {t("webSources.zuletztAbgelegt")}
      </h3>
      <ul className="flex flex-col">
        {sources.map((source) => (
          <li key={source.id} className="flex min-h-10 items-center gap-3 py-1">
            <span
              aria-hidden="true"
              className={cx(
                "size-2 shrink-0 rounded-full",
                source.status === "processing" &&
                  "animate-pulse bg-strom shadow-[0_0_8px_var(--color-strom)]",
                source.status === "ready" && "bg-minze",
                source.status === "failed" && "bg-glut",
                source.status === "untranscribed" && "bg-bernstein",
              )}
            />
            <div className="min-w-0 flex-1">
              <p className="truncate text-meta font-medium text-text">
                {source.title}
              </p>
              <p className="truncate text-[12.5px] text-text-2">
                {source.status === "failed"
                  ? sourceError(source.error, t, language, me.role === "owner")
                  : t(stateLabel[source.status])}
                {source.kind !== "voice" &&
                  source.status === "ready" &&
                  source.drafts.total > 0 && (
                    <>
                      {" "}
                      {t("webSources.erstellt", { total: source.drafts.total })}{" "}
                      {source.drafts.pending} {t("webSources.offen")}
                    </>
                  )}
                <span className="px-1">·</span>
                <span suppressHydrationWarning>
                  {dayMonth(parseTime(source.occurredAt))}
                </span>
              </p>
            </div>
            {source.status === "failed" && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() =>
                  void retry(source.id).then(
                    (ok) => ok && source.kind !== "voice" && onWatch(source.id),
                  )
                }
              >
                {t("webSources.nochmal")}
              </Button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

function useRetry() {
  const t = useT();
  const language = useLanguage();
  const client = useQueryClient();
  return async (id: string) => {
    try {
      await op("source.retry", { id });
      void client.invalidateQueries({ queryKey: opKey("source.list") });
      void client.invalidateQueries({ queryKey: opKey("source.get", { id }) });
      return true;
    } catch (failure) {
      toast.error(sourceError(errorText(failure), t, language));
      return false;
    }
  };
}

/** One toast per watched source, updated when processing finishes. */
function SourceToasts({
  ids,
  onDone,
  onWatch,
}: {
  ids: string[];
  onDone: (id: string) => void;
  onWatch: (id: string) => void;
}) {
  const language = useLanguage();
  const t = useT();
  const navigate = useNavigate();
  const retry = useRetry();
  const processing = useQuery({
    ...opQuery("source.list", { status: "processing", limit: 100 }),
    enabled: ids.length > 0,
    refetchInterval: ids.length > 0 ? 1500 : false,
  });
  /** Per watched source: when watching started, and its toast (new per attempt). */
  const watched = useRef(new Map<string, { since: number; toast: string }>());
  const busy = useRef(new Set<string>());

  useEffect(() => {
    const { data, dataUpdatedAt } = processing;
    for (const id of ids) {
      if (!watched.current.has(id)) {
        const entry = {
          since: Date.now(),
          toast: `source-${id}-${Date.now()}`,
        };
        watched.current.set(id, entry);
        toast.loading(t("webSources.transkriptWirdAusgewertet"), {
          id: entry.toast,
          icon: (
            <span className="flex size-4 items-center justify-center">
              <span className="size-2 animate-pulse rounded-full bg-strom shadow-[0_0_8px_var(--color-strom)]" />
            </span>
          ),
          duration: Number.POSITIVE_INFINITY,
        });
      }
      const fresh = dataUpdatedAt > (watched.current.get(id)?.since ?? 0);
      if (!data || !fresh || data.some((s) => s.id === id)) continue;
      if (busy.current.has(id)) continue;
      busy.current.add(id);
      void finish(id).finally(() => busy.current.delete(id));
    }
  });

  const finish = async (id: string) => {
    const source = await op("source.get", { id }).catch(() => null);
    if (source?.status === "processing") return;
    const toastId = watched.current.get(id)?.toast;
    watched.current.delete(id);
    onDone(id);
    if (!source || source.status === "failed") {
      toast.error(sourceError(source?.error ?? null, t, language), {
        id: toastId,
        duration: 12_000,
        action: {
          label: t("webSources.nochmal"),
          onClick: () => void retry(id).then((ok) => ok && onWatch(id)),
        },
      });
      return;
    }
    const { total, pending } = source.drafts;
    const message =
      pending > 0
        ? t("webSources.inboxDrafts", { count: pending })
        : total
          ? t("webSources.transkriptAusgewertet")
          : t("webSources.keineNeuenAufgabenGefunden");
    toast.success(message, {
      id: toastId,
      duration: 10_000,
      action: pending
        ? {
            label: t("webSources.ansehen"),
            onClick: () => void navigate({ to: "/inbox" }),
          }
        : undefined,
    });
  };

  return null;
}

/** The Heute header button. */
export function TranscriptButton() {
  const t = useT();
  return (
    <Button
      variant="secondary"
      icon={<IconTranscript />}
      shortcut="transcript"
      onClick={openTranscript}
      className="max-sm:aspect-square max-sm:px-0 max-sm:[&_kbd]:hidden"
      aria-label={t("webSources.transkriptOderAudioAblegen")}
    >
      <span className="max-sm:hidden">{t("webSources.transkriptAudio")}</span>
    </Button>
  );
}
