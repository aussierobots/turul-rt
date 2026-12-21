#!/usr/bin/env bash
# Line, function and region coverage of the runtime, transport and native backend crates, per source file and per crate,
# from every test (the tokio backend with its test clock on, and every backend feature of turul-http). Needs cargo-llvm-cov and the llvm-tools-preview component. Writes
# docs/plans/coverage.tsv (file, regions, missed regions, functions, missed functions, lines, missed lines) and
# prints a per-crate summary. The loom models run only under `--cfg loom` and are not part of this figure.
set -euo pipefail
cd "$(dirname "$0")/.."

out=docs/plans/coverage.tsv
json="$(mktemp)"
features=turul-rt-tokio/test-util,turul-http/hyper,turul-http/rt-tokio,turul-http/rt-native,turul-http/conformance,turul-sse/stream
cargo llvm-cov --no-report -p turul-rt -p turul-rt-macros -p turul-rt-executor -p turul-rt-tokio -p turul-rt-native -p turul-rt-fixtures \
  -p turul-http -p turul-sse --features "$features" >&2
# A native scheduler candidate runs its code only when it is selected, so each runs the suites that start a native runtime.
for candidate in borrowed worker-local borrowed-slots worker-local-slots; do
  TURUL_RT_NATIVE_CANDIDATE="$candidate" cargo llvm-cov --no-report -p turul-rt-native -p turul-http -p turul-sse --features "$features" >&2
done
cargo llvm-cov report --json --output-path "$json" >&2
python3 - "$json" "$out" <<'PY'
import json, os, sys
data = json.load(open(sys.argv[1]))["data"][0]["files"]
root = os.getcwd() + "/"
rows = []
for f in data:
    path = f["filename"].replace(root, "")
    if not path.startswith("crates/") or "/src/" not in path:
        continue
    s = f["summary"]
    rows.append((path, s["regions"]["count"], s["regions"]["count"] - s["regions"]["covered"],
                 s["functions"]["count"], s["functions"]["count"] - s["functions"]["covered"],
                 s["lines"]["count"], s["lines"]["count"] - s["lines"]["covered"]))
rows.sort()
with open(sys.argv[2], "w") as out:
    out.write("file\tregions\tmissed_regions\tfunctions\tmissed_functions\tlines\tmissed_lines\n")
    for r in rows:
        out.write("\t".join(map(str, r)) + "\n")
crates = {}
for r in rows:
    crate = r[0].split("/")[1]
    c = crates.setdefault(crate, [0] * 6)
    for i in range(6):
        c[i] += r[i + 1]
print("crate\tregion coverage\tfunction coverage\tline coverage")
for crate, c in sorted(crates.items()):
    pct = lambda total, missed: "n/a" if total == 0 else f"{100 * (total - missed) / total:.1f}%"
    print(f"{crate}\t{pct(c[0], c[1])}\t{pct(c[2], c[3])}\t{pct(c[4], c[5])}")
PY
