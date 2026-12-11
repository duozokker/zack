import { zodOutputFormat } from "@anthropic-ai/sdk/helpers/zod";
import { z } from "zod";
import { dataRule } from "../ai/run.ts";
import type { AgentModel } from "./model.ts";

const classification = z.strictObject({
  kind: z.enum(["answer", "follow_up"]),
});
const outputFormat = zodOutputFormat(classification);

const instructions = `Classify a person's Slack reply to the request in the supplied data.
"answer": the reply gives a decision or a concrete instruction that lets the requester proceed.
"follow_up": a question, comment, unrelated message, or ambiguous reply that does not settle the request.
Interpret meaning in context. A question mark does not make an instruction a question back.
Classify the reply as written. Do not select or translate any options. If uncertain, use follow_up.
${dataRule}`;

type ReplyData = {
  question: string;
  options: string[];
  recommended: string;
  clarifications?:
    | { question: string; options: string[]; recommended: string }[]
    | null;
  reply: string;
};

const followUp = (): z.output<typeof classification> => ({
  kind: "follow_up",
});

export async function classifyRequestReply(
  model: AgentModel | undefined,
  data: ReplyData,
  timeout = 2_500,
): Promise<z.output<typeof classification>> {
  if (!model) return followUp();
  const signal = AbortSignal.timeout(timeout);
  try {
    const response = await Promise.race([
      model.respond(
        {
          system: instructions,
          tools: [],
          toolChoice: "none",
          maxTokens: 256,
          outputFormat,
          messages: [
            {
              role: "user",
              content: `<data>${JSON.stringify(data).replaceAll("<", "\\u003c")}</data>`,
            },
          ],
        },
        signal,
      ),
      new Promise<never>((_, reject) => {
        signal.addEventListener("abort", () => reject(signal.reason), {
          once: true,
        });
      }),
    ]);
    if (response.stopReason !== "end_turn") return followUp();
    const text = response.content
      .map((block) => (block.type === "text" ? block.text : ""))
      .join("");
    return classification.parse(JSON.parse(text));
  } catch {
    return followUp();
  }
}
