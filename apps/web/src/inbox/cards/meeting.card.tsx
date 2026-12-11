import { useQueries } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useFormat, useT } from "../../i18n";
import { opQuery } from "../../lib/api";
import {
  decision,
  forget,
  type MeetingProposal,
  ProposalReview,
} from "../../meetings/ProposalReview";
import { useTaskActions } from "../../tasks/actions";
import { toast } from "../../ui/Toast";
import type { Card, CardOption, CardType } from "../contract";
import type { InboxItem } from "../model";

/**
 * A meeting: one card for its owner however many proposals it carries. The
 * proposals live on the meeting entry (meeting.get), never as one draft task
 * each. Accepting happens only next to the full, editable list: in the
 * details (ProposalReview, the same as on the meeting page). Collapsed, the
 * card can only discard, which publishes nothing. When Zack asks first
 * (external guests, private) the card asks whether to read the meeting at
 * all. A meeting with nothing left is a record (inbox-cards.ts decides).
 * Accepting publishes, so it is never undone from here: the meeting page and
 * the task are where to change it after. Its words are in the webInbox catalogue.
 */

const day: Intl.DateTimeFormatOptions = {
  weekday: "long",
  day: "numeric",
  month: "numeric",
  timeZone: "Europe/Berlin",
};
const PREVIEW = 3;

function groupKey(item: InboxItem) {
  return item.kind === "meeting" && item.meetingId ? item.card : null;
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const format = useFormat();
  const actions = useTaskActions();
  const navigate = useNavigate();
  const groups = new Map<string, InboxItem[]>();
  for (const item of items) {
    const key = groupKey(item);
    if (key) groups.set(key, [...(groups.get(key) ?? []), item]);
  }
  const meetingIds = [
    ...new Set(
      [...groups.values()].flatMap(([row]) =>
        row.kind === "meeting" && row.meetingId ? [row.meetingId] : [],
      ),
    ),
  ];
  const meetings = useQueries({
    queries: meetingIds.map((id) => opQuery("meeting.get", { id })),
  });

  return [...groups].map(([key, rows]): Card => {
    const [first] = rows;
    const seen: CardOption = {
      label: t("webInbox.seen"),
      swipe: "right",
      run: () =>
        actions.run({
          name: "inbox.clear",
          input: { id: first.id, action: "seen" },
          chain: rows.slice(1).map((row) => ({
            name: "inbox.clear" as const,
            input: { id: row.id, action: "seen" },
          })),
          undoLabel: t("webInbox.seen"),
        }),
    };
    if (!first.meetingId) throw new Error("A meeting card needs its meeting.");
    const id = first.meetingId;
    const data = meetings[meetingIds.indexOf(id)]?.data;
    const name = data?.title ?? first.title ?? t("webInbox.meetingEyebrow");
    const open = () => void navigate({ to: "/meetings/$id", params: { id } });
    const late = rows.some((row) => row.meetingLate);
    const why = data
      ? t("webInbox.meetingFrom", { day: format.date(data.startedAt, day) })
      : undefined;

    if (first.meetingState === "asking") {
      // An explicit answer: a stale button on a meeting that moved on is refused.
      const decide = (read: boolean) =>
        (read
          ? actions.run({ name: "meeting.accept", input: { id, read: true } })
          : actions.run({ name: "meeting.discard", input: { id, skip: true } })
        ).then(() =>
          toast(read ? t("webInbox.analysing") : t("webInbox.notAnalysed")),
        );
      return {
        key,
        type: "meeting",
        at: first.createdAt,
        eyebrow: t("webInbox.meetingEyebrow"),
        why,
        title: name,
        ask: data?.external
          ? t("webInbox.meetingAskExternal")
          : t("webInbox.meetingAskPrivate"),
        project: data?.project?.slug,
        open,
        options: [
          {
            label: t("webInbox.analyse"),
            tone: "primary",
            swipe: "right",
            run: () => decide(true),
          },
          {
            label: t("webInbox.discard"),
            hint: t("webInbox.textDeleted"),
            tone: "danger",
            swipe: "left",
            arm: true,
            run: () => decide(false),
          },
        ],
        items: rows,
      };
    }

    const mine = (data?.proposals ?? []).filter(
      (proposal) => proposal.yours && proposal.state === "open",
    );
    const count = data ? mine.length : (first.meetingProposals ?? 0);
    if (!count)
      return {
        key,
        type: "meeting",
        at: first.createdAt,
        eyebrow: late
          ? t("webInbox.meetingLate")
          : t("webInbox.meetingEyebrow"),
        why,
        title: t("webInbox.meetingSettled", { meeting: name }),
        project: data?.project?.slug,
        open,
        options: [seen],
        items: rows,
      };
    // Exactly the proposals shown, with the wording as shown; no undo.
    const decide = (accept: boolean, shown: MeetingProposal[]) =>
      (accept
        ? actions.run({ name: "meeting.accept", input: decision(id, shown) })
        : actions.run({
            name: "meeting.discard",
            input: { id, proposals: shown.map((row) => row.id) },
          })
      ).then(() => {
        forget(shown);
        toast(
          accept
            ? t("webInbox.proposalsAccepted", { count: shown.length })
            : t("webInbox.proposalsDiscarded", { count: shown.length }),
        );
      });

    const detail = (
      <ProposalReview
        key={key}
        proposals={mine}
        bulk
        onDecide={(accept, shown) => void decide(accept, shown)}
      />
    );

    return {
      key,
      type: "meeting",
      at: first.createdAt,
      eyebrow: late ? t("webInbox.meetingLate") : t("webInbox.meetingEyebrow"),
      why,
      title: t("webInbox.meetingTitle", { count, meeting: name }),
      body: [
        ...mine
          .slice(0, PREVIEW)
          .map((proposal) => `• ${proposal.proposed.title}`),
        mine.length > PREVIEW
          ? t("webInbox.andMore", { count: mine.length - PREVIEW })
          : null,
      ]
        .filter(Boolean)
        .join("\n"),
      ask: t("webInbox.meetingAsk"),
      project: data?.project?.slug,
      open,
      // Accepting only in the details, next to everything it publishes.
      options: !mine.length
        ? []
        : [
            {
              label: t("webInbox.discardAll"),
              hint: t("webInbox.proposals", { count }),
              tone: "danger",
              swipe: "left",
              arm: true,
              run: () => decide(false, mine),
            },
          ],
      detail,
      items: rows,
    };
  });
}

export const cardType: CardType = { id: "meeting", groupKey, useCards };
