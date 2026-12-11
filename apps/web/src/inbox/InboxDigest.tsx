import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { type PlainKey, type Translate, useFormat, useT } from "../i18n";
import { errorText, op, opKey } from "../lib/api";
import { shellQueries } from "../shell/data";
import { useOpenTask } from "../shell/shell-state";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { IconCheck, IconWiki } from "../ui/icons";
import { toast } from "../ui/Toast";
import type { InboxItem } from "./model";

type DigestLine = NonNullable<InboxItem["digestLines"]>[number];

const lineBadge: Record<
  DigestLine["kind"],
  { label: PlainKey; tone: "default" | "draft" | "gold" | "warn" }
> = {
  doc_suggestion: { label: "webInbox.digestSuggestion", tone: "gold" },
  doc_draft: { label: "webInbox.digestDraft", tone: "draft" },
  stale_doc: { label: "webInbox.digestStale", tone: "warn" },
  dormant_project: { label: "webInbox.digestDormant", tone: "default" },
  lint: { label: "webInbox.digestLint", tone: "default" },
  task_duplicates: { label: "webInbox.digestDuplicates", tone: "warn" },
  fact_flag: { label: "webInbox.digestFactFlag", tone: "warn" },
  more: { label: "webInbox.digestMore", tone: "default" },
};

const resolutionLabel: Record<string, PlainKey> = {
  applied: "webInbox.resolvedApplied",
  dismissed: "webInbox.resolvedDiscarded",
  approved: "webInbox.resolvedApproved",
  rejected: "webInbox.resolvedDiscarded",
  verified: "webInbox.resolvedVerified",
  woken: "webInbox.resolvedWoken",
};

/** The digest's day (YYYY-MM-DD, a Berlin day) as a date, or "Heute". */
function digestDay(
  day: string | null,
  t: Translate,
  format: ReturnType<typeof useFormat>,
) {
  if (!day) return t("dates.today");
  if (day.split("-").length !== 3) return day;
  return format.date(`${day}T12:00:00Z`, {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    timeZone: "UTC",
  });
}

/**
 * The body of the daily memory digest, one card in the Inbox stack: up to 15
 * lines that each link to their page or project, with one quiet action where
 * the line can be settled in place. The stack's "Erledigt" clears the card.
 */
/** A nightly correction in full: passage, replacement and the source's words. */
function Correction({
  correction,
}: {
  correction: NonNullable<DigestLine["correction"]>;
}) {
  const t = useT();
  return (
    <dl className="mt-2 flex w-full flex-col gap-1.5 text-[13.5px] leading-snug break-words whitespace-pre-wrap">
      <div>
        <dt className="text-meta text-text-3">
          {t("webInbox.correctionPassage")}
        </dt>
        <dd className="text-text-2 line-through decoration-text-3/60">
          {correction.passage}
        </dd>
      </div>
      <div>
        <dt className="text-meta text-text-3">
          {t("webInbox.correctionReplacement")}
        </dt>
        <dd className="text-text">{correction.replacement}</dd>
      </div>
      <div>
        <dt className="text-meta text-text-3">
          {t("webInbox.correctionSource", { source: correction.label })}
        </dt>
        <dd className="border-l-2 border-line pl-2 text-text-2">
          {t("webInbox.quoted", { text: correction.quote })}
        </dd>
      </div>
    </dl>
  );
}

export function DigestBody({ item }: { item: InboxItem }) {
  const t = useT();
  const format = useFormat();
  const client = useQueryClient();
  const openTask = useOpenTask();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [doneIds, setDoneIds] = useState<Record<string, string>>({});

  const refresh = () => {
    void client.invalidateQueries({ queryKey: shellQueries.inbox.queryKey });
    void client.invalidateQueries({ queryKey: opKey("doc.list") });
    void client.invalidateQueries({ queryKey: opKey("project.list") });
  };

  const runLine = async (
    lineId: string,
    fn: () => Promise<unknown>,
    label: string,
  ) => {
    setBusyId(lineId);
    try {
      await fn();
      setDoneIds((prev) => ({ ...prev, [lineId]: label }));
      toast(label);
      refresh();
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setBusyId(null);
    }
  };

  const lines = item.digestLines ?? [];
  return (
    <div data-memory-digest="">
      <div className="flex flex-wrap items-start gap-3">
        <span className="mt-0.5 text-strom">
          <IconWiki size={18} />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-title font-semibold text-text">
              {t("webInbox.memoryDay", {
                day: digestDay(item.digestDay, t, format),
              })}
            </h2>
            <Chip>
              {t("webInbox.points", {
                count: lines.filter((line) => line.kind !== "more").length,
              })}
            </Chip>
          </div>
          {item.digestSummary && lines.length === 0 && (
            <p className="mt-1 text-meta text-text-2">{item.digestSummary}</p>
          )}
        </div>
      </div>

      {lines.length > 0 && (
        <ul className="mt-3 divide-y divide-line border-t border-line">
          {lines.map((line) => {
            if (line.kind === "more")
              return (
                <li key={line.id} className="py-3 text-meta text-text-2">
                  <Link to="/wiki" className="hover-fine:underline">
                    {line.label}
                  </Link>
                </li>
              );
            const resolved = line.resolved || Boolean(doneIds[line.id]);
            const badge = lineBadge[line.kind];
            const isBusy = busyId === line.id;
            return (
              <li
                key={line.id}
                className="flex flex-col gap-2 py-3 sm:flex-row sm:items-center sm:gap-3"
              >
                <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
                  <Chip tone={badge.tone} className="text-[12px]">
                    {t(badge.label)}
                  </Chip>
                  <div className="min-w-0 flex-1 text-[14px] leading-snug text-text">
                    {line.kind === "dormant_project" ? (
                      <Link
                        to="/projekte/$slug"
                        params={{ slug: line.ref }}
                        className="hover-fine:underline"
                      >
                        {line.label}
                      </Link>
                    ) : line.kind === "task_duplicates" ? (
                      <button
                        type="button"
                        onClick={() =>
                          openTask(Number(line.ref.replace(/^Z-/, "")))
                        }
                        className="text-left hover-fine:underline"
                      >
                        {line.label}
                      </button>
                    ) : (
                      <Link
                        to="/wiki/$slug"
                        params={{ slug: line.ref }}
                        className="hover-fine:underline"
                      >
                        {line.label}
                      </Link>
                    )}
                    {line.correction && (
                      <Correction correction={line.correction} />
                    )}
                  </div>
                </div>

                {resolved ? (
                  <span className="inline-flex items-center gap-1 text-meta text-minze">
                    <IconCheck size={14} />
                    {doneIds[line.id] ??
                      t(
                        resolutionLabel[line.resolution ?? ""] ??
                          "webInbox.done",
                      )}
                  </span>
                ) : (
                  <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                    {line.kind === "dormant_project" && (
                      <Button
                        size="sm"
                        disabled={isBusy}
                        onClick={() =>
                          void runLine(
                            line.id,
                            () =>
                              op("project.restore", { slug: line.actionId }),
                            t("webInbox.resolvedWoken"),
                          )
                        }
                      >
                        {t("webInbox.wake")}
                      </Button>
                    )}
                    {line.kind === "stale_doc" && (
                      <Button
                        size="sm"
                        disabled={isBusy}
                        onClick={() =>
                          void runLine(
                            line.id,
                            () => op("doc.verify", { slug: line.actionId }),
                            t("webInbox.resolvedVerified"),
                          )
                        }
                      >
                        {t("webInbox.stillTrue")}
                      </Button>
                    )}
                    {line.correction && (
                      // One click, only where the whole change is shown.
                      <Button
                        size="sm"
                        disabled={isBusy}
                        onClick={() =>
                          void runLine(
                            line.id,
                            () => op("suggestion.apply", { id: line.actionId }),
                            t("webInbox.resolvedApplied"),
                          )
                        }
                      >
                        {t("webInbox.accept")}
                      </Button>
                    )}
                    {((line.kind === "doc_suggestion" && !line.correction) ||
                      line.kind === "doc_draft" ||
                      line.kind === "fact_flag" ||
                      line.kind === "lint") && (
                      // The change is decided on the page, where it is shown.
                      <Link
                        to="/wiki/$slug"
                        params={{ slug: line.ref }}
                        hash={
                          line.kind === "doc_suggestion"
                            ? "vorschlaege"
                            : undefined
                        }
                        className="inline-flex h-8 items-center rounded-full px-2.5 text-meta font-medium text-strom hover-fine:bg-fill-2"
                      >
                        {line.kind === "lint" || line.kind === "fact_flag"
                          ? t("webInbox.review")
                          : t("webInbox.view")}
                      </Link>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
