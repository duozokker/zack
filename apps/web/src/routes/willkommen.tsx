import { createFileRoute } from "@tanstack/react-router";
import { createServerFn } from "@tanstack/react-start";
import { t as translate, translator } from "@zack/i18n";
import { AccessPage } from "../access/AccessPage";
import { useLanguage } from "../i18n";
import {
  invitationSignIn,
  privatePage,
  welcomeInvitation,
} from "../server/auth.server";
import { Button, ButtonLink } from "../ui/Button";

const readInvitation = createServerFn({ method: "POST" })
  .validator((token: unknown) => (typeof token === "string" ? token : ""))
  .handler(({ data: token }) => welcomeInvitation(token));

/**
 * The invitation mail's button opens this page. Reading it changes nothing,
 * so a mail scanner that fetches the link uses nothing; the button posts the
 * token back and that POST signs the person in, once.
 */
export const Route = createFileRoute("/willkommen")({
  validateSearch: (search: Record<string, unknown>): { token?: string } =>
    typeof search.token === "string" ? { token: search.token } : {},
  loaderDeps: ({ search }) => ({ token: search.token ?? "" }),
  loader: ({ deps }) => readInvitation({ data: deps.token }),
  server: {
    handlers: {
      GET: ({ next }) => {
        privatePage();
        return next();
      },
      POST: ({ request }) => invitationSignIn(request),
    },
  },
  head: ({ loaderData, match }) => {
    const lang = loaderData?.language ?? match.context.language;
    return {
      meta: [
        {
          title: translate(lang, "webAccess.pageTitle", {
            title: translate(lang, "webAccess.welcomeTitle"),
          }),
        },
        // As the response header (tokenReferrer in auth.server): the browser
        // must still name this origin on the button's POST.
        { name: "referrer", content: "same-origin" },
        { name: "robots", content: "noindex" },
      ],
    };
  },
  component: Welcome,
});

function Welcome() {
  const invitation = Route.useLoaderData();
  const { token } = Route.useSearch();
  const fallback = useLanguage();
  // Speaks the invitation's language so the mail and first page agree.
  const t = translator(invitation?.language ?? fallback);
  if (!invitation || invitation.expired) {
    const login = invitation
      ? `/login?email=${encodeURIComponent(invitation.email)}`
      : "/login";
    return (
      <AccessPage
        title={
          invitation
            ? t("webAccess.welcomeExpiredTitle")
            : t("webAccess.welcomeUsedTitle")
        }
      >
        <p className="mt-1.5 mb-6 text-body text-text-2">
          {invitation
            ? t("webAccess.welcomeExpiredBody")
            : t("webAccess.welcomeUsedBody")}
        </p>
        <ButtonLink href={login} variant="primary" size="lg" className="w-full">
          {t("webAccess.welcomeSignIn")}
        </ButtonLink>
      </AccessPage>
    );
  }
  return (
    <AccessPage title={t("webAccess.welcomeTitle")}>
      <p className="mt-1.5 mb-6 text-body text-text-2">
        {t("webAccess.welcomeBody", { inviter: invitation.inviter })}
      </p>
      <form method="post" action="/willkommen">
        <input type="hidden" name="token" value={token} />
        <Button type="submit" variant="primary" size="lg" wide>
          {t("webAccess.welcomeAction")}
        </Button>
      </form>
    </AccessPage>
  );
}
