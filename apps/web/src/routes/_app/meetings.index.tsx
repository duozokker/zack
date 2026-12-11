import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import type { OpInput, OpOutput } from "@zack/core";
import { meetingHealthText } from "@zack/core/meeting-health-copy";
import { t as translate } from "@zack/i18n";
import { type FormEvent, type ReactNode, useId, useState } from "react";
import {
  type Language,
  type PlainKey,
  type Translate,
  useLanguage,
  useT,
} from "../../i18n";
import { errorText, op, opQuery } from "../../lib/api";
import { providerName, Section, Tile, when } from "../../meetings/parts";
import { meetingReason } from "../../meetings/reasons";
import { setupSteps } from "../../meetings/setup";
import { useMe } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { useTranscriptPage } from "../../sources/TranscriptDrop";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { cx } from "../../ui/cx";
import { FieldMessage, Input, Textarea } from "../../ui/Input";
import { toast } from "../../ui/Toast";

const statusQuery = opQuery("meeting.status", {});
const listQuery = opQuery("meeting.list", { limit: 12 });

export const Route = createFileRoute("/_app/meetings/")({
  loader: ({ context }) =>
    Promise.all([
      context.queryClient.query(statusQuery),
      context.queryClient.query(listQuery),
    ]),
  head: ({ match }) => ({
    meta: [
      { title: translate(match.context.language, "webMeetings.meetingsZack") },
    ],
  }),
  component: MeetingsPage,
});

const translateLabel = (
  t: Translate,
  key: PlainKey | undefined,
  fallback: string,
) => (key ? t(key) : fallback);

type Status = OpOutput<"meeting.status">;
type Platform = Status["platforms"][number];

const jobName: Partial<Record<string, PlainKey>> = {
  "meeting.extract": "webMeetings.meetingZusammenfassenAufgabenFinden",
};

const stateLabel: Partial<Record<string, PlainKey>> = {
  waiting: "webMeetings.waitingForText",
  asking: "webMeetings.question",
  processing: "webMeetings.processing",
  agent: "webMeetings.waitingForAnalysis",
  ready: "webMeetings.ready",
  skipped: "webMeetings.skipped",
  empty: "webMeetings.ohneText",
};

/** The one sentence about a platform: what is wrong, or when the last meeting came. */
function sentence(platform: Platform, t: Translate, language: Language) {
  if (platform.health) return meetingHealthText(platform.health, language);
  if (platform.problem)
    return meetingReason(
      platform.problem,
      language,
      "webMeetings.connectionProblem",
    );
  if (!platform.connected) return t("webMeetings.nichtVerbunden");
  if (!platform.lastMeetingAt) return t("webMeetings.verbundenNochKeinMeeting");
  return t("webMeetings.verbundenZuletztAngekommenMeetings", {
    when: when(platform.lastMeetingAt, language),
    meetings: platform.meetings,
  });
}

function useRefresh() {
  const client = useQueryClient();
  return () =>
    Promise.all([
      client.invalidateQueries({ queryKey: statusQuery.queryKey }),
      client.invalidateQueries({ queryKey: ["op", "meeting.list"] }),
    ]);
}

/** `/meetings`: what is connected, the rules, whether the model runs, recent meetings. */
function MeetingsPage() {
  const t = useT();
  useTranscriptPage();
  const me = useMe();
  const owner = me.role === "owner";
  const { data: status } = useQuery(statusQuery);
  const { data: meetings = [] } = useQuery(listQuery);
  if (!status) return null;
  const google = status.platforms.find(
    (platform) => platform.provider === "google",
  );
  const slack = status.platforms.find(
    (platform) => platform.provider === "slack",
  );
  return (
    <PageColumn>
      <PageHeader
        title={t("nav.meetings")}
        meta={t("webMeetings.pageDescription")}
      />
      <div className="flex flex-col gap-10">
        <Section id="sources" title={t("webMeetings.verbunden")}>
          {google && <GoogleTile platform={google} owner={owner} />}
          {slack && <SlackTile platform={slack} owner={owner} />}
        </Section>
        <Rules status={status} owner={owner} />
        <Model status={status} />
        <Section
          id="recent"
          title={t("webMeetings.letzteMeetings")}
          hint={t("webMeetings.einsZuEinsMeetings")}
        >
          <Tile className="px-2 py-1.5">
            {meetings.length ? (
              <ul className="flex flex-col">
                {meetings.map((meeting) => (
                  <RecentRow key={meeting.id} meeting={meeting} />
                ))}
              </ul>
            ) : (
              <p className="px-2 py-2 text-body text-text-3">
                {t("webMeetings.nochKeineMeetings")}
              </p>
            )}
          </Tile>
        </Section>
      </div>
    </PageColumn>
  );
}

function PlatformHead({ platform }: { platform: Platform }) {
  const language = useLanguage();
  const t = useT();
  return (
    <div className="flex min-w-0 items-start gap-3">
      <span
        aria-hidden="true"
        className={cx(
          "mt-[7px] size-2.5 shrink-0 rounded-full",
          platform.problem
            ? "bg-bernstein"
            : platform.connected
              ? "bg-minze"
              : "bg-fill-3",
        )}
      />
      <div className="min-w-0 flex-1">
        <h3 className="text-body font-semibold text-text">
          {t(providerName[platform.provider])}
        </h3>
        <p
          className={cx(
            "text-meta",
            platform.problem ? "text-bernstein" : "text-text-2",
          )}
        >
          {sentence(platform, t, language)}
        </p>
        {platform.account && (
          <p className="truncate text-meta text-text-3">
            {t("webMeetings.admin")} {platform.account}
          </p>
        )}
      </div>
    </div>
  );
}

function GoogleTile({
  platform,
  owner,
}: {
  platform: Platform;
  owner: boolean;
}) {
  const t = useT();
  const refresh = useRefresh();
  const [open, setOpen] = useState(false);
  const [admin, setAdmin] = useState("");
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const adminId = useId();
  const keyId = useId();
  const errorId = useId();
  const connect = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await op("meeting.connect", {
        provider: "google",
        admin: admin.trim(),
        serviceAccountKey: key,
      });
      setKey("");
      setOpen(false);
      await refresh();
      toast(t("webMeetings.googleWorkspaceVerbunden"));
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Tile className="flex flex-col gap-3">
      <PlatformHead platform={platform} />
      {owner && !open && (
        <div className="flex flex-wrap gap-2">
          <Button
            variant={platform.connected ? "secondary" : "primary"}
            onClick={() => setOpen(true)}
          >
            {platform.connected
              ? t("webMeetings.schluesselErsetzen")
              : t("webMeetings.verbinden")}
          </Button>
          {platform.connected && (
            <>
              <Button
                variant="ghost"
                onClick={async () => {
                  await op("meeting.sync", {}).catch((failure) =>
                    toast(errorText(failure)),
                  );
                  await refresh();
                }}
              >
                {t("webMeetings.jetztAbrufen")}
              </Button>
              <Button
                variant="ghost"
                onClick={async () => {
                  await op("meeting.disconnect", { provider: "google" });
                  await refresh();
                  toast(t("webMeetings.getrenntDerSchluesselIst"));
                }}
              >
                {t("webMeetings.trennen")}
              </Button>
            </>
          )}
        </div>
      )}
      {open && (
        <form onSubmit={connect} className="flex flex-col gap-3">
          <ol className="list-decimal pl-5 text-meta text-text-2">
            {setupSteps.map((step) => (
              <li key={step}>{t(step)}</li>
            ))}
          </ol>
          <p className="text-meta text-text-2">
            {t("webMeetings.einAgentMitBrowser")}{" "}
            <a
              className="underline decoration-text-3 underline-offset-2"
              href="/meetings-setup.md"
            >
              {t("webMeetings.meetingsEinrichten")}
            </a>
            .
          </p>
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor={adminId}
              className="text-meta font-medium text-text-2"
            >
              {t("webMeetings.eMailEinesWorkspace")}
            </label>
            <Input
              id={adminId}
              type="email"
              value={admin}
              autoComplete="off"
              onChange={(event) => setAdmin(event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label
              htmlFor={keyId}
              className="text-meta font-medium text-text-2"
            >
              {t("webMeetings.schluesseldateiJson")}
            </label>
            <Textarea
              id={keyId}
              rows={4}
              value={key}
              spellCheck={false}
              autoComplete="off"
              aria-describedby={error ? errorId : undefined}
              onChange={(event) => setKey(event.target.value)}
              className="font-mono text-[12.5px]"
              data-own-size
            />
            <p className="text-[12px] text-text-3">
              {t("webMeetings.wirdVerschluesseltGespeichertUnd")}
            </p>
            <FieldMessage id={errorId}>{error}</FieldMessage>
          </div>
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="ghost"
              onClick={() => setOpen(false)}
            >
              {t("webMeetings.abbrechen")}
            </Button>
            <Button
              type="submit"
              variant="primary"
              disabled={busy || !admin.trim() || !key.trim()}
            >
              {busy ? t("webMeetings.prueft") : t("webMeetings.verbinden")}
            </Button>
          </div>
        </form>
      )}
    </Tile>
  );
}

function SlackTile({
  platform,
  owner,
}: {
  platform: Platform;
  owner: boolean;
}) {
  const t = useT();
  const refresh = useRefresh();
  const toggle = async () => {
    try {
      if (platform.connected)
        await op("meeting.disconnect", { provider: "slack" });
      else await op("meeting.connect", { provider: "slack" });
      await refresh();
    } catch (failure) {
      toast(errorText(failure));
    }
  };
  return (
    <Tile className="flex flex-col gap-3">
      <PlatformHead platform={platform} />
      {!platform.connected && (
        <p className="text-meta text-text-2">
          {t("webMeetings.liestDieKiNotizen")}
        </p>
      )}
      {owner && (
        <div className="flex flex-wrap gap-2">
          <Button variant="secondary" onClick={toggle}>
            {platform.connected
              ? t("settings.turnOff")
              : t("webMeetings.einschalten")}
          </Button>
        </div>
      )}
    </Tile>
  );
}

function Rules({ status, owner }: { status: Status; owner: boolean }) {
  const t = useT();
  const refresh = useRefresh();
  const settings = status.settings;
  const save = async (input: OpInput<"meeting.settings">) => {
    try {
      await op("meeting.settings", input);
      await refresh();
      toast(t("settings.saved"));
    } catch (failure) {
      toast(errorText(failure));
    }
  };
  const rule = [
    { value: "process", label: t("webMeetings.auswerten") },
    { value: "ask", label: t("webMeetings.erstFragen") },
    { value: "skip", label: t("webMeetings.ueberspringen") },
  ] as const;
  return (
    <Section
      id="rules"
      title={t("webMeetings.regeln")}
      hint={
        owner
          ? t("webMeetings.giltFuerAlleNur")
          : t("webMeetings.giltFuerAlleOwner")
      }
    >
      <Tile className="flex flex-col divide-y divide-line px-4 py-1">
        <Row
          label={t("webMeetings.mitExternen")}
          hint={t("webMeetings.kundenOderGaesteWaren")}
        >
          <Select
            label={t("webMeetings.mitExternen")}
            disabled={!owner}
            value={settings.externalRule}
            options={rule}
            onChange={(value) => save({ externalRule: value as "process" })}
          />
        </Row>
        <Row
          label={t("webMeetings.privatMarkiert")}
          hint={t("webMeetings.imKalenderAlsPrivat")}
        >
          <Select
            label={t("webMeetings.privatMarkiert")}
            disabled={!owner}
            value={settings.privateRule}
            options={rule}
            onChange={(value) => save({ privateRule: value as "process" })}
          />
        </Row>
        <Row
          label={t("webMeetings.transkripteBehalten")}
          hint={t("webMeetings.danachLoeschtZackDen")}
        >
          <Select
            label={t("webMeetings.transkripteBehalten")}
            disabled={!owner}
            value={String(settings.transcriptDays)}
            options={[30, 90, 365].map((days) => ({
              value: String(days),
              label: t("webMeetings.tage", { days }),
            }))}
            onChange={(value) => save({ transcriptDays: Number(value) })}
          />
        </Row>
      </Tile>
    </Section>
  );
}

function Model({ status }: { status: Status }) {
  const language = useLanguage();
  const t = useT();
  const { model } = status;
  return (
    <Section
      id="model"
      title={t("webMeetings.ki")}
      hint={t("webMeetings.budgetUndModellVerwaltet")}
    >
      <Tile className="flex flex-col gap-2">
        <p
          className={cx(
            "text-body",
            model.problem ? "text-bernstein" : "text-text",
          )}
        >
          {model.problem
            ? meetingReason(model.problem, language)
            : t("webMeetings.bereitMeetingsWerdenAutomatisch")}
        </p>
        <p className="text-meta text-text-2">
          {t("webMeetings.aufgabe")}{" "}
          {model.jobs
            .map((job) => translateLabel(t, jobName[job], job))
            .join(", ")}
          {model.waitingForAgent > 0
            ? t("webMeetings.wartenAufAuswertung", {
                waitingForAgent: model.waitingForAgent,
              })
            : ""}
        </p>
      </Tile>
    </Section>
  );
}

function RecentRow({ meeting }: { meeting: OpOutput<"meeting.list">[number] }) {
  const language = useLanguage();
  const t = useT();
  const refresh = useRefresh();
  const [confirm, setConfirm] = useState(false);
  // A departed person's meeting: listed for the workspace owner to delete,
  // never to read (no title, no link).
  const orphan = meeting.orphan;
  const meta =
    meeting.startedAt && meeting.provider ? (
      <span className="block truncate text-meta text-text-2">
        {when(meeting.startedAt, language)} ·{" "}
        {t(providerName[meeting.provider])}
        {meeting.project ? ` · ${meeting.project}` : ""}
        {meeting.shared ? t("webMeetings.geteilt") : ""}
      </span>
    ) : null;
  return (
    <li className="flex min-w-0 items-center gap-2 px-2 py-2">
      {orphan ? (
        <span className="min-w-0 flex-1">
          <span className="block truncate text-body text-text-2">
            {t("webMeetings.privatesMeetingEinerPerson")}
          </span>
          {meta}
        </span>
      ) : (
        <Link
          to="/meetings/$id"
          params={{ id: meeting.id }}
          className="min-w-0 flex-1 rounded-control hover-fine:text-text"
        >
          <span className="block truncate text-body text-text">
            {meeting.title}
          </span>
          {meta}
        </Link>
      )}
      {meeting.state && (
        <Chip
          tone={
            meeting.state === "ready"
              ? "default"
              : meeting.state === "asking"
                ? "warn"
                : "draft"
          }
        >
          {translateLabel(t, stateLabel[meeting.state], meeting.state)}
        </Chip>
      )}
      {(meeting.yours || orphan) && (
        <Button
          variant={confirm ? "danger" : "ghost"}
          size="sm"
          onBlur={() => setConfirm(false)}
          onClick={async () => {
            if (!confirm) return setConfirm(true);
            try {
              await op("meeting.delete", { id: meeting.id });
              await refresh();
              toast(t("webMeetings.ueberallGeloeschtTextVorschlaege"));
            } catch (failure) {
              toast(errorText(failure));
            }
          }}
        >
          {confirm
            ? t("webMeetings.wirklichLoeschen")
            : t("webMeetings.loeschen")}
        </Button>
      )}
    </li>
  );
}

function Row({
  label,
  hint,
  children,
}: {
  label: string;
  hint: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 py-3">
      <div className="min-w-0 flex-1 basis-[200px]">
        <p className="text-body font-medium text-text">{label}</p>
        <p className="text-meta text-text-2">{hint}</p>
      </div>
      {children}
    </div>
  );
}

function Select({
  label,
  value,
  options,
  disabled,
  onChange,
}: {
  label: string;
  value: string;
  options: readonly { value: string; label: string }[];
  disabled?: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <select
      aria-label={label}
      className="well select-field h-9 rounded-control pl-2.5 text-[13.5px] text-text outline-none disabled:opacity-70"
      value={value}
      disabled={disabled}
      onChange={(event) => onChange(event.target.value)}
    >
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}
