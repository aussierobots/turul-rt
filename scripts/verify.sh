#!/usr/bin/env bash
# The targeted checks for a change: format, lint and test the packages it can affect, with the loom models, Miri tests
# and policy checks that its files call for. Run while working and before a push; hosted CI then runs every gate, and
# scripts/ci-gates.sh runs them all here.
#
# Usage: scripts/verify.sh [BASE]          checks what differs from BASE (default origin/main), uncommitted work included
#        scripts/verify.sh --plan [BASE]   prints what would run
# CHANGED_FILES, one path a line, stands in for the difference from BASE.
set -uo pipefail
cd "$(dirname "$0")/.."
. scripts/gate-run.sh

if [[ "${1:-}" == --plan ]]; then
  shift
  run() { echo "would run: $1"; }
fi
base="${1:-origin/main}"
since=$(git merge-base "$base" HEAD) || exit 2
if [[ -n "${CHANGED_FILES+set}" ]]; then
  changed="$CHANGED_FILES"
else
  changed=$({
    git diff --name-only --no-renames "$since"
    git ls-files --others --exclude-standard
  } | sort -u)
fi
touches() { grep -qE "$1" <<< "$changed"; }

# The packages that hold a changed file and those built on them, then the ones whose tests use any of those.
packages=$(CHANGED="$changed" python3 -I -c '
import json, os, subprocess
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"]))
root = meta["workspace_root"]
home = {p["name"]: os.path.relpath(os.path.dirname(p["manifest_path"]), root) for p in meta["packages"]}
uses, tests_with = {}, {}
for p in meta["packages"]:
    ours = [d for d in p["dependencies"] if d["name"] in home and d["name"] != p["name"]]
    uses[p["name"]] = {d["name"] for d in ours if d["kind"] != "dev"}
    tests_with[p["name"]] = {d["name"] for d in ours if d["kind"] == "dev"}
changed = [f for f in os.environ["CHANGED"].split("\n") if f and not f.endswith(".md")]
# The workload guides hold code that this package compiles and runs.
guides = any(f.startswith("docs/workloads/") for f in os.environ["CHANGED"].split("\n"))
whole = {"Cargo.toml", "Cargo.lock", "clippy.toml", "rustfmt.toml", "rust-toolchain.toml"}
if any(f in whole or f.startswith(".cargo/") for f in changed):
    hit = set(home)
else:
    hit = {n for n, d in home.items() if any(f.startswith(d + "/") for f in changed)}
    if guides:
        hit.add("example-workload-guides")
    while True:
        more = {n for n, ds in uses.items() if ds & hit} - hit
        if not more:
            break
        hit |= more
    hit |= {n for n, ds in tests_with.items() if ds & hit}
print("\n".join(sorted(hit)))
') || exit 2

touches '\.rs$' && run "rustfmt (--check)" cargo fmt --all -- --check

if [[ -n "$packages" ]]; then
  flags=()
  while IFS= read -r package; do flags+=(-p "$package"); done <<< "$packages"
  named=$(tr '\n' ' ' <<< "$packages")
  run "clippy: $named" cargo clippy "${flags[@]}" --all-targets --all-features -- -D warnings
  run "test: $named" cargo test "${flags[@]}" --all-features
  if grep -qE '^turul-rt-(core|fixtures)$' <<< "$packages"; then
    for target in wasm32-unknown-unknown wasm32-wasip2; do
      run "$target" cargo check -p turul-rt-core -p turul-rt-fixtures --target "$target"
    done
  fi
fi

touches '^crates/turul-rt(-wasm|-macros)?/|^crates/turul-rt-core/src/|^scripts/check-wasm\.sh$' &&
  run "WebAssembly backend and facade, under wasmtime and in a headless browser" scripts/check-wasm.sh

# Whether anything the contract or the executor is built from has changed: a version in the lock file, or a feature
# list in the workspace manifest.
dependencies_changed() {
  SINCE="$since" python3 -I -c '
import os, re, subprocess, sys

def read(path, at=None):
    if at:
        return subprocess.run(["git", "show", at + ":" + path], capture_output=True, text=True).stdout
    return open(path).read()

def used(lock, manifest):
    packages = {}
    for block in lock.split("[[package]]")[1:]:
        field = lambda key: (re.search("^" + key + " = \"(.*)\"", block, re.M) or [None, ""])[1]
        listed = re.search(r"^dependencies = \[(.*?)\]", block, re.M | re.S)
        needs = [d.split()[0] for d in re.findall("\"(.*?)\"", listed[1])] if listed else []
        packages.setdefault(field("name"), []).append((field("version"), field("checksum"), needs))
    seen, todo = set(), ["turul-rt-core", "turul-rt-executor"]
    while todo:
        name = todo.pop()
        if name not in seen:
            seen.add(name)
            todo += [n for p in packages.get(name, []) for n in p[2]]
    theirs = {n for n in seen if not n.startswith("turul-")}
    versions = {(n, v, c) for n in theirs for v, c, _ in packages.get(n, [])}
    declared = {l for l in manifest.splitlines() if l.split(" =")[0] in theirs}
    return versions, declared

since = os.environ["SINCE"]
then = used(read("Cargo.lock", since), read("Cargo.toml", since))
sys.exit(0 if then != used(read("Cargo.lock"), read("Cargo.toml")) else 1)
'
}

# Concurrency and ownership: each model and Miri run follows the sources it covers.
models=()
touches '^crates/turul-rt-core/(src/cancel\.rs|tests/loom_cancellation\.rs)$' && models+=(cancellation)
touches '^crates/turul-rt-core/(src/(task|reserve)\.rs|tests/loom_task\.rs)$' && models+=(task)
touches '^crates/turul-rt-executor/src/|^scripts/check-loom\.sh$' && models+=(executor)
touches '^crates/turul-rt-native/(src/(driving|reactor|readiness)\.rs|Cargo\.toml)$' && models+=(reactor)
touches '^scripts/check-loom\.sh$|^crates/turul-rt-(core|executor)/Cargo\.toml$' && models=(cancellation task executor reactor)
concurrency_dependencies=
if touches '^Cargo\.(toml|lock)$' && dependencies_changed; then
  concurrency_dependencies=1
  models=(cancellation task executor reactor)
fi
[[ ${#models[@]} -gt 0 ]] && run "loom models: ${models[*]}" scripts/check-loom.sh "${models[@]}"

miri=()
touches '^crates/turul-rt-core/(src/(cancel|context|handle|scope|sync|task)\.rs|tests/)|^scripts/check-miri\.sh$' && miri+=(core)
touches '^crates/turul-rt-executor/(src|tests)/|^scripts/check-miri\.sh$' && miri+=(executor)
if [[ -n "$concurrency_dependencies" ]] || touches '^crates/turul-rt-(core|executor)/Cargo\.toml$'; then
  miri=(core executor)
fi
[[ ${#miri[@]} -gt 0 ]] && run "miri: ${miri[*]}" scripts/check-miri.sh "${miri[@]}"

touches '^crates/turul-rt-(executor|native)/(src|tests)/|^crates/turul-rt-core/src/(handle|task)\.rs$|^scripts/check-candidates\.sh$' &&
  run "test, every native scheduler candidate" scripts/check-candidates.sh

# Dependency and crate rules.
manifests='(^|/)Cargo\.(toml|lock)$|^deny\.toml$'
touches "$manifests" && run "cargo-deny" cargo deny check
touches '^benchmarks/runtime-contract/(.*\.(py|tsv|txt)|historical\.sha256)$|^scripts/verify\.sh$' &&
  run "benchmark scoring tests" python3 -I benchmarks/runtime-contract/test_score.py
if [[ -n "$packages" ]] || touches '^scripts/check-(lints|independence)\.sh$'; then
  run "safe Rust policy" scripts/check-lints.sh
  run "crate independence" scripts/check-independence.sh
fi
touches '^scripts/check-tokio\.sh$' && run "tokio check self-test (both paths)" scripts/check-tokio.sh --self-test
touches "$manifests|^scripts/check-tokio\.sh\$" && run "tokio guarantees" scripts/check-tokio.sh
touches "$manifests|^scripts/check-package\.sh\$|^crates/[^/]+/(README\.md|LICENSE-[A-Z]+)\$|^LICENSE-" && run "packaged crates" scripts/check-package.sh
touches '^scripts/run-examples\.sh$' && run "examples" scripts/run-examples.sh
touches '^crates/turul-rt/(src/|Cargo\.toml$)' &&
  run "facade with no backend" cargo check -p turul-rt --no-default-features --locked

if [[ -z "$packages" ]]; then echo "no package is affected"; fi
exit "$fail"
