import { createExtractor, type Extractor } from "../ai/index.ts";
import { aiProvider } from "../ai/provider.ts";
import { problemText } from "../ai/run.ts";
import type { Db } from "../db/index.ts";
import { devExtractor } from "./rehearsal.ts";

/**
 * Every model use of meetings goes through the AI core: the job
 * `meeting.extract` (ai/jobs.ts) picks the tier and the newest model,
 * reserves budget and writes the ledger. Nothing here names a model, a
 * price or a budget.
 *
 * `meeting.extract` is one structured call per meeting (per 60,000-character
 * part of a long one): it summarises (≤3 decisions, ≤2 open questions, the
 * project), extracts tasks with evidence, due date and assignee, and matches
 * them against open tasks and the last meeting's open tasks.
 */
export const meetingJob = "meeting.extract" as const;

/**
 * The extractor for a meeting, or why there is none right now (no key). A
 * test double or a caller's extractor is taken as is. A budget that runs
 * out during the call surfaces as the core's `AiUnavailable`.
 */
export function meetingModel(
  db: Db,
  given?: Extractor,
): { extractor: Extractor } | { reason: string } {
  const extractor = given ?? devExtractor();
  if (extractor) return { extractor };
  if (!aiProvider()) return { reason: problemText.no_key };
  return { extractor: createExtractor(db) };
}
