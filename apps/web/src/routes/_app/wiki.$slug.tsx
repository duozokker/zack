import { createFileRoute, notFound } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useT } from "../../i18n";
import { ApiError } from "../../lib/api";
import { docQuery, docsQuery } from "../../wiki/actions";
import { DocPage } from "../../wiki/DocPage";
import { WikiLayout } from "../../wiki/WikiLayout";

export const Route = createFileRoute("/_app/wiki/$slug")({
  loader: async ({ context, params }) => {
    const { queryClient } = context;
    const [doc] = await Promise.all([
      queryClient.query(docQuery(params.slug)).catch((error) => {
        if (error instanceof ApiError && error.code === "not_found")
          throw notFound();
        throw error;
      }),
      queryClient.query(docsQuery),
    ]);
    return { title: doc.title };
  },
  head: ({ loaderData, match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webWiki.zack", {
          value:
            loaderData?.title ?? translate(match.context.language, "nav.wiki"),
        }),
      },
    ],
  }),
  notFoundComponent: WikiPageNotFound,
  component: WikiDocument,
});

function WikiPageNotFound() {
  const t = useT();
  return (
    <WikiLayout>
      {() => (
        <div className="mx-auto flex max-w-[680px] flex-col items-start gap-3 px-8 pt-24 text-body text-text-2">
          {t("webWiki.dieseSeiteGibtEs")}
          <a
            href="/wiki"
            className="press rounded-full bg-fill-2 px-4 py-2 text-meta font-medium text-text outline-none hover-fine:bg-fill-3 focus-visible:outline-solid"
          >
            {t("webWiki.zurWikiStartseite")}
          </a>
        </div>
      )}
    </WikiLayout>
  );
}

function WikiDocument() {
  const { slug } = Route.useParams();
  return (
    <WikiLayout current={slug}>
      {(treeButton) => <DocPage slug={slug} treeButton={treeButton} />}
    </WikiLayout>
  );
}
