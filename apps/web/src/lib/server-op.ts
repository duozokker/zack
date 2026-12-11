import { createServerOnlyFn } from "@tanstack/react-start";
import { getRequestHeaders } from "@tanstack/react-start/server";
import {
  type Envelope,
  invokeOp,
  normalizeOpError,
  operations,
  workspaceLanguage,
} from "@zack/core";
import { readLanguage } from "../i18n/request";
import { sessionIdentity } from "../server/auth.server";
import { getRuntime } from "../server/runtime.server";

const readOps = new Set<string>(
  operations.filter((op) => op.kind === "read").map((op) => op.name),
);

/**
 * Runs a read op for server-side rendering with the session of the incoming
 * request. Writes always go through REST from the browser. Returns the same
 * envelope REST would send.
 */
export const serverOp = createServerOnlyFn(run);

async function run(name: string, input: unknown): Promise<Envelope<unknown>> {
  try {
    if (!readOps.has(name))
      return {
        ok: false,
        // i18n-ignore: internal protocol envelope, translated by error code
        error: { code: "forbidden", message: "Only read operations." },
      };
    const identity = await sessionIdentity(getRequestHeaders());
    if (!identity || identity.actor.disabledAt)
      return {
        ok: false,
        // i18n-ignore: internal protocol envelope, translated by error code
        error: { code: "unauthorized", message: "Sign in to continue." },
      };
    const { db, bus } = await getRuntime();
    const readerLanguage =
      name === "inbox.list"
        ? readLanguage(identity.actor.language, await workspaceLanguage(db))
        : undefined;
    return {
      ok: true,
      data: await invokeOp(
        { db, bus, ...identity, via: "ui", now: new Date(), readerLanguage },
        name,
        input,
      ),
    };
  } catch (error) {
    const { code, message, hint, details } = normalizeOpError(error);
    return { ok: false, error: { code, message, hint, ...details } };
  }
}
