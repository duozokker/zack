import type {
  ExtractionInput,
  ExtractionResult,
  Extractor,
} from "../ai/index.ts";

/**
 * A scripted stand-in for the model in local rehearsals (never in
 * production, never with a key): "Name: text" lines where someone commits
 * ("ich mache …") or is asked ("Mara, kannst du …?") become tasks, lines
 * with "entschieden"/"beschlossen" decisions, other questions open points.
 * It only exists so the full flow can be run and screenshotted without a
 * model; it says nothing about extraction quality.
 */
export function rehearsalExtractor(): Extractor {
  return {
    async extract(input: ExtractionInput): Promise<ExtractionResult> {
      const people = input.meeting?.participants ?? [];
      const handle = (name: string) =>
        people.find(
          (person) =>
            person.name.toLowerCase() === name.toLowerCase() ||
            person.name.toLowerCase().split(/\s+/)[0] === name.toLowerCase(),
        )?.handle;
      const tasks: ExtractionResult["tasks"] = [];
      const decisions: { text: string; evidence: string }[] = [];
      const open: string[] = [];
      for (const raw of input.source.text.split(/\r?\n/)) {
        const line = /^([^:]{1,40}):\s*(.+)$/u.exec(raw.trim());
        if (!line) continue;
        const [, speaker, text] = line;
        const ask =
          /^([A-ZÄÖÜ][\wäöüß]+),\s*(?:kannst|könntest)\s+du\s+(.+?)\?/u.exec(
            text,
          );
        const own =
          /\b[Ii]ch\s+(mache|schicke|kümmere mich um|übernehme|baue|schreibe|prüfe|bereite|kläre|rufe)\s+(.+?)[.!]?$/u.exec(
            text,
          );
        if (ask && handle(ask[1]))
          tasks.push({
            title: sentence(ask[2]),
            assignee: handle(ask[1]),
            evidence: text.slice(0, 180),
            confidence: 0.75,
          });
        else if (own && handle(speaker))
          tasks.push({
            title: sentence(`${own[2]} ${verb(own[1])}`),
            assignee: handle(speaker),
            evidence: text.slice(0, 180),
            confidence: 0.85,
          });
        else if (/entschieden|beschlossen|wir bleiben bei/iu.test(text))
          decisions.push({
            text: sentence(text).slice(0, 160),
            evidence: text.slice(0, 180),
          });
        else if (text.endsWith("?") && !ask) open.push(text.slice(0, 160));
      }
      // The project named most often in the title and text, if any.
      const haystack =
        `${input.source.title ?? ""}\n${input.source.text}`.toLowerCase();
      const named = input.projects
        .map((project) => ({
          slug: project.slug,
          hits:
            haystack.split(project.name.toLowerCase()).length -
            1 +
            (haystack.match(new RegExp(`\\b${project.slug}\\b`, "gu"))
              ?.length ?? 0),
        }))
        .filter((project) => project.hits > 0)
        .sort((a, b) => b.hits - a.hits)[0]?.slug;
      const project = input.project ?? named;
      return {
        tasks: tasks.slice(0, 8),
        timeline: [],
        meeting: {
          ...(project ? { project } : {}),
          decisions: decisions.slice(-3),
          open: open.slice(-2),
        },
      };
    },
  };
}

function verb(word: string) {
  const forms: Record<string, string> = {
    mache: "machen",
    schicke: "schicken",
    "kümmere mich um": "erledigen",
    übernehme: "übernehmen",
    baue: "bauen",
    schreibe: "schreiben",
    prüfe: "prüfen",
    bereite: "vorbereiten",
    kläre: "klären",
    rufe: "anrufen",
  };
  return forms[word] ?? word;
}
function sentence(text: string) {
  const clean = text
    .replace(/\s+(vor|an)$/u, "")
    .replace(/\s+/gu, " ")
    .trim();
  return Array.from(clean.charAt(0).toUpperCase() + clean.slice(1))
    .slice(0, 80)
    .join("");
}

/** The rehearsal stand-in when explicitly asked for in a local run. */
export function devExtractor(env: NodeJS.ProcessEnv = process.env) {
  return env.ZACK_MEETING_REHEARSAL === "1" &&
    env.NODE_ENV !== "production" &&
    !env.ANTHROPIC_API_KEY
    ? rehearsalExtractor()
    : undefined;
}
