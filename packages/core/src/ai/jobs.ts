import type { AiTierName } from "../db/schema.ts";

export type AiTier = AiTierName;
export type Effort = "low" | "medium" | "high";

/**
 * Every background job that may call a language model, with the tier it
 * needs. Callers name a job, never a model. The tier per job is chosen by
 * measurement (packages/core/eval/ai-eval.ts, results in docs/ai.md): the cheapest tier
 * that does the job well.
 */
export type AiJobSpec = {
  tier: AiTier;
  /** English protocol label for `ai.settings`; UIs render from the `job` id via `serverAi.*`. */
  label: string;
  effort: Effort;
  /** Output cap per call. */
  maxTokens: number;
  /** Why the job is not on the fast tier, when it is not. */
  why?: string;
};

export const aiJobs = {
  "source.extract": {
    tier: "balanced",
    label: "Transcripts and threads to drafts",
    effort: "low",
    maxTokens: 8_000,
    why: "Same tasks found as Haiku, but decisions for the timeline: 2-3 of 3 and 3-4 of 6 against 1 of 3 and 1-2 of 6; faster on 90 minutes (13 s against 28-56 s). About 0.04 USD per 30-minute meeting.",
  },
  "source.voice": {
    tier: "fast",
    label: "Voice memos to task text",
    effort: "low",
    maxTokens: 1_500,
  },
  "agent.chat": {
    tier: "balanced",
    label: "Slack agent",
    effort: "low",
    maxTokens: 4_000,
    why: "Writes on the board over several tool steps. The eval only checks the first tool choice (Haiku and Sonnet both 6 of 6), so the agent stays on Sonnet until a multi-step eval shows Haiku is enough.",
  },
  "agent.authorize": {
    tier: "fast",
    label: "Slack: what the message literally allows",
    effort: "low",
    maxTokens: 1_000,
  },
  "memory.stand": {
    tier: "fast",
    label: "Wiki: refresh page status",
    effort: "low",
    maxTokens: 3_000,
  },
  "memory.merge": {
    tier: "fast",
    label: "Wiki: suggest merges",
    effort: "low",
    maxTokens: 3_000,
  },
  "memory.check": {
    tier: "balanced",
    label: "Wiki: check facts against sources",
    effort: "low",
    maxTokens: 3_000,
    why: "Its proposed correction must quote the deciding source, so it runs on the tier that writes timeline decisions; the fast tier has not been measured on this job.",
  },
  "memory.playbook": {
    tier: "fast",
    label: "Wiki: adopt playbook",
    effort: "low",
    maxTokens: 3_000,
  },
  "memory.intake": {
    tier: "fast",
    label: "Wiki: file existing knowledge",
    effort: "low",
    maxTokens: 4_000,
  },
  "meeting.summary": {
    tier: "fast",
    label: "Meetings: summary",
    effort: "low",
    maxTokens: 2_000,
  },
  "meeting.extract": {
    tier: "balanced",
    label: "Meetings: extract tasks",
    effort: "low",
    maxTokens: 8_000,
    why: "The same work as source.extract.",
  },
  "meeting.match": {
    tier: "fast",
    label: "Meetings: match open tasks",
    effort: "low",
    maxTokens: 2_000,
  },
  "meeting.briefing": {
    tier: "fast",
    label: "Meetings: pre-meeting briefing",
    effort: "low",
    maxTokens: 2_000,
  },
} as const satisfies Record<string, AiJobSpec>;

export type AiJob = keyof typeof aiJobs;
export const jobSpec = (job: AiJob): AiJobSpec => aiJobs[job];
