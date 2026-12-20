#!/bin/sh
# Writes docs/plans/performance-investigation.md, docs/plans/runtime-abstraction-review.md and, if a path is given, the report page, from the studies' .tsv files.
# Usage: benchmarks/report/render.sh [PAGE_HTML]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
page=${1:-$(mktemp -t turul-report).html}
python3 "$here/build.py" "$page"
python3 "$here/to_markdown.py" "$page" "$here/../../docs/plans/performance-investigation.md"
python3 "$here/build_review.py" "$here/../../docs/plans/runtime-abstraction-review.md"
echo "page: $page"
