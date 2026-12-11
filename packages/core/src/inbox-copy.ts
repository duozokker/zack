import { formatDayMonthYear, type Language, t } from "@zack/i18n";
import type { Access } from "./access.ts";
import type {
  MemoryDigestLine,
  MemoryDigestLineData,
  Question,
  request,
} from "./db/schema.ts";

export type KeyEndedData = {
  bundle: string;
  personal: boolean;
  fetched: string[];
  forOwner: boolean;
  requesterKind: "human" | "agent" | null;
  requesterHandle: string | null;
  requesterName: string | null;
  personName: string | null;
  ownerName: string | null;
};

export type AgentConnectedData =
  | {
      kind: "connected";
      actorName: string;
      harness: string;
      agentHandle: string;
      level: Access;
    }
  | { kind: "reused_pairing"; agentHandle: string | null };

export type TimeBudgetData = {
  projectName: string;
  unit: "hours" | "money";
  period: string;
  threshold: number;
  usedValue: number;
  limitValue: number;
  percent: number;
  currency: string;
};

export type TimeRunawayData = {
  reason: "cutoff" | "long_run" | "both" | "long";
  cutoffTime: string | null;
  elapsedMinutes: number;
  label?: string;
  since?: string;
};

export type NoticeEntry =
  | { kind: "ai_budget_hard"; spentMicros: number; budgetCents: number }
  | { kind: "ai_budget_soft"; spentMicros: number; budgetCents: number }
  | {
      kind: "ai_tier_changed";
      tier: "fast" | "balanced" | "deep";
      model: string;
      previous: string;
    }
  | { kind: "fact_checks_waiting"; count: number; hasWorker: boolean }
  | { kind: "text"; text: string };

const aiTierKeys = {
  fast: "serverAi.tierFast",
  balanced: "serverAi.tierBalanced",
  deep: "serverAi.tierDeep",
} as const;

const accessTitleKeys: Record<
  Access,
  | "webAccess.levelReadTitle"
  | "webAccess.levelWorkTitle"
  | "webAccess.levelAdminTitle"
> = {
  read: "webAccess.levelReadTitle",
  work: "webAccess.levelWorkTitle",
  admin: "webAccess.levelAdminTitle",
};

export function formatAiDollars(micros: number, language: Language) {
  const amount = (micros / 1_000_000).toFixed(2);
  return language === "de" ? `${amount.replace(".", ",")} $` : `$${amount}`;
}

export function formatBudgetValue(
  unit: "hours" | "money",
  value: number,
  currency: string,
  language: Language,
) {
  if (unit === "hours") {
    const raw = (value / 3600).toFixed(1);
    const hours = language === "de" ? raw.replace(".", ",") : raw;
    return t(language, "serverInbox.budgetHoursValue", { hours });
  }
  return new Intl.NumberFormat(language === "de" ? "de-DE" : "en-GB", {
    style: "currency",
    currency,
  }).format(value / 100);
}

export function formatKeyEnded(data: KeyEndedData, language: Language) {
  const collection = data.personal
    ? t(language, "serverInbox.keyOwnKeys")
    : t(language, "serverInbox.keyBundleQuoted", { name: data.bundle });
  const list = t(language, "serverInbox.keyList", {
    names: data.fetched.join(", "),
    collection,
  });
  const title =
    data.requesterKind !== "agent"
      ? t(language, "serverInbox.keyEndedTitlePerson", {
          who: data.requesterName ?? t(language, "serverInbox.keySomeone"),
          list,
        })
      : !data.forOwner
        ? t(language, "serverInbox.keyEndedTitleOwnAgent", {
            handle: data.requesterHandle ?? "",
            list,
          })
        : t(language, "serverInbox.keyEndedTitleOtherAgent", {
            handle: data.requesterHandle ?? "",
            person: data.personName ?? t(language, "serverInbox.keySomeone"),
            list,
          });
  const detail = data.forOwner
    ? t(language, "serverInbox.keyEndedDetailOwner", { list })
    : t(language, "serverInbox.keyEndedDetailPerson", {
        list,
        owner: data.ownerName ?? t(language, "serverInbox.keyCollectionOwner"),
      });
  return { title, detail };
}

export function formatAgentConnected(
  data: AgentConnectedData,
  language: Language,
) {
  if (data.kind === "reused_pairing") {
    return data.agentHandle
      ? t(language, "serverInbox.pairingReusedAgent", {
          handle: data.agentHandle,
        })
      : t(language, "serverInbox.pairingReused");
  }
  return t(language, "serverInbox.agentConnected", {
    actor: data.actorName,
    harness: data.harness,
    handle: data.agentHandle,
    level: t(language, accessTitleKeys[data.level]),
  });
}

export function formatTimeBudget(data: TimeBudgetData, language: Language) {
  const period =
    data.period === "total"
      ? t(language, "serverInbox.budgetPeriodTotal")
      : t(language, "serverInbox.budgetPeriodMonthly", { period: data.period });
  const unit =
    data.unit === "hours"
      ? t(language, "serverInbox.budgetUnitHours")
      : t(language, "serverInbox.budgetUnitMoney");
  const used = formatBudgetValue(
    data.unit,
    data.usedValue,
    data.currency,
    language,
  );
  const limit = formatBudgetValue(
    data.unit,
    data.limitValue,
    data.currency,
    language,
  );
  const title =
    data.threshold >= 100
      ? t(language, "serverInbox.budgetExhausted", {
          project: data.projectName,
          unit,
          percent: data.percent,
        })
      : t(language, "serverInbox.budgetReached", {
          project: data.projectName,
          threshold: data.threshold,
          period,
        });
  const body = t(language, "serverPush.timeBudgetBody", {
    used,
    limit,
    period,
  });
  return { title, body };
}

export function formatTimeRunaway(data: TimeRunawayData, language: Language) {
  const title =
    data.reason === "cutoff"
      ? t(language, "serverInbox.runawayCutoffTitle", {
          time: data.cutoffTime ?? "",
        })
      : t(language, "serverInbox.runawayLongTitle");
  const label = data.label || t(language, "serverPush.timerFallbackLabel");
  const body =
    data.reason === "cutoff"
      ? t(language, "serverPush.timeRunawayCutoffBody", {
          label,
          since: data.since ?? "",
        })
      : t(language, "serverPush.timeRunawayLongBody", {
          label,
          hours: Math.floor(data.elapsedMinutes / 60),
        });
  return { title, body };
}

export function formatMeetingAddendum(title: string, language: Language) {
  return t(language, "serverInbox.meetingAddendum", { title });
}

export function formatDocEdited(
  handle: string,
  title: string,
  language: Language,
) {
  return t(language, "serverInbox.docEdited", { handle, title });
}

export function formatRequestWithdrawn(
  data: { question: string; by: string; reason: string },
  language: Language,
) {
  return t(language, "serverInbox.requestWithdrawn", data);
}

export function formatDigestTitle(count: number, language: Language) {
  return t(language, "serverInbox.digestTitle", { count });
}

export function formatDigestLineData(
  data: MemoryDigestLineData,
  language: Language,
) {
  switch (data.kind) {
    case "doc_correction":
      return t(language, "serverInbox.digestCorrection", {
        title: data.title,
        source: data.source,
      });
    case "doc_merge":
      return t(language, "serverInbox.digestMerge", {
        title: data.title,
        author: data.author,
      });
    case "doc_stand":
      return t(language, "serverInbox.digestStand", {
        title: data.title,
        author: data.author,
      });
    case "doc_draft":
      return t(language, "serverInbox.digestDraft", {
        title: data.title,
        author: data.author,
      });
    case "stale_doc":
      return t(language, "serverInbox.digestStale", {
        title: data.title,
        days: data.days,
      });
    case "fact_flag":
      return t(language, "serverInbox.digestFactFlag", {
        title: data.title,
        flag: data.flag,
      });
    case "dormant_project":
      return t(language, "serverInbox.digestDormant", {
        name: data.name,
        days: data.days,
      });
    case "broken_links":
      return t(language, "serverInbox.digestBrokenLinks", {
        count: data.count,
        doc: data.doc,
      });
    case "task_duplicates": {
      const pairs = data.pairs
        .map((pair) => t(language, "serverInbox.digestDuplicatePair", pair))
        .join(", ");
      return data.more > 0
        ? t(language, "serverInbox.digestDuplicatesMore", {
            pairs,
            more: data.more,
          })
        : t(language, "serverInbox.digestDuplicates", { pairs });
    }
    case "more":
      return t(language, "serverInbox.digestOverflow", { count: data.count });
  }
}

export function formatNoticeEntry(entry: NoticeEntry, language: Language) {
  switch (entry.kind) {
    case "ai_budget_hard":
      return t(language, "serverInbox.aiBudgetHard", {
        spent: formatAiDollars(entry.spentMicros, language),
        limit: formatAiDollars(entry.budgetCents * 10_000, language),
      });
    case "ai_budget_soft":
      return t(language, "serverInbox.aiBudgetSoft", {
        spent: formatAiDollars(entry.spentMicros, language),
        limit: formatAiDollars(entry.budgetCents * 10_000, language),
      });
    case "ai_tier_changed":
      return t(language, "serverAi.noticeTierChanged", {
        model: entry.model,
        tier: t(language, aiTierKeys[entry.tier]),
        previous: entry.previous,
      });
    case "fact_checks_waiting":
      return t(
        language,
        entry.hasWorker
          ? "serverInbox.factChecksWaitingOverflow"
          : "serverInbox.factChecksWaitingNoWorker",
        { count: entry.count },
      );
    case "text":
      return entry.text;
  }
}

function asObject(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

/**
 * Renders server-generated Inbox copy in the viewer's language at read time.
 * User-written titles and older rows without structured metadata stay intact.
 */
export function localizeInboxRow<
  Row extends {
    kind: string;
    title: string | null;
    meta: Record<string, unknown> | null;
    digestLines: MemoryDigestLine[] | null;
    digestSummary: string | null;
  },
>(
  row: Row,
  language: Language,
  /** A week card's week and the person whose week it is. */
  week?: { week: string | null; name: string | null },
): Row & { meetingLate: boolean } {
  const meta = asObject(row.meta);
  const meetingLate =
    row.kind === "meeting" &&
    Boolean(meta?.late === true || row.title?.startsWith("Nachtrag"));

  if (row.kind === "meeting" && meetingLate) {
    const baseTitle =
      typeof meta?.meetingTitle === "string"
        ? meta.meetingTitle
        : (row.title ?? "").replace(/^(?:Nachtrag|Addendum):\s*/, "");
    return {
      ...row,
      meetingLate,
      title: formatMeetingAddendum(baseTitle, language),
    };
  }

  if (
    row.kind === "key_ended" &&
    meta &&
    typeof meta.bundle === "string" &&
    Array.isArray(meta.fetched) &&
    typeof meta.forOwner === "boolean" &&
    typeof meta.personal === "boolean"
  ) {
    const rendered = formatKeyEnded(
      {
        bundle: meta.bundle,
        personal: meta.personal,
        fetched: meta.fetched.map(String),
        forOwner: meta.forOwner,
        requesterKind:
          meta.requesterKind === "agent" || meta.requesterKind === "human"
            ? meta.requesterKind
            : null,
        requesterHandle:
          typeof meta.requesterHandle === "string"
            ? meta.requesterHandle
            : null,
        requesterName:
          typeof meta.requesterName === "string" ? meta.requesterName : null,
        personName:
          typeof meta.personName === "string" ? meta.personName : null,
        ownerName: typeof meta.ownerName === "string" ? meta.ownerName : null,
      },
      language,
    );
    return {
      ...row,
      meetingLate,
      title: rendered.title,
      meta: { ...meta, detail: rendered.detail },
    };
  }

  if (row.kind === "agent_connected" && meta) {
    if (
      meta.kind === "connected" &&
      typeof meta.actorName === "string" &&
      typeof meta.harness === "string" &&
      typeof meta.agentHandle === "string" &&
      (meta.level === "read" || meta.level === "work" || meta.level === "admin")
    ) {
      return {
        ...row,
        meetingLate,
        title: formatAgentConnected(
          {
            kind: "connected",
            actorName: meta.actorName,
            harness: meta.harness,
            agentHandle: meta.agentHandle,
            level: meta.level,
          },
          language,
        ),
      };
    }
    if (meta.kind === "reused_pairing") {
      return {
        ...row,
        meetingLate,
        title: formatAgentConnected(
          {
            kind: "reused_pairing",
            agentHandle:
              typeof meta.agentHandle === "string" ? meta.agentHandle : null,
          },
          language,
        ),
      };
    }
  }

  // Week cards keep their stored title; it is worded here, older rows too.
  if (row.kind === "time_submitted" && week?.name)
    return {
      ...row,
      meetingLate,
      title: t(language, "serverInbox.timeWeekApproveTitle", {
        name: week.name,
      }),
    };
  if (row.kind === "time_rejected" && week?.week)
    return {
      ...row,
      meetingLate,
      title: t(language, "serverInbox.timeWeekRejectedTitle", {
        week: formatDayMonthYear(language, `${week.week}T12:00:00Z`),
      }),
    };

  if (
    row.kind === "time_budget" &&
    meta &&
    typeof meta.projectName === "string" &&
    (meta.unit === "hours" || meta.unit === "money") &&
    typeof meta.period === "string" &&
    typeof meta.threshold === "number" &&
    typeof meta.usedValue === "number" &&
    typeof meta.limitValue === "number" &&
    typeof meta.percent === "number" &&
    typeof meta.currency === "string"
  ) {
    const rendered = formatTimeBudget(
      {
        projectName: meta.projectName,
        unit: meta.unit,
        period: meta.period,
        threshold: meta.threshold,
        usedValue: meta.usedValue,
        limitValue: meta.limitValue,
        percent: meta.percent,
        currency: meta.currency,
      },
      language,
    );
    return { ...row, meetingLate, title: rendered.title };
  }

  if (
    row.kind === "time_runaway" &&
    meta &&
    (meta.reason === "cutoff" || meta.reason === "long") &&
    typeof meta.cutoffTime === "string" &&
    typeof meta.elapsedMinutes === "number"
  ) {
    const rendered = formatTimeRunaway(
      {
        reason: meta.reason,
        cutoffTime: meta.cutoffTime,
        elapsedMinutes: meta.elapsedMinutes,
      },
      language,
    );
    return { ...row, meetingLate, title: rendered.title };
  }

  if (
    row.kind === "doc_change" &&
    meta &&
    typeof meta.agent === "string" &&
    typeof meta.docTitle === "string"
  ) {
    return {
      ...row,
      meetingLate,
      title: formatDocEdited(meta.agent, meta.docTitle, language),
    };
  }

  if (row.kind === "notice" && meta && Array.isArray(meta.notices)) {
    const entries = meta.notices as NoticeEntry[];
    if (entries.length) {
      return {
        ...row,
        meetingLate,
        title: entries
          .map((entry) => formatNoticeEntry(entry, language))
          .join(" "),
      };
    }
  }

  if (row.kind === "request" && meta) {
    const withdrawn = asObject(meta.withdrawn);
    if (
      withdrawn &&
      typeof withdrawn.question === "string" &&
      typeof withdrawn.by === "string" &&
      typeof withdrawn.reason === "string"
    ) {
      return {
        ...row,
        meetingLate,
        title: formatRequestWithdrawn(
          {
            question: withdrawn.question,
            by: withdrawn.by,
            reason: withdrawn.reason,
          },
          language,
        ),
      };
    }
  }

  if (
    row.kind === "memory_digest" &&
    row.digestLines &&
    row.digestLines.some((line) => line.data)
  ) {
    const digestLines = row.digestLines.map((line) =>
      line.data
        ? { ...line, label: formatDigestLineData(line.data, language) }
        : line,
    );
    const shownCount = digestLines.filter(
      (line) => line.kind !== "more",
    ).length;
    return {
      ...row,
      meetingLate,
      title: formatDigestTitle(shownCount, language),
      digestLines,
      digestSummary: digestLines.map((line) => `• ${line.label}`).join("\n"),
    };
  }

  return { ...row, meetingLate };
}

export type RequestCopy = {
  activity?:
    | "promptActivity"
    | "approvalActivity"
    | "actionActivity"
    | "clarifyActivity";
  fallback?:
    | "recoveryFallback"
    | "promptFallback"
    | "handoffFallback"
    | "approvalFallback"
    | "actionFallback"
    | "clarifyFallback";
  blocker?:
    | "recoveryBlocker"
    | "handoffDeadlineExpired"
    | "handoffNoAgent"
    | "handoffInstallationDisconnected"
    | "handoffAgentOffline"
    | "handoffAgentCanTakeOver"
    | "handoffWaitingAgent"
    | "handoffReturned";
  answer?:
    | "handoffDenied"
    | "handoffPrivateChannel"
    | "handoffStopped"
    | "standingApprovalRemoved"
    | "requestTaskTrashed";
};

type RequestCopyRow = Pick<
  typeof request.$inferSelect,
  | "question"
  | "answer"
  | "handoff"
  | "recoveryRunId"
  | "prompt"
  | "approval"
  | "action"
  | "clarify"
  | "decision"
  | "answeredAt"
  | "evidence"
  | "secretRef"
  | "stoppedAt"
  | "closedAt"
>;

function requestBlockerText(
  code: NonNullable<RequestCopy["blocker"]>,
  language: Language,
  capability: string,
  reason: string,
) {
  switch (code) {
    case "handoffNoAgent":
      return t(language, "serverInbox.handoffNoAgent", { capability });
    case "handoffReturned":
      return t(language, "serverInbox.handoffReturned", { reason });
    default:
      return t(language, `serverInbox.${code}`);
  }
}

/** Resolves legacy rows whose generated copy was stored as a translated sentence. */
function legacyRequestCopy(row: RequestCopyRow): RequestCopy {
  const matches = (
    value: string | null,
    code: NonNullable<RequestCopy["activity" | "fallback" | "answer"]>,
  ) =>
    value === t("en", `serverInbox.${code}`) ||
    value === t("de", `serverInbox.${code}`);
  const prompt = row.prompt
    ? "prompt"
    : row.action
      ? "action"
      : row.clarify
        ? "clarify"
        : row.approval
          ? "approval"
          : null;
  const activity = prompt ? (`${prompt}Activity` as const) : undefined;
  const fallback = prompt
    ? (`${prompt}Fallback` as const)
    : row.handoff
      ? "handoffFallback"
      : row.recoveryRunId
        ? "recoveryFallback"
        : undefined;
  const answerCandidates: NonNullable<RequestCopy["answer"]>[] = [];
  if (row.decision === "denied")
    answerCandidates.push("handoffDenied", "standingApprovalRemoved");
  const delivered = !!(row.evidence || row.secretRef);
  if (!delivered && row.stoppedAt && row.stoppedAt === row.answeredAt)
    answerCandidates.push("handoffStopped");
  if (!delivered && row.closedAt && row.closedAt === row.answeredAt)
    answerCandidates.push("requestTaskTrashed");
  if (row.handoff?.returnedAt && row.handoff.form === "credential")
    answerCandidates.push("handoffPrivateChannel");
  const answer = answerCandidates.find((code) => matches(row.answer, code));
  // Exact German template saved before generatedCopy and the glossary update.
  const legacyNoAgent = (tag: string) =>
    `Kein Agent hat ${tag} übernommen. Antworte selbst oder starte einen Agenten.`;
  const blockers = [
    "handoffDeadlineExpired",
    "handoffNoAgent",
    "handoffInstallationDisconnected",
    "handoffAgentOffline",
    "handoffAgentCanTakeOver",
    "handoffWaitingAgent",
    "handoffReturned",
  ] as const;
  const blocker =
    row.handoff &&
    blockers.find((code) =>
      (["en", "de"] as const).some((language) => {
        const reason =
          answer === "handoffPrivateChannel"
            ? t(language, "serverInbox.handoffPrivateChannel")
            : (row.answer ?? "");
        return (
          (code === "handoffNoAgent" &&
            (row.question.blocker ===
              legacyNoAgent(row.handoff?.capability ?? "") ||
              (row.handoff?.capability === null &&
                [
                  legacyNoAgent("null"),
                  requestBlockerText(code, "de", "null", ""),
                ].includes(row.question.blocker)))) ||
          row.question.blocker ===
            requestBlockerText(
              code,
              language,
              row.handoff?.capability ?? "",
              reason,
            )
        );
      }),
    );
  return {
    activity:
      activity && matches(row.question.activity, activity)
        ? activity
        : undefined,
    fallback:
      fallback && matches(row.question.fallback, fallback)
        ? fallback
        : undefined,
    blocker: blocker || undefined,
    answer,
  };
}

export function requestOptionLabel(
  recoveryRunId: string | null,
  option: string,
  language: Language,
) {
  return recoveryRunId &&
    (option === t("de", "serverInbox.recoveryTakeOverSelf") ||
      option === t("en", "serverInbox.recoveryTakeOverSelf"))
    ? t(language, "serverInbox.recoveryTakeOverSelf")
    : option;
}

export function renderRequestCopy<T extends RequestCopyRow>(
  row: T,
  language: Language,
): T {
  const q: Question = row.question;
  const copy = q.generatedCopy ?? legacyRequestCopy(row);
  const answer = copy.answer
    ? t(language, `serverInbox.${copy.answer}`)
    : row.answer;
  return {
    ...row,
    answer,
    question: {
      ...q,
      generatedCopy:
        q.generatedCopy ??
        (Object.values(copy).some(Boolean) ? copy : undefined),
      question: row.recoveryRunId
        ? t(language, "serverInbox.recoveryQuestion")
        : q.question,
      activity: copy.activity
        ? t(language, `serverInbox.${copy.activity}`)
        : q.activity,
      fallback: copy.fallback
        ? t(language, `serverInbox.${copy.fallback}`)
        : q.fallback,
      blocker: copy.blocker
        ? requestBlockerText(
            copy.blocker,
            language,
            row.handoff?.capability ?? "",
            answer ?? "",
          )
        : q.blocker,
    },
  };
}

type SshApprovalRow = {
  question: Question;
  approval: {
    resource?: string;
    payload?: {
      target: string;
      values: { name: string; value: string | number | boolean }[];
    };
  } | null;
};

/**
 * An SSH key approval (`key.ssh-register`) worded for the person reading it.
 * The stored request and its bound payload keep the text they were written
 * with; only what is drawn changes (`target`, the `pruefung` instruction, the
 * activity and the fallback). Agents read the stored text (`request.list`).
 */
export function renderSshApproval<T extends SshApprovalRow>(
  row: T,
  language: Language,
): T {
  const approval = row.approval;
  if (approval?.resource !== "ssh" || !approval.payload) return row;
  const person = approval.payload.values.find((v) => v.name === "person");
  const target = t(language, "serverInbox.keyApprovalTarget", {
    target: `SSH @${person?.value ?? ""}`,
  });
  const check = t(language, "serverInbox.sshFingerprintCheck");
  return {
    ...row,
    approval: {
      ...approval,
      payload: {
        ...approval.payload,
        target,
        values: approval.payload.values.map((value) =>
          value.name === "pruefung"
            ? { name: t(language, "serverInbox.sshCheckName"), value: check }
            : value,
        ),
      },
    },
    question: {
      ...row.question,
      question: target,
      activity: check,
      fallback: t(language, "serverInbox.keyApprovalFallback"),
    },
  };
}
