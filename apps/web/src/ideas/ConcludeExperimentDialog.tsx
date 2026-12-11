import { useState } from "react";
import { useT } from "../i18n";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Input, Textarea } from "../ui/Input";
import type { ExperimentOutcome } from "./model";
import { useIdeaMutations } from "./queries";

export function ConcludeExperimentDialog({
  open,
  onOpenChange,
  experiment,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  experiment: {
    id: string;
    title: string;
    hypothesis: string;
    threshold: string;
    initialThreshold?: string | null;
  };
}) {
  const t = useT();
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={t("webIdeas.experimentAuswerten")}
      description={experiment.title}
      className="sm:w-[min(540px,calc(100vw-32px))]"
    >
      {open && (
        <ConcludeForm
          experiment={experiment}
          close={() => onOpenChange(false)}
        />
      )}
    </Dialog>
  );
}

function ConcludeForm({
  experiment,
  close,
}: {
  experiment: {
    id: string;
    title: string;
    hypothesis: string;
    threshold: string;
    initialThreshold?: string | null;
  };
  close: () => void;
}) {
  const t = useT();
  const [result, setResult] = useState("");
  const [outcome, setOutcome] = useState<ExperimentOutcome>("bestanden");
  const [learning, setLearning] = useState("");
  const [busy, setBusy] = useState(false);
  const { run } = useIdeaMutations();

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!result.trim() || !learning.trim() || busy) return;
    setBusy(true);
    try {
      await run(
        "experiment.conclude",
        {
          id: experiment.id,
          result: result.trim(),
          outcome,
          learning: learning.trim(),
        },
        t("webIdeas.experimentAusgewertet"),
        true,
      );
      close();
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} className="flex flex-col gap-3.5 px-6 pt-4 pb-6">
      <div className="glass-tile rounded-card p-3 text-meta">
        <p className="text-text-2">{experiment.hypothesis}</p>
        <p className="mt-1.5 text-text">
          <span className="text-text-3">{t("webIdeas.schwelle")} </span>
          {experiment.threshold}
        </p>
        {experiment.initialThreshold &&
          experiment.initialThreshold !== experiment.threshold && (
            <p className="mt-1 text-[12px] text-bernstein">
              {t("webIdeas.urspruenglicheSchwelleBeimStart")}{" "}
              {experiment.initialThreshold}
            </p>
          )}
      </div>

      <div className="flex flex-col gap-1.5">
        <label
          htmlFor="conclude-result"
          className="text-eyebrow font-medium text-text-3"
        >
          {t("webIdeas.ergebnisZahlBeobachtung")}
        </label>
        <Input
          id="conclude-result"
          autoFocus
          value={result}
          onChange={(e) => setResult(e.target.value)}
          placeholder={t("webIdeas.zB64")}
          required
        />
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="text-eyebrow font-medium text-text-3">
          {t("webIdeas.urteil")}
        </span>
        <div className="segmented w-fit">
          {(
            [
              ["bestanden", t("webIdeas.passed")],
              ["durchgefallen", t("webIdeas.failed")],
              ["unklar", t("webIdeas.inconclusive")],
            ] as const
          ).map(([val, label]) => (
            <button
              key={val}
              type="button"
              aria-pressed={outcome === val}
              onClick={() => setOutcome(val)}
              className="segment"
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <label
          htmlFor="conclude-learning"
          className="text-eyebrow font-medium text-text-3"
        >
          {t("webIdeas.einSatzWasHaben")}
        </label>
        <Textarea
          id="conclude-learning"
          value={learning}
          onChange={(e) => setLearning(e.target.value)}
          placeholder={t("webIdeas.wasBedeutetDasErgebnis")}
          className="min-h-[64px]"
          required
        />
      </div>

      <div className="flex justify-end gap-2 pt-1">
        <Button variant="ghost" onClick={close}>
          {t("webIdeas.abbrechen")}
        </Button>
        <Button
          type="submit"
          variant="primary"
          disabled={!result.trim() || !learning.trim() || busy}
        >
          {t("webIdeas.auswertungSpeichern")}
        </Button>
      </div>
    </form>
  );
}
