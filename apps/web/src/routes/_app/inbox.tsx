import { useQuery } from "@tanstack/react-query";
import { createFileRoute } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useT } from "../../i18n";
import { Stack } from "../../inbox/Stack";
import { opQuery } from "../../lib/api";
import { shellQueries, useInboxCount } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";

export const Route = createFileRoute("/_app/inbox")({
  validateSearch: (search: Record<string, unknown>): { r?: string } =>
    typeof search.r === "string" && /^[a-f0-9-]{36}$/i.test(search.r)
      ? { r: search.r }
      : {},
  // Every card renders complete on the first paint: what the rows only point
  // at (the agents' requests) is fetched with them, not after.
  loader: async ({ context: { queryClient } }) => {
    const items = await queryClient.query(shellQueries.inbox);
    if (items.some((item) => item.requestId))
      await queryClient
        .query(opQuery("request.list", { open: true, limit: 50 }))
        .catch(() => null);
  },
  head: ({ match }) => ({
    meta: [{ title: translate(match.context.language, "webInbox.pageTitle") }],
  }),
  component: Inbox,
});

function Inbox() {
  const { r } = Route.useSearch();
  const items = useQuery(shellQueries.inbox).data ?? [];
  const count = useInboxCount();
  const t = useT();
  return (
    <PageColumn className="flex min-h-full flex-col overflow-x-clip pb-10">
      <PageHeader
        title={t("inbox.title")}
        meta={count > 0 ? t("inbox.waiting", { count }) : t("inbox.none")}
      />
      <div className="mx-auto flex w-full max-w-[560px] flex-1 flex-col">
        {/* One Stack for the visit: a new link changes its card, not the session. */}
        <Stack items={items} focus={r} />
      </div>
    </PageColumn>
  );
}
