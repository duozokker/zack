import { existsSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import {
  callOp,
  createDb,
  EventBus,
  ensureAgentPage,
  meetingTick,
  registerMailer,
  resumeSources,
  schema,
  sendWorkNotices,
  settleStale,
  writeTransaction,
} from "@zack/core";
import { and, eq, isNull } from "drizzle-orm";

import { webMailer } from "./mail.server";
import { workNotifier } from "./runner-delivery.server";
import { slackConfig } from "./slack/config";
import { scanSlack } from "./slack/worker";

type Runtime = ReturnType<typeof createRuntime>;
const shared = globalThis as typeof globalThis & { zackRuntime?: Runtime };

function createRuntime() {
  const url = process.env.DATABASE_URL;
  if (!url) throw new Error("DATABASE_URL is required.");
  const connection = createDb(url);
  const { db } = connection;
  const bus = new EventBus();
  registerMailer(webMailer());
  const candidates = [
    fileURLToPath(new URL("./migrations/", import.meta.url)),
    fileURLToPath(new URL("../migrations/", import.meta.url)),
    resolve(import.meta.dirname, "../../../../packages/core/src/db/migrations"),
  ];
  const folder =
    process.env.ZACK_MIGRATIONS_DIR ??
    candidates.find((candidate) => existsSync(candidate));
  let timer: ReturnType<typeof setInterval> | undefined;
  let sourceTimer: ReturnType<typeof setInterval> | undefined;
  let workNoticeTimer: ReturnType<typeof setInterval> | undefined;
  let stopNotices: (() => void) | undefined;
  let slackTimer: ReturnType<typeof setInterval> | undefined;
  const ready = connection.migrate(folder).then(async () => {
    // Workspaces from before "Für Agenten" get the page before the first
    // request; a failure is logged and never stops the start.
    await writeTransaction(db, (tx) => ensureAgentPage(tx, new Date())).catch(
      () => console.error("Could not create the page Für Agenten."),
    );
    const resume = () => {
      // Reservations a crashed process left open stay booked (unknown outcome).
      void settleStale(db).catch(() =>
        console.error("Could not settle open AI reservations."),
      );
      void resumeSources({ db, bus }).catch(() =>
        console.error("Could not resume Zack source extraction."),
      );
    };
    resume();
    sourceTimer = setInterval(resume, 60_000);
    sourceTimer.unref();
    const config = slackConfig();
    if (config) {
      const drainSlack = () => {
        void scanSlack({ db, bus }, config).catch(() =>
          console.error("Zack konnte Slack-Aufträge nicht verarbeiten."),
        );
      };
      drainSlack();
      slackTimer = setInterval(drainSlack, 1_000);
      slackTimer.unref();
    }
    if (config || process.env.ZACK_RUNNER_WEBHOOKS) {
      try {
        const send = workNotifier(process.env, fetch, db);
        let sending = false;
        const drainNotices = () => {
          if (sending) return;
          sending = true;
          void sendWorkNotices(db, new Date(), send)
            .catch(() =>
              console.error("Could not check Zack assignment notifications."),
            )
            .finally(() => {
              sending = false;
            });
        };
        stopNotices = bus.subscribe((event) => {
          if (event.entity === "task" || event.op === "worker.delivery")
            drainNotices();
        });
        drainNotices();
        workNoticeTimer = setInterval(drainNotices, 5000);
        workNoticeTimer.unref();
      } catch {
        console.error("Invalid Zack assignment notification configuration.");
      }
    }
    const sweep = async () => {
      const [actor] = await db
        .select()
        .from(schema.actor)
        .where(
          and(eq(schema.actor.kind, "human"), isNull(schema.actor.disabledAt)),
        )
        .limit(1);
      if (actor)
        await callOp(
          { db, bus, actor, via: "system", now: new Date() },
          "sweep",
          {},
        );
    };
    const tick = () => {
      void sweep().catch(() => console.error("Zack sweep failed."));
      void meetingTick({ db, bus, now: new Date() }).catch(() =>
        console.error("Zack meeting sync failed."),
      );
    };
    tick();
    timer = setInterval(tick, 60_000);
    timer.unref();
  });
  return {
    db,
    bus,
    ready,
    async close() {
      clearInterval(timer);
      clearInterval(sourceTimer);
      clearInterval(slackTimer);
      clearInterval(workNoticeTimer);
      stopNotices?.();
      if (shared.zackRuntime?.db === db) shared.zackRuntime = undefined;
      await connection.close();
    },
  };
}

export async function getRuntime() {
  shared.zackRuntime ??= createRuntime();
  const runtime = shared.zackRuntime;
  try {
    await runtime.ready;
  } catch (error) {
    if (shared.zackRuntime === runtime) {
      shared.zackRuntime = undefined;
      await runtime.close().catch(() => undefined);
    }
    throw error;
  }
  return runtime;
}
