import { readdirSync, readFileSync } from "node:fs";
import { createMcpHandler } from "@modelcontextprotocol/server";
import {
  callOp,
  type ManifestEntry,
  manifest,
  schema,
  visibleManifest,
} from "@zack/core";
import {
  type Area,
  type AreaState,
  areaIds,
  defaultAreaIds,
  placeArea,
} from "@zack/core/area-definitions";
import { createZackMcp, zackVersion } from "@zack/core/mcp";
import { formatResult } from "@zack/core/output";
import { createTestDb } from "@zack/core/testing";
import ts from "typescript";
import { defaultInboxKinds } from "../../../../packages/core/src/ops/collaboration";
import { groupedAddress } from "../../../../packages/core/src/tools";
import { shortcuts } from "../keyboard/shortcuts";
import { allNav, type NavItem } from "../shell/nav";
import { createCodeMcp } from "./code.server";
import { setup } from "./http.server";

type Contributors = Record<string, number>;
type Measure = { now: number; names: Contributors };
type Budget = {
  limit: number;
  target: number;
  why: string;
  baseline?: Contributors;
};

export const budget: Record<string, Budget> = JSON.parse(
  readFileSync(
    new URL("../../../../simplicity-budget.json", import.meta.url),
    "utf8",
  ),
);

function count(names: readonly string[]): Measure {
  const counts = new Map<string, number>();
  for (const name of names) counts.set(name, (counts.get(name) ?? 0) + 1);
  return { now: names.length, names: Object.fromEntries(counts) };
}

const sourceRoot = new URL("../", import.meta.url);
function parse(path: string) {
  return ts.createSourceFile(
    path,
    readFileSync(new URL(path, sourceRoot), "utf8"),
    ts.ScriptTarget.Latest,
    true,
  );
}

function jsx(node: ts.Node): ts.JsxOpeningLikeElement[] {
  const elements: ts.JsxOpeningLikeElement[] = [];
  function visit(child: ts.Node) {
    if (ts.isJsxSelfClosingElement(child) || ts.isJsxOpeningElement(child))
      elements.push(child);
    ts.forEachChild(child, visit);
  }
  visit(node);
  return elements;
}

const tag = (element: ts.JsxOpeningLikeElement) => element.tagName.getText();

// Resolve the actual arrays used by JSX without loading page components.
function array(source: ts.SourceFile, name: string) {
  const declaration = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((node) => [...node.declarationList.declarations])
    .find((node) => node.name.getText() === name);
  let value = declaration?.initializer;
  while (value && (ts.isAsExpression(value) || ts.isSatisfiesExpression(value)))
    value = value.expression;
  if (!value || !ts.isArrayLiteralExpression(value))
    throw new Error(
      `Update the simplicity counter for ${name} in ${source.fileName}.`,
    );
  return value.elements;
}

function literal(node: ts.Node | undefined) {
  if (!node || !ts.isStringLiteral(node))
    throw new Error("Expected a literal name in a simplicity source.");
  return node.text;
}

function property(node: ts.Expression, key: string) {
  if (!ts.isObjectLiteralExpression(node)) return undefined;
  return node.properties.find(
    (prop): prop is ts.PropertyAssignment =>
      ts.isPropertyAssignment(prop) && prop.name.getText() === key,
  )?.initializer;
}

function componentMarkup(source: ts.SourceFile, component: string) {
  const declaration = source.statements.find(
    (node): node is ts.FunctionDeclaration =>
      ts.isFunctionDeclaration(node) && node.name?.text === component,
  );
  const returned = declaration?.body?.statements.find(ts.isReturnStatement);
  if (!returned?.expression)
    throw new Error(
      `Update the simplicity counter for ${component} in ${source.fileName}.`,
    );
  let markup = returned.expression;
  while (ts.isParenthesizedExpression(markup)) markup = markup.expression;
  return markup;
}

function jsxAttribute(element: ts.JsxOpeningLikeElement, key: string) {
  return element.attributes.properties.find(
    (attr): attr is ts.JsxAttribute =>
      ts.isJsxAttribute(attr) && attr.name.getText() === key,
  )?.initializer;
}

const compactSource = (source: string) => source.replace(/\s+|,(?=\s*})/g, "");

function railDestinations(destinations: readonly NavItem[]) {
  const source = parse("shell/Rail.tsx");
  const links = jsx(source).filter((element) =>
    /^(a|Link|NavLink)$/.test(tag(element)),
  );
  const entries = links.map((element) =>
    jsxAttribute(
      element,
      tag(element) === "NavLink" ? "item" : "to",
    )?.getText(),
  );
  if (
    entries.join("|") !== '{item.to}|"/projekte/$slug"|"/"|{item}' ||
    !source.text.includes("navGroups.map(") ||
    !compactSource(source.text).includes(
      "group.items.filter((item)=>visible(item.to)).map(",
    )
  )
    throw new Error(
      "Count new Rail links through navGroups or update the rail counter.",
    );
  return count(destinations.map(({ to }) => to));
}

function jsxName(element: ts.JsxOpeningLikeElement) {
  for (const key of ["aria-label", "aria-labelledby", "label", "id"]) {
    const attribute = jsxAttribute(element, key);
    if (attribute && ts.isStringLiteral(attribute)) return attribute.text;
  }
  if (ts.isJsxOpeningElement(element)) {
    const text = element.parent.children
      .filter(ts.isJsxText)
      .map((child) => child.getText().trim())
      .filter(Boolean)
      .join(" ");
    if (text) return text;
  }
  return tag(element);
}

function composerControls() {
  const source = parse("tasks/Composer.tsx");
  const markup = componentMarkup(source, "ComposerForm");
  // The field pickers and visible toggle buttons share the same JSX row.
  const usesFields = (child: ts.Node) =>
    ts.isJsxExpression(child) &&
    child.expression?.getText().startsWith("primaryComposerFields");
  const row = jsx(markup).find(
    (opening): opening is ts.JsxOpeningElement =>
      ts.isJsxOpeningElement(opening) &&
      opening.parent.children.some(usesFields),
  );
  if (!row)
    throw new Error(
      "Update the simplicity counter for the composer metadata row.",
    );
  // The "more" disclosure (a button with aria-expanded) ends the count;
  // whatever it reveals sits behind it.
  const isMore = (child: ts.Node) =>
    ts.isJsxElement(child) &&
    tag(child.openingElement) === "button" &&
    jsxAttribute(child.openingElement, "aria-expanded") !== undefined;
  const extraMarkup = row.parent.children
    .filter((child) => !usesFields(child) && !isMore(child))
    .flatMap(jsx);
  if (
    extraMarkup.some(
      (element) =>
        !/^(Tooltip|IconPlus|IconBacklog|button|Button|input|Switch|Toggle)$/.test(
          tag(element),
        ),
    )
  )
    throw new Error(
      "Count the new capture-row control or wrapper in the simplicity budget.",
    );
  const extraControls = extraMarkup
    .filter((element) =>
      /^(button|Button|input|Switch|Toggle)$/.test(tag(element)),
    )
    .map(jsxName);
  return count([
    ...array(source, "primaryComposerFields").map(literal),
    ...extraControls,
  ]);
}

function inboxBoxes() {
  const markup = componentMarkup(parse("routes/_app/inbox.tsx"), "Inbox");
  const html = jsx(markup)
    .map(tag)
    .filter((name) => /^[a-z]/.test(name));
  if (
    html.filter((name) => name === "div").length !== 1 ||
    html.some((name) => !["div", "section", "aside", "article"].includes(name))
  )
    throw new Error(
      "Count new Inbox boxes as sections or extend the Inbox counter.",
    );
  return pagePanels(markup);
}

function agentSections() {
  return pagePanels(componentMarkup(parse("routes/_app/agents.tsx"), "Agents"));
}

function pagePanels(markup: ts.Node) {
  const boxes: string[] = [];
  function visit(node: ts.Node) {
    const opening = ts.isJsxElement(node) ? node.openingElement : node;
    if (
      ts.isJsxOpeningElement(opening) ||
      ts.isJsxSelfClosingElement(opening)
    ) {
      const name = tag(opening);
      if (name === "PageHeader") return;
      if (
        name !== "PageColumn" &&
        /^[A-Z]|^(section|aside|article)$/.test(name)
      ) {
        boxes.push(jsxName(opening));
        return;
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(markup);
  return count(boxes);
}

function memberSettings() {
  const markup = componentMarkup(
    parse("settings/Settings.tsx"),
    "SettingsForm",
  );
  if (!ts.isJsxElement(markup))
    throw new Error(
      "Update the simplicity counter for the member settings container.",
    );

  // SettingsForm renders the same panels for members and owners.
  // Look through layout divs. Footer actions and version text do not add panels.
  const sections: string[] = [];
  function visit(node: ts.Node) {
    // A panel behind `me.role === "owner" &&` is not a member's section.
    if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken &&
      /\brole\s*===\s*"owner"$/.test(node.left.getText())
    )
      return;
    const opening = ts.isJsxElement(node) ? node.openingElement : node;
    if (
      ts.isJsxOpeningElement(opening) ||
      ts.isJsxSelfClosingElement(opening)
    ) {
      const name = tag(opening);
      if (name === "form") sections.push("Profile");
      else if (
        !["Button", "VersionLine"].includes(name) &&
        /^[A-Z]|^section$/.test(name)
      )
        sections.push(jsxName(opening));
      if (name !== "div") return;
    }
    ts.forEachChild(node, visit);
  }
  for (const child of markup.children) visit(child);
  return count(sections);
}

function pageTabs() {
  const zeitTabs = array(parse("routes/_app/zeit.tsx"), "zeitTabs");
  const ids = (tabs: readonly ts.Expression[]) =>
    tabs.map((tab) => literal(property(tab, "id")));
  // The other areas render their tabs from `areaViews` (the menu behind
  // "Mehr Ansichten" is not a tab), so the counter reads the same arrays.
  const views = parse("shell/views.ts");
  const pages = {
    "alle.tsx": array(views, "alleTabs").map(literal),
    "backlog.tsx": array(views, "backlogTabs").map(literal),
    "asse.tsx": array(views, "asseTabs").map(literal),
    "ideen.index.tsx": array(views, "ideaTabs").map(literal),
    "projekte.$slug.tsx": array(views, "projectTabs").map(literal),
    "zeit.tsx": ids(zeitTabs),
  };
  const switchers: Record<string, [string, string]> = {
    "alle.tsx": ["routes/_app/alle.tsx", "{areaViews.alle}"],
    "asse.tsx": ["routes/_app/asse.tsx", "{areaViews.asse}"],
    "ideen.index.tsx": ["routes/_app/ideen.index.tsx", "{areaViews.ideen}"],
    "projekte.$slug.tsx": ["projects/ProjectHeader.tsx", "{areaViews.projekt}"],
  };
  for (const [page, [path, expected]] of Object.entries(switchers)) {
    const found = jsx(parse(path)).filter(
      (element) => tag(element) === "ViewSwitcher",
    );
    if (
      found.length !== 1 ||
      compactSource(jsxAttribute(found[0], "views")?.getText() ?? "") !==
        expected
    )
      throw new Error(`Update the simplicity tab sources for ${page}.`);
  }
  const routes = new URL("routes/_app/", sourceRoot);
  for (const file of readdirSync(routes, {
    recursive: true,
    encoding: "utf8",
  })) {
    if (!file.endsWith(".tsx")) continue;
    const source = readFileSync(new URL(file, routes), "utf8");
    if (!source.includes("<PageTabs")) continue;
    const tabs = jsx(parse(`routes/_app/${file}`)).filter(
      (element) => tag(element) === "PageTabs",
    );
    if (file === "backlog.tsx") {
      const expr = jsxAttribute(tabs[0], "tabs");
      const list =
        expr &&
        ts.isJsxExpression(expr) &&
        expr.expression &&
        ts.isArrayLiteralExpression(expr.expression)
          ? expr.expression.elements
          : null;
      if (
        tabs.length !== 1 ||
        !list ||
        JSON.stringify(ids(list)) !== JSON.stringify(pages["backlog.tsx"])
      )
        throw new Error(`Update the simplicity tab sources for ${file}.`);
      continue;
    }
    if (
      file !== "zeit.tsx" ||
      tabs.length !== 1 ||
      compactSource(jsxAttribute(tabs[0], "tabs")?.getText() ?? "") !==
        "{visible.map(({id,label})=>({id,label:t(label)}))}"
    )
      throw new Error(`Update the simplicity tab sources for ${file}.`);
    if (
      !compactSource(source).includes(
        'constvisible=zeitTabs.filter((item)=>!("owner"initem)||owner);',
      )
    )
      throw new Error("Update the member and owner time tab counts.");
  }
  return (owner: boolean): Measure => {
    const byPage = {
      ...pages,
      "zeit.tsx": ids(
        zeitTabs.filter((tab) => owner || !property(tab, "owner")),
      ),
    };
    return {
      now: Math.max(...Object.values(byPage).map((tabs) => tabs.length)),
      names: Object.fromEntries(
        Object.entries(byPage).flatMap(([page, tabs]) =>
          tabs.map((tab) => [`${page.replace(/\.tsx$/, "")}/${tab}`, 1]),
        ),
      ),
    };
  };
}

function helpShortcuts() {
  const source = parse("keyboard/HelpOverlay.tsx");
  const groups = array(source, "groups").map(literal);
  const registry = Object.entries(shortcuts)
    .filter(([, shortcut]) => groups.includes(shortcut.group))
    .map(([id]) => id);
  const inMarkup = jsx(componentMarkup(source, "HelpOverlay"))
    .filter(
      (element) =>
        tag(element) === "Kbd" &&
        jsxAttribute(element, "shortcut")?.getText() !== "{id}",
    )
    .map(
      (element) =>
        jsxAttribute(element, "keys")?.getText() ??
        jsxAttribute(element, "shortcut")?.getText() ??
        "Kbd",
    );
  return count([...registry, ...inMarkup]);
}

const origin = "https://zack.example.test";
function setupText() {
  // Always render the production route with the same origin length.
  const previous = process.env.BETTER_AUTH_URL;
  process.env.BETTER_AUTH_URL = origin;
  try {
    return setup(new Request(`${origin}/setup.md`)).text();
  } finally {
    if (previous === undefined) delete process.env.BETTER_AUTH_URL;
    else process.env.BETTER_AUTH_URL = previous;
  }
}

async function listTools(
  factory: Parameters<typeof createMcpHandler>[0],
  path: string,
) {
  const response = await createMcpHandler(factory).fetch(
    new Request(`${origin}${path}`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
        "mcp-protocol-version": "2025-11-25",
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }),
    }),
  );
  const payload = (await response.text()).match(/^data: (.*)$/m)?.[1];
  if (!response.ok || !payload)
    throw new Error(
      `Cannot measure ${path} tools/list (HTTP ${response.status}).`,
    );
  const {
    result,
  }: {
    result: {
      tools: {
        name: string;
        inputSchema: { properties?: { action?: { enum: string[] } } };
      }[];
    };
  } = JSON.parse(payload);
  return result;
}

const bytes = (value: string) => Buffer.byteLength(value, "utf8");
function toolListBytes(list: Awaited<ReturnType<typeof listTools>>): Measure {
  return {
    now: bytes(JSON.stringify(list)),
    names: Object.fromEntries(
      list.tools.flatMap((tool) => [
        [tool.name, bytes(JSON.stringify(tool))],
        ...(tool.inputSchema.properties?.action?.enum ?? []).map((action) => [
          `${tool.name}/${action}`,
          0,
        ]),
      ]),
    ),
  };
}

const defaultAreas = new Set<Area>(defaultAreaIds);
const defaultAreaState = Object.fromEntries(
  areaIds.map((id) => [id, defaultAreas.has(id)]),
) as AreaState;
const defaultNav = allNav.filter(({ to }) => {
  const area = placeArea(to);
  return !area || defaultAreaState[area];
});

async function freshAgentBrief(): Promise<Measure> {
  const { db, close } = await createTestDb();
  try {
    const now = new Date("2026-04-20T10:00:00Z");
    const [owner] = await db
      .insert(schema.actor)
      .values({
        kind: "human",
        role: "owner",
        // i18n-ignore: budget test fixture or developer diagnostic
        name: "Demo Owner",
        handle: "demo-owner",
      })
      .returning();
    const [agent] = await db
      .insert(schema.actor)
      .values({
        kind: "agent",
        // i18n-ignore: budget test fixture or developer diagnostic
        name: "Demo Agent",
        handle: "demo-agent",
        ownerId: owner.id,
      })
      .returning();
    const [project] = await db
      .insert(schema.project)
      .values({
        tier: "firma",
        slug: "demo",
        name: "Demo",
        // i18n-ignore: budget test fixture or developer diagnostic
        statusText: "Prepare the sample release.",
        statusAt: now.toISOString(),
      })
      .returning();
    const [task] = await db
      .insert(schema.task)
      .values([
        {
          // i18n-ignore: budget test fixture or developer diagnostic
          title: "Check the sample release",
          status: "todo",
          projectId: project.id,
          creatorId: owner.id,
          assigneeId: agent.id,
        },
        {
          // i18n-ignore: budget test fixture or developer diagnostic
          title: "Review the setup guide",
          status: "doing",
          projectId: project.id,
          creatorId: owner.id,
          assigneeId: agent.id,
          // i18n-ignore: budget test fixture or developer diagnostic
          blocker: "Waiting for the example screenshots.",
        },
      ])
      .returning();
    await db.insert(schema.inboxItem).values({
      kind: "assigned",
      actorId: agent.id,
      taskId: task.id,
    });

    const brief = await callOp(
      { db, actor: agent, now, via: "mcp", readonly: true, tz: "UTC" },
      "prime",
      { since: "last" },
    );
    const size = bytes(formatResult("prime", brief, { compact: true }));
    return { now: size, names: { "Fresh agent briefing": size } };
  } finally {
    await close();
  }
}

function unexpectedCall(): never {
  throw new Error("A budget check only lists tools.");
}

export async function measureSimplicity(
  operations: readonly ManifestEntry[],
  destinations: readonly NavItem[],
) {
  const [grouped, code, setupMarkdown, primeBrief] = await Promise.all([
    listTools(() => createZackMcp(operations, unexpectedCall), "/mcp"),
    listTools(
      () =>
        createCodeMcp(
          unexpectedCall,
          zackVersion,
          unexpectedCall,
          async () => defaultAreaState,
        ),
      "/mcp/code",
    ),
    setupText(),
    freshAgentBrief(),
  ]);
  const tabs = pageTabs();
  // Main renders the same destination links in both rail widths.
  const links = railDestinations(destinations);
  const measures: Record<string, Measure> = {
    "Rail destinations": links,
    "Compact rail icons": links,
    "Page tabs (member)": tabs(false),
    "Page tabs (owner)": tabs(true),
    "Capture meta controls": composerControls(),
    "Keyboard help shortcuts": helpShortcuts(),
    "Inbox stacks and boxes": inboxBoxes(),
    "Member settings sections": memberSettings(),
    "Agents page sections": agentSections(),
    "Prime brief bytes": primeBrief,
    // Desktop startup checks this allowlist against the published decoder fixture.
    "Desktop blocker kinds": count(
      defaultInboxKinds.filter(
        (kind: string) => kind === "request" || kind.startsWith("request_"),
      ),
    ),
    Operations: count(operations.map(({ name }) => name)),
    "Grouped MCP tools": count(grouped.tools.map(({ name }) => name)),
    "Grouped MCP bytes": toolListBytes(grouped),
    "Code Mode MCP bytes": toolListBytes(code),
    "Agent setup bytes": {
      now: bytes(setupMarkdown),
      names: Object.fromEntries(
        setupMarkdown
          .split(/(?=^## )/m)
          .map((section) => [
            section.split("\n", 1)[0].replace(/^#+ /, ""),
            bytes(section),
          ]),
      ),
    },
  };
  const groups = new Map<string, string[]>();
  for (const { name } of operations) {
    const [group] = groupedAddress(name);
    const names = groups.get(group) ?? [];
    names.push(name);
    groups.set(group, names);
  }
  for (const [group, names] of groups)
    measures[`Operations / ${group}`] = count(names);

  return measures;
}

export function measureDefaults() {
  return measureSimplicity(
    visibleManifest(manifest, defaultAreaState),
    defaultNav,
  );
}

export function budgetFailures(measures: Record<string, Measure>) {
  const operationsBaseline = Object.assign(
    {},
    ...Object.entries(budget)
      // i18n-ignore: budget test fixture or developer diagnostic
      .filter(([name]) => name.startsWith("Operations / "))
      .map(([, rule]) => rule.baseline),
  ) as Contributors;
  const failures = Object.entries(measures).flatMap(
    ([name, { now, names }]) => {
      const rule = Object.hasOwn(budget, name) ? budget[name] : undefined;
      if (rule && now <= rule.limit) return [];
      const baseline =
        rule?.baseline ?? (name === "Operations" ? operationsBaseline : {});
      const changed = Object.entries(names).flatMap(([key, weight]) =>
        !Object.hasOwn(baseline, key)
          ? [key]
          : weight > baseline[key]
            ? [
                `${key} (+${weight - baseline[key]}${name.endsWith("bytes") ? " bytes" : ""})`,
              ]
            : [],
      );
      return [
        `${name}: ${now} exceeds limit ${rule?.limit ?? 0}${rule ? "" : " (new measure)"}.
New or expanded: ${changed.join(", ") || "no new names (check the existing UI or payload)."}`,
      ];
    },
  );
  if (failures.some((failure) => failure.startsWith("Operations")))
    failures.push(
      // i18n-ignore: budget test fixture or developer diagnostic
      "If your branch adds operations, mark infrequent ones code-only, fold overlapping actions together, or raise each affected limit by exactly the excess and explain why in one line of the PR.",
    );
  else if (failures.length)
    failures.push(
      // i18n-ignore: budget test fixture or developer diagnostic
      'Fold it behind "more", make it a tab of an existing place, or mark the operation code-only.',
    );
  return failures;
}
