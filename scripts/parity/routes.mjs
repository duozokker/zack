import ts from "typescript";

const normalize = (path) => path.replace(/\/$/, "") || "/";
export function webRoutes(files, read, add) {
  const tree = "apps/web/src/routeTree.gen.ts";
  const ast = ts.createSourceFile(
    tree,
    read(tree),
    ts.ScriptTarget.Latest,
    true,
  );
  const imports = new Map(),
    paths = new Map(),
    ids = new Map();
  function visit(node) {
    if (ts.isImportDeclaration(node)) {
      for (const spec of node.importClause?.namedBindings?.elements ?? [])
        imports.set(
          spec.name.text,
          `apps/web/src/${node.moduleSpecifier.text.replace(/^\.\//, "")}`,
        );
    }
    if (
      ts.isInterfaceDeclaration(node) &&
      node.name.text === "FileRoutesByPath"
    ) {
      for (const route of node.members) {
        const type = (name) =>
          route.type.members.find((m) => m.name.text === name)?.type;
        const path = normalize(type("fullPath").literal.text);
        paths.set(imports.get(type("preLoaderRoute").exprName.text), path);
        ids.set(normalize(route.name.text), path);
      }
    }
    ts.forEachChild(node, visit);
  }
  visit(ast);
  for (const file of files.filter(
    (f) => f.includes("/routes/") && /\.tsx?$/.test(f),
  )) {
    const base = file.replace(/(?:\.lazy)?\.tsx?$/, "");
    if (/\/routes\/(?:__root|_app)$/.test(base)) continue;
    const source = read(file);
    if (!screenOptions(file, source)) continue;
    const id = source.match(/createLazyFileRoute\(\s*["']([^"']+)/)?.[1];
    const path = paths.get(base) ?? (id && ids.get(normalize(id)));
    if (!path)
      throw Error(
        `${file}:1 missing from generated route tree; regenerate routes`,
      );
    add(file, "route", path);
  }
}

// A server handler and a screen can coexist in the same route.
export function screenOptions(file, source) {
  const ast = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true);
  const vars = new Map(
    ast.statements
      .filter(ts.isVariableStatement)
      .flatMap((s) =>
        s.declarationList.declarations.map((d) => [
          d.name.getText(),
          d.initializer,
        ]),
      ),
  );
  const route = vars.get("Route");
  if (!route || !ts.isCallExpression(route) || !route.arguments[0])
    throw Error(`${file}:1 declare Route with literal route options`);
  function inspect(expr, seen = new Set()) {
    if (ts.isIdentifier(expr) && vars.has(expr.text) && !seen.has(expr.text))
      return inspect(vars.get(expr.text), seen.add(expr.text));
    if (!ts.isObjectLiteralExpression(expr))
      throw Error(
        `${file}:${ast.getLineAndCharacterOfPosition(expr.getStart()).line + 1} declare static route options`,
      );
    let screen = false;
    for (const p of expr.properties) {
      if (ts.isSpreadAssignment(p)) {
        if (inspect(p.expression, new Set(seen))) screen = true;
        continue;
      }
      if (ts.isComputedPropertyName(p.name))
        throw Error(
          `${file}:${ast.getLineAndCharacterOfPosition(p.getStart()).line + 1} use a static route option name`,
        );
      if (
        ["component", "pendingComponent", "errorComponent"].includes(
          p.name.text,
        )
      )
        screen = true;
    }
    return screen;
  }
  return inspect(route.arguments[0]);
}
