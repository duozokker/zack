import ts from "typescript";
import { problem, walk } from "./web.mjs";

const widgetKeys = new Set([
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Home",
  "End",
  "Enter",
  "Escape",
  "Tab",
  " ",
  "Space",
]);

function editable(tag, checker) {
  const name = tag.tagName.getText();
  const declaration = checker
    .getTypeAtLocation(tag.tagName)
    .getCallSignatures()[0]?.declaration;
  const textInput =
    name === "input" ||
    (declaration?.getSourceFile().fileName.endsWith("/ui/Input.tsx") &&
      declaration.name?.text === "Input");
  if (textInput) {
    const type = tag.attributes.properties.find(
      (p) => p.name?.text === "type",
    )?.initializer;
    return (
      !type ||
      ["text", "email", "url", "tel", "search", "password", "number"].includes(
        type.text,
      )
    );
  }
  return (
    name === "textarea" ||
    (declaration?.getSourceFile().fileName.endsWith("/ui/Input.tsx") &&
      declaration.name?.text === "Textarea") ||
    tag.attributes.properties.some(
      (p) =>
        p.name?.text === "contentEditable" &&
        (!p.initializer ||
          ["true", '"true"', "{true}", '"plaintext-only"'].includes(
            p.initializer.getText(),
          )),
    )
  );
}

export function componentKeys(program, file) {
  const source = program.getSourceFile(file);
  if (!source.text.includes("onKeyDown")) return;
  const checker = program.getTypeChecker();
  function inspect(fn, parameters, active) {
    if (!fn?.body || active.has(fn)) return;
    active.add(fn);
    const tracked = new Map();
    function track(name, kind) {
      if (ts.isIdentifier(name))
        tracked.set(checker.getSymbolAtLocation(name), kind);
      else if (kind === "event" && ts.isObjectBindingPattern(name))
        for (const binding of name.elements) {
          const field = (binding.propertyName ?? binding.name).text;
          if (field === "key" || field === "code") track(binding.name, field);
        }
    }
    parameters.forEach((kind, i) => {
      if (kind && fn.parameters[i]) track(fn.parameters[i].name, kind);
    });
    function kind(expr) {
      if (ts.isParenthesizedExpression(expr)) return kind(expr.expression);
      if (
        ts.isElementAccessExpression(expr) &&
        kind(expr.expression) === "event" &&
        ts.isStringLiteralLike(expr.argumentExpression) &&
        ["key", "code"].includes(expr.argumentExpression.text)
      )
        return expr.argumentExpression.text;
      if (ts.isIdentifier(expr))
        return tracked.get(checker.getSymbolAtLocation(expr));
      if (
        ts.isPropertyAccessExpression(expr) &&
        kind(expr.expression) === "event" &&
        ["key", "code"].includes(expr.name.text)
      )
        return expr.name.text;
      if (
        ts.isCallExpression(expr) &&
        ts.isPropertyAccessExpression(expr.expression) &&
        ["toLowerCase", "toUpperCase"].includes(expr.expression.name.text)
      )
        return kind(expr.expression.expression);
    }
    function check(node, value, field) {
      if (widgetKeys.has(value)) return;
      if (
        [...value].length === 1 ||
        (field === "code" &&
          /^(Key[A-Z]|Digit\d|Numpad\d|Minus|Equal|Slash|Period|Comma|Semicolon|Quote|Backquote|BracketLeft|BracketRight|Backslash)$/.test(
            value,
          ))
      )
        problem(
          node,
          "unregistered printable key " +
            JSON.stringify(value) +
            ": declare the command in keyboard/shortcuts.ts and bind it with useShortcut",
        );
    }
    function checkValue(node, field) {
      if (!field || field === "event") return;
      const type = checker.getTypeAtLocation(node);
      for (const member of type.isUnion() ? type.types : [type])
        if (member.isStringLiteral()) check(node, member.value, field);
        else
          problem(
            node,
            "declare dynamic command bindings in keyboard/shortcuts.ts and use useShortcut",
          );
    }
    walk(fn.body, (node) => {
      if (ts.isVariableDeclaration(node) && node.initializer)
        track(node.name, kind(node.initializer));
      if (ts.isExpression(node) && ["key", "code"].includes(kind(node))) {
        const parent = node.parent;
        if (
          ts.isBinaryExpression(parent) &&
          ["==", "===", "!=", "!=="].includes(parent.operatorToken.getText())
        )
          checkValue(
            parent.left === node ? parent.right : parent.left,
            kind(node),
          );
        else if (ts.isSwitchStatement(parent))
          for (const clause of parent.caseBlock.clauses) {
            if (ts.isCaseClause(clause))
              checkValue(clause.expression, kind(node));
          }
        else if (
          ts.isElementAccessExpression(parent) &&
          parent.argumentExpression === node &&
          ts.isObjectLiteralExpression(parent.expression)
        )
          for (const prop of parent.expression.properties) {
            if (!prop.name?.text)
              problem(
                prop,
                "declare computed command bindings in keyboard/shortcuts.ts and use useShortcut",
              );
            check(prop.name, prop.name.text, kind(node));
          }
        else if (
          ts.isPropertyAccessExpression(parent) &&
          parent.expression === node
        ) {
          const method = parent.name.text;
          const call = parent.parent;
          if (
            !["length", "toUpperCase", "toLowerCase"].includes(method) &&
            !(
              method === "startsWith" &&
              ts.isCallExpression(call) &&
              call.arguments[0]?.text === "Arrow"
            )
          )
            problem(
              parent,
              "declare command bindings in keyboard/shortcuts.ts and use useShortcut",
            );
        } else if (
          !(
            ts.isTemplateSpan(parent) ||
            (ts.isBinaryExpression(parent) &&
              [ts.SyntaxKind.PlusToken, ts.SyntaxKind.PlusEqualsToken].includes(
                parent.operatorToken.kind,
              )) ||
            ts.isVariableDeclaration(parent) ||
            ts.isBindingElement(parent) ||
            ts.isParameter(parent) ||
            ts.isParenthesizedExpression(parent) ||
            ts.isCallExpression(parent)
          )
        )
          problem(
            node,
            "declare command bindings in keyboard/shortcuts.ts and use useShortcut",
          );
      }
      if (ts.isCallExpression(node)) {
        const args = node.arguments.map(kind);
        if (!args.some(Boolean)) return;
        if (
          ts.isPropertyAccessExpression(node.expression) &&
          node.expression.name.text === "includes" &&
          ts.isArrayLiteralExpression(node.expression.expression)
        )
          for (const element of node.expression.expression.elements)
            checkValue(element, args[0]);
        else {
          const target = checker.getResolvedSignature(node)?.declaration;
          if (
            !target?.body &&
            args.some((arg) => arg === "key" || arg === "code")
          )
            problem(
              node,
              "declare command bindings in keyboard/shortcuts.ts and use useShortcut",
            );
          inspect(target, args, active);
        }
      }
    });
    active.delete(fn);
  }
  walk(source, (node) => {
    if (
      !ts.isJsxAttribute(node) ||
      !["onKeyDown", "onKeyDownCapture"].includes(node.name.text) ||
      editable(node.parent.parent, checker)
    )
      return;
    const expr = node.initializer?.expression;
    if (!expr) return;
    const fn = ts.isFunctionLike(expr)
      ? expr
      : checker.getTypeAtLocation(expr).getCallSignatures()[0]?.declaration;
    if (!fn?.body)
      problem(
        expr,
        "use a defined component key handler or bind the command with useShortcut",
      );
    inspect(fn, ["event"], new Set());
  });
}
