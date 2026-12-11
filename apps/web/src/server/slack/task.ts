import {
  type Actor,
  Audit,
  operations,
  schema,
  writeTransaction,
} from "@zack/core";
import { and, eq, isNull } from "drizzle-orm";
import type { Job, Runtime } from "./conversation";

const jobs = schema.slackJob;

/**
 * Creates a task for a Slack command or modal exactly once per job: the task,
 * its source link and the job's task number commit together.
 */
export async function slackTask(
  runtime: Runtime,
  job: Job,
  actor: Actor,
  input: {
    title: string;
    body?: string;
    assignee?: string;
    project?: string;
  },
  link?: string,
  /** Text taken over from someone else's message: recorded as approved, not written. */
  imported = false,
) {
  const byName = (name: string) => {
    const op = operations.find((operation) => operation.name === name);
    if (!op) throw new Error(`Missing ${name}.`);
    return op;
  };
  const result = await writeTransaction(runtime.db, async (db) => {
    const [current] = await db.select().from(jobs).where(eq(jobs.id, job.id));
    if (current.taskNum) {
      const [task] = await db
        .select()
        .from(schema.task)
        .where(eq(schema.task.num, current.taskNum));
      return { task, events: [] };
    }
    const [person] = await db
      .select()
      .from(schema.actor)
      .where(
        and(eq(schema.actor.id, actor.id), isNull(schema.actor.disabledAt)),
      );
    if (!person) return { task: undefined, events: [] };
    const now = new Date();
    const audit = new Audit(db, {
      actorId: person.id,
      via: "slack",
      op: "task.create",
      proposed: imported,
      at: now.toISOString(),
    });
    const run = {
      ...runtime,
      db,
      actor: person,
      now,
      via: "slack" as const,
      audit,
      afterCommit: [],
    };
    const task = (await byName("task.create").run(run, {
      ...input,
      confirmed: true,
    })) as typeof schema.task.$inferSelect;
    if (link)
      await byName("comment.add").run(run, {
        id: task.num,
        // Stored for everyone and read by API clients: it stays as written.
        text: `Aus Slack: ${link}`, // i18n-ignore
      });
    await db.update(jobs).set({ taskNum: task.num }).where(eq(jobs.id, job.id));
    await audit.flush("Aufgabe aus Slack erstellt."); // i18n-ignore
    return { task, events: audit.events };
  });
  runtime.bus.publish(result.events);
  return result.task;
}
