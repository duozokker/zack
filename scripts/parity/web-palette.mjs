import ts from "typescript";
import { problem, walk } from "./web.mjs";

export function paletteEntries(program, file, onEntry) {
  const checker = program.getTypeChecker();
  const source = program.getSourceFile(file);
  const imported = [source, ...program.getSourceFiles()]
    .flatMap((f) =>
      f.statements.filter(
        (st) =>
          ts.isImportDeclaration(st) && st.moduleSpecifier.text === "cmdk",
      ),
    )
    .find((st) => checker.getSymbolAtLocation(st.moduleSpecifier));
  const moduleSymbol =
    imported && checker.getSymbolAtLocation(imported.moduleSpecifier);
  if (!moduleSymbol) problem(source, "cannot resolve cmdk");
  const exported = checker
    .getExportsOfModule(moduleSymbol)
    .find((s) => s.name === "CommandItem");
  if (!exported) problem(source, "cmdk must export CommandItem");
  const entrySymbol =
    exported.flags & ts.SymbolFlags.Alias
      ? checker.getAliasedSymbol(exported)
      : exported;
  const entryTypes = new Set([
    checker.getTypeOfSymbolAtLocation(
      entrySymbol,
      entrySymbol.valueDeclaration,
    ),
  ]);
  // cmdk's declarations expose two distinct ForwardRef types for Item.
  for (const symbol of checker.getExportsOfModule(moduleSymbol)) {
    const original =
      symbol.flags & ts.SymbolFlags.Alias
        ? checker.getAliasedSymbol(symbol)
        : symbol;
    const item = checker
      .getTypeOfSymbolAtLocation(original, source)
      .getProperty("Item");
    if (item) entryTypes.add(checker.getTypeOfSymbolAtLocation(item, source));
  }
  const forwarded = new Set(),
    wrappers = new Map(),
    entries = new Set();
  const visited = new Set();
  function followRender(node) {
    if (!ts.isCallExpression(node)) return;
    const jsx = ts.findAncestor(node, ts.isJsxExpression);
    const owner = ts.findAncestor(node, ts.isFunctionLike);
    const returned =
      owner &&
      visited.has(owner) &&
      (owner.body === node ||
        ts.findAncestor(node, (n) => ts.isReturnStatement(n))?.expression ===
          node);
    if (!returned && (!jsx || ts.isJsxAttribute(jsx.parent))) return;
    const decl = checker.getResolvedSignature(node)?.declaration;
    if (
      !decl?.body ||
      decl.getSourceFile().isDeclarationFile ||
      visited.has(decl)
    )
      return;
    visited.add(decl);
    walk(decl.body, collect);
  }
  function isEntry(tag) {
    const type = checker.getTypeAtLocation(tag);
    if (entryTypes.has(type)) return true;
    if (wrappers.has(type)) return wrappers.get(type);
    wrappers.set(type, false);
    for (const signature of type.getCallSignatures()) {
      const decl = signature.declaration;
      if (!decl?.body || decl.getSourceFile().isDeclarationFile) continue;
      walk(decl.body, (node) => {
        followRender(node);
        if (!ts.isJsxSelfClosingElement(node) && !ts.isJsxOpeningElement(node))
          return;
        const value = node.attributes.properties.find(
          (p) => p.name?.text === "value",
        )?.initializer?.expression;
        if (!isEntry(node.tagName)) return;
        if (!value) {
          entries.add(node);
          return;
        }
        const ref = ts.isPropertyAccessExpression(value)
          ? value.expression
          : value;
        const origin = checker.getSymbolAtLocation(ref)?.valueDeclaration;
        if (
          !origin ||
          !decl.parameters.some(
            (p) => p === origin || ts.findAncestor(origin, (n) => n === p),
          )
        ) {
          entries.add(node);
          return;
        }
        const field = ts.isPropertyAccessExpression(value)
          ? value.name.text
          : (origin.propertyName ?? origin.name)?.text;
        if (field !== "value")
          problem(node, "forward the value prop unchanged to cmdk");
        wrappers.set(type, true);
        forwarded.add(node);
      });
    }
    return wrappers.get(type);
  }

  function collect(node) {
    followRender(node);
    if (
      (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) &&
      isEntry(node.tagName)
    )
      entries.add(node);
  }
  walk(source, collect);
  for (const entry of entries)
    if (!forwarded.has(entry)) {
      const value = entry.attributes.properties.find(
        (p) => p.name?.text === "value",
      )?.initializer;
      if (!value || entry.attributes.properties.some(ts.isJsxSpreadAttribute))
        problem(entry, "provide an explicit palette value");
      onEntry(entry, checker, value);
    }
}

/**
 * A data-driven palette renders `<Row value={entry.id} />` over a list of
 * records. Its records are the object literals in the palette file whose
 * contextual type carries that same `id` field. Each gives its own `id` and
 * `label`, or spreads another record that does.
 */
export function paletteRecords(checker, expr) {
  if (!ts.isPropertyAccessExpression(expr) || expr.name.text !== "id")
    return null;
  const idOf = (type) =>
    type &&
    checker
      .getNonNullableType(type)
      .getProperty("id")
      ?.declarations?.find(ts.isPropertySignature);
  const field = idOf(checker.getTypeAtLocation(expr.expression));
  if (!field) return null;
  const records = [];
  walk(expr.getSourceFile(), (node) => {
    if (
      !ts.isObjectLiteralExpression(node) ||
      idOf(checker.getContextualType(node)) !== field
    )
      return;
    const prop = (name) =>
      node.properties.find(
        (p) => ts.isPropertyAssignment(p) && p.name.getText() === name,
      )?.initializer;
    const id = prop("id"),
      label = prop("label");
    if (id && label) return records.push({ node, id, label });
    const spread = node.properties.filter(ts.isSpreadAssignment);
    if (
      id ||
      !spread.length ||
      spread.some(
        (s) => idOf(checker.getTypeAtLocation(s.expression)) !== field,
      )
    )
      problem(node, "give each palette record its own id and label");
  });
  if (!records.length) problem(expr, "no palette records found");
  return records;
}
