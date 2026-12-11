const formats = {
  webm: "audio/webm",
  mp4: "audio/mp4",
  m4a: "audio/mp4",
  mp3: "audio/mpeg",
  wav: "audio/wav",
  ogg: "audio/ogg",
  flac: "audio/flac",
} as const;

export const audioAccept = Object.keys(formats)
  .map((ext) => `.${ext}`)
  .join(",");

export function audioFormat({ name, mime }: { name: string; mime: string }) {
  const ext = name.split(".").at(-1)?.toLowerCase() ?? "";
  const type = mime.split(";")[0].trim().toLowerCase();
  const normalized =
    {
      "audio/x-m4a": "audio/mp4",
      "audio/x-wav": "audio/wav",
      "audio/wave": "audio/wav",
      "audio/x-flac": "audio/flac",
      "video/webm": "audio/webm",
      "video/mp4": "audio/mp4",
      "application/ogg": "audio/ogg",
    }[type] ?? type;
  for (const [extension, mime] of Object.entries(formats))
    if (normalized === mime) return { mime, extension };
  if (
    (normalized === "" || normalized === "application/octet-stream") &&
    Object.hasOwn(formats, ext)
  )
    return { mime: formats[ext as keyof typeof formats], extension: ext };
  return null;
}
