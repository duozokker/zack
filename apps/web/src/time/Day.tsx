import { useId, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText } from "../lib/api";
import { useOpenTask } from "../shell/shell-state";
import { Bead } from "../ui/Bead";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input } from "../ui/Input";
import { IconMore, IconPlay } from "../ui/icons";
import { Menu } from "../ui/Menu";
import { toast } from "../ui/Toast";
import { useTimeSettings, useTimeWrite } from "./actions";
import { EntryForm } from "./EntryForm";
import { phraseOf } from "./Line";
import {
  clockTime,
  dateTime,
  duration,
  type Entry,
  entryLabel,
  type Finding,
  findingText,
  localInput,
} from "./model";
import { useTimer } from "./Timer";

export function EntryLine({
  entry,
  findings = [],
  lock,
  onOptimisticDelete,
  onEditChange,
  clip,
  canEdit = true,
}: {
  entry: Entry;
  findings?: Finding[];
  lock?: { label: string | null; frozen: boolean };
  onOptimisticDelete?: () => () => void;
  onEditChange?: (open: boolean) => void;
  canEdit?: boolean;
  clip?: { start: number; end: number };
}) {
  const language = useLanguage();
  const t = useT();
  const [edit, setEdit] = useState(false);
  const changeEdit = (open: boolean) => {
    setEdit(open);
    onEditChange?.(open);
  };
  const [split, setSplit] = useState(false);
  const timer = useTimer();
  const openTask = useOpenTask();
  const { zone } = useTimeSettings();
  const { write } = useTimeWrite();
  const editable = canEdit && !lock?.frozen;
  const warnings = findings
    .filter((item) => item.severity !== "info" || item.kind === "agent_written")
    .slice(0, 3);
  const project = entry.project?.name ?? t("webTime.ohneProjekt");
  const displayStart = clip
    ? new Date(Math.max(clip.start, Date.parse(entry.startedAt))).toISOString()
    : entry.startedAt;
  const displayEnd =
    clip && entry.endedAt
      ? new Date(Math.min(clip.end, Date.parse(entry.endedAt))).toISOString()
      : entry.endedAt;
  const displaySeconds =
    clip && displayEnd
      ? Math.max(
          0,
          Math.floor(
            (Date.parse(displayEnd) - Date.parse(displayStart)) / 1000,
          ),
        )
      : entry.seconds;
  const label = entryLabel(entry, language);
  return (
    <article id={`entry-${entry.id}`} className="py-2.5">
      {edit ? (
        <EntryForm
          entry={entry}
          onDone={() => changeEdit(false)}
          onCancel={() => changeEdit(false)}
        />
      ) : (
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-3 gap-y-1">
          <div className="min-w-0">
            {editable ? (
              <button
                type="button"
                className="block max-w-full truncate text-left text-title font-medium hover-fine:text-strom"
                title={t("webTime.eintragBearbeiten")}
                onClick={() => changeEdit(true)}
              >
                {label}
              </button>
            ) : (
              <p className="truncate text-title font-medium">{label}</p>
            )}
            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-meta text-text-2">
              {label !== project && (
                <span className="inline-flex items-center gap-1.5">
                  <Bead />
                  {project}
                </span>
              )}
              {entry.task && (
                <button
                  type="button"
                  onClick={() => openTask(entry.task?.num ?? 0)}
                  className="font-mono text-[12px] text-strom"
                >
                  Z-{entry.task.num}
                </button>
              )}
              <span className="font-mono text-[12px]">
                {clockTime(displayStart, zone)}–
                {displayEnd ? clockTime(displayEnd, zone) : t("webTime.laeuft")}
              </span>
              {entry.billable && (
                <span className="text-text-3">{t("webTime.abrechenbar")}</span>
              )}
            </div>
          </div>
          <div className="flex items-center gap-1">
            <span className="font-mono text-meta tabular-nums text-text">
              {entry.endedAt ? duration(displaySeconds) : t("webTime.laeuft2")}
            </span>
            <Menu
              label={t("webTime.eintragaktionen")}
              trigger={
                <Button
                  size="sm"
                  square
                  variant="ghost"
                  aria-label={t("webTime.eintragaktionen")}
                  icon={<IconMore size={16} />}
                />
              }
              items={[
                {
                  label: t("webTime.timerFortsetzen"),
                  icon: <IconPlay size={14} />,
                  disabled: !entry.endedAt,
                  onSelect: () => timer?.continueEntry(entry.id),
                },
                {
                  label: t("webTime.bearbeiten"),
                  disabled: !editable,
                  onSelect: () => changeEdit(true),
                },
                {
                  label: t("webTime.teilen"),
                  disabled: !editable || !entry.endedAt,
                  onSelect: () => setSplit(true),
                },
                {
                  label: t("webTime.anAnderenTagKopieren"),
                  disabled: !entry.endedAt,
                  onSelect: () => timer?.openLine(phraseOf(entry)),
                },
                {
                  label: t("webTime.loeschen"),
                  disabled: !editable,
                  onSelect: () => {
                    void write(
                      "time.delete",
                      { id: entry.id },
                      t("webTime.zeitGeloescht"),
                      onOptimisticDelete,
                    ).catch((error) => toast.error(errorText(error)));
                  },
                },
              ]}
            />
          </div>
          {(lock?.label || warnings.length > 0) && (
            <div className="col-span-2 flex flex-wrap gap-x-3 gap-y-1 text-meta">
              {lock?.label && <span className="text-text-3">{lock.label}</span>}
              {warnings.map((item) => (
                <span
                  className={
                    item.kind === "agent_written"
                      ? "text-text-3"
                      : "text-bernstein"
                  }
                  key={`${item.kind}-${item.entries.join("-")}`}
                >
                  {findingText(item, language)}
                </span>
              ))}
            </div>
          )}
        </div>
      )}
      <Dialog
        open={split}
        onOpenChange={setSplit}
        title={t("webTime.zeiteintragTeilen")}
      >
        {split && <Split entry={entry} close={() => setSplit(false)} />}
      </Dialog>
    </article>
  );
}

export function Split({ entry, close }: { entry: Entry; close: () => void }) {
  const language = useLanguage();
  const t = useT();
  const { zone } = useTimeSettings();
  const [at, setAt] = useState(() =>
    localInput(
      new Date(
        (Date.parse(entry.startedAt) +
          Date.parse(entry.endedAt ?? entry.startedAt)) /
          2,
      ).toISOString(),
      zone,
    ),
  );
  const [message, setMessage] = useState("");
  const id = useId();
  const { write, busy } = useTimeWrite();
  return (
    <form
      className="space-y-3 p-5"
      onSubmit={(event) => {
        event.preventDefault();
        void (async () => {
          try {
            await write(
              "time.split",
              { id: entry.id, at: dateTime(at, zone, { language }) },
              t("webTime.timeSplit"),
            );
            close();
          } catch (error) {
            setMessage(errorText(error));
          }
        })();
      }}
    >
      <label htmlFor={id} className="time-field">
        {t("webTime.teilenUm")}{" "}
        <Input
          id={id}
          required
          type="datetime-local"
          value={at}
          onChange={(event) => setAt(event.target.value)}
        />
      </label>
      <FieldMessage>{message}</FieldMessage>
      <Button type="submit" variant="primary" disabled={busy}>
        {t("webTime.eintragTeilen")}
      </Button>
    </form>
  );
}
