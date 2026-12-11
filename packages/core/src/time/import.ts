import { createHash } from "node:crypto";
import { and, eq, inArray, isNull, sql } from "drizzle-orm";
import { z } from "zod";
import * as s from "../db/schema.ts";
import { conflict, found, OpError, validation } from "../errors.ts";
import { Audit } from "../events.ts";
import { defineOp, type RunContext } from "../ops/define.ts";
import { projectDependencies } from "../ops/delete-portfolio.ts";
import { blocked, counted, dryRun } from "../ops/deletion.ts";
import {
  actorRef,
  datetime,
  getActor,
  getProject,
  owner,
  projectRef,
  recordId,
  stamp,
} from "../ops/fields.ts";
import { availableHandle, handleBase, loginRemoved } from "../ops/people.ts";
import { actorHistory } from "../ops/remove-actors.ts";
import {
  checkTimeChange,
  frozenReason,
  linkedWeek,
  rates,
  settings,
  timeOwner,
} from "./access.ts";
import { iso } from "./calendar.ts";
import { protectTime } from "./deletion.ts";
import { cents, clientRef, getClient } from "./master.ts";
import { activeEntry } from "./mutations.ts";

const upstream = z
  .string()
  .regex(/^[A-Za-z0-9_-]{1,120}$/)
  .describe("Clockify record ID.");
const name = z.string().trim().min(1).max(120);
const currency = z.string().regex(/^[A-Z]{3}$/);
const rate = z.strictObject({
  amount: cents.describe("Hourly rate in cents."),
  currency: currency.describe("Rate currency."),
});
const skip = z.strictObject({ skip: z.literal(true) });
const projectMapping = z.strictObject({
  target: projectRef.optional().describe("Existing Zack project slug."),
  name: name.optional().describe("Zack name when creating a project."),
  tier: z
    .enum(s.tier.enumValues)
    .optional()
    .describe("Zack area when creating a project."),
  client: z
    .null()
    .optional()
    .describe("Set null to import this project without a client."),
});
const countById = z.record(upstream, z.int().nonnegative());
const schema = z.strictObject({
  dryRun: z
    .boolean()
    .optional()
    .describe("Preview the batch without committing changes."),
  clients: z
    .array(
      z.strictObject({
        id: upstream,
        name: name.describe("Client name."),
        address: z
          .string()
          .max(8000)
          .nullable()
          .optional()
          .describe("Client address."),
        note: z
          .string()
          .max(8000)
          .nullable()
          .optional()
          .describe("Client note."),
        archived: z.boolean().optional().describe("Archived in Clockify."),
      }),
    )
    .max(5000)
    .optional()
    .describe("Clockify clients needed by the batch."),
  projects: z
    .array(
      z.strictObject({
        id: upstream,
        name: name.describe("Project name."),
        clientId: upstream.nullable().optional(),
        color: z
          .string()
          .max(32)
          .nullable()
          .optional()
          .describe("Project color."),
        note: z
          .string()
          .max(8000)
          .nullable()
          .optional()
          .describe("Project note."),
        billable: z.boolean().describe("Default billable status."),
        rate: rate.nullable().optional().describe("Project hourly rate."),
        archived: z.boolean().optional().describe("Archived in Clockify."),
      }),
    )
    .max(5000)
    .optional()
    .describe("Clockify projects needed by the batch."),
  people: z
    .array(
      z.strictObject({
        id: upstream,
        name: name.describe("Person name."),
        email: z
          .string()
          .max(320)
          .optional()
          .describe("Sign-in email, if available."),
      }),
    )
    .max(5000)
    .optional()
    .describe("Clockify users needed by the batch."),
  entries: z
    .array(
      z.strictObject({
        id: upstream,
        actorId: upstream,
        projectId: upstream.nullable(),
        description: z.string().max(8000).describe("Recorded description."),
        start: datetime,
        end: datetime.nullable(),
        billable: z.boolean().describe("Billable in Clockify."),
        tags: z
          .array(z.string().max(200))
          .max(100)
          .describe("Clockify tag, task and type labels."),
        rate: rate.nullable().optional().describe("Hourly billing rate."),
        cost: rate.nullable().optional().describe("Hourly cost rate."),
      }),
    )
    .max(250)
    .optional()
    .describe("Up to 250 normalized time entries."),
  inventory: z
    .strictObject({ people: countById, projects: countById })
    .optional()
    .describe(
      "Entry counts across a multi-batch export for curation warnings.",
    ),
  map: z
    .strictObject({
      currencies: z
        .record(currency, currency)
        .optional()
        .describe(
          "Treat an existing Clockify currency label as another, without converting amounts.",
        ),
      clients: z
        .record(upstream, z.union([clientRef, skip]))
        .optional()
        .describe("Clockify client ID to Zack client."),
      projects: z
        .record(upstream, z.union([projectRef, projectMapping, skip]))
        .optional()
        .describe("Clockify project ID to Zack project slug."),
      people: z
        .record(upstream, z.union([actorRef, skip]))
        .optional()
        .describe("Clockify user ID to Zack person handle."),
    })
    .optional()
    .describe("Explicit mappings to existing Zack records."),
});
const external = (id: string) => `clockify:${id}`;
type Match = {
  clockifyId: string;
  clockifyName: string;
  target: string;
  action: "create" | "match" | "skip";
  warnings?: string[];
};
function skipRecord(
  row: { id: string; name: string },
  warnings: string[],
): Match {
  return {
    clockifyId: row.id,
    clockifyName: row.name,
    target: "",
    action: "skip",
    warnings,
  };
}
function isSkipped(value: unknown) {
  return (
    value !== null &&
    typeof value === "object" &&
    "skip" in value &&
    value.skip === true
  );
}

class PreviewResult extends Error {
  constructor(readonly result: Awaited<ReturnType<typeof applyBatch>>) {
    super("Clockify preview");
  }
}

async function applyBatch(ctx: RunContext, input: z.output<typeof schema>) {
  const config = await settings(ctx);
  const conflicts: { clockifyId: string; reason: string }[] = [];
  const clients = new Map<string, typeof s.client.$inferSelect>();
  const projects = new Map<string, typeof s.project.$inferSelect>();
  const people = new Map<string, typeof s.actor.$inferSelect>();
  const plan = {
    clients: [] as Match[],
    projects: [] as (Match & {
      name?: string;
      tier?: string;
      clientId?: string | null;
    })[],
    currencies: input.map?.currencies ?? {},
    people: [] as Match[],
  };
  const counts = {
    created: 0,
    skipped: 0,
    updated: 0,
    unchanged: 0,
    staleRunning: 0,
    runningConflict: 0,
    frozenConflict: 0,
  };
  const money = (
    value: { amount: number; currency: string } | null | undefined,
  ) => {
    const mapped = value && input.map?.currencies?.[value.currency];
    if (value?.amount && (mapped ?? value.currency) !== config.currency)
      validation(
        `Clockify rate currency is ${value.currency}${mapped ? ` (mapped to ${mapped})` : ""}; the Zack workspace currency is ${config.currency}.`,
        `Set the workspace currency with time.settings_update if the rates are really ${value.currency}, or pass --map <file> with {"currencies":{"${value.currency}":"${config.currency}"}} if the source is mislabeled. Mapping does not convert amounts.`,
      );
    return value?.amount;
  };
  const personCounts = new Map<string, number>();
  const projectCounts = new Map<string, number>();
  const projectNames = new Map<string, number>();
  const clientIds = new Set(
    (input.projects ?? []).map(({ clientId }) => clientId),
  );
  for (const entry of input.entries ?? []) {
    personCounts.set(entry.actorId, (personCounts.get(entry.actorId) ?? 0) + 1);
    if (entry.projectId)
      projectCounts.set(
        entry.projectId,
        (projectCounts.get(entry.projectId) ?? 0) + 1,
      );
  }
  for (const row of input.projects ?? []) {
    const key = row.name.toLowerCase();
    projectNames.set(key, (projectNames.get(key) ?? 0) + 1);
  }
  const skippedPeople = new Set<string>();
  for (const row of input.clients ?? []) {
    const warning = clientIds.has(row.id)
      ? []
      : ["No Clockify projects reference this client."];
    const mapped = input.map?.clients?.[row.id];
    if (isSkipped(mapped)) {
      plan.clients.push(
        skipRecord(row, [
          ...warning,
          "Skipped by mapping. Its imported projects will have no client.",
        ]),
      );
      continue;
    }
    const [existing] =
      typeof mapped === "string"
        ? [await getClient(ctx, mapped)]
        : await ctx.db
            .select()
            .from(s.client)
            .where(
              sql`${s.client.externalRef} = ${external(row.id)} or lower(${s.client.name}) = lower(${row.name})`,
            )
            .orderBy(
              sql`(${s.client.externalRef} = ${external(row.id)}) desc nulls last`,
            )
            .limit(1);
    const client =
      existing ??
      (await ctx.audit.insert("client", {
        name: row.name,
        address: row.address,
        note: row.note,
        externalRef: external(row.id),
        archivedAt: row.archived ? stamp(ctx) : null,
      }));
    clients.set(row.id, client);
    plan.clients.push({
      clockifyId: row.id,
      clockifyName: row.name,
      target: client.name,
      action: existing ? "match" : "create",
      ...(warning.length ? { warnings: warning } : {}),
    });
  }
  const targetClients = new Map<
    string,
    {
      project: typeof s.project.$inferSelect;
      clockifyId: string;
      clientId: string | null | undefined;
      sourceId: string;
    }
  >();
  for (const row of input.projects ?? []) {
    const rule = input.map?.projects?.[row.id];
    const warnings: string[] = [];
    const count =
      input.inventory?.projects[row.id] ?? projectCounts.get(row.id) ?? 0;
    if (!count) warnings.push("No time entries in the supplied export.");
    if (row.archived) warnings.push("The Clockify project is archived.");
    if ((projectNames.get(row.name.toLowerCase()) ?? 0) > 1)
      warnings.push(
        "Duplicate Clockify project name. Review the target for each ID.",
      );
    if (isSkipped(rule)) {
      plan.projects.push(
        skipRecord(row, [
          ...warnings,
          "Skipped by mapping. Entries on this project will be skipped.",
        ]),
      );
      continue;
    }
    const overrides =
      typeof rule === "object" && !("skip" in rule) ? rule : undefined;
    const targetName = overrides?.name ?? row.name;
    const base = handleBase(targetName);
    if (base.length < 2 || base.length >= 68)
      warnings.push(
        `The name generates a weak or truncated slug "${base || "user"}". Supply a name override or map a target.`,
      );
    const mapped = typeof rule === "string" ? rule : overrides?.target;
    const [match, ...ambiguous] = mapped
      ? [await getProject(ctx, mapped)]
      : await ctx.db
          .select()
          .from(s.project)
          .where(
            sql`${s.project.externalRef} = ${external(row.id)} or lower(${s.project.name}) = lower(${targetName})`,
          )
          .orderBy(
            sql`(${s.project.externalRef} = ${external(row.id)}) desc nulls last, ${s.project.slug}`,
          )
          .limit(2);
    if (!mapped && ambiguous.length && match.externalRef !== external(row.id))
      conflict(
        "More than one project matches by name. Add an explicit project mapping.",
      );
    const noClient =
      overrides?.client === null ||
      (row.clientId && isSkipped(input.map?.clients?.[row.clientId]));
    const clientId =
      row.clientId && !noClient
        ? (clients.get(row.clientId)?.id ??
          (
            await ctx.db.query.client.findFirst({
              where: eq(s.client.externalRef, external(row.clientId)),
            })
          )?.id ??
          null)
        : null;
    if (row.clientId && !clientId && !noClient)
      validation("Include the Clockify client's record in the batch.");
    const requestedClient =
      overrides?.client === null ? null : (clientId ?? undefined);
    const project = match
      ? match
      : await ctx.audit.insert("project", {
          name: targetName,
          slug: await availableHandle(
            targetName,
            async (slug) =>
              !!(await ctx.db.query.project.findFirst({
                where: eq(s.project.slug, slug),
              })),
          ),
          tier: overrides?.tier ?? (clientId ? "beratung" : "firma"),
          clientId,
          note: row.note,
          archivedAt: row.archived ? stamp(ctx) : null,
          externalRef: external(row.id),
          billable: row.billable,
          hourlyRateCents: money(row.rate),
        });
    const target = targetClients.get(project.id);
    if (!target) {
      targetClients.set(project.id, {
        project,
        clockifyId: row.id,
        clientId: requestedClient,
        sourceId: row.id,
      });
    } else if (requestedClient !== undefined) {
      if (target.clientId !== undefined && target.clientId !== requestedClient)
        conflict(
          `Clockify projects ${target.sourceId} and ${row.id} specify different clients for Zack project "${project.slug}".`,
          "Give both mappings the same client rule or map them to separate Zack projects.",
        );
      target.clientId = requestedClient;
      target.sourceId = row.id;
    }
    if (noClient)
      warnings.push("The Clockify client is not assigned to this import.");
    if (match) {
      const earlier = plan.projects.find(
        (item) => item.target === project.slug && item.clockifyId !== row.id,
      );
      if (
        earlier ||
        (match.externalRef && match.externalRef !== external(row.id))
      )
        warnings.push(
          `Multiple Clockify projects resolve to ${project.slug}. Map ${row.id} to a different existing Zack project to keep them separate.`,
        );
      warnings.push(
        "Matched project keeps its Zack billable flag and hourly rate. Imported entries keep their own rates.",
      );
    }
    projects.set(row.id, project);
    plan.projects.push({
      clockifyId: row.id,
      clockifyName: row.name,
      target: project.slug,
      name: project.name,
      tier: project.tier,
      clientId: project.clientId,
      action: match ? "match" : "create",
      ...(warnings.length ? { warnings } : {}),
    });
  }
  // Resolve each project once, after all incoming rows agree on its client.
  const resolvedProjects = new Map<string, typeof s.project.$inferSelect>();
  for (const { project, clockifyId, clientId } of targetClients.values()) {
    const targetClient =
      clientId === null ? null : (project.clientId ?? clientId ?? null);
    const externalRef = project.externalRef ?? external(clockifyId);
    const resolved =
      project.clientId === targetClient && project.externalRef === externalRef
        ? project
        : await ctx.audit.update("project", project, {
            clientId: targetClient,
            externalRef,
          });
    resolvedProjects.set(project.id, resolved);
  }
  for (const row of plan.projects) {
    const project = projects.get(row.clockifyId);
    if (!project) continue;
    const resolved = found(
      resolvedProjects.get(project.id),
      "Imported project",
    );
    projects.set(row.clockifyId, resolved);
    row.clientId = resolved.clientId;
  }
  for (const row of input.people ?? []) {
    const email = row.email?.trim().toLowerCase() ?? "";
    const mapped = input.map?.people?.[row.id];
    const count =
      input.inventory?.people[row.id] ?? personCounts.get(row.id) ?? 0;
    const validEmail = z.email().safeParse(email).success;
    const warnings = [];
    if (count < 3)
      warnings.push(
        `Only ${count} time entries in the supplied export. Check whether this is a shared or placeholder account.`,
      );
    if (!validEmail) warnings.push("Missing or invalid sign-in email.");
    if (
      isSkipped(mapped) ||
      (!validEmail && typeof mapped !== "string" && input.dryRun)
    ) {
      skippedPeople.add(row.id);
      plan.people.push(
        skipRecord(row, [
          ...warnings,
          isSkipped(mapped)
            ? "Skipped by mapping."
            : "Map to an existing Zack person or explicitly skip before importing.",
        ]),
      );
      continue;
    }
    if (!validEmail && typeof mapped !== "string")
      validation(
        `Clockify person "${row.name}" (${row.id}) has no valid email.`,
        "Map this ID to an existing Zack person or set skip: true.",
      );

    const [{ person: existing } = { person: undefined }] =
      typeof mapped === "string"
        ? [{ person: await getActor(ctx, mapped, false) }]
        : await ctx.db
            .select({ person: s.actor })
            .from(s.actor)
            .leftJoin(s.user, eq(s.actor.userId, s.user.id))
            .where(
              and(
                eq(s.actor.kind, "human"),
                isNull(s.actor.removedAt),
                sql`lower(coalesce(${s.user.email}, ${s.actor.inviteEmail})) = ${email}`,
              ),
            )
            .orderBy(sql`${s.actor.userId} is null`)
            .limit(1);
    if (existing && (existing.kind !== "human" || existing.removedAt))
      validation("Map Clockify users to current human actors.");
    if (!existing && (await loginRemoved(ctx.db, email)))
      conflict(
        `Clockify person "${row.name}" (${row.id}) has a removed Zack login.`,
        `Map ${row.id} to a current Zack member or set skip: true.`,
      );
    const person =
      existing ??
      (await ctx.audit.insert("actor", {
        kind: "human",
        role: "member",
        handle: await availableHandle(
          email.split("@")[0],
          async (handle) =>
            !!(await ctx.db.query.actor.findFirst({
              where: eq(s.actor.handle, handle),
            })),
        ),
        name: row.name,
        inviteEmail: email,
      }));
    people.set(row.id, person);
    plan.people.push({
      clockifyId: row.id,
      clockifyName: row.name,
      target: person.handle,
      action: existing ? "match" : "create",
      ...(warnings.length ? { warnings } : {}),
    });
  }

  // Close imported timers first, so a newer running entry can follow in the same batch.
  const sorted = [...(input.entries ?? [])].sort(
    (a, b) =>
      Number(!a.end) - Number(!b.end) ||
      Date.parse(b.start) - Date.parse(a.start),
  );
  for (const row of sorted) {
    if (
      skippedPeople.has(row.actorId) ||
      isSkipped(input.map?.people?.[row.actorId]) ||
      (row.projectId && isSkipped(input.map?.projects?.[row.projectId]))
    ) {
      counts.skipped++;
      continue;
    }
    const person = people.get(row.actorId);
    if (!person) validation("Include the Clockify user's record in the batch.");
    const project = row.projectId
      ? (projects.get(row.projectId) ??
        (await ctx.db.query.project.findFirst({
          where: eq(s.project.externalRef, external(row.projectId)),
        })))
      : null;
    if (row.projectId && !project)
      validation("Include the Clockify project's record in the batch.");
    const startedAt = iso(row.start);
    const endedAt = row.end ? iso(row.end) : null;
    if (endedAt && Date.parse(endedAt) <= Date.parse(startedAt))
      validation("Fix Clockify entries whose end is at or before their start.");
    if (!endedAt && ctx.now.getTime() - Date.parse(startedAt) >= 86400000) {
      counts.staleRunning++;
      continue;
    }
    const externalRef = external(row.id);
    const prior = await ctx.db.query.timeEntry.findFirst({
      where: eq(s.timeEntry.externalRef, externalRef),
    });
    const tags = [...new Set(row.tags)].sort();
    const fingerprint = createHash("sha256")
      .update(
        JSON.stringify([
          person.id,
          project?.id,
          startedAt,
          endedAt,
          row.billable,
          row.description,
          tags,
          row.rate ?? null,
          row.cost ?? null,
        ]),
      )
      .digest("hex");
    if (prior?.importFingerprint === fingerprint) {
      counts.unchanged++;
      continue;
    }
    const locked =
      (prior && (await frozenReason(ctx, prior, config))) ??
      (await frozenReason(
        ctx,
        {
          actorId: person.id,
          startedAt,
          endedAt,
          invoiceRef: null,
        },
        config,
      ));
    if (locked) {
      counts.frozenConflict++;
      conflicts.push({ clockifyId: row.id, reason: locked });
      continue;
    }
    if (!endedAt) {
      const current = await activeEntry(ctx, person.id);
      if ((current && current.id !== prior?.id) || prior?.invoicedAt) {
        counts.runningConflict++;
        continue;
      }
    }
    const currentRates = rates(config, person, project ?? null);
    const samePlacement =
      prior &&
      prior.actorId === person.id &&
      prior.projectId === (project?.id ?? null);
    const importRateCents = money(row.rate) ?? null;
    const importCostRateCents = money(row.cost) ?? null;
    const values = {
      actorId: person.id,
      projectId: project?.id ?? null,
      description: row.description,
      billable: row.billable,
      startedAt,
      endedAt,
      tags,
      externalRef,
      importFingerprint: fingerprint,
      importRateCents,
      importCostRateCents,
      rateCents:
        importRateCents ??
        (samePlacement && prior.importRateCents === null
          ? prior.rateCents
          : currentRates.rateCents),
      costRateCents:
        importCostRateCents ??
        (samePlacement && prior.importCostRateCents === null
          ? prior.costRateCents
          : currentRates.costRateCents),
      source: "import" as const,
      updatedAt: stamp(ctx),
      weekId: await linkedWeek(ctx, person.id, startedAt),
    };
    if (prior) {
      await ctx.audit.update("time_entry", prior, values);
      counts.updated++;
    } else {
      await ctx.audit.insert("time_entry", {
        ...values,
        createdBy: ctx.actor.id,
      });
      counts.created++;
    }
  }
  return { plan, counts, conflicts };
}

const clockifyImport = defineOp({
  name: "time.import",
  mcp: "code-only",
  kind: "write",
  summary: "Plan or apply a normalized Clockify import batch.",
  input: schema,
  async handler(ctx, input) {
    await timeOwner(ctx);
    if (input.dryRun) {
      try {
        await ctx.db.transaction(async (db) => {
          const audit = new Audit(db, {
            actorId: ctx.actor.id,
            via: ctx.via,
            at: stamp(ctx),
            op: "time.import",
          });
          throw new PreviewResult(
            await applyBatch({ ...ctx, db, audit }, input),
          );
        });
      } catch (error) {
        if (error instanceof PreviewResult)
          return { dryRun: true, ...error.result, eventId: null };
        throw error;
      }
      throw new Error("Missing Clockify preview result.");
    }
    const result = await applyBatch(ctx, input);
    const event = await ctx.audit.flush("Imported a Clockify batch.");
    return { dryRun: false, ...result, eventId: event?.id ?? null };
  },
});
async function importedMasterInUse(ctx: RunContext, change: s.Change) {
  const { entity, id, before } = change;
  // The import can fill in a client on an existing project. Keep the
  // association once other entries use it, including approved billable time.
  if (before) {
    if (entity === "project" && before.clientId !== change.after?.clientId)
      return Boolean(
        await ctx.db.query.timeEntry.findFirst({
          where: eq(s.timeEntry.projectId, id),
        }),
      );
    return false;
  }
  const { db } = ctx;
  if (entity === "actor") {
    const history = await actorHistory(ctx, id, new Set());
    return (
      history.some(({ refs }) => refs.length) ||
      Boolean(
        (await db.query.actor.findFirst({ where: eq(s.actor.ownerId, id) })) ||
          (await db.query.apiToken.findFirst({
            where: eq(s.apiToken.actorId, id),
          })) ||
          (await db.query.inboxItem.findFirst({
            where: eq(s.inboxItem.actorId, id),
          })) ||
          (await db.query.pushSubscription.findFirst({
            where: eq(s.pushSubscription.actorId, id),
          })) ||
          (await db.query.slackMember.findFirst({
            where: eq(s.slackMember.actorId, id),
          })),
      )
    );
  }
  if (entity === "project")
    return Boolean(
      Object.values(
        await projectDependencies(ctx, [id], [`project:${change.after?.slug}`]),
      ).some((rows) => rows.length) ||
        (await db.query.project.findFirst({
          where: eq(s.project.parentId, id),
        })) ||
        (await db.query.task.findFirst({ where: eq(s.task.projectId, id) })) ||
        (await db.query.doc.findFirst({ where: eq(s.doc.projectId, id) })) ||
        (await db.query.source.findFirst({
          where: eq(s.source.projectId, id),
        })) ||
        (await db.query.timelineEntry.findFirst({
          where: eq(s.timelineEntry.projectId, id),
        })) ||
        (await db.query.timeEntry.findFirst({
          where: eq(s.timeEntry.projectId, id),
        })) ||
        (await db.query.timeWeek.findFirst({
          where: sql`${s.timeWeek.templateRows} @> ${JSON.stringify([{ projectId: id }])}::jsonb`,
        })),
    );
  if (entity === "client")
    return Boolean(
      await db.query.project.findFirst({ where: eq(s.project.clientId, id) }),
    );
  return false;
}

// A target can be created before all upstream projects resolve its client.
// Reverse the final state of that master record as one change.
function importChanges(changes: s.Change[]) {
  const grouped = new Map<string, s.Change>();
  for (const change of changes) {
    const key = `${change.entity}:${change.id}`;
    const earlier = grouped.get(key);
    grouped.set(key, earlier ? { ...change, before: earlier.before } : change);
  }
  return [...grouped.values()];
}

async function reverseImport(ctx: RunContext, ids: string[]) {
  const records = await ctx.db
    .select()
    .from(s.event)
    .where(and(eq(s.event.op, "time.import"), inArray(s.event.id, ids)));
  if (records.length !== ids.length)
    validation("Pass only Clockify import event IDs.");
  const reverted = await ctx.db.query.event.findMany({
    where: inArray(s.event.revertsId, ids),
  });
  if (reverted.length)
    blocked(
      "One or more import batches have already been reverted.",
      [
        counted(
          "events",
          reverted.map(({ revertsId }) => String(revertsId)),
        ),
      ],
      [{ op: "history.list", input: { limit: 20 } }],
    );
  const byId = new Map(records.map((record) => [record.id, record]));
  const config = await settings(ctx);
  const groups = {
    deleted: new Map<string, string[]>(),
    moved: new Map<string, string[]>(),
    kept: new Map<string, string[]>(),
  };
  const add = (
    effect: keyof typeof groups,
    { entity, id, after }: s.Change,
  ) => {
    const refs = groups[effect].get(entity) ?? [];
    refs.push(String(after?.slug ?? after?.handle ?? after?.name ?? id));
    groups[effect].set(entity, refs);
  };
  const entries = await ctx.db.query.timeEntry.findMany({
    where: inArray(
      s.timeEntry.id,
      records.flatMap(({ changes }) =>
        changes.flatMap(({ id, entity }) =>
          entity === "time_entry" ? [id] : [],
        ),
      ),
    ),
  });
  await protectTime(ctx, entries);
  // Respect the original order supplied by the CLI, including equal timestamps.
  for (const id of [...ids].reverse()) {
    const record = byId.get(id);
    if (!record) validation("Pass only Clockify import event IDs.");
    let primary: Parameters<Audit["flush"]>[2];
    for (const change of importChanges(record.changes).reverse()) {
      if (change.entity === "time_entry") {
        await checkTimeChange(ctx, change, config);
        await ctx.audit.reverse(change, ctx.actor.kind);
      } else {
        if (await importedMasterInUse(ctx, change)) {
          add("kept", change);
          continue;
        }
        try {
          await ctx.audit.reverse(change, ctx.actor.kind);
        } catch (error) {
          if (!(error instanceof OpError) || error.code !== "conflict")
            throw error;
          add("kept", change);
          continue;
        }
      }
      add(change.before ? "moved" : "deleted", change);
      if (
        change.entity !== "doc_version" &&
        (!primary || change.id === record.entityId)
      )
        primary = { entity: change.entity, id: change.id };
    }
    const summary = "Reverted a Clockify import batch.";
    if (!(await ctx.audit.flush(summary, id, primary)))
      await ctx.audit.flushKept(summary, record);
  }
  const effects = (map: Map<string, string[]>) =>
    [...map].map(([kind, refs]) => counted(kind, [...new Set(refs)]));
  return {
    count: records.length,
    deleted: effects(groups.deleted),
    moved: effects(groups.moved),
    kept: effects(groups.kept),
    irreversible: [],
  };
}

class RevertPreview extends Error {
  constructor(readonly result: Awaited<ReturnType<typeof reverseImport>>) {
    super("Clockify revert preview");
  }
}

const revertImport = defineOp({
  name: "time.import_revert",
  mcp: "code-only",
  kind: "destructive",
  summary:
    "Owner only. Undo Clockify batches in reverse order, keeping people, projects and clients that have since been used or changed. Preview with dryRun.",
  input: z.strictObject({
    events: z
      .array(recordId)
      .min(1)
      .max(250)
      .describe("Import event UUIDs in the order the CLI returned them."),
    dryRun,
  }),
  async handler(ctx, { events, dryRun }) {
    owner(ctx);
    const ids = [...new Set(events)];
    if (!dryRun) {
      const result = await reverseImport(ctx, ids);
      return { dryRun: false, ...result, eventIds: ctx.audit.eventIds };
    }
    try {
      await ctx.db.transaction(async (db) => {
        const audit = new Audit(db, {
          actorId: ctx.actor.id,
          via: ctx.via,
          at: stamp(ctx),
          op: "time.import_revert",
        });
        throw new RevertPreview(
          await reverseImport({ ...ctx, db, audit }, ids),
        );
      });
    } catch (error) {
      if (error instanceof RevertPreview)
        return { dryRun: true, ...error.result, eventIds: [] };
      throw error;
    }
    throw new Error("Missing Clockify revert preview.");
  },
});
export const importOps = [clockifyImport, revertImport] as const;
