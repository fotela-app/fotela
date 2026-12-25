#!/usr/bin/env python3
"""Write the licence texts of the Rust crates compiled into a release's programs.

    python3 -I scripts/crate-licences.py <Cargo.toml> <target triple> <crate>... > <file>

The programs are the named crates of that workspace. Every crate they link on
that target is listed with its version and licence, then each text once, with
the crates it came with: the texts MIT, BSD, ISC and Apache-2.0 ask to go with
a binary, taken from the crates as downloaded, and the standard library's from
the Rust toolchain. A crate published without its text gets the one of a crate
from the same repository, else the Apache-2.0 text when its licence allows
that, else the MIT text with its authors' names when it is MIT. A crate left
with none is an error.
"""

import html
import json
import pathlib
import re
import subprocess
import sys

TEXT = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.I)
# Source files and data that only look like a licence by name.
NOT_TEXT = {".rs", ".py", ".sh", ".toml", ".json", ".html"}


# For a crate that says MIT and was published without the text.
MIT = """MIT License

Copyright (c) {authors}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def texts(folder):
    """The licence files at the top of a crate, or in a folder there named for them."""
    found = []
    for path in sorted(folder.iterdir()):
        if not TEXT.match(path.name) or path.suffix in NOT_TEXT:
            continue
        files = sorted(path.iterdir()) if path.is_dir() else [path]
        found += [f.read_text(errors="replace").strip() for f in files if f.is_file()]
    return [t for t in found if t]


def linked(meta, roots):
    """The packages of others that the programs link, not what only builds or tests them."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    packages = {p["id"]: p for p in meta["packages"]}
    ours = {packages[i]["name"]: i for i in meta["workspace_members"]}
    todo, seen = [ours[r] for r in roots], set()
    while todo:
        one = todo.pop()
        if one in seen:
            continue
        seen.add(one)
        todo += [d["pkg"] for d in nodes[one]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    found = [packages[i] for i in seen if i not in meta["workspace_members"]]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def repository(package):
    """The repository without the folder a workspace's crates add to it."""
    url = (package["repository"] or "").removesuffix("/").removesuffix(".git")
    return "/".join(url.split("/")[:5]).lower()


def standard_library():
    """Its notice names every copyright holder and has the texts; the HTML is all the toolchain has."""
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True).stdout.strip()
    page = (pathlib.Path(sysroot) / "share/doc/rust/COPYRIGHT-library.html").read_text()
    page = re.sub(r"<(style|head)\b.*?</\1>", "", page, flags=re.S)
    plain = html.unescape(re.sub(r"<[^>]+>", "", page))
    return re.sub(r"\n\s*\n\s*\n+", "\n\n", plain).strip()


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    manifest, target, *roots = sys.argv[1:]
    meta = json.loads(subprocess.run(
        ["cargo", "metadata", "--manifest-path", manifest, "--format-version", "1", "--locked",
         "--filter-platform", target], check=True, stdout=subprocess.PIPE).stdout)
    packages = linked(meta, roots)
    own = {p["id"]: texts(pathlib.Path(p["manifest_path"]).parent) for p in packages}
    shared, apache = {}, None
    for p in packages:
        if own[p["id"]]:
            shared.setdefault(repository(p), own[p["id"]])
            apache = apache or next((t for t in own[p["id"]] if "END OF TERMS AND CONDITIONS" in t), None)

    without, by_text = [], {}
    for p in packages:
        found = own[p["id"]] or (repository(p) and shared.get(repository(p)))
        if not found and "Apache-2.0" in (p["license"] or "") and apache:
            found = [apache]
        if not found and p["license"] == "MIT":
            names = [re.sub(r"\s*<.*?>", "", a) for a in p["authors"]] or [f"the authors of {p['name']}"]
            found = [MIT.format(authors=", ".join(names))]
        if not found:
            without.append(f"{p['name']} {p['version']} ({p['license']})")
            continue
        for text in found:
            by_text.setdefault(text, []).append(f"{p['name']} {p['version']}")
    if without:
        sys.exit("no licence text for: " + ", ".join(without))

    line = "-" * 72
    print(f"The Rust crates compiled into {', '.join(roots)} ({target}),\n"
          "each used unchanged, with its source at https://crates.io/crates/<name>/<version>,\n"
          "unless its line says otherwise:\n")
    for p in packages:
        changed = "" if p["source"] else f"  changed; its source is third_party/{p['name']} in fotela's own"
        print(f"  {p['name']} {p['version']}  ({p['license'] or 'see its text below'}){changed}")
    for text, names in by_text.items():
        print(f"\n{line}\n{', '.join(names)}\n{line}\n\n{text}")
    print(f"\n{line}\nThe Rust standard library\n{line}\n\n{standard_library()}")


main()
