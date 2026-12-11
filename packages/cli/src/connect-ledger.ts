import { createHash, randomUUID } from "node:crypto";
import { lstat, readFile, realpath, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import {
  applyEdits,
  type Edit,
  findNodeAtLocation,
  getNodeValue,
  type JSONPath,
  modify,
  type ParseError,
  parseTree,
} from "jsonc-parser";
import { parse as parseToml } from "smol-toml";
import { directory, ProfileBusy, saveJson, withOwnedLock } from "./client.ts";
import { mkdir, rename, rm, writeFile } from "./home-fs.ts";
import type { Harness } from "./hook-events.ts";
import type { StandingIdentity } from "./standing-block.ts";

const digest = (text: string) =>
  createHash("sha256").update(text).digest("hex");
export function entryHash(value: unknown): string {
  return digest(
    JSON.stringify(value, (_key, item) =>
      item && typeof item === "object" && !Array.isArray(item)
        ? Object.fromEntries(
            Object.keys(item)
              .sort()
              .map((key) => [key, item[key]]),
          )
        : item,
    ),
  );
}

type Entry = {
  id: string;
  path: string;
  before: string | null;
  after: string;
  offset: number;
  length: number;
  bytes?: number;
  original: string;
  hash: string;
  insertedToml?: string;
  json?: {
    path: JSONPath;
    array: boolean;
    hash: string;
    created?: JSONPath;
    createdHash?: string;
    arrayCreated?: boolean;
  };
};
export type ConnectLedger = {
  schema: 1;
  identity: StandingIdentity;
  profile: string;
  runnerExpected?: boolean;
  hooksVersion?: string;
  skillsAttempt?: string;
  refreshRetry?: { version: string; attempts: number; after: number };
  reportAfter?: number;
  runnerProfiles?: string[];
  harnesses: Harness[];
  skills: { harness: Harness; root: string }[];
  entries: Entry[];
};

const receipt = () => join(directory, "connect-install.json");
export async function readConnectLedger(): Promise<ConnectLedger | null> {
  const raw = await readFile(receipt(), "utf8").catch(
    (error: NodeJS.ErrnoException) => {
      if (error.code !== "ENOENT") throw error;
      return null;
    },
  );
  if (raw === null) return null;
  const ledger = JSON.parse(raw) as ConnectLedger;
  if (ledger.schema !== 1 || !Array.isArray(ledger.entries))
    throw new Error("Invalid Zack connect ledger.");
  return ledger;
}
export async function saveConnectLedger(ledger: ConnectLedger | null) {
  if (ledger) await saveJson(receipt(), ledger);
  else await rm(receipt(), { force: true });
}

export async function withConnectLock<T>(
  callback: () => Promise<T>,
  deadline = Date.now(),
) {
  const lock = join(directory, "connect-install.lock");
  try {
    return await withOwnedLock(lock, callback, deadline);
  } catch (error) {
    if (!(error instanceof ProfileBusy)) throw error;
    throw new ProfileBusy(
      `Another Zack setup holds ${lock}. If it stopped, remove the lock directory and retry.`,
    );
  }
}

export async function readLocal(path: string) {
  try {
    return await readFile(path, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw error;
  }
}

export async function connectFilePath(path: string) {
  try {
    return await realpath(path);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    const link = await lstat(path).catch((failure: NodeJS.ErrnoException) => {
      if (failure.code !== "ENOENT") throw failure;
      return null;
    });
    if (link?.isSymbolicLink())
      throw new Error(`Repair the dangling link at ${path}.`);
    return path;
  }
}

function validateConfig(path: string, value: string | null) {
  if (value === null) return;
  if (path.endsWith(".toml")) parseToml(value);
  if (path.endsWith(".json") || path.endsWith(".jsonc")) tree(value, path);
}

export class ConfigChanged extends Error {
  constructor(path: string) {
    super(`Configuration changed: ${path}`);
  }
}

async function writeLocal(
  path: string,
  value: string | null,
  expected: string | null,
) {
  validateConfig(path, value);
  if (value === null) {
    if ((await readLocal(path)) !== expected) throw new ConfigChanged(path);
    await rm(path, { force: true });
    return;
  }
  await mkdir(dirname(path), { recursive: true });
  const mode = await stat(path).then(
    ({ mode }) => mode & 0o777,
    () => 0o600,
  );
  const temp = `${path}.${randomUUID()}.tmp`;
  try {
    await writeFile(temp, value, { flag: "wx", mode });
    if ((await readLocal(path)) !== expected) throw new ConfigChanged(path);
    await rename(temp, path);
  } finally {
    await rm(temp, { force: true });
  }
}

function tree(raw: string, path: string) {
  const errors: ParseError[] = [];
  const parsed = parseTree(raw, errors, { allowTrailingComma: true });
  if (errors.length || parsed?.type !== "object")
    throw new Error(`${path} needs a JSON object.`);
  return parsed;
}

export type InstallState = "added" | "current" | "kept";
export class ConnectFiles {
  constructor(readonly ledger: ConnectLedger) {}

  private async place(
    id: string,
    path: string,
    before: string | null,
    edit: Edit,
    json?: Entry["json"],
    insertedToml?: string,
  ) {
    const original =
      before?.slice(edit.offset, edit.offset + edit.length) ?? "";
    // The receipt contains offsets, hashes and whitespace, never old config values.
    if (original.trim()) throw new Error(`Cannot safely edit ${path}.`);
    const after = applyEdits(before ?? "", [edit]);
    validateConfig(path, after);
    const entry: Entry = {
      id,
      path,
      before: before === null ? null : digest(before),
      after: digest(after),
      offset: edit.offset,
      length: edit.content.length,
      bytes: Buffer.byteLength(edit.content),
      original,
      hash: digest(edit.content),
      insertedToml,
      json,
    };
    this.ledger.entries.push(entry);
    await saveConnectLedger(this.ledger);
    try {
      await writeLocal(path, after, before);
    } catch (error) {
      this.ledger.entries.splice(this.ledger.entries.indexOf(entry), 1);
      await saveConnectLedger(this.ledger);
      throw error;
    }
    return "added" as const;
  }

  private previous(id: string, path: string, raw: string | null) {
    const index = this.ledger.entries.findIndex(
      (entry) => entry.id === id && entry.path === path,
    );
    if (index < 0) return false;
    const before = raw === null ? null : digest(raw);
    if (this.ledger.entries[index].before !== before) return true;
    // The configuration write may have been interrupted after saving the receipt.
    this.ledger.entries.splice(index, 1);
    return false;
  }

  async insertText(
    id: string,
    path: string,
    content: string,
    atStart = false,
    replace = false,
  ): Promise<InstallState> {
    path = await connectFilePath(path);
    const raw = await readLocal(path);
    if (this.previous(id, path, raw)) {
      const entry = this.ledger.entries.find(
        (item) => item.path === path && item.id === id,
      );
      const range = entry && raw !== null && textRange(raw, entry);
      if (!entry || !range || raw === null) return "kept";
      if (digest(content) === entry.hash) return "current";
      if (!replace) return "kept";
      await this.replaceOwned(entry, raw, range.offset, entry.length, content);
      return "added";
    }
    const offset = atStart
      ? Number(raw?.startsWith("\uFEFF") ?? false)
      : (raw?.length ?? 0);
    return this.place(id, path, raw, { offset, length: 0, content });
  }

  async insertGeneratedToml(
    id: string,
    path: string,
    before: string,
    after: string,
  ) {
    path = await connectFilePath(path);
    const previous = this.ledger.entries.find(
      (entry) => entry.id === id && entry.path === path,
    );
    if (previous) {
      const range = textRange(before, previous);
      if (!range) return "kept" as const;
      const prefix = before.slice(0, range.offset);
      const suffix = before.slice(range.offset + previous.length);
      if (
        !after.startsWith(prefix) ||
        !after.endsWith(suffix) ||
        after.length < prefix.length + suffix.length
      )
        throw new Error("Codex changed unrelated configuration.");
      await this.replaceOwned(
        previous,
        before,
        range.offset,
        previous.length,
        after.slice(prefix.length, after.length - suffix.length),
        undefined,
        true,
      );
      return "added" as const;
    }
    let offset = 0;
    while (offset < before.length && before[offset] === after[offset]) offset++;
    const length = after.length - before.length;
    if (length <= 0 || before.slice(offset) !== after.slice(offset + length))
      throw new Error("Codex reformatted the configuration.");
    const content = after.slice(offset, offset + length);
    return this.place(
      id,
      path,
      before,
      { offset, length: 0, content },
      undefined,
      content,
    );
  }

  async json(
    id: string,
    path: string,
    at: JSONPath,
    value: unknown,
    array = false,
  ): Promise<InstallState> {
    path = await connectFilePath(path);
    const original = await readLocal(path);
    const raw = original?.trim() ? original : "{}";
    const parsed = tree(raw, path);
    const node = findNodeAtLocation(parsed, at);
    const hash = entryHash(value);
    if (
      array &&
      node?.type === "array" &&
      node.children?.some((child) => entryHash(getNodeValue(child)) === hash)
    )
      return "current";
    if (!array && node && entryHash(getNodeValue(node)) === hash)
      return "current";
    if (this.previous(id, path, original)) {
      const entry = this.ledger.entries.find(
        (item) => item.id === id && item.path === path,
      );
      if (!entry?.json || original === null) return "kept";
      if (JSON.stringify(entry.json.path) !== JSON.stringify(at)) {
        if (node && (node.type !== "array" || !array)) return "kept";
        for (let count = 1; count < at.length; count++) {
          const parent = findNodeAtLocation(parsed, at.slice(0, count));
          if (parent && parent.type !== "object") return "kept";
        }
        await this.remove((candidate) => candidate === entry);
        if (this.ledger.entries.includes(entry)) return "kept";
        return this.json(id, path, at, value, array);
      }
      if (!node) return "kept";
      const item = array
        ? node.children?.find(
            (child) => entryHash(getNodeValue(child)) === entry.json?.hash,
          )
        : entryHash(getNodeValue(node)) === entry.json.hash
          ? node
          : undefined;
      if (!item) return "kept";
      await this.replaceOwned(
        entry,
        raw,
        item.offset,
        item.length,
        JSON.stringify(value),
        hash,
      );
      return "added";
    }
    if (!array && node)
      return entryHash(getNodeValue(node)) === hash ? "current" : "kept";
    if (array && node && node.type !== "array")
      throw new Error(`${path} has an invalid ${at.join(".")}.`);
    let created: JSONPath | undefined;
    for (let count = 1; count <= at.length; count++) {
      const prefix = at.slice(0, count);
      const parent = findNodeAtLocation(parsed, prefix);
      if (!parent) {
        created = prefix;
        break;
      }
      if (count < at.length && parent.type !== "object")
        throw new Error(`${path} has an invalid ${prefix.join(".")}.`);
    }
    const updates = modify(raw, array ? [...at, -1] : at, value, {});
    if (updates.length !== 1) throw new Error(`Cannot safely edit ${path}.`);
    const [edit] = updates;
    const updated = applyEdits(raw, updates);
    const scaffold =
      created && findNodeAtLocation(tree(updated, path), created);
    const createdHash = scaffold
      ? entryHash(getNodeValue(scaffold))
      : undefined;
    return this.place(
      id,
      path,
      original,
      original?.trim()
        ? edit
        : { offset: 0, length: original?.length ?? 0, content: updated },
      {
        path: at,
        array,
        hash,
        created,
        createdHash,
        arrayCreated: array && !node,
      },
    );
  }

  async remove(include: (entry: Entry) => boolean) {
    const messages: string[] = [];
    for (const entry of [...this.ledger.entries].reverse().filter(include)) {
      try {
        const raw = await readLocal(entry.path);
        const length = entry.length;
        const before = raw?.slice(0, entry.offset);
        const after = raw?.slice(entry.offset + length);
        if (raw === null || digest(raw) === entry.before) {
          // A removed entry, or a setup interrupted before the write.
        } else if (digest(raw) === entry.after) {
          await writeLocal(
            entry.path,
            entry.before === null
              ? null
              : `${before ?? ""}${entry.original}${after ?? ""}`,
            raw,
          );
          messages.push(`Removed ${entry.id} from ${entry.path}.`);
        } else if (
          entry.json
            ? await removeJson(raw, entry, messages)
            : await removeText(raw, entry)
        ) {
          messages.push(`Removed ${entry.id} from ${entry.path}.`);
        } else {
          messages.push(
            `Kept changed or missing ${entry.id} in ${entry.path}.`,
          );
          continue;
        }
        this.ledger.entries.splice(this.ledger.entries.indexOf(entry), 1);
        await saveConnectLedger(this.ledger);
      } catch {
        messages.push(`Could not remove ${entry.id} from ${entry.path}.`);
      }
    }
    return messages;
  }

  async replaceBlock(path: string, old: string, replacement: string) {
    const raw = await readLocal(path);
    if (raw === null) return;
    const entry = this.ledger.entries.find(
      (item) => item.path === path && item.id === "standing block",
    );
    const range = entry && textRange(raw, entry);
    if (!entry || !range || !raw.includes(old)) return;
    // Keep the original insertion boundary, including the Cursor frontmatter.
    const { offset } = range;
    const inserted = raw
      .slice(offset, offset + entry.length)
      .replace(old, replacement);
    await this.replaceOwned(entry, raw, offset, entry.length, inserted);
  }

  private async replaceOwned(
    entry: Entry,
    raw: string,
    offset: number,
    length: number,
    value: string,
    jsonHash?: string,
    generatedToml = false,
  ) {
    const next = raw.slice(0, offset) + value + raw.slice(offset + length);
    validateConfig(entry.path, next);
    const exact = digest(raw) === entry.after;
    const updated = { ...entry };
    if (generatedToml) updated.insertedToml = value;
    if (!exact) updated.after = "";
    if (exact) {
      updated.length += value.length - length;
      const inserted = next.slice(entry.offset, entry.offset + updated.length);
      updated.hash = digest(inserted);
      updated.bytes = Buffer.byteLength(inserted);
      updated.after = digest(next);
    } else if (!entry.json) {
      // Text entries can still be removed by their insertion hash after a move.
      updated.offset = offset;
      updated.length = value.length;
      updated.bytes = Buffer.byteLength(value);
      updated.hash = digest(value);
    }
    if (entry.json && jsonHash) {
      const created =
        entry.json.created &&
        findNodeAtLocation(tree(next, entry.path), entry.json.created);
      const oldCreated =
        entry.json.created &&
        findNodeAtLocation(tree(raw, entry.path), entry.json.created);
      updated.json = {
        ...entry.json,
        hash: jsonHash,
        createdHash:
          created &&
          oldCreated &&
          entryHash(getNodeValue(oldCreated)) === entry.json.createdHash
            ? entryHash(getNodeValue(created))
            : entry.json.createdHash,
      };
    }
    const index = this.ledger.entries.indexOf(entry);
    this.ledger.entries[index] = updated;
    await saveConnectLedger(this.ledger);
    try {
      await writeLocal(entry.path, next, raw);
    } catch (error) {
      this.ledger.entries[index] = entry;
      await saveConnectLedger(this.ledger);
      throw error;
    }
  }
}

function textRange(raw: string, entry: Entry) {
  if (
    digest(raw.slice(entry.offset, entry.offset + entry.length)) === entry.hash
  )
    return { offset: entry.offset };
  if (entry.insertedToml && digest(entry.insertedToml) === entry.hash) {
    const offset = raw.indexOf(entry.insertedToml);
    return offset >= 0 && raw.indexOf(entry.insertedToml, offset + 1) === -1
      ? { offset }
      : undefined;
  }
  // Find moved blocks without recording originals from the instruction file.
  const markers =
    entry.id === "standing block"
      ? /^<!-- zack:begin /gm
      : /^# zack connect:/gm;
  for (const match of raw.matchAll(markers)) {
    for (const padding of [0, 1, 2]) {
      const offset = match.index - padding;
      if (
        offset >= 0 &&
        digest(raw.slice(offset, offset + entry.length)) === entry.hash
      )
        return { offset };
    }
  }
}

async function removeText(raw: string, entry: Entry) {
  const range = textRange(raw, entry);
  if (!range) return false;
  const next =
    raw.slice(0, range.offset) + raw.slice(range.offset + entry.length);
  await writeLocal(
    entry.path,
    next || (entry.before === null ? null : ""),
    raw,
  );
  return true;
}

function separator(raw: string, from: number, to: number) {
  const match = /,|\/\*[\s\S]*?\*\/|\/\/[^\r\n]*/g;
  for (const token of raw.slice(from, to).matchAll(match))
    if (token[0] === ",") return from + token.index;
}

async function removeJson(raw: string, entry: Entry, messages: string[]) {
  const json = entry.json;
  if (!json) return false;
  const parsed = tree(raw, entry.path);
  const node = findNodeAtLocation(parsed, json.path);
  if (!node) return false;
  const index = json.array
    ? node.children?.findIndex(
        (child) => entryHash(getNodeValue(child)) === json.hash,
      )
    : undefined;
  if (
    json.array
      ? index === undefined || index < 0
      : entryHash(getNodeValue(node)) !== json.hash
  )
    return false;
  const created = json.created && findNodeAtLocation(parsed, json.created);
  const target =
    created && entryHash(getNodeValue(created)) === json.createdHash
      ? (json.created ?? json.path)
      : (json.arrayCreated && node.children?.length === 1) ||
          index === undefined
        ? json.path
        : [...json.path, index];
  const children = node.children ?? [];
  const item = index === undefined ? undefined : children[index];
  const nextSibling = index === undefined ? undefined : children[index + 1];
  let next: string;
  if (item && index !== undefined && target.length > json.path.length) {
    // Remove the element and one separator, leaving unrelated comments intact.
    const previous = children[index - 1];
    const end = item.offset + item.length;
    const delimiter = previous
      ? separator(raw, previous.offset + previous.length, item.offset)
      : nextSibling
        ? separator(raw, end, nextSibling.offset)
        : separator(raw, end, node.offset + node.length - 1);
    const edits = [{ offset: item.offset, length: item.length, content: "" }];
    if (delimiter !== undefined)
      edits.push({ offset: delimiter, length: 1, content: "" });
    next = applyEdits(raw, edits);
  } else {
    next = applyEdits(raw, modify(raw, target, undefined, {}));
  }
  await writeLocal(entry.path, next, raw);
  if (nextSibling && entry.id.startsWith("hook codex "))
    messages.push(
      "Review later Codex hooks again in /hooks if removing Zack shifted their trust entries.",
    );
  return true;
}

export async function ledgerEntryPresent(entry: Entry) {
  const raw = await readLocal(entry.path);
  if (raw === null) return false;
  if (!entry.json) return !!textRange(raw, entry);
  const node = findNodeAtLocation(tree(raw, entry.path), entry.json.path);
  return (
    !!node &&
    (entry.json.array
      ? !!node.children?.some(
          (child) => entryHash(getNodeValue(child)) === entry.json?.hash,
        )
      : entryHash(getNodeValue(node)) === entry.json.hash)
  );
}
