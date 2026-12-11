import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useT } from "../i18n";
import { playSound } from "../settings/sound";
import { useProjects } from "../shell/data";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { FieldMessage, Input, Textarea } from "../ui/Input";
import {
  type DecisionReason,
  decisionReasonLabel,
  decisionReasons,
  type IdeaDecision,
  ideaId,
} from "./model";
import { useIdeaMutations } from "./queries";

export function DecisionDialog({
  open,
  onOpenChange,
  idea,
  initialDecision = "geparkt",
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  idea: {
    num: number;
    title: string;
    project?: { slug: string; name: string } | string | null;
  };
  initialDecision?: IdeaDecision;
}) {
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={`${ideaId(idea.num)} entscheiden`}
      description={idea.title}
      className="sm:w-[min(560px,calc(100vw-32px))]"
    >
      {open && (
        <DecisionForm
          idea={idea}
          initialDecision={initialDecision}
          close={() => onOpenChange(false)}
        />
      )}
    </Dialog>
  );
}

function DecisionForm({
  idea,
  initialDecision,
  close,
}: {
  idea: {
    num: number;
    title: string;
    project?: { slug: string; name: string } | string | null;
  };
  initialDecision: IdeaDecision;
  close: () => void;
}) {
  const t = useT();
  const [decision, setDecision] = useState<IdeaDecision>(initialDecision);
  const [reason, setReason] = useState<DecisionReason>(
    initialDecision === "bauen" ? "anderes" : "kein_akutes_problem",
  );
  const [failedAssumption, setFailedAssumption] = useState("");
  const [learning, setLearning] = useState("");
  const [revisitTrigger, setRevisitTrigger] = useState("");
  const [revisitOn, setRevisitOn] = useState("");
  const [createProject, setCreateProject] = useState(true);
  const [existingProject, setExistingProject] = useState("");
  const [projectName, setProjectName] = useState(idea.title);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const projects = useProjects();
  const { run } = useIdeaMutations();
  const navigate = useNavigate();

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      if (decision === "bauen") {
        if (createProject) {
          const promoted = await run(
            "idea.promote",
            {
              id: idea.num,
              to: "project",
              reason,
              learning: learning.trim() || undefined,
              ...(existingProject
                ? { project: existingProject }
                : { name: projectName.trim() || idea.title, tier: "produkt" }),
            },
            t("webIdeas.projectStarted", { idea: ideaId(idea.num) }),
          );
          close();
          if (promoted.to === "project") {
            void navigate({
              to: "/projekte/$slug",
              params: { slug: promoted.project.slug },
            });
          }
          return;
        }
        await run(
          "idea.decide",
          {
            id: idea.num,
            decision: "bauen",
            reason,
            learning: learning.trim() || undefined,
          },
          t("webIdeas.movedToBuild", { idea: ideaId(idea.num) }),
          true,
        );
        close();
        return;
      }
      await run(
        "idea.decide",
        {
          id: idea.num,
          decision,
          reason,
          failedAssumption: failedAssumption.trim() || undefined,
          learning: learning.trim() || undefined,
          revisitTrigger:
            decision === "geparkt"
              ? revisitTrigger.trim() || undefined
              : undefined,
          revisitOn:
            decision === "geparkt" && revisitOn ? revisitOn : undefined,
        },
        t(
          decision === "geparkt"
            ? "webIdeas.ideaParked"
            : "webIdeas.ideaDiscarded",
          { idea: ideaId(idea.num) },
        ),
        true,
      );
      close();
    } catch {
      // `run` has already said why in a toast.
      playSound("error");
    } finally {
      setBusy(false);
    }
  }

  return (
    <form
      onSubmit={submit}
      className="scroll-fade flex max-h-[78dvh] flex-col gap-4 overflow-y-auto px-6 pt-4 pb-6"
    >
      <div className="segmented w-fit">
        {(
          [
            ["bauen", t("webIdeas.build")],
            ["geparkt", t("webIdeas.park")],
            ["verworfen", t("webIdeas.verwerfen2")],
          ] as const
        ).map(([value, label]) => (
          <button
            key={value}
            type="button"
            aria-pressed={decision === value}
            onClick={() => {
              setDecision(value);
              if (value === "bauen") setReason("anderes");
              setError(null);
            }}
            className="segment"
          >
            {label}
          </button>
        ))}
      </div>

      {decision === "bauen" ? (
        <div className="flex flex-col gap-3">
          <label className="flex cursor-pointer items-center gap-2.5 text-body text-text">
            <input
              type="checkbox"
              checked={createProject}
              onChange={(e) => setCreateProject(e.target.checked)}
              className="size-4 accent-strom"
            />
            {t("webIdeas.direktEinProjektAnlegen")}
          </label>
          {createProject && (
            <div className="glass-tile flex flex-col gap-3 rounded-card p-3.5">
              <label className="flex flex-col gap-1.5">
                <span className="text-eyebrow font-medium text-text-3">
                  {t("webIdeas.bestehendesProjektVerknuepfenOptional")}
                </span>
                <select
                  value={existingProject}
                  onChange={(e) => setExistingProject(e.target.value)}
                  className="well select-field h-10 w-full rounded-control px-3 text-meta text-text outline-none"
                >
                  <option value="">
                    {t("webIdeas.neuesProduktProjektAnlegen")}
                  </option>
                  {projects.list.map((p) => (
                    <option key={p.id} value={p.slug}>
                      {p.name}
                    </option>
                  ))}
                </select>
              </label>
              {!existingProject && (
                <div className="flex flex-col gap-1.5">
                  <label
                    htmlFor="decision-project-name"
                    className="text-eyebrow font-medium text-text-3"
                  >
                    {t("webIdeas.projektname")}
                  </label>
                  <Input
                    id="decision-project-name"
                    value={projectName}
                    onChange={(e) => setProjectName(e.target.value)}
                    placeholder={t("webIdeas.nameDesProjekts")}
                  />
                </div>
              )}
            </div>
          )}
          <label className="flex flex-col gap-1.5">
            <span className="text-eyebrow font-medium text-text-3">
              {t("webIdeas.grund")}
            </span>
            <select
              value={reason}
              onChange={(e) => setReason(e.target.value as DecisionReason)}
              className="well select-field h-10 w-full rounded-control px-3 text-meta text-text outline-none"
            >
              {decisionReasons.map((r) => (
                <option key={r} value={r}>
                  {t(decisionReasonLabel[r])}
                </option>
              ))}
            </select>
          </label>
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor="decision-build-note"
              className="text-eyebrow font-medium text-text-3"
            >
              {t("webIdeas.notizZurEntscheidungOptional")}
            </label>
            <Textarea
              id="decision-build-note"
              value={learning}
              onChange={(e) => setLearning(e.target.value)}
              placeholder={t("webIdeas.welcheBelegeHabenDen")}
              className="min-h-[60px]"
            />
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-3.5">
          <p className="text-meta text-text-2">
            {t("webIdeas.dasEntscheidungsprotokollBewahrtEuer")}
          </p>
          <label className="flex flex-col gap-1.5">
            <span className="text-eyebrow font-medium text-text-3">
              {t("webIdeas.grund")}
            </span>
            <select
              value={reason}
              onChange={(e) => setReason(e.target.value as DecisionReason)}
              className="well select-field h-11 w-full rounded-card px-3.5 text-body text-text outline-none"
            >
              {decisionReasons.map((r) => (
                <option key={r} value={r}>
                  {t(decisionReasonLabel[r])}
                </option>
              ))}
            </select>
          </label>
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor="decision-failed"
              className="text-eyebrow font-medium text-text-3"
            >
              {t("webIdeas.welcheAnnahmeIstGescheitert")}
            </label>
            <Textarea
              id="decision-failed"
              value={failedAssumption}
              onChange={(e) => setFailedAssumption(e.target.value)}
              placeholder={t("webIdeas.zB0Von")}
              className="min-h-[60px]"
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor="decision-learning"
              className="text-eyebrow font-medium text-text-3"
            >
              {t("webIdeas.wasHabenWirGelernt")}
            </label>
            <Textarea
              id="decision-learning"
              value={learning}
              onChange={(e) => setLearning(e.target.value)}
              placeholder={t("webIdeas.kurzUndEhrlichIn")}
              className="min-h-[64px]"
              aria-invalid={error ? "true" : undefined}
            />
          </div>
          {decision === "geparkt" && (
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_160px]">
              <div className="flex flex-col gap-1.5">
                <label
                  htmlFor="decision-revisit-trigger"
                  className="text-eyebrow font-medium text-text-3"
                >
                  {t("webIdeas.wiederAnsehenWennOptional")}
                </label>
                <Input
                  id="decision-revisit-trigger"
                  value={revisitTrigger}
                  onChange={(e) => setRevisitTrigger(e.target.value)}
                  placeholder={t("webIdeas.zBApiPublic")}
                />
              </div>
              <div className="flex flex-col gap-1.5">
                <label
                  htmlFor="decision-revisit-on"
                  className="text-eyebrow font-medium text-text-3"
                >
                  {t("webIdeas.wiedervorlageOptional")}
                </label>
                <Input
                  id="decision-revisit-on"
                  type="date"
                  value={revisitOn}
                  onChange={(e) => setRevisitOn(e.target.value)}
                />
              </div>
            </div>
          )}
        </div>
      )}

      <FieldMessage>{error}</FieldMessage>

      <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
        <Button variant="ghost" onClick={close}>
          {t("webIdeas.abbrechen")}
        </Button>
        <Button
          type="submit"
          variant={
            decision === "bauen"
              ? "primary"
              : decision === "verworfen"
                ? "danger"
                : "secondary"
          }
          disabled={busy}
        >
          {decision === "bauen"
            ? createProject
              ? t("webIdeas.bauenProjektStarten")
              : t("webIdeas.aufBauenSetzen")
            : decision === "geparkt"
              ? t("webIdeas.ideeParken")
              : t("webIdeas.ideeVerwerfen")}
        </Button>
      </div>
    </form>
  );
}
