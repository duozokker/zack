import { parse } from "@ast-grep/napi";

// The desktop's one shortcut table (`apps/desktop/src/keys.rs`): every row names its action
// id, keys in the web's tinykeys notation, group and scope. Handlers dispatch through
// `keys::hit` / `keys::which` with the id as a literal, and G sequences through
// `keys::sequence`, `nav_screen` and `alle_view`; the help, the palette and tooltips read
// the same rows.
const find = (node, kind) => node.findAll({ rule: { kind } });
const named = (node) =>
  node.children().filter((n) => n.isNamed() && !n.kind().includes("comment"));
const line = (file, node) => `${file}:${node.range().start.line + 1}`;

function array(file, value) {
  if (value.kind() === "reference_expression")
    value = named(value).find((n) => n.kind() === "array_expression") ?? value;
  if (value.kind() !== "array_expression")
    throw Error(
      `${line(file, value)} declare shortcut rows as a literal array`,
    );
  return named(value);
}

export function desktopKeyTable(file, source, germanMessage) {
  const root = parse("rust", source).root();
  const table = find(root, "const_item").find(
    (n) => n.field("name").text() === "KEYS",
  );
  if (!table) throw Error(`${file}: missing KEYS table`);
  return array(file, table.field("value")).map((row) => {
    if (row.kind() !== "struct_expression")
      throw Error(`${line(file, row)} declare each shortcut as a Binding`);
    const fields = new Map(
      find(row, "field_initializer").map((f) => [
        f.field("field").text(),
        f.field("value"),
      ]),
    );
    const literal = (name) => {
      const value = fields.get(name);
      if (value?.kind() === "string_literal") return JSON.parse(value.text());
      const message =
        name === "label" && /^messages::(\w+)$/.exec(value?.text());
      if (message) return germanMessage(message[1]);
      throw Error(
        `${line(file, row)} needs a literal ${name} or a catalogue label`,
      );
    };
    const keys = array(file, fields.get("keys")).map((k) => {
      if (k.kind() !== "string_literal")
        throw Error(`${line(file, k)} needs literal keys`);
      return JSON.parse(k.text());
    });
    const group = fields
      .get("group")
      ?.text()
      .replace(/^Group::/, "");
    const scope = fields.get("scope")?.text();
    if (!keys.length || !group || !scope)
      throw Error(`${line(file, row)} needs keys, group and scope`);
    return {
      id: literal("id"),
      keys,
      label: literal("label"),
      group,
      scope,
      at: line(file, row),
    };
  });
}

// Every row must reach a handler, and every handler must name a row.
export function desktopKeyEvidence(rows, files) {
  const ids = new Set(rows.map((r) => r.id));
  const dispatched = new Set();
  let sequence = false;
  for (const [file, source] of files) {
    const root = parse("rust", source).root();
    for (const call of find(root, "call_expression")) {
      const fn = call.field("function").text();
      if (/keys::sequence$/.test(fn)) sequence = true;
      const args = named(call.field("arguments"));
      // `keys::hit` / `keys::which`, imported bare, or `capture`'s `hit(state, tx, id)`
      // shorthand for it; a one-argument `hit` is a text filter, not a key.
      if (
        !/keys::(hit|which)$/.test(fn) &&
        !(/^(hit|which)$/.test(fn) && args.length >= 3)
      )
        continue;
      const id = args.at(-1);
      if (id?.kind() !== "string_literal") continue;
      const value = JSON.parse(id.text());
      if (!ids.has(value))
        throw Error(
          `${line(file, call)} dispatches ${value}, which the shortcut table does not declare`,
        );
      dispatched.add(value);
    }
    // G sequences: the table's `nav.*` and `alle.*` rows open what these arms name.
    for (const fn of find(root, "function_item")) {
      // Selected row actions dispatch their tuple's id through the shared menu handler.
      if (
        fn.field("name").text() === "selected_actions" &&
        source.includes("crate::keys::hit(state, event, tx, id)")
      ) {
        for (const tuple of find(fn, "tuple_expression")) {
          const key = named(tuple)[0];
          if (
            key?.kind() === "string_literal" &&
            ids.has(JSON.parse(key.text()))
          )
            dispatched.add(JSON.parse(key.text()));
        }
      }
      if (!["nav_screen", "alle_view"].includes(fn.field("name").text()))
        continue;
      for (const arm of find(fn, "match_arm")) {
        const pattern = find(arm.field("pattern"), "string_literal")[0];
        if (pattern) dispatched.add(`seq:${JSON.parse(pattern.text())}`);
      }
    }
  }
  for (const row of rows) {
    const viaSequence =
      sequence &&
      row.keys.every((k) => k.startsWith("g ")) &&
      dispatched.has(`seq:${row.id}`);
    if (!dispatched.has(row.id) && !viaSequence)
      throw Error(
        `${row.at}: shortcut ${row.id} needs a handler that dispatches it through keys::hit, keys::which or a G sequence`,
      );
  }
}
