import { randomBytes } from "node:crypto";
import { and, count, desc, eq, gt } from "drizzle-orm";
import { z } from "zod";
import {
  keyAccess,
  keyBundle,
  keyVersion,
  keyWorkspace,
} from "../db/schema.ts";
import { conflict, forbidden, found, validation } from "../errors.ts";
import { openServer, seal, serverKey, unseal } from "../sealed.ts";
import { defineOp, type RunContext } from "./define.ts";
import { slug } from "./fields.ts";
import {
  bundleByName,
  collectionOf,
  keyCatalog,
  keyRef,
  personalName,
  personOf,
  resolveRef,
  series,
  splitRef,
  standing,
  variable,
  visibleBundle,
} from "./key-bundles.ts";
import { activeGrants, approvedKey } from "./key-grants.ts";
import {
  assertPrivateCredentialInput,
  credentialValue,
} from "./request-secrets.ts";
import { requestText } from "./request-text.ts";

type Bundle = typeof keyBundle.$inferSelect;
type Version = typeof keyVersion.$inferSelect;
const entry = z.strictObject({ name: variable, credential: credentialValue });
/** NAME, or collection/NAME when several collections have it. */
const refName = z
  .string()
  .regex(
    /^(?:[a-z0-9][a-z0-9-]{0,79}\/)?[A-Z][A-Z0-9_]{0,79}$/,
    "Use NAME or collection/NAME, like orchard/DATABASE_URL.",
  );
const ref = z.strictObject({ name: refName, bundle: slug.optional() });
/** The key a reference names: the collection from `collection/NAME` or `bundle`. */
function target(i: { name: string; bundle?: string }) {
  const { collection, name } = splitRef(i.name);
  if (collection && i.bundle && collection !== i.bundle)
    validation(`Name the collection once: ${collection}/${name}.`);
  return { name, bundle: collection ?? i.bundle };
}
const metadata = ({ name, version, createdAt }: Version) => ({
  name,
  version,
  createdAt,
});
async function workspace(ctx: RunContext) {
  await ctx.db
    .insert(keyWorkspace)
    .values({ singleton: true })
    .onConflictDoNothing();
  return (await ctx.db.select().from(keyWorkspace))[0].identity;
}
function binding(
  space: string,
  row: Pick<Version, "bundleId" | "name" | "version">,
  purpose: "key" | "value",
) {
  return Buffer.from(
    JSON.stringify([
      "zack-keys-v1",
      space,
      row.bundleId,
      row.name,
      row.version,
      purpose,
    ]),
  );
}
export async function readValue(ctx: RunContext, row: Version) {
  const space = await workspace(ctx);
  const dek = openServer(binding(space, row, "key"), row.wrapped);
  try {
    return unseal(dek, binding(space, row, "value"), row.ciphertext).toString(
      "utf8",
    );
  } catch {
    conflict("The encrypted value failed authentication.");
  } finally {
    dek.fill(0);
  }
}
export async function versionsOf(
  ctx: RunContext,
  bundle: Bundle,
  name: string,
) {
  return ctx.db
    .select()
    .from(keyVersion)
    .where(and(eq(keyVersion.bundleId, bundle.id), eq(keyVersion.name, name)))
    .orderBy(desc(keyVersion.version));
}
async function resolve(
  ctx: RunContext,
  name: string,
  specified?: string,
): Promise<Bundle | undefined> {
  if (specified) return bundleByName(ctx, specified);
  const rows = await holders(ctx, name);
  if (rows.length > 1)
    validation(
      `${name} is in ${series(rows.map(collectionOf))}. Name one: ${series(
        rows.map((b) => keyRef(b, name)),
        "or",
      )}.`,
    );
  return rows[0];
}
/** The visible, open bundles that hold a name. */
async function holders(ctx: RunContext, name: string) {
  return (await keyCatalog(ctx)).filter((b) => b.variables.includes(name));
}
function owner(ctx: RunContext, bundle: Bundle) {
  if (ctx.actor.kind !== "human" || bundle.ownerId !== ctx.actor.id)
    forbidden("Only the bundle owner can edit this value.");
}
async function storeVersion(
  ctx: RunContext,
  bundle: Bundle,
  name: string,
  value: string,
) {
  const old = await versionsOf(ctx, bundle, name);
  const row = {
    bundleId: bundle.id,
    name,
    version: (old[0]?.version ?? 0) + 1,
  };
  const dek = randomBytes(32);
  try {
    const space = await workspace(ctx);
    const saved = await ctx.audit.insert("key_version", {
      ...row,
      wrapped: seal(serverKey(), binding(space, row, "key"), dek),
      ciphertext: seal(dek, binding(space, row, "value"), Buffer.from(value)),
    });
    for (const obsolete of old.slice(2))
      await ctx.audit.remove("key_version", obsolete);
    return metadata(saved);
  } finally {
    dek.fill(0);
  }
}
async function setValue(
  ctx: RunContext,
  item: z.output<typeof entry>,
  specified?: string,
  overwrite = true,
) {
  assertPrivateCredentialInput(ctx);
  requestText(item.name);
  if (Buffer.byteLength(item.credential) > 8192)
    validation("Limit a value to 8192 UTF-8 bytes.");
  const person = personOf(ctx.actor);
  if (!person) forbidden("An active human owner is required.");
  const own = personalName(person);
  // The personal bundle may not exist yet; it is created below.
  const personal = specified === "personal" || specified === own;
  // A name is unique within its collection: each project keeps its own
  // DATABASE_URL. Without a collection, the one that has the name, else
  // the personal one.
  let bundle = personal ? undefined : await resolve(ctx, item.name, specified);
  if (!bundle) {
    bundle = await ctx.db.query.keyBundle.findFirst({
      where: eq(keyBundle.name, own),
    });
    bundle ??= await ctx.audit.insert("key_bundle", {
      ownerId: person,
      name: own,
      purpose: "Persönliche technische Schlüssel",
      variables: [],
      machines: [],
    });
  }
  if (bundle.archivedAt)
    conflict(`Bundle ${bundle.name} is archived. Choose another bundle.`);
  if (bundle.ownerId !== person)
    forbidden("Only the owning person or their agent can add a key.");
  const old = await versionsOf(ctx, bundle, item.name);
  if (
    ctx.actor.kind === "agent" &&
    (old.length || bundle.variables.includes(item.name))
  )
    forbidden("Agents may add new keys for their person.");
  if (old.length && !overwrite)
    conflict("Import would overwrite an existing value. Confirm overwrite.");
  if (!bundle.variables.includes(item.name)) {
    if (bundle.variables.length >= 100)
      conflict("A bundle holds up to 100 names.");
    bundle = await ctx.audit.update("key_bundle", bundle, {
      variables: [...bundle.variables, item.name],
    });
  }
  return storeVersion(ctx, bundle, item.name, item.credential);
}
const set = defineOp({
  name: "key.set",
  mcp: "code-only",
  kind: "write",
  summary:
    "Store a technical key via private REST or zack keys set NAME (stdin).",
  input: ref.extend({ credential: credentialValue.optional() }),
  async handler(ctx, i) {
    if (ctx.via === "mcp")
      return { delivery: "Use zack keys set NAME with private stdin." };
    if (!i.credential) validation("Supply the value via private stdin.");
    const { name, bundle } = target(i);
    return setValue(
      ctx,
      { name: variable.parse(name), credential: i.credential },
      bundle,
    );
  },
});
const ingest = defineOp({
  name: "key.import",
  mcp: "code-only",
  kind: "write",
  summary: "Atomically import project variables using zack keys import <file>.",
  input: z.strictObject({
    entries: z.array(entry).min(1).max(100).optional(),
    bundle: slug.optional(),
    overwrite: z.boolean().default(false),
  }),
  async handler(ctx, i) {
    if (ctx.via === "mcp")
      return { delivery: "Use zack keys import <file> privately." };
    if (!i.entries) validation("Supply entries through private import.");
    if (new Set(i.entries.map((e) => e.name)).size !== i.entries.length)
      validation("Duplicate variable name.");
    const saved = [];
    for (const e of i.entries)
      saved.push(await setValue(ctx, e, i.bundle, i.overwrite));
    return saved;
  },
});
const get = defineOp({
  name: "key.get",
  kind: "read",
  summary: "Look up a key or service by name and return metadata.",
  positional: ["name"],
  input: z.strictObject({
    name: z.string().min(1).max(161),
    bundle: slug.optional(),
  }),
  async handler(ctx, i) {
    const catalog = i.bundle
      ? [await bundleByName(ctx, i.bundle)].filter(
          (b) => !b.archivedAt && visibleBundle(ctx, b),
        )
      : await keyCatalog(ctx);
    const { bundle, names } = resolveRef(catalog, i.name);
    if (names.length !== 1)
      validation(`Name one key: ${collectionOf(bundle)}/NAME.`);
    const [name] = names;
    const versions = await ctx.db
      .select({ version: keyVersion.version, createdAt: keyVersion.createdAt })
      .from(keyVersion)
      .where(and(eq(keyVersion.bundleId, bundle.id), eq(keyVersion.name, name)))
      .orderBy(desc(keyVersion.version));
    return {
      name,
      ref: keyRef(bundle, name),
      bundle: bundle.name,
      ownerId: bundle.ownerId,
      purpose: bundle.purpose,
      rotationUrl: bundle.rotationUrl,
      versions,
    };
  },
});
const versions = defineOp({
  name: "key.versions",
  mcp: "code-only",
  kind: "read",
  summary: "List retained versions and timestamps for a key.",
  positional: ["name"],
  input: ref,
  async handler(ctx, input) {
    const i = { ...input, ...target(input) };
    const b = found(await resolve(ctx, i.name, i.bundle), "Bundle");
    return (await versionsOf(ctx, b, i.name)).map(metadata);
  },
});
const restore = defineOp({
  name: "key.restore",
  mcp: "code-only",
  kind: "write",
  summary: "Restore a retained version as the latest value.",
  positional: ["name"],
  input: ref.extend({ version: z.number().int().positive() }),
  async handler(ctx, input) {
    const i = { ...input, ...target(input) };
    const b = found(await resolve(ctx, i.name, i.bundle), "Bundle");
    owner(ctx, b);
    if (b.archivedAt) conflict("Bundle is archived.");
    const old = found(
      (await versionsOf(ctx, b, i.name)).find((v) => v.version === i.version),
      "Version",
    );
    const saved = await storeVersion(ctx, b, i.name, await readValue(ctx, old));
    return { ...saved, restoredFrom: i.version };
  },
});
const move = defineOp({
  name: "key.move",
  mcp: "code-only",
  kind: "write",
  summary:
    "Move one key with its retained versions to another bundle you own. Open grants on both bundles end.",
  positional: ["name", "to"],
  input: ref.extend({ to: slug }),
  async handler(ctx, input) {
    const i = { ...input, ...target(input) };
    const from = found(await resolve(ctx, i.name, i.bundle), "Bundle");
    owner(ctx, from);
    const to = await bundleByName(ctx, i.to, true);
    if (from.id === to.id) return { name: i.name, bundle: to.name, moved: 0 };
    if (from.archivedAt || to.archivedAt) conflict("Bundle is archived.");
    if (to.variables.includes(i.name))
      conflict(
        `${collectionOf(to)} already has ${i.name}; a name is unique within its collection. Erase ${keyRef(to, i.name)} first, or move it to another collection.`,
      );
    if (to.variables.length >= 100) conflict("A bundle holds up to 100 names.");
    const space = await workspace(ctx);
    const versions = await versionsOf(ctx, from, i.name);
    for (const old of versions.toReversed()) {
      const row = { bundleId: to.id, name: i.name, version: old.version };
      const value = Buffer.from(await readValue(ctx, old));
      const dek = randomBytes(32);
      try {
        await ctx.audit.insert("key_version", {
          ...row,
          createdAt: old.createdAt,
          wrapped: seal(serverKey(), binding(space, row, "key"), dek),
          ciphertext: seal(dek, binding(space, row, "value"), value),
        });
      } finally {
        dek.fill(0);
        value.fill(0);
      }
      await ctx.audit.remove("key_version", old);
    }
    await ctx.audit.update("key_bundle", from, {
      revision: from.revision + 1,
      variables: from.variables.filter((n) => n !== i.name),
      aliases: Object.fromEntries(
        Object.entries(from.aliases).filter(([, n]) => n !== i.name),
      ),
    });
    await ctx.audit.update("key_bundle", to, {
      revision: to.revision + 1,
      variables: [...to.variables, i.name],
    });
    return {
      name: i.name,
      ref: keyRef(to, i.name),
      bundle: to.name,
      moved: versions.length,
    };
  },
});
const erase = defineOp({
  name: "key.erase",
  mcp: "code-only",
  kind: "write",
  summary: "Permanently erase all encrypted versions of one named key.",
  positional: ["name"],
  // Owners can erase keys whose variable names are now reserved.
  input: ref,
  async handler(ctx, input) {
    const i = { ...input, ...target(input) };
    const b = found(await resolve(ctx, i.name, i.bundle), "Bundle");
    owner(ctx, b);
    const versions = await versionsOf(ctx, b, i.name);
    for (const v of versions) await ctx.audit.remove("key_version", v);
    await ctx.audit.update("key_bundle", b, {
      revision: b.revision + 1,
      variables: b.variables.filter((n) => n !== i.name),
      aliases: Object.fromEntries(
        Object.entries(b.aliases).filter(([, n]) => n !== i.name),
      ),
    });
    return { erased: i.name, versions: versions.length };
  },
});
export async function countAttempt(ctx: RunContext) {
  if (ctx.via === "mcp") return;
  const since = new Date(+ctx.now - 60000).toISOString();
  const [recent] = await ctx.db
    .select({ n: count() })
    .from(keyAccess)
    .where(
      and(
        eq(keyAccess.actorId, ctx.actor.id),
        gt(keyAccess.createdAt, since),
        eq(keyAccess.action, "attempt"),
      ),
    );
  if (recent.n >= 30)
    conflict("Too many key access attempts. Try again in a minute.");
  await ctx.audit.insert("key_access", {
    actorId: ctx.actor.id,
    action: "attempt",
    names: [],
    createdAt: ctx.now.toISOString(),
  });
  await ctx.audit.flush("Attempted private key access.");
}
const reveal = defineOp({
  name: "key.reveal",
  mcp: "code-only",
  kind: "write",
  summary:
    "Explicitly reveal or copy one value to an authorized person; each action is audited.",
  positional: ["name"],
  input: ref.extend({
    intent: z.enum(["reveal", "copy"]),
    machine: z.string().max(120).optional(),
  }),
  prepare: countAttempt,
  async handler(ctx, input) {
    const i = { ...input, ...target(input) };
    if (ctx.via === "mcp")
      return {
        delivery: "Use the explicit reveal action in your private session.",
      };
    assertPrivateCredentialInput(ctx);
    if (ctx.actor.kind !== "human")
      forbidden("Only a person may reveal a value.");
    const b = found(await resolve(ctx, i.name, i.bundle), "Bundle");
    if (b.archivedAt) forbidden("Bundle is archived.");
    if (
      !(await standing(ctx, b, ctx.actor)) ||
      (b.alwaysAsk && b.ownerId !== ctx.actor.id)
    ) {
      const { lease } = await approvedKey(
        ctx,
        await activeGrants(ctx),
        i.name,
        i.machine,
        b.id,
      );
      await ctx.audit.update("key_lease", lease, {
        fetched: [...new Set([...lease.fetched, i.name])],
      });
    }
    const v = found((await versionsOf(ctx, b, i.name))[0], "Version");
    await ctx.audit.insert("key_access", {
      actorId: ctx.actor.id,
      action: i.intent,
      bundleId: b.id,
      names: [i.name],
    });
    return { value: await readValue(ctx, v) };
  },
});
const rewrap = defineOp({
  name: "key.rewrap",
  mcp: "code-only",
  kind: "write",
  summary:
    "As workspace owner, rewrap retained data keys under the active server key.",
  input: z.strictObject({}),
  async handler(ctx) {
    if (ctx.actor.kind !== "human" || ctx.actor.role !== "owner")
      forbidden("Only the workspace owner can rotate the server key.");
    const space = await workspace(ctx);
    const rows = await ctx.db.select().from(keyVersion);
    for (const row of rows) {
      const aad = binding(space, row, "key");
      const dek = openServer(aad, row.wrapped);
      try {
        await ctx.db
          .update(keyVersion)
          .set({ wrapped: seal(serverKey(), aad, dek) })
          .where(eq(keyVersion.id, row.id));
      } finally {
        dek.fill(0);
      }
    }
    await ctx.audit.insert("key_access", {
      actorId: ctx.actor.id,
      action: "rewrap",
      names: [],
    });
    return { rewrapped: rows.length };
  },
});
export const valueOps = [
  get,
  move,
  set,
  ingest,
  versions,
  restore,
  erase,
  reveal,
  rewrap,
] as const;
