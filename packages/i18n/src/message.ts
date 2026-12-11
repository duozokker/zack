/**
 * The message syntax: a small subset of ICU MessageFormat.
 *
 *   plain text          Sign in
 *   a variable          Hello {name}
 *   a plural            {count, plural, =0 {No tasks} one {# task} other {# tasks}}
 *   a choice            {kind, select, task {Task} idea {Idea} other {Item}}
 *   literal characters  \{  \}  \#  \\
 *
 * `#` inside a plural branch is the number, formatted for the language.
 * Used by the generator only: nothing here runs in the apps.
 */
export type Node =
  | { type: "text"; value: string }
  | { type: "arg"; name: string }
  | { type: "number" }
  | {
      type: "plural" | "select";
      name: string;
      branches: { selector: string; body: Node[] }[];
    };

export class MessageError extends Error {}

const identifier = /^[A-Za-z_][A-Za-z0-9_]*$/;

export function parse(source: string): Node[] {
  let at = 0;
  const fail = (reason: string): never => {
    throw new MessageError(`${reason} at position ${at} in "${source}"`);
  };

  function sequence(inBranch: boolean, inPlural: boolean): Node[] {
    const out: Node[] = [];
    let text = "";
    const flush = () => {
      if (text) out.push({ type: "text", value: text });
      text = "";
    };
    while (at < source.length) {
      const char = source[at];
      if (char === "\\") {
        const next = source[at + 1];
        if (next === undefined || !"{}#\\".includes(next))
          fail("Unknown escape");
        text += next;
        at += 2;
      } else if (char === "{") {
        flush();
        at++;
        out.push(argument(inPlural));
      } else if (char === "}") {
        if (!inBranch) fail("Unbalanced }");
        break;
      } else if (char === "#" && inPlural) {
        flush();
        out.push({ type: "number" });
        at++;
      } else {
        text += char;
        at++;
      }
    }
    flush();
    return out;
  }

  function skipSpace() {
    while (/\s/.test(source[at] ?? "")) at++;
  }

  function word() {
    const start = at;
    while (at < source.length && /[^\s,{}]/.test(source[at] as string)) at++;
    return source.slice(start, at);
  }

  function argument(inPlural: boolean): Node {
    skipSpace();
    const name = word();
    if (!identifier.test(name)) fail(`Bad variable name "${name}"`);
    skipSpace();
    if (source[at] === "}") {
      at++;
      return { type: "arg", name };
    }
    if (source[at] !== ",") fail("Expected , or }");
    at++;
    skipSpace();
    const kind = word();
    if (kind !== "plural" && kind !== "select")
      fail(`Unknown type "${kind}" (use plural or select)`);
    skipSpace();
    if (source[at] !== ",") fail("Expected ,");
    at++;
    const branches: { selector: string; body: Node[] }[] = [];
    for (;;) {
      skipSpace();
      if (source[at] === "}") {
        at++;
        break;
      }
      const selector = word();
      if (!selector) fail("Expected a branch");
      skipSpace();
      if (source[at] !== "{") fail("Expected {");
      at++;
      const body = sequence(true, kind === "plural" || inPlural);
      if (source[at] !== "}") fail("Unclosed branch");
      at++;
      branches.push({ selector, body });
    }
    const selectors = branches.map((b) => b.selector);
    if (!selectors.includes("other")) fail(`"${name}" needs an "other" branch`);
    if (new Set(selectors).size !== selectors.length) fail("Duplicate branch");
    if (kind === "plural")
      // `=1`, not `=01` or `=+1`: one spelling per number, so both
      // generators pick the same branch.
      for (const selector of selectors)
        if (!/^(one|other|=(0|[1-9]\d*))$/.test(selector))
          fail(`Plural branch "${selector}" (use one, other or =N)`);
    if (selectors.includes("__proto__")) fail("Branch name __proto__");
    return { type: kind as "plural" | "select", name, branches };
  }

  const nodes = sequence(false, false);
  if (at < source.length) fail("Unexpected }");
  return nodes;
}

export type ParamKind = "plain" | "number" | "select";

/** The variables a message needs and how each is used. */
export function params(nodes: Node[], into = new Map<string, ParamKind>()) {
  for (const node of nodes) {
    if (node.type === "arg") {
      if (!into.has(node.name)) into.set(node.name, "plain");
    } else if (node.type === "plural" || node.type === "select") {
      const kind = node.type === "plural" ? "number" : "select";
      const before = into.get(node.name);
      if (before && before !== "plain" && before !== kind)
        throw new MessageError(`"${node.name}" is used as plural and select`);
      into.set(node.name, kind);
      for (const branch of node.branches) params(branch.body, into);
    }
  }
  return into;
}
