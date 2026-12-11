import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useLanguage, useT } from "../i18n";
import { errorText, op, opKey, opQuery } from "../lib/api";
import { timeAgo } from "../tasks/model";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { EmptyState } from "../ui/EmptyState";
import { Textarea } from "../ui/Input";
import { IconCheck } from "../ui/icons";
import { toast } from "../ui/Toast";

export function ImportReview() {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  const { data: batches = [], isLoading } = useQuery(
    opQuery("doc.import_list", { limit: 20 }),
  );
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [editingEntry, setEditingEntry] = useState<{
    id: string;
    doc: string;
    text: string;
  } | null>(null);

  const activeBatch =
    batches.find((b) => b.id === selectedId) ?? batches[0] ?? null;

  const refresh = () => {
    void client.invalidateQueries({ queryKey: opKey("doc.import_list") });
    void client.invalidateQueries({ queryKey: opKey("doc.list") });
    void client.invalidateQueries({ queryKey: opKey("inbox.list") });
  };

  const run = async (key: string, fn: () => Promise<unknown>, msg: string) => {
    setBusy(key);
    try {
      await fn();
      toast(msg);
      refresh();
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setBusy(null);
    }
  };

  if (isLoading) {
    return (
      <p className="text-meta text-text-2">{t("webWiki.laedtImportLaeufe")}</p>
    );
  }

  if (!activeBatch) {
    return (
      <EmptyState>
        {t("webWiki.nochKeineWissensImporte")}{" "}
        <code className="font-mono">{t("webWiki.docImport")}</code>{" "}
        {t("webWiki.eingereichteFaktenUndMeetings")}
      </EmptyState>
    );
  }

  return (
    <div className="flex flex-col gap-6">
      {/* Batch selector */}
      {batches.length > 1 && (
        <div className="flex flex-wrap gap-2">
          {batches.map((batch) => {
            const active = batch.id === activeBatch.id;
            return (
              <Button
                key={batch.id}
                size="sm"
                variant={active ? "primary" : "ghost"}
                onClick={() => setSelectedId(batch.id)}
              >
                {t("webWiki.offen", {
                  label: batch.label,
                  pendingTotal: batch.pendingTotal,
                })}
              </Button>
            );
          })}
        </div>
      )}

      {/* Active batch header */}
      <section className="glass-tile rounded-[18px] border border-line p-4 sm:p-5">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-title font-semibold text-text">
                {activeBatch.label}
              </h2>
              <Chip tone={activeBatch.pendingTotal > 0 ? "gold" : "ok"}>
                {t("webWiki.offen2", {
                  pendingTotal: activeBatch.pendingTotal,
                })}
              </Chip>
            </div>
            <p className="mt-1 text-meta text-text-2">
              {t("webWiki.von2", {
                actor: activeBatch.actor,
                timeAgo: timeAgo(activeBatch.createdAt, undefined, language),
              })}{" "}
              {t("webWiki.einsortiert", { filed: activeBatch.stats.filed })}{" "}
              {t("webWiki.duplikateUebersprungen", {
                droppedDuplicates: activeBatch.stats.droppedDuplicates,
              })}{" "}
              {t("webWiki.unsicherImBeiboot", {
                lowConfidence: activeBatch.stats.lowConfidence,
              })}
            </p>
          </div>
          <Button
            size="sm"
            variant="danger"
            disabled={busy !== null || !activeBatch.eventId}
            onClick={() =>
              void run(
                `revert:${activeBatch.id}`,
                () => op("history.revert", { id: activeBatch.eventId ?? "" }),
                t("webWiki.importUndone"),
              )
            }
          >
            {t("webWiki.ganzenImportRueckgaengigMachen")}
          </Button>
        </div>
      </section>

      {/* Page-by-page review */}
      <div className="space-y-4">
        {activeBatch.pages.map((page) => {
          const pendingEntries = page.entries.filter(
            (e) => e.reviewState === "pending",
          );
          const openSugs = page.suggestions.filter((s) => !s.resolvedAt);
          return (
            <section
              key={page.slug}
              className="glass-tile rounded-[18px] border border-line p-4 sm:p-5"
            >
              <div className="flex flex-wrap items-center justify-between gap-2 pb-3">
                <div className="flex min-w-0 flex-wrap items-center gap-2">
                  <Link
                    to="/wiki/$slug"
                    params={{ slug: page.slug }}
                    className="truncate text-title font-semibold text-text hover-fine:underline"
                  >
                    {page.title}
                  </Link>
                  {page.draft && (
                    <Chip tone="draft">{t("webWiki.neuerEntwurf")}</Chip>
                  )}
                  <Chip>
                    {t("webWiki.offen3", {
                      length: pendingEntries.length,
                      length2: page.entries.length,
                    })}
                  </Chip>
                </div>

                {pendingEntries.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy !== null}
                      onClick={() =>
                        void run(
                          `accept-all:${page.slug}`,
                          () =>
                            op("doc.import_review", {
                              importId: activeBatch.id,
                              doc: page.slug,
                              decision: "accept_all",
                            }),
                          t("webWiki.pageImportAccepted", {
                            title: page.title,
                          }),
                        )
                      }
                    >
                      {t("webWiki.alleFuerDieseSeite")}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busy !== null}
                      onClick={() =>
                        void run(
                          `reject-all:${page.slug}`,
                          () =>
                            op("doc.import_review", {
                              importId: activeBatch.id,
                              doc: page.slug,
                              decision: "reject_all",
                            }),
                          t("webWiki.allImportsRejected", {
                            title: page.title,
                          }),
                        )
                      }
                    >
                      {t("webWiki.alleVerwerfen")}
                    </Button>
                  </div>
                )}
              </div>

              {/* Stand / agentNotes suggestions on this page */}
              {openSugs.map((sug) => (
                <div
                  key={sug.id}
                  className="mb-3 rounded-[12px] bg-glut/10 p-3 text-meta shadow-[inset_0_0_0_1px_rgb(255_111_74/0.3)]"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="font-semibold text-text">
                      {t("webWiki.standVorschlag")}{" "}
                      {sug.reason ? `· ${sug.reason}` : ""}
                    </span>
                    <div className="flex gap-1.5">
                      <Button
                        size="sm"
                        variant="primary"
                        disabled={busy !== null}
                        onClick={() =>
                          void run(
                            `sug-apply:${sug.id}`,
                            () => op("suggestion.apply", { id: sug.id }),
                            t("webWiki.summarySuggestionAccepted"),
                          )
                        }
                      >
                        {t("webWiki.uebernehmen")}
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={busy !== null}
                        onClick={() =>
                          void run(
                            `sug-dismiss:${sug.id}`,
                            () => op("suggestion.dismiss", { id: sug.id }),
                            t("webWiki.summarySuggestionDiscarded"),
                          )
                        }
                      >
                        {t("webWiki.verwerfen")}
                      </Button>
                    </div>
                  </div>
                  {sug.standMd && (
                    <p className="mt-1.5 whitespace-pre-wrap text-text">
                      {sug.standMd}
                    </p>
                  )}
                </div>
              ))}

              {/* Entries */}
              <ul className="divide-y divide-line border-t border-line">
                {page.entries.map((entry) => {
                  const isEditing = editingEntry?.id === entry.id;
                  return (
                    <li key={entry.id} className="py-3 text-[14px]">
                      <div className="flex flex-col gap-2.5 sm:flex-row sm:items-start sm:justify-between">
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2 text-[12px] text-text-3">
                            <span>
                              {t("webWiki.quelle2")} {entry.source}
                            </span>
                            {entry.saidBy && <span>· {entry.saidBy}</span>}
                            {entry.confidence != null && (
                              <span>
                                {t("webWiki.sicherheit")}{" "}
                                {Math.round(entry.confidence * 100)} %
                              </span>
                            )}
                          </div>

                          {isEditing ? (
                            <div className="mt-2 flex flex-col gap-2">
                              <Textarea
                                value={editingEntry.text}
                                rows={2}
                                onChange={(e) =>
                                  setEditingEntry({
                                    ...editingEntry,
                                    text: e.target.value,
                                  })
                                }
                              />
                              <div className="flex gap-1.5">
                                <Button
                                  size="sm"
                                  variant="primary"
                                  disabled={busy !== null}
                                  onClick={() =>
                                    void run(
                                      `edit:${entry.id}`,
                                      () =>
                                        op("doc.import_review", {
                                          importId: activeBatch.id,
                                          doc: page.slug,
                                          decision: "edit",
                                          entryId: entry.id,
                                          text: editingEntry.text.trim(),
                                        }),
                                      t("webWiki.editedAndAccepted"),
                                    ).then(() => setEditingEntry(null))
                                  }
                                >
                                  {t("webWiki.speichernUebernehmen")}
                                </Button>
                                <Button
                                  size="sm"
                                  variant="ghost"
                                  onClick={() => setEditingEntry(null)}
                                >
                                  {t("webWiki.abbrechen")}
                                </Button>
                              </div>
                            </div>
                          ) : (
                            <p className="mt-1 leading-relaxed text-text">
                              {entry.text}
                            </p>
                          )}

                          {entry.quote && (
                            <blockquote className="mt-1 border-l-2 border-line-strong pl-2.5 text-meta italic text-text-2">
                              {t("webWiki.sourceQuote", { quote: entry.quote })}
                            </blockquote>
                          )}
                        </div>

                        {entry.reviewState === "pending" ? (
                          !isEditing && (
                            <div className="flex shrink-0 flex-wrap gap-1.5">
                              <Button
                                size="sm"
                                variant="primary"
                                disabled={busy !== null}
                                onClick={() =>
                                  void run(
                                    `acc:${entry.id}`,
                                    () =>
                                      op("doc.import_review", {
                                        importId: activeBatch.id,
                                        doc: page.slug,
                                        decision: "accept",
                                        entryId: entry.id,
                                      }),
                                    t("webWiki.acceptedToast"),
                                  )
                                }
                              >
                                {t("webWiki.uebernehmen")}
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                disabled={busy !== null}
                                onClick={() =>
                                  setEditingEntry({
                                    id: entry.id,
                                    doc: page.slug,
                                    text: entry.text,
                                  })
                                }
                              >
                                {t("webWiki.bearbeiten")}
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                disabled={busy !== null}
                                onClick={() =>
                                  void run(
                                    `rej:${entry.id}`,
                                    () =>
                                      op("doc.import_review", {
                                        importId: activeBatch.id,
                                        doc: page.slug,
                                        decision: "reject",
                                        entryId: entry.id,
                                      }),
                                    t("webWiki.discardedToast"),
                                  )
                                }
                              >
                                {t("webWiki.verwerfen")}
                              </Button>
                            </div>
                          )
                        ) : (
                          <span className="inline-flex shrink-0 items-center gap-1 text-meta text-text-2">
                            {entry.reviewState === "accepted" ? (
                              <>
                                <IconCheck size={14} className="text-minze" />
                                {t("webWiki.uebernommen")}
                              </>
                            ) : (
                              t("webWiki.verworfen")
                            )}
                          </span>
                        )}
                      </div>
                    </li>
                  );
                })}
              </ul>
            </section>
          );
        })}
      </div>

      {/* Proposed draft tasks from the batch */}
      {activeBatch.tasks.length > 0 && (
        <section className="glass-tile rounded-[16px] border border-line p-4">
          <h3 className="text-eyebrow font-semibold text-text-2">
            {t("webWiki.vorgeschlageneAufgaben", {
              length: activeBatch.tasks.length,
            })}
          </h3>
          <ul className="mt-2 divide-y divide-line">
            {activeBatch.tasks.map((task) => (
              <li
                key={task.num}
                className="flex flex-wrap items-center justify-between gap-2 py-2 text-meta"
              >
                <span className="text-text">
                  <span className="font-mono text-text-3">Z-{task.num}</span>{" "}
                  {task.title}
                </span>
                <Chip tone={task.status === "draft" ? "draft" : "ok"}>
                  {task.status === "draft"
                    ? t("labels.statusDraft")
                    : task.status}
                </Chip>
              </li>
            ))}
          </ul>
        </section>
      )}

      {/* Low-confidence sidecar */}
      {activeBatch.sidecar.length > 0 && (
        <details className="rounded-[16px] border border-line bg-fill-1 px-4 py-3 text-meta">
          <summary className="cursor-pointer font-medium text-text-2">
            {t("webWiki.beibootFuerUnsichereTreffer", {
              length: activeBatch.sidecar.length,
            })}
          </summary>
          <ul className="mt-3 space-y-2 border-t border-line pt-3">
            {activeBatch.sidecar.slice(0, 30).map((item) => (
              <li
                key={`${item.source}-${item.doc ?? ""}-${item.text.slice(0, 32)}`}
                className="text-text-2"
              >
                <span className="font-medium text-text">
                  {item.title || item.doc || t("webWiki.ohneSeite")}
                </span>{" "}
                ({Math.round(item.confidence * 100)} % · {item.source}):{" "}
                {item.text}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}
