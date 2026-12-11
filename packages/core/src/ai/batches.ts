import {
  type ExtractionInput,
  type ExtractionResult,
  type Extractor,
  extractionResultSchema,
} from "./index.ts";

const chunkSize = 60_000;
const overlap = 1_500;

/**
 * Comparable form of a quote or source. A delimiter the model saw escaped
 * (`wrap` writes "‹/data>") counts as the original "</data>".
 */
export function normalizeEvidence(text: string) {
  return text
    .replace(/‹(\s*\/?\s*data\b)/giu, "<$1")
    .toLowerCase()
    .replace(/\s+/gu, " ")
    .trim();
}

export function hasEvidence(normalizedSource: string, quote?: string) {
  const normalized = normalizeEvidence(quote ?? "");
  return normalized.length > 0 && normalizedSource.includes(normalized);
}

function safeBoundary(text: string, index: number) {
  return /[\udc00-\udfff]/u.test(text.charAt(index)) ? index - 1 : index;
}

export async function extractBatches(
  extractor: Extractor,
  input: ExtractionInput,
): Promise<ExtractionResult> {
  const { text } = input.source;
  if (text.length <= chunkSize)
    return extractionResultSchema.parse(await extractor.extract(input));

  const tasks: ExtractionResult["tasks"] = [];
  const ideas: NonNullable<ExtractionResult["ideas"]> = [];
  const timeline = new Map<string, ExtractionResult["timeline"][number]>();
  const wins = new Map<string, NonNullable<ExtractionResult["wins"]>[number]>();
  const statuses = new Map<
    string,
    NonNullable<ExtractionResult["projectStatuses"]>[number]
  >();
  // Meeting summary: decisions from every part (later ones win the limit),
  // open questions from the last part that had any (earlier ones may have
  // been settled later), the project most parts named.
  const decisions: { text: string; evidence: string }[] = [];
  let open: string[] = [];
  const projects = new Map<string, number>();
  let meeting = false;
  for (let start = 0; start < text.length; ) {
    let end = Math.min(start + chunkSize, text.length);
    if (end < text.length) {
      const newline = text.lastIndexOf("\n", end - 1);
      end = newline > end - overlap ? newline + 1 : safeBoundary(text, end);
    }
    const chunk = text.slice(start, end);
    const normalized = normalizeEvidence(chunk);
    const result = extractionResultSchema.parse(
      await extractor.extract({
        ...input,
        source: { ...input.source, text: chunk },
      }),
    );
    tasks.push(
      ...result.tasks.filter((draft) =>
        hasEvidence(normalized, draft.evidence),
      ),
    );
    ideas.push(
      ...(result.ideas ?? []).filter((draft) =>
        hasEvidence(normalized, draft.evidence),
      ),
    );
    for (const entry of result.timeline) {
      if (!hasEvidence(normalized, entry.evidence)) continue;
      timeline.set(
        JSON.stringify([entry.project, normalizeEvidence(entry.title)]),
        entry,
      );
    }
    for (const win of result.wins ?? []) {
      if (!hasEvidence(normalized, win.evidence)) continue;
      const key = normalizeEvidence(win.evidence);
      if (!wins.has(key)) wins.set(key, win);
    }
    for (const status of result.projectStatuses ?? []) {
      if (!hasEvidence(normalized, status.evidence)) continue;
      statuses.set(status.project, status);
    }
    if (result.meeting) {
      meeting = true;
      for (const decision of result.meeting.decisions) {
        if (!hasEvidence(normalized, decision.evidence)) continue;
        const key = normalizeEvidence(decision.text);
        const index = decisions.findIndex(
          (item) => normalizeEvidence(item.text) === key,
        );
        if (index >= 0) decisions.splice(index, 1);
        decisions.push(decision);
      }
      if (result.meeting.open.length) open = result.meeting.open;
      if (result.meeting.project)
        projects.set(
          result.meeting.project,
          (projects.get(result.meeting.project) ?? 0) + 1,
        );
    }
    if (end === text.length) break;
    start = safeBoundary(text, end - overlap);
  }
  tasks.sort((a, b) => (b.confidence ?? 0) - (a.confidence ?? 0));
  ideas.sort((a, b) => (b.confidence ?? 0) - (a.confidence ?? 0));
  const seen = new Set<string>();
  const seenIdeas = new Set<string>();
  return {
    tasks: tasks.filter((task) => {
      const key = normalizeEvidence(task.title);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    }),
    ideas: ideas.filter((idea) => {
      const key = normalizeEvidence(idea.title);
      if (seenIdeas.has(key)) return false;
      seenIdeas.add(key);
      return true;
    }),
    timeline: [...timeline.values()],
    wins: [...wins.values()].slice(0, 5),
    projectStatuses: [...statuses.values()],
    ...(meeting
      ? {
          meeting: {
            ...(projects.size
              ? { project: [...projects].sort((a, b) => b[1] - a[1])[0][0] }
              : {}),
            decisions: decisions.slice(-3),
            open: open.slice(0, 2),
          },
        }
      : {}),
  };
}
