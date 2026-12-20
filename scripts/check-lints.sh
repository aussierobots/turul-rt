#!/usr/bin/env bash
# Checks the safe-Rust policy: the workspace forbids `unsafe_code`, every member inherits the workspace lints and
# adds none of its own, and every library, binary and proc-macro root under crates/ also carries
# `#![forbid(unsafe_code)]` (examples and benchmarks rely on the workspace lint, which forbids at the same level). Crates with a
# workspace of their own carry the attribute in their source root.
set -euo pipefail
cd "$(dirname "$0")/.."

META="$(cargo metadata --format-version 1 --no-deps)" python3 - <<'PY'
import json, os, sys, tomllib

meta = json.loads(os.environ["META"])
root = tomllib.load(open(meta["workspace_root"] + "/Cargo.toml", "rb"))
failures = []
if root.get("workspace", {}).get("lints", {}).get("rust", {}).get("unsafe_code") != "forbid":
    failures.append('Cargo.toml: [workspace.lints.rust] must set unsafe_code = "forbid"')
for package in meta["packages"]:
    name = package["name"]
    lints = tomllib.load(open(package["manifest_path"], "rb")).get("lints")
    if lints != {"workspace": True}:
        failures.append(f"{name}: [lints] must be exactly `workspace = true`, found {lints}")
    for target in package["targets"]:
        in_crates = target["src_path"].startswith(meta["workspace_root"] + "/crates/")
        if in_crates and {"lib", "bin", "proc-macro"} & set(target["kind"]):
            if "#![forbid(unsafe_code)]" not in open(target["src_path"]).read():
                failures.append(f"{name}: {target['src_path']} lacks #![forbid(unsafe_code)]")
# Crates with a workspace of their own (so tokio or another pin stays out of this graph) are not members, so the
# workspace lint does not reach them: each source root carries the forbid attribute itself.
import glob
standalone = [
    path
    for path in glob.glob(meta["workspace_root"] + "/**/Cargo.toml", recursive=True)
    if "/target/" not in path
    and path != meta["workspace_root"] + "/Cargo.toml"
    and "\n[workspace]" in "\n" + open(path).read()
]
for manifest in standalone:
    source_dir = os.path.dirname(manifest) + "/src"
    for root_file in ("main.rs", "lib.rs"):
        path = source_dir + "/" + root_file
        if os.path.exists(path) and "#![forbid(unsafe_code)]" not in open(path).read():
            failures.append(f"{manifest}: {path} lacks #![forbid(unsafe_code)]")
print(f"{len(meta['packages'])} members and {len(standalone)} standalone crates checked")
for failure in failures:
    print("FAIL:", failure)
sys.exit(1 if failures else 0)
PY
