import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocation, useNavigate } from "@tanstack/react-router";
import { fieldLimits, textLimit } from "@zack/core/text-limits";
import {
  type ClipboardEvent,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useLanguage, useT } from "../i18n";
import { ApiError, errorText, op, opKey, opQuery } from "../lib/api";
import { uploadFile } from "../lib/upload";
import { useActors, useMe, useProjects } from "../shell/data";
import { useOpenTask, useShell } from "../shell/shell-state";
import { openTranscript } from "../sources/TranscriptDrop";
import { Avatar } from "../ui/Avatar";
import { Bead } from "../ui/Bead";
import { Button, kbdOnChrome } from "../ui/Button";
import { cx } from "../ui/cx";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, field as fieldStyle, Textarea } from "../ui/Input";
import {
  IconBacklog,
  IconCalendar,
  IconChevron,
  IconClose,
  IconFlag,
  IconPlus,
  IconTranscript,
  WeightGlyph,
} from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { MetalFill } from "../ui/Metal";
import { usePhone } from "../ui/media";
import { takeBottom, toast } from "../ui/Toast";
import { Tooltip } from "../ui/Tooltip";
import {
  beginSend,
  type ComposerRecurrence,
  charCount,
  clearComposerDraft,
  endSend,
  LONG_TITLE,
  lengthProblem,
  loadComposerDefaults,
  loadComposerDraft,
  onSent,
  saveComposerDefaults,
  saveComposerDraft,
  splitPastedText,
} from "./composer-storage";
import { DictateButton } from "./Dictate";
import { fieldKey, priorityKey, sideKey, weightKey } from "./labels";
import { dueLabel, taskId } from "./model";
import {
  type FieldKind,
  NONE,
  type PickerOption,
  type PickerValues,
  usePickerOptions,
} from "./pickers";
import {
  activeToken,
  cutToken,
  extractTokens,
  type TokenField,
} from "./tokens";
import { useVoiceRecorder, VoiceRow, VoiceTrigger } from "./VoiceRecorder";

type Fields = Required<
  Pick<PickerValues, "project" | "side" | "weight" | "priority">
> & {
  /** `undefined` = me (the server default), `null` = nobody (Pinnwand). */
  assignee: string | null | undefined;
  dueOn: string | null;
};

/** Visible meta controls before "+ Mehr" (kept at <= 4 to stay calm). */
export const primaryComposerFields = [
  "assignee",
  "project",
  "due",
  "priority",
] as const;
const secondaryFields = ["weight", "side"] as const;
type ComposerField =
  | (typeof primaryComposerFields)[number]
  | (typeof secondaryFields)[number];

/** Tokens apply in this order, so a typed side survives a typed project. */
const tokenOrder: TokenField[] = ["project", "side", "assignee", "priority"];

function filterOptions(options: PickerOption[], query: string) {
  const q = query.trim().toLowerCase();
  if (!q) return options;
  return options.filter((option) =>
    [option.label, option.value, ...(option.keywords ?? [])].some((text) =>
      text.toLowerCase().includes(q),
    ),
  );
}

/** The option list shared by inline tokens and field chips. */
function OptionList({
  id,
  options,
  highlight,
  current,
  onPick,
  footer,
}: {
  id: string;
  options: PickerOption[];
  highlight: number;
  current?: string;
  onPick: (option: PickerOption) => void;
  footer?: ReactNode;
}) {
  const t = useT();
  return (
    <div className="flex flex-col">
      {!options.length ? (
        <p className="px-3 py-3 text-meta text-text-2">
          {t("capture.nothingFound")}
        </p>
      ) : (
        <div
          id={id}
          role="listbox"
          className="flex max-h-56 flex-col overflow-y-auto overscroll-contain p-1"
        >
          {options.map((option, index) => (
            <div
              key={option.value}
              id={`${id}-${index}`}
              role="option"
              tabIndex={-1}
              aria-selected={index === highlight}
              aria-disabled={option.disabled}
              onPointerDown={(event) => {
                event.preventDefault();
                if (!option.disabled) onPick(option);
              }}
              className={cx(
                "flex h-9 shrink-0 items-center gap-2.5 rounded-[10px] px-3 text-[14.5px] text-text select-none pointer-coarse:h-11",
                index === highlight && "bg-fill-3",
                option.disabled && "opacity-40",
                option.indent && "pl-7",
              )}
            >
              {option.icon && (
                <span className="flex w-5 shrink-0 items-center justify-center">
                  {option.icon}
                </span>
              )}
              <span className="flex-1 truncate">{option.label}</span>
              {option.group && (
                <span className="text-[12px] text-text-3">{option.group}</span>
              )}
              {option.hint && (
                <span className="text-[12px] text-text-2">{option.hint}</span>
              )}
              {option.value === current && (
                <span className="text-[12px] text-text-2">
                  {t("capture.current")}
                </span>
              )}
            </div>
          ))}
        </div>
      )}
      {footer}
    </div>
  );
}

/** Brings a picker's options into view where the sheet scrolls (phones). */
const reveal = (element: HTMLElement | null) =>
  element?.scrollIntoView({ block: "nearest" });

/**
 * New task: title first over smoked glass. Enter creates, Ctrl/⌘+Enter creates
 * and stays open. Typing `@person`, `#project`, `!prio`, or natural dates
 * (`morgen`, `fr`, `14:00`, `in 3 Tagen`, `jeden Montag`) sets fields inline;
 * Tab accepts a date chip and Backspace dissolves it.
 */
export function Composer() {
  const t = useT();
  const { composer, closeComposer } = useShell();
  const path = useLocation({ select: (location) => location.pathname });
  return (
    <Dialog
      open={!!composer}
      onOpenChange={(open) => !open && closeComposer()}
      title={t("capture.title")}
      hideTitle
      animated={!composer?.instant}
      placement="dock"
      className="w-[min(660px,calc(100vw-32px))] rounded-[28px] max-sm:flex max-sm:max-h-[calc(100dvh-var(--keyboard)-var(--safe-top)-16px)] max-sm:flex-col sm:bottom-6"
    >
      {composer && (
        <ComposerForm
          seed={{
            pinnwand: path === "/pinnwand",
            backlog: path === "/backlog",
            ...composer,
          }}
          onClose={closeComposer}
        />
      )}
    </Dialog>
  );
}

type AcceptedDate = {
  raw: string;
  atCaret: number;
};

function ComposerForm({
  seed,
  onClose,
}: {
  seed: {
    project?: string;
    side?: Fields["side"];
    pinnwand?: boolean;
    backlog?: boolean;
    audio?: File;
    instant?: boolean;
  };
  onClose: () => void;
}) {
  const t = useT();
  const language = useLanguage();
  const me = useMe();
  const actors = useActors();
  const projects = useProjects();
  useEffect(takeBottom, []);
  const client = useQueryClient();
  const openTask = useOpenTask();
  const navigate = useNavigate();
  const phone = usePhone();
  const listId = useId();
  const titleRef = useRef<HTMLTextAreaElement>(null);
  const bodyRef = useRef<HTMLTextAreaElement>(null);
  const optionBoxRef = useRef<HTMLDivElement>(null);

  const [initial] = useState(() => {
    const draft = loadComposerDraft(me.handle);
    const remembered = loadComposerDefaults(me.handle);
    const validProject = (slug: string | null | undefined) =>
      slug && projects.bySlug.has(slug) ? slug : null;
    const validAssignee = (handle: string | null | undefined) => {
      if (handle === null) return null;
      if (handle === undefined) return undefined;
      return actors.byHandle.has(handle) ? handle : undefined;
    };

    const project =
      seed.project ??
      (draft ? validProject(draft.project) : validProject(remembered.project));
    const projectObj = project ? projects.bySlug.get(project) : undefined;
    const side =
      projectObj?.tier === "produkt"
        ? (seed.side ??
          (draft ? draft.side : remembered.side) ??
          projectObj.focus ??
          "produkt")
        : null;
    // The assignee is never remembered across captures: a quick title must
    // land with me unless I say otherwise, not with whoever I named last time.
    const assignee = seed.pinnwand
      ? null
      : draft
        ? validAssignee(draft.assignee)
        : undefined;

    return {
      restored: draft !== null,
      title: draft?.title ?? "",
      body: draft?.body ?? "",
      fields: {
        assignee,
        project,
        side,
        weight: draft?.weight ?? "easy",
        priority: draft?.priority ?? "mid",
        dueOn: draft?.dueOn ?? null,
      } satisfies Fields,
      dueTime: draft?.dueTime ?? null,
      recurrence: draft?.recurrence ?? null,
      later: seed.backlog ? true : (draft?.later ?? false),
      multiple: draft?.multiple ?? false,
      withOptions: draft?.withOptions ?? false,
      answers: draft?.answers ?? ["", ""],
      detailsOpen: Boolean(
        draft &&
          (draft.body.trim() ||
            draft.withOptions ||
            draft.weight !== "easy" ||
            draft.side !== null),
      ),
    };
  });

  const [restoredBanner, setRestoredBanner] = useState(initial.restored);
  const [title, setTitle] = useState(initial.title);
  const [body, setBody] = useState(initial.body);
  const [detailsOpen, setDetailsOpen] = useState(initial.detailsOpen);
  const [pasteNotice, setPasteNotice] = useState<string | null>(null);
  const [audio, setAudio] = useState<File | null>(seed.audio ?? null);
  const [recording, setRecording] = useState(false);
  const [incomingAudio, setIncomingAudio] = useState({
    file: seed.audio,
    revision: 0,
  });
  if (seed.audio && seed.audio !== incomingAudio.file) {
    setIncomingAudio({
      file: seed.audio,
      revision: incomingAudio.revision + 1,
    });
    setAudio(seed.audio);
    setRecording(false);
  }
  const upload = useRef<{ audio: File; id: string } | null>(null);
  const [fields, setFields] = useState<Fields>(initial.fields);
  const [dueTime, setDueTime] = useState<string | null>(initial.dueTime);
  const [recurrence, setRecurrence] = useState<ComposerRecurrence | null>(
    initial.recurrence,
  );
  const [acceptedDate, setAcceptedDate] = useState<AcceptedDate | null>(null);
  const [suppressedDates, setSuppressedDates] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  /** Fields set through their chip picker; a typed token does not override them. */
  const [picked, setPicked] = useState<ReadonlySet<ComposerField>>(
    () => new Set(),
  );
  const [multiple, setMultiple] = useState(initial.multiple);
  const [withOptions, setWithOptions] = useState(initial.withOptions);
  const [later, setLater] = useState(initial.later);
  const [answers, setAnswers] = useState(initial.answers);
  const [caret, setCaret] = useState(initial.title.length);
  const [active, setActive] = useState<ComposerField | null>(null);
  const [query, setQuery] = useState("");
  const [hover, setHover] = useState({ list: "", index: 0 });
  const [error, setError] = useState<string | null>(null);
  const [canRetry, setCanRetry] = useState(false);
  const [batchCount, setBatchCount] = useState(0);

  // What the fields hold now, read after an await; and whether this sheet is still open.
  const latest = useRef({ title, body });
  latest.current = { title, body };
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    // When a send lands, clear the fields that still hold what was sent (in
    // whichever sheet is open now); anything typed meanwhile stays.
    const stop = onSent((sent) => {
      setTitle((current) => (current === sent.title ? "" : current));
      setBody((current) => (current === sent.body ? "" : current));
      setRestoredBanner(false);
    });
    return () => {
      mounted.current = false;
      stop();
    };
  }, []);

  const voice = useVoiceRecorder({
    file: audio,
    onFile: setAudio,
    onActive: setRecording,
  });

  /** Everything but the text, as stored with a draft. */
  const draftOf = () => ({
    title,
    body,
    assignee: fields.assignee,
    project: fields.project,
    side: fields.side,
    weight: fields.weight,
    priority: fields.priority,
    dueOn: fields.dueOn,
    dueTime,
    recurrence,
    later,
    withOptions,
    multiple,
    answers,
  });

  // Persist unsent draft locally so Escape, reload, or failed save never loses text.
  useEffect(() => {
    saveComposerDraft(me.handle, {
      title,
      body,
      assignee: fields.assignee,
      project: fields.project,
      side: fields.side,
      weight: fields.weight,
      priority: fields.priority,
      dueOn: fields.dueOn,
      dueTime,
      recurrence,
      later,
      withOptions,
      multiple,
      answers,
    });
  }, [
    me.handle,
    title,
    body,
    fields,
    dueTime,
    recurrence,
    later,
    withOptions,
    multiple,
    answers,
  ]);

  const known = {
    handles: actors.list.map((a) => a.handle),
    projects: projects.list.map((p) => p.slug),
  };

  /** One field changed, with what follows from it (side, agents on hard tasks). */
  const derive = (
    current: Fields,
    field: TokenField | ComposerField,
    value: string | null,
  ): Fields => {
    const key = field === "due" ? "dueOn" : field;
    const next = { ...current, [key]: value } as Fields;
    if (field === "project") {
      const project = value ? projects.bySlug.get(value) : undefined;
      next.side =
        project?.tier === "produkt"
          ? (current.side ?? project.focus ?? "produkt")
          : null;
    }
    if (field === "weight" && value === "hard") {
      const who = next.assignee
        ? actors.byHandle.get(next.assignee)
        : undefined;
      if (who?.kind === "agent") next.assignee = undefined;
    }
    return next;
  };

  const parsed = extractTokens(title, known);
  const effective = tokenOrder
    .filter((field) => parsed.values[field] && !picked.has(field))
    .reduce(
      (current, field) => derive(current, field, parsed.values[field] ?? null),
      fields,
    );

  const product = effective.project
    ? projects.bySlug.get(effective.project)?.tier === "produkt"
    : false;
  const values: PickerValues = {
    ...effective,
    assignee: effective.assignee === undefined ? me.handle : effective.assignee,
  };

  const token = active ? null : activeToken(title, caret);
  const listField: FieldKind | null = token?.field ?? active;

  // Natural date detection via server op `time.parse` (debounced cleanly).
  const [parseText, setParseText] = useState("");
  useEffect(() => {
    const candidate = title.slice(0, 400);
    if (fields.dueOn || recurrence || token || candidate.trim().length < 2) {
      setParseText("");
      return;
    }
    const timer = setTimeout(() => setParseText(candidate), 70);
    return () => clearTimeout(timer);
  }, [title, fields.dueOn, recurrence, token]);

  const parsedDateQuery = useQuery({
    ...opQuery("time.parse", { text: parseText, locale: language }),
    enabled: parseText.length >= 2,
    staleTime: 60_000,
    retry: false,
  });

  const dateMatch = (() => {
    if (fields.dueOn || recurrence || token) return null;
    const data = parsedDateQuery.data;
    const match = data?.match;
    if (!match) return null;
    if (match.kind === "range" && (!match.date || match.date < data.today))
      return null;
    if (!match.date && !match.recurrence) return null;
    if (suppressedDates.has(match.raw.toLowerCase())) return null;
    if (title.slice(match.start, match.end) !== match.raw) return null;
    return match;
  })();

  // Also allow natural dates when typing inside the `Fällig` combobox!
  const [dueSearchText, setDueSearchText] = useState("");
  useEffect(() => {
    if (active !== "due" || !query.trim()) {
      setDueSearchText("");
      return;
    }
    const timer = setTimeout(() => setDueSearchText(query.trim()), 70);
    return () => clearTimeout(timer);
  }, [active, query]);
  const duePickerParsed = useQuery({
    ...opQuery("time.parse", { text: dueSearchText, locale: language }),
    enabled: active === "due" && dueSearchText.length > 0,
    staleTime: 60_000,
    retry: false,
  }).data?.match;

  const pickerOptions = usePickerOptions(listField ?? "priority", values);
  const allOptions = (() => {
    if (listField === "assignee") {
      return pickerOptions.map((option) =>
        option.value === NONE
          ? { ...option, label: t("capture.pinboard") }
          : option,
      );
    }
    if (
      listField === "due" &&
      duePickerParsed?.date &&
      !pickerOptions.some((o) => o.value === duePickerParsed.date)
    ) {
      return [
        {
          value: duePickerParsed.date,
          label: duePickerParsed.label,
          hint: duePickerParsed.date,
          icon: <IconCalendar size={14} className="text-strom" />,
          keywords: [dueSearchText, duePickerParsed.raw],
        },
        ...pickerOptions,
      ];
    }
    return pickerOptions;
  })();

  const options = listField
    ? filterOptions(allOptions, token ? token.query : query).filter(
        (o) => !(token && o.value === NONE),
      )
    : [];

  const list = `${listField}:${token ? token.query : query}`;
  const highlight = hover.list === list ? hover.index : 0;
  const setHighlight = (index: number) => setHover({ list, index });

  const set = (field: TokenField | ComposerField, value: string | null) =>
    setFields((current) => derive(current, field, value));

  const pick = (field: ComposerField, value: string | null) => {
    set(field, value);
    if (field === "due") {
      setDueTime(null);
      setRecurrence(null);
      setAcceptedDate(null);
    }
    setPicked((current) => new Set(current).add(field));
  };

  // Where the caret goes after accepting a token, date, or split paste; applied before paint.
  const pendingCaret = useRef<number | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once the new title is rendered
  useLayoutEffect(() => {
    const position = pendingCaret.current;
    if (position === null) return;
    pendingCaret.current = null;
    titleRef.current?.setSelectionRange(position, position);
    setCaret(position);
  }, [title]);

  const acceptToken = (option: PickerOption) => {
    if (!token) return;
    set(token.field, option.value === NONE ? null : option.value);
    const next = cutToken(title, token.start, token.end);
    pendingCaret.current = next.caret;
    setTitle(next.text);
  };

  const acceptDateMatch = () => {
    if (!dateMatch) return;
    const next = cutToken(title, dateMatch.start, dateMatch.end);
    pendingCaret.current = next.caret;
    setTitle(next.text);
    setFields((current) => ({ ...current, dueOn: dateMatch.date }));
    setDueTime(dateMatch.time);
    setRecurrence(
      dateMatch.recurrence
        ? { ...dateMatch.recurrence, label: dateMatch.label }
        : null,
    );
    setAcceptedDate({ raw: dateMatch.raw, atCaret: next.caret });
    setError(null);
  };

  const dissolveAcceptedDate = () => {
    if (!acceptedDate) return;
    const before = title.slice(0, acceptedDate.atCaret);
    const after = title.slice(acceptedDate.atCaret);
    const glueLeft = before && !before.endsWith(" ") ? " " : "";
    const glueRight = after && !after.startsWith(" ") ? " " : "";
    const restored = `${before}${glueLeft}${acceptedDate.raw}${glueRight}${after}`;
    pendingCaret.current =
      before.length + glueLeft.length + acceptedDate.raw.length;
    setTitle(restored);
    setFields((current) => ({ ...current, dueOn: null }));
    setDueTime(null);
    setRecurrence(null);
    setSuppressedDates((prev) =>
      new Set(prev).add(acceptedDate.raw.toLowerCase()),
    );
    setAcceptedDate(null);
  };

  const clearDue = () => {
    setFields((current) => ({ ...current, dueOn: null }));
    setDueTime(null);
    setRecurrence(null);
    setAcceptedDate(null);
  };

  const clearDraft = () => {
    clearComposerDraft(me.handle);
    setTitle("");
    setBody("");
    setAudio(null);
    upload.current = null;
    setFields({
      assignee: seed.pinnwand ? null : undefined,
      project: seed.project ?? null,
      side: seed.side ?? null,
      weight: "easy",
      priority: "mid",
      dueOn: null,
    });
    setDueTime(null);
    setRecurrence(null);
    setAcceptedDate(null);
    setSuppressedDates(new Set());
    setLater(!!seed.backlog);
    setWithOptions(false);
    setAnswers(["", ""]);
    setDetailsOpen(false);
    setRestoredBanner(false);
    setPasteNotice(null);
    setError(null);
    setCanRetry(false);
    titleRef.current?.focus();
  };

  // Why a recurrence cannot become a routine; the task is then created once.
  // A routine has no answer options, priority or backlog, so those keep it a task.
  const routineBlocker = !recurrence
    ? null
    : !effective.project
      ? t("capture.routineNeedsProject")
      : effective.assignee === null ||
          (effective.assignee &&
            actors.byHandle.get(effective.assignee)?.kind === "agent" &&
            effective.weight !== "easy")
        ? t("capture.routineNeedsPerson")
        : (withOptions && answers.some((a) => a.trim())) ||
            effective.priority !== "mid" ||
            later
          ? t("capture.routineLimits")
          : null;
  const canCreateRoutine = Boolean(recurrence && !routineBlocker);

  const create = useMutation({
    mutationFn: async ({
      input,
      audio,
      routine,
    }: {
      input: Omit<Parameters<typeof op<"task.create">>[1], "title"> & {
        title: string;
      };
      audio: File | null;
      routine: ComposerRecurrence | null;
      /** Creating several in a row: the sheet's own counter confirms, no toast. */
      quiet: boolean;
    }) => {
      if (routine && input.project && input.assignee !== null) {
        const created = await op("routine.create", {
          title: input.title,
          body: input.body ?? undefined,
          project: input.project,
          assignee: input.assignee ?? me.handle,
          weight: input.weight,
          time: routine.time,
          weekdays: routine.weekdays,
          everyWeeks: routine.everyWeeks,
        });
        return {
          kind: "routine" as const,
          routine: created,
          label: routine.label,
        };
      }
      const { status, ...placement } = input;
      if (!audio) {
        const task = await op("task.create", input);
        return { kind: "task" as const, task };
      }
      if (upload.current?.audio !== audio) {
        const { id } = await uploadFile(audio);
        upload.current = { audio, id };
      }
      const task = await op("source.voice", {
        ...placement,
        title: input.title || undefined,
        body: input.body ?? undefined,
        fileId: upload.current.id,
      });
      if (status === "backlog")
        await op("task.status", { id: task.num, status: "backlog" });
      return { kind: "task" as const, task };
    },
    onSuccess: (created, { quiet }) => {
      if (created.kind === "routine") {
        void client.invalidateQueries({ queryKey: opKey("routine.list") });
        toast(t("capture.routineCreated", { label: created.label }), {
          description: created.routine.title,
          action: {
            label: t("capture.viewRoutine"),
            onClick: () =>
              void navigate({ to: "/asse", search: { tab: "hebel" } }),
          },
        });
        return;
      }
      void client.invalidateQueries({ queryKey: opKey("task.list") });
      if (quiet) return;
      const { task } = created;
      const owner = task.assigneeId
        ? actors.byId.get(task.assigneeId)
        : undefined;
      const params = { taskId: taskId(task.num) };
      const message =
        task.status === "backlog"
          ? t("capture.createdBacklog", params)
          : !task.assigneeId
            ? t("capture.createdPinboard", params)
            : owner && owner.handle !== me.handle
              ? t("capture.createdAssigned", {
                  ...params,
                  name:
                    owner.kind === "agent"
                      ? owner.handle
                      : owner.name.split(" ")[0],
                })
              : t("capture.created", params);
      toast(message, {
        description: task.title,
        action: { label: t("capture.open"), onClick: () => openTask(task.num) },
      });
    },
  });

  // What the server takes from me; a person has no limit.
  const titleLimit = textLimit("title", me.kind);
  const bodyLimit = textLimit("body", me.kind);
  const titleCount = charCount(parsed.title);
  const bodyCount = charCount(body.trim());
  const titleTooLong = titleCount > titleLimit;
  const bodyTooLong = bodyCount > bodyLimit;

  const submit = async (stay: boolean) => {
    const final = effective;
    if (recording) return;
    if (!parsed.title && !audio) {
      setError(t("capture.missingTitle"));
      setCanRetry(false);
      titleRef.current?.focus();
      return;
    }
    const tooLong = lengthProblem(parsed.title, body.trim(), me.kind, language);
    if (tooLong) {
      setError(tooLong.message);
      setCanRetry(false);
      if (tooLong.field === "body") {
        setDetailsOpen(true);
        bodyRef.current?.focus();
      } else titleRef.current?.focus();
      return;
    }
    const optionList = answers.map((a) => a.trim()).filter(Boolean);
    if (withOptions && optionList.length === 1) {
      setError(t("capture.answerOptionsRule"));
      setCanRetry(false);
      setDetailsOpen(true);
      return;
    }
    if (withOptions && new Set(optionList).size !== optionList.length) {
      setError(t("capture.distinctOptions"));
      setCanRetry(false);
      setDetailsOpen(true);
      return;
    }

    const tier = final.project
      ? projects.bySlug.get(final.project)?.tier
      : undefined;
    const trimmedBody = body.trim();
    const dueTimeLabel = dueTime
      ? t("webTasks.composerDueTime", { time: dueTime })
      : null;
    const withTimeBody =
      dueTime &&
      dueTimeLabel &&
      !canCreateRoutine &&
      !parsed.title.includes(dueTime) &&
      !trimmedBody.includes(dueTime)
        ? trimmedBody
          ? `${dueTimeLabel}\n\n${trimmedBody}`
          : dueTimeLabel
        : trimmedBody || undefined;

    const sent = { title, body };
    const args: SendArgs = {
      audio,
      routine: canCreateRoutine ? recurrence : null,
      quiet: stay,
      input: {
        title: parsed.title,
        body: withTimeBody,
        assignee: final.assignee,
        project: final.project ?? undefined,
        side: tier === "produkt" ? (final.side ?? undefined) : undefined,
        weight: final.weight,
        priority: final.priority,
        dueOn: final.dueOn ?? undefined,
        status: later ? "backlog" : undefined,
        multiple:
          (withOptions && optionList.length >= 2 && multiple) || undefined,
        options: withOptions && optionList.length >= 2 ? optionList : undefined,
      },
    };
    const remember = () => {
      // Remember the chosen project for the next capture (when not pinned by route).
      if (!seed.pinnwand)
        saveComposerDefaults(me.handle, {
          project: final.project,
          side: tier === "produkt" ? final.side : null,
        });
    };
    await send(args, sent, stay, remember);
  };

  type SendArgs = Parameters<typeof create.mutateAsync>[0];
  /** The send that failed while newer text was already in the fields. */
  const [unsent, setUnsent] = useState<{
    args: SendArgs;
    sent: { title: string; body: string };
  } | null>(null);

  const send = async (
    args: SendArgs,
    sent: { title: string; body: string },
    stay: boolean,
    onSaved?: () => void,
    /** Resending an earlier failure: the fields hold newer text, leave them. */
    resend = false,
  ) => {
    if (!beginSend(sent)) {
      setError(t("capture.waitForSave"));
      setCanRetry(false);
      return;
    }
    setUnsent(null);
    // Several in a row: the field is free for the next title at once.
    if (stay && !resend) {
      setTitle("");
      setBody("");
      setAudio(null);
    }
    try {
      await create.mutateAsync(args);
      onSaved?.();
      endSend(me.handle, true);
      if (!mounted.current) return;
      setError(null);
      setCanRetry(false);
      setPasteNotice(null);
      const untouched =
        latest.current.title === sent.title &&
        latest.current.body === sent.body;
      // Close only if nothing was typed while the send ran.
      if (!stay && untouched) return onClose();
      setBatchCount((c) => c + 1);
      setAudio(null);
      upload.current = null;
      setAnswers(["", ""]);
      setWithOptions(false);
      setMultiple(false);
      if (untouched || (stay && !resend)) {
        setFields((current) => ({
          ...current,
          dueOn: null,
          priority: "mid",
          weight: "easy",
        }));
        setDueTime(null);
        setRecurrence(null);
        setAcceptedDate(null);
        setSuppressedDates(new Set());
      }
      titleRef.current?.focus();
    } catch (failure) {
      endSend(me.handle, false);
      const unreachable =
        !(failure instanceof ApiError) || failure.code === "internal";
      const reason = unreachable ? t("capture.noServer") : errorText(failure);
      const message = unreachable
        ? t("capture.saveFailed", { reason })
        : reason;
      if (!mounted.current) {
        // Sheet closed meanwhile: put the text back in the draft and say so.
        if (!loadComposerDraft(me.handle))
          saveComposerDraft(me.handle, { ...draftOf(), ...sent });
        return void toast(message, {
          description: t("capture.draftWaits"),
        });
      }
      const free = !latest.current.title.trim() && !latest.current.body.trim();
      if (free) {
        // Nothing new typed: the text comes back to the fields.
        setTitle(sent.title);
        setBody(sent.body);
        if (args.audio) setAudio(args.audio);
        setError(message);
      } else {
        // Newer text is in the fields: keep it, and keep the failed one to resend.
        setUnsent({ args, sent });
        setError(
          t("webTasks.composerNotSaved", {
            title: args.input.title,
            reason,
          }),
        );
      }
      setCanRetry(true);
    }
  };

  const listKeys = (
    event: KeyboardEvent,
    onSelectOption: (option: PickerOption) => void,
  ) => {
    if (!options.length) return false;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const delta = event.key === "ArrowDown" ? 1 : -1;
      setHighlight((highlight + delta + options.length) % options.length);
      return true;
    }
    if (event.key === "Enter" && !event.metaKey && !event.ctrlKey) {
      const option = options[highlight];
      if (option && !option.disabled) {
        event.preventDefault();
        onSelectOption(option);
        return true;
      }
    }
    return false;
  };

  const onTitlePaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    const raw = event.clipboardData.getData("text/plain");
    if (!raw) return;
    const start = event.currentTarget.selectionStart ?? title.length;
    const end = event.currentTarget.selectionEnd ?? title.length;
    const split = splitPastedText(raw, title, start, end, body);
    if (!split) return;
    event.preventDefault();
    pendingCaret.current = split.caret;
    setTitle(split.title);
    setBody(split.body);
    setDetailsOpen(true);
    setPasteNotice(t("capture.pastedDetails"));
    setError(null);
  };

  const onTitleKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      void submit(true);
      return;
    }
    if (token) {
      if (listKeys(event, acceptToken)) return;
      if (event.key === "Tab" && options[highlight]) {
        event.preventDefault();
        acceptToken(options[highlight]);
        return;
      }
    }
    if (event.key === "Tab" && !event.shiftKey && dateMatch) {
      event.preventDefault();
      acceptDateMatch();
      return;
    }
    if (
      event.key === "Backspace" &&
      acceptedDate &&
      event.currentTarget.selectionStart === acceptedDate.atCaret &&
      event.currentTarget.selectionEnd === acceptedDate.atCaret
    ) {
      event.preventDefault();
      dissolveAcceptedDate();
      return;
    }
    if (event.key === "Enter" && event.nativeEvent.isComposing) return;
    if (event.key === "Enter" && event.shiftKey) {
      // A title has one line: Shift+Enter continues in the details.
      event.preventDefault();
      setDetailsOpen(true);
      requestAnimationFrame(() => bodyRef.current?.focus());
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      void submit(false);
    }
  };

  const moveOverflowToDetails = () => {
    const raw = title.trim();
    const chars = Array.from(raw);
    if (chars.length <= LONG_TITLE) return;
    const headRaw = chars.slice(0, LONG_TITLE).join("");
    const breakAt = headRaw.lastIndexOf(" ");
    const cut = breakAt >= 40 ? breakAt : LONG_TITLE;
    const head = chars.slice(0, cut).join("").trim();
    const tail = chars.slice(cut).join("").trim();
    setTitle(head);
    setBody((prev) => (prev.trim() ? `${tail}\n\n${prev.trim()}` : tail));
    setDetailsOpen(true);
    setError(null);
  };

  const dueDate = effective.dueOn
    ? dueLabel(effective.dueOn, new Date(), language)
    : null;
  const dueDisplay = (() => {
    if (recurrence) return recurrence.label;
    return dueDate && dueTime ? `${dueDate}, ${dueTime}` : dueDate;
  })();

  const fieldDisplay: Record<ComposerField, ReactNode> = {
    assignee:
      effective.assignee === null
        ? t("capture.pinboard")
        : (() => {
            const who = actors.byHandle.get(effective.assignee ?? me.handle);
            return who ? (
              <span className="flex items-center gap-1.5">
                <Avatar actor={who} size="xs" className="-ml-1" />
                {who.handle === me.handle
                  ? t("capture.me")
                  : who.kind === "agent"
                    ? who.handle
                    : who.name}
              </span>
            ) : null;
          })(),
    project: effective.project ? (
      <span className="flex items-center gap-[7px]">
        <Bead hue={projects.hue(effective.project)} />
        {projects.bySlug.get(effective.project)?.name}
      </span>
    ) : null,
    due: dueDisplay ? (
      <span className="flex items-center gap-1.5">
        <IconCalendar size={13} className="text-strom" />
        {dueDisplay}
      </span>
    ) : null,
    priority:
      effective.priority === "mid" ? null : (
        <span className="flex items-center gap-1.5">
          <IconFlag
            size={13}
            className={
              effective.priority === "high" ? "text-glut" : "text-text-3"
            }
          />
          {t(priorityKey[effective.priority])}
        </span>
      ),
    side:
      product && effective.side ? (
        <span className="flex items-center gap-1.5">
          <MetalFill
            kind={effective.side === "sales" ? "rose" : "gunmetal"}
            className="size-2 rounded-full"
          />
          {t(sideKey[effective.side])}
        </span>
      ) : null,
    weight: (
      <span className="flex items-center gap-1.5">
        <WeightGlyph weight={effective.weight} className="text-text-2" />
        {t(weightKey[effective.weight])}
      </span>
    ),
  };

  const visibleFields: ComposerField[] = [
    ...primaryComposerFields,
    ...(detailsOpen
      ? secondaryFields.filter((f) => f !== "side" || product)
      : []),
  ];

  const renderFieldChip = (field: ComposerField) => {
    const focused = active === field;
    const display = fieldDisplay[field];
    const hasValue =
      field === "due"
        ? Boolean(dueDisplay)
        : field === "priority"
          ? effective.priority !== "mid"
          : Boolean(display);
    return (
      <div key={field} className="relative flex shrink-0 items-center">
        <input
          aria-label={t(fieldKey[field])}
          role="combobox"
          aria-expanded={focused}
          aria-controls={focused ? listId : undefined}
          aria-activedescendant={
            focused && options.length ? `${listId}-${highlight}` : undefined
          }
          value={focused ? query : ""}
          onFocus={() => {
            setActive(field);
            setQuery("");
          }}
          onBlur={(event) => {
            if (
              event.relatedTarget instanceof Node &&
              optionBoxRef.current?.contains(event.relatedTarget)
            )
              return;
            setActive((current) => (current === field ? null : current));
          }}
          onChange={(event) => setQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              void submit(true);
              return;
            }
            const advance = () => {
              const next = visibleFields[visibleFields.indexOf(field) + 1];
              if (next)
                document
                  .querySelector<HTMLInputElement>(
                    `[data-composer-field="${next}"]`,
                  )
                  ?.focus();
              else titleRef.current?.focus();
            };
            if (
              listKeys(event, (option) => {
                pick(field, option.value === NONE ? null : option.value);
                setQuery("");
                advance();
              })
            )
              return;
            if (
              event.key === "Backspace" &&
              !query &&
              (field === "project" || field === "due")
            ) {
              if (field === "due") clearDue();
              else pick("project", null);
            }
            if (event.key === "Escape" && query) {
              event.stopPropagation();
              setQuery("");
            }
          }}
          data-composer-field={field}
          placeholder={
            focused
              ? field === "due"
                ? t("capture.dateExample")
                : t("capture.search")
              : undefined
          }
          className={cx(
            "peer h-8 rounded-full px-3 text-meta outline-none pointer-coarse:h-11",
            focused
              ? "w-40 bg-strom/18 text-text shadow-[inset_0_0_0_1.5px_rgb(111_157_255/0.7)] placeholder:text-text-2"
              : "absolute inset-0 w-full cursor-pointer text-transparent caret-transparent opacity-0",
          )}
        />
        {!focused && (
          <span
            aria-hidden="true"
            className={cx(
              "pointer-events-none flex h-8 items-center gap-1.5 rounded-full px-3 text-meta font-medium whitespace-nowrap transition-colors duration-150 peer-hover:bg-fill-3 pointer-coarse:h-11 pointer-coarse:px-4 pointer-coarse:text-body",
              hasValue
                ? field === "due"
                  ? "bg-strom/14 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.35)]"
                  : field === "priority" && effective.priority === "high"
                    ? "bg-glut/14 text-text shadow-[inset_0_0_0_1px_rgb(255_111_74/0.38)]"
                    : "bg-fill-1 text-text shadow-[inset_0_0_0_1px_var(--color-line),inset_0_1px_0_rgb(255_255_255/0.08)]"
                : "bg-fill-1/70 text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)]",
              field === "due" && dueDisplay && "pr-7",
            )}
          >
            {field === "due" && !dueDisplay && (
              <IconCalendar size={13} className="text-text-3" />
            )}
            {field === "priority" && effective.priority === "mid" && (
              <IconFlag size={13} className="text-text-3" />
            )}
            {display ?? t(fieldKey[field])}
          </span>
        )}
        {!focused && field === "due" && dueDisplay && (
          <button
            type="button"
            aria-label={t("capture.removeDate")}
            onClick={(event) => {
              event.stopPropagation();
              clearDue();
            }}
            className="press absolute right-1.5 flex size-5 items-center justify-center rounded-full text-text-2 hover-fine:bg-fill-3 hover-fine:text-text focus-visible:outline-solid"
          >
            <IconClose size={11} />
          </button>
        )}
      </div>
    );
  };

  const extraCount =
    Number(body.trim().length > 0) +
    Number(effective.weight !== "easy") +
    Number(withOptions) +
    Number(later);

  const ready = !recording && (parsed.title.length > 0 || audio !== null);
  const optionBox = "well mx-4 mt-2 rounded-[16px]";

  return (
    // Ctrl/⌘+Enter creates and stays open from any field.
    // biome-ignore lint/a11y/noStaticElementInteractions: a shortcut for the whole form, not a control
    <div
      className="flex min-h-0 flex-col"
      onKeyDown={(event) => {
        if (
          event.key === "Enter" &&
          (event.metaKey || event.ctrlKey) &&
          !event.defaultPrevented
        ) {
          event.preventDefault();
          void submit(true);
        }
      }}
    >
      <span
        aria-hidden="true"
        className="mx-auto mt-2.5 -mb-1 h-[5px] w-10 shrink-0 rounded-full bg-contrast/30 sm:hidden"
      />
      <div className="min-h-0 max-sm:overflow-y-auto max-sm:overscroll-contain">
        {restoredBanner && (
          <div className="flex items-center justify-between gap-3 border-b border-line px-6 py-2 text-[12.5px] text-text-2 max-sm:px-5">
            <span>{t("capture.restoredDraft")}</span>
            <button
              type="button"
              onClick={clearDraft}
              className="press rounded-full px-2 py-0.5 font-medium text-text-2 transition-colors duration-150 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid"
            >
              {t("capture.discard")}
            </button>
          </div>
        )}

        <div className="px-6 pt-5 max-sm:px-5">
          <Textarea
            ref={titleRef}
            bare
            autoFocus
            data-own-size
            enterKeyHint="done"
            aria-label={t("capture.titleLabel")}
            role="combobox"
            aria-expanded={!!token}
            aria-controls={token ? listId : undefined}
            aria-activedescendant={
              token && options.length ? `${listId}-${highlight}` : undefined
            }
            aria-invalid={!!error || titleTooLong}
            placeholder={t("capture.titlePlaceholder")}
            value={title}
            onChange={(event) => {
              setTitle(event.target.value);
              setCaret(event.target.selectionStart);
              setAcceptedDate(null);
              setPasteNotice(null);
              setError(null);
              setCanRetry(false);
            }}
            onPaste={onTitlePaste}
            onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
            onKeyDown={onTitleKey}
            onFocus={() => setActive(null)}
            className="max-h-[112px] overflow-y-auto text-[21px] leading-[27px] font-semibold tracking-[-0.015em] max-sm:text-[23px] max-sm:leading-[29px]"
          />

          {/* Live natural date suggestion chip: Tab accepts, Backspace dissolves. */}
          {dateMatch && (
            <div className="mt-2 flex items-center gap-1.5">
              <button
                type="button"
                onClick={acceptDateMatch}
                className="press inline-flex h-8 items-center gap-2 rounded-full bg-strom/16 pr-2.5 pl-3 text-meta font-medium text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.4)] outline-none transition-colors duration-150 hover-fine:bg-strom/24 focus-visible:outline-solid pointer-coarse:h-10"
              >
                <IconCalendar size={13} className="shrink-0 text-strom" />
                <span>{dateMatch.label}</span>
                <Kbd keys={["Tab"]} className="max-sm:hidden" />
              </button>
              <button
                type="button"
                aria-label={t("capture.hideDate")}
                onClick={() =>
                  setSuppressedDates((prev) =>
                    new Set(prev).add(dateMatch.raw.toLowerCase()),
                  )
                }
                className="press flex size-7 items-center justify-center rounded-full text-text-3 hover-fine:bg-fill-2 hover-fine:text-text focus-visible:outline-solid pointer-coarse:size-10"
              >
                <IconClose size={12} />
              </button>
            </div>
          )}

          {/* A long title is offered a move into the details; only the server's limit refuses it. */}
          {(titleCount > LONG_TITLE || titleCount >= titleLimit - 30) && (
            <div className="mt-1.5 flex items-center justify-between gap-2 text-[12.5px]">
              <span
                className={cx(
                  "tabular font-mono",
                  titleTooLong ? "font-semibold text-glut" : "text-text-3",
                )}
              >
                {Number.isFinite(titleLimit)
                  ? t("capture.titleCount", {
                      count: titleCount,
                      limit: titleLimit,
                    })
                  : t("capture.titleCountUncapped", { count: titleCount })}
                {titleTooLong &&
                  t("capture.countOver", { count: titleCount - titleLimit })}
              </span>
              {titleCount > LONG_TITLE && (
                <button
                  type="button"
                  onClick={moveOverflowToDetails}
                  className="press rounded-full bg-fill-2 px-2.5 py-0.5 text-[12px] font-medium text-text hover-fine:bg-fill-3 focus-visible:outline-solid"
                >
                  {t("capture.overflowToDetails")}
                </button>
              )}
            </div>
          )}

          {token && (
            <div className="well -mx-2 mt-2 mb-1 rounded-[16px] max-sm:-mx-1">
              <OptionList
                id={listId}
                options={options}
                highlight={highlight}
                onPick={acceptToken}
              />
            </div>
          )}

          {routineBlocker && (
            <p className="mt-2 text-[12.5px] text-text-2">
              {t("capture.routineOnce", {
                reason: routineBlocker,
                date: dueDate ?? t("capture.nextDate"),
              })}
            </p>
          )}

          {detailsOpen && (
            <>
              <div className="mt-2.5 flex items-start gap-2 border-t border-line/70 pt-2.5">
                <Textarea
                  ref={bodyRef}
                  bare
                  aria-label={t("capture.descriptionLabel")}
                  placeholder={t("capture.descriptionPlaceholder")}
                  value={body}
                  onChange={(event) => {
                    setBody(event.target.value);
                    setPasteNotice(null);
                    setError(null);
                    setCanRetry(false);
                  }}
                  enterKeyHint="send"
                  onKeyDown={(event) => {
                    // Enter sends, as in the title; Shift+Enter breaks the line.
                    if (event.key !== "Enter" || event.shiftKey) return;
                    if (event.nativeEvent.isComposing) return;
                    event.preventDefault();
                    void submit(event.metaKey || event.ctrlKey);
                  }}
                  onFocus={() => setActive(null)}
                  className="max-h-40 min-w-0 flex-1 overflow-y-auto text-body text-text-2"
                />
                <DictateButton
                  field={bodyRef}
                  onText={(next) => {
                    setBody(next);
                    setError(null);
                  }}
                  className="-mt-1 -mr-1.5"
                />
              </div>
              <div>
                {pasteNotice && (
                  <p className="mt-1 text-[12.5px] text-text-3">
                    {pasteNotice}
                  </p>
                )}
                {bodyCount >= bodyLimit - 150 && (
                  <p
                    className={cx(
                      "mt-1 tabular font-mono text-[12.5px]",
                      bodyTooLong ? "font-semibold text-glut" : "text-text-3",
                    )}
                  >
                    {t("capture.detailsCount", {
                      count: bodyCount,
                      limit: bodyLimit,
                    })}
                    {bodyTooLong &&
                      t("capture.countOver", { count: bodyCount - bodyLimit })}
                  </p>
                )}
              </div>
            </>
          )}

          {error && (
            <div className="mt-1.5 flex flex-wrap items-center gap-2">
              <div className="min-w-0 flex-1">
                <FieldMessage>{error}</FieldMessage>
              </div>
              {canRetry && (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={create.isPending}
                  onClick={() =>
                    void (unsent
                      ? send(unsent.args, unsent.sent, true, undefined, true)
                      : submit(false))
                  }
                >
                  {t("capture.tryAgain")}
                </Button>
              )}
            </div>
          )}
        </div>

        {/* Primary meta row: strictly four controls (Who, Project, Due, Priority) plus "+ Mehr". */}
        <div className="flex flex-wrap items-center gap-1.5 px-6 pt-3.5 max-sm:px-5">
          {primaryComposerFields.map(renderFieldChip)}

          <button
            type="button"
            aria-expanded={detailsOpen}
            onClick={() => setDetailsOpen((open) => !open)}
            className={cx(
              "press ml-auto flex h-8 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-meta font-medium whitespace-nowrap outline-none transition-colors duration-150 focus-visible:outline-solid pointer-coarse:h-11 pointer-coarse:px-3.5",
              detailsOpen
                ? "bg-fill-2 text-text"
                : "text-text-2 hover-fine:bg-fill-1 hover-fine:text-text",
            )}
          >
            {detailsOpen ? (
              <>
                <span>{t("capture.less")}</span>
                <IconChevron size={12} className="-rotate-90" />
              </>
            ) : (
              <>
                <IconPlus size={12} />
                <span>{t("capture.more")}</span>
                {extraCount > 0 && (
                  <span className="tabular flex size-4 items-center justify-center rounded-full bg-fill-3 text-[11px] font-semibold text-text">
                    {extraCount}
                  </span>
                )}
              </>
            )}
          </button>
        </div>

        {/* Secondary controls tucked cleanly behind "+ Mehr". */}
        {detailsOpen && (
          <div className="flex flex-wrap items-center gap-1.5 px-6 pt-2.5 max-sm:px-5">
            {secondaryFields
              .filter((f) => f !== "side" || product)
              .map(renderFieldChip)}
            <Tooltip
              content={t("capture.laterHint", {
                backlog: t("nav.backlogHint"),
              })}
            >
              <button
                type="button"
                onClick={() => setLater(!later)}
                aria-pressed={later}
                className={cx(
                  "press flex h-8 shrink-0 items-center gap-1.5 rounded-full px-3 text-meta font-medium whitespace-nowrap outline-none transition-colors duration-150 focus-visible:outline-solid pointer-coarse:h-11",
                  later
                    ? "bg-fill-2 text-text shadow-[inset_0_0_0_1px_var(--color-line)]"
                    : "text-text-2 hover-fine:bg-fill-1 hover-fine:text-text",
                )}
              >
                <IconBacklog size={13} />
                {t("capture.later")}
              </button>
            </Tooltip>
            <button
              type="button"
              onClick={() => setWithOptions(!withOptions)}
              aria-pressed={withOptions}
              className={cx(
                "press flex h-8 shrink-0 items-center gap-1 rounded-full px-3 text-meta font-medium whitespace-nowrap outline-none transition-colors duration-150 focus-visible:outline-solid pointer-coarse:h-11",
                withOptions
                  ? "bg-fill-2 text-text shadow-[inset_0_0_0_1px_var(--color-line)]"
                  : "text-text-2 hover-fine:bg-fill-1 hover-fine:text-text",
              )}
            >
              <IconPlus size={12} />
              {t("capture.answerOptions")}
            </button>
            <button
              type="button"
              disabled={create.isPending}
              onClick={() => {
                onClose();
                openTranscript();
              }}
              className="press flex h-8 shrink-0 items-center gap-1.5 rounded-full px-3 text-meta font-medium whitespace-nowrap text-text-2 outline-none transition-colors duration-150 hover-fine:bg-fill-1 hover-fine:text-text focus-visible:outline-solid disabled:opacity-45 pointer-coarse:h-11"
            >
              <IconTranscript size={13} />
              {t("capture.transcript")}
            </button>
          </div>
        )}

        {active && (
          <div
            key={active}
            ref={(element) => {
              optionBoxRef.current = element;
              reveal(element);
            }}
            className={optionBox}
          >
            <OptionList
              id={listId}
              options={options}
              highlight={highlight}
              current={
                active === "assignee"
                  ? effective.assignee === null
                    ? NONE
                    : (effective.assignee ?? me.handle)
                  : active === "due"
                    ? (effective.dueOn ?? NONE)
                    : (effective[active] ?? NONE)
              }
              onPick={(option) => {
                pick(active, option.value === NONE ? null : option.value);
                setQuery("");
                setActive(null);
              }}
              footer={
                active === "due" ? (
                  <label className="flex items-center gap-2 border-t border-line px-3 py-2 text-meta text-text-2">
                    {t("capture.chooseDate")}
                    <input
                      type="date"
                      value={effective.dueOn ?? ""}
                      onBlur={(event) => {
                        if (
                          event.relatedTarget instanceof Node &&
                          optionBoxRef.current?.contains(event.relatedTarget)
                        )
                          return;
                        setActive((current) =>
                          current === "due" ? null : current,
                        );
                      }}
                      onChange={(event) => {
                        if (event.target.value) {
                          pick("due", event.target.value);
                          setActive(null);
                        }
                      }}
                      className="well ml-auto h-8 rounded-[10px] px-2.5 text-meta text-text outline-none [color-scheme:dark] focus-visible:outline-solid"
                    />
                  </label>
                ) : undefined
              }
            />
          </div>
        )}

        {detailsOpen && withOptions && (
          <div className="grid gap-1.5 px-6 pt-3 max-sm:px-5 sm:grid-cols-2">
            <label className="sm:col-span-2">
              <input
                type="checkbox"
                checked={multiple}
                onChange={(event) => setMultiple(event.target.checked)}
              />{" "}
              {t("capture.multiple")}
            </label>
            {answers.map((answer, index) => (
              <input
                // biome-ignore lint/suspicious/noArrayIndexKey: fixed answer slots
                key={index}
                aria-label={t("capture.option", { number: index + 1 })}
                placeholder={t("capture.option", { number: index + 1 })}
                maxLength={fieldLimits.answerOption}
                value={answer}
                onChange={(event) => {
                  const next = [...answers];
                  next[index] = event.target.value;
                  if (
                    index === next.length - 1 &&
                    next.length < 4 &&
                    event.target.value
                  )
                    next.push("");
                  setAnswers(next);
                  setError(null);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void submit(event.metaKey || event.ctrlKey);
                  }
                }}
                className={cx(fieldStyle, "h-10 rounded-[12px]")}
              />
            ))}
          </div>
        )}

        {/* Dedicated audio row: never collides with footer buttons or shortcut hints. */}
        <VoiceRow
          key={incomingAudio.revision}
          file={audio}
          onFile={setAudio}
          busy={create.isPending}
          voice={voice}
        />
      </div>

      <div className="flex shrink-0 items-center gap-2.5 px-6 pt-4 pb-5 max-sm:px-5 max-sm:pt-4 max-sm:pb-[max(20px,var(--safe-bottom))]">
        {!audio && !voice.active && (
          <VoiceTrigger busy={create.isPending} voice={voice} />
        )}

        {batchCount > 0 && (
          <span className="tabular text-[12.5px] text-text-3">
            {t("capture.batchCreated", { count: batchCount })}
          </span>
        )}

        <Button
          variant="primary"
          size={phone ? "lg" : "md"}
          data-sound="press"
          className="ml-auto shrink-0"
          disabled={!ready || create.isPending}
          onClick={() => void submit(false)}
        >
          {audio
            ? t("capture.save")
            : canCreateRoutine
              ? t("capture.createRoutine")
              : later
                ? t("capture.putInBacklog")
                : effective.assignee === null
                  ? t("capture.putOnPinboard")
                  : t("capture.create")}
          <Kbd
            keys={["↵"]}
            className={cx("-mr-1.5 max-sm:hidden", kbdOnChrome)}
          />
        </Button>
      </div>
    </div>
  );
}
