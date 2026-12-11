import { taskRule } from "@zack/core/rules";

export type StandingIdentity = { url: string; handle: string; person?: string };

export const standingVersion = 2;
const begin = "<!-- zack:begin";
const end = "<!-- zack:end -->";
export const cursorHeader =
  "---\ndescription: Zack workspace instructions\nalwaysApply: true\n---\n\n";

function inline(value: string, budget: number) {
  let text = "";
  for (const char of value.replace(/[\p{C}<>`@]/gu, "").replace(/\s+/gu, " ")) {
    if (Buffer.byteLength(text + char) > budget) break;
    text += char;
  }
  return text;
}

export function standingBlock({ url, handle, person }: StandingIdentity) {
  const identity = person ? `, an agent of ${inline(person, 100)}` : "";
  return `${begin} v${standingVersion} -->
## Zack, this team's shared brain

You are connected to Zack (${inline(url, 240)}) as @${inline(handle, 64)}${identity}. The team's people and agents work from its tasks, decisions, wiki, meetings and contacts. You and whoever comes next start each session without memory; what is in Zack carries over.

- Before answering or acting about the team, its projects, customers, people or earlier decisions, look them up with \`zack search "<words>"\`.
- ${taskRule} Putting things into Zack needs none. If only a person can decide or act, ask them through Zack; keep working.
- Before finishing, record decisions, corrections and facts the next person needs where they already belong in Zack. Local memory is for this machine.
- Give helpers the task ref; they report findings to you for write-back. Keep secrets out. The person you work with decides.

Use the Zack manual injected at session start, or run \`zack prime\`.
${end}
`;
}

export function findStandingBlock(text: string) {
  const pattern =
    /^<!-- zack:begin v(\d+)(?: · [^\r\n]*)? -->\r?\n[\s\S]*?^<!-- zack:end -->\r?\n?/m;
  const bom = Number(text.startsWith("\uFEFF"));
  const match = pattern.exec(text.slice(bom));
  const markerCount = [...text.matchAll(/<!--\s*zack:(?:begin|end)\b/g)].length;
  if (!markerCount) return { state: "missing" } as const;
  if (!match || markerCount !== 2) return { state: "damaged" } as const;
  return {
    state: "present",
    version: Number(match[1]),
    offset: match.index + bom,
    text: match[0],
  } as const;
}

/** An agent's manual, unless the prime was scoped and carries a brief. */
export function manualText(value: unknown): string | undefined {
  if (
    value &&
    typeof value === "object" &&
    "manual" in value &&
    typeof value.manual === "string" &&
    !("brief" in value)
  )
    return value.manual;
}
