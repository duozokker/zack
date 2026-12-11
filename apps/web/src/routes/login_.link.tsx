import { createFileRoute } from "@tanstack/react-router";
import { createServerFn } from "@tanstack/react-start";
import { getRequest } from "@tanstack/react-start/server";
import { t as translate } from "@zack/i18n";
import { AccessPage } from "../access/AccessPage";
import { useT } from "../i18n";
import { linkSignIn, linkState, privatePage } from "../server/auth.server";
import { Button, ButtonLink } from "../ui/Button";

const readLink = createServerFn({ method: "POST" })
  .validator((token: unknown) => (typeof token === "string" ? token : ""))
  .handler(({ data: token }) => linkState(getRequest(), token));

type LinkSearch = { token?: string; next?: string };

/**
 * The sign-in link from the mail. Opening it only shows a page; the browser
 * that asked for the link gets a button, and that button's POST signs in
 * (see linkSignIn). A mail scanner, a preview, another device or a forwarded
 * mail uses nothing.
 */
export const Route = createFileRoute("/login_/link")({
  validateSearch: (search: Record<string, unknown>): LinkSearch => ({
    ...(typeof search.token === "string" ? { token: search.token } : {}),
    ...(typeof search.next === "string" ? { next: search.next } : {}),
  }),
  loaderDeps: ({ search }) => ({ token: search.token ?? "" }),
  loader: ({ deps }) => readLink({ data: deps.token }),
  server: {
    handlers: {
      GET: ({ next }) => {
        privatePage();
        return next();
      },
      POST: async ({ request }) =>
        (await linkSignIn(request)) ??
        // i18n-ignore: HTTP status text
        new Response("Method Not Allowed", { status: 405 }),
    },
  },
  head: ({ loaderData, match }) => {
    const lang = match.context.language;
    const title = loaderData?.bound
      ? translate(lang, "login.title")
      : translate(lang, "webAccess.linkTitle");
    return {
      meta: [
        { title: translate(lang, "webAccess.pageTitle", { title }) },
        // As the response header (tokenReferrer in auth.server): the browser
        // must still name this origin on the button's POST.
        { name: "referrer", content: "same-origin" },
        { name: "robots", content: "noindex" },
      ],
    };
  },
  component: LinkPage,
});

function LinkPage() {
  const t = useT();
  const { bound } = Route.useLoaderData();
  const { token = "", next = "/" } = Route.useSearch();
  if (!bound)
    return (
      <AccessPage title={t("webAccess.linkTitle")}>
        <p className="mt-1.5 mb-6 text-body text-text-2">
          {t("webAccess.linkBody")}
        </p>
        <ButtonLink
          href="/login"
          variant="primary"
          size="lg"
          className="w-full"
        >
          {t("webAccess.linkAction")}
        </ButtonLink>
      </AccessPage>
    );
  return (
    <AccessPage title={t("login.title")}>
      <p className="mt-1.5 mb-6 text-body text-text-2">
        {t("webAccess.linkConfirmBody")}
      </p>
      <form method="post" action="/login/link">
        <input type="hidden" name="token" value={token} />
        <input type="hidden" name="next" value={next} />
        <Button type="submit" variant="primary" size="lg" wide autoFocus>
          {t("login.submit")}
        </Button>
      </form>
    </AccessPage>
  );
}
