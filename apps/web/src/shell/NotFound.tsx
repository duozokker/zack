import {
  type ErrorComponentProps,
  Link,
  useRouter,
} from "@tanstack/react-router";
import { useLanguage, useT } from "../i18n";
import { ApiError, errorText } from "../lib/api";
import { EmptyState } from "../ui/EmptyState";

const linkClass =
  "rounded-control text-meta text-text-2 underline decoration-contrast/25 underline-offset-2 outline-none hover-fine:decoration-text-2 focus-visible:outline-solid";

/** An unknown address inside the app, in the shell. */
export function NotFoundPage() {
  const t = useT();
  return (
    <EmptyState
      className="min-h-[60vh]"
      action={
        <Link to="/" className={linkClass}>
          {t("shell.goToday")}
        </Link>
      }
    >
      {t("shell.notFound")}
    </EmptyState>
  );
}

/** An unknown address without the shell (signed out, or outside the app). */
export function BareNotFound() {
  const t = useT();
  return (
    <main className="flex min-h-dvh items-center justify-center px-4">
      <EmptyState
        action={
          <a href="/" className={linkClass}>
            {t("shell.backToZack")}
          </a>
        }
      >
        {t("shell.notFound")}
      </EmptyState>
    </main>
  );
}

/**
 * A page that could not load (a loader or render failed): German, with the
 * way forward. Signed out: sign in again. Otherwise: try again, or go home.
 */
export function RouteError({ error }: ErrorComponentProps) {
  const t = useT();
  const language = useLanguage();
  const router = useRouter();
  const signedOut = error instanceof ApiError && error.code === "unauthorized";
  return (
    <div className="flex min-h-[60vh] items-center justify-center px-4">
      <EmptyState
        hint={
          signedOut ? t("shell.sessionExpired") : t("shell.connectionDropped")
        }
        action={
          signedOut ? (
            <a href="/login" className={linkClass}>
              {t("shell.signInAgain")}
            </a>
          ) : (
            <span className="flex gap-4">
              <button
                type="button"
                className={linkClass}
                onClick={() => void router.invalidate()}
              >
                {t("shell.reload")}
              </button>
              <a href="/" className={linkClass}>
                {t("shell.goToday")}
              </a>
            </span>
          )
        }
      >
        {signedOut ? t("shell.pleaseSignIn") : errorText(error, language)}
      </EmptyState>
    </div>
  );
}
