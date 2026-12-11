/** File types that can be dropped as a transcript. */
export const transcriptExtensions = [".txt", ".md", ".vtt", ".srt"] as const;
export const transcriptAccept = transcriptExtensions.join(",");
/** `source.ingest` accepts at most this many characters. */
export const maxTranscriptLength = 2_000_000;

export function isTranscriptFile(name: string) {
  const lower = name.toLowerCase();
  return transcriptExtensions.some((ext) => lower.endsWith(ext));
}

/**
 * `Weekly 2026-12-07.vtt` → `Weekly 2026-12-07`, whole: `source.ingest`
 * takes a title of any length.
 */
export function titleFromFile(name: string, fallback = "Transkript") {
  const base = name
    .replace(/\.[^.]+$/, "")
    .replace(/[_]+/g, " ")
    .trim();
  return base || fallback;
}

const cueTime =
  /^\s*(?:\d{1,2}:)?\d{1,2}:\d{2}[.,]\d{3}\s*-->\s*(?:\d{1,2}:)?\d{1,2}:\d{2}[.,]\d{3}/;

/**
 * Subtitle files (VTT, SRT) without cue numbers, timestamps and headers, so
 * the extractor reads the conversation only. `<v Name>` voice tags become
 * `Name: `. Consecutive repeats (common in auto captions) collapse.
 */
export function plainTranscript(name: string, text: string) {
  const lower = name.toLowerCase();
  if (!lower.endsWith(".vtt") && !lower.endsWith(".srt")) return text.trim();
  const out: string[] = [];
  let skipBlock = false;
  for (const raw of text.replace(/\r\n?/g, "\n").split("\n")) {
    const line = raw.trim();
    if (!line) {
      skipBlock = false;
      continue;
    }
    if (/^(WEBVTT|NOTE|STYLE|REGION)\b/.test(line)) {
      skipBlock = true;
      continue;
    }
    if (skipBlock || /^\d+$/.test(line) || cueTime.test(line)) continue;
    const spoken = line
      .replace(/^<v(?:\.[^\s>]+)?\s+([^>]+)>/, "$1: ")
      .replace(/<[^>]+>/g, "")
      .trim();
    if (spoken && spoken !== out.at(-1)) out.push(spoken);
  }
  return out.join("\n");
}
