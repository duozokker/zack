import { parse } from "@ast-grep/napi";

// Web cmdk values for commands whose native dispatch ids predate the web palette.
const names = {
  new: "Neue Aufgabe",
  browser: "Im Browser öffnen",
  help: "Tastenkürzel anzeigen",
  rail: "Seitenleiste ein- oder ausklappen",
  settings: "Einstellungen",
  "new-agent": "Neuer Agent",
  "new-project": "Neues Projekt",
  transcript: "Transkript hier ablegen",
  "new-doc": "Neue Seite im Wiki",
  "new-win": "Erfolg festhalten",
  "timer-start": "Timer starten",
  "timer-stop": "Timer stoppen",
  "timer-switch": "Timer wechseln",
  "time-log": "Zeit nachtragen",
  "new-idea": "Idee festhalten",
  trash: "Papierkorb",
  "sign-out": "Abmelden",
};
const elements = (n) =>
  n.children().filter((c) => c.isNamed() && !c.kind().endsWith("comment"));
export function nativeCommands(file, source, add, germanMessage) {
  const root = parse("rust", source).root();
  const find = (node, kind) => node.findAll({ rule: { kind } });
  const fn = find(root, "function_item").find(
    (n) => n.field("name").text() === "palette_entries",
  );
  const constants = new Map(
    find(root, "const_item").map((n) => [
      n.field("name").text(),
      n.field("value"),
    ]),
  );
  function fail(n) {
    throw Error(
      `${file}:${n.range().start.line + 1} unsupported palette expression ${n.text()}`,
    );
  }
  function literal(n, seen = new Set()) {
    if (n.kind() === "string_literal") return JSON.parse(n.text());
    if (
      n.kind() === "identifier" &&
      constants.has(n.text()) &&
      !seen.has(n.text())
    )
      return literal(constants.get(n.text()), seen.add(n.text()));
    fail(n);
  }
  function entry(args) {
    if (args.length !== 2) fail(args[0] ?? fn);
    const id = literal(args[0]);
    const message = /^messages::(\w+)\(\)$/.exec(args[1].text());
    if (message) germanMessage(message[1]);
    else literal(args[1]);
    add(names[id] ?? id);
  }
  for (const ref of find(fn, "scoped_identifier").filter(
    (n) => n.text() === "Entry::Command",
  )) {
    const call = ref.parent();
    if (call.kind() !== "call_expression") fail(ref);
    const args = elements(call.field("arguments"));
    const loop = call.ancestors().find((n) => n.kind() === "for_expression");
    if (
      loop &&
      loop.field("pattern").kind() === "tuple_pattern" &&
      elements(loop.field("pattern"))
        .map((n) => n.text())
        .join(",") === args.map((n) => n.text()).join(",")
    ) {
      const table = loop.field("value");
      if (table.kind() !== "array_expression") fail(table);
      for (const row of elements(table)) entry(elements(row));
    } else entry(args);
  }
}
