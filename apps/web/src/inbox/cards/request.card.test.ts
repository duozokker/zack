import { renderRequestCopy } from "@zack/core/inbox-copy";
import { formatDate, translator } from "@zack/i18n";
import { expect, it } from "vitest";
import type { Card, CardOption } from "../contract";
import type { InboxItem } from "../model";
import { keepOf } from "../Noted";
import {
  asRecord,
  handoffPresentation,
  linkedOutcome,
  linkedRow,
  rowCardKey,
} from "./request.card";

type Row = NonNullable<Parameters<typeof linkedRow>[2]>;
const request = (extra: Partial<Row>) =>
  ({
    id: "k1",
    state: "pending",
    createdAt: "2026-12-09T08:00:00Z",
    deadline: "2026-12-10T08:00:00Z",
    closedAt: null,
    stoppedAt: null,
    prompt: null,
    asksYou: true,
    question: { question: "Schlüssel für die Zahlungen freigeben?" },
    approval: { review: { batch: "b1", stage: "person", keys: ["LIVE_KEY"] } },
    ...extra,
  }) as unknown as Row;

it("draws an open key request a link points at as its own card, also past the loaded rows", () => {
  // Not among the 200 loaded rows: the card is still the one to answer.
  const row = linkedRow("k1", [], request({}));
  expect(row).toMatchObject({
    card: "request:k1",
    requestId: "k1",
    role: "blocker",
  });
  // Among them: the row the Inbox has is drawn, nothing is added.
  const loaded = { requestId: "k1", card: "request:k1" } as InboxItem;
  expect(linkedRow("k1", [loaded], request({}))).toBeUndefined();
  // Settled, or open but asking someone else (the sending owner of a
  // hand-over reads it): the read-only card, never one to answer.
  expect(
    linkedRow("k1", [], request({ state: "answered", asksYou: false })),
  ).toBeUndefined();
  expect(linkedRow("k1", [], request({ asksYou: false }))).toBeUndefined();
});

it("opens a link that does not ask the viewer read-only, and leaves its row under Notiert", () => {
  const item = { requestId: "k1", card: "request:k1" } as InboxItem;
  // A takeover past its deadline with its row not yet cleared: the link's
  // card is the read-only one (`request:k1`); the row's card is another.
  expect(rowCardKey(item, "k1", request({ asksYou: false }))).toBe(
    "noted:request:k1",
  );
  // One that asks the viewer is answered on its ordinary card.
  expect(rowCardKey(item, "k1", request({}))).toBe("request:k1");
  // Without a link, or before the request is loaded, the row's own card.
  expect(rowCardKey(item, undefined, request({ asksYou: false }))).toBe(
    "request:k1",
  );
  expect(rowCardKey(item, "k1", undefined)).toBe("request:k1");
  expect(rowCardKey(item, "k2", request({ asksYou: false }))).toBe(
    "request:k1",
  );
});

it("gives a request card that does not wait one action, Gesehen, everywhere", () => {
  const sent: string[] = [];
  const answer = (label: string): CardOption => ({
    label,
    tone: "primary",
    swipe: "right",
    run: async () => void sent.push(label),
  });
  const seen: CardOption = { label: "Gesehen", run: async () => void 0 };
  // An expired recovery under Notiert: its recommended answer was still on it.
  const card = {
    key: "request:k1",
    type: "request",
    at: "2026-12-09T08:00:00Z",
    eyebrow: "Verlorener Lauf",
    title: "Lauf verloren",
    waiting: "@claude-toni",
    question: true,
    options: [answer("Selbst übernehmen"), answer("Abbrechen")],
    replies: [{ label: "Antworten", run: async () => void 0 }],
    items: [{ requestId: "k1", card: "request:k1", role: "blocker" }],
  } as unknown as Card;
  const record = asRecord(card, seen);
  expect(record.options).toEqual([seen]);
  expect(record.replies).toBeUndefined();
  expect(record.waiting).toBeUndefined();
  expect(record.items.every((item) => item.role === "record")).toBe(true);
  // "Alle abhaken" and the row's key run the card's one action.
  expect(keepOf(record)).toBe(seen);
  expect(sent).toEqual([]);
});

it.each(["de", "en"] as const)(
  "presents the handover from its data in %s, independently of who can act",
  (lang) => {
    const t = translator(lang);
    const row = request({ approval: null, to: "ops-mara", decision: null });
    const handoff = {
      ...row,
      question: {
        ...row.question,
        activity: "Check the cue",
        blocker: "Queued",
      },
      handoff: {
        ...(row.handoff as NonNullable<Row["handoff"]>),
        form: "text" as const,
        evidenceNeeded: "Cue sheet",
      },
    };
    const labels = [
      t("webInbox.handoffReason"),
      t("webInbox.handoffRecipient"),
      t("webInbox.handoffRouting"),
      t("webInbox.handoffEvidence"),
    ];
    expect(handoffPresentation(handoff, t)).toMatchObject({
      badge: t("webInbox.eyebrowHandoff"),
      fields: labels.map((name, i) => [
        name,
        ["Check the cue", "@ops-mara", "Queued", "Cue sheet"][i],
      ]),
    });
    for (const pending of [
      { ...handoff, to: null },
      { ...handoff, decision: "once" as const },
      { ...handoff, state: "fallback" as const },
    ]) {
      const shown = handoffPresentation(pending, t);
      expect(shown?.badge).toBe(t("webInbox.handoffLabel"));
      const status =
        pending.state === "fallback"
          ? t("webInbox.deadlinePassed")
          : pending.decision && pending.to
            ? t("webInbox.allowedWaiting", { to: pending.to })
            : "Queued";
      const expected = [
        [labels[0], "Check the cue"],
        ...(pending.to ? [[labels[1], "@ops-mara"]] : []),
        [labels[2], status],
        [labels[3], "Cue sheet"],
      ];
      expect(shown?.lines.slice(0, expected.length)).toEqual(
        expected.map(([label, value]) => `${label} · ${value}`),
      );
    }
    for (const form of ["question", "text"] as const) {
      for (const evidence of [null, "Cue 6"]) {
        const result = {
          ...handoff,
          handoff: { ...handoff.handoff, form },
          answeredAt: "2026-12-01T10:00:00Z",
          answer: "Ready",
          evidence,
        };
        const { lines } = linkedOutcome(result, t, lang);
        expect(lines[0]).toBe(
          t(
            form === "question" ? "inbox.settledReply" : "inbox.handoverResult",
            { answer: "Ready" },
          ),
        );
        expect(lines.slice(1, -1)).toEqual(
          evidence ? [t("webInbox.evidenceLine", { evidence })] : [],
        );
      }
    }
    const credential = {
      ...handoff,
      handoff: { ...handoff.handoff, form: "credential" as const },
      answeredAt: "2026-12-01T10:00:00Z",
      credentialRef: "secret://cue",
    };
    expect(linkedOutcome(credential, t, lang).lines[0]).toBe(
      t("webInbox.credentialLine", { ref: credential.credentialRef }),
    );
    const denied = {
      ...handoff,
      state: "answered" as const,
      answeredBy: "mara",
      answeredAt: "2026-12-01T10:00:00Z",
      decision: "denied" as const,
      answer: "Handover denied.",
    };
    const at = denied.answeredAt;
    const base = { ...handoff, answeredAt: at, answer: "Held" };
    const generated = (
      answer: NonNullable<
        NonNullable<Row["question"]["generatedCopy"]>["answer"]
      >,
    ) => ({ ...base.question, generatedCopy: { answer } });
    const check = (r: Row, status: string) =>
      expect(linkedOutcome(r, t, lang)).toEqual({ status, lines: [] });
    check(
      denied,
      t("inboxWaiting.deniedBy", {
        who: "mara",
        at: formatDate(lang, at, {
          dateStyle: "short",
          timeStyle: "short",
          timeZone: "Europe/Berlin",
        }),
      }),
    );
    check(
      { ...denied, question: generated("standingApprovalRemoved") },
      t("serverInbox.standingApprovalRemoved"),
    );
    check(
      { ...base, handoff: { ...base.handoff, returnedAt: at } },
      t("serverInbox.handoffReturned", { reason: "Held" }),
    );
    check(
      { ...base, stoppedAt: at, question: generated("handoffStopped") },
      t("serverInbox.handoffStopped"),
    );
    check(
      { ...base, closedAt: at, question: generated("requestTaskTrashed") },
      t("inbox.settledClosed"),
    );
    for (const [end, code] of [
      [{ stoppedAt: at }, "handoffStopped"],
      [{ closedAt: at }, "requestTaskTrashed"],
    ] as const) {
      const answer = t(`serverInbox.${code}`);
      const shown = linkedOutcome(
        renderRequestCopy(
          { ...base, ...end, answer, evidence: "Cue sheet" },
          lang,
        ),
        t,
        lang,
      );
      expect(shown.lines.slice(0, 2)).toEqual([
        t("inbox.handoverResult", { answer }),
        t("webInbox.evidenceLine", { evidence: "Cue sheet" }),
      ]);
    }
    const expired = {
      ...handoff,
      state: "fallback" as const,
      deadline: at,
      from: "codex-jonas",
      question: { ...handoff.question, fallback: "Wait" },
    };
    check(expired, t("webInbox.deadlinePassed"));
    check(
      { ...expired, fallbackAt: at },
      t("inbox.settledExpired", {
        agent: expired.from,
        at: formatDate(lang, at, {
          dateStyle: "short",
          timeStyle: "short",
          timeZone: "Europe/Berlin",
        }),
        fallback: "Wait",
      }),
    );
    const reopened = {
      ...handoff,
      question: {
        ...handoff.question,
        generatedCopy: { blocker: "handoffInstallationDisconnected" as const },
      },
    };
    const localized = renderRequestCopy(reopened, lang);
    expect(handoffPresentation(localized, t)?.fields[2][1]).toBe(
      t("serverInbox.handoffInstallationDisconnected"),
    );
    check(localized, t("inbox.linkReadOnly"));
  },
);
