/**
 * Anthropic list prices in USD per million tokens. The Models API does not
 * report prices, so they live here, in one place.
 *
 * Source: https://platform.claude.com/docs/en/about-claude/pricing, read
 * 2026-12-08. A model that is not in this table is never used: without a
 * price the budget cannot bound a call. Requests may only use the 5-minute
 * cache; the 1-hour cache costs more and is refused before the call.
 */
export type Price = {
  input: number;
  output: number;
  cacheRead: number;
  /** 5-minute cache write. */
  cacheWrite: number;
  /** Prompt length in tokens above which `long` applies (Haiku 5.5). */
  longAbove?: number;
  long?: Omit<Price, "longAbove" | "long">;
};

export const prices: Record<string, Price> = {
  "claude-haiku-5-5": {
    input: 0.1,
    output: 0.5,
    cacheRead: 0.01,
    cacheWrite: 0.125,
    longAbove: 100_000,
    long: { input: 0.5, output: 2.5, cacheRead: 0.05, cacheWrite: 0.625 },
  },
  "claude-sonnet-5-5": {
    input: 2,
    output: 10,
    cacheRead: 0.1,
    cacheWrite: 2.5,
  },
  "claude-sonnet-5": { input: 2, output: 10, cacheRead: 0.2, cacheWrite: 2.5 },
  "claude-opus-5-5": { input: 4, output: 20, cacheRead: 0.2, cacheWrite: 5 },
  "claude-opus-5": { input: 5, output: 25, cacheRead: 0.5, cacheWrite: 6.25 },
  "claude-haiku-4-5": { input: 1, output: 5, cacheRead: 0.1, cacheWrite: 1.25 },
};

export function priceOf(model: string): Price | undefined {
  return prices[model] ?? prices[model.replace(/-\d{8}$/u, "")];
}

export type TokenUsage = {
  input_tokens: number;
  output_tokens: number;
  cache_read_input_tokens?: number | null;
  cache_creation_input_tokens?: number | null;
};

function known(model: string) {
  const price = priceOf(model);
  if (!price) throw new Error(`No price for ${model}.`);
  return price;
}

/** Cost of one call in millionths of a dollar, rounded up. */
export function costMicros(model: string, usage: TokenUsage) {
  const price = known(model);
  const read = usage.cache_read_input_tokens ?? 0;
  const write = usage.cache_creation_input_tokens ?? 0;
  const prompt = usage.input_tokens + read + write;
  const rate =
    price.long && price.longAbove && prompt > price.longAbove
      ? price.long
      : price;
  const micros =
    usage.input_tokens * rate.input +
    usage.output_tokens * rate.output +
    read * rate.cacheRead +
    write * rate.cacheWrite;
  return Math.ceil(micros);
}

/**
 * Tokens the API adds to a request on its own: the tool-use system prompt and
 * the structured-output grammar. Generous on purpose.
 */
export const requestOverheadTokens = 4_000;

/**
 * Upper bound for a call before it runs: every byte of the serialised request
 * (system, messages, tools, output schema) counted as one token written to
 * the cache, plus the overhead, and the whole output cap used. A token is
 * never shorter than one byte, so this never undercounts.
 */
export function maxCostMicros(
  model: string,
  requestBytes: number,
  maxTokens: number,
) {
  const price = known(model);
  const input = requestBytes + requestOverheadTokens;
  const rate =
    price.long && price.longAbove && input > price.longAbove
      ? price.long
      : price;
  return Math.ceil(
    input * Math.max(rate.input, rate.cacheWrite) + maxTokens * rate.output,
  );
}
