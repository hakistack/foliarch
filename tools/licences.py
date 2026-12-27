#!/usr/bin/env python3
"""Writes the licence texts of all crates that a binary contains.

    tools/licences.py foliarch-native x86_64-pc-windows-gnu x86_64-unknown-linux-gnu > FILE

Most licences ask for their text in every copy, so a compiled package needs it.
"""

import json
import subprocess
import sys
from pathlib import Path

NAMES = ("LICEN", "COPYING", "NOTICE", "UNLICENSE")

# Crates without a file of their own, and one whose file applies: from the same
# repository, or, for krilla, one with the Apache License 2.0, which it also offers.
SAME_AS = {
    "alloc-stdlib": "alloc-no-stdlib",
    "krilla": "unicode-linebreak",
    "pulp-wasm-simd-flag": "pulp",
    # The Mozilla Public License 2.0.
    "selectors": "cssparser",
}

# Texts of crates that come without one, from the commit that they were made of.
OWN = Path(__file__).parent / "licences"


def crates(package, target):
    """Crates that end up in `package`, without those that only run during the build."""
    command = ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", target]
    data = json.loads(subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == package]
    if not todo:
        sys.exit(f"there is no package {package}")
    found = {}
    while todo:
        crate = todo.pop()
        if crate in found:
            continue
        found[crate] = packages[crate]
        for dependency in nodes[crate]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                todo.append(dependency["pkg"])
    return {i: p for i, p in found.items() if p["source"]}


def texts(crate):
    folder = Path(crate["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(NAMES))
    files = files or [f for f in [OWN / f"{crate['name']}.txt"] if f.exists()]
    return [f.read_text(encoding="utf-8", errors="replace").strip() for f in files]


def main():
    package, *targets = sys.argv[1:]
    found = {}
    for target in targets:
        found.update(crates(package, target))
    by_name = {crate["name"]: crate for crate in found.values()}

    users = {}
    for crate in sorted(found.values(), key=lambda c: (c["name"], c["version"])):
        own = texts(crate) or texts(by_name[SAME_AS[crate["name"]]])
        if not own:
            sys.exit(f"{crate['name']} has no licence text")
        for text in own:
            users.setdefault(text, []).append(f"{crate['name']} {crate['version']}")

    print("Licences of the Rust crates in this binary.")
    for text, names in users.items():
        print(f"\n{'=' * 80}\n{', '.join(names)}\n{'=' * 80}\n\n{text}")


if __name__ == "__main__":
    main()
