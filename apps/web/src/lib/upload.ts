import { ApiError } from "./api";

const maxFileSize = 10 * 1024 * 1024;

type Uploaded = { id: string; name: string; mime: string };

/** `POST /api/v1/files` (multipart, field `file`). */
export async function uploadFile(file: File): Promise<Uploaded> {
  if (file.size > maxFileSize)
    throw new ApiError(
      "validation",
      // i18n-ignore: mapped to errors.fileTooLarge in lib/errors.ts
      "Files must be 10 MB or smaller.",
    );
  const body = new FormData();
  body.append("file", file, file.name);
  const response = await fetch("/api/v1/files", { method: "POST", body }).catch(
    () => null,
  );
  const result = await response?.json().catch(() => null);
  if (!response?.ok || !result?.ok)
    throw result?.error
      ? new ApiError(result.error.code, result.error.message, result.error.hint)
      : new ApiError(
          "internal",
          // i18n-ignore: mapped to errors.uploadFailed in lib/errors.ts
          "Upload failed.",
        );
  return result.data;
}
