import { createFileRoute } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { docsQuery } from "../../wiki/actions";
import { type MemoryView, memoryViews } from "../../wiki/MemoryViews";
import { WikiHome } from "../../wiki/WikiHome";
import { WikiLayout } from "../../wiki/WikiLayout";

export const Route = createFileRoute("/_app/wiki/")({
  validateSearch: (
    search: Record<string, unknown>,
  ): { neu?: true; ansicht?: MemoryView } => ({
    ...(search.neu === true ? { neu: true } : {}),
    ...(memoryViews.includes(search.ansicht as MemoryView)
      ? { ansicht: search.ansicht as MemoryView }
      : {}),
  }),
  loader: ({ context }) => context.queryClient.query(docsQuery),
  head: ({ match }) => ({
    meta: [{ title: translate(match.context.language, "webWiki.wikiZack") }],
  }),
  component: WikiIndex,
});

function WikiIndex() {
  const { neu, ansicht } = Route.useSearch();
  return (
    <WikiLayout>
      {(treeButton) => (
        <WikiHome
          requested={neu === true}
          treeButton={treeButton}
          view={ansicht}
        />
      )}
    </WikiLayout>
  );
}
