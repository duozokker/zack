import type { Zack } from "./api.js";
import { signatures } from "./signatures.js";

export type { Zack } from "./api.js";

export const typesPath = "/api/v1/types.d.ts";
export const codePath = "/api/v1/code";
export const operationPath = (name: string) =>
  `/api/v1/op/${encodeURIComponent(name)}`;

export type Transport = (path: string, input: unknown) => Promise<unknown>;

export function createZackClient(request: Transport): Zack {
  const root = Object.create(null);
  for (const name of Object.keys(signatures)) {
    const path = name.split(".");
    const leaf = path.pop();
    if (!leaf) continue;
    let namespace = root;
    for (const part of path)
      namespace = namespace[part] ??= Object.create(null);
    namespace[leaf] = (input: unknown = {}) =>
      request(operationPath(name), input);
  }
  return root;
}

export function connectZack(url: string, token: string): Zack {
  return createZackClient(async (path, body) => {
    const response = await fetch(`${url.replace(/\/+$/, "")}${path}`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify(body),
      redirect: "error",
      signal: AbortSignal.timeout(15_000),
    });
    const envelope = await response.json();
    if (!response.ok || envelope.ok !== true)
      throw new ZackRequestError(
        envelope.error?.message ?? `Zack returned HTTP ${response.status}.`,
        envelope.error?.code,
        envelope.error?.hint,
      );
    return envelope.data;
  });
}

export class ZackRequestError extends Error {
  constructor(
    message: string,
    readonly code?: string,
    readonly hint?: string,
  ) {
    super(message);
  }
}
