import { useQuery } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import { type Access, accessLevels } from "@zack/core/access";
import { fieldLimits } from "@zack/core/text-limits";
import { t as translate } from "@zack/i18n";
import { type FormEvent, useEffect, useId, useState } from "react";
import { accessLevelKey } from "../access/copy";
import { type PlainKey, useLanguage, useT } from "../i18n";
import { ApiError, errorText, op, opQuery } from "../lib/api";
import { useSignOut } from "../lib/auth-client";
import { timeAgo } from "../tasks/model";
import { Button } from "../ui/Button";
import { FieldMessage, Input } from "../ui/Input";
import { Wordmark } from "../ui/Wordmark";

type Search = { user_code?: string };

/**
 * The consent page for agents: a device link (`?user_code=`) from `zack
 * connect`, or a browser authorization from an MCP client (Better Auth's
 * signed query). Without either, it asks for the code the agent printed.
 */
export const Route = createFileRoute("/verbinden")({
  validateSearch: (search: Record<string, unknown>): Search =>
    typeof search.user_code === "string" ? { user_code: search.user_code } : {},
  headers: () => ({ "Cache-Control": "no-store" }),
  head: ({ match }) => ({
    meta: [
      {
        title: translate(match.context.language, "webAccess.connectPageTitle"),
      },
    ],
  }),
  component: Verbinden,
});

const spans: readonly { days: 1 | 30 | 90 | null; label: PlainKey }[] = [
  { days: 1, label: "webAccess.span1Day" },
  { days: 30, label: "webAccess.span30Days" },
  { days: 90, label: "webAccess.span90Days" },
  { days: null, label: "webAccess.spanForever" },
];

function Shell({ children }: { children: React.ReactNode }) {
  return (
    <main className="relative grid min-h-dvh place-items-start justify-items-center overflow-x-hidden px-4 pt-[calc(var(--safe-top)+28px)] pb-[calc(var(--safe-bottom)+28px)] sm:place-items-center">
      <div className="relative flex w-full max-w-[460px] flex-col items-center">
        <Wordmark height={36} className="mb-6" />
        <div className="glass-sheet rim relative flex w-full flex-col rounded-[28px] p-6 max-sm:p-5">
          {children}
        </div>
      </div>
    </main>
  );
}

function Verbinden() {
  const t = useT();
  const { user_code: code } = Route.useSearch();
  const [query, setQuery] = useState<string | null>(null);
  // A browser authorization arrives with Better Auth's signed query.
  useEffect(() => {
    const search = window.location.search;
    setQuery(/[?&]sig=/.test(search) ? search.slice(1) : "");
  }, []);
  const me = useQuery({ ...opQuery("me", {}), retry: false });
  const signedOut =
    me.error instanceof ApiError && me.error.code === "unauthorized";
  useEffect(() => {
    if (!signedOut || query === null) return;
    // Back to this exact page after the e-mail code.
    const next = window.location.pathname + window.location.search;
    window.location.replace(`/login?next=${encodeURIComponent(next)}`);
  }, [signedOut, query]);
  if (query === null || me.isPending || signedOut)
    return (
      <Shell>
        <p className="text-body text-text-2">{t("login.busy")}</p>
      </Shell>
    );
  if (!code && !query) return <EnterCode />;
  return (
    <Consent
      request={code ? { code } : { authorization: query }}
      name={me.data?.name ?? ""}
    />
  );
}

/** For a link opened elsewhere: type the code the agent showed. */
function EnterCode() {
  const t = useT();
  const [value, setValue] = useState("");
  const id = useId();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const clean = value.replace(/[^a-z0-9]/gi, "").toUpperCase();
    if (clean.length >= 6)
      window.location.assign(`/verbinden?user_code=${clean}`);
  };
  return (
    <Shell>
      <form onSubmit={submit} className="flex flex-col gap-3">
        <h1 className="text-[24px] leading-[29px] font-semibold tracking-[-0.02em]">
          {t("webAccess.connectHeading")}
        </h1>
        <p className="text-body text-text-2">
          {t("webAccess.connectEnterCode")}
        </p>
        <label htmlFor={id} className="sr-only">
          {t("webAccess.connectCodeLabel")}
        </label>
        <Input
          id={id}
          autoFocus
          autoComplete="one-time-code"
          autoCapitalize="characters"
          // i18n-ignore: pairing code format example
          placeholder="ABCD-EFGH"
          value={value}
          onChange={(event) => setValue(event.target.value)}
          data-own-size=""
          className="h-14 rounded-[16px] text-center font-mono text-[22px] tracking-[0.2em]"
        />
        <Button type="submit" variant="primary" size="lg" wide>
          {t("webAccess.connectContinue")}
        </Button>
      </form>
    </Shell>
  );
}

type RequestRef = { code: string } | { authorization: string };

function Consent({ request, name }: { request: RequestRef; name: string }) {
  const t = useT();
  const language = useLanguage();
  const signOut = useSignOut();
  const [wrongAccount, setWrongAccount] = useState(false);
  const info = useQuery({
    ...opQuery("connection.request", request),
    retry: false,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const [agent, setAgent] = useState<string>("");
  const [agentName, setAgentName] = useState("");
  const [access, setAccess] = useState<Access>("work");
  const [days, setDays] = useState<number | null>(90);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [done, setDone] = useState<null | {
    approved: boolean;
    handle?: string;
  }>(null);
  useEffect(() => {
    if (!info.data) return;
    setAgent(info.data.currentAgent ?? "");
    setAgentName(info.data.suggestedName);
    setAccess(info.data.access);
    setDays(info.data.days);
  }, [info.data]);
  const nameId = useId();

  if (info.error)
    return (
      <Shell>
        <h1 className="text-[24px] leading-[29px] font-semibold">
          {t("webAccess.connectErrorTitle")}
        </h1>
        <p className="mt-2 text-body text-text-2">
          {errorText(info.error, language)}
        </p>
        <Link
          to="/agents"
          className="mt-5 text-meta font-semibold text-strom underline-offset-2"
        >
          {t("webAccess.connectToAgents")}
        </Link>
      </Shell>
    );
  if (!info.data)
    return (
      <Shell>
        <p className="text-body text-text-2">{t("webAccess.connectLoading")}</p>
      </Shell>
    );
  const data = info.data;
  if (done)
    return (
      <Shell>
        <h1 className="text-[24px] leading-[29px] font-semibold">
          {done.approved
            ? t("webAccess.connectApprovedTitle")
            : t("webAccess.connectDeclinedTitle")}
        </h1>
        <p className="mt-2 text-body text-text-2">
          {done.approved
            ? t("webAccess.connectApprovedBody", { handle: done.handle ?? "" })
            : t("webAccess.connectDeclinedBody")}
        </p>
        <Link
          to="/agents"
          className="mt-5 text-meta font-semibold text-strom underline-offset-2"
        >
          {t("webAccess.connectViewConnections")}
        </Link>
      </Shell>
    );
  if (data.status !== "pending")
    return (
      <Shell>
        <h1 className="text-[24px] leading-[29px] font-semibold">
          {t("webAccess.connectAlreadyDecidedTitle")}
        </h1>
        <p className="mt-2 text-body text-text-2">
          {data.status === "approved"
            ? t("webAccess.connectAlreadyApproved")
            : t("webAccess.connectAlreadyDeclined")}
        </p>
      </Shell>
    );

  const decide = async (decision: "approve" | "decline") => {
    setBusy(true);
    setError("");
    try {
      const result = await op("connection.decide", {
        ...request,
        decision,
        ...(decision === "approve"
          ? {
              access,
              days: days as 1 | 30 | 90 | null,
              ...(agent ? { agent } : { name: agentName.trim() || undefined }),
            }
          : {}),
      });
      if (result.redirect) {
        window.location.assign(result.redirect);
        return;
      }
      setDone({
        approved: result.decision === "approved",
        handle: "agent" in result ? result.agent?.handle : undefined,
      });
    } catch (failure) {
      setError(errorText(failure, language));
    } finally {
      setBusy(false);
    }
  };

  const claimed = data.verifiedHost
    ? t("webAccess.connectVerifiedHost", { host: data.verifiedHost })
    : t("webAccess.connectUnverifiedHost");
  const code = "code" in request ? request.code : null;
  return (
    <Shell>
      <h1 className="text-[24px] leading-[29px] font-semibold tracking-[-0.02em]">
        {t("webAccess.connectQuestion")}
      </h1>
      <p className="mt-2 text-body text-text">
        <span className="font-semibold">
          {data.clientName ?? t("webAccess.connectUnnamedAgent")}
        </span>{" "}
        {t("webAccess.connectWantsAccess")}
      </p>
      {data.replacementAgent && agent === data.replacementAgent && (
        <p className="mt-2 text-meta text-text-2">
          {t("agentsConnect.replacesConnection")}
        </p>
      )}
      <dl className="mt-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-meta text-text-2">
        <dt>{t("webAccess.connectSender")}</dt>
        <dd className="min-w-0 break-words">{claimed}</dd>
        {data.requestedAt && (
          <>
            <dt>{t("webAccess.connectRequested")}</dt>
            <dd suppressHydrationWarning>
              {timeAgo(data.requestedAt, undefined, language)}
              {data.ip ? t("webAccess.connectFromIp", { ip: data.ip }) : ""}
            </dd>
          </>
        )}
        {code && (
          <>
            <dt>{t("webAccess.connectCodeLabel")}</dt>
            <dd className="font-mono tracking-[0.12em] text-text">
              {code.replace(/^(.{4})(.+)$/, "$1-$2")}
            </dd>
          </>
        )}
        <dt>{t("webAccess.connectFor")}</dt>
        <dd className="min-w-0 break-words">
          {name}{" "}
          <button
            type="button"
            onClick={() =>
              code ? setWrongAccount(!wrongAccount) : void signOut()
            }
            className="text-text-2 underline decoration-contrast/30 underline-offset-2"
          >
            {t("agentsConnect.wrongAccount")}
          </button>
        </dd>
      </dl>
      {wrongAccount && (
        <p role="status" className="mt-3 text-meta text-text-2">
          {t("agentsConnect.restartWrongAccount")}
        </p>
      )}
      <p className="relative mt-4 overflow-hidden rounded-card bg-fill-1 py-2.5 pr-3 pl-4 text-meta text-text shadow-[inset_0_0_0_1px_rgb(255_196_90/0.28)]">
        <span
          aria-hidden
          className="edge-bernstein absolute top-2.5 bottom-2.5 left-0 w-[3px] rounded-full"
        />
        {t("webAccess.connectWarningPrefix")}{" "}
        <strong>{t("webAccess.connectDecline")}</strong>
        {t("webAccess.connectWarningSuffix")}
      </p>

      <fieldset className="mt-5 flex flex-col gap-2">
        <legend className="mb-2 text-meta font-semibold text-text">
          {t("webAccess.connectWhoIsIt")}
        </legend>
        <label className="flex items-center gap-3 rounded-card bg-fill-1 px-3 py-2.5 has-checked:bg-fill-3">
          <input
            type="radio"
            name="agent"
            checked={agent === ""}
            onChange={() => setAgent("")}
            className="accent-[var(--color-strom)]"
          />
          <span className="text-body">{t("webAccess.connectNewAgent")}</span>
        </label>
        {agent === "" && (
          <div className="pl-1">
            <label htmlFor={nameId} className="sr-only">
              {t("webAccess.connectAgentNameLabel")}
            </label>
            <Input
              id={nameId}
              value={agentName}
              maxLength={fieldLimits.connectionName}
              placeholder={data.suggestedName}
              onChange={(event) => setAgentName(event.target.value)}
            />
          </div>
        )}
        {data.agents.map((item) => (
          <label
            key={item.handle}
            className="flex items-center gap-3 rounded-card bg-fill-1 px-3 py-2.5 has-checked:bg-fill-3"
          >
            <input
              type="radio"
              name="agent"
              checked={agent === item.handle}
              onChange={() => setAgent(item.handle)}
              className="accent-[var(--color-strom)]"
            />
            <span className="min-w-0 text-body break-words">
              {item.name} <span className="text-text-2">@{item.handle}</span>
            </span>
          </label>
        ))}
      </fieldset>

      <fieldset className="mt-5 flex flex-col gap-2">
        <legend className="mb-2 text-meta font-semibold text-text">
          {t("webAccess.connectWhatAllowed")}
        </legend>
        {accessLevels.map((level) => (
          <label
            key={level}
            className="flex items-start gap-3 rounded-card bg-fill-1 px-3 py-2.5 has-checked:bg-fill-3"
          >
            <input
              type="radio"
              name="access"
              checked={access === level}
              onChange={() => setAccess(level)}
              className="mt-1 accent-[var(--color-strom)]"
            />
            <span className="min-w-0">
              <span className="block text-body">
                {t(accessLevelKey[level].title)}
              </span>
              <span className="block text-meta text-text-2">
                {t(accessLevelKey[level].detail)}
              </span>
            </span>
          </label>
        ))}
      </fieldset>

      <fieldset className="mt-5">
        <legend className="mb-2 text-meta font-semibold text-text">
          {t("webAccess.connectHowLong")}
        </legend>
        <div className="segmented w-full">
          {spans.map((span) => (
            <button
              key={span.label}
              type="button"
              aria-pressed={days === span.days}
              onClick={() => setDays(span.days)}
              className="segment flex-1 px-2 outline-none focus-visible:outline-solid"
            >
              {t(span.label)}
            </button>
          ))}
        </div>
      </fieldset>

      <FieldMessage id="consent-error">{error}</FieldMessage>
      <div className="mt-6 grid grid-cols-2 gap-3">
        <Button
          size="lg"
          disabled={busy}
          onClick={() => void decide("decline")}
        >
          {t("webAccess.connectDecline")}
        </Button>
        <Button
          variant="primary"
          size="lg"
          // An empty name takes the harness name on the server.
          disabled={busy}
          onClick={() => void decide("approve")}
        >
          {t("webAccess.connectApprove")}
        </Button>
      </div>
      <p className="mt-3 text-center text-[12.5px] text-text-3">
        {t("webAccess.connectChangeAnytime")}
      </p>
    </Shell>
  );
}
