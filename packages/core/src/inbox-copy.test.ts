import { describe, expect, it } from "vitest";
import {
  formatAgentConnected,
  formatKeyEnded,
  formatTimeBudget,
  formatTimeRunaway,
  localizeInboxRow,
  renderSshApproval,
} from "./inbox-copy.ts";
import { portfolioChangePreview } from "./ops/portfolio-fields.ts";

const base = {
  title: null as string | null,
  meta: null as Record<string, unknown> | null,
  digestLines: null,
  digestSummary: null as string | null,
};

describe("server inbox copy", () => {
  it("sets meetingLate from meta.late or legacy Nachtrag prefix and localizes title", () => {
    const structured = {
      ...base,
      kind: "meeting",
      title: "Addendum: Weekly sync",
      meta: { late: true, meetingTitle: "Weekly sync" },
    };
    expect(localizeInboxRow(structured, "en")).toMatchObject({
      meetingLate: true,
      title: "Addendum: Weekly sync",
    });
    expect(localizeInboxRow(structured, "de")).toMatchObject({
      meetingLate: true,
      title: "Nachtrag: Weekly sync",
    });

    const legacy = {
      ...base,
      kind: "meeting",
      title: "Nachtrag: Weekly sync",
      meta: null,
    };
    expect(localizeInboxRow(legacy, "en")).toMatchObject({
      meetingLate: true,
      title: "Addendum: Weekly sync",
    });

    const normal = {
      ...base,
      kind: "meeting",
      title: "Weekly sync",
      meta: { meetingTitle: "Weekly sync" },
    };
    expect(localizeInboxRow(normal, "en")).toMatchObject({
      meetingLate: false,
      title: "Weekly sync",
    });
  });

  it("renders key rotation reminders in both languages", () => {
    const data = {
      bundle: "prod",
      personal: false,
      fetched: ["API_KEY"],
      forOwner: true,
      requesterKind: "agent" as const,
      requesterHandle: "coder",
      requesterName: "Coder",
      personName: "Toni Hartwig",
      ownerName: "Toni Hartwig",
    };
    expect(formatKeyEnded(data, "en")).toEqual({
      title:
        "@coder (Toni Hartwig’s agent) access to API_KEY from “prod” ended",
      detail:
        "Rotate at the provider: API_KEY from “prod”. Fetched values keep working until you change them there.",
    });
    expect(formatKeyEnded(data, "de")).toEqual({
      title:
        "Zugriff von @coder (Agent von Toni Hartwig) auf API_KEY aus „prod“ beendet",
      detail:
        "Beim Anbieter wechseln: API_KEY aus „prod“. Abgerufene Werte funktionieren weiter, bis du sie dort änderst.",
    });
  });

  it("renders agent connection and reused pairing notices in both languages", () => {
    const connected = {
      kind: "connected" as const,
      actorName: "Toni Hartwig",
      harness: "Claude Code",
      agentHandle: "toni-agent",
      level: "work" as const,
    };
    expect(formatAgentConnected(connected, "en")).toBe(
      "Toni Hartwig connected Claude Code as @toni-agent · Collaborate",
    );
    expect(formatAgentConnected(connected, "de")).toBe(
      "Toni Hartwig hat Claude Code als @toni-agent verbunden · Mitarbeiten",
    );
    expect(
      formatAgentConnected(
        { kind: "reused_pairing", agentHandle: "toni-agent" },
        "en",
      ),
    ).toContain("@toni-agent has been disconnected");
  });

  it("renders time budgets and runaway timers in both languages", () => {
    const budget = {
      projectName: "Atlas",
      unit: "hours" as const,
      period: "2026-12",
      threshold: 90,
      usedValue: 9 * 3600,
      limitValue: 10 * 3600,
      percent: 90,
      currency: "EUR",
    };
    expect(formatTimeBudget(budget, "en")).toEqual({
      title: "Atlas: 90% of monthly budget 2026-12 reached",
      body: "9.0 h of 10.0 h (monthly budget 2026-12)",
    });
    expect(formatTimeBudget(budget, "de")).toEqual({
      title: "Atlas: 90 % vom Monatsbudget 2026-12 erreicht",
      body: "9,0 Std. von 10,0 Std. (Monatsbudget 2026-12)",
    });

    const runaway = {
      reason: "cutoff" as const,
      cutoffTime: "19:00",
      elapsedMinutes: 180,
      label: "Atlas",
      since: "16:00",
    };
    expect(formatTimeRunaway(runaway, "en")).toEqual({
      title: "Timer running past 19:00",
      body: "Atlas has been running since 16:00. Keep, trim or discard?",
    });
    expect(formatTimeRunaway(runaway, "de")).toEqual({
      title: "Timer läuft über 19:00 Uhr",
      body: "Atlas läuft seit 16:00 Uhr. Behalten, abschneiden oder verwerfen?",
    });
  });

  it("renders memory digests, AI notices, doc edits and portfolio previews in viewer language", () => {
    const digest = localizeInboxRow(
      {
        ...base,
        kind: "memory_digest",
        title: "Gedächtnis: 1 Punkt für dich",
        digestLines: [
          {
            id: "stale_doc:guide",
            kind: "stale_doc",
            label: "Stimmt „Guide“ noch? Zuletzt bestätigt vor 12 Tagen.",
            data: { kind: "stale_doc", title: "Guide", days: 12 },
            ref: "guide",
            actionId: "guide",
          },
        ],
        digestSummary: "• Stimmt „Guide“ noch?",
      },
      "en",
    );
    expect(digest.title).toBe("Memory: 1 item for you");
    expect(digest.digestLines?.[0]?.label).toBe(
      "Is “Guide” still accurate? Last confirmed 12 days ago.",
    );

    const notice = localizeInboxRow(
      {
        ...base,
        kind: "notice",
        title: "old",
        meta: {
          notices: [
            {
              kind: "ai_budget_soft",
              spentMicros: 8_500_000,
              budgetCents: 1000,
            },
          ],
        },
      },
      "en",
    );
    expect(notice.title).toContain("$8.50 of $10.00");

    expect(
      portfolioChangePreview({ title: "New", pinned: true, notes: "" }, "en"),
    ).toBe("Title: New\n\nPinned: Yes\n\nNotes: Clear");
    expect(
      portfolioChangePreview({ title: "New", pinned: true, notes: "" }, "de"),
    ).toBe("Titel: New\n\nAngeheftet: Ja\n\nNotizen: Leeren");
  });
});

describe("renderSshApproval", () => {
  const stored = "Fingerabdruck über einen zweiten Kanal vergleichen.";
  const row = {
    question: {
      question: "Schlüssel: SSH @toni",
      activity: stored,
      blocker: "",
      options: [],
      recommended: "",
      reason: "",
      fallback: "Keine Freigabe.",
    },
    approval: {
      resource: "ssh",
      payload: {
        kind: "other",
        target: "Schlüssel: SSH @toni",
        values: [
          { name: "fingerprint", value: "SHA256:abc" },
          { name: "person", value: "toni" },
          { name: "pruefung", value: stored },
        ],
      },
    },
  };

  it("words a stored SSH approval for an English reader", () => {
    const en = renderSshApproval(row, "en");
    expect(en.approval.payload.target).toBe("Key: SSH @toni");
    expect(en.question).toMatchObject({
      question: "Key: SSH @toni",
      activity: "Compare the fingerprint over a second channel.",
      fallback: "Not approved.",
    });
    expect(en.approval.payload.values).toEqual([
      { name: "fingerprint", value: "SHA256:abc" },
      { name: "person", value: "toni" },
      {
        name: "check",
        value: "Compare the fingerprint over a second channel.",
      },
    ]);
  });

  it("keeps the German as it was stored and leaves other approvals alone", () => {
    expect(renderSshApproval(row, "de")).toEqual(row);
    const other = {
      ...row,
      approval: { ...row.approval, resource: undefined },
    };
    expect(renderSshApproval(other, "en")).toBe(other);
  });
});
