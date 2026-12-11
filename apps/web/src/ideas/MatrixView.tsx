import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useT } from "../i18n";
import { Button } from "../ui/Button";
import { Chip } from "../ui/Chip";
import { EmptyState } from "../ui/EmptyState";
import { type IdeaListItem, ideaId, stageLabel } from "./model";
import { useIdeaMutations } from "./queries";
import { type MatrixPoint, ScatterMatrix } from "./ScatterMatrix";

function sicherheitTone(sicherheit: number | null): MatrixPoint["tone"] {
  if (sicherheit == null) return "neutral";
  if (sicherheit >= 4) return "minze";
  if (sicherheit >= 3) return "strom";
  return "bernstein";
}

export function MatrixView({
  ideas,
  onNewIdea,
}: {
  ideas: IdeaListItem[];
  onNewIdea: () => void;
}) {
  const t = useT();
  const navigate = useNavigate();
  const { run } = useIdeaMutations();
  const [includeDecided, setIncludeDecided] = useState(false);

  const active = ideas.filter(
    (i) =>
      includeDecided ||
      i.stage === "funke" ||
      i.stage === "auswahl" ||
      i.stage === "validierung",
  );
  const rated = active.filter(
    (i) => i.avgWert !== null && i.avgAufwand !== null,
  );
  const unrated = active.filter(
    (i) => i.avgWert === null || i.avgAufwand === null,
  );

  if (ideas.length === 0) {
    return (
      <EmptyState
        action={
          <Button variant="primary" onClick={onNewIdea}>
            {t("webIdeas.ersteIdeeFesthalten")}
          </Button>
        }
      >
        {t("webIdeas.hierLandenBewerteteIdeen")}
      </EmptyState>
    );
  }

  const points: MatrixPoint[] = rated.map((item) => ({
    id: String(item.num),
    badge: ideaId(item.num),
    label: item.title,
    sublabel: t("webIdeas.wertAufwandSicherheitEinsatz", {
      avgWert: item.avgWert ?? "",
      avgAufwand: item.avgAufwand ?? "",
      value: item.avgSicherheit ?? "–",
      einsatz: item.evidence.einsatz,
    }),
    x: item.avgAufwand as number,
    y: item.avgWert as number,
    tone: sicherheitTone(item.avgSicherheit),
    strong: item.evidence.einsatz > 0,
  }));

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-meta text-text-2">
          {t("webIdeas.zieheEineIdeeAuf")}
        </p>
        <label className="flex cursor-pointer items-center gap-2 text-meta text-text-2">
          <input
            type="checkbox"
            checked={includeDecided}
            onChange={(e) => setIncludeDecided(e.target.checked)}
            className="size-4 accent-strom"
          />
          {t("webIdeas.entschiedeneEinblenden")}
        </label>
      </div>

      <ScatterMatrix
        points={points}
        xAxis={{
          label: t("webIdeas.aufwand"),
          low: t("webIdeas.matrixLow"),
          high: t("webIdeas.bigSize"),
        }}
        yAxis={{
          label: t("webIdeas.wert"),
          low: t("webIdeas.matrixLow"),
          high: t("webIdeas.matrixHighValue"),
        }}
        quadrants={{
          topLeft: t("webIdeas.quickWins"),
          topRight: t("webIdeas.bigBets"),
          bottomLeft: t("webIdeas.smallExtras"),
          bottomRight: t("webIdeas.avoid"),
          highlight: "topLeft",
        }}
        onMove={(id, aufwand, wert) => {
          const item = rated.find((i) => String(i.num) === id);
          if (!item) return;
          const sicherheit =
            item.myRating?.sicherheit ?? Math.round(item.avgSicherheit ?? 3);
          void run(
            "idea.rate",
            { id: item.num, wert, aufwand, sicherheit },
            t("webIdeas.matrixRated", {
              idea: ideaId(item.num),
              value: wert,
              effort: aufwand,
            }),
          );
        }}
        onSelect={(id) => {
          void navigate({ to: "/ideen/$ref", params: { ref: `I-${id}` } });
        }}
        legend={
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-[12.5px] text-text-3">
            <span className="flex items-center gap-1.5">
              <span className="size-2.5 rounded-full bg-minze" />
              {t("webIdeas.sicherheitHoch45")}
            </span>
            <span className="flex items-center gap-1.5">
              <span className="size-2.5 rounded-full bg-strom" />
              {t("webIdeas.sicherheitMittel3")}
            </span>
            <span className="flex items-center gap-1.5">
              <span className="size-2.5 rounded-full bg-bernstein" />
              {t("webIdeas.sicherheitNiedrig12")}
            </span>
            <span className="flex items-center gap-1.5">
              <span className="size-2.5 rounded-full bg-fill-3 ring-2 ring-white/30" />
              {t("webIdeas.mitEinsatzBeleg")}
            </span>
          </div>
        }
      />

      {unrated.length > 0 && (
        <section className="glass-tile rounded-[18px] p-4">
          <h3 className="mb-2.5 text-meta font-semibold text-text">
            {t("webIdeas.nochNichtBewertet", { length: unrated.length })}
          </h3>
          <div className="flex flex-wrap gap-2">
            {unrated.map((item) => (
              <div
                key={item.id}
                className="flex items-center gap-2 rounded-full bg-fill-1 py-1 pr-1.5 pl-3 text-meta shadow-[inset_0_0_0_1px_var(--color-line)]"
              >
                <Link
                  to="/ideen/$ref"
                  params={{ ref: ideaId(item.num) }}
                  className="flex items-center gap-1.5 text-text hover-fine:underline"
                >
                  <span className="font-mono text-[12px] text-text-3">
                    {ideaId(item.num)}
                  </span>
                  <span className="max-w-[200px] truncate">{item.title}</span>
                </Link>
                <Chip className="h-5 px-2 text-[11px]">
                  {t(stageLabel[item.stage])}
                </Chip>
                <Button
                  size="sm"
                  variant="ghost"
                  className="h-6 px-2 text-[12px]"
                  onClick={() =>
                    void run(
                      "idea.rate",
                      { id: item.num, wert: 3, aufwand: 3, sicherheit: 2 },
                      t("webIdeas.placedOnMatrix", { idea: ideaId(item.num) }),
                    )
                  }
                >
                  {t("webIdeas.platzieren")}
                </Button>
              </div>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
