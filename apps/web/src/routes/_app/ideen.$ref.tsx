import { createFileRoute, Link } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useT } from "../../i18n";
import { IdeaPage } from "../../ideas/IdeaPage";
import { ideaId } from "../../ideas/model";
import { openQuickIdea } from "../../ideas/QuickIdeaDialog";
import {
  ideaDetailQuery,
  playbooksListQuery,
  useIdea,
} from "../../ideas/queries";
import { useShortcut } from "../../keyboard/registry";
import { PageColumn } from "../../shell/PageHeader";
import { EmptyState } from "../../ui/EmptyState";

export const Route = createFileRoute("/_app/ideen/$ref")({
  loader: async ({ context: { queryClient }, params }) => {
    const [idea] = await Promise.all([
      queryClient.query(ideaDetailQuery(params.ref)).catch(() => null),
      queryClient.query(playbooksListQuery({})),
    ]);
    return { title: idea ? `${ideaId(idea.num)} · ${idea.title}` : null };
  },
  head: ({ loaderData, match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webIdeas.zack", {
          value:
            loaderData?.title ??
            translate(match.context.language, "webIdeas.idee"),
        }),
      },
    ],
  }),
  component: IdeaDetailRoute,
});

function IdeaDetailRoute() {
  const t = useT();
  const { ref } = Route.useParams();
  const { data: idea, isLoading } = useIdea(ref);

  useShortcut("idea.new", openQuickIdea);

  if (isLoading && !idea) {
    return (
      <PageColumn>
        <p className="pt-12 text-meta text-text-3">{t("webIdeas.ladeIdee")}</p>
      </PageColumn>
    );
  }

  if (!idea) {
    return (
      <PageColumn>
        <EmptyState
          action={
            <Link
              to="/ideen"
              className="text-meta text-text-2 underline-offset-4 hover-fine:underline"
            >
              {t("webIdeas.zurueckZuIdeen")}
            </Link>
          }
        >
          {t("webIdeas.dieseIdeeGibtEs")}
        </EmptyState>
      </PageColumn>
    );
  }

  return <IdeaPage idea={idea} />;
}
