import { resolve } from "node:path";
import ts from "typescript";

const transports = [
  ["lib/api.ts", "op"],
  ["lib/api.ts", "opWithEvents"],
  ["lib/api.ts", "opQuery"],
  ["tasks/actions.ts", "useTaskActions", "run"],
  ["ideas/queries.ts", "useIdeaMutations", "run"],
  ["time/actions.ts", "useTimeWrite", "write"],
  ["asse/model.ts", "usePortfolioWrite", "write"],
];
export function webProgram(files) {
  return ts.createProgram(files, {
    strict: true,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    jsx: ts.JsxEmit.ReactJSX,
    target: ts.ScriptTarget.Latest,
    skipLibCheck: true,
  });
}
export function problem(node, message) {
  const source = node.getSourceFile();
  throw Error(
    `${source.fileName}:${source.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${message}`,
  );
}
export function walk(node, fn) {
  fn(node);
  ts.forEachChild(node, (child) => walk(child, fn));
}
function literals(type, node) {
  const members = type?.isUnion() ? type.types : [type];
  if (!members.length || members.some((t) => !t?.isStringLiteral()))
    problem(node, "use a literal operation name or a union of string literals");
  return members.map((t) => t.value);
}
export function scanWeb(program, files, root, add) {
  const checker = program.getTypeChecker();
  const senders = new Map(),
    forwardingScopes = new Set();
  const symbolType = (s) =>
    checker.getTypeOfSymbolAtLocation(
      s,
      s.valueDeclaration ??
        s.declarations?.[0] ??
        program.getSourceFile(files[0]),
    );
  for (const [path, name, member] of transports) {
    const source = program.getSourceFile(resolve(root, path));
    if (!source)
      throw Error(
        `${resolve(root, path)}:1 missing registered operation source; update the sender declaration`,
      );
    const exported = checker
      .getExportsOfModule(checker.getSymbolAtLocation(source))
      .find((s) => s.name === name);
    if (!exported)
      problem(source, `missing registered operation sender ${name}`);
    let sig = symbolType(exported).getCallSignatures()[0];
    if (!sig)
      problem(source, `declare a callable operation sender for ${name}`);
    if (member) {
      const property = checker
        .getReturnTypeOfSignature(sig)
        .getProperty(member);
      if (!property)
        problem(
          exported.valueDeclaration,
          "declare the operation sender explicitly",
        );
      sig = symbolType(property).getCallSignatures()[0];
    }
    if (!sig?.declaration)
      problem(
        source,
        `declare a callable operation sender for ${name}.${member}`,
      );
    senders.set(sig.declaration, name === "useTaskActions" ? "object" : "name");
    forwardingScopes.add(sig.declaration);
  }
  const api = resolve(root, "lib/api.ts"),
    tasks = resolve(root, "tasks/actions.ts");
  for (const file of files) {
    const source = program.getSourceFile(file);
    const localTasks = resolve(file) === tasks;
    function record(type, node) {
      for (const name of literals(type, node)) add(file, name);
    }
    function property(type, key) {
      const s = type?.getProperty(key);
      return s && checker.getTypeOfSymbolAtLocation(s, source);
    }
    function taskArgument(arg) {
      const type = checker.getTypeAtLocation(arg);
      const name =
        ts.isObjectLiteralExpression(arg) &&
        arg.properties.find((p) => p.name?.getText() === "name");
      record(
        name?.initializer
          ? checker.getTypeAtLocation(name.initializer)
          : property(type, "name"),
        arg,
      );
      const chain = property(type, "chain");
      if (chain) {
        const step = checker.getIndexTypeOfType(
          checker.getNonNullableType(chain),
          ts.IndexKind.Number,
        );
        record(property(step, "name"), arg);
      }
    }
    walk(source, (node) => {
      if (
        resolve(file) !== api &&
        (ts.isStringLiteralLike(node) || ts.isTemplateHead(node)) &&
        /(?:^|\/)api\/v1\/op(?:\/|$)/.test(node.text)
      )
        problem(node, "use lib/api.ts for operation requests");
      if (
        ts.isElementAccessExpression(node) &&
        checker.getTypeAtLocation(node).flags & ts.TypeFlags.Any
      ) {
        const type = checker.getTypeAtLocation(node.expression);
        if (
          type.getProperties().some((p) =>
            symbolType(p)
              .getCallSignatures()
              .some((sig) => senders.has(sig.declaration)),
          )
        )
          problem(node, "access the operation sender by a static property");
      }
      const assigned =
        ts.isVariableDeclaration(node) && node.type
          ? node.initializer
          : ts.isBinaryExpression(node) &&
              node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
              checker.getSymbolAtLocation(node.left)?.valueDeclaration?.type
            ? node.right
            : undefined;
      if (
        assigned &&
        checker
          .getTypeAtLocation(assigned)
          .getCallSignatures()
          .some((sig) => senders.has(sig.declaration))
      )
        problem(assigned, "keep the inferred type or call the sender directly");
      if (!ts.isCallExpression(node) && !ts.isNewExpression(node)) return;
      const args = node.arguments;
      if (!args) return;
      const exprType = checker.getTypeAtLocation(node.expression);
      if (
        ts.isPropertyAccessExpression(node.expression) &&
        ["call", "bind", "apply"].includes(node.expression.name.text) &&
        checker
          .getTypeAtLocation(node.expression.expression)
          .getCallSignatures()
          .some((sig) => senders.has(sig.declaration))
      )
        problem(node, "invoke the typed operation sender directly");
      const sigs = ts.isNewExpression(node)
        ? exprType.getConstructSignatures()
        : exprType.getCallSignatures();
      for (const sig of sigs) {
        const decl = sig.declaration;
        if (!decl) continue;
        if (
          ts.isMethodSignature(decl) &&
          /\/packages\/client\/(?:src|dist)\/api(?:\.d)?\.ts$/.test(
            decl.getSourceFile().fileName,
          )
        ) {
          const path = [decl.name.text];
          let parent = decl.parent;
          while (
            ts.isTypeLiteralNode(parent) &&
            ts.isPropertySignature(parent.parent)
          ) {
            path.unshift(parent.parent.name.text);
            parent = parent.parent.parent;
          }
          if (!ts.isInterfaceDeclaration(parent) || parent.name.text !== "Zack")
            problem(node, "unknown generated client declaration");
          add(file, path.join("."));
          break;
        }
        if (
          decl.getSourceFile().fileName.endsWith("/lib/server-op.ts") &&
          resolve(file) !== api
        )
          problem(node, "use lib/api.ts for operation requests");
        const mode = senders.get(decl);
        if (mode) {
          const arg = args[0];
          if (!arg)
            problem(node, "pass a literal operation name or task mutation");
          // Only trusted forwarding parameters inside the registered adapter may
          // stand for the caller's operation. A new arbitrary computation fails.
          const symbol = checker.getSymbolAtLocation(arg);
          const param = symbol?.valueDeclaration;
          const fn =
            param && ts.findAncestor(param, (n) => ts.isFunctionLike(n));
          const forwarding =
            ts.isIdentifier(arg) &&
            fn &&
            ts.findAncestor(node, (n) => n === fn) &&
            (forwardingScopes.has(fn) ||
              (localTasks && fn.parent?.name?.getText() === "mutationFn"));
          if (!forwarding) {
            if (mode === "object") taskArgument(arg);
            else record(checker.getTypeAtLocation(arg), arg);
          }
          break;
        }
        const dom = decl.getSourceFile().fileName.endsWith("/lib.dom.d.ts");
        const name = decl.name?.getText();
        const xhr =
          dom && name === "open" && decl.parent.name?.text === "XMLHttpRequest";
        if (
          dom &&
          (name === "fetch" ||
            xhr ||
            name === "sendBeacon" ||
            (ts.isNewExpression(node) &&
              decl.parent?.parent?.name?.text === "Request"))
        ) {
          const url = args[xhr ? 1 : 0];
          if (
            resolve(file) === api &&
            ts.isTemplateExpression(url) &&
            url.head.text === "/api/v1/op/" &&
            url.templateSpans.length === 1 &&
            url.templateSpans[0].literal.text === ""
          )
            continue;
          if (!url) problem(node, "provide an explicit request URL");
          const type = checker.getTypeAtLocation(url);
          if (
            (type.isUnion() ? type.types : [type]).some(
              (t) =>
                !t.isStringLiteral() ||
                /^\/api\/v1\/op(?:\/|$)/.test(
                  new URL(t.value, "https://app.invalid/").pathname,
                ),
            )
          )
            problem(
              node,
              "use lib/api.ts for operation requests; use a literal URL for other requests",
            );
        }
      }
      for (const arg of args) {
        if (
          (ts.isIdentifier(arg) || ts.isPropertyAccessExpression(arg)) &&
          checker
            .getTypeAtLocation(arg)
            .getCallSignatures()
            .some((sig) => senders.has(sig.declaration))
        )
          problem(
            arg,
            "call the operation sender explicitly instead of passing it as a callback",
          );
      }
      // The mutation adapter also has an internal, concrete undo operation.
      if (
        localTasks &&
        args[0] &&
        ts.isIdentifier(node.expression) &&
        ts.isObjectLiteralExpression(args[0])
      ) {
        const decl = checker.getSymbolAtLocation(
          node.expression,
        )?.valueDeclaration;
        if (
          decl &&
          ts.isBindingElement(decl) &&
          (decl.propertyName ?? decl.name).text === "mutateAsync"
        ) {
          const name = args[0].properties.find(
            (p) => p.name?.getText() === "name",
          );
          if (name?.initializer)
            record(checker.getTypeAtLocation(name.initializer), name);
        }
      }
    });
  }
}
