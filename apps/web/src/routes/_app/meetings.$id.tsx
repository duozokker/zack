import { useQuery, useQueryClient } from "@tanstack/react-query";
import { createFileRoute, Link } from "@tanstack/react-router";
import { t as translate } from "@zack/i18n";
import { useState } from "react";
import { useLanguage, useT } from "../../i18n";
import { errorText, op, opKey, opQuery } from "../../lib/api";
import {
  decision,
  forget,
  type MeetingProposal,
  ProposalReview,
} from "../../meetings/ProposalReview";
import {
  Points,
  providerName,
  Section,
  TaskRow,
  Tile,
  when,
} from "../../meetings/parts";
import { meetingReason } from "../../meetings/reasons";
import { shellQueries, useProjects } from "../../shell/data";
import { PageColumn, PageHeader } from "../../shell/PageHeader";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { EmptyState } from "../../ui/EmptyState";
import { toast } from "../../ui/Toast";

const meetingQuery = (id: string) => opQuery("meeting.get", { id });

export const Route = createFileRoute("/_app/meetings/$id")({
  loader: ({ context, params }) =>
    context.queryClient.query(meetingQuery(params.id)).catch(() => null),
  head: ({ match }) => ({
    meta: [
      { title: translate(match.context.language, "webMeetings.meetingZack") },
    ],
  }),
  component: MeetingPage,
});

const filedLabel = {
  person: "webMeetings.assignedByHand",
  series: "webMeetings.assignedFromSeries",
  inferred: "webMeetings.assignedByZack",
} as const;

/** One meeting as a card: what was decided, what is proposed for whom, follow-ups. */
function MeetingPage() {
  const language = useLanguage();
  const t = useT();
  const { id } = Route.useParams();
  const client = useQueryClient();
  const projects = useProjects();
  const { data: meeting, error } = useQuery(meetingQuery(id));
  const [busy, setBusy] = useState(false);
  if (error || meeting === null)
    return (
      <PageColumn>
        <PageHeader title={t("webMeetings.meeting")} />
        <EmptyState>{t("webMeetings.diesesMeetingGibtEs")}</EmptyState>
      </PageColumn>
    );
  if (!meeting) return null;

  const refresh = () =>
    Promise.all([
      client.invalidateQueries({ queryKey: opKey("meeting.get") }),
      client.invalidateQueries({ queryKey: shellQueries.inbox.queryKey }),
    ]);
  const run = async (work: () => Promise<unknown>, done: string) => {
    setBusy(true);
    try {
      await work();
      await refresh();
      toast(done);
    } catch (failure) {
      toast(errorText(failure));
    } finally {
      setBusy(false);
    }
  };
  const open = meeting.proposals.filter(
    (proposal) => proposal.state === "open",
  );
  const mine = open.filter((proposal) => proposal.yours);
  const others = open.filter((proposal) => !proposal.yours);
  // Exactly the proposals shown, with the wording as shown; no undo.
  const decide = (accept: boolean, shown: MeetingProposal[]) =>
    run(
      async () => {
        await (accept
          ? op("meeting.accept", decision(id, shown))
          : op("meeting.discard", {
              id,
              proposals: shown.map((row) => row.id),
            }));
        forget(shown);
      },
      accept ? t("webMeetings.acceptedToast") : t("webMeetings.discardedToast"),
    );
  const people = meeting.people.map(
    (person) => person.name + (person.external ? " (extern)" : ""),
  );

  return (
    <PageColumn>
      <PageHeader
        title={meeting.title}
        meta={`${t(providerName[meeting.provider])} · ${when(meeting.startedAt, language)} · ${people.join(", ")}`}
      />
      <div className="flex flex-col gap-8">
        {meeting.state === "asking" && meeting.yours && (
          <Tile className="flex flex-col gap-3">
            <p className="text-body text-text">
              {meeting.external
                ? t("webMeetings.externeWarenDabeiSoll")
                : t("webMeetings.sollZackDiesesMeeting")}
            </p>
            <div className="flex flex-wrap gap-2">
              <Button
                variant="primary"
                disabled={busy}
                onClick={() =>
                  run(
                    () => op("meeting.accept", { id, read: true }),
                    t("webMeetings.analysingToast"),
                  )
                }
              >
                {t("webMeetings.auswerten")}
              </Button>
              <Button
                variant="ghost"
                disabled={busy}
                onClick={() =>
                  run(
                    () => op("meeting.discard", { id, skip: true }),
                    t("webMeetings.skippedToast"),
                  )
                }
              >
                {t("webMeetings.nichtAuswerten")}
              </Button>
            </div>
          </Tile>
        )}
        {(meeting.state === "waiting" || meeting.state === "processing") && (
          <Tile>
            <p className="text-body text-text-2">
              {meeting.state === "waiting"
                ? t("webMeetings.zackWartetNochAuf")
                : t("webMeetings.zackLiestDasMeeting")}
            </p>
          </Tile>
        )}
        {meeting.state === "agent" && (
          <Tile>
            <p className="text-body text-text-2">
              {t("webMeetings.wartetAufAuswertung")}{" "}
              {meetingReason(meeting.agent?.reason, language)}
            </p>
          </Tile>
        )}

        {mine.length > 0 && (
          <Section
            id="proposed"
            title={t("webMeetings.fuerDichZuEntscheiden", {
              length: mine.length,
            })}
            hint={t("webMeetings.vonZackAusDem")}
          >
            <Tile className="px-3 py-1">
              <ProposalReview
                proposals={mine}
                busy={busy}
                onDecide={(accept, shown) => void decide(accept, shown)}
              />
            </Tile>
          </Section>
        )}
        {others.length > 0 && (
          <Section
            id="proposed-others"
            title={t("webMeetings.offen", { length: others.length })}
            hint={t("webMeetings.darueberEntscheidetWemDas")}
          >
            <Tile className="px-3 py-1">
              <ProposalReview proposals={others} />
            </Tile>
          </Section>
        )}

        <Section id="summary" title={t("webMeetings.besprochen")}>
          <Tile className="flex flex-col gap-4">
            <div className="flex flex-col gap-1.5">
              <h3 className="text-eyebrow font-semibold text-text-3">
                {t("webMeetings.entschieden")}
              </h3>
              <Points
                items={meeting.summary.decisions}
                empty={t("webMeetings.nothingRecorded")}
              />
            </div>
            {meeting.summary.open.length > 0 && (
              <div className="flex flex-col gap-1.5">
                <h3 className="text-eyebrow font-semibold text-text-3">
                  {t("webMeetings.offen2")}
                </h3>
                <Points items={meeting.summary.open} />
              </div>
            )}
          </Tile>
        </Section>

        {meeting.tasks.length > 0 && (
          <Section id="tasks" title={t("webMeetings.alleAufgabenAusDem")}>
            <Tile className="px-2 py-1.5">
              <ul className="flex flex-col">
                {meeting.tasks.map((task) => (
                  <TaskRow key={task.num} task={task} />
                ))}
              </ul>
            </Tile>
          </Section>
        )}
        {meeting.mentioned.length > 0 && (
          <Section
            id="mentioned"
            title={t("webMeetings.schonVorhanden")}
            hint={t("webMeetings.angenommeneNotizenZuAufgaben")}
          >
            <Tile className="px-2 py-1.5">
              <ul className="flex flex-col">
                {meeting.mentioned.map((task) => (
                  <TaskRow key={task.num} task={{ ...task, assignee: null }} />
                ))}
              </ul>
            </Tile>
          </Section>
        )}

        {meeting.followUps && meeting.followUps.tasks.length > 0 && (
          <Section
            id="follow-ups"
            title={t("webMeetings.vomLetztenMal")}
            hint={
              <Link
                to="/meetings/$id"
                params={{ id: meeting.followUps.meeting.id }}
                className="underline decoration-text-3 underline-offset-2"
              >
                {meeting.followUps.meeting.title},{" "}
                {when(meeting.followUps.meeting.startedAt, language)}
              </Link>
            }
          >
            <Tile className="px-2 py-1.5">
              <ul className="flex flex-col">
                {meeting.followUps.tasks.map((task) => (
                  <TaskRow key={task.num} task={task} />
                ))}
              </ul>
            </Tile>
          </Section>
        )}

        <Share
          meeting={meeting}
          busy={busy}
          onShare={() =>
            run(
              () => op("meeting.file", { id, team: true }),
              t("webMeetings.sharedToast"),
            )
          }
        />

        <Section id="filing" title={t("labels.fieldProject")}>
          <Tile className="flex flex-wrap items-center gap-3">
            <label className="flex min-w-0 flex-1 items-center gap-3">
              <span className="sr-only">
                {t("webMeetings.projektDesMeetings")}
              </span>
              <select
                className="well select-field h-10 min-w-0 flex-1 rounded-control px-3 text-body text-text outline-none"
                value={meeting.project?.slug ?? ""}
                disabled={busy || !meeting.yours}
                onChange={(event) =>
                  run(
                    () =>
                      op("meeting.file", { id, project: event.target.value }),
                    t("webMeetings.projectSaved"),
                  )
                }
              >
                {!meeting.project && (
                  <option value="">{t("webMeetings.keinProjekt")}</option>
                )}
                {projects.list
                  .filter((project) => !project.archivedAt)
                  .map((project) => (
                    <option key={project.slug} value={project.slug}>
                      {project.name}
                    </option>
                  ))}
              </select>
            </label>
            {meeting.filed && <Chip>{t(filedLabel[meeting.filed])}</Chip>}
          </Tile>
        </Section>
      </div>
    </PageColumn>
  );
}

/**
 * Who sees the meeting. Only its owner until shared; sharing is one step,
 * said before it is taken, and cannot be taken back: what people read once
 * cannot be unread, so there is no button that pretends otherwise.
 */
function Share({
  meeting,
  busy,
  onShare,
}: {
  meeting: { yours: boolean; shared: boolean };
  busy: boolean;
  onShare: () => void;
}) {
  const t = useT();
  const [asking, setAsking] = useState(false);
  if (meeting.shared)
    return (
      <Section id="sharing" title={t("webMeetings.werEsSieht")}>
        <Tile>
          <p className="text-body text-text-2">
            {t("webMeetings.dasGanzeTeamDas")}
          </p>
        </Tile>
      </Section>
    );
  if (!meeting.yours) return null;
  return (
    <Section id="sharing" title={t("webMeetings.werEsSieht")}>
      <Tile className="flex flex-col gap-3">
        <p className="text-body text-text-2">
          {asking
            ? t("webMeetings.abJetztSiehtDas")
            : t("webMeetings.nurDuWasDu")}
        </p>
        <div className="flex flex-wrap justify-end gap-2">
          {asking ? (
            <>
              <Button
                variant="ghost"
                disabled={busy}
                onClick={() => setAsking(false)}
              >
                {t("webMeetings.abbrechen")}
              </Button>
              <Button
                variant="primary"
                disabled={busy}
                onClick={() => {
                  setAsking(false);
                  onShare();
                }}
              >
                {t("webMeetings.endgueltigTeilen")}
              </Button>
            </>
          ) : (
            <Button
              variant="ghost"
              disabled={busy}
              onClick={() => setAsking(true)}
            >
              {t("webMeetings.mitDemTeamTeilen")}
            </Button>
          )}
        </div>
      </Tile>
    </Section>
  );
}
