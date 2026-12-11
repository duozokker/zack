import type { ModelInfo } from "../src/ai/provider.ts";

type Thinking = "adaptive" | "disabled" | "between_tools" | "enabled";
/** A Models API entry shaped like the real answer of 2026-12-08, trimmed. */
export function modelEntry(
  id: string,
  line: string | null,
  createdAt: string,
  {
    displayName = id,
    thinking = ["adaptive"],
    effort = true,
    lifecycle = "active",
    retiresAt = null,
    maxInput = 1_000_000,
  }: {
    displayName?: string;
    thinking?: Thinking[];
    effort?: boolean;
    lifecycle?: "active" | "deprecated" | "retired";
    retiresAt?: string | null;
    maxInput?: number;
  } = {},
): ModelInfo {
  const flag = (type: Thinking) => ({ supported: thinking.includes(type) });
  return {
    id,
    display_name: displayName,
    created_at: createdAt,
    line: line as ModelInfo["line"],
    lifecycle,
    deprecated_at: lifecycle === "active" ? null : createdAt,
    retires_at: retiresAt,
    max_input_tokens: maxInput,
    max_tokens: 128_000,
    capabilities: {
      structured_outputs: { supported: true },
      effort: { supported: effort, low: { supported: effort } },
      thinking: {
        supported: true,
        types: {
          adaptive: flag("adaptive"),
          disabled: flag("disabled"),
          between_tools: flag("between_tools"),
          enabled: flag("enabled"),
        },
      },
    } as unknown as ModelInfo["capabilities"],
  };
}

export const testModels: ModelInfo[] = [
  modelEntry("claude-fable-5-2", "fable", "2026-11-09T18:30:00Z", {
    displayName: "Claude Fable 5.2",
  }),
  modelEntry("claude-haiku-5-5", "haiku", "2026-10-07T18:00:00Z", {
    displayName: "Claude Haiku 5.5",
    thinking: ["adaptive", "disabled"],
  }),
  modelEntry("claude-sonnet-5-5", "sonnet", "2026-09-28T00:00:00Z", {
    displayName: "Claude Sonnet 5.5",
    thinking: ["adaptive", "between_tools"],
  }),
  modelEntry("claude-opus-5-5", "opus", "2026-09-21T16:24:00Z", {
    displayName: "Claude Opus 5.5",
  }),
  modelEntry("claude-haiku-4-5-20251001", "haiku", "2025-10-15T00:00:00Z", {
    displayName: "Claude Haiku 4.5",
    thinking: ["enabled", "disabled"],
    effort: false,
  }),
];
