import { stripVTControlCharacters } from "node:util";
import { redact } from "./outline-markdown.ts";

export function outputTail(secrets: string[]) {
  const buffers = { stdout: "", stderr: "" };
  return {
    append(stream: keyof typeof buffers, chunk: string) {
      const next = buffers[stream] + chunk;
      // Retain whole lines after trimming to avoid leaking a truncated token.
      const offset =
        next.length > 8192 ? next.indexOf("\n", next.length - 8192) : -1;
      buffers[stream] =
        next.length <= 8192
          ? next
          : offset === -1
            ? ""
            : next.slice(offset + 1);
    },
    text(complete = false) {
      const lines = Object.values(buffers).map((buffer) =>
        complete ? buffer : buffer.slice(0, buffer.lastIndexOf("\n") + 1),
      );
      let text = stripVTControlCharacters(lines.filter(Boolean).join("\n"));
      for (const secret of secrets)
        if (secret) text = text.replaceAll(secret, "[entfernt]");
      // Strip other terminal control characters while preserving tabs and lines.
      text = Array.from(text)
        .filter(
          (character) =>
            character === "\n" ||
            character === "\t" ||
            (character.charCodeAt(0) >= 32 && !/[\x7f-\x9f]/.test(character)),
        )
        .join("");
      return redact(text).text.trim().slice(-2000) || undefined;
    },
  };
}
