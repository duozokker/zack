import {
  type AgentModel,
  type AgentModelReply,
  type AgentModelRequest,
  type Authorizer,
  authorizedWrite,
} from "@zack/core/agent";

// Scripted stand-in for the model in local replays without an API key. It maps a
// few German phrasings to tool calls so the Slack surface can be exercised end to end.
// Its words play the model's answers and read the agent's German tool results:
// they are a development fixture, not interface text (i18n-ignore below).

const say = (text: string): AgentModelReply => ({
  content: [{ type: "text", text, citations: null }],
  stopReason: "end_turn",
});
let counter = 0;
const use = (
  name: string,
  input: Record<string, unknown>,
): AgentModelReply => ({
  content: [
    {
      type: "tool_use",
      id: `toolu_replay_${Date.now()}_${++counter}`,
      name,
      input,
      caller: { type: "direct" },
    },
  ],
  stopReason: "tool_use",
});

function lastUserText(request: AgentModelRequest) {
  const last = request.messages.at(-1);
  if (last?.role !== "user" || typeof last.content === "string")
    return {
      request: "",
      attachments: [] as string[],
      results: [] as string[],
    };
  const results = last.content.flatMap((block) =>
    block.type === "tool_result"
      ? [typeof block.content === "string" ? block.content : ""]
      : [],
  );
  const text = last.content
    .flatMap((block) => (block.type === "text" ? [block.text] : []))
    .join("\n");
  const ask = /<request>\n([\s\S]*?)\n<\/request>/.exec(text)?.[1] ?? "";
  const attachments = [
    ...(/<attachments>\n([\s\S]*?)\n<\/attachments>/.exec(text)?.[1] ?? "")
      .split("\n")
      .flatMap((line) => /^- ([^:]+):/.exec(line)?.[1] ?? []),
  ];
  return { request: ask, attachments, results };
}

function summarize(results: string[]) {
  const first = results[0] ?? "";
  // i18n-ignore
  if (first.startsWith("Wartet auf Klick"))
    return "Das wartet auf deine Bestätigung, siehe Button."; // i18n-ignore
  if (first.startsWith("Entwürfe") || first.startsWith("Entwurf"))
    return "Ich habe Entwürfe angelegt. Übernimm sie unten per Button."; // i18n-ignore
  if (first.startsWith("Keine neuen")) return "Keine neuen Aufgaben gefunden."; // i18n-ignore
  if (first.startsWith("Ausgeführt")) return "Erledigt.";
  try {
    const data = JSON.parse(first);
    if (Array.isArray(data))
      return data.length
        ? data
            .slice(0, 7)
            .map(
              (task: { num: number; title: string; assignee?: string }) =>
                `- Z-${task.num} ${task.title}${task.assignee ? ` (@${task.assignee})` : ""}`,
            )
            .join("\n")
        : "Nichts offen."; // i18n-ignore
    if (data?.docs?.length)
      return `Im Wiki: ${data.docs.map((doc: { title: string; slug: string }) => `${doc.title} (/wiki/${doc.slug})`).join(", ")}`; // i18n-ignore
  } catch {
    // Plain text result.
  }
  return first.slice(0, 200) || "Fertig.";
}

export function replayModel(): AgentModel {
  return {
    async respond(request) {
      const { request: ask, attachments, results } = lastUserText(request);
      if (results.length || request.toolChoice === "none")
        return say(summarize(results));
      const text = ask.trim();
      let match = /aufgabe für @?(\w+)[^:]*:\s*(.+)$/i.exec(text);
      if (match)
        return use("zack_task", {
          action: "create",
          title: match[2].trim(),
          assignee: match[1].toLowerCase(),
        });
      match = /setz(?:e)? z-(\d+) auf erledigt/i.exec(text);
      if (match)
        return use("zack_task", {
          action: "status",
          id: Number(match[1]),
          status: "done",
          note: "Laut Slack erledigt.", // i18n-ignore
        });
      match =
        /(?:wirf|papierkorb|lösch\w*).*z-(\d+)|z-(\d+).*(?:weg|papierkorb)/i.exec(
          text,
        );
      if (match)
        return use("zack_task", {
          action: "status",
          id: Number(match[1] ?? match[2]),
          status: "trash",
        });
      if (/aufgaben|entwürfe/i.test(text) && attachments.length)
        return use("zack_extract", {
          attachment: attachments.includes("thread")
            ? (attachments.find((id) => id !== "thread") ?? "thread")
            : attachments[0],
        });
      match = /offen für @?(\w+)/i.exec(text);
      if (match)
        return use("zack_task", {
          action: "list",
          assignee: match[1].toLowerCase(),
        });
      if (/(?:offen|an)\b.*(?:mich|mir)|meine aufgaben|steht.*an/i.test(text))
        return use("zack_task", { action: "list", mine: true });
      match = /(?:wiki|such\w*).*?\bnach\s+([^?.!]+)/i.exec(text);
      if (match)
        return use("zack_search", {
          action: "search",
          query: match[1].replace(/[?.!]$/, ""),
        });
      return say(
        "Kurz: Frag mich nach deinen Aufgaben oder lass etwas anlegen.", // i18n-ignore
      );
    },
  };
}

/**
 * Scripted stand-in for the authoriser: it reads the person's message alone and
 * authorises the same phrasings the replay model acts on.
 */
export function replayAuthorizer(): Authorizer {
  return {
    async authorize({ request }) {
      const text = request.trim();
      let match = /aufgabe für @?(\w+)[^:]*:\s*(.+)$/i.exec(text);
      if (match)
        return {
          writes: [
            authorizedWrite("task.create", {
              title: match[2].trim(),
              assignee: match[1],
            }),
          ],
        };
      match = /setz(?:e)? z-(\d+) auf erledigt/i.exec(text);
      if (match)
        return {
          writes: [
            authorizedWrite("task.status", {
              task: Number(match[1]),
              status: "done",
            }),
          ],
        };
      match =
        /(?:wirf|papierkorb|lösch\w*).*z-(\d+)|z-(\d+).*(?:weg|papierkorb)/i.exec(
          text,
        );
      if (match)
        return {
          writes: [
            authorizedWrite("task.status", {
              task: Number(match[1] ?? match[2]),
              status: "trash",
            }),
          ],
        };
      return { writes: [] };
    },
  };
}
