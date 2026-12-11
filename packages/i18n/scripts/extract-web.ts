import ts from "typescript";

/**
 * Finds the text people read in web code: JSX text, text-like attributes
 * (aria-label, title, placeholder ...), text-like object properties
 * (label: "..."), strings given to toast() and friends, and strings shown
 * through a JSX expression. Works on the syntax tree, so it knows a
 * className from a sentence.
 */
export type Finding = {
  file: string;
  line: number;
  column: number;
  kind: string;
  /** The text as written, with {name} where the code interpolated a value. */
  message: string;
  /** Interpolated values: name -> source code. */
  values: Record<string, string>;
  /** The source range to replace, and what to replace it with. */
  start: number;
  end: number;
  /** How to write the call: JSX children need braces, attributes need them too. */
  wrap: "child" | "attribute" | "expression";
  /** Offset of the enclosing component's body, for adding `const t = useT()`. */
  component?: { bodyStart: number; hasT: boolean };
};

const textAttributes = new Set([
  "aria-label",
  "aria-description",
  "aria-placeholder",
  "aria-roledescription",
  "title",
  "placeholder",
  "alt",
  "label",
  "hint",
  "description",
  "tooltip",
  "heading",
  "caption",
  "helper",
  "content",
  "emptyLabel",
  "subtitle",
]);
const textProperties = new Set([
  "label",
  "title",
  "hint",
  "description",
  "placeholder",
  "text",
  "message",
  "summary",
  "tooltip",
  "heading",
  "caption",
  "empty",
  "emptyText",
  "subtitle",
  "ariaLabel",
]);
const uiCalls = new Set([
  "toast",
  "toast.error",
  "toast.success",
  "toast.message",
  "toast.loading",
  "toast.info",
  "toast.warning",
  "offerUndo",
  "confirm",
  "alert",
  "window.confirm",
  "window.alert",
]);
/** Names that are the product, not words to translate. */
const brands = new Set([
  "Zack",
  "Markdown",
  "MCP",
  "CLI",
  "API",
  "REST",
  "PDF",
  "CSV",
  "Edge",
  "Browser",
  "Firefox",
  "Chrome",
  "Safari",
  "Android",
  "iOS",
  "macOS",
  "Mac",
  "Windows",
  "Linux",
  "Slack",
  "Claude",
  "Codex",
  "Resend",
  "Wiki",
]);

/** Text that is meant to be read: words, not identifiers, paths or symbols. */
export function looksLikeText(text: string, shown = false) {
  const trimmed = text.trim();
  if (!trimmed || brands.has(trimmed)) return false;
  if (!/\p{L}{2,}/u.test(trimmed)) return false;
  // Text between tags is always read, whatever it looks like.
  if (shown) return true;
  // Identifiers, classes, paths, urls, mime types, numbers with units.
  if (/^[\w./:#@?&=%+~$-]+$/.test(trimmed) && !/^[A-ZÄÖÜ]/.test(trimmed))
    return false;
  if (/^[a-z]+(-[a-z0-9]+)+$/.test(trimmed)) return false;
  if (/^(https?:|\/|\.\/|[a-z]+:\/\/)/.test(trimmed) && !/\s/.test(trimmed))
    return false;
  // A single capitalised token that is code-like: Z-12, API_KEY, camelCase.
  if (/^[A-Za-z0-9_.:-]+$/.test(trimmed) && /[_.:0-9]|[a-z][A-Z]/.test(trimmed))
    return false;
  return true;
}

function nameFor(expression: ts.Expression, taken: Set<string>) {
  let base = "value";
  let node: ts.Node = expression;
  while (ts.isNonNullExpression(node) || ts.isParenthesizedExpression(node))
    node = node.expression;
  if (ts.isIdentifier(node)) base = node.text;
  else if (ts.isPropertyAccessExpression(node)) base = node.name.text;
  else if (ts.isCallExpression(node)) {
    const callee = node.expression;
    base = ts.isIdentifier(callee)
      ? callee.text
      : ts.isPropertyAccessExpression(callee)
        ? callee.name.text
        : "value";
  }
  base = base.replace(/[^A-Za-z0-9_]/g, "") || "value";
  if (!/^[A-Za-z_]/.test(base)) base = `value${base}`;
  let name = base;
  for (let i = 2; taken.has(name); i++) name = `${base}${i}`;
  taken.add(name);
  return name;
}

const escapeBraces = (text: string) => text.replace(/[{}\\#]/g, "\\$&");

function hasJsx(node: ts.Node): boolean {
  if (
    ts.isJsxElement(node) ||
    ts.isJsxSelfClosingElement(node) ||
    ts.isJsxFragment(node)
  )
    return true;
  return ts.forEachChild(node, hasJsx) ?? false;
}

function enclosingComponent(node: ts.Node, source: ts.SourceFile) {
  for (let current = node.parent; current; current = current.parent) {
    let name: string | undefined;
    let body: ts.Node | undefined;
    if (ts.isFunctionDeclaration(current)) {
      name = current.name?.text;
      body = current.body;
    } else if (
      (ts.isArrowFunction(current) || ts.isFunctionExpression(current)) &&
      ts.isVariableDeclaration(current.parent) &&
      ts.isIdentifier(current.parent.name)
    ) {
      name = current.parent.name.text;
      body = current.body;
    }
    if (name && /^[A-Z]/.test(name) && body && ts.isBlock(body)) {
      return {
        bodyStart: body.getStart(source) + 1,
        hasT: /\bconst\s+t\s*=\s*useT\(/.test(body.getText(source)),
      };
    }
  }
}

export function extractWeb(file: string, text: string): Finding[] {
  const source = ts.createSourceFile(
    file,
    text,
    ts.ScriptTarget.ES2023,
    true,
    file.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS,
  );
  const out: Finding[] = [];
  const lines = text.split("\n");
  const ignored = (pos: number) => {
    const { line } = source.getLineAndCharacterOfPosition(pos);
    return (
      /i18n-ignore/.test(lines[line] ?? "") ||
      /i18n-ignore/.test(lines[line - 1] ?? "")
    );
  };
  const add = (
    node: ts.Node,
    kind: string,
    message: string,
    values: Record<string, string>,
    start: number,
    end: number,
    wrap: Finding["wrap"],
  ) => {
    if (ignored(node.getStart(source))) return;
    const { line, character } = source.getLineAndCharacterOfPosition(start);
    out.push({
      file,
      line: line + 1,
      column: character + 1,
      kind,
      message,
      values,
      start,
      end,
      wrap,
      component: enclosingComponent(node, source),
    });
  };

  /** A string or template literal as text with {name} placeholders. */
  function literal(node: ts.Node) {
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node))
      return { message: escapeBraces(node.text), values: {} };
    if (ts.isTemplateExpression(node)) {
      const taken = new Set<string>();
      const values: Record<string, string> = {};
      let message = escapeBraces(node.head.text);
      for (const span of node.templateSpans) {
        const name = nameFor(span.expression, taken);
        values[name] = span.expression.getText(source);
        message += `{${name}}${escapeBraces(span.literal.text)}`;
      }
      return { message, values };
    }
  }

  function textOf(node: ts.Node, uiMessage = false) {
    const concat =
      uiMessage &&
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.PlusToken;
    const found =
      concat &&
      (ts.isStringLiteral(node.left) || ts.isStringLiteral(node.right))
        ? (() => {
            const values: Record<string, string> = {};
            const taken = new Set<string>();
            const parts = [node.left, node.right].map((part) => {
              if (ts.isStringLiteral(part)) return escapeBraces(part.text);
              const name = nameFor(part, taken);
              values[name] = part.getText(source);
              return `{${name}}`;
            });
            return { message: parts.join(""), values };
          })()
        : literal(node);
    if (!found) return;
    const text = found.message.replace(/\{\w+\}/g, " ");
    // At a known UI message call, a template such as `${name} copied.`
    // is prose even if stripping its substitutions leaves just one word.
    if (
      looksLikeText(
        text,
        concat || (uiMessage && ts.isTemplateExpression(node)),
      )
    )
      return found;
  }

  /** The literals shown directly by a JSX expression: `{a ? "x" : "y"}`. */
  function shown(node: ts.Expression): ts.Expression[] {
    if (ts.isParenthesizedExpression(node)) return shown(node.expression);
    if (ts.isConditionalExpression(node))
      return [...shown(node.whenTrue), ...shown(node.whenFalse)];
    if (
      ts.isBinaryExpression(node) &&
      [
        ts.SyntaxKind.AmpersandAmpersandToken,
        ts.SyntaxKind.BarBarToken,
        ts.SyntaxKind.QuestionQuestionToken,
      ].includes(node.operatorToken.kind)
    )
      return [...shown(node.left), ...shown(node.right)];
    return [node];
  }

  function callName(expression: ts.Expression): string {
    if (ts.isIdentifier(expression)) return expression.text;
    if (ts.isPropertyAccessExpression(expression))
      return `${callName(expression.expression)}.${expression.name.text}`;
    return "";
  }

  function visit(node: ts.Node) {
    if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) return;
    if (ts.isJsxElement(node) || ts.isJsxFragment(node)) {
      runs(node.children);
    }
    if (ts.isJsxAttribute(node)) {
      const name = node.name.getText(source);
      const init = node.initializer;
      if (init && textAttributes.has(name)) {
        if (ts.isStringLiteral(init)) {
          if (looksLikeText(init.text))
            add(
              init,
              `attribute ${name}`,
              escapeBraces(init.text),
              {},
              init.getStart(source),
              init.getEnd(),
              "attribute",
            );
        } else if (ts.isJsxExpression(init) && init.expression) {
          for (const lit of shown(init.expression)) {
            const found = textOf(lit);
            if (found)
              add(
                lit,
                `attribute ${name}`,
                found.message,
                found.values,
                lit.getStart(source),
                lit.getEnd(),
                "expression",
              );
          }
        }
      }
    }
    if (
      ts.isJsxExpression(node) &&
      node.expression &&
      (ts.isJsxElement(node.parent) || ts.isJsxFragment(node.parent))
    ) {
      for (const lit of shown(node.expression)) {
        if (ts.isJsxElement(lit) || ts.isJsxSelfClosingElement(lit)) continue;
        const found = textOf(lit);
        if (found)
          add(
            lit,
            "jsx expression",
            found.message,
            found.values,
            lit.getStart(source),
            lit.getEnd(),
            "expression",
          );
      }
    }
    if (
      ts.isPropertyAssignment(node) &&
      !ts.isComputedPropertyName(node.name)
    ) {
      const name = node.name.getText(source).replace(/^["']|["']$/g, "");
      if (textProperties.has(name)) {
        const found = textOf(node.initializer);
        if (found)
          add(
            node.initializer,
            `property ${name}`,
            found.message,
            found.values,
            node.initializer.getStart(source),
            node.initializer.getEnd(),
            "expression",
          );
      }
    }
    if (ts.isCallExpression(node)) {
      const name = callName(node.expression);
      const first = node.arguments[0];
      if (uiCalls.has(name) && first) {
        for (const expression of shown(first)) {
          const found = textOf(expression, true);
          if (found)
            add(
              expression,
              `call ${name}`,
              found.message,
              found.values,
              expression.getStart(source),
              expression.getEnd(),
              "expression",
            );
        }
        const options = node.arguments[1];
        if (options && ts.isObjectLiteralExpression(options)) {
          // The description of a toast is read as well.
        }
      }
    }
    ts.forEachChild(node, visit);
  }

  /** Text and {expressions} between elements form one sentence. */
  function runs(children: ts.NodeArray<ts.JsxChild>) {
    let run: ts.JsxChild[] = [];
    const flush = () => {
      const first = run.findIndex((c) => ts.isJsxText(c) && c.text.trim());
      if (first === -1) {
        run = [];
        return;
      }
      let last = run.length - 1;
      while (
        last > first &&
        !(
          ts.isJsxText(run[last] as ts.JsxChild) &&
          (run[last] as ts.JsxText).text.trim()
        )
      )
        last--;
      let begin = first;
      // A leading {value} belongs to the sentence when text follows it.
      while (begin > 0 && ts.isJsxExpression(run[begin - 1] as ts.JsxChild))
        begin--;
      const used = run.slice(begin, last + 1);
      const taken = new Set<string>();
      const values: Record<string, string> = {};
      let message = "";
      let start = -1;
      let end = 0;
      for (const child of used) {
        if (ts.isJsxText(child)) {
          const raw = child.text;
          const lead = raw.length - raw.trimStart().length;
          const trail = raw.length - raw.trimEnd().length;
          if (start === -1) start = child.pos + lead;
          end = child.end - trail;
          message += escapeBraces(
            raw.replace(/\s+/g, " ").replace(/^ /, message ? " " : ""),
          );
        } else if (ts.isJsxExpression(child) && child.expression) {
          if (start === -1) start = child.getStart(source);
          end = child.getEnd();
          const name = nameFor(child.expression, taken);
          values[name] = child.expression.getText(source);
          message += `{${name}}`;
        }
      }
      message = message.replace(/\s+$/, "");
      if (start !== -1 && looksLikeText(message.replace(/\{\w+\}/g, " "), true))
        add(
          used[0] as ts.JsxChild,
          "jsx text",
          message,
          values,
          start,
          end,
          "child",
        );
      run = [];
    };
    const plain = (child: ts.JsxChild) =>
      ts.isJsxText(child) ||
      (ts.isJsxExpression(child) &&
        child.expression !== undefined &&
        !hasJsx(child.expression) &&
        !ts.isStringLiteral(child.expression));
    for (const child of children) {
      if (plain(child)) run.push(child);
      else flush();
    }
    flush();
  }

  visit(source);
  sentences();
  return out.sort((a, b) => a.start - b.start);

  /**
   * The net for everything the named places miss: a string that reads like
   * a sentence (capital first, several words) wherever it appears.
   */
  function sentences() {
    const claimed = out.map((f) => [f.start, f.end] as const);
    const inside = (pos: number) =>
      claimed.some(([a, b]) => pos >= a && pos < b);
    const codeCalls =
      /^(cx|cn|clsx|classNames|console\.\w+|require|import|fetch|Error|TypeError|RegExp|JSON\.\w+|document\.\w+|window\.\w+|localStorage\.\w+|sessionStorage\.\w+)$/;
    const walk = (node: ts.Node) => {
      if (
        ts.isImportDeclaration(node) ||
        ts.isExportDeclaration(node) ||
        ts.isTypeNode(node) ||
        (ts.isJsxAttribute(node) &&
          !textAttributes.has(node.name.getText(source)))
      )
        return;
      if (
        (ts.isStringLiteral(node) ||
          ts.isNoSubstitutionTemplateLiteral(node) ||
          ts.isTemplateExpression(node)) &&
        !inside(node.getStart(source))
      ) {
        const parent = node.parent;
        const skip =
          ts.isElementAccessExpression(parent) ||
          ts.isCaseClause(parent) ||
          ts.isLiteralTypeNode(parent) ||
          ts.isComputedPropertyName(parent) ||
          (ts.isPropertyAssignment(parent) && parent.name === node) ||
          (ts.isBinaryExpression(parent) &&
            [
              ts.SyntaxKind.EqualsEqualsEqualsToken,
              ts.SyntaxKind.ExclamationEqualsEqualsToken,
            ].includes(parent.operatorToken.kind)) ||
          (ts.isCallExpression(parent) &&
            codeCalls.test(callName(parent.expression)) &&
            parent.arguments.includes(node as ts.Expression)) ||
          (ts.isNewExpression(parent) &&
            /^(Error|TypeError|RegExp|URL|Intl\.\w+|Map|Set)$/.test(
              callName(parent.expression),
            )) ||
          ts.isThrowStatement(parent);
        if (!skip) {
          const found = literal(node);
          if (
            found &&
            (/^[A-ZÄÖÜ][^[\]{}=<>|`$]*[a-zäöüß]{2,}[^[\]{}=<>|]*\s\S/.test(
              found.message,
            ) ||
              /^[A-ZÄÖÜ][a-zäöüß]{2,}[.!?…]$/.test(found.message) ||
              (ts.isConditionalExpression(parent) &&
                parent.condition !== node &&
                /^[A-ZÄÖÜ][a-zäöüß]{2,}$/.test(found.message))) &&
            looksLikeText(found.message.replace(/\{\w+\}/g, " "))
          )
            add(
              node,
              "sentence",
              found.message,
              found.values,
              node.getStart(source),
              node.getEnd(),
              "expression",
            );
        }
      }
      ts.forEachChild(node, walk);
    };
    walk(source);
  }
}
