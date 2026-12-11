import { existsSync, readdirSync, readFileSync } from "node:fs";
import { relative } from "node:path";
import ts from "typescript";
import { alleViews, shortcuts } from "../../apps/web/src/keyboard/shortcuts.ts";
import { optionalParity } from "./areas.mjs";
import { componentKeys } from "./component-keys.mjs";
import { desktopKeyEvidence, desktopKeyTable } from "./desktop-keys.mjs";
import { webBindings } from "./handlers.mjs";
import { desktopOperations } from "./operations.mjs";
import { nativeCommands } from "./palette.mjs";
import { placementErrors } from "./placement.mjs";
import { webRoutes } from "./routes.mjs";
import { key } from "./shortcuts.mjs";
import { scanWeb, webProgram } from "./web.mjs";
import { paletteEntries, paletteRecords } from "./web-palette.mjs";

const web = "apps/web/src/",
  desktop = "apps/desktop/src/";
const read = (f) => readFileSync(f, "utf8");
const catalogueDir = "packages/i18n/messages/";
const messages = Object.assign(
  {},
  ...readdirSync(catalogueDir)
    .filter((file) => file.endsWith(".json"))
    .map((file) => JSON.parse(read(catalogueDir + file))),
);
function germanMessage(key) {
  const title = messages[key]?.de;
  if (!title) throw Error(`Missing message ${key}`);
  return title;
}
const rustMessageKeys = new Map(
  Object.keys(messages).map((key) => [
    key
      .replaceAll(".", "_")
      .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
      .toLowerCase(),
    key,
  ]),
);
function germanRustMessage(name) {
  return germanMessage(rustMessageKeys.get(name) ?? name);
}
function translatedKey(node) {
  return ts.isCallExpression(node) &&
    node.expression.getText() === "t" &&
    node.arguments.length === 1 &&
    ts.isStringLiteralLike(node.arguments[0])
    ? node.arguments[0].text
    : undefined;
}
const inventory = { web: new Map(), desktop: new Map() };
// Every file that has an identity, for entries that record where a shared one is missing.
const placed = { web: new Map(), desktop: new Map() };
function add(file, kind, id) {
  const side = file.startsWith(web) ? "web" : "desktop";
  const map = inventory[side];
  if (!id) throw Error(`Empty ${kind} in ${file}`);
  const identity = `${kind} ${id}`;
  if (!map.has(identity)) map.set(identity, file);
  if (!placed[side].has(identity)) placed[side].set(identity, new Set());
  placed[side].get(identity).add(file);
}
function files(root) {
  if (!existsSync(root)) throw Error(`Missing source tree ${root}`);
  return readdirSync(root, { recursive: true })
    .map((f) => root + f)
    .sort();
}
const wf = files(web),
  df = files(desktop);
const uiFiles = wf.filter(
  (f) =>
    /\.tsx?$/.test(f) &&
    !/\/server\/|\/routes\/api[/.]|\.server\.|\.test\.|\.gen\.|\/routes\/(?:mcp|skills\.|llms|setup|install|cli\.)/.test(
      f,
    ),
);
const program = webProgram(uiFiles);
for (const file of uiFiles) componentKeys(program, file);
scanWeb(program, uiFiles, web, (file, op) => add(file, "operation", op));
desktopOperations(
  df
    .filter((f) => f.endsWith(".rs") && !/\/mock/.test(f))
    .map((f) => [f, read(f)]),
  (f, op) => add(f, "operation", op),
);

const state = `${desktop}state.rs`,
  main = `${desktop}main.rs`;
const paths = new Map();
for (const [, screen, path] of read(state)
  .split("fn path(self)")[1]
  .split("\n    }")[0]
  .matchAll(/Self::(\w+)\s*=>\s*"([^"]+)"/g)) {
  paths.set(screen, path);
  add(state, "route", path);
}
for (const [, screen] of read(state)
  .split("enum Screen {")[1]
  .split("}")[0]
  .matchAll(/^\s*(\w+),/gm)) {
  if (!paths.has(screen)) throw Error(`Missing Screen path for ${screen}`);
}
const links = `${desktop}desktop.rs`;
for (const [target, screen, param = "$slug"] of [
  ["Project", "Projects"],
  ["Doc", "Wiki"],
  ["Meeting", "Meetings", "$id"],
]) {
  if (
    read(links).includes(`.map(Target::${target})`) &&
    read(main).includes(`desktop::Target::${target}(`)
  )
    add(links, "route", `${paths.get(screen)}/${param}`);
}
webRoutes(wf, read, add);
const webKeys = `${web}keyboard/shortcuts.ts`,
  shell = `${desktop}shell.rs`,
  keysFile = `${desktop}keys.rs`;
const bind = (file, id, k) => add(file, "shortcut", `${id} @ ${k}`);
// One table: its rows are the desktop's bindings, its G rows its navigation. Keys inside a
// text field (group Text) are the web's editor and form handlers, which its table leaves out.
const keyTable = desktopKeyTable(keysFile, read(keysFile), germanRustMessage);
desktopKeyEvidence(
  keyTable,
  df
    .filter((f) => f.endsWith(".rs") && !/\/mock/.test(f))
    .map((f) => [f, read(f)]),
);
for (const row of keyTable) {
  if (row.group === "Text") continue;
  for (const k of row.keys) {
    bind(keysFile, row.id, key(k));
    if (row.id.startsWith("nav.") && k.startsWith("g "))
      add(keysFile, "navigation", `${row.id} @ ${key(k)}`);
  }
}
// Expires when the desktop Inbox decodes the server's blocker/record role.
const desktopApi = `${desktop}api.rs`;
if (!/struct InboxRow \{[^}]*\brole\b/.test(read(desktopApi)))
  add(desktopApi, "implementation", "Inbox without the record role");
// Expire when the desktop shows the change a person's own agent applied to
// their page (with its one-step revert), the fixed marker on a page, the
// duplicate-tasks line and the source check's lines.
const desktopRust = files(desktop).filter((f) => f.endsWith(".rs"));
if (!desktopRust.some((f) => read(f).includes("doc_change")))
  add(
    `${web}inbox/cards/doc-change.card.tsx`,
    "implementation",
    "wiki change record with one-step revert",
  );
if (
  !desktopRust.some(
    (f) => f.startsWith(`${desktop}wiki/`) && /\bfixed\s*:/.test(read(f)),
  )
)
  add(`${web}wiki/DocMemory.tsx`, "implementation", "wiki page fixed marker");
if (!desktopRust.some((f) => read(f).includes("task_duplicates")))
  add(
    `${web}inbox/InboxDigest.tsx`,
    "implementation",
    "digest line for near-duplicate tasks",
  );
// The nightly source check reports as digest lines: a correction shown in
// full with its one-click accept, and a statement no source backs.
if (!desktopRust.some((f) => read(f).includes("fact_flag")))
  add(
    `${web}inbox/InboxDigest.tsx`,
    "implementation",
    "digest lines of the nightly source check",
  );
// The navigation handler reads this list separately from the help overlay.
const nav = `${web}shell/nav.ts`,
  navIds = new Map();
function navItem(node) {
  if (ts.isObjectLiteralExpression(node)) {
    const prop = (name) =>
      node.properties.find((p) => p.name?.getText() === name)?.initializer;
    const to = prop("to"),
      shortcut = prop("shortcut");
    if (to) {
      if (
        !ts.isStringLiteral(to) ||
        (shortcut && !ts.isStringLiteral(shortcut))
      )
        throw Error(`Computed navigation entry in ${nav}`);
      navIds.set(to.text, shortcut?.text);
    }
  }
  ts.forEachChild(node, navItem);
}
navItem(ts.createSourceFile(nav, read(nav), ts.ScriptTarget.Latest, true));
const bound = new Set();
for (const file of wf.filter((f) => /\.tsx?$/.test(f) && !f.includes(".test.")))
  webBindings(file, read(file), navIds, alleViews, (id) => {
    if (!shortcuts[id]) throw Error(`${file} binds unknown shortcut ${id}`);
    bound.add(id);
  });
for (const [id, def] of Object.entries(shortcuts)) {
  if (!bound.has(id)) throw Error(`${webKeys} declares unbound shortcut ${id}`);
  for (const k of def.keys) bind(webKeys, id, key(k));
}
for (const id of navIds.values())
  for (const k of shortcuts[id]?.keys ?? [])
    add(nav, "navigation", `${id} @ ${key(k)}`);

const palette = `${web}keyboard/CommandPalette.tsx`,
  sheets = `${desktop}views/sheets.rs`;
const commands = new Map(
  Object.entries({
    Freigeben: "Entwurf freigeben",
    Verwerfen: "Entwurf verwerfen",
    Erledigt: "Als erledigt markieren",
    Backlog: "In den Backlog",
    Zuweisen: "Zuweisen …",
    Priorität: "Priorität ändern …",
    "Projekt verschieben": "In anderes Projekt …",
    "Blocker setzen Blockiert": "Blocker setzen …",
    "Öffnen Details": "Details öffnen",
    "Papierkorb Löschen": "In den Papierkorb",
    Tastenkürzel: "Tastenkürzel anzeigen",
    Seitenleiste: "Seitenleiste ein- oder ausklappen",
  }),
);
// Families of templated record ids in a data-driven palette. Search hits
// share the desktop's "find" identities; recents repeat entries counted
// elsewhere (null); the rest are web-only and name what they do.
const recordFamilies = new Map(
  Object.entries({
    "task:": "find task",
    "person-task:": "find task",
    "project:": "find project",
    "idea:": "find idea",
    "asset:": "find asset",
    "win:": "find win",
    "doc:": "find doc",
    "person:": "find person",
    "recent:": null,
    "pin:new:": "Neue Aufgabe im aktuellen Projekt",
    "pin:timeline:": "Timeline des aktuellen Projekts",
    "pin:tasks:": "Aufgaben des aktuellen Projekts",
    "verb:due-parsed:": "Fällig setzen: erkanntes Datum",
    "verb:assign-to:": "Zuweisen an eine Person",
    "history:": "Verlauf eines Zeitraums",
  }),
);
function command(file, title) {
  add(file, "command", title);
}
paletteEntries(program, palette, (node, checker, value) => {
  const item = (title) =>
    command(
      relative(".", node.getSourceFile().fileName),
      commands.get(title) ?? title,
    );
  function staticValue(expr) {
    if (ts.isStringLiteralLike(expr)) return expr.text;
    const message = translatedKey(expr);
    if (message) return germanMessage(message);
    const type = checker.getTypeAtLocation(expr);
    if (type.isStringLiteral()) return type.value;
    throw Error(
      `${expr.getSourceFile().fileName}:${expr.getSourceFile().getLineAndCharacterOfPosition(expr.getStart()).line + 1} unsupported palette value ${expr.getText()}`,
    );
  }
  const where = (n) =>
    `${n.getSourceFile().fileName}:${n.getSourceFile().getLineAndCharacterOfPosition(n.getStart()).line + 1}`;
  const records =
    !ts.isStringLiteral(value) && paletteRecords(checker, value.expression);
  if (records)
    for (const { id, label } of records) {
      if (ts.isStringLiteralLike(id)) {
        if (ts.isConditionalExpression(label))
          for (const arm of [label.whenTrue, label.whenFalse])
            item(staticValue(arm));
        else item(staticValue(label));
        continue;
      }
      if (!ts.isTemplateExpression(id))
        throw Error(`${where(id)} unsupported palette record id`);
      const family = id.head.text;
      if (family === "dest:" && label.getText() === "shortcuts[id].label")
        for (const v of alleViews) item(shortcuts[`alle.${v}`].label);
      else if (
        family === "dest:" &&
        ["item.label", "t(item.label)"].includes(label.getText())
      )
        for (const path of navIds.keys()) item(`go ${path}`);
      else if (recordFamilies.has(family)) {
        const title = recordFamilies.get(family);
        if (title) item(title);
      } else throw Error(`${where(id)} unrecognized palette identity`);
    }
  else if (ts.isStringLiteral(value)) item(value.text);
  else {
    const expr = value.expression;
    if (ts.isConditionalExpression(expr))
      for (const arm of [expr.whenTrue, expr.whenFalse]) item(staticValue(arm));
    else if (expr.getText() === "shortcuts[id].label")
      for (const v of alleViews) item(shortcuts[`alle.${v}`].label);
    else if (ts.isTemplateExpression(expr)) {
      if (expr.head.text === "Gehe zu ")
        for (const path of navIds.keys()) item(`go ${path}`);
      else if (
        ["task-", "project-", "idea-", "asset-", "win-", "doc-"].includes(
          expr.head.text,
        )
      )
        item(`find ${expr.head.text.slice(0, -1)}`);
      else
        throw Error(
          `${node.getSourceFile().fileName}:${node.getSourceFile().getLineAndCharacterOfPosition(node.getStart()).line + 1} unrecognized palette identity`,
        );
    } else item(staticValue(expr));
  }
});
const menu = read(sheets)
  .split("pub fn palette_entries")[1]
  .split("pub fn run_palette")[0];
nativeCommands(
  sheets,
  read(sheets),
  (id) => command(sheets, id),
  germanRustMessage,
);
for (const [, title] of menu.matchAll(/\('\w',\s*"([^"]+)"\)/g))
  command(sheets, title);
for (const [, name] of menu.matchAll(/\('\w',\s*messages::(\w+)\(\)\)/g))
  command(sheets, germanRustMessage(name));
// Record and query entries carry the web identity family they answer.
const entryKinds = {
  Task: "find task",
  Project: "find project",
  Doc: "find doc",
  Person: "find person",
  Idea: "find idea",
  PinNew: "Neue Aufgabe im aktuellen Projekt",
  PinTimeline: "Timeline des aktuellen Projekts",
  PinTasks: "Aufgaben des aktuellen Projekts",
  Due: "Fällig setzen: erkanntes Datum",
  AssignTo: "Zuweisen an eine Person",
  History: "Verlauf eines Zeitraums",
  Asset: "find asset",
  Win: "find win",
};
for (const [, kind] of menu.matchAll(
  /Entry::(?!Command|Screen|Layout|Context)(\w+)\(/g,
)) {
  if (!entryKinds[kind])
    throw Error(`${sheets}: name the web identity of palette entry ${kind}`);
  command(sheets, entryKinds[kind]);
}
if (menu.includes("Entry::Screen(screen)"))
  for (const name of ["NAV", "MORE"]) {
    const list = read(state)
      .split(`pub const ${name}:`)[1]
      .split("= [")[1]
      .split("];")[0];
    for (const [, screen] of list.matchAll(/Screen::(\w+)/g))
      command(sheets, `go ${paths.get(screen)}`);
  }
if (menu.includes("task_commands(")) {
  const commands = read(shell).split("pub fn task_commands")[1].split("\n}")[0];
  for (const [, title] of commands.matchAll(/"([^"]+)"/g))
    command(shell, title);
  for (const [, name] of commands.matchAll(/messages::(\w+)\(\)/g))
    command(shell, germanRustMessage(name));
}

const settings = `${web}settings/Settings.tsx`,
  native = `${desktop}views/settings.rs`;
const settingsFiles = new Set([settings]);
const checker = program.getTypeChecker();
const versionModule = program.getSourceFile(`${web}lib/build-info.ts`);
const versionLabel = checker
  .getExportsOfModule(checker.getSymbolAtLocation(versionModule))
  .find((symbol) => symbol.name === "buildLabel");

for (const f of settingsFiles) {
  const source = read(f);
  const ast = program.getSourceFile(f);
  for (const statement of ast.statements) {
    if (!ts.isImportDeclaration(statement)) continue;
    const module = statement.moduleSpecifier.text;
    if (!module.startsWith("./")) continue;
    const component = `${f.slice(0, f.lastIndexOf("/") + 1) + module.slice(2)}.tsx`;
    if (!existsSync(component)) continue;
    const names = statement.importClause?.namedBindings?.elements ?? [];
    if (names.some((n) => new RegExp(`<${n.name.text}\\b`).test(source)))
      settingsFiles.add(component);
  }
  function section(node) {
    if (
      ts.isJsxExpression(node) &&
      ts.isJsxElement(node.parent) &&
      node.expression &&
      ts.isIdentifier(node.expression)
    ) {
      const symbol = checker.getSymbolAtLocation(node.expression);
      if (
        symbol &&
        (symbol.flags & ts.SymbolFlags.Alias
          ? checker.getAliasedSymbol(symbol)
          : symbol) === versionLabel
      )
        add(f, "settings", "Version");
    }
    if (
      ts.isJsxElement(node) &&
      /^h[23]$/.test(node.openingElement.tagName.getText())
    ) {
      let title = "";
      for (const child of node.children) {
        if (ts.isJsxText(child)) title += child.text;
        else if (
          ts.isJsxExpression(child) &&
          child.expression &&
          ts.isStringLiteralLike(child.expression)
        )
          title += child.expression.text;
        else if (
          ts.isJsxExpression(child) &&
          child.expression &&
          ts.isCallExpression(child.expression) &&
          child.expression.expression.getText() === "t" &&
          child.expression.arguments.length === 1 &&
          ts.isStringLiteralLike(child.expression.arguments[0])
        )
          title += germanMessage(translatedKey(child.expression));
        else
          throw Error(
            `${f}:${ast.getLineAndCharacterOfPosition(child.getStart()).line + 1} unsupported settings heading`,
          );
      }
      add(f, "settings", title.trim());
    }
    if (
      ts.isJsxOpeningElement(node) &&
      node.tagName.getText() === "form" &&
      node.attributes.properties.some(
        (p) =>
          p.name?.getText() === "onSubmit" &&
          p.initializer?.expression?.getText() === "save",
      )
    )
      add(f, "settings", "profile");
    ts.forEachChild(node, section);
  }
  section(ast);
}
for (const [, title] of read(native).matchAll(
  /label\(\s*"([^"]+)",\s*EYEBROW/g,
))
  add(native, "settings", title);
for (const [, name] of read(native).matchAll(
  /label\(\s*messages::(\w+)\(\),\s*EYEBROW/g,
)) {
  add(native, "settings", germanRustMessage(name));
}
// The web's VersionLine renders buildLabel; the desktop's version_line formats build_label().
{
  const update = `${desktop}views/update.rs`;
  const line =
    read(update).split("pub fn version_line")[1]?.split("\n}")[0] ?? "";
  if (
    /update::version_line\(/.test(read(native)) &&
    /build_label\(\)/.test(line)
  )
    add(update, "settings", "Version");
}
for (const [f, profile, account] of [
  [settings, null, "await signOut()"],
  [native, '"settings-save"', '"settings-sign-out"'],
]) {
  if (profile && read(f).includes(profile)) add(f, "settings", "profile");
  if (read(f).includes(account)) add(f, "settings", "account");
}
for (const [f, marker, id] of [
  [`${web}wiki/editor/CodeBlockView.tsx`, "<ArtifactFrame", "HTML artifact"],
])
  if (existsSync(f) && read(f).includes(marker)) add(f, "platform", id);
// What a person saw is what a write bills or books: a client sends back the
// draft's revision or the suggestion's key within the call's payload.
for (const [id, op, field] of [
  [
    "invoice hand-off sends the draft revision",
    "time.invoice_handoff",
    "revision",
  ],
  ["invoice marking sends the draft revision", "time.invoice", "revision"],
  ["suggestion accept sends its fingerprint", "time.add", "suggestion"],
])
  for (const f of [...uiFiles, ...df.filter((f) => f.endsWith(".rs"))]) {
    const text = read(f);
    for (const call of text.matchAll(
      new RegExp(`"${op.replace(".", "\\.")}"`, "g"),
    ))
      if (text.slice(call.index, call.index + 400).includes(field))
        add(f, "implementation", id);
  }
// Keys page search and compact collapsible rows (with `/` focusing search) must stay in step.
{
  const webKeysPage = `${web}keys/KeysPage.tsx`;
  const webKeysText = read(webKeysPage);
  if (
    webKeysText.includes("filterBundles") &&
    webKeysText.includes("KEY_COLLAPSE_THRESHOLD") &&
    /\buseShortcut\(\s*"search"/.test(webKeysText)
  )
    add(
      webKeysPage,
      "implementation",
      "keys search and collapsible collections",
    );
  const desktopKeysPage = `${desktop}views/keys.rs`;
  const desktopKeysText = read(desktopKeysPage);
  if (
    desktopKeysText.includes("match_bundle") &&
    desktopKeysText.includes("COLLAPSE_THRESHOLD") &&
    desktopKeysText.includes('"keys-search"')
  )
    add(
      desktopKeysPage,
      "implementation",
      "keys search and collapsible collections",
    );
}

export function compare() {
  const allowed = new Map();
  const placements = [];
  const lists = ["exceptions.json"];
  lists.push("open-gaps.json");
  for (const list of lists)
    for (const entry of JSON.parse(read(new URL(list, import.meta.url)))) {
      const { side, items, reason, branch, where } = entry;
      if (
        !reason ||
        !items.length ||
        !inventory[side] ||
        (list === "open-gaps.json" && !branch)
      )
        throw Error(`Incomplete parity entry in ${list}`);
      if (where) {
        placements.push([list, entry]);
        continue;
      }
      for (const item of items) {
        const id = `${side} ${item}`;
        if (allowed.has(id)) throw Error(`Duplicate parity entry ${id}`);
        allowed.set(id, list);
      }
    }
  const errors = [];
  const rows = [];
  for (const [kind, floor] of Object.entries({
    operation: 40,
    route: 9,
    shortcut: 40,
    navigation: 8,
    command: 20,

    settings: 3,
    platform: 0,
    implementation: 0,
  })) {
    const counts = {};
    let shared = 0;
    for (const [side, map] of Object.entries(inventory)) {
      const other = side === "web" ? "desktop" : "web";
      const items = [...map].filter(([item]) => item.startsWith(`${kind} `));
      counts[side] = items.length;
      if (items.length < floor)
        errors.push(`${side} extracted only ${items.length} ${kind} entries`);
      for (const [item, file] of items) {
        if (inventory[other].has(item)) {
          if (side === "web") shared++;
          continue;
        }
        const tracked = allowed.delete(`${side} ${item}`);
        if (!tracked && !optionalParity(item))
          errors.push(
            `${side} has ${item} in ${file}; ${other} has it nowhere`,
          );
      }
    }
    rows.push({ kind, ...counts, shared });
  }
  for (const [id, list] of allowed)
    errors.push(`Remove stale entry from ${list}: ${id}`);
  for (const [list, entry] of placements)
    errors.push(...placementErrors(list, [entry], placed));
  return { rows, errors };
}
