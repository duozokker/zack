import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useRef } from "react";
import { useT } from "../../i18n";
import { ArchiveView } from "../../ideas/ArchiveView";
import { ExperimentsView } from "../../ideas/ExperimentsView";
import { MatrixView } from "../../ideas/MatrixView";
import {
  type IdeaView,
  ideasForView,
  ideaViewLabel,
  ideaViews,
} from "../../ideas/model";
import { PipelineView } from "../../ideas/PipelineView";
import { PlaybooksView } from "../../ideas/PlaybooksView";
import { openQuickIdea } from "../../ideas/QuickIdeaDialog";
import {
  experimentsListQuery,
  ideasListQuery,
  playbooksListQuery,
  useExperiments,
  useIdeas,
  usePlaybooks,
} from "../../ideas/queries";
import { WandView } from "../../ideas/WandView";
import { useShortcut } from "../../keyboard/registry";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { areaViews } from "../../shell/views";
import { ViewSwitcher } from "../../ui/ViewSwitcher";

const viewHints = {
  wand: "webIdeas.viewHintWand",
  pipeline: "webIdeas.viewHintPipeline",
  matrix: "webIdeas.viewHintMatrix",
  experimente: "webIdeas.viewHintExperimente",
  archiv: "webIdeas.viewHintArchiv",
  vorlagen: "webIdeas.viewHintVorlagen",
} as const;

type IdeenSearch = { ansicht?: IdeaView };

export const Route = createFileRoute("/_app/ideen/")({
  validateSearch: (search: Record<string, unknown>): IdeenSearch => ({
    ansicht: ideaViews.find((v) => v === search.ansicht),
  }),
  loader: async ({ context: { queryClient } }) => {
    await Promise.all([
      queryClient.query(ideasListQuery({ limit: 200 })),
      queryClient.query(ideasListQuery({ archived: true, limit: 200 })),
      queryClient.query(experimentsListQuery({ limit: 100 })),
      queryClient.query(playbooksListQuery({})),
    ]);
  },
  head: ({ match }) => ({
    meta: [{ title: translate(match.context.language, "webIdeas.ideenZack") }],
  }),
  component: IdeenPage,
});

function IdeenPage() {
  const t = useT();
  const { ansicht = "wand" } = Route.useSearch();
  const navigate = useNavigate({ from: Route.fullPath });
  const captureRef = useRef<HTMLInputElement>(null);

  const { data: ideas = [] } = useIdeas({ limit: 200 });
  const { data: allIdeas = ideas } = useIdeas({ archived: true, limit: 200 });
  const { data: experiments = [] } = useExperiments({ limit: 100 });
  const { data: playbooks = [] } = usePlaybooks({});

  const activeCount = ideas.filter(
    (i) =>
      i.stage === "funke" || i.stage === "auswahl" || i.stage === "validierung",
  ).length;
  const runningExpCount = experiments.filter(
    (e) => e.state === "laeuft",
  ).length;

  const setView = (next: IdeaView) =>
    void navigate({
      search: () => (next === "wand" ? {} : { ansicht: next }),
      replace: true,
      resetScroll: false,
    });

  useShortcut("idea.new", () => {
    if (ansicht === "wand" && captureRef.current) {
      captureRef.current.focus();
      captureRef.current.scrollIntoView({
        block: "center",
        behavior: "smooth",
      });
    } else {
      openQuickIdea();
    }
  });

  return (
    <PageColumn wide>
      <PageHeader
        title={t("nav.ideas")}
        meta={
          <span className="tabular">
            {t("webIdeas.aktiv", { activeCount })} {runningExpCount}{" "}
            {runningExpCount === 1
              ? t("webIdeas.laufendesExperiment")
              : t("webIdeas.laufendeExperimente")}{" "}
            {t("webIdeas.gesamt", { length: ideas.length })}
          </span>
        }
        tabs={
          <ViewSwitcher
            views={areaViews.ideen}
            moreLabel={t("webIdeas.moreViews")}
            label={t("webIdeas.ansicht")}
            describe={(view) => ({
              // The page is called Ideen; its first view is the wall of them.
              label: view === "wand" ? t("nav.ideas") : t(ideaViewLabel[view]),
              hint: t(viewHints[view]),
            })}
            value={ansicht}
            onChange={setView}
          />
        }
      />

      {ansicht === "wand" && (
        <WandView ideas={ideas} allIdeas={allIdeas} captureRef={captureRef} />
      )}
      {ansicht === "pipeline" && (
        <PipelineView ideas={ideas} onNewIdea={openQuickIdea} />
      )}
      {ansicht === "matrix" && (
        <MatrixView ideas={ideas} onNewIdea={openQuickIdea} />
      )}
      {ansicht === "experimente" && (
        <ExperimentsView
          experiments={experiments}
          onGoWand={() => setView("wand")}
        />
      )}
      {ansicht === "archiv" && (
        <ArchiveView
          ideas={ideasForView("archiv", ideas, allIdeas)}
          onNewIdea={openQuickIdea}
        />
      )}
      {ansicht === "vorlagen" && <PlaybooksView playbooks={playbooks} />}
    </PageColumn>
  );
}
