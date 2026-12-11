import { expect, it, vi } from "vitest";
import { createTranscriber } from "../src/ai/transcribe.ts";

const clip = {
  data: Buffer.from([1, 2, 3]),
  mime: "audio/webm;codecs=opus",
  name: "memo.webm",
};

it("sends a base64 audio object to the Workers AI model", async () => {
  const fetcher = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(
    async () =>
      Response.json({
        success: true,
        result: {
          text: "Prüfe das Update.",
          segments: [{ text: "Prüfe das Update." }],
        },
      }),
  );
  const provider = createTranscriber(
    {
      ZACK_TRANSCRIBE_PROVIDER: "cloudflare",
      CLOUDFLARE_ACCOUNT_ID: "test",
      CLOUDFLARE_API_TOKEN: "workers-fixture-token",
      OPENAI_API_KEY: "openai-fixture-key",
    },
    fetcher,
  );
  await expect(provider?.transcribe(clip)).resolves.toBe("Prüfe das Update.");
  const [url, options] = fetcher.mock.calls[0];
  expect(url).toBe(
    "https://api.cloudflare.com/client/v4/accounts/test/ai/run/@cf/openai/whisper-large-v3-turbo",
  );
  expect(new Headers(options?.headers).get("Authorization")).toBe(
    "Bearer workers-fixture-token",
  );
  expect(JSON.parse(String(options?.body))).toEqual({
    audio: "AQID",
    language: "de",
    vad_filter: true,
  });
});

it("ignores Workers AI text when VAD reports no speech segments", async () => {
  const provider = createTranscriber(
    {
      ZACK_TRANSCRIBE_PROVIDER: "cloudflare",
      CLOUDFLARE_ACCOUNT_ID: "test",
      CLOUDFLARE_API_TOKEN: "dummy",
    },
    async () =>
      Response.json({
        success: true,
        result: { text: "Vielen Dank.", segments: [] },
      }),
  );
  await expect(provider?.transcribe(clip)).resolves.toBe("");
});

it.each([
  ["openai", { OPENAI_API_KEY: "dummy" }, "gpt-transcribe"],
  ["mistral", { MISTRAL_API_KEY: "dummy" }, "voxtral-mini-transcribe-3-0"],
] as const)(
  "uses the %s key and sends audio as multipart",
  async (provider, env, model) => {
    const fetcher = vi.fn<
      (url: string, init?: RequestInit) => Promise<Response>
    >(async () => Response.json({ text: "Prüfe das Update." }));
    await expect(
      createTranscriber(env, fetcher)?.transcribe(clip),
    ).resolves.toBe("Prüfe das Update.");
    const [url, options] = fetcher.mock.calls[0];
    const host = provider === "openai" ? "api.openai.com" : "api.mistral.ai";
    expect(url).toBe(`https://${host}/v1/audio/transcriptions`);
    expect(new Headers(options?.headers).get("Authorization")).toBe(
      "Bearer dummy",
    );
    expect(options?.body).toBeInstanceOf(FormData);
    const form = options?.body as FormData;
    expect(form.get("model")).toBe(model);
    expect(form.get("file")).toMatchObject({
      name: "memo.webm",
      size: 3,
      type: "audio/webm",
    });
    if (provider === "openai")
      expect(form.getAll("languages[]")).toEqual(["de", "en"]);
    else expect(form.get("language")).toBe("de");
  },
);

it("requires the selected provider's credentials", () => {
  expect(createTranscriber({})).toBeUndefined();
  expect(
    createTranscriber({
      ZACK_TRANSCRIBE_PROVIDER: "cloudflare",
      OPENAI_API_KEY: "dummy",
    }),
  ).toBeUndefined();
});
