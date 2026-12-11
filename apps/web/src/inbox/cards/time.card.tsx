import { useQueries } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { fieldLimits } from "@zack/core/text-limits";
import { useLanguage, useT } from "../../i18n";
import { errorText, opQuery } from "../../lib/api";
import { useTaskActions } from "../../tasks/actions";
import { useTimeSettings } from "../../time/actions";
import {
  clockTime,
  decimal,
  duration,
  money,
  weekNumber,
} from "../../time/model";
import type { Card, CardOption, CardType } from "../contract";
import type { InboxItem } from "../model";

/**
 * How time reaches the Inbox. Only a submitted week waiting for the owner's
 * approval is a blocker: a card in the pile (→ approve, or reject with a
 * reason). A returned week, a timer that ran too long, a start reminder and a
 * budget warning are records: Notiert rows that are never counted. Their words are in the webInbox catalogue.
 */

/** Time rows this card draws as rows to read (their role comes from the server). */
const NOTICES = [
  "time_rejected",
  "time_runaway",
  "time_budget",
  "time_reminder",
];

const isWeek = (item: InboxItem) =>
  item.kind === "time_submitted" && !!item.week;
const isNotice = (item: InboxItem) => NOTICES.includes(item.kind);

function groupKey(item: InboxItem) {
  return isWeek(item) || isNotice(item) ? item.card : null;
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const language = useLanguage();
  const actions = useTaskActions();
  const navigate = useNavigate();
  const { zone } = useTimeSettings();
  const weeks = items.filter(isWeek);
  const sheets = useQueries({
    queries: weeks.map((item) => ({
      ...opQuery("time.week", {
        actor: item.weekActor ?? undefined,
        week: item.week ?? "",
      }),
    })),
  });

  const markRead = (item: InboxItem): CardOption => ({
    label: t("webInbox.markRead"),
    swipe: "right",
    run: () =>
      actions.run({
        name: "inbox.clear",
        input: { id: item.id, action: "read" },
        undoLabel: t("webInbox.markedRead"),
      }),
  });
  const record = (
    item: InboxItem,
    eyebrow: string,
    title: string,
    options: CardOption[],
    open?: () => void,
  ): Card => ({
    key: item.card,
    type: "time",
    at: item.createdAt,
    eyebrow,
    title,
    open,
    options,
    items: [item],
  });

  const cards: Card[] = weeks.map((item, index): Card => {
    const week = item.week ?? "";
    const actor = item.weekActor ?? "";
    const result = sheets[index];
    const sheet = result.data;
    const revision = result.isError ? undefined : sheet?.revision;
    const open = () =>
      void navigate({
        to: "/zeit",
        search: { tab: "team", week, person: actor || undefined },
      });
    return {
      key: item.card,
      type: "time",
      at: item.createdAt,
      eyebrow: t("webInbox.weekEyebrow"),
      title: item.title ?? t("webInbox.timesheet"),
      from: actor ? { handle: actor, kind: "human" as const } : null,
      why: t("webInbox.weekSubmittedWhy", { who: actor }),
      body: result.isError
        ? errorText(result.error, language)
        : sheet
          ? t("webInbox.hoursLogged", { hours: duration(sheet.totalSeconds) })
          : t("webInbox.weekLoading"),
      ask: t("webInbox.weekAsk"),
      meta: [t("webInbox.week", { week: weekNumber(week) })],
      open,
      options: [
        {
          label: t("webInbox.approve"),
          tone: "primary",
          swipe: "right",
          disabled: !revision,
          // Approves exactly the version that was shown.
          run: () =>
            actions.run({
              name: "time.approve",
              input: { actor, week, revision },
              undoLabel: t("webInbox.weekApproved"),
            }),
        },
        ...(result.isError
          ? [
              {
                label: t("webInbox.reload"),
                step: true,
                run: () => result.refetch(),
              },
            ]
          : []),
      ],
      replies: [
        {
          label: t("webInbox.weekReject"),
          placeholder: t("webInbox.weekRejectPlaceholder"),
          maxLength: fieldLimits.timeRejectNote,
          run: (note) =>
            actions.run({
              name: "time.reject",
              input: { actor, week, note },
              undoLabel: t("webInbox.weekRejected"),
            }),
        },
      ],
      items: [item],
    };
  });

  for (const item of items.filter(isNotice)) {
    const meta = (item.meta ?? {}) as {
      suggestedEndAt?: string;
      startedAt?: string;
      elapsedMinutes?: number;
      taskTitle?: string | null;
      projectName?: string | null;
      projectSlug?: string;
      description?: string;
      threshold?: number;
      unit?: "hours" | "money";
      usedValue?: number;
      limitValue?: number;
      currency?: string;
    };
    const week = item.week ?? undefined;
    if (item.kind === "time_rejected")
      cards.push(
        record(
          item,
          t("webInbox.weekReturned"),
          item.title ?? t("webInbox.weekReturned"),
          [markRead(item)],
          () => void navigate({ to: "/zeit", search: { week } }),
        ),
      );
    else if (item.kind === "time_runaway") {
      const end = meta.suggestedEndAt
        ? clockTime(meta.suggestedEndAt, zone)
        : undefined;
      const resolve = (decision: "cut" | "keep", undoLabel: string) =>
        actions.run({
          name: "time.resolve_runaway",
          input: {
            id: item.timeEntryId ?? undefined,
            decision,
            ...(decision === "cut" && meta.suggestedEndAt
              ? { end: meta.suggestedEndAt }
              : {}),
          },
          undoLabel,
        });
      const title =
        meta.taskTitle ||
        meta.description ||
        meta.projectName ||
        item.title ||
        t("webInbox.timer");
      const since = [
        meta.startedAt &&
          t("webInbox.runningSince", {
            time: clockTime(meta.startedAt, zone),
          }),
        meta.elapsedMinutes &&
          t("webInbox.hoursShort", {
            hours: duration(meta.elapsedMinutes * 60),
          }),
      ]
        .filter(Boolean)
        .join(" · ");
      cards.push(
        record(
          item,
          t("webInbox.runawayEyebrow"),
          since ? `${title} · ${since}` : title,
          [
            {
              label: t("webInbox.runawayKeep"),
              swipe: "right",
              undo: "none",
              run: () => resolve("keep", t("webInbox.runawayKept")),
            },
            ...(item.timeEntryId
              ? [
                  {
                    label: end
                      ? t("webInbox.runawayCutAt", { time: end })
                      : t("webInbox.runawayCut"),
                    swipe: "left" as const,
                    undo: "none" as const,
                    run: () =>
                      resolve(
                        "cut",
                        end
                          ? t("webInbox.runawayCutDoneAt", { time: end })
                          : t("webInbox.runawayCutDone"),
                      ),
                  },
                ]
              : []),
          ],
          () => void navigate({ to: "/zeit" }),
        ),
      );
    } else if (item.kind === "time_budget") {
      const used =
        meta.usedValue != null && meta.limitValue != null
          ? meta.unit === "money"
            ? t("webInbox.budgetUsed", {
                used: money(meta.usedValue, meta.currency, language),
                limit: money(meta.limitValue, meta.currency, language),
              })
            : t("webInbox.budgetUsedHours", {
                used: decimal(meta.usedValue, language),
                limit: decimal(meta.limitValue, language),
              })
          : undefined;
      const slug = meta.projectSlug;
      cards.push(
        record(
          item,
          t("webInbox.budgetEyebrow"),
          [
            t("webInbox.budgetTitle", {
              project:
                meta.projectName ??
                item.title ??
                t("webInbox.budgetFallbackTitle"),
              threshold: meta.threshold ?? 0,
            }),
            used,
          ]
            .filter(Boolean)
            .join(" · "),
          [markRead(item)],
          slug
            ? () => void navigate({ to: "/projekte/$slug", params: { slug } })
            : undefined,
        ),
      );
    } else
      cards.push(
        record(
          item,
          t("webInbox.reminderEyebrow"),
          item.title ?? t("webInbox.reminderFallbackTitle"),
          [markRead(item)],
          () => void navigate({ to: "/zeit" }),
        ),
      );
  }
  return cards;
}

export const cardType: CardType = { id: "time", groupKey, useCards };
