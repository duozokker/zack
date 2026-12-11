import type { OpOutput } from "@zack/core";
import type { Translate } from "@zack/i18n";

type Request = OpOutput<"request.list">["requests"][number];

/**
 * What the card says for a moment after an answer: the agent has it. The
 * server will say when the agent woke up (`request.woke_at`, from the
 * `uebergaben` branch); until it does, the honest word is "zugestellt".
 * This is the one place to switch.
 */
export function deliveryLine(t: Translate, agent: string, row?: Request) {
  const wokeAt = (row as { wokeAt?: string | null } | undefined)?.wokeAt;
  return wokeAt
    ? t("webInbox.deliveredWorking", { agent })
    : t("webInbox.delivered", { agent });
}
