import { and, eq, inArray, isNull } from "drizzle-orm";
import { z } from "zod";
import {
  actor,
  keyAccess,
  keyBundle,
  keyGroup,
  keyLease,
} from "../db/schema.ts";
import { conflict, forbidden, found, OpError, validation } from "../errors.ts";
import { matchCollection } from "../key-search.ts";
import { fieldLimits } from "../text-limits.ts";
import { defineOp, type RunContext } from "./define.ts";
import { actorRef, getActor, slug } from "./fields.ts";
import { rotationReminder } from "./key-rotation.ts";
import { requestLine, requestText } from "./request-text.ts";

type Bundle = typeof keyBundle.$inferSelect;

type Actor = typeof actor.$inferSelect;
export const personOf = (a: Actor) => (a.kind === "human" ? a.id : a.ownerId);
export const personalName = (personId: string) => `personal-${personId}`;
export const isPersonal = (b: Pick<Bundle, "name" | "ownerId">) =>
  b.name === personalName(b.ownerId);
/** A personal bundle is its person's: others see neither it nor its names. */
export const visibleBundle = (ctx: Pick<RunContext, "actor">, b: Bundle) =>
  !isPersonal(b) || b.ownerId === personOf(ctx.actor);
/** key.get's catalogue: the open collections this caller sees now. */
export async function keyCatalog(ctx: Pick<RunContext, "db" | "actor">) {
  return (
    await ctx.db.select().from(keyBundle).where(isNull(keyBundle.archivedAt))
  ).filter((b) => visibleBundle(ctx, b));
}
/**
 * One bundle is one collection, usually one project's environment. A name
 * is unique within its collection, so the same DATABASE_URL can live in
 * several. A collection appears in references as its name, or as
 * `personal` for your own personal one.
 */
export const collectionOf = (b: Pick<Bundle, "name" | "ownerId">) =>
  isPersonal(b) ? "personal" : b.name;
/** The reference that names exactly one key: `orchard/DATABASE_URL`. */
export const keyRef = (b: Pick<Bundle, "name" | "ownerId">, name: string) =>
  `${collectionOf(b)}/${name}`;
/** "a, b and c" (or "a, b or c") for refusals that name collections. */
export const series = (items: string[], last = "and") =>
  items.length < 2
    ? items.join("")
    : `${items.slice(0, -1).join(", ")} ${last} ${items.at(-1)}`;
/** `orchard/DATABASE_URL` → collection and name; `DATABASE_URL` → name only. */
export function splitRef(ref: string) {
  const at = ref.indexOf("/");
  return at < 0
    ? { collection: undefined, name: ref }
    : { collection: ref.slice(0, at), name: ref.slice(at + 1) };
}
/** A collection reference matches its name, or `personal` for your own. */
export const isCollection = (b: Bundle, collection: string) =>
  collection === "personal" ? isPersonal(b) : b.name === collection;
/**
 * `personal` is each person's own collection: no shared one takes the word
 * or the stored form of someone's own, `personal-<person id>`.
 */
export const reservedName = (name: string) =>
  name === "personal" ||
  /^personal-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(
    name,
  );
/** The refusal for a bare name that two granted collections have. */
export function grantedIn(name: string, collections: string[]) {
  const all = [...new Set(collections)].sort();
  return `${name} is granted in ${series(all)}. Name one: ${series(
    all.map((c) => `${c}/${name}`),
    "or",
  )}.`;
}
/**
 * What a reference means, decided from the collections the caller can see,
 * archived ones included, the same way for request, approval and pickup:
 * - `orchard/NAME` (or `orchard/alias`) is one key of that collection;
 * - a bare collection name is the whole collection, and it wins over an
 *   alias of the same spelling. An archived collection keeps its name, so
 *   a reference to it is refused rather than passed to an alias;
 * - a bare NAME or alias is the one collection that has it. With `granted`
 *   (pickup), a name several collections have is narrowed to the one that
 *   granted it; otherwise the refusal names every collection that has it.
 */
export function resolveRef(
  catalog: Bundle[],
  ref: string,
  granted?: (bundle: Bundle, name: string) => boolean,
) {
  const { collection, name } = splitRef(ref);
  const open = (b: Bundle) => {
    if (b.archivedAt)
      conflict(
        `${collectionOf(b)} is archived. Ask its owner, or name another collection's key as collection/NAME.`,
      );
    return b;
  };
  if (collection !== undefined) {
    const b = catalog.find((c) => isCollection(c, collection));
    if (!b)
      validation(
        `Collection ${collection} not found. See the collections with key.list.`,
      );
    open(b);
    const key = b.variables.includes(name) ? name : b.aliases[name];
    if (!name || !key) validation(`${collection} has no key ${name}.`);
    return { bundle: b, names: [key], whole: false };
  }
  const whole = catalog.find((b) => isCollection(b, ref));
  if (whole)
    return { bundle: open(whole), names: whole.variables, whole: true };
  const keyIn = (b: Bundle) =>
    b.variables.includes(name)
      ? name
      : Object.hasOwn(b.aliases, name)
        ? b.aliases[name]
        : undefined;
  let hits = catalog.filter((b) => !b.archivedAt && keyIn(b));
  if (hits.length > 1 && granted) {
    const usable = hits.filter((b) => granted(b, keyIn(b) as string));
    if (usable.length > 1)
      validation(grantedIn(name, usable.map(collectionOf)));
    if (usable.length === 1) hits = usable;
  }
  if (hits.length > 1)
    validation(
      `${name} is in ${series(hits.map(collectionOf))}. Name one: ${series(
        hits.map((b) => keyRef(b, name)),
        "or",
      )}.`,
    );
  const b = hits[0];
  if (!b) validation(`Unknown key ${name}. See the collections with key.list.`);
  return { bundle: b, names: [keyIn(b) as string], whole: false };
}

/** A collection's stored name: `personal` is the caller's own. */
export function storedName(ctx: RunContext, name: string) {
  const person = personOf(ctx.actor);
  return name === "personal" && person ? personalName(person) : name;
}
export async function bundleByName(
  ctx: RunContext,
  name: string,
  owned = false,
) {
  const wanted = storedName(ctx, name);
  const row = await ctx.db.query.keyBundle.findFirst({
    where: eq(keyBundle.name, wanted),
  });
  if (!row || !visibleBundle(ctx, row))
    throw new OpError(
      "not_found",
      `Bundle ${name} not found. List bundles with key.list.`,
    );
  if (owned && (ctx.actor.kind !== "human" || row.ownerId !== ctx.actor.id))
    forbidden("Only the human bundle owner can manage access.");
  return row;
}
export const minutes = z.number().int().min(1).max(10080);
export const storedVariable = z
  .string()
  .regex(
    /^[A-Z][A-Z0-9_]{0,79}$/,
    "Use uppercase letters, digits and underscores, starting with a letter, like SPEECH_KEY.",
  );
export const variable = storedVariable.refine(
  (v) =>
    !/^(?:OP_|ZACK_|LD_|DYLD_|NODE_|BUN_|PYTHON|BASH|GIT_|SSH_|NPM_CONFIG_|PERL5OPT$|RUBYOPT$|JAVA_TOOL_OPTIONS$|GLIBC_TUNABLES$|GCONV_PATH$|PROMPT_COMMAND$|PATH$|HOME$|ENV$|SHELL$)/.test(
      v,
    ),
  "This name is reserved for the system (like PATH, HOME or ZACK_…). Choose another name, like SPEECH_KEY.",
);
const metadata = {
  purpose: requestLine(fieldLimits.keyPurpose),
  variables: z.array(variable).min(1).max(100),
  machines: z.array(slug).max(100),
  rotationUrl: z
    .url({ protocol: /^https$/ })
    .max(500)
    .refine((v) => {
      const u = URL.parse(v);
      if (!u) return false;
      return !u.username && !u.password && !u.search && !u.hash;
    }, "Use a public HTTPS rotation page.")
    .optional(),
  aliases: z.record(slug, variable),
  alwaysAsk: z.boolean(),
  lowRisk: z.boolean(),
};
const create = defineOp({
  name: "key.create",
  mcp: "code-only",
  kind: "write",
  summary: "Create a bundle with names and public references only.",
  positional: ["bundle"],
  input: z.strictObject({
    bundle: slug,
    ...metadata,
    lowRisk: z.boolean().default(false),
    alwaysAsk: z.boolean().default(false),
    aliases: metadata.aliases.default({}),
    machines: metadata.machines.default([]),
  }),
  async handler(ctx, { bundle, ...data }) {
    if (ctx.actor.kind !== "human") forbidden("Only people can own bundles.");
    requestText(JSON.stringify(data));
    requestText(bundle);
    if (reservedName(bundle))
      validation(
        `${bundle} is reserved for each person's own collection. Name a shared collection after its project, like orchard.`,
      );
    validateAliases(data.aliases, data.variables);
    return ctx.audit.insert("key_bundle", {
      ...data,
      name: bundle,
      ownerId: ctx.actor.id,
    });
  },
});
const update = defineOp({
  name: "key.update",
  mcp: "code-only",
  kind: "write",
  summary: "Update bundle metadata and invalidate pending approvals.",
  positional: ["bundle"],
  input: z.strictObject(metadata).partial().extend({ bundle: slug }),
  async handler(ctx, { bundle, ...data }) {
    const row = await bundleByName(ctx, bundle, true);
    if (row.archivedAt) conflict("Bundle is archived.");
    requestText(JSON.stringify(data));
    if (
      data.variables &&
      row.variables.some((name) => !data.variables?.includes(name))
    )
      validation("Erase a removed key with key.erase first.");
    validateAliases(
      data.aliases ?? row.aliases,
      data.variables ?? row.variables,
    );
    return ctx.audit.update("key_bundle", row, {
      ...data,
      revision: row.revision + 1,
      rules: data.lowRisk === false || data.variables ? {} : row.rules,
    });
  },
});
const archive = defineOp({
  name: "key.archive",
  mcp: "code-only",
  kind: "write",
  summary: "Close a bundle to new grants.",
  positional: ["bundle"],
  input: z.strictObject({ bundle: slug }),
  async handler(ctx, { bundle }) {
    const row = await bundleByName(ctx, bundle, true);
    return ctx.audit.update("key_bundle", row, {
      archivedAt: ctx.now.toISOString(),
      revision: row.revision + 1,
      rules: {},
      standing: [],
    });
  },
});
const list = defineOp({
  name: "key.list",
  kind: "read",
  summary:
    "List collections (filter with query by name, purpose, key or alias): keys, owner, access.",
  positional: ["query"],
  input: z.strictObject({
    query: z.string().trim().max(fieldLimits.keyQuery).optional(),
    archived: z.boolean().default(false),
  }),
  async handler(ctx, { query, archived }) {
    const rows = await ctx.db
      .select()
      .from(keyBundle)
      .where(archived ? undefined : isNull(keyBundle.archivedAt))
      .orderBy(keyBundle.name);
    const visible = rows.filter((b) => visibleBundle(ctx, b));
    const trimmed = query?.trim() ?? "";
    const matched = trimmed
      ? visible.filter(
          (b) =>
            matchCollection(
              {
                names: [collectionOf(b)],
                purpose: b.purpose,
                keys: b.variables.map((name) => ({
                  name,
                  aliases: Object.keys(b.aliases).filter(
                    (alias) => b.aliases[alias] === name,
                  ),
                })),
              },
              trimmed,
            ).matched,
        )
      : visible;
    const people = await ctx.db
      .select({ id: actor.id, handle: actor.handle })
      .from(actor)
      .where(eq(actor.kind, "human"));
    const groups = await ctx.db.select().from(keyGroup);
    const handle = (id: string) =>
      people.find((p) => p.id === id)?.handle ?? "removed person";
    return matched.map((b) => ({
      collection: collectionOf(b),
      purpose: b.purpose,
      owner: handle(b.ownerId),
      variables: b.variables,
      aliases: b.aliases,
      alwaysAsk: b.alwaysAsk,
      lowRisk: b.lowRisk,
      // Who has standing access, in words; agents still ask every time.
      access: [
        ...b.standing.map(handle),
        ...b.roles.map((role) => `every ${role}`),
        ...b.groups.map(
          (id) => `group ${groups.find((g) => g.id === id)?.name ?? id}`,
        ),
      ],
      personal: isPersonal(b),
      archived: Boolean(b.archivedAt),
    }));
  },
});
function validateAliases(aliases: Record<string, string>, variables: string[]) {
  if (Object.values(aliases).some((name) => !variables.includes(name)))
    validation("A service alias must identify a variable in this bundle.");
}
type Person = typeof actor.$inferSelect;
async function grantedGroups(ctx: RunContext, bundle: Bundle) {
  return bundle.groups.length
    ? ctx.db.select().from(keyGroup).where(inArray(keyGroup.id, bundle.groups))
    : [];
}
function standingPaths(
  bundle: Bundle,
  person: Person,
  groups: (typeof keyGroup.$inferSelect)[],
) {
  if (person.disabledAt || bundle.archivedAt) return [];
  const paths: string[] = [];
  if (person.id === bundle.ownerId) paths.push("bundle owner");
  if (bundle.standing.includes(person.id)) paths.push("person");
  if (bundle.roles.includes(person.role)) paths.push(`role ${person.role}`);
  for (const group of groups)
    if (group.members.includes(person.id)) paths.push(`group ${group.name}`);
  return paths;
}
export async function standing(
  ctx: RunContext,
  bundle: Bundle,
  person: Person,
) {
  return (
    standingPaths(bundle, person, await grantedGroups(ctx, bundle)).length > 0
  );
}
const groups = defineOp({
  name: "key.groups",
  mcp: "code-only",
  kind: "read",
  summary: "List the named groups used for bundle access.",
  input: z.strictObject({}),
  async handler(ctx) {
    return ctx.db.select().from(keyGroup);
  },
});
const group = defineOp({
  name: "key.group",
  mcp: "code-only",
  kind: "write",
  summary: "As workspace owner, set the exact people in a named access group.",
  positional: ["name"],
  input: z.strictObject({
    name: requestLine(80),
    members: z.array(actorRef).max(100),
  }),
  async handler(ctx, input) {
    if (ctx.actor.kind !== "human" || ctx.actor.role !== "owner")
      forbidden("Only the workspace owner manages groups.");
    requestText(input.name);
    const people = await Promise.all(
      [...new Set(input.members)].map((handle) => getActor(ctx, handle)),
    );
    if (people.some((p) => p.kind !== "human"))
      validation("Groups contain people.");
    const members = people.map((p) => p.id);
    const prev = await ctx.db.query.keyGroup.findFirst({
      where: eq(keyGroup.name, input.name),
    });
    return prev
      ? ctx.audit.update("key_group", prev, { members })
      : ctx.audit.insert("key_group", { name: input.name, members });
  },
});
const who = z.strictObject({
  bundle: slug,
  person: actorRef.optional(),
  role: z.enum(["member", "owner"]).optional(),
  group: requestLine(80).optional(),
});
async function subject(ctx: RunContext, input: z.output<typeof who>) {
  if ([input.person, input.role, input.group].filter(Boolean).length !== 1)
    validation("Choose exactly one person, role or group.");
  if (input.role)
    return {
      field: "roles" as const,
      value: input.role,
      people: (
        await ctx.db
          .select()
          .from(actor)
          .where(and(eq(actor.kind, "human"), eq(actor.role, input.role)))
      ).map((p) => p.id),
    };
  if (input.group) {
    const g = found(
      await ctx.db.query.keyGroup.findFirst({
        where: eq(keyGroup.name, input.group),
      }),
      "Group",
    );
    return { field: "groups" as const, value: g.id, people: g.members };
  }
  const p = await getActor(ctx, input.person ?? "", false);
  if (p.kind !== "human") validation("Choose a person.");
  return { field: "standing" as const, value: p.id, people: [p.id] };
}
const grant = defineOp({
  name: "key.grant",
  mcp: "code-only",
  kind: "write",
  summary: "Grant standing access to a person, role or group.",
  positional: ["bundle", "person"],
  input: who,
  async handler(ctx, input) {
    const bundle = await bundleByName(ctx, input.bundle, true);
    if (bundle.archivedAt) conflict("Bundle is archived.");
    const { field, value } = await subject(ctx, input);
    return ctx.audit.update("key_bundle", bundle, {
      [field]: [...new Set([...bundle[field], value])],
    });
  },
});
const rule = defineOp({
  name: "key.rule",
  mcp: "code-only",
  kind: "write",
  summary:
    "Preapprove your own agents on a low-risk bundle up to a time limit in minutes. Zero removes the rule.",
  positional: ["bundle"],
  input: z.strictObject({
    bundle: slug,
    maxMinutes: z.number().int().min(0).max(10080),
  }),
  async handler(ctx, input) {
    if (ctx.actor.kind !== "human")
      forbidden("Only people can vouch for their own agents.");
    const bundle = await bundleByName(ctx, input.bundle);
    if (bundle.archivedAt || (!bundle.lowRisk && input.maxMinutes))
      forbidden("The owner must enable low-risk rules on this bundle.");
    const rules = { ...bundle.rules };
    if (input.maxMinutes) rules[ctx.actor.id] = input.maxMinutes;
    else delete rules[ctx.actor.id];
    return ctx.audit.update("key_bundle", bundle, { rules });
  },
});
const revoke = defineOp({
  name: "key.revoke",
  mcp: "code-only",
  kind: "write",
  summary:
    "Remove one access path and end outstanding grants. List remaining paths per person and fetched values to rotate.",
  positional: ["bundle", "person"],
  input: who,
  async handler(ctx, input) {
    const bundle = await bundleByName(ctx, input.bundle, true);
    const { field, value, people } = await subject(ctx, input);
    const leases = await ctx.db
      .select()
      .from(keyLease)
      .where(
        and(
          eq(keyLease.bundleId, bundle.id),
          inArray(keyLease.personId, people),
        ),
      );
    const open = leases.filter(
      (lease) =>
        !lease.revokedAt &&
        lease.stage !== "refused" &&
        !(lease.expiresAt && Date.parse(lease.expiresAt) <= +ctx.now),
    );
    // A request the person has not vouched for yet is theirs alone, so its end
    // is a separate record; the owner's record of the withdrawal stays readable.
    const unvouched = open.filter((lease) => !lease.vouched);
    for (const lease of unvouched)
      await ctx.audit.update("key_lease", lease, {
        revokedAt: ctx.now.toISOString(),
      });
    if (unvouched.length)
      await ctx.audit.flush("Pending key requests ended with the access.");
    const updated = await ctx.audit.update("key_bundle", bundle, {
      [field]: bundle[field].filter((id) => id !== value),
    });
    for (const lease of open.filter((lease) => lease.vouched)) {
      await ctx.audit.update("key_lease", lease, {
        revokedAt: ctx.now.toISOString(),
        remindedAt: ctx.now.toISOString(),
      });
      await rotationReminder(ctx, bundle, lease, ctx.actor.id);
    }
    const reveals = await ctx.db
      .select({ names: keyAccess.names })
      .from(keyAccess)
      .where(
        and(
          eq(keyAccess.bundleId, bundle.id),
          inArray(keyAccess.actorId, people),
        ),
      );
    const affected = await ctx.db
      .select()
      .from(actor)
      .where(inArray(actor.id, people));
    const groups = await grantedGroups(ctx, updated);
    return {
      remainingAccess: affected.map((person) => ({
        person: person.handle,
        via: standingPaths(updated, person, groups),
      })),
      rotate: [
        ...new Set([
          ...leases.flatMap((l) => l.fetched),
          ...reveals.flatMap((r) => r.names),
        ]),
      ].map((n) => keyRef(bundle, n)),
      rotationUrl: bundle.rotationUrl,
    };
  },
});
export const bundleOps = [
  group,
  groups,
  create,
  list,
  update,
  archive,
  grant,
  revoke,
  rule,
] as const;
