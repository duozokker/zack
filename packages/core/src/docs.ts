import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import type { Area, AreaState } from "./area-definitions.ts";

const rootCandidates = ["./docs/", "../docs/", "../../../docs/"];
function docsRoot() {
  const root = rootCandidates
    .map((path) => new URL(path, import.meta.url))
    .find((url) => existsSync(new URL("setup.md", url)));
  if (!root) throw new Error("Missing bundled Zack documentation.");
  return root;
}

function markdownFiles(directory: URL, pattern: RegExp) {
  return readdirSync(directory)
    .filter((file) => pattern.test(file))
    .sort();
}
const guideName = /^[a-z][a-z0-9-]*\.md$/;
const skillNamePattern = /^[a-z][a-z0-9-]*$/;
const stableTitles: Record<string, string> = {
  setup: "Connect a CLI or MCP client",
  time: "Time tracking, reports and Clockify import",
  deletion: "Delete workspace records safely",
  slack: "Slack integration",
  extraction: "Transcript and voice extraction",
};

export function parseFrontmatter(markdown: string): {
  meta: Record<string, string>;
  body: string;
} {
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/.exec(markdown);
  if (!match) return { meta: {}, body: markdown };
  const meta: Record<string, string> = {};
  for (const line of match[1].split(/\r?\n/)) {
    const field = /^([a-zA-Z0-9_-]+):\s*(.*)$/.exec(line);
    if (!field) continue;
    let value = field[2].trim();
    if (
      (value.startsWith('"') && value.endsWith('"')) ||
      (value.startsWith("'") && value.endsWith("'"))
    ) {
      value = value.slice(1, -1).replace(/\\"/g, '"');
    }
    meta[field[1]] = value;
  }
  return { meta, body: match[2].trimStart() };
}

function skillPaths(root: URL) {
  return [
    "SKILL.md",
    ...markdownFiles(new URL("agents/skill/references/", root), guideName).map(
      (file) => `references/${file}`,
    ),
  ];
}

function workflowSkillNames(root: URL) {
  const directory = new URL("agents/skills/", root);
  if (!existsSync(directory)) return [];
  return readdirSync(directory, { withFileTypes: true })
    .filter(
      (entry) =>
        entry.isDirectory() &&
        skillNamePattern.test(entry.name) &&
        existsSync(new URL(`${entry.name}/SKILL.md`, directory)),
    )
    .map((entry) => entry.name)
    .sort();
}

function workflowSkillPaths(root: URL, name: string) {
  const refsDir = new URL(`agents/skills/${name}/references/`, root);
  const refs = existsSync(refsDir)
    ? markdownFiles(refsDir, guideName).map((file) => `references/${file}`)
    : [];
  return ["SKILL.md", ...refs];
}

function promptFiles(root: URL) {
  const directory = new URL("agents/prompts/", root);
  if (!existsSync(directory)) return [];
  return markdownFiles(directory, guideName);
}

function docPaths(root: URL) {
  return new Map<string, string>([
    ...markdownFiles(root, guideName).map(
      (file) => [file.slice(0, -3), file] as const,
    ),
    ...markdownFiles(new URL("integrations/", root), guideName).map(
      (file) => [file.slice(0, -3), `integrations/${file}`] as const,
    ),
    ...skillPaths(root).map(
      (file) =>
        [
          file === "SKILL.md"
            ? "skill"
            : `skill/${file.slice("references/".length, -3)}`,
          `agents/skill/${file}`,
        ] as const,
    ),
    ...workflowSkillNames(root).flatMap((name) =>
      workflowSkillPaths(root, name).map(
        (file) =>
          [
            file === "SKILL.md"
              ? `skills/${name}`
              : `skills/${name}/${file.slice("references/".length, -3)}`,
            `agents/skills/${name}/${file}`,
          ] as const,
      ),
    ),
    ...promptFiles(root).map(
      (file) =>
        [`prompt/${file.slice(0, -3)}`, `agents/prompts/${file}`] as const,
    ),
  ]);
}

const guideAreas: Record<string, Area> = {
  time: "time",
  ideen: "ideas",
  asse: "asse",
  wiki: "wiki",
  "skill/time": "time",
  "skill/ideen": "ideas",
  "skill/asse": "asse",
  "skill/wiki": "wiki",
  slack: "slack",
  runner: "runner",
  "skill/runner": "runner",
  keys: "keys",
  "skill/keys": "keys",
  "skill/meetings": "meetings",
  "skills/zack-idea": "ideas",
};

export function guideArea(name: string): Area | undefined {
  return Object.hasOwn(guideAreas, name) ? guideAreas[name] : undefined;
}

function readDoc(root: URL, name: string, file: string, areas?: AreaState) {
  let markdown = readFileSync(new URL(file, root), "utf8");
  if (areas && name === "skill") {
    markdown = markdown
      .split("\n")
      .filter((line) => {
        const match = /references\/([a-z-]+)\.md/.exec(line);
        const area = match && guideArea(`skill/${match[1]}`);
        return !area || areas[area];
      })
      .join("\n");
  }
  if (areas && name === "skill/code-mode" && !areas.wiki)
    markdown = markdown.replace(
      /^## Patch a phrase across matching pages[\s\S]*?(?=^If a run fails)/m,
      "",
    );
  if (areas && name === "skill/code-mode" && (!areas.time || !areas.wiki))
    markdown = markdown.replace(
      /^## Publish weekly time totals[\s\S]*?(?=^## |$(?![\s\S]))/m,
      "",
    );
  const { meta } = parseFrontmatter(markdown);
  const title =
    stableTitles[name] ??
    /^# (.+)$/m.exec(markdown)?.[1] ??
    meta.title ??
    meta.name ??
    name;
  return { name, title, markdown };
}

export function bundledDocs(areas?: AreaState) {
  const root = docsRoot();
  return new Map(
    [...docPaths(root)]
      .filter(([name]) => {
        const area = guideArea(name);
        return !areas || !area || areas[area];
      })
      .map(([name, file]) => [name, readDoc(root, name, file, areas)]),
  );
}

export function bundledDoc(name: string, areas?: AreaState) {
  const root = docsRoot();
  const file = docPaths(root).get(name);
  return file === undefined ? undefined : readDoc(root, name, file, areas);
}

export function readBundledDoc(name: string) {
  const guide = bundledDoc(name);
  if (!guide) throw new Error(`Missing bundled Zack documentation: ${name}.`);
  return guide.markdown;
}

export function skillBundle(serverVersion: string, areas?: AreaState) {
  const root = docsRoot();
  const files = Object.fromEntries(
    skillPaths(root).flatMap((file) => {
      const name =
        file === "SKILL.md"
          ? "skill"
          : `skill/${file.slice("references/".length, -3)}`;
      const area = guideArea(name);
      return areas && area && !areas[area]
        ? []
        : [[file, readDoc(root, name, `agents/skill/${file}`, areas).markdown]];
    }),
  );
  const digest = createHash("sha256")
    .update(JSON.stringify(files))
    .digest("hex");
  return { version: `${serverVersion}.${digest}`, files };
}

/** The setup paths besides the shell one, served at `/setup/<name>.md`. */
export const setupPages = ["mcp", "chat", "http", "more"] as const;
export function readSetupPage(name: string) {
  if (!(setupPages as readonly string[]).includes(name)) return undefined;
  return readFileSync(new URL(`setup/${name}.md`, docsRoot()), "utf8");
}

/** The Slack app manifest the Slack guide points at. */
export function readSlackManifest() {
  return readFileSync(new URL("slack-manifest.yaml", docsRoot()), "utf8");
}

export type SkillBundleEntry = {
  name: string;
  description: string;
  files: Record<string, string>;
};

export type PromptBundleEntry = {
  name: string;
  title: string;
  whenToUse: string;
  markdown: string;
};

export type SkillSetBundle = {
  version: string;
  skills: Record<string, SkillBundleEntry>;
  prompts: Record<string, PromptBundleEntry>;
};

export function skillSetDigest(
  skills: Record<string, { files: Record<string, string> }>,
  prompts: Record<string, { markdown: string }> = {},
) {
  const flat: Record<string, string> = {};
  for (const name of Object.keys(skills).sort()) {
    const files = skills[name].files;
    for (const file of Object.keys(files).sort()) {
      flat[`skills/${name}/${file}`] = files[file];
    }
  }
  for (const name of Object.keys(prompts).sort()) {
    flat[`prompts/${name}.md`] = prompts[name].markdown;
  }
  return createHash("sha256").update(JSON.stringify(flat)).digest("hex");
}

export function skillSetBundle(serverVersion: string): SkillSetBundle {
  const root = docsRoot();
  const skills: Record<string, SkillBundleEntry> = {};

  const baseFiles = Object.fromEntries(
    skillPaths(root).map((file) => [
      file,
      readFileSync(new URL(`agents/skill/${file}`, root), "utf8"),
    ]),
  );
  const baseMeta = parseFrontmatter(baseFiles["SKILL.md"]).meta;
  skills.zack = {
    name: baseMeta.name || "zack",
    description: baseMeta.description || "",
    files: baseFiles,
  };

  for (const name of workflowSkillNames(root)) {
    const files = Object.fromEntries(
      workflowSkillPaths(root, name).map((file) => [
        file,
        readFileSync(new URL(`agents/skills/${name}/${file}`, root), "utf8"),
      ]),
    );
    const meta = parseFrontmatter(files["SKILL.md"]).meta;
    skills[name] = {
      name: meta.name || name,
      description: meta.description || "",
      files,
    };
  }

  const prompts: Record<string, PromptBundleEntry> = {};
  for (const file of promptFiles(root)) {
    const name = file.slice(0, -3);
    const markdown = readFileSync(
      new URL(`agents/prompts/${file}`, root),
      "utf8",
    );
    const { meta } = parseFrontmatter(markdown);
    prompts[name] = {
      name,
      title: meta.title || name,
      whenToUse: meta.when_to_use || "",
      markdown,
    };
  }

  const digest = skillSetDigest(skills, prompts);
  return { version: `${serverVersion}.${digest}`, skills, prompts };
}
