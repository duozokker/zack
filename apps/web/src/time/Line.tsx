import { keepPreviousData, useQuery } from "@tanstack/react-query";
import type { OpInput, OpOutput } from "@zack/core";
import { fieldLimits } from "@zack/core/text-limits";
import {
  type KeyboardEvent,
  type MouseEvent,
  type Ref,
  useDeferredValue,
  useId,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { type Translate, useLanguage, useT } from "../i18n";
import { errorText, op, opQuery } from "../lib/api";
import { useMe, useProjects } from "../shell/data";
import { Bead } from "../ui/Bead";
import { cx } from "../ui/cx";
import { IconClock, IconPin, IconPlay, IconPlus } from "../ui/icons";
import { toast } from "../ui/Toast";
import { useTimeWrite } from "./actions";
import { duration, type Entry } from "./model";
import { useTimer } from "./Timer";

type Parsed = OpOutput<"time.phrase">;
type Choice = Parsed["choices"][number];
type Favourites = OpOutput<"time.favourites">;
type Place = Favourites["projects"][number];
export type LineHandle = { fill: (text: string) => void; focus: () => void };

/** An entry as words for the line: add the day ("gestern", "3.12.") and Enter. */
export const phraseOf = (entry: Entry) =>
  `${[
    duration(entry.seconds),
    entry.task
      ? `Z-${entry.task.num}`
      : entry.project
        ? `#${entry.project.slug}`
        : "",
    entry.description,
  ]
    .filter(Boolean)
    .join(" ")} `;

/** Six things to start again: pinned first, then the last distinct ones. */
export const capsuleCount = 6;
/** Four projects tracked on lately; client work shows the client. */
export const projectCount = 4;

export type Capsule = {
  key: string;
  label: string;
  detail: string;
  pinned: boolean;
  slug: string | null;
  start: OpInput<"time.start">;
  /** Pin from this entry, or unpin this favourite. */
  pin: { from: string } | { id: string };
};

const placeLabel = (project: Place | null, t: Translate) =>
  project?.client && !project.name.includes(project.client.name)
    ? `${project.client.name} · ${project.name}`
    : (project?.name ?? t("webTime.ohneProjekt"));

/** What one click should start again, and the projects worked on lately. */
export function useQuickStarts() {
  const t = useT();
  const me = useMe();
  const timer = useTimer();
  const data = useQuery(
    opQuery("time.favourites", {
      actor: me.handle,
      limit: capsuleCount + 2,
      projectLimit: projectCount,
    }),
  ).data;
  const running = timer?.entry;
  const same = (
    project: { slug: string } | null,
    task: { num: number } | null,
    description: string,
  ) =>
    Boolean(
      running &&
        running.project?.slug === project?.slug &&
        running.task?.num === task?.num &&
        running.description === description,
    );
  const capsules: Capsule[] = [
    ...(data?.favourites ?? []).map((item) => ({
      key: `f-${item.id}`,
      label:
        item.label ||
        item.description ||
        item.task?.title ||
        item.project?.name ||
        t("webTime.ohneProjekt"),
      detail: placeLabel(item.project, t),
      pinned: true,
      slug: item.project?.slug ?? null,
      start: { favourite: item.id },
      pin: { id: item.id },
      running: same(item.project, item.task, item.description),
    })),
    ...(data?.recents ?? []).map((item) => ({
      key: `r-${item.entryId}`,
      label:
        item.description ||
        item.task?.title ||
        item.project?.name ||
        t("webTime.ohneProjekt"),
      detail: placeLabel(item.project, t),
      pinned: false,
      slug: item.project?.slug ?? null,
      start: { from: item.entryId },
      pin: { from: item.entryId },
      running: same(item.project, item.task, item.description),
    })),
  ]
    .filter((item) => !item.running)
    .slice(0, capsuleCount)
    .map(({ running: _, ...item }) => item);
  return { capsules, projects: (data?.projects ?? []).slice(0, projectCount) };
}

/** Pin or unpin with one undoable write. */
export function usePin() {
  const t = useT();
  const { write } = useTimeWrite();
  return (pin: Capsule["pin"]) =>
    void (
      "id" in pin
        ? write("time.favourite_delete", { id: pin.id }, t("webTime.unpinned"))
        : write(
            "time.favourite_save",
            { from: pin.from },
            t("webTime.angeheftet"),
          )
    ).catch((error) => toast.error(errorText(error)));
}

/**
 * Die Zeile: type what you are doing or what happened, in plain German, and
 * press Enter. The server reads it (`time.phrase`); the line shows what Enter
 * will do, with client, area and billing, before it does it. Empty, it offers
 * what you did lately and your projects; typing, it offers matching rows.
 */
export function TimeLine({
  day,
  autoFocus,
  onDone,
  placeholder,
  handle,
  initial = "",
  quick = true,
  large = false,
}: {
  day?: string;
  autoFocus?: boolean;
  onDone?: () => void;
  placeholder?: string;
  handle?: Ref<LineHandle>;
  initial?: string;
  quick?: boolean;
  large?: boolean;
}) {
  const t = useT();
  const language = useLanguage();
  const timer = useTimer();
  const projects = useProjects();
  const { write, busy } = useTimeWrite();
  const pin = usePin();
  const input = useRef<HTMLInputElement>(null);
  const chips = useRef<HTMLDivElement>(null);
  const committing = useRef(false);
  const listId = useId();
  const [text, setText] = useState(initial);
  const [message, setMessage] = useState("");
  const [active, setActive] = useState(-1);
  const starts = useQuickStarts();
  const wanted = useDeferredValue(text.trim());
  const query = useQuery({
    ...opQuery("time.phrase", { text: wanted, day, language }),
    enabled: wanted.length > 1,
    placeholderData: keepPreviousData,
    staleTime: 15000,
  });
  const preview = wanted.length > 1 && text.trim() ? query.data : undefined;
  const choices = preview?.choices ?? [];
  useImperativeHandle(handle, () => ({
    fill(next) {
      setText(next);
      setMessage("");
      setActive(-1);
      requestAnimationFrame(() => {
        const field = input.current;
        field?.focus();
        field?.setSelectionRange(next.length, next.length);
      });
    },
    focus: () => input.current?.focus(),
  }));

  function done() {
    setText("");
    setActive(-1);
    onDone?.();
  }
  async function run(parsed: Parsed, choice?: Choice) {
    if (parsed.action === "start")
      await timer?.startInput(
        (choice?.input ?? parsed.timer) as OpInput<"time.start">,
      );
    else if (parsed.action === "add")
      await write(
        "time.add",
        (choice?.input ?? parsed.entry) as OpInput<"time.add">,
        t("webTime.zeitErfasst"),
      );
    else return setMessage(parsed.summary);
    done();
  }
  async function commit() {
    const phrase = text.trim();
    // A second Enter while the phrase is still being read does nothing.
    if (!phrase || busy || timer?.busy || committing.current) return;
    committing.current = true;
    setMessage("");
    try {
      // The shown reading may still be the previous text's while the new one
      // loads; Enter always acts on what is typed now.
      const parsed: Parsed =
        preview && wanted === phrase && !query.isPlaceholderData
          ? preview
          : await op("time.phrase", { text: phrase, day, language });
      await run(parsed, active >= 0 ? parsed.choices[active] : undefined);
    } catch (error) {
      setMessage(errorText(error));
    } finally {
      committing.current = false;
    }
  }
  function keys(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === "Enter") {
      event.preventDefault();
      void commit();
    } else if (event.key === "Escape" && text) {
      event.stopPropagation();
      setText("");
      setMessage("");
      setActive(-1);
    } else if (event.key === "ArrowDown" && !text) {
      event.preventDefault();
      chips.current?.querySelector<HTMLButtonElement>("button")?.focus();
    } else if (
      (event.key === "ArrowDown" || event.key === "ArrowUp") &&
      choices.length
    ) {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((index) =>
        Math.max(-1, Math.min(choices.length - 1, index + step)),
      );
    }
  }
  function chipKeys(event: KeyboardEvent<HTMLDivElement>) {
    const buttons = [
      ...(chips.current?.querySelectorAll<HTMLButtonElement>("button") ?? []),
    ];
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (index < 0) return;
    const step =
      event.key === "ArrowRight" || event.key === "ArrowDown"
        ? 1
        : event.key === "ArrowLeft"
          ? -1
          : 0;
    if (event.key === "ArrowUp" && index === 0) {
      event.preventDefault();
      input.current?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      buttons[index - 1]?.focus();
    } else if (step) {
      event.preventDefault();
      event.stopPropagation();
      buttons[Math.min(buttons.length - 1, Math.max(0, index + step))]?.focus();
    }
  }
  const go = (start: OpInput<"time.start">) => {
    if (!timer) return;
    void timer
      .startInput(start)
      .then(done)
      .catch((error) => toast.error(errorText(error)));
  };
  const size = large ? 19 : 17;
  const icon =
    preview?.action === "start" ? (
      <IconPlay size={size - 1} />
    ) : preview?.action === "add" ? (
      <IconPlus size={size} />
    ) : (
      <IconClock size={size} />
    );
  const empty = !text.trim();
  const shown = quick && empty;
  return (
    <div className="min-w-0">
      <label
        className={cx(
          "well flex items-center gap-3 rounded-card px-4 text-text-2 focus-within:text-strom",
          large ? "min-h-14" : "min-h-12",
        )}
      >
        <span aria-hidden className="shrink-0">
          {icon}
        </span>
        <input
          ref={input}
          // biome-ignore lint/a11y/noAutofocus: the line is the page's purpose.
          autoFocus={autoFocus}
          value={text}
          onFocus={(event) => {
            const end = event.currentTarget.value.length;
            event.currentTarget.setSelectionRange(end, end);
          }}
          onChange={(event) => {
            setText(event.target.value);
            setMessage("");
            setActive(-1);
          }}
          onKeyDown={keys}
          role="combobox"
          aria-expanded={choices.length > 0}
          aria-controls={listId}
          aria-activedescendant={
            active >= 0 ? `${listId}-${active}` : undefined
          }
          aria-autocomplete="list"
          aria-label={t("webTime.zeitErfassen")}
          aria-describedby={`${listId}-preview`}
          placeholder={placeholder ?? t("webTime.woranArbeitestDu")}
          maxLength={fieldLimits.timePhrase}
          enterKeyHint="go"
          autoComplete="off"
          className={cx(
            "min-w-0 flex-1 bg-transparent text-text outline-none placeholder:text-text-3",
            large ? "text-lede" : "text-body",
          )}
        />
      </label>
      <p
        id={`${listId}-preview`}
        aria-live="polite"
        className={cx(
          "min-h-6 truncate px-4 pt-1.5 text-meta",
          message || preview?.action === null
            ? "text-bernstein"
            : "text-text-2",
        )}
      >
        {message ||
          (text.trim() && preview?.summary) ||
          (text.trim() ? "" : t("webTime.tippenUndEnterDer"))}
      </p>
      <div
        id={listId}
        role="listbox"
        aria-label={t("webTime.treffer")}
        className={cx("space-y-0.5", choices.length > 0 && !empty && "mt-1")}
      >
        {!empty &&
          choices.map((choice, index) => (
            <button
              key={`${choice.kind}-${choice.project?.slug}-${choice.task?.num}-${choice.description}`}
              id={`${listId}-${index}`}
              type="button"
              role="option"
              aria-selected={index === active}
              tabIndex={-1}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() =>
                preview &&
                void run(preview, choice).catch((error) =>
                  setMessage(errorText(error)),
                )
              }
              className={cx(
                "press flex min-h-11 w-full items-center gap-3 rounded-card px-4 py-1.5 text-left",
                index === active ? "glass-lit" : "hover-fine:bg-fill-1",
              )}
            >
              <Bead
                hue={
                  choice.project ? projects.hue(choice.project.slug) : undefined
                }
              />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-body">{choice.label}</span>
                <span className="block truncate text-meta text-text-2">
                  {choice.detail}
                </span>
              </span>
              <span className="shrink-0 text-meta text-text-3 max-sm:hidden">
                {choice.kind === "project"
                  ? t("labels.fieldProject")
                  : choice.kind === "task"
                    ? `Z-${choice.task?.num}`
                    : t("webTime.zuletzt")}
              </span>
            </button>
          ))}
      </div>
      {shown && (starts.capsules.length > 0 || starts.projects.length > 0) && (
        <div
          ref={chips}
          role="toolbar"
          aria-label={t("webTime.schnellStarten")}
          onKeyDown={chipKeys}
          className="mt-1 space-y-1.5"
        >
          {starts.capsules.length > 0 && (
            <CapsuleRow label={t("webTime.zuletzt")}>
              {starts.capsules.map((item) => (
                <button
                  key={item.key}
                  type="button"
                  disabled={timer?.busy}
                  title={t("webTime.rechtsklick", {
                    label: item.label,
                    detail: item.detail,
                    value: item.pinned ? t("webTime.pinHintPinned") : "",
                    value2: item.pinned ? t("webTime.unpin") : t("webTime.pin"),
                  })}
                  onClick={() => go(item.start)}
                  onContextMenu={(event: MouseEvent) => {
                    event.preventDefault();
                    pin(item.pin);
                  }}
                  className="press inline-flex h-9 max-w-[240px] shrink-0 items-center gap-2 rounded-full bg-fill-1 px-3 text-meta text-text-2 ring-1 ring-line ring-inset hover-fine:bg-fill-2 hover-fine:text-text focus-visible:text-text pointer-coarse:h-10"
                >
                  {item.pinned ? (
                    <IconPin size={12} className="shrink-0 text-text-3" />
                  ) : (
                    <Bead
                      hue={item.slug ? projects.hue(item.slug) : undefined}
                    />
                  )}
                  <span className="truncate">{item.label}</span>
                </button>
              ))}
            </CapsuleRow>
          )}
          {starts.projects.length > 0 && (
            <CapsuleRow label={t("nav.projects")}>
              {starts.projects.map((project) => (
                <button
                  key={project.id}
                  type="button"
                  disabled={timer?.busy}
                  title={t("webTime.timerAuf", {
                    placeLabel: placeLabel(project, t),
                    value: project.billable
                      ? t("webTime.billableLowercase")
                      : t("webTime.intern"),
                  })}
                  onClick={() => go({ project: project.slug })}
                  className="press inline-flex h-9 max-w-[260px] shrink-0 items-center gap-2 rounded-full px-3 text-meta text-text-2 ring-1 ring-line ring-inset hover-fine:bg-fill-1 hover-fine:text-text focus-visible:text-text pointer-coarse:h-10"
                >
                  <Bead hue={projects.hue(project.slug)} />
                  <span className="truncate">
                    {project.client?.name ?? project.name}
                    {project.client &&
                      !project.name.includes(project.client.name) && (
                        <span className="text-text-3"> · {project.name}</span>
                      )}
                  </span>
                </button>
              ))}
            </CapsuleRow>
          )}
        </div>
      )}
    </div>
  );
}

function CapsuleRow({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    // biome-ignore lint/a11y/useSemanticElements: a labelled group of capsules inside the toolbar.
    <div
      role="group"
      aria-label={label}
      className="no-scrollbar flex gap-1.5 max-sm:-mx-4 max-sm:overflow-x-auto max-sm:px-4 max-sm:pb-0.5 sm:flex-wrap"
    >
      {children}
    </div>
  );
}
