import { remainingTime } from "../deadline.ts";
import { OpError } from "../errors.ts";
import type { OpContext } from "../ops/define.ts";
import {
  invokeOpWithEvents,
  manifest,
  normalizeOpError,
} from "../ops/index.ts";
import type { CodeProvider } from "./contract.ts";

export function zackProvider(
  actorId: string,
  currentContext: () => Promise<OpContext>,
  dryRun: boolean,
  entries = manifest,
): CodeProvider {
  return {
    namespace: "zack",
    methods: entries.map(({ name, kind }) => ({
      name,
      kind,
      async invoke(input, deadline) {
        try {
          remainingTime(deadline);
          const ctx = await currentContext();
          if (ctx.actor.id !== actorId)
            throw new OpError("forbidden", "Caller identity changed.");
          remainingTime(deadline);
          return await invokeOpWithEvents(
            {
              ...ctx,
              via: name.startsWith("key.") ? "mcp" : ctx.via,
              deadline,
              readonly: ctx.readonly || dryRun,
            },
            name,
            input,
          );
        } catch (error) {
          throw normalizeOpError(error, name);
        }
      },
    })),
  };
}
