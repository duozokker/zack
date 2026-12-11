import { createFileRoute } from "@tanstack/react-router";
import { t } from "@zack/i18n";
import { KeysPage } from "../../keys/KeysPage";
import { overviewQuery } from "../../keys/model";

export const Route = createFileRoute("/_app/schluessel")({
  // Names and access only; a value reaches the browser through the reveal alone.
  loader: ({ context: { queryClient } }) =>
    queryClient.query(overviewQuery).catch(() => null),
  head: ({ match }) => ({
    meta: [{ title: t(match.context.language, "webKeys.schluesselZack") }],
  }),
  component: KeysPage,
});
