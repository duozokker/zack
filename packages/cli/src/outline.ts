import { createHash } from "node:crypto";
import { readdir, readFile, realpath, stat } from "node:fs/promises";
import { basename, isAbsolute, posix, relative, resolve } from "node:path";
import { unzipSync } from "fflate";
import { type Credentials, invoke, RemoteError, uploadFile } from "./client.ts";
import { Usage } from "./commands.ts";
import { type Node, redact, toMarkdown } from "./outline-markdown.ts";

type Branch = { id: string; children?: Branch[] };
type OutlineDoc = {
  id: string;
  title: string;
  data?: Node | string;
  createdAt?: string;
  updatedAt?: string;
  parentDocumentId?: string;
};
type Attachment = {
  id: string;
  key: string;
  name: string;
  contentType?: string;
};
type Collection = {
  collection: { name: string; id?: string; documentStructure?: Branch[] };
  documents: Record<string, OutlineDoc>;
  attachments?: Record<string, Attachment>;
};
type Entry = {
  slug: string;
  title: string;
  bodyMd: string;
  project?: string;
  parent?: string;
  depth: number;
  sort: number;
  section?: true;
};
type Asset = {
  marker: string;
  name: string;
  bytes: Uint8Array<ArrayBuffer>;
  mime: string;
};
type Location = { entry: number; field: string; lines: number[] };

const decoder = new TextDecoder();
const textDecoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const MAX_FILE = 10 * 1024 * 1024;
const MAX_ZIP = 256 * 1024 * 1024;

function parseJson(text: string, message: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    // JSON errors can contain private text.
    throw new Usage(message);
  }
}
function object(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}
function collection(value: unknown): value is Collection {
  return (
    object(value) &&
    object(value.collection) &&
    typeof value.collection.name === "string" &&
    object(value.documents)
  );
}
function within(root: string, child: string) {
  const path = relative(root, child);
  return (
    path !== ".." &&
    !path.startsWith("../") &&
    !path.startsWith("..\\") &&
    !isAbsolute(path)
  );
}
function safeArchivePath(name: string) {
  return (
    name !== "" &&
    !posix.isAbsolute(name) &&
    !name.includes("\\") &&
    !name.split("/").includes("..")
  );
}

async function exportFiles(path: string) {
  const info = await stat(path).catch(() => null);
  if (!info)
    throw new Usage("Outline export not found. Pass a ZIP or directory path.");
  if (info.isDirectory()) {
    const root = await realpath(path);
    const files = await readdir(root, { withFileTypes: true });
    const read = async (name: string) => {
      if (!safeArchivePath(name))
        throw new Usage("Outline export contains an invalid path.");
      const resolved = await realpath(resolve(root, name)).catch(() => null);
      if (!resolved || !within(root, resolved))
        throw new Usage(
          "Outline export is missing a file or points outside the export directory.",
        );
      if ((await stat(resolved)).size > MAX_FILE)
        throw new Usage("An Outline file is larger than 10 MB.");
      return new Uint8Array(await readFile(resolved));
    };
    return {
      collections: files
        .filter((file) => file.isFile() && file.name.endsWith(".json"))
        .map(({ name }) => name)
        .sort(),
      read,
      prefix: "",
    };
  }
  if (
    !info.isFile() ||
    !path.toLowerCase().endsWith(".zip") ||
    info.size > MAX_ZIP
  )
    throw new Usage("Pass an Outline export directory or a ZIP up to 256 MB.");
  let extracted: Record<string, Uint8Array>;
  try {
    let expanded = 0;
    extracted = unzipSync(await readFile(path), {
      filter(file) {
        if (
          !safeArchivePath(file.name) ||
          file.name.endsWith("/") ||
          file.name.startsWith("__MACOSX/")
        )
          return false;
        expanded += file.originalSize;
        if (expanded > MAX_ZIP || file.originalSize > MAX_FILE)
          throw new Error("Archive too large");
        return true;
      },
    });
  } catch {
    throw new Usage(
      "Cannot read the Outline ZIP. Check that it is intact and within the size limits.",
    );
  }
  const names = Object.keys(extracted);
  const collections = names
    .filter(
      (name) => name.endsWith(".json") && !name.split("/").includes("uploads"),
    )
    .sort();
  const base = collections.length ? posix.dirname(collections[0]) : ".";
  const prefix = base === "." ? "" : `${base}/`;
  return {
    collections,
    prefix,
    async read(name: string) {
      if (!Object.hasOwn(extracted, name))
        throw new Usage("Outline ZIP is missing an attachment.");
      return new Uint8Array(extracted[name]);
    },
  };
}

function stableSlug(id: string) {
  return `outline-${createHash("sha256").update(id).digest("hex").slice(0, 20)}`;
}

function attachmentFor(url: string, attachments: Map<string, Attachment>) {
  try {
    const path = new URL(url, "https://outline.invalid");
    if (path.pathname.endsWith("/api/attachments.redirect"))
      return attachments.get(path.searchParams.get("id") ?? "");
    const key = decodeURIComponent(path.pathname.replace(/^\//, ""));
    return key.startsWith("uploads/") ? attachments.get(key) : undefined;
  } catch {
    return undefined;
  }
}

export async function planImport(path: string, projectMapPath?: string) {
  const files = await exportFiles(path);
  const mapValue = projectMapPath
    ? parseJson(
        await readFile(projectMapPath, "utf8").catch(() => {
          throw new Usage("Cannot read --project-map.");
        }),
        "Project map must be JSON.",
      )
    : {};
  if (
    !object(mapValue) ||
    Object.values(mapValue).some(
      (item) =>
        typeof item !== "string" || !/^[a-z0-9][a-z0-9-]{0,79}$/.test(item),
    )
  )
    throw new Usage(
      "Map Outline collection names or IDs to Zack project slugs in the JSON file.",
    );
  const entries: Entry[] = [];
  const assets: Asset[] = [];
  const redactions: Location[] = [];
  const uninspected: { name: string; status: "nicht geprüft" }[] = [];
  let skipped = 0;
  let collectionCount = 0;
  const clean = (value: string, entry: number, field: string) => {
    const result = redact(value);
    if (result.lines.length)
      redactions.push({ entry, field, lines: result.lines });
    return result.text;
  };
  for (const name of files.collections) {
    const data = parseJson(
      decoder.decode(await files.read(name)),
      "Cannot parse an Outline JSON export file.",
    );
    if (!collection(data)) continue;
    collectionCount++;
    const { name: title, id, documentStructure } = data.collection;
    const project = (
      Object.hasOwn(mapValue, id ?? "")
        ? mapValue[id ?? ""]
        : Object.hasOwn(mapValue, title)
          ? mapValue[title]
          : undefined
    ) as string | undefined;
    const attachments = new Map(
      Object.values(data.attachments ?? {}).flatMap(
        (asset) =>
          [
            [asset.id, asset],
            [asset.key, asset],
          ] as const,
      ),
    );
    const section: Entry | undefined = project
      ? undefined
      : {
          slug: stableSlug(`collection:${id ?? title}`),
          title: clean(title, entries.length + 1, "collection"),
          bodyMd: "",
          depth: 0,
          sort: collectionCount - 1,
          section: true,
        };
    const documents = new Map(Object.entries(data.documents));
    const ordered = new Map<string | undefined, string[]>();
    const parents = new Map<string, string | undefined>();
    const place = (id: string, parent?: string) => {
      if (parents.has(id)) return;
      parents.set(id, parent);
      const siblings = ordered.get(parent) ?? [];
      siblings.push(id);
      ordered.set(parent, siblings);
    };
    const visit = (branch: Branch, parent?: string) => {
      place(branch.id, parent);
      for (const child of branch.children ?? []) visit(child, branch.id);
    };
    for (const branch of documentStructure ?? []) visit(branch);
    for (const [id, doc] of documents)
      place(id, doc.parentDocumentId ?? undefined);
    const visited = new Set<string>();
    const start = entries.length;
    if (section) entries.push(section);
    const assetById = new Map<string, Asset>();
    async function add(
      id: string,
      parent: string | undefined,
      depth: number,
      sort: number,
    ) {
      if (visited.has(id)) return;
      visited.add(id);
      const doc = documents.get(id);
      const ref = entries.length + 1;
      const used = new Map<string, Attachment>();
      const data =
        typeof doc?.data === "string"
          ? parseJson(doc.data, "Invalid ProseMirror document.")
          : doc?.data;
      const bodyMd =
        data && object(data) && typeof data.type === "string"
          ? clean(
              toMarkdown(data as Node, (url) => {
                if (redact(url).lines.length) return url;
                const asset = attachmentFor(url, attachments);
                if (!asset) return url;
                const marker = `/outline-file/${stableSlug(asset.id)}`;
                used.set(marker, asset);
                return marker;
              }),
              ref,
              "body",
            )
          : "";
      let anchor = parent;
      let childDepth = depth;
      if (doc && bodyMd.trim()) {
        const slug = stableSlug(`document:${doc.id || id}`);
        anchor = slug;
        childDepth = depth + 1;
        const dates = [doc.createdAt, doc.updatedAt].map((date) =>
          date && Number.isFinite(Date.parse(date))
            ? new Date(date).toISOString()
            : "—",
        );
        entries.push({
          slug,
          title: clean(doc.title, ref, "title").trim() || "Untitled",
          project,
          parent,
          depth,
          sort,
          bodyMd: `${bodyMd}\n\n_Outline · Created ${dates[0]} · Updated ${dates[1]}_`,
        });
        for (const [marker, attachment] of used) {
          if (!bodyMd.includes(marker) || assetById.has(attachment.id))
            continue;
          const original = await files.read(files.prefix + attachment.key);
          const filename = clean(
            basename(attachment.name || attachment.key),
            ref,
            "attachment name",
          );
          const mime = /^[\w!#$&^.+-]+\/[\w!#$&^.+-]+$/i.test(
            attachment.contentType ?? "",
          )
            ? (attachment.contentType ?? "application/octet-stream")
            : "application/octet-stream";
          let bytes = original;
          let value: string | undefined;
          let encoding: "utf8" | "latin1" = "utf8";
          // Export readers bound each attachment to MAX_FILE before decoding.
          if (!original.includes(0)) {
            try {
              value = textDecoder.decode(original);
            } catch {
              // Declared text in a legacy encoding: read it byte for byte.
              if (/^\s*text\//i.test(attachment.contentType ?? "")) {
                encoding = "latin1";
                value = Buffer.from(original).toString("latin1");
              }
            }
          }
          if (value === undefined)
            uninspected.push({ name: filename, status: "nicht geprüft" });
          else {
            const sanitized = clean(
              value,
              ref,
              `attachment ${assetById.size + 1}`,
            );
            if (sanitized !== value) bytes = Buffer.from(sanitized, encoding);
          }
          const asset = { marker, name: filename, bytes, mime };
          assetById.set(attachment.id, asset);
          assets.push(asset);
        }
      } else if (doc) skipped++;
      for (const [index, child] of (ordered.get(id) ?? []).entries())
        await add(child, anchor, childDepth, index);
    }
    for (const [index, id] of (ordered.get(undefined) ?? []).entries())
      await add(id, section?.slug, section ? 1 : 0, index);
    for (const id of documents.keys())
      await add(id, section?.slug, section ? 1 : 0, entries.length - start);
    if (section && entries.length === start + 1) entries.pop();
  }
  if (!collectionCount)
    throw new Usage(
      "No Outline collections found. Select the JSON export ZIP or directory.",
    );
  return { entries, assets, redactions, skipped, uninspected };
}

export async function importOutline(
  args: string[],
  getCredentials: () => Promise<Credentials | null>,
) {
  let path: string | undefined;
  let projectMap: string | undefined;
  let dryRun = false;
  for (let index = 0; index < args.length; index++) {
    const arg = args[index];
    if (arg === "--dry-run") dryRun = true;
    else if (arg === "--project-map") {
      projectMap = args[++index];
      if (!projectMap || projectMap.startsWith("--"))
        throw new Usage("--project-map needs a JSON file.");
    } else if (!path && !arg.startsWith("-")) path = arg;
    else
      throw new Usage(
        "Use zack import outline <export.zip|dir> [--project-map file] [--dry-run].",
      );
  }
  if (!path)
    throw new Usage(
      "Pass the export ZIP or directory. Run zack import outline --help.",
    );
  const { entries, assets, skipped, redactions, uninspected } =
    await planImport(path, projectMap);
  const data = {
    documents: entries.filter((entry) => !entry.section).length,
    collections: entries.filter((entry) => entry.section).length,
    attachments: assets.length,
    redactions: redactions.reduce((sum, item) => sum + item.lines.length, 0),
    skippedEmpty: skipped,
    locations: redactions,
    uninspected,
    attachmentBytes: assets.reduce(
      (sum, asset) => sum + asset.bytes.byteLength,
      0,
    ),
    tree: entries.map(({ title, depth, bodyMd, project, section }) => ({
      title,
      depth,
      bytes: Buffer.byteLength(bodyMd),
      project,
      section,
    })),
    created: 0,
    uploaded: 0,
    alreadyPresent: 0,
    dryRun,
  };
  if (dryRun || !entries.length) return data;

  const credentials = await getCredentials();
  if (!credentials)
    throw new RemoteError(
      "unauthorized",
      "Set ZACK_URL and ZACK_TOKEN or run zack login.",
    );
  for (const project of new Set(
    entries.flatMap(({ project }) => (project ? [project] : [])),
  ))
    await invoke(credentials, "project.get", { slug: project });
  const urls = new Map<string, string>();
  for (const entry of entries) {
    try {
      await invoke(credentials, "doc.get", { slug: entry.slug });
      data.alreadyPresent++;
      continue;
    } catch (error) {
      if (!(error instanceof RemoteError && error.code === "not_found"))
        throw error;
    }
    let bodyMd = entry.bodyMd;
    for (const asset of assets) {
      if (!bodyMd.includes(asset.marker)) continue;
      let url = urls.get(asset.marker);
      if (!url) {
        const uploaded = await uploadFile(
          credentials,
          new File([asset.bytes], asset.name, { type: asset.mime }),
        );
        data.uploaded++;
        url = `/api/v1/files/${uploaded.id}`;
        urls.set(asset.marker, url);
      }
      bodyMd = bodyMd.replaceAll(asset.marker, url);
    }
    await invoke(credentials, "doc.create", {
      slug: entry.slug,
      title: entry.title,
      bodyMd,
      parent: entry.parent,
      project: entry.project,
      sort: entry.sort,
    });
    data.created++;
  }
  return data;
}
