import { createHmac } from "node:crypto";
import {
  type Db,
  resolvedWorkspaceLanguage,
  type WorkNotice,
} from "@zack/core";
import { t } from "@zack/i18n";
import { slackClient } from "./slack/client";
import { slackConfig } from "./slack/config";
import { postOnce } from "./slack/outbox";

export function workNotifier(
  env = process.env,
  request: (url: URL, init: RequestInit) => Promise<Response> = fetch,
  db?: Db,
) {
  const origin = env.BETTER_AUTH_URL;
  const slack = slackConfig(env);
  const destinations: Record<string, { url: string; secret: string }> =
    JSON.parse(env.ZACK_RUNNER_WEBHOOKS || "{}");
  return async ({ id, task, delivery }: WorkNotice) => {
    if (!origin) throw new Error("Missing public Zack origin.");
    const link = new URL(`/?t=${task}`, origin).href;
    if (delivery.mode === "slack") {
      if (!slack || !db || !delivery.slackUser)
        throw new Error("Slack delivery unavailable.");
      // Posted into a channel: the workspace language.
      const language = await resolvedWorkspaceLanguage(db);
      await postOnce(db, slackClient(slack), `worker-assignment:${id}`, {
        channel: delivery.destination,
        text: t(language, "serverSlack.workerTask", {
          user: delivery.slackUser,
          link,
          task,
        }),
      });
      return;
    }
    const config = Object.hasOwn(destinations, delivery.destination)
      ? destinations[delivery.destination]
      : undefined;
    const destination = config && URL.parse(config.url);
    const secret = config?.secret;
    if (
      destination?.protocol !== "https:" ||
      destination.username ||
      destination.password ||
      destination.search ||
      destination.hash ||
      !secret ||
      secret.length < 32
    )
      throw new Error("Webhook destination not configured.");
    const timestamp = String(Math.floor(Date.now() / 1000));
    const body = JSON.stringify({ event: "task.assigned", id, task: link });
    const signature = createHmac("sha256", secret)
      .update(`${timestamp}.${body}`)
      .digest("hex");
    const result = await request(destination, {
      method: "POST",
      redirect: "error",
      signal: AbortSignal.timeout(8000),
      headers: {
        "Content-Type": "application/json",
        "X-Zack-Timestamp": timestamp,
        "X-Zack-Signature": `sha256=${signature}`,
        "Idempotency-Key": id,
      },
      body,
    });
    await result.body?.cancel();
    if (!result.ok) throw new Error("Webhook delivery failed.");
  };
}
