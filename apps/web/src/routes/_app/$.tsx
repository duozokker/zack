import { createFileRoute } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { NotFoundPage } from "../../shell/NotFound";

/** Any address the app does not know, inside the shell. */
export const Route = createFileRoute("/_app/$")({
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webRoutes.notFoundPageTitle"),
      },
    ],
  }),
  component: NotFoundPage,
});
