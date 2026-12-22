#!/usr/bin/env bash
# Runs the gates of the turul-http repository against this tree, at the turul-http commit that ci/turul-http.rev names.
# The HTTP and SSE suites live there and build this workspace from a sibling directory, so a change to a runtime backend
# or to the executor is checked here by them.
#
# Usage: scripts/check-turul-http.sh   (TURUL_HTTP_REPO names another place to clone from, such as a local checkout)
set -euo pipefail
cd "$(dirname "$0")/.."

here="$PWD"
rev="$(cat ci/turul-http.rev)"
repo="${TURUL_HTTP_REPO:-https://github.com/aussierobots/turul-http}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

git clone --quiet "$repo" "$work/turul-http"
git -C "$work/turul-http" checkout --quiet --detach "$rev"
ln -s "$here" "$work/turul-rt"
# Its packaging gate packages the turul-rt commit that repository pins, not this tree, so it has nothing to check here.
SKIP="${SKIP:+$SKIP|}packaging" "$work/turul-http/scripts/ci-gates.sh"
