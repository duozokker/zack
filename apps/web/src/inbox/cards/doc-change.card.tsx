import { useNavigate } from "@tanstack/react-router";
import { type PlainKey, useT } from "../../i18n";
import { useTaskActions } from "../../tasks/actions";
import type { Card, CardType } from "../contract";
import type { InboxItem } from "../model";

/**
 * This person's own agent changed one of their wiki pages. The change is
 * already applied. The person reads which page, which source and what
 * changed, and takes it back in one step if it is wrong. It sits in the
 * Notiert list (inbox-cards.ts). Its words are in the webInbox catalogue.
 */

const fieldName: Record<string, PlainKey> = {
  title: "webInbox.fieldTitle",
  standMd: "webInbox.fieldStand",
  standSources: "webInbox.fieldSources",
  agentNotes: "webInbox.fieldAgentNotes",
  bodyMd: "webInbox.fieldBody",
  kind: "webInbox.fieldKind",
  playbook: "webInbox.fieldPlaybook",
};

type ChangeMeta = {
  doc?: string;
  source?: string;
  fields?: string[];
  eventId?: string | null;
  before?: string | null;
  after?: string | null;
  quote?: string;
};

function meta(item: InboxItem): ChangeMeta {
  return (item.meta ?? {}) as ChangeMeta;
}

function groupKey(item: InboxItem) {
  return item.kind === "doc_change" ? item.card : null;
}

function Detail({ change }: { change: ChangeMeta }) {
  const t = useT();
  return (
    <div className="flex flex-col gap-3 text-[14px] leading-snug">
      {change.before !== undefined && (
        <div>
          <div className="text-meta text-text-2">{t("webInbox.docBefore")}</div>
          <p className="whitespace-pre-wrap text-text-2">
            {change.before || "–"}
          </p>
        </div>
      )}
      {change.after !== undefined && (
        <div>
          <div className="text-meta text-text-2">{t("webInbox.docAfter")}</div>
          <p className="whitespace-pre-wrap">{change.after || "–"}</p>
        </div>
      )}
      {change.quote && (
        <blockquote className="border-l-2 border-line pl-3 text-text-2">
          <span className="text-meta">{t("webInbox.docQuote")}: </span>
          {t("webInbox.quoted", { text: change.quote })}
        </blockquote>
      )}
    </div>
  );
}

function useCards(items: InboxItem[]): Card[] {
  const t = useT();
  const actions = useTaskActions();
  const navigate = useNavigate();
  return items
    .filter((item) => item.kind === "doc_change")
    .map((item) => {
      const change = meta(item);
      const body = [
        change.source
          ? t("webInbox.docSource", { source: change.source })
          : null,
        change.fields?.length
          ? t("webInbox.docFields", {
              fields: change.fields
                .map((field) => {
                  const key = fieldName[field];
                  return key ? t(key) : field;
                })
                .join(", "),
            })
          : null,
      ]
        .filter(Boolean)
        .join(" · ");
      const eventId = change.eventId;
      return {
        key: item.card,
        type: "doc_change",
        at: item.createdAt,
        eyebrow: t("webInbox.docEyebrow"),
        title: item.title ?? t("webInbox.docFallbackTitle"),
        body: body || undefined,
        detail: <Detail change={change} />,
        open: change.doc
          ? () =>
              void navigate({
                to: "/wiki/$slug",
                params: { slug: change.doc as string },
              })
          : undefined,
        options: [
          {
            label: eventId ? t("webInbox.docFine") : t("webInbox.markRead"),
            swipe: "right" as const,
            run: () =>
              actions.run({
                name: "inbox.clear",
                input: { id: item.id, action: "read" },
                undoLabel: t("webInbox.markedRead"),
              }),
          },
          ...(eventId
            ? [
                {
                  label: t("webInbox.docRevert"),
                  swipe: "left" as const,
                  tone: "danger" as const,
                  run: () =>
                    actions.run({
                      name: "history.revert",
                      input: { id: eventId },
                      chain: [
                        {
                          name: "inbox.clear",
                          input: { id: item.id, action: "reverted" },
                        },
                      ],
                      undoLabel: t("webInbox.docReverted"),
                    }),
                },
              ]
            : []),
        ],
        items: [item],
      };
    });
}

export const cardType: CardType = { id: "doc_change", groupKey, useCards };
