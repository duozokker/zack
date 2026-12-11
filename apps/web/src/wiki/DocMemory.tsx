import { useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { formatDate } from "@zack/i18n";
import { type FormEvent, useEffect, useState } from "react";
import { type Language, type PlainKey, useLanguage, useT } from "../i18n";
import { errorText, op, opKey } from "../lib/api";
import { inputLimit } from "../lib/limits";
import { useActors, useMe, useProjects } from "../shell/data";
import { ActorName } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { Input, Textarea } from "../ui/Input";
import { IconCheck, IconPlus } from "../ui/icons";
import { toast } from "../ui/Toast";
import { docQuery } from "./actions";
import { type DocDetail, editedAt } from "./model";

const entryKindLabel: Record<string, PlainKey> = {
  note: "webWiki.notiz",
  decision: "webWiki.entscheidung",
  learning: "webWiki.erkenntnis",
  correction: "webWiki.korrektur",
};

const docKindLabel: Record<string, PlainKey> = {
  note: "webWiki.notiz",
  entity: "webWiki.knowledgePage",
  playbook: "webWiki.playbook",
};

function shortDate(value: string | null | undefined, language: Language) {
  if (!value) return "";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  return formatDate(language, d, {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
  });
}

export function DocMemoryTop({ doc }: { doc: DocDetail }) {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const { byHandle } = useActors();
  const { list: projects } = useProjects();

  const [busy, setBusy] = useState<string | null>(null);
  const [editingStand, setEditingStand] = useState(false);
  const [standDraft, setStandDraft] = useState(doc.standMd ?? "");
  const [editingNotes, setEditingNotes] = useState(false);
  const [notesDraft, setNotesDraft] = useState(doc.agentNotes ?? "");
  const [runProject, setRunProject] = useState(doc.project ?? "");

  useEffect(() => {
    setStandDraft(doc.standMd ?? "");
  }, [doc.standMd]);

  useEffect(() => {
    setNotesDraft(doc.agentNotes ?? "");
  }, [doc.agentNotes]);

  useEffect(() => {
    setRunProject(doc.project ?? projects[0]?.slug ?? "");
  }, [doc.project, projects]);

  const refreshDoc = () => {
    void client.invalidateQueries({ queryKey: docQuery(doc.slug).queryKey });
    void client.invalidateQueries({ queryKey: opKey("doc.list") });
    void client.invalidateQueries({ queryKey: opKey("inbox.list") });
  };

  const runAction = async (
    key: string,
    fn: () => Promise<unknown>,
    message: string,
    after?: () => void,
  ) => {
    setBusy(key);
    try {
      await fn();
      toast(message);
      refreshDoc();
      after?.();
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setBusy(null);
    }
  };

  const saveStand = async () => {
    await runAction(
      "stand",
      () =>
        op("doc.update", {
          slug: doc.slug,
          standMd: standDraft.trim() ? standDraft.trim() : null,
        }),
      t("webWiki.standGespeichert"),
      () => setEditingStand(false),
    );
  };

  const saveNotes = async () => {
    await runAction(
      "notes",
      () =>
        op("doc.update", {
          slug: doc.slug,
          agentNotes: notesDraft.trim() ? notesDraft.trim() : null,
        }),
      t("webWiki.agentenNotizenGespeichert"),
      () => setEditingNotes(false),
    );
  };

  const standSources = doc.standSources ?? [];
  const showStructured =
    doc.kind !== "note" ||
    Boolean(doc.standMd) ||
    Boolean(doc.agentNotes) ||
    doc.suggestions.length > 0 ||
    doc.suggestionsWaiting.length > 0 ||
    doc.draft ||
    doc.stale ||
    doc.faded;

  return (
    <div className="mb-6 flex flex-col gap-3">
      {/* Metadata pills */}
      <div className="flex flex-wrap items-center gap-2 text-meta">
        <Chip>
          {docKindLabel[doc.kind] ? t(docKindLabel[doc.kind]) : doc.kind}
        </Chip>
        {doc.entityType && <Chip>{doc.entityType}</Chip>}
        {doc.draft && <Chip tone="draft">{t("labels.statusDraft")}</Chip>}
        {doc.faded && <Chip tone="warn">{t("webWiki.ausgeblendet")}</Chip>}
        {!doc.faded && doc.stale && (
          <Chip tone="warn">{t("webWiki.pruefen")}</Chip>
        )}
        {doc.verifiedAt && !doc.stale && !doc.faded && (
          <Chip tone="ok" icon={<IconCheck size={12} />}>
            {t("webWiki.geprueftAm")} {shortDate(doc.verifiedAt, language)}
          </Chip>
        )}
        {doc.aliases.length > 0 && (
          <span className="text-[12.5px] text-text-3">
            {t("webWiki.alias")} {doc.aliases.join(", ")}
          </span>
        )}
        {doc.fixed && <Chip>{t("webWiki.festAgentenSchlagenNur")}</Chip>}
        {!doc.draft && (
          <button
            type="button"
            disabled={busy !== null}
            title={
              doc.fixed
                ? t("webWiki.agentenAendernDieSeite")
                : t("webWiki.agentenSchlagenAenderungenNur")
            }
            className="ml-auto rounded-full px-2 py-1 text-[12.5px] text-text-3 hover-fine:bg-fill-2 hover-fine:text-text"
            onClick={() =>
              void runAction(
                "fixed",
                () => op("doc.update", { slug: doc.slug, fixed: !doc.fixed }),
                doc.fixed ? t("webWiki.pageUnlocked") : t("webWiki.pageLocked"),
              )
            }
          >
            {doc.fixed ? t("webWiki.loesen") : t("webWiki.festhalten")}
          </button>
        )}
      </div>

      {/* Draft banner */}
      {doc.draft && (
        <div
          role="status"
          className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-[16px] border border-dashed border-contrast/35 bg-fill-1 px-4 py-3 text-meta"
        >
          <span className="min-w-0 flex-1 text-text">
            {t("webWiki.entwurfErscheintErstNach")}
          </span>
          <span className="flex gap-1.5">
            <Button
              size="sm"
              variant="primary"
              disabled={busy !== null}
              onClick={() =>
                void runAction(
                  "approve",
                  () => op("doc.verify", { slug: doc.slug }),
                  t("webWiki.pageApproved"),
                )
              }
            >
              {t("webWiki.freigeben")}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={busy !== null}
              onClick={() =>
                void runAction(
                  "reject",
                  () => op("doc.archive", { slug: doc.slug }),
                  t("webWiki.draftDiscarded"),
                  () => void navigate({ to: "/wiki" }),
                )
              }
            >
              {t("webWiki.verwerfen")}
            </Button>
          </span>
        </div>
      )}

      {/* Stale / Faded banner */}
      {(doc.stale || doc.faded) && !doc.draft && (
        <div
          role="status"
          className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-[16px] bg-bernstein/10 px-4 py-3 text-meta shadow-[inset_0_0_0_1px_rgb(255_196_90/0.36)]"
        >
          <span className="min-w-0 flex-1 text-text">
            {doc.faded
              ? t("webWiki.dieseSeiteIstAusgeblendet")
              : t("webWiki.stimmtDieserStandNoch")}
          </span>
          <Button
            size="sm"
            variant="primary"
            disabled={busy !== null}
            onClick={() =>
              void runAction(
                "verify",
                () => op("doc.verify", { slug: doc.slug }),
                doc.faded
                  ? t("webWiki.pageShown")
                  : t("webWiki.summaryConfirmed"),
              )
            }
          >
            {doc.faded
              ? t("webWiki.wiederEinblenden")
              : t("webWiki.stimmtNoch")}
          </Button>
        </div>
      )}

      {/* Others' suggestions: only the person they wait on decides them. */}
      {doc.suggestionsWaiting.length > 0 && (
        <p className="flex flex-wrap items-center gap-x-1.5 text-meta text-text-3">
          {doc.suggestionsWaiting.map((waiting, index) => {
            const recipient = byHandle.get(waiting.recipient);
            return (
              <span key={waiting.recipient}>
                {index > 0 && "· "}
                {t("webWiki.suggestionsWaitingFor", { count: waiting.count })}{" "}
                {recipient ? (
                  <ActorName actor={recipient} />
                ) : (
                  `@${waiting.recipient}`
                )}
              </span>
            );
          })}
        </p>
      )}

      {/* Open Suggestions: the viewer's own */}
      {doc.suggestions.length > 0 && (
        <section
          id="vorschlaege"
          aria-label={t("webWiki.offeneVorschlaege")}
          className="flex scroll-mt-20 flex-col gap-2"
        >
          {doc.suggestions.map((sug) => {
            const sugAuthor = byHandle.get(sug.author);
            return (
              <div
                key={sug.id}
                className="wiki-suggestion rounded-[16px] bg-glut/10 px-4 py-3 text-meta shadow-[inset_0_0_0_1px_rgb(255_111_74/0.34)]"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0">
                    <span className="font-semibold text-text">
                      {t("webWiki.vorschlagVon")}{" "}
                      {sugAuthor ? (
                        <ActorName actor={sugAuthor} />
                      ) : (
                        t("labels.weightEasyHint")
                      )}
                    </span>
                    {sug.reason && (
                      <span className="text-text-2"> · {sug.reason}</span>
                    )}
                  </div>
                  <div className="flex shrink-0 gap-1.5">
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy !== null}
                      onClick={() =>
                        void runAction(
                          `apply:${sug.id}`,
                          () => op("suggestion.apply", { id: sug.id }),
                          t("webWiki.suggestionAccepted"),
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
                        void runAction(
                          `dismiss:${sug.id}`,
                          () => op("suggestion.dismiss", { id: sug.id }),
                          t("webWiki.suggestionDiscarded"),
                        )
                      }
                    >
                      {t("webWiki.verwerfen")}
                    </Button>
                  </div>
                </div>
                {sug.standMd && (
                  <div className="mt-2 rounded-[10px] bg-well p-2.5 text-[13.5px] whitespace-pre-wrap text-text">
                    <span className="mb-1 block text-[11.5px] font-semibold text-text-3">
                      {t("webWiki.vorgeschlagenerStand")}
                    </span>
                    {sug.standMd}
                  </div>
                )}
                {sug.agentNotes && (
                  <div className="mt-2 rounded-[10px] bg-well p-2.5 font-mono text-[12.5px] whitespace-pre-wrap text-text-2">
                    <span className="mb-1 block font-sans text-[11.5px] font-semibold text-text-3">
                      {t("webWiki.vorgeschlageneAgentenNotizen")}
                    </span>
                    {sug.agentNotes}
                  </div>
                )}
                {sug.playbook && (
                  <div className="mt-2 rounded-[10px] bg-well p-2.5 text-[13px] text-text-2">
                    <span className="font-semibold text-text">
                      {t("webWiki.playbookVorschlag")}
                    </span>{" "}
                    {sug.playbook.purpose} ({sug.playbook.steps.length}{" "}
                    {t("webWiki.schritte")}
                  </div>
                )}
              </div>
            );
          })}
        </section>
      )}

      {/* Human face: Stand */}
      {(showStructured || editingStand) && (
        <section
          aria-label={t("webWiki.aktuellerStand")}
          className="glass-tile rounded-[18px] border border-line p-4 sm:p-5"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-eyebrow font-semibold text-text-2">
                {t("webWiki.stand")}
              </h2>
              {doc.standUpdatedAt && (
                <span className="text-[12.5px] text-text-3">
                  {t("webWiki.aktualisiert")}{" "}
                  {shortDate(doc.standUpdatedAt, language)}
                </span>
              )}
              {standSources.length > 0 && (
                <span className="text-[12.5px] text-text-3">
                  · {standSources.length}{" "}
                  {standSources.length === 1
                    ? t("webWiki.quelle")
                    : t("webWiki.quellen")}
                </span>
              )}
            </div>
            <div className="flex items-center gap-1.5">
              {!doc.stale && !doc.faded && (
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={busy !== null}
                  onClick={() =>
                    void runAction(
                      "verify-inline",
                      () => op("doc.verify", { slug: doc.slug }),
                      t("webWiki.summaryConfirmed"),
                    )
                  }
                >
                  {t("webWiki.stimmtNoch")}
                </Button>
              )}
              {!editingStand && (
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => setEditingStand(true)}
                >
                  {t("webWiki.bearbeiten")}
                </Button>
              )}
            </div>
          </div>

          {editingStand ? (
            <div className="mt-3 flex flex-col gap-2">
              <Textarea
                value={standDraft}
                rows={4}
                placeholder={t("webWiki.kurzUndKlarFuer")}
                onChange={(e) => setStandDraft(e.target.value)}
              />
              <div className="flex flex-wrap items-center justify-between gap-2 text-[12.5px] text-text-3">
                <span>
                  {t("webWiki.zeichen", { length: standDraft.length })}
                </span>
                <div className="flex gap-1.5">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setStandDraft(doc.standMd ?? "");
                      setEditingStand(false);
                    }}
                  >
                    {t("webWiki.abbrechen")}
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    disabled={busy !== null}
                    onClick={() => void saveStand()}
                  >
                    {t("settings.save")}
                  </Button>
                </div>
              </div>
            </div>
          ) : doc.standMd ? (
            <p className="mt-2.5 text-[15.5px] leading-relaxed whitespace-pre-wrap text-text">
              {doc.standMd}
            </p>
          ) : (
            <p className="mt-2 text-meta text-text-3">
              {t("webWiki.nochKeinKurzerStand")}
            </p>
          )}
        </section>
      )}

      {/* Agent face: collapsed by default so humans don't have to look at ugly IDs */}
      {(doc.agentNotes || editingNotes || showStructured) && (
        <details className="rounded-[16px] border border-line bg-fill-1 px-4 py-3 text-meta">
          <summary className="flex cursor-pointer list-none items-center justify-between gap-2 font-medium text-text-2 select-none">
            <span>
              {t("webWiki.agentenNotizen")}{" "}
              <span className="font-normal text-text-3">
                {t("webWiki.technischerKontext")}{" "}
                {doc.agentNotes
                  ? t("webWiki.zeichen", { length: doc.agentNotes.length })
                  : t("webWiki.emptySection")}
                )
              </span>
            </span>
            <span className="text-[12px] text-text-3">
              {t("webWiki.aufklappen")}
            </span>
          </summary>
          <div className="mt-3 border-t border-line pt-3">
            {editingNotes ? (
              <div className="flex flex-col gap-2">
                <Textarea
                  value={notesDraft}
                  rows={5}
                  className="font-mono text-[13px]"
                  placeholder={t("webWiki.idsPfadeBefehleFallstricke")}
                  onChange={(e) => setNotesDraft(e.target.value)}
                />
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px] text-text-3">
                  <span>
                    {t("webWiki.zeichen", { length: notesDraft.length })}
                  </span>
                  <div className="flex gap-1.5">
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        setNotesDraft(doc.agentNotes ?? "");
                        setEditingNotes(false);
                      }}
                    >
                      {t("webWiki.abbrechen")}
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy !== null}
                      onClick={() => void saveNotes()}
                    >
                      {t("settings.save")}
                    </Button>
                  </div>
                </div>
              </div>
            ) : (
              <div className="flex flex-col gap-2">
                {doc.agentNotes ? (
                  <pre className="overflow-x-auto font-mono text-[12.5px] leading-relaxed whitespace-pre-wrap text-text-2">
                    {doc.agentNotes}
                  </pre>
                ) : (
                  <p className="text-text-3">
                    {t("webWiki.nochKeineTechnischenHinweise")}
                  </p>
                )}
                <div className="flex justify-end">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => setEditingNotes(true)}
                  >
                    {t("webWiki.bearbeiten")}
                  </Button>
                </div>
              </div>
            )}
          </div>
        </details>
      )}

      {/* Playbook structure */}
      {doc.kind === "playbook" && doc.playbook && (
        <section
          aria-label={t("webWiki.playbook")}
          className="glass-tile rounded-[18px] border border-line p-4 sm:p-5"
        >
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 flex-1">
              <h2 className="text-eyebrow font-semibold text-text-2">
                {t("webWiki.playbookAblauf")}
              </h2>
              <p className="mt-1 text-[15px] font-medium text-text">
                {doc.playbook.purpose}
              </p>
              <p className="mt-0.5 text-meta text-text-2">
                {t("webWiki.wann")} {doc.playbook.whenToUse}
              </p>
            </div>
            {projects.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label={t("webWiki.zielprojektFuerPlaybook")}
                  value={runProject}
                  onChange={(e) => setRunProject(e.target.value)}
                  className="h-9 rounded-[10px] border border-line bg-fill-2 px-2.5 text-meta text-text outline-none focus-visible:outline-solid"
                >
                  {projects.map((p) => (
                    <option key={p.id} value={p.slug}>
                      {p.name}
                    </option>
                  ))}
                </select>
                <Button
                  size="sm"
                  variant="primary"
                  disabled={!runProject || busy !== null}
                  onClick={() =>
                    void runAction(
                      "run-playbook",
                      () =>
                        op("doc.playbook", {
                          slug: doc.slug,
                          project: runProject,
                        }),
                      t("webWiki.playbookStarted", { project: runProject }),
                    )
                  }
                >
                  {t("webWiki.playbookStarten")}
                </Button>
              </div>
            )}
          </div>

          {doc.playbook.requires.length > 0 && (
            <div className="mt-3 flex flex-wrap items-center gap-1.5">
              <span className="text-[12.5px] text-text-3">
                {t("webWiki.voraussetzungen")}
              </span>
              {doc.playbook.requires.map((req) => (
                <Chip key={req}>{req}</Chip>
              ))}
            </div>
          )}

          <ol className="mt-3 space-y-2 border-t border-line pt-3">
            {doc.playbook.steps.map((step, idx) => (
              <li
                key={`${step.title}-${step.dayOffset ?? ""}`}
                className="flex flex-wrap items-start gap-2.5 rounded-[12px] bg-fill-1 px-3 py-2 text-[14px]"
              >
                <span className="mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full bg-fill-2 font-mono text-[11.5px] text-text-2">
                  {idx + 1}
                </span>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="min-w-0 break-words font-medium text-text">
                      {step.title}
                    </span>
                    {step.requiresApproval && (
                      <Chip tone="gold" className="h-[22px] text-[11.5px]">
                        {t("webWiki.brauchtFreigabe")}
                      </Chip>
                    )}
                    {step.dayOffset != null && (
                      <span className="text-[12px] text-text-3">
                        {t("webWiki.tag")}
                        {step.dayOffset}
                      </span>
                    )}
                  </div>
                  {step.body && (
                    <p className="mt-0.5 break-words text-meta text-text-2">
                      {step.body}
                    </p>
                  )}
                </div>
              </li>
            ))}
          </ol>
        </section>
      )}
    </div>
  );
}

export function DocMemoryBottom({ doc }: { doc: DocDetail }) {
  const language = useLanguage();
  const t = useT();
  const client = useQueryClient();
  const me = useMe();
  const [verlauf, setVerlauf] = useState(doc.verlauf);
  const [olderCount, setOlderCount] = useState(doc.olderVerlaufCount);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [adding, setAdding] = useState(false);
  const [text, setText] = useState("");
  const [source, setSource] = useState("");
  const [kind, setKind] = useState<
    "note" | "decision" | "learning" | "correction"
  >("note");
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    setVerlauf(doc.verlauf);
    setOlderCount(doc.olderVerlaufCount);
  }, [doc.verlauf, doc.olderVerlaufCount]);

  const loadAllVerlauf = async () => {
    setLoadingOlder(true);
    try {
      const full = await op("doc.get", { slug: doc.slug, allVerlauf: true });
      setVerlauf(full.verlauf);
      setOlderCount(0);
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setLoadingOlder(false);
    }
  };

  const addEntry = async (event: FormEvent) => {
    event.preventDefault();
    if (!text.trim() || !source.trim()) return;
    setSubmitting(true);
    try {
      await op("doc.remember", {
        doc: doc.slug,
        kind,
        text: text.trim(),
        source: source.trim(),
      });
      setText("");
      setSource("");
      setAdding(false);
      toast(t("webWiki.imVerlaufFestgehalten"));
      void client.invalidateQueries({ queryKey: docQuery(doc.slug).queryKey });
    } catch (error) {
      toast.error(errorText(error));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="mt-10 flex flex-col gap-6 border-t border-line pt-6">
      {/* Verlauf */}
      <section aria-label={t("nav.history")}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="text-eyebrow font-semibold text-text-2">
            {t("webWiki.verlauf2", { value: verlauf.length + olderCount })}
          </h2>
          <Button
            size="sm"
            variant="ghost"
            icon={<IconPlus size={14} />}
            onClick={() => setAdding((v) => !v)}
          >
            {t("webWiki.eintragHinzufuegen")}
          </Button>
        </div>

        {adding && (
          <form
            onSubmit={addEntry}
            className="mt-3 flex flex-col gap-2.5 rounded-[16px] border border-line bg-fill-1 p-3.5"
          >
            <div className="flex flex-wrap gap-2">
              <select
                aria-label={t("webWiki.artDesEintrags")}
                value={kind}
                onChange={(e) =>
                  setKind(
                    e.target.value as
                      | "note"
                      | "decision"
                      | "learning"
                      | "correction",
                  )
                }
                className="h-9 rounded-[10px] border border-line bg-fill-2 px-2.5 text-meta text-text"
              >
                <option value="note">{t("webWiki.notiz")}</option>
                <option value="decision">{t("webWiki.entscheidung")}</option>
                <option value="learning">{t("webWiki.erkenntnis")}</option>
                <option value="correction">{t("webWiki.korrektur")}</option>
              </select>
              <Input
                value={source}
                onChange={(e) => setSource(e.target.value)}
                placeholder={t("webWiki.quelleZBMeeting")}
                className="min-w-[200px] flex-1"
                required
              />
            </div>
            <Textarea
              value={text}
              onChange={(e) => setText(e.target.value)}
              rows={2}
              maxLength={inputLimit("fact", me.kind)}
              placeholder={t("webWiki.wasHatSichErgeben")}
              required
            />
            <div className="flex justify-end gap-1.5">
              <Button
                size="sm"
                variant="ghost"
                onClick={() => setAdding(false)}
              >
                {t("webWiki.abbrechen")}
              </Button>
              <Button
                size="sm"
                type="submit"
                variant="primary"
                disabled={submitting || !text.trim() || !source.trim()}
              >
                {t("settings.save")}
              </Button>
            </div>
          </form>
        )}

        {verlauf.length === 0 ? (
          <p className="mt-2 text-meta text-text-3">
            {t("webWiki.nochKeineVerlaufseintraege")}
          </p>
        ) : (
          <ol className="mt-3 space-y-2.5">
            {verlauf.map((entry) => (
              <li
                key={entry.id}
                className="rounded-[14px] border border-line bg-fill-1 px-3.5 py-2.5 text-[14px]"
              >
                <div className="flex flex-wrap items-center gap-2 text-[12px] text-text-3">
                  <time
                    dateTime={entry.at}
                    title={editedAt(entry.at, language)}
                    suppressHydrationWarning
                  >
                    {shortDate(entry.at, language)}
                  </time>
                  <span>·</span>
                  <span className="font-medium text-text-2">
                    {entryKindLabel[entry.kind]
                      ? t(entryKindLabel[entry.kind])
                      : entry.kind}
                  </span>
                  <span>·</span>
                  <span>
                    {t("webWiki.quelle2")} {entry.source}
                  </span>
                  {entry.saidBy && <span>· {entry.saidBy}</span>}
                  {entry.status && (
                    <Chip className="h-[20px] px-2 text-[11px]">
                      {entry.status}
                    </Chip>
                  )}
                </div>
                <p className="mt-1 leading-relaxed text-text">{entry.text}</p>
                {entry.quote && (
                  <blockquote className="mt-1 border-l-2 border-line-strong pl-2.5 text-meta italic text-text-2">
                    {t("webWiki.sourceQuote", { quote: entry.quote })}
                  </blockquote>
                )}
              </li>
            ))}
          </ol>
        )}

        {olderCount > 0 && (
          <div className="mt-3">
            <Button
              size="sm"
              variant="ghost"
              disabled={loadingOlder}
              onClick={() => void loadAllVerlauf()}
            >
              {loadingOlder
                ? t("webWiki.laedt")
                : t("webWiki.aeltereAnzeigen", { olderCount })}
            </Button>
          </div>
        )}
      </section>

      {/* Links & Backlinks */}
      {(doc.links.length > 0 || doc.backlinks.length > 0) && (
        <section
          aria-label={t("webWiki.verknuepfungenUndBacklinks")}
          className="grid gap-4 sm:grid-cols-2"
        >
          <div>
            <h2 className="text-eyebrow font-semibold text-text-2">
              {t("webWiki.verknuepfungen", { length: doc.links.length })}
            </h2>
            {doc.links.length === 0 ? (
              <p className="mt-1.5 text-meta text-text-3">
                {t("webWiki.keineAusgehendenLinks")}
              </p>
            ) : (
              <ul className="mt-2 flex flex-wrap gap-1.5">
                {doc.links.map((link) => (
                  <li
                    key={`${link.targetKind}-${link.rawTarget}-${link.label ?? ""}`}
                  >
                    {link.targetKind === "doc" && link.slug ? (
                      <Link
                        to="/wiki/$slug"
                        params={{ slug: link.slug }}
                        className="inline-flex h-8 items-center rounded-full border border-line bg-fill-1 px-3 text-meta text-text hover-fine:bg-fill-2"
                      >
                        {link.label || link.title || link.slug}
                        {link.faded && (
                          <span className="ml-1.5 text-[11px] text-text-3">
                            {t("webWiki.verblasst")}
                          </span>
                        )}
                      </Link>
                    ) : link.targetKind === "project" && link.slug ? (
                      <Link
                        to="/projekte/$slug"
                        params={{ slug: link.slug }}
                        className="inline-flex h-8 items-center rounded-full border border-line bg-fill-1 px-3 text-meta text-text hover-fine:bg-fill-2"
                      >
                        {link.label || link.title || link.slug}
                      </Link>
                    ) : (
                      <span className="inline-flex h-8 items-center rounded-full border border-dashed border-line px-3 text-meta text-text-3">
                        {link.label || link.rawTarget}
                      </span>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </div>

          <div>
            <h2 className="text-eyebrow font-semibold text-text-2">
              {t("webWiki.backlinks", { length: doc.backlinks.length })}
            </h2>
            {doc.backlinks.length === 0 ? (
              <p className="mt-1.5 text-meta text-text-3">
                {t("webWiki.nochKeineVerweiseVon")}
              </p>
            ) : (
              <ul className="mt-2 flex flex-wrap gap-1.5">
                {doc.backlinks.map((bl) => (
                  <li key={`${bl.slug}-${bl.label ?? ""}`}>
                    <Link
                      to="/wiki/$slug"
                      params={{ slug: bl.slug }}
                      className="inline-flex h-8 items-center rounded-full border border-line bg-fill-1 px-3 text-meta text-text hover-fine:bg-fill-2"
                    >
                      {bl.title}
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>
      )}
    </div>
  );
}
