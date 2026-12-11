import Anthropic from "@anthropic-ai/sdk";

export type ModelInfo = Pick<
  Anthropic.ModelInfo,
  "id" | "display_name" | "created_at"
> &
  Partial<
    Pick<
      Anthropic.ModelInfo,
      | "line"
      | "lifecycle"
      | "deprecated_at"
      | "retires_at"
      | "capabilities"
      | "max_input_tokens"
      | "max_tokens"
    >
  >;
export type CreateParams = Anthropic.MessageCreateParamsNonStreaming;

/**
 * The provider behind every model call. Tests use FakeAiProvider; nothing in
 * Zack talks to the Anthropic SDK except AnthropicProvider.
 */
export interface AiProvider {
  listModels(): Promise<ModelInfo[]>;
  create(
    params: CreateParams,
    signal?: AbortSignal,
  ): Promise<Anthropic.Message>;
}

export class AnthropicProvider implements AiProvider {
  private client: Anthropic;
  constructor(
    apiKey: string,
    options: { timeout?: number } = {},
    fetch?: typeof globalThis.fetch,
  ) {
    this.client = new Anthropic({
      apiKey,
      timeout: options.timeout ?? 120_000,
      logLevel: "off",
      fetch,
    });
  }

  /** Free to call, so the SDK may retry it. */
  async listModels() {
    const models: ModelInfo[] = [];
    for await (const model of this.client.models.list({ limit: 100 }))
      models.push(model);
    return models;
  }

  /**
   * Billable: never retried by the SDK, so one reservation covers exactly one
   * request. callModel decides about a second attempt.
   */
  create(params: CreateParams, signal?: AbortSignal) {
    return this.client.messages.create(params, { signal, maxRetries: 0 });
  }
}

/** A provider for tests: a model list and a scripted reply per call. */
export class FakeAiProvider implements AiProvider {
  readonly calls: CreateParams[] = [];
  constructor(
    public models: ModelInfo[] | (() => Promise<ModelInfo[]>),
    private reply: (
      params: CreateParams,
      call: number,
    ) => Anthropic.Message | Promise<Anthropic.Message>,
  ) {}
  async listModels() {
    return typeof this.models === "function"
      ? this.models()
      : structuredClone(this.models);
  }
  async create(params: CreateParams) {
    this.calls.push(JSON.parse(JSON.stringify(params)));
    return this.reply(params, this.calls.length - 1);
  }
}

/** A finished reply with one text block, for fakes and replays. */
export function textReply(
  text: string,
  model: string,
  usage: Partial<Anthropic.Usage> = {},
  stop: Anthropic.StopReason = "end_turn",
): Anthropic.Message {
  return {
    id: "msg_fake",
    type: "message",
    role: "assistant",
    model,
    content: [{ type: "text", text, citations: null }],
    stop_reason: stop,
    stop_sequence: null,
    usage: {
      input_tokens: 100,
      output_tokens: 50,
      cache_creation_input_tokens: 0,
      cache_read_input_tokens: 0,
      ...usage,
    },
  } as Anthropic.Message;
}

let registered:
  | ((env: NodeJS.ProcessEnv) => AiProvider | undefined)
  | undefined;
/** Replaces the provider for this process (tests, replays). */
export function registerAiProvider(factory: typeof registered) {
  registered = factory;
}
const cache = new Map<string, AnthropicProvider>();
export function aiProvider(env: NodeJS.ProcessEnv = process.env) {
  if (registered) return registered(env);
  const key = env.ANTHROPIC_API_KEY;
  if (!key) return undefined;
  let provider = cache.get(key);
  if (!provider) {
    cache.clear();
    provider = new AnthropicProvider(key);
    cache.set(key, provider);
  }
  return provider;
}
