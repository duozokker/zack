import { z } from "zod";
import { requireAccess } from "../access.ts";
import { namespaceArea } from "../area-definitions.ts";
import { areaDisabled, isAreaOn, readAreas } from "../areas.ts";
import type { ManifestEntry } from "../contract.ts";
import { writeTransaction } from "../db/index.ts";
import { visibleRecordFields } from "../db/record-areas.ts";
import { remainingTime } from "../deadline.ts";
import { OpError, operationHint } from "../errors.ts";
import { Audit } from "../events.ts";
import { docImportExample } from "../rules.ts";
import { serverKey } from "../sealed.ts";
import { absenceOps } from "../time/absences.ts";
import { audit, overview } from "../time/audit.ts";
import { budgetOps } from "../time/budgets.ts";
import { bulkOps } from "../time/bulk.ts";
import { timeExport } from "../time/export.ts";
import { favouriteOps } from "../time/favourites.ts";
import { gridOps } from "../time/grid.ts";
import { importOps } from "../time/import.ts";
import { invoiceOps } from "../time/invoice.ts";
import { masterOps } from "../time/master.ts";
import { parseOps } from "../time/parse.ts";
import { timeParse } from "../time/parse-date.ts";
import { preferenceOps } from "../time/preferences.ts";
import { report } from "../time/report.ts";
import { signalOps } from "../time/signals.ts";
import { trackingOps } from "../time/tracking.ts";
import { workflowOps } from "../time/workflow.ts";
import { aiOps } from "./ai.ts";
import { areaOps } from "./areas.ts";
import { assetOps } from "./assets.ts";
import { collaborationOps } from "./collaboration.ts";
import { identifierCollision } from "./collision.ts";
import { connectionOps } from "./connections.ts";
import { idempotent, type OpContext } from "./define.ts";
import { deleteContentOps } from "./delete-content.ts";
import { deleteIdeaOps } from "./delete-ideas.ts";
import { deletePortfolioOps } from "./delete-portfolio.ts";
import { docsOps } from "./docs.ts";
import { stamp } from "./fields.ts";
import { ideaOps } from "./ideas.ts";
import { fingerprint, remember, replay, requestedKey } from "./idempotency.ts";
import { invitationOps } from "./invitations.ts";
import { keyOps } from "./keys.ts";
import { languageOps } from "./language.ts";
import { meetingOps } from "./meetings.ts";
import { memoryOps } from "./memory.ts";
import { recordProjectActivity } from "./memory-core.ts";
import { currentWriter, peopleOps } from "./people.ts";
import { planOps } from "./plan.ts";
import { portfolioEvidenceOps } from "./portfolio-evidence.ts";
import { projectOps } from "./projects.ts";
import { pushOps } from "./push.ts";
import { removeActorOps } from "./remove-actors.ts";
import { getSecret, revokeSecret } from "./request-secrets.ts";
import { requestOps } from "./requests.ts";
import { routineOps } from "./routines.ts";
import { runOps } from "./runs.ts";
import { deliveryOps } from "./session-delivery.ts";
import {
  recordSessionSubjects,
  sessionOps,
  writingSession,
} from "./sessions.ts";
import { sourceOps, startJobs } from "./sources.ts";
import { systemOps } from "./system.ts";
import { taskOps } from "./tasks.ts";
import { wikiOps } from "./wiki.ts";
import { workerOps } from "./workers.ts";

export const operations = [
  ...taskOps,
  ...areaOps,
  ...collaborationOps,
  ...projectOps,
  ...wikiOps,
  ...sourceOps,
  ...peopleOps,
  ...invitationOps,
  ...removeActorOps,
  ...deleteContentOps,
  ...deleteIdeaOps,
  ...deletePortfolioOps,
  ...connectionOps,
  ...sessionOps,
  ...deliveryOps,
  ...pushOps,
  ...languageOps,
  ...systemOps((): ManifestEntry[] => manifest),
  ...runOps,
  ...workerOps,
  ...masterOps,
  ...trackingOps,
  ...parseOps,
  ...gridOps,
  ...workflowOps,
  ...invoiceOps,
  ...preferenceOps,
  ...favouriteOps,
  ...bulkOps,
  ...absenceOps,
  ...budgetOps,
  ...signalOps,
  report,
  audit,
  overview,
  timeExport,
  timeParse,
  ...importOps,
  ...docsOps((): ManifestEntry[] => manifest),
  ...ideaOps,
  ...assetOps,
  ...portfolioEvidenceOps,
  ...routineOps,
  ...memoryOps,
  ...planOps,
  ...aiOps,
  ...requestOps,
  ...keyOps,
  getSecret,
  revokeSecret,
  ...meetingOps,
] as const;
type Operation = (typeof operations)[number];
export type OpName = Operation["name"];
type Op<N extends OpName> = Extract<Operation, { name: N }>;
export type OpInput<N extends OpName> = z.input<Op<N>["input"]>;
export type OpOutput<N extends OpName> = Awaited<ReturnType<Op<N>["handler"]>>;

const byName = new Map<string, Operation>(
  operations.map((op) => [op.name, op]),
);
export const manifest: ManifestEntry[] = operations.map((op) => ({
  name: op.name,
  summary: op.summary,
  kind: op.kind,
  ...(op.mcp && { mcp: op.mcp }),
  input: z.toJSONSchema(op.input, { io: "input" }),
  cli: { positional: op.positional },
}));

export function normalizeOpError(error: unknown, name?: string): OpError {
  if (error instanceof OpError) return error;
  if (error instanceof z.ZodError) {
    if (
      name &&
      ["key.import", "key.set", "key.fetch", "key.reveal"].includes(name)
    ) {
      // Never echo input here: only messages about names, which are not secret.
      const issue = error.issues.find(
        (i) => i.path.at(-1) === "name" || i.path[0] === "names",
      );
      return new OpError(
        "validation",
        issue?.code === "custom" || issue?.code === "invalid_format"
          ? `Key name: ${issue.message}`
          : error.issues.some((i) => i.path.at(-1) === "credential")
            ? "Supply a value of 1 to 8192 UTF-8 bytes."
            : "Invalid private key input. Check field names, value size and the operation schema.",
      );
    }
    const issue = error.issues[0];
    return new OpError(
      "validation",
      `${issue.path.join(".") || "Input"}: ${issue.message}`,
      name === "doc.import"
        ? `Each item needs doc or title, text, source and confidence: ${docImportExample()}`
        : name
          ? operationHint(name)
          : "Check the operation's input schema.",
    );
  }
  const cause =
    error && typeof error === "object" && "cause" in error
      ? error.cause
      : error;
  if (
    cause &&
    typeof cause === "object" &&
    "code" in cause &&
    (cause.code === "23505" || cause.code === "23503")
  ) {
    return new OpError(
      "conflict",
      cause.code === "23505"
        ? "A record already uses that identifier."
        : "Other records depend on this change.",
    );
  }
  return new OpError("internal", "An internal error occurred.");
}

type WaitResult = OpOutput<"request.wait">;
export function callOp(
  ctx: OpContext,
  name: "request.wait",
  input: { id: string; since?: number; seconds?: number },
): Promise<Extract<WaitResult, { id: string }>>;
export function callOp(
  ctx: OpContext,
  name: "request.wait",
  input: { since?: number; seconds?: number },
): Promise<Extract<WaitResult, { events: unknown[] }>>;
export function callOp<N extends OpName>(
  ctx: OpContext,
  name: N,
  input: OpInput<N>,
): Promise<OpOutput<N>>;
export function callOp<N extends OpName>(
  ctx: OpContext,
  name: N,
  input: OpInput<N>,
): Promise<OpOutput<N>> {
  return invokeOp(ctx, name, input) as Promise<OpOutput<N>>;
}
export async function invokeOp(
  ctx: OpContext,
  name: string,
  input: unknown,
): Promise<unknown> {
  return (await invokeOpWithEvents(ctx, name, input)).data;
}

export async function invokeOpWithEvents(
  ctx: OpContext,
  name: string,
  input: unknown,
) {
  const operation = byName.get(name);
  if (!operation) {
    const group = name.split(".")[0];
    throw new OpError(
      "not_found",
      "Operation not found.",
      manifest.some((op) => op.name.startsWith(`${group}.`))
        ? operationHint(group)
        : 'Read docs.get with {"name":"operations"} or GET /api/v1/ops to choose an operation.',
    );
  }
  if (ctx.actor.disabledAt)
    throw new OpError("forbidden", "This actor is disabled.");
  const area = namespaceArea(name);
  if (!area) throw new Error(`Unclassified operation: ${name}`);
  const checkArea = async (db: OpContext["db"]) => {
    if (ctx.via === "slack" && !(await isAreaOn(db, "slack")))
      throw areaDisabled("slack");
    if (area !== "core" && !(await isAreaOn(db, area)))
      throw areaDisabled(area);
    if (area === "keys") serverKey();
    if (ctx.readonly && operation.kind !== "read")
      throw new OpError("forbidden", "Only read operations are available.");
  };
  // Disconnecting itself or declaring what it can do (and whether its
  // hooks run) needs no access level.
  const own = input as Record<string, unknown> | null;
  const aboutItself =
    !!ctx.connectionId &&
    own?.id === ctx.connectionId &&
    (name === "connection.revoke" ||
      (name === "connection.update" &&
        Object.keys(own).every(
          (key) =>
            key === "id" ||
            key === "capabilities" ||
            key === "hooks" ||
            key === "wakeCheck",
        )));
  if (!aboutItself) requireAccess(ctx, name, operation.kind);
  try {
    if (ctx.deadline) remainingTime(ctx.deadline);
    const identity = (at: string) => ({
      actorId: ctx.via === "system" ? null : ctx.actor.id,
      via: ctx.via,
      op: name,
      proposed: !!ctx.proposed,
      at,
    });
    // The desktop app's own sign-in arrives as "api"; its changes say so.
    const desktop = !!ctx.app && ctx.via === "api";
    const afterCommit: ((db: OpContext["db"]) => Promise<void>)[] = [];
    const requested = idempotent(operation)
      ? requestedKey(input, ctx.idempotencyKey)
      : undefined;
    const print = requested ? fingerprint(operation.input, input) : undefined;
    // An invalid input fails validation below rather than replaying.
    const key = print ? requested : undefined;
    if (operation.kind === "read") {
      await checkArea(ctx.db);
      const data = await operation.run(
        {
          ...ctx,
          audit: new Audit(ctx.db, identity(stamp(ctx)), desktop),
          afterCommit,
        },
        input,
      );
      return { data };
    }
    const result = await writeTransaction(
      ctx.db,
      async (db) => {
        const { actor: current, scopes } = await currentWriter(
          ctx,
          db,
          name,
          operation.kind,
          aboutItself,
        );
        await checkArea(db);
        const now = ctx.clock?.() ?? ctx.now;
        const opContext = {
          ...ctx,
          actor: current,
          scopes,
          now,
          db,
          afterCommit,
        };
        if (ctx.deadline) {
          remainingTime(ctx.deadline);
          ctx.deadline.onWriteStart?.();
        }
        // A retry with the same key gets the first result; the shared write
        // lock makes parallel retries wait for the first one's commit.
        const first = key
          ? await replay(db, current.id, name, key, print ?? "", now)
          : undefined;
        if (first) return { ...first, events: [], liveEvents: [] };
        const prepared = new Audit(db, identity(now.toISOString()), desktop);
        await operation.prepareWrite?.(
          { ...opContext, audit: prepared },
          input,
        );
        const run = async (tx: OpContext["db"]) => {
          const audit = new Audit(tx, identity(now.toISOString()), desktop);
          const session = await writingSession({ ...opContext, db: tx });
          const data = await operation.run(
            { ...opContext, db: tx, audit },
            input,
          );
          // Scheduler runs and upkeep never count as a project being worked on.
          if (ctx.via !== "system" && name !== "sweep" && name !== "doc.upkeep")
            await recordProjectActivity(tx, audit, now.toISOString());
          await audit.flush(operation.summary);
          await recordSessionSubjects({ ...opContext, db: tx }, audit, session);
          const result =
            name.startsWith("task.") &&
            data &&
            typeof data === "object" &&
            !Array.isArray(data) &&
            "ideaId" in data
              ? visibleRecordFields(await readAreas(tx), "task", data)
              : data;
          if (key)
            await remember(tx, current.id, name, key, print ?? "", result, now);
          return {
            data: result,
            events: audit.eventIds,
            liveEvents: audit.events,
          };
        };
        if (!prepared.eventIds.length) return run(db);
        // A rejected claim rolls back its own writes but preserves expiry receipts.
        try {
          const handled = await db.transaction(run);
          return {
            data: handled.data,
            events: [...prepared.eventIds, ...handled.events],
            liveEvents: [...prepared.events, ...handled.liveEvents],
          };
        } catch (error) {
          if (!(error instanceof OpError)) throw error;
          afterCommit.length = 0;
          return {
            rejection: error,
            events: prepared.eventIds,
            liveEvents: prepared.events,
          };
        }
      },
      ctx.deadline,
    );
    const settle = (db: OpContext["db"]) => {
      ctx.bus?.publish(result.liveEvents);
      startJobs(afterCommit, { ...ctx, db });
    };
    // Inside a caller's transaction nothing is visible yet: publish on its commit.
    if (ctx.deferred) ctx.deferred.push(settle);
    else settle(ctx.db);
    if ("rejection" in result) throw result.rejection;
    return { data: result.data, events: result.events };
  } catch (error) {
    const normalized =
      (await identifierCollision(ctx, error, name, input)) ??
      normalizeOpError(error, name);
    if (normalized.code === "internal") throw error;
    throw normalized;
  }
}
