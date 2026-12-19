#!/usr/bin/env bash
# ADR-001 M0 classified tokio inventory (adr-001-impact.md, "Internal migration size").
# Line-level: every line of Rust source that names `tokio` is one reference, classified by
# where it sits (production, test, example, proc-macro emission) and by the kind of tokio
# path it names. Multi-line `use` groups are counted by their first line only (limitation).
# Writes machine-readable TSV to stdout: repo, crate, file, line, class, kind.
# Summary counts are printed to stderr.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
inputs="$here/.inputs"
[ -d "$inputs/turul-a2a" ] || "$here/pin.sh" > /dev/null

{
printf 'repo\tcrate\tfile\tline\tclass\tkind\n'
for repo in turul-a2a turul-mcp-framework; do
  root="$inputs/$repo"
  grep -rn --include='*.rs' -E 'tokio' "$root" --exclude-dir=target --exclude-dir=.git || true
done | awk -v inputs="$inputs/" '
{
  file = $0; sub(/:[0-9]+:.*/, "", file)
  rest = substr($0, length(file) + 2); lineno = rest; sub(/:.*/, "", lineno)
  text = substr(rest, length(lineno) + 2)
  rel = file; sub(inputs, "", rel)
  split(rel, parts, "/"); repo = parts[1]
  crate = parts[2]
  if (parts[2] == "crates") crate = parts[3]
  if (parts[2] != "crates") crate = "(" parts[2] ")"
  if (rel ~ /(^|\/)examples\//) cls = "example"
  else if (rel ~ /(^|\/)(tests|benches)\/|tests-ext|_tests?\.rs$|\/tests?\.rs$/ || text ~ /#\[tokio::test/) cls = "test"
  else cls = "prod"
  if (crate ~ /derive|macros$/ && cls == "prod" && text ~ /tokio/) kind = "macro-emit"
  else if (text ~ /tokio::(main|test)\]|tokio::(select|join|try_join|pin)!/) kind = "macro"
  else if (text ~ /tokio::runtime|Runtime::new|tokio::runtime::Builder/) kind = "runtime"
  else if (text ~ /spawn|JoinHandle|JoinSet|AbortHandle/) kind = "spawn"
  else if (text ~ /tokio::time|sleep|interval|timeout|Instant/) kind = "time"
  else if (text ~ /tokio::net|TcpStream|TcpListener|UdpSocket|TokioIo|tokio::io|AsyncRead|AsyncWrite|tokio::fs/) kind = "net-io"
  else if (text ~ /tokio::sync|CancellationToken|mpsc|oneshot|watch|broadcast|Mutex|RwLock|Semaphore|Notify/) kind = "sync"
  else if (text ~ /tokio_stream|tokio_util|StreamReader|ReaderStream/) kind = "stream-util"
  else kind = "other"
  printf "%s\t%s\t%s\t%s\t%s\t%s\n", repo, crate, rel, lineno, cls, kind
}'
} > "$here/inventory-raw.tsv"

awk -F'\t' 'NR>1 { n[$1 "\t" $5 "\t" $6]++ } END { printf "repo\tclass\tkind\tlines\n"; for (k in n) printf "%s\t%d\n", k, n[k] }' \
  "$here/inventory-raw.tsv" | sort > "$here/inventory-summary.tsv"
cat "$here/inventory-summary.tsv" >&2
