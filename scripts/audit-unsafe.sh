#!/usr/bin/env bash
# Reports the `unsafe` code in the workspace, first-party and dependencies separately, from the sources of the
# resolved graph (all features, this host, normal, build and dev edges). Writes docs/plans/unsafe-audit.tsv
# (package, version, scope, unsafe items, files) and prints a summary. First-party must read zero.
# A textual count after comments and string literals are removed: blocks, functions, impls, traits and extern blocks
# introduced with `unsafe`. It is an inventory of where unsafe exists, not a safety verdict.
set -euo pipefail
cd "$(dirname "$0")/.."

host="$(rustc -vV | sed -n 's/^host: //p')"
META="$(cargo metadata --format-version 1 --all-features --filter-platform "$host")" python3 - docs/plans/unsafe-audit.tsv <<'PY'
import json, os, re, sys

meta = json.loads(os.environ["META"])
packages = {p["id"]: p for p in meta["packages"]}
members = set(meta["workspace_members"])
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

def reach(kinds):
    seen, stack = set(members), list(members)
    while stack:
        for dep in nodes[stack.pop()]["deps"]:
            if any(k["kind"] in kinds for k in dep["dep_kinds"]) and dep["pkg"] not in seen:
                seen.add(dep["pkg"])
                stack.append(dep["pkg"])
    return seen

production = reach({None, "build"})
everything = reach({None, "build", "dev"})

noise = re.compile(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"', re.S)
use = re.compile(r"\bunsafe\b\s*(?:\{|fn\b|impl\b|trait\b|extern\b)")

def scan(package):
    items = files = 0
    root = os.path.dirname(package["manifest_path"])
    for directory, _, names in os.walk(os.path.join(root, "src")):
        for name in names:
            if name.endswith(".rs"):
                found = len(use.findall(noise.sub("", open(os.path.join(directory, name), errors="replace").read())))
                items += found
                files += bool(found)
    return items, files

rows = []
for pid in everything:
    package = packages[pid]
    scope = "first-party" if pid in members else "production" if pid in production else "dev-only"
    items, files = scan(package)
    rows.append((scope, package["name"], package["version"], items, files))
order = {"first-party": 0, "production": 1, "dev-only": 2}
rows.sort(key=lambda r: (order[r[0]], -r[3], r[1]))
with open(sys.argv[1], "w") as out:
    out.write("package\tversion\tscope\tunsafe_items\tfiles_with_unsafe\n")
    for scope, name, version, items, files in rows:
        out.write(f"{name}\t{version}\t{scope}\t{items}\t{files}\n")
for scope in order:
    group = [r for r in rows if r[0] == scope]
    with_unsafe = [r for r in group if r[3]]
    print(f"{scope}: {len(group)} packages, {len(with_unsafe)} contain unsafe, {sum(r[3] for r in group)} items")
first = [r for r in rows if r[0] == "first-party" and r[3]]
for r in first:
    print("FIRST-PARTY UNSAFE:", r)
sys.exit(1 if first else 0)
PY
