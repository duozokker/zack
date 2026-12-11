import type Anthropic from "@anthropic-ai/sdk";
import { acceptsThinking } from "../ai/models.ts";
import { aiProvider } from "../ai/provider.ts";
import { type AiContext, callModel } from "../ai/run.ts";
import type { Db } from "../db/index.ts";

export type AgentToolSpec = {
  name: string;
  description: string;
  input_schema: Record<string, unknown>;
};
export type AgentModelRequest = {
  system: string;
  tools: AgentToolSpec[];
  messages: Anthropic.MessageParam[];
  /** "none" forces a final text answer (used when the step cap is reached). */
  toolChoice: "auto" | "none";
  maxTokens: number;
  outputFormat?: Anthropic.JSONOutputFormat;
};
export type AgentReplyBlock =
  | Anthropic.TextBlock
  | Anthropic.ToolUseBlock
  | Anthropic.ThinkingBlock
  | Anthropic.RedactedThinkingBlock;
export type AgentModelReply = {
  /** Thinking blocks are kept: they must go back to the model unchanged. */
  content: AgentReplyBlock[];
  stopReason: string | null;
};
const replyTypes = new Set([
  "text",
  "tool_use",
  "thinking",
  "redacted_thinking",
]);
export interface AgentModel {
  respond(
    request: AgentModelRequest,
    signal?: AbortSignal,
  ): Promise<AgentModelReply>;
}

/**
 * The Slack agent's model: job "agent.chat" of the AI module, so the model
 * follows its tier, every step is booked against the monthly budget and a
 * provider problem becomes one German sentence (AiUnavailable).
 */
export class AiAgentModel implements AgentModel {
  constructor(private ai: AiContext) {}

  async respond(request: AgentModelRequest, signal?: AbortSignal) {
    const messages = structuredClone(request.messages);
    // Second breakpoint: the growing conversation is reused across loop steps.
    const last = messages.at(-1);
    if (last && Array.isArray(last.content) && last.content.length) {
      const block = last.content.at(-1) as { cache_control?: unknown };
      block.cache_control = { type: "ephemeral" };
    }
    const { reply } = await callModel(
      { ...this.ai, signal },
      "agent.chat",
      (model) => ({
        max_tokens: request.maxTokens,
        // The frozen system prompt and the tool list form the cached prefix.
        system: [
          {
            type: "text",
            text: request.system,
            cache_control: { type: "ephemeral" },
          },
        ],
        tools: request.tools as Anthropic.Tool[],
        tool_choice:
          request.toolChoice === "none" ? { type: "none" } : { type: "auto" },
        // Chat answers from tool results need no extended thinking where the
        // model can turn it off; other models keep their default.
        ...(acceptsThinking(model, "between_tools")
          ? { thinking: { type: "between_tools" as const } }
          : {}),
        ...(request.outputFormat && {
          output_config: { format: request.outputFormat },
        }),
        messages,
      }),
    );
    return {
      content: reply.content.filter((block): block is AgentReplyBlock =>
        replyTypes.has(block.type),
      ),
      stopReason: reply.stop_reason,
    };
  }
}

/** Deterministic model for tests: a function from the request to the next reply. */
export class FakeAgentModel implements AgentModel {
  readonly requests: AgentModelRequest[] = [];
  constructor(
    private script: (
      request: AgentModelRequest,
      call: number,
    ) => AgentModelReply | Promise<AgentModelReply>,
  ) {}
  async respond(request: AgentModelRequest, signal?: AbortSignal) {
    if (signal?.aborted) throw signal.reason ?? new Error("aborted");
    this.requests.push(structuredClone(request));
    return this.script(request, this.requests.length - 1);
  }
}

export function createAgentModel(db: Db, env: NodeJS.ProcessEnv = process.env) {
  const provider = aiProvider(env);
  return provider ? new AiAgentModel({ db, provider }) : undefined;
}
