import { execFile } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { z } from "zod";
import { audioFormat } from "../audio.ts";
import { validation } from "../errors.ts";

type Audio = { name: string; mime: string; data: Buffer };
export interface Transcriber {
  transcribe(audio: Audio): Promise<string>;
}

const textResult = z.object({ text: z.string().trim().min(1) });
const workersResult = z.object({
  success: z.literal(true),
  result: z.object({
    text: z.string().trim(),
    segments: z.array(z.unknown()).optional(),
  }),
});

const runFile = promisify(execFile);

async function mp4ToMp3(data: Buffer): Promise<Buffer> {
  // Mistral documents MP3 but does not list MP4/AAC as an input format.
  // Some MP4 containers require seeking back from the metadata at the end.
  const directory = await mkdtemp(join(tmpdir(), "zack-voice-"));
  try {
    const input = join(directory, "memo.mp4");
    await writeFile(input, data, { mode: 0o600 });
    const { stdout } = await runFile(
      "ffmpeg",
      [
        "-v",
        "error",
        "-xerror",
        "-nostdin",
        "-protocol_whitelist",
        "file,pipe",
        "-f",
        "mov",
        "-enable_drefs",
        "0",
        "-i",
        input,
        "-map",
        "0:a:0",
        "-ac",
        "1",
        "-ar",
        "16000",
        "-b:a",
        "32k",
        "-f",
        "mp3",
        "pipe:1",
      ],
      { encoding: "buffer", timeout: 20_000, maxBuffer: 10 * 1024 * 1024 },
    );
    return stdout;
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
}

function multipart(audio: Audio, model: string) {
  const format = audioFormat(audio);
  if (!format) validation("Dieses Audioformat wird nicht unterstützt.");
  const form = new FormData();
  form.set("model", model);
  form.set(
    "file",
    new Blob([new Uint8Array(audio.data)], { type: format.mime }),
    `memo.${format.extension}`,
  );
  return form;
}

export function createTranscriber(
  env: NodeJS.ProcessEnv,
  fetcher: (url: string, init?: RequestInit) => Promise<Response> = fetch,
): Transcriber | undefined {
  const {
    CLOUDFLARE_ACCOUNT_ID,
    CLOUDFLARE_API_TOKEN,
    OPENAI_API_KEY,
    MISTRAL_API_KEY,
  } = env;
  const cloudflare = CLOUDFLARE_ACCOUNT_ID && CLOUDFLARE_API_TOKEN;
  const provider =
    env.ZACK_TRANSCRIBE_PROVIDER ||
    (MISTRAL_API_KEY
      ? "mistral"
      : OPENAI_API_KEY
        ? "openai"
        : cloudflare
          ? "cloudflare"
          : undefined);
  const request = async (url: string, key: string, body: FormData | string) => {
    const headers = new Headers({ Authorization: `Bearer ${key}` });
    if (typeof body === "string")
      headers.set("Content-Type", "application/json");
    const response = await fetcher(url, {
      method: "POST",
      headers,
      body,
      signal: AbortSignal.timeout(120_000),
    });
    if (!response.ok)
      throw new Error(`Transcription request failed (${response.status}).`);
    return response.json();
  };
  switch (provider) {
    case "cloudflare":
      if (!CLOUDFLARE_ACCOUNT_ID || !CLOUDFLARE_API_TOKEN) return;
      return {
        async transcribe({ data }) {
          const url = `https://api.cloudflare.com/client/v4/accounts/${encodeURIComponent(CLOUDFLARE_ACCOUNT_ID)}/ai/run/@cf/openai/whisper-large-v3-turbo`;
          const body = JSON.stringify({
            audio: data.toString("base64"),
            language: "de",
            vad_filter: true,
          });
          const { result } = workersResult.parse(
            await request(url, CLOUDFLARE_API_TOKEN, body),
          );
          return result.segments?.length === 0 ? "" : result.text;
        },
      };
    case "openai": {
      if (!OPENAI_API_KEY) return;
      const model = env.ZACK_OPENAI_TRANSCRIBE_MODEL || "gpt-transcribe";
      return {
        async transcribe(audio) {
          const form = multipart(audio, model);
          if (model === "gpt-transcribe") {
            form.append("languages[]", "de");
            form.append("languages[]", "en");
          } else {
            form.set("language", "de");
          }
          return textResult.parse(
            await request(
              "https://api.openai.com/v1/audio/transcriptions",
              OPENAI_API_KEY,
              form,
            ),
          ).text;
        },
      };
    }
    case "mistral": {
      if (!MISTRAL_API_KEY) return;
      const model =
        env.ZACK_MISTRAL_TRANSCRIBE_MODEL || "voxtral-mini-transcribe-3-0";
      return {
        async transcribe(audio) {
          const format = audioFormat(audio);
          const input =
            format?.mime === "audio/mp4"
              ? {
                  name: "memo.mp3",
                  mime: "audio/mpeg",
                  data: await mp4ToMp3(audio.data),
                }
              : audio;
          const form = multipart(input, model);
          form.set("language", "de");
          return textResult.parse(
            await request(
              "https://api.mistral.ai/v1/audio/transcriptions",
              MISTRAL_API_KEY,
              form,
            ),
          ).text;
        },
      };
    }
  }
}
