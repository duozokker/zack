import { eq, sql } from "drizzle-orm";
import * as s from "../db/schema.ts";
import { OpError } from "../errors.ts";
import type { OpContext } from "./define.ts";

export async function identifierCollision(
  ctx: OpContext,
  error: unknown,
  name: string,
  input: unknown,
) {
  const cause =
    error && typeof error === "object" && "cause" in error
      ? error.cause
      : error;
  if (
    !cause ||
    typeof cause !== "object" ||
    !("code" in cause) ||
    cause.code !== "23505" ||
    !input ||
    typeof input !== "object"
  )
    return;
  const constraint =
    "constraint_name" in cause
      ? cause.constraint_name
      : "constraint" in cause
        ? cause.constraint
        : undefined;
  const fields = input as Record<string, unknown>;
  if (constraint === "doc_slug_unique") {
    const slug =
      fields.newSlug ?? (name === "doc.create" ? fields.slug : undefined);
    if (typeof slug !== "string") return;
    const [page] = await ctx.db
      .select({ title: s.doc.title, project: s.project.slug })
      .from(s.doc)
      .leftJoin(s.project, eq(s.project.id, s.doc.projectId))
      .where(eq(s.doc.slug, slug));
    if (page)
      return new OpError(
        "conflict",
        `Wiki slug "${slug}" belongs to "${page.title}" (${page.project ?? "no project"}).`,
        "Use doc.edit on the existing page or choose a different slug.",
      );
  }
  if (constraint === "playbook_slug_unique") {
    const slug = fields.newSlug ?? fields.slug;
    if (typeof slug !== "string") return;
    const playbook = await ctx.db.query.playbook.findFirst({
      columns: { name: true },
      where: eq(s.playbook.slug, slug),
    });
    if (playbook)
      return new OpError(
        "conflict",
        `Playbook slug "${slug}" belongs to "${playbook.name}".`,
        "Use playbook.get to inspect it or choose a different slug.",
      );
  }
  if (constraint === "project_slug_unique") {
    const slug =
      fields.newSlug ?? (name === "project.create" ? fields.slug : undefined);
    if (typeof slug !== "string") return;
    const project = await ctx.db.query.project.findFirst({
      columns: { name: true },
      where: eq(s.project.slug, slug),
    });
    if (project)
      return new OpError(
        "conflict",
        `Project slug "${slug}" belongs to "${project.name}".`,
        "Use project.get to inspect it or choose a different slug.",
      );
  }
  if (constraint === "client_name_ci" && typeof fields.name === "string") {
    const client = await ctx.db.query.client.findFirst({
      columns: { name: true },
      where: sql`lower(${s.client.name}) = lower(${fields.name.trim()})`,
    });
    if (client)
      return new OpError(
        "conflict",
        `Client name "${client.name}" already exists.`,
        "Use client.list or choose a different client name.",
      );
  }
  if (constraint === "actor_handle_unique") {
    const handle =
      fields.newHandle ?? (name === "agent.create" ? fields.handle : undefined);
    if (typeof handle !== "string") return;
    const actor = await ctx.db.query.actor.findFirst({
      columns: { name: true },
      where: eq(s.actor.handle, handle),
    });
    if (actor)
      return new OpError(
        "conflict",
        `Handle "${handle}" belongs to "${actor.name}".`,
        "Use actor.list to inspect it or choose a different handle.",
      );
  }
}
