import ts from "typescript";

export function webBindings(file, source, navIds, views, bind) {
  if (!source.includes("useShortcut")) return;
  const ast = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true);
  function visit(node) {
    if (
      ts.isCallExpression(node) &&
      node.expression.getText() === "useShortcut"
    ) {
      const expr = node.arguments[0];
      if (ts.isStringLiteralLike(expr)) bind(expr.text);
      else if (
        file.endsWith("/AppShell.tsx") &&
        expr.getText() === "id" &&
        /<NavShortcut\b[^>]*\bid=\{item.shortcut\}/s.test(source)
      ) {
        for (const id of navIds.values()) if (id) bind(id);
      } else if (
        file.endsWith("/AppShell.tsx") &&
        ts.isTemplateExpression(expr) &&
        expr.head.text === "alle." &&
        expr.templateSpans[0].expression.getText() === "view"
      ) {
        for (const view of views) bind(`alle.${view}`);
      } else
        throw Error(
          `${file}:${ast.getLineAndCharacterOfPosition(expr.getStart()).line + 1} unknown shortcut binding ${expr.getText()}`,
        );
    }
    ts.forEachChild(node, visit);
  }
  visit(ast);
}
