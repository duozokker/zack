import rust from "@ast-grep/lang-rust";
import { parse, registerDynamicLanguage } from "@ast-grep/napi";

registerDynamicLanguage({ rust });
const children = (n) =>
  n.children().filter((c) => c.isNamed() && !c.kind().endsWith("comment"));
const find = (n, kind) => n.findAll({ rule: { kind } });
const methods = ["call", "audited", "write", "source_write", "admin_audited"];
export function desktopOperations(files, add) {
  const payloadPath = "apps/desktop/src/task_detail.rs";
  const roots = new Map(files.map(([f, s]) => [f, parse("rust", s).root()]));
  const payload =
    roots.has(payloadPath) &&
    find(roots.get(payloadPath), "function_item").find(
      (n) => n.field("name").text() === "payload",
    );
  function resolve(node, file, tuple = false) {
    const kids = children(node);
    switch (node.kind()) {
      case "raw_string_literal":
        return add(file, children(node)[0].text());
      case "string_literal":
        return add(file, JSON.parse(node.text()));
      case "if_expression":
        resolve(node.field("consequence"), file, tuple);
        return resolve(node.field("alternative"), file, tuple);
      case "else_clause":
      case "block":
      case "expression_statement":
        return resolve(kids.at(-1), file, tuple);
      case "match_expression":
        for (const arm of children(node.field("body")))
          resolve(arm.field("value"), file, tuple);
        return;
      case "return_expression":
        return;
      case "tuple_expression":
        if (tuple) return resolve(kids[0], file);
        break;
      case "call_expression":
        if (tuple && node.text() === "write.payload()")
          return resolve(payload.field("body"), payloadPath, true);
        break;
      case "identifier": {
        const id = node.text();
        for (const scope of node.ancestors()) {
          if (scope.kind() === "block") {
            for (const decl of children(scope).reverse()) {
              if (
                decl.kind() !== "let_declaration" ||
                decl.range().end.index > node.range().start.index
              )
                continue;
              const pat = decl.field("pattern");
              if (pat.text() === id) {
                if (
                  children(decl).some(
                    (part) => part.kind() === "mutable_specifier",
                  )
                )
                  throw Error(`${file} cannot resolve mutable operation ${id}`);
                return resolve(decl.field("value"), file);
              }
              if (
                pat.kind() === "tuple_pattern" &&
                children(pat)[0].text() === id
              )
                return resolve(decl.field("value"), file, true);
            }
          }
          if (scope.kind() === "function_item") {
            if (
              id === "op" &&
              methods.includes(scope.field("name").text()) &&
              scope.field("parameters").text().includes("op: &str")
            )
              return;
            break;
          }
        }
      }
    }
    throw Error(`${file} cannot resolve operation ${node.text()}`);
  }
  for (const [file, root] of roots) {
    const tests = find(root, "attribute_item")
      .filter((a) => /^#\[\s*(?:cfg\(test\)|test)\s*\]$/.test(a.text()))
      .map((a) => a.next()?.range())
      .filter(Boolean);
    const production = (n) =>
      !tests.some(
        (r) =>
          n.range().start.index >= r.start.index &&
          n.range().end.index <= r.end.index,
      );
    const site = (n) => `${file}:${n.range().start.line + 1}`;
    // Token trees do not expose Rust expressions. Reparse macro arguments as
    // arguments to a synthetic function, then apply the normal call rules.
    const dispatch =
      /\b(?:Self|Http|Backend|api)::(?:call|write|send|audited|admin_audited|source_write)\b|\.\s*(?:call|audited|admin_audited|source_write)\b|\b(?:self|api|http)\s*\.\s*(?:write|send)\b/;
    function inspect(call, location) {
      const target = call
        .field("function")
        .text()
        .replace(/\s+/g, "")
        .split("::<")[0];
      const args = children(call.field("arguments"));
      if (
        /^(?:(?:.*::)?(?:Self|Http|Backend)::(?:call|write|audited|admin_audited|source_write|send)|(?:(?:.*::)?api::)?(?:call|audited))$/.test(
          target,
        ) &&
        args.length >= 3
      )
        resolve(args[1], location);
      else if (
        /(?:\.(?:call|audited|admin_audited|source_write)|^(?:self|api|http)\.(?:send|write))$/.test(
          target,
        ) &&
        args.length >= 2
      )
        resolve(args[0], location);
      else if (target.endsWith(".post")) {
        const expression = args[0];
        let literal = expression;
        if (
          expression?.kind() === "macro_invocation" &&
          expression.field("macro")?.text() === "format"
        ) {
          literal = children(children(expression).at(-1))[0];
        }
        const value =
          literal &&
          ["raw_string_literal", "string_literal"].includes(literal.kind()) &&
          children(literal)
            .find((n) => n.kind() === "string_content")
            ?.text();
        if (!value || !/\/api\/(?:v1\/(?:files|op\/)|auth\/)/.test(value))
          throw Error(
            `${location} build the operation URL inside the call; see scripts/parity/README`,
          );
      } else return false;
      return true;
    }
    for (const macro of find(root, "macro_invocation").filter(production)) {
      const tokens = children(macro).at(-1).text();
      if (!dispatch.test(tokens)) continue;
      const parsed = parse(
        "rust",
        `fn probe(){ probe(${tokens.slice(1, -1)}); }`,
      ).root();
      for (const ref of find(parsed, "scoped_identifier"))
        checkReference(ref, site(macro));
      const resolved = find(parsed, "call_expression").filter((c) =>
        inspect(c, site(macro)),
      );
      if (!resolved.length || find(parsed, "ERROR").length)
        throw Error(`${site(macro)} unsupported operation reference in macro`);
    }
    for (const literal of [
      ...find(root, "string_literal"),
      ...find(root, "raw_string_literal"),
    ].filter(production)) {
      const value =
        children(literal)
          .find((c) => c.kind() === "string_content")
          ?.text() ?? "";
      if (/(?:^|\/)api\/v1\/?$|^\/?op\/$/.test(value))
        throw Error(`${site(literal)} split operation URL`);
      const url = value.split("/api/v1/op/")[1];
      if (url === undefined) continue;
      if (
        url === "{op}" &&
        ["/api.rs", "/wiki/api.rs"].some((p) => file.endsWith(p))
      )
        continue;
      if (!/^[\w.-]+$/.test(url))
        throw Error(
          `${site(literal)} build the operation URL inside the call; see scripts/parity/README`,
        );
      add(file, url);
    }
    function checkReference(ref, location) {
      if (
        !/(?:^|::)(?:Self|Http|Backend|api)::(?:call|write|audited|admin_audited|source_write|send)$/.test(
          ref.text(),
        )
      )
        return;
      let target = ref;
      if (target.parent()?.kind() === "generic_function")
        target = target.parent();
      if (target.parent()?.field("function")?.id() !== target.id())
        throw Error(
          `${location} unsupported operation reference ${ref.text()}`,
        );
    }
    for (const ref of find(root, "scoped_identifier").filter(production))
      checkReference(ref, site(ref));
    for (const call of find(root, "call_expression").filter(production))
      inspect(call, site(call));
  }
}
