#!/usr/bin/env python3
"""Writes THIRD_PARTY_LICENSES.txt: what is built into the app, the command and the server, with its licence files,
and THIRD-PARTY-NOTICES.md.
Stops at a licence that is not listed here, so that somebody looks at it."""
import json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
KNOWN = {"MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "0BSD", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
         "Unicode-3.0", "CDLA-Permissive-2.0", "OFL-1.1", "Unlicense"}
NAME = re.compile(r"(licen[cs]e|copying|copyright|notice|third.?party)", re.I)


def cargo(*words):
    return subprocess.run(["cargo", *words, "--locked"], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def allowed(licence):
    """One side of an OR is enough, of an AND it takes both."""
    sides = re.sub(r"[()]", "", licence.replace("/", " OR ")).split(" OR ")
    return any(all(part.strip() in KNOWN for part in side.split(" AND ")) for side in sides)


def files(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    # A crate from git often has its licence at the top of the repository.
    top = [f for f in folder.parents if (f / ".cargo-ok").exists()] if "git+" in package["source"] else []
    return [f for d in [folder, *top] for f in sorted(d.iterdir()) if f.is_file() and NAME.match(f.name)]


tree = cargo("tree", "--workspace", "--all-features", "--target", "all", "-e", "normal", "--prefix", "none", "-f", "{p}")
used = set(re.findall(r"^(\S+) v(\S+)", tree, re.M))
texts = {(ROOT / "crates/zack-app/assets/fonts" / f).read_text(): ["The font " + f[4:-4] if f.startswith("OFL") else "The font Inter"]
         for f in ("Inter-LICENSE.txt", "OFL-GeistMono.txt")}
for package in json.loads(cargo("metadata", "--format-version", "1", "--all-features"))["packages"]:
    if (package["name"], package["version"]) not in used or not package["source"]:
        continue
    licence = package["license"] or ""
    crate = f'{package["name"]} {package["version"]}  {licence}  {package["repository"] or ""}'.rstrip()
    found = [f.read_text(errors="replace").strip() for f in files(package)]
    if not (allowed(licence) or found and package["license_file"]):
        sys.exit(f"Look at the licence of {crate}")
    # Without a file the names of the authors stand for it. The text of the licence is there from others.
    for text in found or ["Without a licence file. By " + (", ".join(package["authors"]) or "the authors in its repository")]:
        texts.setdefault(text, []).append(crate)

rust = subprocess.run(["rustc", "--version"], cwd=ROOT, check=True, capture_output=True, text=True).stdout.split()[1]
out = [f"""Zack is under the MIT licence, see LICENSE. It contains the work of others, under the licences below.

The Rust standard library {rust} is built in as well: Copyright (c) The Rust Project Contributors, MIT or Apache-2.0.
Its own parts: https://github.com/rust-lang/rust/blob/{rust}/COPYRIGHT
The server image also has packages of Debian. Their notices are in the image: /usr/share/doc/*/copyright
"""]
out += ["\n".join(["=" * 80, *crates, "-" * 80, text, ""]) for text, crates in texts.items()]
out += ["=" * 80, (ROOT / "THIRD-PARTY-NOTICES.md").read_text()]  # the logos and the code that is no crate
(ROOT / "THIRD_PARTY_LICENSES.txt").write_text("\n".join(out))
print(f"{len(used)} crates, {len(texts)} texts")
