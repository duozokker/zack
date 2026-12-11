import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import type { OpOutput } from "@zack/core";
import { takenOver } from "@zack/core/inbox-cards";
import {
  renderRequestCopy,
  renderSshApproval,
  requestOptionLabel,
} from "@zack/core/inbox-copy";
import { fieldLimits } from "@zack/core/text-limits";
import { formatDate, type Language, type Translate } from "@zack/i18n";
import { useEffect, useState } from "react";
import { useLanguage, useT } from "../../i18n";
import { errorText, op, opKey, opQuery } from "../../lib/api";
import { useActors, useMe } from "../../shell/data";
import { useOpenTask } from "../../shell/shell-state";
import { useTaskActions } from "../../tasks/actions";
import { taskId } from "../../tasks/model";
import { toast } from "../../ui/Toast";
import type { Card, CardEnv, CardOption, CardType } from "../contract";
import { deliveryLine } from "../delivery";
import { useKeyReviewCard } from "../KeyReview";
import type { InboxItem } from "../model";
import { TaskDetail } from "../TaskDetail";
import { useSelection } from "../useSelection";

/**
 * What agents ask of a person: questions, approvals ("Freigabe"), short
 * takeovers, clarifications, handoff reviews and harness prompts. The rows of
 * `inbox.list` only point at a request; the request itself comes from
 * `request.list`. An approval shows exactly what is approved, from the record
 * the approval is bound to. Their words are in the webInbox catalogue.
 */

type Request = OpOutput<"request.list">["requests"][number];

/** The words of these cards in the viewer's language. */
const texts = (t: Translate) => ({
  eyebrow: {
    ask: t("webInbox.eyebrowAsk"),
    approval: t("webInbox.eyebrowApproval"),
    action: t("webInbox.eyebrowAction"),
    clarify: t("webInbox.eyebrowClarify"),
    handoff: t("webInbox.eyebrowHandoff"),
    prompt: t("webInbox.eyebrowPrompt"),
    settled: t("inbox.linkEyebrow"),
  },
  yes: [t("webInbox.approve"), t("webInbox.yes")],
  no: [t("webInbox.no"), undefined],
  change: {
    label: t("webInbox.change"),
    placeholder: t("webInbox.whatToChange"),
  },
  reply: {
    label: t("webInbox.send"),
    placeholder: t("webInbox.somethingElse"),
  },
  secret: {
    label: t("webInbox.handOverCredentials"),
    placeholder: t("webInbox.pasteValue"),
  },
  seen: t("webInbox.seen"),
  once: [t("webInbox.allowOnce"), undefined],
  deny: [t("webInbox.decline"), undefined],
  recommended: t("webInbox.recommended"),
  undo: {
    approved: t("webInbox.approved"),
    denied: t("webInbox.declined"),
    change: t("webInbox.changeRequested"),
    done: t("webInbox.done"),
    seen: t("webInbox.seen"),
  },
  facts: { kind: t("webInbox.actionKind"), target: t("webInbox.target") },
  kinds: {
    "move-money": t("webInbox.kindMoveMoney"),
    "send-external": t("webInbox.kindSendExternal"),
    delete: t("webInbox.kindDelete"),
    other: t("webInbox.kindOther"),
    "run-task": t("webInbox.kindRunTask"),
  },
  why: {
    ask: (who: string, meanwhile?: string) =>
      meanwhile
        ? t("webInbox.whyAnswerMeanwhile", { who, meanwhile })
        : t("webInbox.whyAnswer", { who }),
    approval: (who: string) => t("webInbox.whyIrreversible", { who }),
    action: (who: string) => t("webInbox.whyAction", { who }),
    clarify: (who: string) => t("webInbox.whyClarify", { who }),
    handoff: (who: string) => t("webInbox.whyHandoff", { who }),
    prompt: (who: string) => t("webInbox.whyPrompt", { who }),
  },
  detail: {
    why: t("webInbox.whyYouSee"),
    current: t("webInbox.detailCurrent"),
    question: t("webInbox.detailQuestion"),
    reason: t("webInbox.detailReason"),
    blocker: t("webInbox.detailBlocker"),
    activity: t("webInbox.detailActivity"),
    fallback: t("webInbox.detailFallback"),
    deadline: t("webInbox.detailDeadline"),
  },
  loading: t("inbox.linkLoading"),
  loadFailed: t("webInbox.loadFailed"),
  retry: t("webInbox.reload"),
  destination: {
    slot: (slot: string) => t("webInbox.credentialSlot", { slot }),
    private: (from: string) => t("webInbox.credentialPrivate", { from }),
  },
  noPayload: t("webInbox.noPayload"),
  expiredApproval: t("webInbox.approvalExpired"),
  expiredHandoff: (fallback: string) =>
    t("webInbox.deadlinePassedFallback", { fallback }),
  terminal: t("webInbox.answerInTerminal"),
  fallbackApplied: (fallback: string) =>
    t("webInbox.fallbackApplied", { fallback }),
  until: (at: string, fallback: string) =>
    t("inboxWaiting.noAnswer", { at, fallback }),
  stepOf: (step: number, total: number) =>
    t("webInbox.questionStep", { step, total }),
  settled: {
    close: t("inbox.linkClose"),
  },
});

/** A date and time as the request's lines show it, in Berlin time. */
const dateTime = (language: Language, at: string) =>
  formatDate(language, at, {
    dateStyle: "short",
    timeStyle: "short",
    timeZone: "Europe/Berlin",
  });

function groupKey(item: InboxItem) {
  return item.requestId ? item.card : null;
}

type Detail = [string, string | null | undefined];

export function handoffPresentation(row: Request, t: Translate) {
  const h = row.handoff;
  if (!h) return undefined;
  const review = row.state === "pending" && !!row.to && !row.decision;
  const fields: Detail[] = [
    [t("webInbox.handoffReason"), row.question.activity],
    [t("webInbox.handoffRecipient"), row.to && `@${row.to}`],
    [
      t("webInbox.handoffRouting"),
      row.state === "fallback"
        ? t("webInbox.deadlinePassed")
        : row.state === "pending" && row.decision && row.to
          ? t("webInbox.allowedWaiting", { to: row.to })
          : row.question.blocker,
    ],
    [t("webInbox.handoffEvidence"), h.evidenceNeeded],
  ];
  const meta = [
    h.capability && t("webInbox.capability", { capability: h.capability }),
    t("webInbox.resultForm", { form: h.form }),
  ].filter(Boolean);
  return {
    badge: t(review ? "webInbox.eyebrowHandoff" : "webInbox.handoffLabel"),
    fields,
    meta,
    lines: [
      ...fields
        .filter(([, value]) => value)
        .map(([label, value]) => `${label} · ${value}`),
      ...meta,
    ],
  };
}

function promptLines(row: Request, t: Translate) {
  const prompt = row.prompt;
  if (!prompt) return [];
  return [
    `${prompt.harness} · ${prompt.machine}`,
    prompt.cwd,
    t("webInbox.session", { session: prompt.session }),
  ];
}

/** A released key request: the keys the answer granted, and those that went on to their collection's owner. */
function keyLines(row: Request, t: Translate) {
  if (!row.keyOutcome) return [];
  const { released, waiting } = row.keyOutcome;
  return [
    released.length
      ? t("inboxWaiting.keys", { keys: released.join(", ") })
      : "",
    ...waiting.map(({ handle, keys }) =>
      t("inboxWaiting.keysWaiting", { handle, keys: keys.join(", ") }),
    ),
  ];
}

/** Who answered, when and through which door, in the viewer's language. */
function answeredLine(row: Request, t: Translate, language: Language) {
  const at = (value: string) => dateTime(language, value);
  if (row.answeredAt) {
    const when = row.answeredBy
      ? t(
          row.decision === "denied"
            ? "inboxWaiting.deniedBy"
            : "inboxWaiting.answeredBy",
          {
            who: row.answeredBy,
            at: at(row.answeredAt),
          },
        )
      : t(
          row.decision === "denied"
            ? "inboxWaiting.denied"
            : "inboxWaiting.answered",
          { at: at(row.answeredAt) },
        );
    return row.answeredVia
      ? `${when} · ${t("inboxWaiting.door", { door: row.answeredVia })}`
      : when;
  }
  return row.state === "fallback"
    ? t("inboxWaiting.noAnswer", {
        at: at(row.deadline),
        fallback: row.question.fallback,
      })
    : "";
}

/**
 * A link to a request that waits but has no row among the loaded ones (past
 * the listing's limit, or never in this Inbox): the row its ordinary card is
 * drawn from, so it is answered right there. Only one that asks this viewer
 * (the server's `asksYou`); one they only read, or one that ended, draws the
 * read-only card.
 */
export function linkedRow(
  focusId: string | undefined,
  rows: readonly InboxItem[],
  row: Request | undefined,
) {
  if (
    !focusId ||
    !row?.asksYou ||
    rows.some((item) => item.requestId === focusId)
  )
    return undefined;
  return {
    id: `link:${focusId}`,
    kind: "request",
    requestId: focusId,
    card: `request:${focusId}`,
    role: "blocker",
    createdAt: row.createdAt,
    title: row.question.question,
  } as InboxItem;
}

/**
 * The key of a row's card. A link to a request that does not ask this viewer
 * (the server's `asksYou`) opens the read-only card under the request's key,
 * also while a row of it is still in the Inbox: that row keeps its ordinary
 * card under Notiert, under a key of its own.
 */
export function rowCardKey(
  item: InboxItem,
  focusId: string | undefined,
  row: Request | undefined,
) {
  return focusId && item.requestId === focusId && row?.asksYou === false
    ? `noted:${item.card}`
    : item.card;
}

/**
 * A card waits only if the viewer can do something on it the server accepts.
 * A request card that does not wait (its row's role, or the request read
 * since says `asksYou: false`) has one action, "Gesehen" (`seen`): nothing
 * on it is sent to the request, also not by "Alle abhaken" or a key. Its rows
 * count as records at once, before the Inbox is read again.
 */
export function asRecord(card: Card, seen: CardOption): Card {
  return {
    ...card,
    waiting: undefined,
    question: false,
    selection: undefined,
    replies: undefined,
    back: undefined,
    options: [seen],
    items: card.items.map((item) => ({ ...item, role: "record" as const })),
  };
}

/** Core attaches generated copy to administrative answers. Only a delivered value
 * belongs under Result/Answer, including when its delivery was subsequently stopped. */
export function linkedOutcome(row: Request, t: Translate, language: Language) {
  const { withdrawal, generatedCopy } = row.question;
  const at = dateTime(
    language,
    row.answeredAt ?? row.fallbackAt ?? row.deadline,
  );
  const statusOnly = (status: string) => ({ status, lines: [] as string[] });
  if (row.handoff) {
    if (withdrawal) return statusOnly(t("inbox.settledWithdrawn", withdrawal));
    if (row.handoff.returnedAt)
      return statusOnly(
        t("serverInbox.handoffReturned", { reason: row.answer ?? "" }),
      );
    if (generatedCopy?.answer === "standingApprovalRemoved")
      return statusOnly(t("serverInbox.standingApprovalRemoved"));
    if (row.decision === "denied")
      return statusOnly(
        answeredLine(row, t, language) || t("webInbox.declined"),
      );
    const closure = row.closedAt
      ? t("inbox.settledClosed")
      : row.stoppedAt
        ? t("serverInbox.handoffStopped")
        : undefined;
    if (
      closure &&
      (!row.answeredAt ||
        generatedCopy?.answer === "handoffStopped" ||
        generatedCopy?.answer === "requestTaskTrashed")
    )
      return statusOnly(closure);
    if (row.answeredAt) {
      return {
        status: closure ?? t("inbox.settledAnswered", { at }),
        lines: [
          row.answer &&
            t(
              row.handoff.form === "question"
                ? "inbox.settledReply"
                : "inbox.handoverResult",
              { answer: row.answer },
            ),
          row.evidence &&
            t("webInbox.evidenceLine", { evidence: row.evidence }),
          row.credentialRef &&
            t("webInbox.credentialLine", { ref: row.credentialRef }),
          answeredLine(row, t, language),
        ].filter(Boolean),
      };
    }
    if (row.state === "fallback")
      return statusOnly(
        row.fallbackAt && row.question.fallback.trim()
          ? t("inbox.settledExpired", {
              at,
              agent: row.from,
              fallback: row.question.fallback,
            })
          : t("webInbox.deadlinePassed"),
      );
    return statusOnly(t("inbox.linkReadOnly"));
  }
  return {
    status: settledStatus(row, t, language),
    lines: [
      row.stoppedAt && t("webInbox.handoverStopped"),
      row.verdict && t("inbox.settledVerdict", { verdict: row.verdict }),
      ...keyLines(row, t),
      row.question.multiple
        ? row.selections?.join(" · ")
        : row.answer &&
          row.decision !== "denied" &&
          t("inbox.settledReply", { answer: row.answer }),
      ...(row.clarify ?? []).map(
        (item, index) => `${item.question} · ${row.selections?.[index]}`,
      ),
      row.evidence && t("webInbox.evidenceLine", { evidence: row.evidence }),
      row.credentialRef &&
        t("webInbox.credentialLine", { ref: row.credentialRef }),
      row.decision !== "denied" && answeredLine(row, t, language),
    ].filter(Boolean),
  };
}

function settledStatus(row: Request, t: Translate, language: Language) {
  const at = dateTime(
    language,
    row.answeredAt ?? row.fallbackAt ?? row.deadline,
  );
  const withdrawal = row.question.withdrawal;
  if (withdrawal)
    return t("inbox.settledWithdrawn", {
      by: withdrawal.by,
      reason: withdrawal.reason,
    });
  if (row.closedAt) return t("inbox.settledClosed");
  if (row.action && row.answeredAt)
    return row.verdict === "no"
      ? t("inbox.settledCannot", { at, reason: row.answer ?? "" })
      : t("inbox.settledDone", { at, agent: row.from });
  if (row.decision === "denied")
    return answeredLine(row, t, language) || t("webInbox.declined");
  if (row.answeredAt) return t("inbox.settledAnswered", { at });
  if (row.state === "fallback")
    return t("inbox.settledExpired", {
      at,
      agent: row.from,
      fallback: row.question.fallback,
    });
  return t("inbox.linkReadOnly");
}

function RequestDetail({
  readOnly = false,
  row,
  why,
  current,
}: {
  row: Request;
  why: string;
  readOnly?: boolean;
  current?: string;
}) {
  const t = useT();
  const language = useLanguage();
  const text = texts(t);
  const q = row.question;
  const handoff = handoffPresentation(row, t);
  const fields: Detail[] = handoff?.fields ?? [
    [text.detail.question, q.question],
    [text.detail.reason, q.reason],
    [text.detail.blocker, q.blocker],
    [text.detail.activity, q.activity],
  ];
  const parts: Detail[] = [
    [text.detail.why, handoff ? undefined : why],
    [text.detail.current, current],
    ...fields,
    [text.detail.fallback, q.fallback],
    [text.detail.deadline, dateTime(language, row.deadline)],
  ];
  return (
    <div className="grid gap-4">
      <dl className="grid gap-3 text-[15px] leading-[22px]">
        {parts.map(([name, value]) =>
          value ? (
            <div key={name} className="grid gap-0.5">
              <dt className="text-meta font-semibold text-text-2">{name}</dt>
              <dd className="break-words whitespace-pre-line text-text">
                {value}
              </dd>
            </div>
          ) : null,
        )}
      </dl>
      {handoff?.meta.map((line) => (
        <p key={line}>{line}</p>
      ))}
      {row.task != null && <TaskDetail num={row.task} readOnly={readOnly} />}
    </div>
  );
}

function useCards(items: InboxItem[], env: CardEnv): Card[] {
  const t = useT();
  const me = useMe();
  const language = useLanguage();
  const actors = useActors();
  const actions = useTaskActions();
  const client = useQueryClient();
  const openTask = useOpenTask();
  const navigate = useNavigate();
  const selection = useSelection();
  const [picked, setPicked] = useState<Record<string, string[]>>({});
  const keyCard = useKeyReviewCard();
  const text = texts(t);
  const fullDate = (at: string) => dateTime(language, at);

  const rows = items.filter((item) => item.requestId);
  const open = useQuery({
    ...opQuery("request.list", { open: true, limit: 50 }),
    enabled: rows.length > 0,
    refetchInterval: 30_000,
  });
  const focusId = env.focus;
  // The open list is read only while the Inbox has request rows. Switched
  // off, it still holds its last answer, and a linked request answered since
  // would come back from it as open instead of as its settled card.
  const openRows = rows.length > 0 ? (open.data?.requests ?? []) : [];
  // Every request the Inbox points at that the first page of open ones does
  // not hold (more than 50 open, or one that arrived a moment ago) is loaded
  // by its id, so none turns into a bare "Gesehen".
  const listed = new Set(openRows.map((row) => row.id));
  const missing = [
    ...new Set([
      ...rows.map((item) => item.requestId as string),
      ...(focusId ? [focusId] : []),
    ]),
  ].filter((id) => !listed.has(id));
  // By id, not behind the open list: a direct link with no Inbox row, and a
  // list that failed, still get their request. With a list on its way, wait
  // for it first so one page does not turn into many lookups.
  const singles = useQueries({
    queries: missing.map((id) => ({
      ...opQuery("request.list", { id }),
      enabled: rows.length === 0 || !open.isPending,
    })),
  });
  const byId = new Map<string, Request>(
    [
      ...openRows,
      ...singles.flatMap((query) => query.data?.requests ?? []),
    ].map((row) => [
      row.id,
      renderSshApproval(renderRequestCopy(row, language), language),
    ]),
  );
  // A request read since the Inbox was (a takeover that expired meanwhile)
  // that no longer asks: its row is drawn as a record at once (`asRecord`),
  // and the Inbox is read again so counts and order follow.
  const outdated = rows.some(
    (item) =>
      item.role === "blocker" &&
      byId.get(item.requestId as string)?.asksYou === false,
  );
  useEffect(() => {
    if (outdated)
      void client.invalidateQueries({ queryKey: opKey("inbox.list") });
  }, [outdated, client]);
  /** Still on its way, as opposed to confirmed missing or failed. */
  const lookup = (id: string) => singles[missing.indexOf(id)];
  const unresolved = (id: string) =>
    !byId.has(id) &&
    ((rows.length > 0 && open.isPending) || lookup(id)?.isPending !== false);
  /** The lookup itself failed: that says nothing about the request. */
  const failed = (id: string) => !byId.has(id) && !!lookup(id)?.isError;
  const retry = (id: string): CardOption => ({
    label: text.retry,
    step: true,
    run: async () => {
      await lookup(id)?.refetch();
    },
  });

  const answer = (
    row: Request,
    input: Partial<Parameters<typeof op<"request.answer">>[1]>,
    undoLabel: string,
  ) =>
    actions.run({
      name: "request.answer",
      input: { id: row.id, ...input },
      undoLabel,
    });
  const dismiss = (item: InboxItem): CardOption => ({
    label: text.seen,
    run: () =>
      actions.run({
        name: "inbox.clear",
        input: { id: item.id, action: "seen" },
        undoLabel: text.undo.seen,
      }),
  });

  const cards: Card[] = [];
  const linked = linkedRow(
    focusId,
    rows,
    focusId ? byId.get(focusId) : undefined,
  );
  for (const item of linked ? [...rows, linked] : rows) {
    if (!item.requestId) continue;
    const row = byId.get(item.requestId);
    const key = rowCardKey(item, focusId, row);
    const waits = item.role === "blocker" && row?.asksYou !== false;
    const add = (card: Card) =>
      cards.push(waits ? card : asRecord(card, dismiss(item)));
    if (item.action === "withdrawn" || row?.question.withdrawal) {
      add({
        key,
        type: "request",
        at: item.createdAt,
        eyebrow: t("webInbox.withdrawn"),
        title: row?.question.withdrawal
          ? t("webInbox.withdrawnTitle", {
              question: row.question.question,
              by: row.question.withdrawal.by,
              reason: row.question.withdrawal.reason,
            })
          : (item.title ?? t("webInbox.withdrawn")),
        options: [dismiss(item)],
        items: [item],
      });
      continue;
    }
    if (!row) {
      // Not loaded yet: the card is there, waiting for its text. Only a
      // request the server confirms is gone becomes a plain "Gesehen".
      add({
        key,
        type: "request",
        at: item.createdAt,
        eyebrow: text.eyebrow.settled,
        title: item.title ?? text.eyebrow.settled,
        project: item.project ?? undefined,
        body: unresolved(item.requestId)
          ? text.loading
          : failed(item.requestId)
            ? text.loadFailed
            : undefined,
        options: unresolved(item.requestId)
          ? []
          : failed(item.requestId)
            ? [retry(item.requestId)]
            : [dismiss(item)],
        items: [item],
      });
      continue;
    }
    if (row.state === "answered") {
      if (row.handoff?.returnedAt) {
        const senderId = row.handoff.returnedBy?.at(-1);
        const sender = senderId ? actors.byId.get(senderId) : undefined;
        add({
          key,
          type: "request",
          at: item.createdAt,
          eyebrow: t("webInbox.eyebrowHandedBack"),
          from: sender && { handle: sender.handle, kind: sender.kind },
          title: t("webInbox.handedBackTitle", {
            question: row.question.question,
            reason: row.answer ?? row.question.blocker,
          }),
          open:
            row.task == null ? undefined : () => openTask(row.task as number),
          options: [dismiss(item)],
          items: [item],
        });
      }
      continue;
    }
    const q = row.question;
    const handoffMine =
      !!row.handoff && !!row.to && (row.reviewerId ?? row.ownerId) === me.id;
    const tookOver = takenOver(row) && row.targetId === me.id;
    const expired = row.state === "fallback";
    const fallbackUsed = !!row.fallbackAt && !!q.fallback.trim();
    const expiredHandoff = fallbackUsed
      ? text.expiredHandoff(q.fallback)
      : t("webInbox.deadlinePassed");
    const handoff = handoffPresentation(row, t);
    const kind = row.approval
      ? "approval"
      : row.action
        ? "action"
        : row.clarify
          ? "clarify"
          : row.handoff
            ? "handoff"
            : row.prompt
              ? "prompt"
              : "ask";
    const why = tookOver
      ? t("webInbox.whyTookOver")
      : handoff
        ? t("webInbox.handoffRequested", { who: row.from })
        : text.why[kind](row.from, q.activity);
    const base = {
      key,
      type: "request",
      // An agent is stopped on this until the person acts: it goes first.
      waiting: waits ? `@${row.from}` : undefined,
      due: row.deadline,
      // The Inbox row's arrival, as the server slices the pile (`cardOrder`).
      at: item.createdAt,
      eyebrow: handoff?.badge ?? text.eyebrow[kind],
      chip: kind === "approval" ? ("gold" as const) : undefined,
      why,
      project: item.project ?? undefined,
      detail: <RequestDetail row={row} why={why} />,
      from: { handle: row.from, kind: "agent" as const },
      meta: [
        row.task == null
          ? ""
          : row.taskTitle
            ? t("inbox.linkedTask", {
                task: taskId(row.task),
                title: row.taskTitle,
              })
            : taskId(row.task),
      ].filter(Boolean),
      open: row.task == null ? undefined : () => openTask(row.task as number),
      items: [item],
    };
    const lines = (...parts: (string | null | undefined | false)[]) =>
      parts.filter(Boolean).join("\n") || undefined;
    /** An answer the server reads as is (`value`), shown as `label`. */
    const reply = (label: string, value: string): CardOption => ({
      label,
      tone: "primary",
      swipe: "right",
      run: () => answer(row, { reply: value }, label),
    });

    const review = kind === "approval" && !expired && keyCard(row, base);
    if (review) {
      add(review);
    } else if (kind === "approval") {
      const payload = row.approval?.payload;
      const facts = payload
        ? [
            { name: text.facts.target, value: payload.target },
            { name: text.facts.kind, value: text.kinds[payload.kind] },
            ...payload.values.map(({ name, value }) => ({
              name,
              value: JSON.stringify(value),
            })),
          ]
        : undefined;
      add({
        ...base,
        title: payload?.target ?? text.eyebrow.approval,
        body: !payload ? text.noPayload : undefined,
        ask: expired ? text.expiredApproval : undefined,
        facts: expired ? undefined : facts,
        options: expired
          ? [dismiss(item)]
          : [
              ...(payload
                ? [
                    {
                      label: text.yes[0] as string,
                      hint: text.yes[1],
                      tone: "primary" as const,
                      swipe: "right" as const,
                      // What is approved may be acted on at once: a bare swipe only arms it.
                      arm: true,
                      run: () =>
                        answer(row, { verdict: "yes" }, text.undo.approved),
                    },
                  ]
                : []),
              {
                label: text.no[0] as string,
                tone: "danger" as const,
                swipe: "left" as const,
                run: () => answer(row, { verdict: "no" }, text.undo.denied),
              },
            ],
        replies:
          payload && !expired
            ? [
                {
                  ...text.change,
                  maxLength: fieldLimits.requestReply,
                  run: (note) =>
                    answer(
                      row,
                      { verdict: "change", reply: note },
                      text.undo.change,
                    ),
                },
              ]
            : undefined,
      });
    } else if (kind === "action") {
      // The instruction is the title, where to do it the line under it; one
      // click releases the agent either way, nobody types "done" in a chat.
      const where = row.action?.where || q.blocker;
      // Past its deadline the agent went on with its fallback: nothing to do.
      if (expired) {
        add({
          ...base,
          title: q.question,
          ask: t("inbox.settledExpired", {
            at: fullDate(row.fallbackAt ?? row.deadline),
            agent: row.from,
            fallback: q.fallback,
          }),
          options: [dismiss(item)],
        });
        continue;
      }
      add({
        ...base,
        title: q.question,
        body: lines(where && t("inbox.takeoverWhere", { where })),
        options: [
          {
            label: t("inbox.takeoverDone"),
            hint: t("inbox.takeoverDoneHint", { agent: row.from }),
            tone: "primary",
            swipe: "right",
            // The server's word for "done", whatever the viewer reads.
            run: () => answer(row, { reply: "Erledigt" }, text.undo.done),
          },
        ],
        replies: [
          {
            label: t("inbox.takeoverCannot"),
            placeholder: t("inbox.takeoverCannotPlaceholder", {
              agent: row.from,
            }),
            maxLength: fieldLimits.requestReply,
            run: (reason: string) =>
              answer(
                row,
                { verdict: "no", reply: reason },
                t("inbox.takeoverCannotDone"),
              ),
          },
        ],
      });
    } else if (kind === "clarify" && row.clarify) {
      const clarify = row.clarify;
      const chosen = picked[row.id] ?? [];
      const step = Math.min(chosen.length, clarify.length - 1);
      const current = clarify[step];
      const last = step === clarify.length - 1;
      add({
        ...base,
        question: true,
        detail: (
          <RequestDetail
            row={row}
            why={text.why.clarify(row.from)}
            current={`${current.question}\n${current.options.join(" · ")}`}
          />
        ),
        title: current.question,
        body: lines(q.question, q.activity),
        ask:
          clarify.length > 1
            ? text.stepOf(step + 1, clarify.length)
            : undefined,
        options: [...current.options]
          .sort(
            (a, b) =>
              Number(b === current.recommended) -
              Number(a === current.recommended),
          )
          .map((choice) => ({
            label: choice,
            hint: choice === current.recommended ? text.recommended : undefined,
            tone: choice === current.recommended ? "primary" : undefined,
            swipe: choice === current.recommended ? "right" : undefined,
            step: !last,
            run: last
              ? () =>
                  answer(
                    row,
                    { selections: [...chosen, choice] },
                    deliveryLine(t, row.from, row),
                  )
              : async () =>
                  setPicked({ ...picked, [row.id]: [...chosen, choice] }),
          })),
        back:
          step > 0
            ? () => {
                setPicked({ ...picked, [row.id]: chosen.slice(0, -1) });
                return true;
              }
            : undefined,
      });
    } else if (kind === "handoff" && row.to && !tookOver) {
      const decide = (
        decision: "once" | "always" | "deny",
        undoLabel: string,
      ) =>
        actions
          .run({
            name: "request.decide",
            input: { id: row.id, decision },
            undoLabel: undefined,
          })
          .then(() => toast(undoLabel));
      add({
        ...base,
        title: q.question,
        body: lines(...(handoff?.lines ?? []), expired && expiredHandoff),
        options:
          expired || row.decision || !handoffMine
            ? [dismiss(item)]
            : [
                {
                  label: text.once[0] as string,
                  tone: "primary",
                  swipe: "right",
                  arm: true,
                  undo: "none",
                  run: () => decide("once", text.undo.approved),
                },
                {
                  label: text.deny[0] as string,
                  tone: "danger",
                  swipe: "left",
                  arm: true,
                  undo: "none",
                  run: () => decide("deny", text.undo.denied),
                },
                ...(row.handoff?.shared &&
                row.handoff.form === "text" &&
                row.handoff.capability &&
                me.autonomyPreset !== "approval"
                  ? [
                      {
                        label: t("webInbox.allowUntilMidnight"),
                        hint: row.handoff.capability,
                        arm: true,
                        undo: "none" as const,
                        run: () => decide("always", text.undo.approved),
                      },
                    ]
                  : []),
              ],
      });
    } else if (tookOver && expired) {
      add({
        ...base,
        title: q.question,
        body: lines(...(handoff?.lines ?? []), expiredHandoff),
        options: [dismiss(item)],
      });
    } else if (q.multiple) {
      add({
        ...base,
        question: true,
        title: q.question,
        body: lines(q.blocker, q.reason),
        ...selection(key, q.options, q.recommended, (values) =>
          answer(row, { selections: values }, deliveryLine(t, row.from, row)),
        ),
      });
    } else {
      const terminalOnly = !!row.prompt && (!row.prompt.interactive || expired);
      // A credential is asked for by the request itself (its credential form):
      // then the card has one private field and nothing else to type into,
      // and says where the value goes before it is sent.
      const credentialAsked = !row.prompt && row.handoff?.form === "credential";
      const destination = row.handoff?.slot
        ? text.destination.slot(row.handoff.slot)
        : text.destination.private(row.from);
      const secretReply = {
        ...text.secret,
        note: destination,
        secret: true,
        maxLength: fieldLimits.credential,
        undo: "none" as const,
        // Straight to the server: the raw value never lives in a cache.
        run: async (credential: string) => {
          try {
            await op("request.answer", { id: row.id, credential });
            await client.invalidateQueries({ queryKey: ["op"] });
          } catch (error) {
            toast.error(errorText(error));
            throw error;
          }
        },
      };
      add({
        ...base,
        question: !terminalOnly && q.options.length > 0,
        title: q.question,
        eyebrow:
          handoff?.badge ??
          (row.recoveryRunId
            ? t("webInbox.lostRun")
            : tookOver
              ? t("webInbox.handoverTakenOver")
              : base.eyebrow),
        body: lines(
          !handoff && !tookOver && q.blocker,
          ...(handoff?.lines ?? []),
          q.reason,
          credentialAsked && destination,
          ...promptLines(row, t),
          terminalOnly && text.terminal,
        ),
        ask: terminalOnly
          ? undefined
          : expired
            ? !fallbackUsed
              ? t("webInbox.deadlinePassed")
              : text.fallbackApplied(q.fallback)
            : text.until(fullDate(row.deadline), q.fallback),
        options: terminalOnly
          ? !row.prompt?.interactive && row.state === "pending"
            ? // The server takes exactly this word to acknowledge an alert.
              [reply(text.seen, "Gesehen")]
            : [dismiss(item)]
          : [...q.options]
              .sort(
                (a, b) =>
                  Number(b === q.recommended) - Number(a === q.recommended),
              )
              .map((option) => ({
                label: requestOptionLabel(row.recoveryRunId, option, language),
                hint: option === q.recommended ? text.recommended : undefined,
                tone: option === q.recommended ? "primary" : undefined,
                swipe: option === q.recommended ? "right" : undefined,
                run: () =>
                  answer(
                    row,
                    { reply: option },
                    deliveryLine(t, row.from, row),
                  ),
              })),
        replies: terminalOnly
          ? undefined
          : [
              credentialAsked
                ? secretReply
                : {
                    ...(row.handoff && row.handoff.form !== "question"
                      ? {
                          label: t("webInbox.deliver"),
                          placeholder: t("webInbox.handoverResult"),
                        }
                      : text.reply),
                    maxLength: fieldLimits.requestReply,
                    run: (value: string) =>
                      answer(
                        row,
                        { reply: value },
                        deliveryLine(t, row.from, row),
                      ),
                  },
              ...(tookOver
                ? [
                    {
                      label: t("webInbox.handBack"),
                      placeholder: t("webInbox.handBackReason"),
                      maxLength: fieldLimits.requestReturnReason,
                      undo: "none" as const,
                      run: (reason: string) =>
                        actions.run({
                          name: "request.return",
                          input: { id: row.id, reason },
                        }),
                    },
                  ]
                : []),
            ],
      });
    }
  }

  // A request opened from a link whose card is no longer in the pile (answered,
  // expired, withdrawn), or that does not ask this viewer (`rowCardKey`):
  // shown on top as it is, saying what happened.
  const focusInStack = cards.some((card) => card.key === `request:${focusId}`);
  const settled = focusId && !focusInStack ? byId.get(focusId) : undefined;
  const settledHandoff = settled && handoffPresentation(settled, t);
  const pendingHandoff =
    settledHandoff &&
    (settled?.state === "pending" || settled?.state === "fallback");
  if (settled) {
    const outcome = linkedOutcome(settled, t, language);
    cards.push({
      key: `request:${settled.id}`,
      type: "request",
      at: settled.createdAt,
      eyebrow: settledHandoff?.badge ?? text.eyebrow.settled,
      from: { handle: settled.from, kind: "agent" },
      title: settled.question.question,
      ask: outcome.status,
      meta:
        settled.task == null
          ? []
          : [
              settled.taskTitle
                ? t("inbox.linkedTask", {
                    task: taskId(settled.task),
                    title: settled.taskTitle,
                  })
                : taskId(settled.task),
            ],
      detail: pendingHandoff ? (
        <RequestDetail row={settled} why="" readOnly />
      ) : undefined,
      body:
        [...(pendingHandoff ? settledHandoff.lines : []), ...outcome.lines]
          .filter(Boolean)
          .join("\n") || undefined,
      options: [
        {
          label: text.settled.close,
          step: true,
          run: async () => {
            await navigate({ to: "/inbox", search: {} });
          },
        },
      ],
      items: [],
    });
  }
  // A link to a request outside the Inbox: a card while it loads, or fails.
  // One the server does not return (gone, or for someone else) says only
  // that, the same way for both, and leads back to the pile.
  if (focusId && !focusInStack && !byId.has(focusId))
    cards.push({
      key: `request:${focusId}`,
      type: "request",
      at: new Date(0).toISOString(),
      eyebrow: text.eyebrow.settled,
      title: text.eyebrow.settled,
      body: failed(focusId)
        ? text.loadFailed
        : unresolved(focusId)
          ? text.loading
          : t("inbox.linkMissing"),
      options: failed(focusId)
        ? [retry(focusId)]
        : unresolved(focusId)
          ? []
          : [
              {
                label: text.settled.close,
                step: true,
                run: async () => {
                  await navigate({ to: "/inbox", search: {} });
                },
              },
            ],
      items: [],
    });
  return cards;
}

export const cardType: CardType = { id: "request", groupKey, useCards };
