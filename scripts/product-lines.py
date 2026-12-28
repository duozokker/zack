#!/usr/bin/env python3
"""Lines of Rust that ship, per crate: no blanks, no comments, nothing that only tests or the
tooling of a debug build use. It follows the modules from the roots of each crate, so a file counts
if a shipped module names it, whatever the file is called.

    scripts/product-lines.py [folder]           prints them
    scripts/product-lines.py --check [folder]   fails if the sum is over scripts/product-lines.txt
"""
import re
import sys
import tomllib
from pathlib import Path

LIMIT = "scripts/product-lines.txt"
NEVER = {"test", "debug_assertions", 'feature = "tooling"'}
# Comments go, the text of literals becomes a stand-in of the same length. Raw strings come first.
LITERAL = re.compile(
    r"""(?P<comment>//[^\n]*|/\*.*?\*/)
      | \b(?:b|c)?r(?P<raw>\#*)".*?"(?P=raw)
      | "(?:\\.|[^"\\])*"
      | '(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'""",
    re.S | re.X,
)
MODULE = re.compile(r"\bmod\s+(\w+)\s*([;{])")
UP_TO_SEMICOLON = re.compile(r"(?:pub(?:\([^)]*\))?\s+)?(?:use|let|static|type|const(?!\s+(?:unsafe\s+)?fn))\b")
ITEM = re.compile(
    r"(?:pub(?:\([^)]*\))?\s+)?(?:default|async|unsafe|const|extern|fn|struct|enum|union|impl|mod|trait|macro_rules)\b"
)


def bare(text):
    def stand_in(m):
        mark = " " if m["comment"] else "_"
        return "".join(c if c.isspace() else mark for c in m[0])

    return LITERAL.sub(stand_in, text)


def closing(code, at):
    """Index after the bracket that closes the one at `at`."""
    depth = 0
    for i in range(at, len(code)):
        depth += (code[i] in "([{") - (code[i] in ")]}")
        if depth == 0:
            return i + 1
    raise ValueError("a bracket is never closed")


def possible(cfg):
    """The values a cfg can have in a shipped build. What depends on the system can be both."""
    cfg = cfg.strip()
    m = re.fullmatch(r"(all|any|not)\s*\((.*)\)", cfg, re.S)
    if not m:
        return {False} if re.sub(r"\s*=\s*", " = ", cfg) in NEVER else {True, False}
    parts, depth, start = [], 0, 0
    for i, c in enumerate(m[2] + ","):
        depth += (c == "(") - (c == ")")
        if c == "," and depth == 0:
            parts.append(m[2][start:i])
            start = i + 1
    values = [possible(p) for p in parts if p.strip()]
    if m[1] == "not":
        return {not v for v in values[0]}
    stop = m[1] == "any"  # One such value decides the whole.
    can_stop = any(stop in v for v in values)
    must_stop = any(v == {stop} for v in values)
    return ({stop} if can_stop else set()) | (set() if must_stop else {not stop})


def item_end(code, at):
    """Index after the item, field, arm or statement at `at`, with the attributes before it."""
    while m := re.compile(r"\s*#\[").match(code, at):
        at = closing(code, m.end() - 1)
    at += len(code[at:]) - len(code[at:].lstrip())
    braces_end = not UP_TO_SEMICOLON.match(code, at)
    ends = ";" if ITEM.match(code, at) or not braces_end else ";,"
    while at < len(code):
        c = code[at]
        if c in ends:
            return at + 1
        if c in ")]}":
            return at
        if c in "([{":
            at = closing(code, at)
            if c == "{" and braces_end and not re.compile(r"\s*(else\b|\.|\?)").match(code, at):
                rest = re.compile(r"\s*,").match(code, at)
                return rest.end() if rest else at
        else:
            at += 1
    return at


def shipped(text):
    """The code without what a shipped build leaves out."""
    code = bare(text)
    at = 0
    while m := re.compile(r"#\[cfg\(").search(code, at):
        end = closing(code, m.end() - 1)
        at = m.end()
        if True not in possible(text[m.end() : end - 1]):
            at = item_end(code, m.start())
            gone = "".join(c if c == "\n" else " " for c in code[m.start() : at])
            code = code[: m.start()] + gone + code[at:]
    return code


def modules(file, text, code, root):
    """The files of the modules that this one names."""
    own = root or file.name == "mod.rs"
    folder = file.parent if own else file.with_suffix("")
    around = []
    for m in MODULE.finditer(code):
        around = [(name, end) for name, end in around if end > m.start()]
        if m[2] == "{":
            around.append((m[1], closing(code, m.end() - 1)))
            continue
        inner = folder.joinpath(*(name for name, _ in around))
        before = re.search(r'#\[path\s*=\s*"([^"]+)"\]\s*(?:#\[[^\n]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?$', text[: m.start()])
        places = [inner / f"{m[1]}.rs", inner / m[1] / "mod.rs"]
        if before:
            places = [(inner if around else file.parent) / before[1]]
        found = next((p for p in places if p.is_file()), None)
        if not found:
            raise FileNotFoundError(f"{file}: no file for mod {m[1]}")
        yield found.resolve()


def crate_lines(crate):
    manifest = tomllib.loads((crate / "Cargo.toml").read_text())
    named = [manifest.get("lib", {}), *manifest.get("bin", [])]
    roots = [crate / t["path"] for t in named if "path" in t]
    roots += [crate / "src/lib.rs", crate / "src/main.rs", *(crate / "src/bin").glob("*.rs")]
    roots = {r.resolve() for r in roots if r.is_file()}
    todo, seen, lines = list(roots), set(), 0
    while todo:
        file = todo.pop()
        if file in seen:
            continue
        seen.add(file)
        text = file.read_text()
        code = shipped(text)
        lines += sum(1 for line in code.splitlines() if line.strip())
        todo += modules(file, text, code, file in roots)
    return lines


def main(args):
    check = "--check" in args
    folder = Path(next((a for a in args if a != "--check"), Path(__file__).parent.parent))
    crates = {c.parent.name: crate_lines(c.parent) for c in sorted(folder.glob("crates/*/Cargo.toml"))}
    total = sum(crates.values())
    for name, lines in crates.items():
        print(f"{name:14} {lines:6}")
    print(f"{'sum':14} {total:6}")
    if not check:
        return 0
    limit = int((folder / LIMIT).read_text())
    if total > limit:
        print(
            f"\n{total - limit} lines of product code over the {limit} in {LIMIT}.\n"
            f"Cut as many somewhere, or write {total} into {LIMIT} and say in the pull request\n"
            "what the new lines are for. Tests, comments and blank lines do not count.",
            file=sys.stderr,
        )
        return 1
    if total < limit:
        print(f"{limit - total} lines under the limit. Write {total} into {LIMIT} to keep them gone.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
