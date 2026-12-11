import { createFileRoute, Link, useRouter } from "@tanstack/react-router";
import { createServerFn } from "@tanstack/react-start";
import { getRequest } from "@tanstack/react-start/server";
import { languageNames, languages, t as translate } from "@zack/i18n";
import { type FormEvent, useEffect, useState } from "react";
import { rememberLanguage, useLanguage, useT } from "../i18n";
import { authClient } from "../lib/auth-client";
import { loginErrorText } from "../lib/errors";
import { resumeSignIn } from "../server/auth.server";
import { Button } from "../ui/Button";
import { FieldMessage, Input } from "../ui/Input";
import { Wordmark } from "../ui/Wordmark";

/** Where an agent's request this address asked about continues, if any. */
const resume = createServerFn({ method: "POST" }).handler(() =>
  resumeSignIn(getRequest()),
);

/** The agent's request on this page, for the server to keep with the mail. */
function agentRequest(next: string | undefined) {
  const search = window.location.search;
  if (/[?&]sig=/.test(search) && /[?&]client_id=/.test(search))
    return `/verbinden?${search.slice(1)}`;
  return next;
}

type LoginSearch = {
  next?: string;
  email?: string;
  /** Why the person landed here from a link: shown above the form. */
  link?: "abgelaufen";
  einladung?: "abgelaufen" | "ungueltig";
};

export const Route = createFileRoute("/login")({
  // i18n-ignore: HTTP header names
  headers: () => ({ Vary: "Cookie, Accept-Language" }),
  validateSearch: (search: Record<string, unknown>): LoginSearch => ({
    ...(typeof search.next === "string" &&
    search.next.startsWith("/") &&
    !search.next.startsWith("//")
      ? { next: search.next }
      : {}),
    ...(typeof search.email === "string" ? { email: search.email } : {}),
    ...(search.link === "abgelaufen" ? { link: "abgelaufen" } : {}),
    ...(search.einladung === "abgelaufen" || search.einladung === "ungueltig"
      ? { einladung: search.einladung }
      : {}),
  }),
  head: ({ match }) => ({
    meta: [{ title: translate(match.context.language, "login.pageTitle") }],
  }),
  component: Login,
});

const notices = {
  link: "login.linkExpired",
  abgelaufen: "login.invitationExpired",
  ungueltig: "login.invitationUsed",
} as const;

function Login() {
  const t = useT();
  const language = useLanguage();
  const router = useRouter();
  const search = Route.useSearch();
  const { next } = search;
  const notice = search.einladung
    ? notices[search.einladung]
    : search.link && notices.link;
  const [connecting, setConnecting] = useState(false);
  useEffect(() => {
    setConnecting(
      !!next?.startsWith("/verbinden") ||
        /[?&]client_id=/.test(window.location.search),
    );
  }, [next]);
  const [email, setEmail] = useState(search.email ?? "");
  const [code, setCode] = useState("");
  const [sent, setSent] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const signIn = async (otp: string) => {
    const result = await authClient.signIn.emailOtp({ email, otp });
    if (result.error) {
      setError(
        result.error.status === 401 || result.error.status === 400
          ? t("login.codeWrong")
          : loginErrorText(result.error, t("login.signInFailed"), language),
      );
      return;
    }
    // An agent's request continues where the server kept it, in any browser.
    const resumed = await resume();
    const data = result.data as { redirect?: boolean; url?: string } | null;
    const target = resumed ?? (data?.redirect ? data.url : undefined);
    if (target) {
      window.location.assign(target);
      return;
    }
    window.location.assign(next ?? "/");
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError("");
    try {
      if (sent) await signIn(code);
      else {
        // One mail: the link signs in this browser, the code works anywhere.
        const result = await authClient.signIn.magicLink({
          email,
          callbackURL: agentRequest(next) ?? "/",
          fetchOptions: { headers: { "accept-language": language } },
        });
        if (result.error)
          setError(
            loginErrorText(result.error, t("login.linkFailed"), language),
          );
        else setSent(true);
      }
    } catch {
      setError(t("login.offline"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="relative grid min-h-dvh place-items-center overflow-hidden px-4 pt-[calc(var(--safe-top)+24px)] pb-[calc(var(--safe-bottom)+24px)]">
      {/* Chrome needs darkness around it: a soft shade behind mark and sheet. */}
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 [background:var(--vignette)]"
      />
      <div className="relative flex w-full max-w-[420px] flex-col items-center">
        <Wordmark
          height={52}
          className="mb-10 max-sm:mb-8 max-sm:h-11 max-sm:w-auto"
        />
        <form
          onSubmit={submit}
          className="glass-sheet rim relative flex w-full flex-col rounded-[30px] p-8 max-sm:p-6"
          noValidate
        >
          <h1 className="text-[26px] leading-[31px] font-semibold tracking-[-0.025em]">
            {t("login.title")}
          </h1>
          <p className="mt-1.5 mb-6 text-body text-text-2">
            {sent
              ? t("login.linkSent")
              : connecting
                ? t("login.connecting")
                : t(notice || "login.linkIntro")}
          </p>
          {sent ? (
            <div className="flex flex-col gap-2">
              <label htmlFor="login-code" className="text-meta text-text-2">
                {t("login.codeLabel")}
              </label>
              <Input
                id="login-code"
                autoFocus
                required
                inputMode="numeric"
                autoComplete="one-time-code"
                pattern="\d{6}"
                maxLength={6}
                aria-invalid={!!error}
                aria-describedby={error ? "login-error" : undefined}
                value={code}
                onChange={(event) => {
                  const digits = event.target.value
                    .replace(/\D/g, "")
                    .slice(0, 6);
                  setCode(digits);
                  if (digits.length === 6 && !busy) {
                    setBusy(true);
                    setError("");
                    void signIn(digits).finally(() => setBusy(false));
                  }
                }}
                data-own-size=""
                className="h-14 rounded-[16px] pl-[0.5em] text-center font-mono text-[24px] tracking-[0.5em]"
              />
            </div>
          ) : (
            <div className="flex flex-col gap-2">
              <label htmlFor="login-email" className="text-meta text-text-2">
                {t("login.emailLabel")}
              </label>
              <Input
                id="login-email"
                autoFocus
                type="email"
                required
                autoComplete="email"
                placeholder={t("login.emailPlaceholder")}
                aria-invalid={!!error}
                aria-describedby={error ? "login-error" : undefined}
                value={email}
                onChange={(event) => setEmail(event.target.value)}
                className="h-[52px] rounded-[16px] px-4 text-lede"
              />
            </div>
          )}
          <FieldMessage id="login-error">{error}</FieldMessage>
          <Button
            type="submit"
            variant="primary"
            size="lg"
            wide
            className="mt-5"
            disabled={busy || (sent ? code.length !== 6 : !email.includes("@"))}
          >
            {sent ? t("login.submit") : t("login.sendLink")}
          </Button>
          {sent && (
            <Button
              variant="ghost"
              className="mt-2 self-center"
              disabled={busy}
              onClick={() => {
                setSent(false);
                setCode("");
                setError("");
              }}
            >
              {t("login.otherAddress")}
            </Button>
          )}
        </form>
        <p className="mt-7 text-center text-meta text-text-2">
          {t("login.tagline")}
        </p>
        <nav
          aria-label={t("login.languageLabel")}
          className="mt-3 flex items-center gap-1 text-meta text-text-2"
        >
          {languages.map((option) => (
            <button
              key={option}
              type="button"
              lang={option}
              aria-current={option === language ? "true" : undefined}
              onClick={() => {
                rememberLanguage(option);
                void router.invalidate();
              }}
              className="rounded-full px-2.5 py-1 outline-none hover-fine:text-text focus-visible:outline-solid aria-[current=true]:text-text"
            >
              {languageNames[option]}
            </button>
          ))}
        </nav>
        <Link
          to="/desktop-app"
          className="mt-3 rounded-full px-3 py-1.5 text-meta font-medium text-text underline decoration-contrast/30 underline-offset-4 outline-none hover-fine:decoration-contrast focus-visible:outline-solid"
        >
          {t("login.desktopApp")}
        </Link>
      </div>
    </main>
  );
}
