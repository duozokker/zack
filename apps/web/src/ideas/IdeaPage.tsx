import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { useLanguage, useT } from "../i18n";
import { inputLimit } from "../lib/limits";
import { useActors, useMe } from "../shell/data";
import { PageColumn } from "../shell/PageHeader";
import { useOpenTask } from "../shell/shell-state";
import { statusKey } from "../tasks/labels";
import { taskId } from "../tasks/model";
import { Avatar } from "../ui/Avatar";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { cx } from "../ui/cx";
import { Fold } from "../ui/Fold";
import { Input, Textarea } from "../ui/Input";
import {
  IconArrowUp,
  IconLink,
  IconMore,
  IconPlus,
  IconSpark,
  IconTrash,
} from "../ui/icons";
import { Menu } from "../ui/Menu";
import { ringState, StateRing } from "../ui/StateRing";
import { ConcludeExperimentDialog } from "./ConcludeExperimentDialog";
import { DecisionDialog } from "./DecisionDialog";
import { FoldCard } from "./FoldCard";
import {
  type AssumptionKind,
  type AssumptionLevel,
  type AssumptionState,
  assumptionKindLabel,
  assumptionStateLabel,
  decisionReasonLabel,
  type EvidenceKind,
  type EvidenceStrength,
  type EvidenceVerdict,
  evidenceKindLabel,
  evidenceStrengthLabel,
  evidenceVerdictLabel,
  formatShortDate,
  type IdeaDecision,
  type IdeaDetail,
  ideaId,
  outcomeLabel,
  stageLabel,
  verdict,
} from "./model";
import { useIdeaMutations } from "./queries";
import { type MatrixPoint, ScatterMatrix } from "./ScatterMatrix";
import { StartExperimentDialog } from "./StartExperimentDialog";

const briefFields = [
  {
    key: "briefForWhom",
    label: "webIdeas.fuerWen",
    placeholder: "webIdeas.konkreteZielgruppeRolle",
  },
  {
    key: "briefProblem",
    label: "webIdeas.welchesProblem",
    placeholder: "webIdeas.wiederkehrenderSchmerzImAlltag",
  },
  {
    key: "briefToday",
    label: "webIdeas.wieLoesenSieEs",
    placeholder: "webIdeas.workaroundExcelAgenturWettbewerber",
  },
  {
    key: "briefSolution",
    label: "webIdeas.unsereLoesungInEinem",
    placeholder: "webIdeas.wasGenauLiefernWir",
  },
  {
    key: "briefWhyNow",
    label: "webIdeas.warumWirWarumJetzt",
    placeholder: "webIdeas.unserVorteilOderAktueller",
  },
] as const;

import { localizeIdeaRecommendation } from "./built-in-copy";

export function IdeaPage({ idea }: { idea: IdeaDetail }) {
  const language = useLanguage();
  const t = useT();
  const recommendation = localizeIdeaRecommendation(
    idea.suggestedNextStep,
    language,
  );
  const me = useMe();
  const actors = useActors();
  const openTask = useOpenTask();
  const { run } = useIdeaMutations();

  // Editable header + brief + notes
  const [title, setTitle] = useState(idea.title);
  const [summary, setSummary] = useState(idea.summary ?? "");
  const [brief, setBrief] = useState({
    briefForWhom: idea.briefForWhom ?? "",
    briefProblem: idea.briefProblem ?? "",
    briefToday: idea.briefToday ?? "",
    briefSolution: idea.briefSolution ?? "",
    briefWhyNow: idea.briefWhyNow ?? "",
  });
  const [notesMd, setNotesMd] = useState(idea.notesMd ?? "");
  const [briefOpen, setBriefOpen] = useState(
    Boolean(
      idea.briefForWhom ||
        idea.briefProblem ||
        idea.briefToday ||
        idea.briefSolution ||
        idea.briefWhyNow,
    ),
  );

  // Sync local state when switching ideas or after server updates
  useEffect(() => {
    setTitle(idea.title);
    setSummary(idea.summary ?? "");
    setBrief({
      briefForWhom: idea.briefForWhom ?? "",
      briefProblem: idea.briefProblem ?? "",
      briefToday: idea.briefToday ?? "",
      briefSolution: idea.briefSolution ?? "",
      briefWhyNow: idea.briefWhyNow ?? "",
    });
    setNotesMd(idea.notesMd ?? "");
  }, [
    idea.title,
    idea.summary,
    idea.briefForWhom,
    idea.briefProblem,
    idea.briefToday,
    idea.briefSolution,
    idea.briefWhyNow,
    idea.notesMd,
  ]);

  // Dialogs
  const [decisionOpen, setDecisionOpen] = useState<IdeaDecision | null>(null);
  const [startExpOpen, setStartExpOpen] = useState<{
    open: boolean;
    playbook?: string | null;
  }>({ open: false });
  const [concludingExp, setConcludingExp] = useState<
    IdeaDetail["experiments"][number] | null
  >(null);

  // Assumptions UI
  const [assumptionMode, setAssumptionMode] = useState<"list" | "matrix">(
    "list",
  );
  const [newStatement, setNewStatement] = useState("");
  const [newKind, setNewKind] = useState<AssumptionKind>("wollen");
  const [newImp, setNewImp] = useState<AssumptionLevel>("hoch");
  const [newUnc, setNewUnc] = useState<AssumptionLevel>("hoch");

  // Evidence UI
  const [showEvidenceForm, setShowEvidenceForm] = useState(false);
  const [evKind, setEvKind] = useState<EvidenceKind>("gespraech");
  const [evText, setEvText] = useState("");
  const [evValue, setEvValue] = useState("");
  const [evSource, setEvSource] = useState("");
  const [evLink, setEvLink] = useState("");
  const [evVerdict, setEvVerdict] = useState<EvidenceVerdict>("stuetzt");
  const [evStrength, setEvStrength] = useState<EvidenceStrength>("einsatz");
  const [evAssumption, setEvAssumption] = useState("");
  const [evExperiment, setEvExperiment] = useState("");

  // Comment UI
  const [commentText, setCommentText] = useState("");

  const isDecided =
    idea.stage === "bauen" ||
    idea.stage === "geparkt" ||
    idea.stage === "verworfen";
  const riskiest = idea.assumptions.find((a) => a.isRiskiest) ?? null;

  const saveTitleSummary = () => {
    const cleanTitle = title.trim();
    if (!cleanTitle) {
      setTitle(idea.title);
      return;
    }
    const cleanSummary = summary.trim() || null;
    if (cleanTitle === idea.title && cleanSummary === (idea.summary ?? null))
      return;
    void run(
      "idea.update",
      { id: idea.num, title: cleanTitle, summary: cleanSummary },
      t("webIdeas.saved"),
      true,
    );
  };

  const saveBrief = () => {
    void run(
      "idea.update",
      {
        id: idea.num,
        briefForWhom: brief.briefForWhom.trim() || null,
        briefProblem: brief.briefProblem.trim() || null,
        briefToday: brief.briefToday.trim() || null,
        briefSolution: brief.briefSolution.trim() || null,
        briefWhyNow: brief.briefWhyNow.trim() || null,
      },
      t("webIdeas.steckbriefGespeichert"),
      true,
    );
  };

  const saveNotes = () => {
    const clean = notesMd.trim() || null;
    if (clean === (idea.notesMd ?? null)) return;
    void run(
      "idea.update",
      { id: idea.num, notesMd: clean },
      t("webIdeas.notizenGespeichert"),
      true,
    );
  };

  const setRating = (
    field: "wert" | "aufwand" | "sicherheit",
    value: number,
  ) => {
    const base = idea.ratings.myRating ?? {
      wert: Math.round(idea.ratings.averages.wert ?? 3),
      aufwand: Math.round(idea.ratings.averages.aufwand ?? 3),
      sicherheit: Math.round(idea.ratings.averages.sicherheit ?? 2),
    };
    void run("idea.rate", { id: idea.num, ...base, [field]: value });
  };

  const addAssumption = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newStatement.trim()) return;
    await run(
      "assumption.add",
      {
        idea: idea.num,
        statement: newStatement.trim(),
        kind: newKind,
        importance: newImp,
        uncertainty: newUnc,
      },
      t("webIdeas.annahmeHinzugefuegt"),
      true,
    );
    setNewStatement("");
  };

  const addEvidence = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!evText.trim()) return;
    await run(
      "evidence.add",
      {
        idea: idea.num,
        kind: evKind,
        text: evText.trim(),
        value: evValue.trim() || null,
        sourceLabel: evSource.trim() || null,
        link: evLink.trim() || null,
        verdict: evVerdict,
        strength: evStrength,
        assumption: evAssumption || null,
        experiment: evExperiment || null,
      },
      t("webIdeas.belegFestgehalten", {
        value: t(evidenceStrengthLabel[evStrength]),
      }),
      true,
    );
    setEvText("");
    setEvValue("");
    setEvSource("");
    setEvLink("");
    setShowEvidenceForm(false);
  };

  const addComment = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!commentText.trim()) return;
    await run("idea.comment.add", {
      id: idea.num,
      text: commentText.trim(),
    });
    setCommentText("");
  };

  const assumptionPoints: MatrixPoint[] = idea.assumptions
    .filter((a) => a.state === "offen" || a.state === "wird_geprueft")
    .map((a) => ({
      id: a.id,
      label: a.statement,
      sublabel: `${t(assumptionKindLabel[a.kind])} · ${t(assumptionStateLabel[a.state])}`,
      x: a.uncertainty === "hoch" ? 2 : 1,
      y: a.importance === "hoch" ? 2 : 1,
      tone: a.isRiskiest
        ? "glut"
        : a.state === "wird_geprueft"
          ? "strom"
          : a.importance === "hoch" && a.uncertainty === "hoch"
            ? "bernstein"
            : "neutral",
      strong: a.isRiskiest,
    }));

  const highConfidenceWithoutProof =
    (idea.ratings.averages.sicherheit ?? 0) >= 4 &&
    idea.evidenceSummary.einsatz === 0;

  return (
    <PageColumn wide>
      {/* The title where every page has it (see shell/PageHeader). */}
      <div className="pt-[30px] max-md:pt-5">
        <Textarea
          bare
          data-own-size
          value={title}
          maxLength={inputLimit("ideaTitle", me.kind)}
          onChange={(e) => setTitle(e.target.value)}
          onBlur={saveTitleSummary}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              e.currentTarget.blur();
            }
          }}
          aria-label={t("errors.fieldIdeaTitle")}
          className="-mb-[3px] w-full pb-[3px] text-page font-semibold text-text [field-sizing:content] max-md:text-[42px] max-md:leading-[46px]"
        />
      </div>
      {/* The meta line: where it sits, its stage, owner and votes */}
      <div className="mt-1 flex flex-wrap items-center gap-2 pb-5 max-md:pb-4">
        <Link
          to="/ideen"
          className="text-meta font-medium text-text-2 transition-colors hover-fine:text-text"
        >
          {t("webIdeas.ideen")}
        </Link>
        <span className="text-text-3">/</span>
        <span className="font-mono text-meta text-text-2">
          {ideaId(idea.num)}
        </span>
        <Chip
          tone={
            idea.stage === "bauen" || idea.stage === "validierung"
              ? "ok"
              : idea.stage === "geparkt"
                ? "warn"
                : idea.stage === "verworfen"
                  ? "danger"
                  : "default"
          }
        >
          {t(stageLabel[idea.stage])}
        </Chip>
        {idea.creatorKind === "agent" && (
          <Chip className="font-mono text-[12px]">
            <IconSpark size={12} className="text-strom" />
            {idea.creator}
          </Chip>
        )}
        {idea.project && (
          <Link
            to="/projekte/$slug"
            params={{ slug: idea.project.slug }}
            className="inline-flex items-center gap-1.5 rounded-full bg-minze/12 px-2.5 py-1 text-[12.5px] font-medium text-minze shadow-[inset_0_0_0_1px_rgb(98_230_180/0.3)] hover-fine:bg-minze/20"
          >
            <IconLink size={12} />
            {t("webIdeas.projekt")} {idea.project.name}
          </Link>
        )}
        <div className="ml-auto flex flex-wrap items-center gap-2">
          <select
            aria-label={t("webIdeas.verantwortlich")}
            value={idea.owner ?? ""}
            onChange={(e) =>
              void run(
                "idea.update",
                { id: idea.num, owner: e.target.value || null },
                t("webIdeas.ownerChanged"),
              )
            }
            className="select-capsule h-8 text-[12.5px]"
          >
            <option value="">{t("webIdeas.ohneOwner")}</option>
            {actors.humans.map((h) => (
              <option key={h.id} value={h.handle}>
                {h.name}
              </option>
            ))}
          </select>
          <button
            type="button"
            onClick={() =>
              void run(idea.votes.myVote ? "idea.unvote" : "idea.vote", {
                id: idea.num,
              })
            }
            aria-pressed={idea.votes.myVote}
            className={cx(
              "press inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-meta font-semibold transition-colors",
              idea.votes.myVote
                ? "bg-strom/25 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.55)]"
                : "bg-fill-1 text-text-2 shadow-[inset_0_0_0_1px_var(--color-line)] hover-fine:bg-fill-2 hover-fine:text-text",
            )}
          >
            <IconArrowUp size={13} />
            <span className="tabular">{idea.votes.count}</span>
          </button>
        </div>
      </div>

      {/* Title and 1-2 sentence summary */}
      <div className="mb-5 flex flex-col gap-2">
        <Textarea
          bare
          data-own-size
          value={summary}
          maxLength={inputLimit("ideaShort", me.kind)}
          onChange={(e) => setSummary(e.target.value)}
          onBlur={saveTitleSummary}
          placeholder={t("webIdeas.kurzbeschreibungWerHatWelches")}
          aria-label={t("errors.fieldIdeaSummary")}
          className="text-lede text-text-2"
        />
      </div>

      {/* Decision bar OR Decision record */}
      {isDecided ? (
        <section className="glass-tile relative mb-6 rounded-[20px] p-4 sm:p-5">
          <span
            aria-hidden="true"
            className={cx(
              "absolute top-4 bottom-4 left-0 w-[3px] rounded-full",
              idea.stage === "bauen"
                ? "bg-minze shadow-[0_0_14px_var(--color-minze)]"
                : idea.stage === "geparkt"
                  ? "edge-bernstein"
                  : "edge-glut",
            )}
          />
          <div className="flex flex-wrap items-start justify-between gap-3 pl-2">
            <div className="flex flex-col gap-1.5">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-title font-semibold text-text">
                  {t("webIdeas.entschieden")} {t(stageLabel[idea.stage])}
                </span>
                {idea.decisionReason && (
                  <Chip>{t(decisionReasonLabel[idea.decisionReason])}</Chip>
                )}
                {idea.decidedAt && (
                  <span className="text-meta text-text-3">
                    {t("webIdeas.am")}{" "}
                    {formatShortDate(idea.decidedAt, language)}
                    {idea.decidedByHandle ? ` · @${idea.decidedByHandle}` : ""}
                  </span>
                )}
              </div>
              {idea.decisionFailedAssumption && (
                <p className="text-meta text-text-2">
                  <strong className="font-medium text-text">
                    {t("webIdeas.gescheiterteAnnahmeZahlen")}{" "}
                  </strong>
                  {idea.decisionFailedAssumption}
                </p>
              )}
              {idea.decisionLearning && (
                <p className="text-body text-text">
                  <strong className="font-medium text-text-2">
                    {t("webIdeas.erkenntnis")}{" "}
                  </strong>
                  {idea.decisionLearning}
                </p>
              )}
              {idea.revisitTrigger && (
                <p className="text-meta text-bernstein">
                  {t("webIdeas.wiederAnsehenWenn")} {idea.revisitTrigger}
                  {idea.revisitOn
                    ? t("webIdeas.wiedervorlage", {
                        formatShortDate: formatShortDate(
                          idea.revisitOn,
                          language,
                        ),
                      })
                    : ""}
                </p>
              )}
            </div>
            <div className="flex items-center gap-2">
              {idea.stage === "bauen" && !idea.project && (
                <Button
                  variant="primary"
                  size="sm"
                  onClick={() => setDecisionOpen("bauen")}
                >
                  {t("webIdeas.alsProjektStarten")}
                </Button>
              )}
              <Button
                variant="secondary"
                size="sm"
                onClick={() =>
                  void run(
                    "idea.reopen",
                    { id: idea.num },
                    t("webIdeas.reopened", { idea: ideaId(idea.num) }),
                    true,
                  )
                }
              >
                {t("webIdeas.wiederOeffnen")}
              </Button>
            </div>
          </div>
        </section>
      ) : (
        <section className="glass-tile mb-6 flex flex-wrap items-center justify-between gap-3 rounded-[18px] px-4 py-3">
          <div className="flex flex-wrap items-center gap-1.5">
            {(["funke", "auswahl", "validierung"] as const).map((st) => (
              <button
                key={st}
                type="button"
                aria-pressed={idea.stage === st}
                onClick={() =>
                  void run(
                    "idea.stage",
                    { id: idea.num, stage: st },
                    `Phase: ${t(stageLabel[st])}`,
                    true,
                  )
                }
                className={cx(
                  "press h-8 rounded-full px-3 text-meta font-medium transition-colors",
                  idea.stage === st
                    ? "glass-lit text-text"
                    : "bg-fill-1 text-text-2 hover-fine:bg-fill-2 hover-fine:text-text",
                )}
              >
                {t(stageLabel[st])}
              </button>
            ))}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setDecisionOpen("bauen")}
            >
              {t("webIdeas.alsProjektStarten")}
            </Button>
            <Menu
              label={t("webIdeas.andersEntscheiden")}
              trigger={
                <Button
                  variant="ghost"
                  size="sm"
                  square
                  aria-label={t("webIdeas.andersEntscheiden")}
                  icon={<IconMore size={14} />}
                />
              }
              items={[
                {
                  label: t("webIdeas.parken"),
                  onSelect: () => setDecisionOpen("geparkt"),
                },
                {
                  label: t("webIdeas.verwerfen"),
                  tone: "danger",
                  onSelect: () => setDecisionOpen("verworfen"),
                },
              ]}
            />
          </div>
        </section>
      )}

      {/* Riskiest assumption callout + one suggested next step */}
      {!isDecided && (
        <section className="glass-tile relative mb-6 overflow-hidden rounded-[20px] p-4 sm:p-5">
          <span
            aria-hidden="true"
            className={cx(
              "absolute top-4 bottom-4 left-0 w-[3px] rounded-full",
              riskiest ? "edge-glut" : "bg-strom",
            )}
          />
          <div className="flex flex-col gap-3 pl-2 sm:flex-row sm:items-center sm:justify-between">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2">
                <span className="text-eyebrow font-semibold tracking-wide text-text-3 uppercase">
                  {riskiest
                    ? t("webIdeas.riskantesteAnnahme")
                    : t("webIdeas.naechsterSchritt")}
                </span>
                {riskiest && (
                  <Chip tone="danger" className="h-5 px-2 text-[11px]">
                    {t(assumptionKindLabel[riskiest.kind])}
                  </Chip>
                )}
              </div>
              <p className="mt-1 text-title font-semibold text-text">
                {riskiest ? riskiest.statement : recommendation.label}
              </p>
              <p className="mt-0.5 text-meta text-text-2">
                {riskiest
                  ? t("webIdeas.empfohlenerSchritt", {
                      label: recommendation.label,
                      reason: recommendation.reason,
                    })
                  : recommendation.reason}
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {(() => {
                const runningExp = idea.experiments.find(
                  (e) => e.state === "laeuft",
                );
                if (!idea.suggestedNextStep.playbook && runningExp) {
                  return (
                    <Button
                      variant="primary"
                      onClick={() => setConcludingExp(runningExp)}
                    >
                      {t("webIdeas.experimentAuswerten")}
                    </Button>
                  );
                }
                return (
                  <Button
                    variant="primary"
                    onClick={() =>
                      setStartExpOpen({
                        open: true,
                        playbook: idea.suggestedNextStep.playbook,
                      })
                    }
                  >
                    {idea.suggestedNextStep.playbook
                      ? language === "de"
                        ? recommendation.label.replace(
                            /( starten)?$/,
                            " starten",
                          )
                        : t("webIdeas.experimentStarten")
                      : t("webIdeas.experimentStarten")}
                  </Button>
                );
              })()}
            </div>
          </div>
        </section>
      )}

      {/* Main two-column responsive layout */}
      <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-[minmax(0,1fr)_340px] lg:grid-rows-[auto_1fr]">
        {/* Left column: Brief, Assumptions, Experiments, Evidence, Notes & Comments */}
        <div className="order-2 flex min-w-0 flex-col gap-6 lg:col-start-1 lg:row-span-2 lg:row-start-1">
          {/* Brief (Steckbrief) */}
          <section className="glass-tile rounded-[20px] p-4 sm:p-5">
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-title font-semibold text-text">
                {t("webIdeas.steckbrief")}
              </h2>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setBriefOpen((v) => !v)}
              >
                {briefOpen
                  ? t("webIdeas.einklappen")
                  : t("webIdeas.ausfuellen")}
              </Button>
            </div>
            {briefOpen ? (
              <div className="mt-3.5 flex flex-col gap-3">
                {briefFields.map((field) => (
                  <div key={field.key} className="flex flex-col gap-1">
                    <label
                      htmlFor={`idea-${field.key}`}
                      className="text-eyebrow font-medium text-text-3"
                    >
                      {t(field.label)}
                    </label>
                    <Textarea
                      id={`idea-${field.key}`}
                      value={brief[field.key]}
                      maxLength={inputLimit("ideaShort", me.kind)}
                      placeholder={t(field.placeholder)}
                      onChange={(e) =>
                        setBrief((prev) => ({
                          ...prev,
                          [field.key]: e.target.value,
                        }))
                      }
                      onBlur={saveBrief}
                      className="min-h-[42px] text-meta"
                    />
                  </div>
                ))}
              </div>
            ) : (
              <p className="mt-1.5 text-meta text-text-3">
                {t("webIdeas.optionalFuerWenWelches")}
              </p>
            )}
          </section>

          {/* Assumptions (Annahmen) + reusable ScatterMatrix */}
          <FoldCard
            title={t("webIdeas.annahmen")}
            count={idea.assumptions.length}
          >
            <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
              <div className="segmented h-8">
                <button
                  type="button"
                  aria-pressed={assumptionMode === "list"}
                  onClick={() => setAssumptionMode("list")}
                  className="segment px-3 text-[12.5px]"
                >
                  {t("webIdeas.liste")}
                </button>
                <button
                  type="button"
                  aria-pressed={assumptionMode === "matrix"}
                  onClick={() => setAssumptionMode("matrix")}
                  className="segment px-3 text-[12.5px]"
                >
                  {t("webIdeas.matrix")}
                </button>
              </div>
            </div>

            {assumptionMode === "matrix" ? (
              <div className="mb-4">
                {assumptionPoints.length === 0 ? (
                  <p className="py-6 text-center text-meta text-text-3">
                    {t("webIdeas.keineOffenenAnnahmenFuer")}
                  </p>
                ) : (
                  <ScatterMatrix
                    compact
                    points={assumptionPoints}
                    minX={1}
                    maxX={2}
                    minY={1}
                    maxY={2}
                    xAxis={{
                      label: t("webIdeas.unsicherheit"),
                      low: t("labels.priorityLow"),
                      high: t("labels.priorityHigh"),
                    }}
                    yAxis={{
                      label: t("webIdeas.wichtigkeit"),
                      low: t("labels.priorityLow"),
                      high: t("labels.priorityHigh"),
                    }}
                    quadrants={{
                      topLeft: t("webIdeas.importantCertain"),
                      topRight: t("webIdeas.testFirst"),
                      bottomLeft: t("webIdeas.later"),
                      bottomRight: t("webIdeas.watch"),
                      highlight: "topRight",
                    }}
                    onMove={(id, x, y) => {
                      void run(
                        "assumption.update",
                        {
                          id,
                          uncertainty: x >= 2 ? "hoch" : "niedrig",
                          importance: y >= 2 ? "hoch" : "niedrig",
                        },
                        t("webIdeas.assumptionMoved"),
                      );
                    }}
                  />
                )}
              </div>
            ) : idea.assumptions.length === 0 ? (
              <p className="mb-4 text-meta text-text-3">
                {t("webIdeas.nochKeineAnnahmenFestgehalten")}
              </p>
            ) : (
              <ul className="mb-4 flex flex-col gap-2">
                {idea.assumptions.map((a) => (
                  <li
                    key={a.id}
                    id={`assumption-${a.id}`}
                    className={cx(
                      "relative flex flex-col gap-2 rounded-card bg-fill-1 p-3 shadow-[inset_0_0_0_1px_var(--color-line)]",
                      a.isRiskiest &&
                        "shadow-[inset_0_0_0_1px_rgb(255_111_74/0.4)]",
                    )}
                  >
                    {a.isRiskiest && (
                      <span
                        aria-hidden="true"
                        className="edge-glut absolute top-3 bottom-3 left-0 w-[3px] rounded-full"
                      />
                    )}
                    <div className="flex flex-wrap items-start justify-between gap-2 pl-1">
                      <p className="min-w-0 flex-1 text-body font-medium text-text">
                        {a.statement}
                      </p>
                      <select
                        aria-label={t("webIdeas.statusDerAnnahme")}
                        value={a.state}
                        onChange={(e) =>
                          void run("assumption.update", {
                            id: a.id,
                            state: e.target.value as AssumptionState,
                          })
                        }
                        className="select-capsule h-7 text-[12px]"
                      >
                        {(
                          [
                            "offen",
                            "wird_geprueft",
                            "bestaetigt",
                            "widerlegt",
                          ] as const
                        ).map((st) => (
                          <option key={st} value={st}>
                            {t(assumptionStateLabel[st])}
                          </option>
                        ))}
                      </select>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 pl-1 text-[12px] text-text-3">
                      <span>{t(assumptionKindLabel[a.kind])}</span>
                      <span>
                        {t("webIdeas.wichtigkeit2")} {a.importance}
                      </span>
                      <span>
                        {t("webIdeas.unsicherheit2")} {a.uncertainty}
                      </span>
                      {a.isRiskiest && (
                        <Chip tone="danger" className="h-5 px-2 text-[11px]">
                          {t("webIdeas.riskanteste")}
                        </Chip>
                      )}
                      <button
                        type="button"
                        aria-label={t("webIdeas.annahmeEntfernen")}
                        onClick={() =>
                          void run(
                            "assumption.remove",
                            { id: a.id },
                            t("webIdeas.assumptionRemoved"),
                            true,
                          )
                        }
                        className="ml-auto rounded-full p-1 text-text-3 hover-fine:bg-fill-2 hover-fine:text-text"
                      >
                        <IconTrash size={13} />
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}

            {/* Quick add assumption */}
            <form
              onSubmit={addAssumption}
              className="flex flex-col gap-2 rounded-card bg-fill-1 p-3"
            >
              <Input
                value={newStatement}
                onChange={(e) => setNewStatement(e.target.value)}
                placeholder={t("webIdeas.neueAnnahmeWasMuss")}
                className="h-10 text-meta"
              />
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label={t("webIdeas.artDerAnnahme")}
                  value={newKind}
                  onChange={(e) => setNewKind(e.target.value as AssumptionKind)}
                  className="select-capsule h-8 text-[12.5px]"
                >
                  <option value="wollen">{t("webIdeas.wollenSieEs")}</option>
                  <option value="zahlen">{t("webIdeas.zahltEsSichAus")}</option>
                  <option value="bauen">
                    {t("webIdeas.koennenWirEsBauen")}
                  </option>
                </select>
                <select
                  aria-label={t("webIdeas.wichtigkeit")}
                  value={newImp}
                  onChange={(e) => setNewImp(e.target.value as AssumptionLevel)}
                  className="select-capsule h-8 text-[12.5px]"
                >
                  <option value="hoch">{t("webIdeas.wichtigkeitHoch")}</option>
                  <option value="niedrig">
                    {t("webIdeas.wichtigkeitNiedrig")}
                  </option>
                </select>
                <select
                  aria-label={t("webIdeas.unsicherheit")}
                  value={newUnc}
                  onChange={(e) => setNewUnc(e.target.value as AssumptionLevel)}
                  className="select-capsule h-8 text-[12.5px]"
                >
                  <option value="hoch">{t("webIdeas.unsicherheitHoch")}</option>
                  <option value="niedrig">
                    {t("webIdeas.unsicherheitNiedrig")}
                  </option>
                </select>
                <Button
                  type="submit"
                  variant="secondary"
                  size="sm"
                  disabled={!newStatement.trim()}
                  className="ml-auto"
                >
                  {t("webIdeas.hinzufuegen")}
                </Button>
              </div>
            </form>
          </FoldCard>

          {/* Experiments */}
          <FoldCard
            title={t("webIdeas.experimente")}
            count={idea.experiments.length}
          >
            <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
              <Button
                variant="secondary"
                size="sm"
                icon={<IconPlus size={13} />}
                onClick={() => setStartExpOpen({ open: true })}
              >
                {t("webIdeas.ausVorlageStarten")}
              </Button>
            </div>

            {idea.experiments.length === 0 ? (
              <p className="text-meta text-text-3">
                {t("webIdeas.nochKeinExperimentGelaufen")}
              </p>
            ) : (
              <div className="flex flex-col gap-3">
                {idea.experiments.map((exp) => {
                  const thresholdChanged =
                    exp.initialThreshold &&
                    exp.initialThreshold !== exp.threshold;
                  return (
                    <div
                      key={exp.id}
                      id={`experiment-${exp.id}`}
                      className={cx(
                        "relative flex flex-col gap-2.5 rounded-card bg-fill-1 p-3.5 shadow-[inset_0_0_0_1px_var(--color-line)]",
                        exp.isOverdue &&
                          "shadow-[inset_0_0_0_1px_rgb(255_111_74/0.4)]",
                      )}
                    >
                      {exp.isOverdue && (
                        <span
                          aria-hidden="true"
                          className="edge-glut absolute top-3 bottom-3 left-0 w-[3px] rounded-full"
                        />
                      )}
                      <div className="flex flex-wrap items-start justify-between gap-2 pl-1">
                        <div>
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-body font-semibold text-text">
                              {exp.title}
                            </span>
                            {exp.state === "laeuft" ? (
                              <Chip
                                tone={exp.isOverdue ? "danger" : "default"}
                                className="h-5 px-2 text-[11px]"
                              >
                                {exp.isOverdue
                                  ? t("webIdeas.ueberfaellig2")
                                  : t("webIdeas.laeuft")}
                              </Chip>
                            ) : exp.outcome ? (
                              <Chip
                                tone={
                                  exp.outcome === "bestanden"
                                    ? "ok"
                                    : exp.outcome === "durchgefallen"
                                      ? "danger"
                                      : "warn"
                                }
                                className="h-5 px-2 text-[11px]"
                              >
                                {t(outcomeLabel[exp.outcome])}
                              </Chip>
                            ) : (
                              <Chip
                                tone="draft"
                                className="h-5 px-2 text-[11px]"
                              >
                                {t("labels.statusDraft")}
                              </Chip>
                            )}
                          </div>
                          <p className="mt-1 text-meta text-text-2">
                            {exp.hypothesis}
                          </p>
                        </div>
                        {exp.state === "laeuft" && (
                          <Button
                            variant="secondary"
                            size="sm"
                            onClick={() => setConcludingExp(exp)}
                          >
                            {t("webIdeas.auswerten")}
                          </Button>
                        )}
                      </div>

                      <div className="pl-1 text-[12.5px] text-text-3">
                        <span>
                          {t("webIdeas.schwelle")} {exp.threshold}
                        </span>
                        {thresholdChanged && (
                          <span className="ml-2 text-bernstein">
                            {t("webIdeas.nachStartGeaendertStart", {
                              initialThreshold: exp.initialThreshold ?? "",
                            })}
                          </span>
                        )}
                        {exp.dueOn && (
                          <span className="ml-2">
                            {t("webIdeas.bis2")}{" "}
                            {formatShortDate(exp.dueOn, language)}
                          </span>
                        )}
                      </div>

                      {exp.result && (
                        <div className="rounded-[10px] bg-fill-1 px-3 py-2 text-meta">
                          <p className="font-medium text-text">
                            {t("webIdeas.ergebnis")} {exp.result}
                          </p>
                          {exp.learning && (
                            <p className="mt-0.5 text-text-2">{exp.learning}</p>
                          )}
                        </div>
                      )}

                      {exp.tasksTotal > 0 && (
                        <a
                          className="text-meta underline"
                          href="#ideen-aufgaben"
                        >
                          {t("webIdeas.vonAufgabenErledigt", {
                            tasksDone: exp.tasksDone,
                            tasksTotal: exp.tasksTotal,
                          })}
                        </a>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </FoldCard>

          {/* Evidence (Belege) */}
          <FoldCard title={t("webIdeas.belege")} count={idea.evidence.length}>
            <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <Chip
                  tone={idea.evidenceSummary.einsatz > 0 ? "ok" : "default"}
                >
                  {t("webIdeas.einsatz", {
                    einsatz: idea.evidenceSummary.einsatz,
                  })}
                </Chip>
                <Chip tone="draft">
                  {t("webIdeas.meinung3", {
                    meinung: idea.evidenceSummary.meinung,
                  })}
                </Chip>
              </div>
              <Button
                variant="secondary"
                size="sm"
                icon={<IconPlus size={13} />}
                onClick={() => setShowEvidenceForm((v) => !v)}
              >
                {t("webIdeas.belegHinzufuegen")}
              </Button>
            </div>

            {showEvidenceForm && (
              <form
                onSubmit={addEvidence}
                className="mb-4 flex flex-col gap-3 rounded-card bg-fill-1 p-3.5 shadow-[inset_0_0_0_1px_var(--color-line)]"
              >
                <div className="flex flex-wrap items-center gap-2">
                  <div className="segmented h-8">
                    <button
                      type="button"
                      aria-pressed={evStrength === "einsatz"}
                      onClick={() => setEvStrength("einsatz")}
                      className="segment px-3 text-[12.5px]"
                    >
                      {t("webIdeas.einsatzStark")}
                    </button>
                    <button
                      type="button"
                      aria-pressed={evStrength === "meinung"}
                      onClick={() => setEvStrength("meinung")}
                      className="segment px-3 text-[12.5px]"
                    >
                      {t("webIdeas.meinungSchwach")}
                    </button>
                  </div>
                  <select
                    aria-label={t("webIdeas.urteil")}
                    value={evVerdict}
                    onChange={(e) =>
                      setEvVerdict(e.target.value as EvidenceVerdict)
                    }
                    className="select-capsule h-8 text-[12.5px]"
                  >
                    <option value="stuetzt">{t("webIdeas.stuetzt")}</option>
                    <option value="widerspricht">
                      {t("webIdeas.widerspricht")}
                    </option>
                    <option value="neutral">{t("webIdeas.neutral")}</option>
                  </select>
                  <select
                    aria-label={t("webIdeas.art")}
                    value={evKind}
                    onChange={(e) => setEvKind(e.target.value as EvidenceKind)}
                    className="select-capsule h-8 text-[12.5px]"
                  >
                    {(
                      [
                        "gespraech",
                        "zahl",
                        "zusage",
                        "wettbewerber",
                        "demo",
                        "sonstiges",
                      ] as const
                    ).map((k) => (
                      <option key={k} value={k}>
                        {t(evidenceKindLabel[k])}
                      </option>
                    ))}
                  </select>
                </div>

                <Textarea
                  value={evText}
                  onChange={(e) => setEvText(e.target.value)}
                  placeholder={
                    evStrength === "einsatz"
                      ? t("webIdeas.wasGenauWurdeEingesetzt")
                      : t("webIdeas.wasWurdeGesagtOder")
                  }
                  required
                  className="min-h-[60px] text-meta"
                />

                <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
                  <Input
                    value={evSource}
                    onChange={(e) => setEvSource(e.target.value)}
                    placeholder={t("webIdeas.vonWemOptional")}
                    className="h-9 text-meta"
                  />
                  <Input
                    value={evValue}
                    onChange={(e) => setEvValue(e.target.value)}
                    placeholder={t("webIdeas.zahlBetragOptional")}
                    className="h-9 text-meta"
                  />
                  <Input
                    value={evLink}
                    onChange={(e) => setEvLink(e.target.value)}
                    placeholder={t("webIdeas.linkOptional")}
                    className="h-9 text-meta"
                  />
                </div>

                {(idea.assumptions.length > 0 ||
                  idea.experiments.length > 0) && (
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <select
                      aria-label={t("webIdeas.annahmeZuordnen")}
                      value={evAssumption}
                      onChange={(e) => setEvAssumption(e.target.value)}
                      className="well select-field h-9 rounded-control px-3 text-[12.5px] text-text outline-none"
                    >
                      <option value="">{t("webIdeas.ohneAnnahme")}</option>
                      {idea.assumptions.map((a) => (
                        <option key={a.id} value={a.id}>
                          {a.statement.slice(0, 60)}
                        </option>
                      ))}
                    </select>
                    <select
                      aria-label={t("webIdeas.experimentZuordnen")}
                      value={evExperiment}
                      onChange={(e) => setEvExperiment(e.target.value)}
                      className="well select-field h-9 rounded-control px-3 text-[12.5px] text-text outline-none"
                    >
                      <option value="">{t("webIdeas.ohneExperiment")}</option>
                      {idea.experiments.map((exp) => (
                        <option key={exp.id} value={exp.id}>
                          {exp.title}
                        </option>
                      ))}
                    </select>
                  </div>
                )}

                <div className="flex justify-end gap-2">
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => setShowEvidenceForm(false)}
                  >
                    {t("webIdeas.abbrechen")}
                  </Button>
                  <Button type="submit" variant="primary" size="sm">
                    {t("webIdeas.belegSpeichern")}
                  </Button>
                </div>
              </form>
            )}

            {idea.evidence.length === 0 ? (
              <p className="text-meta text-text-3">
                {t("webIdeas.nochKeineBelegeNur")}
              </p>
            ) : (
              <ul className="flex flex-col gap-2.5">
                {idea.evidence.map((ev) => {
                  const strong = ev.strength === "einsatz";
                  return (
                    <li
                      key={ev.id}
                      id={`evidence-${ev.id}`}
                      className={cx(
                        "relative flex flex-col gap-1.5 rounded-card p-3.5",
                        strong
                          ? "bg-fill-2 shadow-[inset_0_0_0_1px_rgb(98_230_180/0.3)]"
                          : "border border-dashed border-line-strong bg-fill-1/60",
                      )}
                    >
                      <div className="flex flex-wrap items-center gap-2">
                        <Chip
                          tone={strong ? "ok" : "draft"}
                          className="h-5 px-2 text-[11px]"
                        >
                          {t(evidenceStrengthLabel[ev.strength])}
                        </Chip>
                        <Chip
                          tone={
                            ev.verdict === "stuetzt"
                              ? "ok"
                              : ev.verdict === "widerspricht"
                                ? "danger"
                                : "default"
                          }
                          className="h-5 px-2 text-[11px]"
                        >
                          {t(evidenceVerdictLabel[ev.verdict])}
                        </Chip>
                        <span className="text-[12px] text-text-3">
                          {t(evidenceKindLabel[ev.kind])}
                        </span>
                        {ev.value && (
                          <span className="font-mono text-[12px] font-semibold text-text">
                            {ev.value}
                          </span>
                        )}
                        <span className="ml-auto flex items-center gap-2 text-[12px] text-text-3">
                          {ev.creatorKind === "agent" && (
                            <span className="inline-flex items-center gap-1 font-mono text-[11px]">
                              <IconSpark size={11} className="text-strom" />
                              {ev.creator}
                            </span>
                          )}
                          <span>
                            {formatShortDate(ev.occurredOn, language)}
                          </span>
                          <button
                            type="button"
                            aria-label={t("webIdeas.belegEntfernen")}
                            onClick={() =>
                              void run(
                                "evidence.remove",
                                { id: ev.id },
                                t("webIdeas.evidenceRemoved"),
                                true,
                              )
                            }
                            className="rounded-full p-1 hover-fine:bg-fill-2 hover-fine:text-text"
                          >
                            <IconTrash size={12} />
                          </button>
                        </span>
                      </div>
                      <p
                        className={cx(
                          "text-body",
                          strong ? "text-text" : "text-text-2",
                        )}
                      >
                        {ev.text}
                      </p>
                      {(ev.sourceLabel ||
                        ev.link ||
                        ev.assumptionStatement) && (
                        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px] text-text-3">
                          {ev.sourceLabel && (
                            <span>
                              {t("webIdeas.quelle")} {ev.sourceLabel}
                            </span>
                          )}
                          {ev.assumptionStatement && (
                            <span className="truncate">
                              {t("webIdeas.annahme")} {ev.assumptionStatement}
                            </span>
                          )}
                          {ev.link && (
                            <a
                              href={ev.link}
                              target="_blank"
                              rel="noreferrer"
                              className="text-strom hover-fine:underline"
                            >
                              {t("webIdeas.linkOeffnen")}
                            </a>
                          )}
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
          </FoldCard>

          {/* Notes + Comments & Suggestions */}
          <FoldCard title={t("webIdeas.notizenDiskussion")}>
            <Textarea
              value={notesMd}
              onChange={(e) => setNotesMd(e.target.value)}
              onBlur={saveNotes}
              placeholder={t("webIdeas.markdownNotizenLinksOffene")}
              className="mb-5 min-h-[78px] text-meta"
            />

            {idea.comments.length > 0 && (
              <ul className="mb-4 flex flex-col gap-2.5">
                {idea.comments.map((c) => {
                  const author = c.author
                    ? actors.byHandle.get(c.author)
                    : null;
                  const isSuggestion = c.kind === "suggestion" && !c.resolvedAt;
                  return (
                    <li
                      key={c.id}
                      className={cx(
                        "rounded-card p-3 text-meta",
                        c.authorKind === "agent"
                          ? "bg-fill-1 shadow-[inset_0_0_0_1px_rgb(111_157_255/0.25)]"
                          : "bg-fill-1",
                      )}
                    >
                      <div className="mb-1 flex items-center gap-2">
                        {author && (
                          <Avatar
                            actor={author}
                            size="xs"
                            me={author.handle === me.handle}
                          />
                        )}
                        <span
                          className={
                            c.authorKind === "agent"
                              ? "font-mono text-[12.5px] text-text"
                              : "font-semibold text-text"
                          }
                        >
                          {author?.kind === "human" ? author.name : c.author}
                        </span>
                        {isSuggestion && (
                          <Chip tone="draft" className="h-5 px-2 text-[11px]">
                            {t("webIdeas.vorschlag")}
                          </Chip>
                        )}
                        <span className="ml-auto text-[11.5px] text-text-3">
                          {formatShortDate(c.createdAt, language)}
                        </span>
                      </div>
                      <p className="whitespace-pre-line text-text-2">
                        {c.body}
                      </p>
                      {isSuggestion && (
                        <div className="mt-2.5 flex items-center gap-2">
                          <Button
                            size="sm"
                            variant="primary"
                            onClick={() =>
                              void run(
                                "idea.suggestion.apply",
                                { id: c.id },
                                t("webIdeas.proposalAccepted"),
                                true,
                              )
                            }
                          >
                            {t("webIdeas.uebernehmen")}
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            onClick={() =>
                              void run(
                                "idea.suggestion.dismiss",
                                { id: c.id },
                                t("webIdeas.proposalDismissed"),
                              )
                            }
                          >
                            {t("webIdeas.verwerfen2")}
                          </Button>
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}

            <form onSubmit={addComment} className="flex gap-2">
              <Input
                value={commentText}
                onChange={(e) => setCommentText(e.target.value)}
                placeholder={t("webIdeas.kommentarSchreiben")}
                className="h-10 flex-1 text-meta"
              />
              <Button
                type="submit"
                variant="secondary"
                size="sm"
                className="h-10"
                disabled={!commentText.trim()}
              >
                {t("webIdeas.senden")}
              </Button>
            </form>
          </FoldCard>
        </div>

        {/* Right sidebar: Ratings (Wert/Aufwand/Sicherheit + Evidence check), Linked tasks, Quick actions */}

        {/* The verdict in words; the scorecard folded under it */}
        <section className="glass-tile order-1 flex flex-col gap-1 rounded-[20px] p-4 sm:p-5 lg:col-start-2 lg:row-start-1">
          <h2 className="text-title font-semibold text-text">
            {t("webIdeas.urteil")}
          </h2>
          <div
            className={cx(
              "mt-1 rounded-card p-3 text-meta",
              highConfidenceWithoutProof
                ? "bg-bernstein/12 text-bernstein shadow-[inset_0_0_0_1px_rgb(255_196_90/0.35)]"
                : "bg-fill-1 text-text-2",
            )}
          >
            <p className="font-medium text-text">
              {verdict(idea.evidenceSummary, language).headline}
            </p>
            <p className="mt-0.5">
              {verdict(idea.evidenceSummary, language).detail}
            </p>
            {highConfidenceWithoutProof && (
              <p className="mt-1 text-bernstein">
                {t("webIdeas.hoheGefuehlteSicherheitAber")}
              </p>
            )}
          </div>
          <Fold
            className="mt-2"
            summary={
              <>
                {t("webIdeas.bewerten")}
                <span className="text-text-3">
                  {idea.ratings.count}{" "}
                  {idea.ratings.count === 1
                    ? t("webIdeas.stimme")
                    : t("webIdeas.stimmen")}
                </span>
              </>
            }
          >
            <div className="flex flex-col gap-3.5 pt-1">
              {(
                [
                  ["wert", t("webIdeas.wert"), idea.ratings.averages.wert],
                  [
                    "aufwand",
                    t("webIdeas.aufwand"),
                    idea.ratings.averages.aufwand,
                  ],
                  [
                    "sicherheit",
                    t("webIdeas.confidence"),
                    idea.ratings.averages.sicherheit,
                  ],
                ] as const
              ).map(([key, label, avg]) => {
                const mine = idea.ratings.myRating?.[key] ?? null;
                return (
                  <div key={key} className="flex flex-col gap-1.5">
                    <div className="flex items-baseline justify-between text-meta">
                      <span className="font-medium text-text">{label}</span>
                      <span className="tabular font-mono text-[12.5px] text-text-2">
                        {avg !== null ? `Ø ${avg}` : "–"}
                      </span>
                    </div>
                    <div className="grid grid-cols-5 gap-1.5">
                      {[1, 2, 3, 4, 5].map((n) => (
                        <button
                          key={n}
                          type="button"
                          aria-pressed={mine === n}
                          onClick={() => setRating(key, n)}
                          className={cx(
                            "press h-8 rounded-[10px] font-mono text-[13px] font-semibold transition-colors pointer-coarse:h-11",
                            mine === n
                              ? "bg-strom/25 text-text shadow-[inset_0_0_0_1px_rgb(111_157_255/0.6)]"
                              : "bg-fill-1 text-text-2 hover-fine:bg-fill-2 hover-fine:text-text",
                          )}
                        >
                          {n}
                        </button>
                      ))}
                    </div>
                  </div>
                );
              })}
            </div>
          </Fold>
        </section>

        {/* Linked tasks + promote to task */}
        <section
          id="ideen-aufgaben"
          className="glass-tile order-3 flex flex-col gap-3 rounded-[20px] p-4 sm:p-5 lg:col-start-2 lg:row-start-2"
        >
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-title font-semibold text-text">
              {t("webIdeas.aufgaben2", { length: idea.tasks.length })}
            </h2>
            <Button
              variant="secondary"
              size="sm"
              onClick={() =>
                void run(
                  "idea.promote",
                  { id: idea.num, to: "task" },
                  t("webIdeas.taskCreated", { idea: ideaId(idea.num) }),
                )
              }
            >
              {t("webIdeas.aufgabeDarausMachen")}
            </Button>
          </div>
          {idea.tasks.length === 0 ? (
            <p className="text-meta text-text-3">
              {t("webIdeas.nochKeineAufgabenVerknuepft")}
            </p>
          ) : (
            <ul className="flex flex-col gap-1.5">
              {idea.tasks.map((task) => (
                <li key={task.id}>
                  <button
                    type="button"
                    onClick={() => openTask(task.num)}
                    className="flex w-full items-center gap-2.5 rounded-[10px] px-2.5 py-2 text-left text-meta text-text transition-colors hover-fine:bg-fill-2"
                  >
                    <StateRing
                      size={16}
                      state={ringState({
                        status: task.status,
                        blocker: null,
                        assigneeKind: task.assigneeKind,
                      })}
                    />
                    <span className="min-w-0 flex-1 truncate">
                      {task.title}
                    </span>
                    <span className="shrink-0 font-mono text-[11.5px] text-text-3">
                      {taskId(task.num)} · {t(statusKey[task.status])}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </section>

        {/* Source quote if extracted from transcript */}
        {idea.sourceQuote && (
          <section className="glass-tile order-4 rounded-[18px] p-4 text-meta lg:col-start-2">
            <p className="mb-1 text-eyebrow font-medium text-text-3">
              {t("webIdeas.ausEinemTranskript")}
            </p>
            <blockquote className="border-l-2 border-line-strong pl-3 italic text-text-2">
              {t("webIdeas.sourceQuote", { quote: idea.sourceQuote })}
            </blockquote>
          </section>
        )}
      </div>

      {/* Dialogs */}
      {decisionOpen && (
        <DecisionDialog
          open={Boolean(decisionOpen)}
          onOpenChange={(open) => {
            if (!open) setDecisionOpen(null);
          }}
          idea={idea}
          initialDecision={decisionOpen}
        />
      )}
      <StartExperimentDialog
        open={startExpOpen.open}
        onOpenChange={(open) => setStartExpOpen((prev) => ({ ...prev, open }))}
        idea={idea}
        initialPlaybookSlug={startExpOpen.playbook}
      />
      {concludingExp && (
        <ConcludeExperimentDialog
          open={Boolean(concludingExp)}
          onOpenChange={(open) => {
            if (!open) setConcludingExp(null);
          }}
          experiment={concludingExp}
        />
      )}
    </PageColumn>
  );
}
