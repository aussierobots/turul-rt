# Sourced by ci-gates.sh and verify.sh. Runs a named check and records that it passed on this code, so that the same
# check is not run twice on the same code.
#
# FRESH=1 runs every check whatever is recorded. SKIP is a pattern of check names to leave out, and GATE a pattern of the
# only names to run.

records="${CARGO_TARGET_DIR:-$PWD/target}/gates"
fail=0

# The compilers and tools a check can run with. One that is not installed adds nothing.
tools() {
  rustc -vV
  cargo -V
  rustc +nightly -vV 2>/dev/null
  cargo +nightly miri --version 2>/dev/null
  cargo deny --version 2>/dev/null
  # The settings that change what a check builds or explores.
  env | grep -E '^(RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|RUSTDOCFLAGS|RUSTUP_TOOLCHAIN|CARGO_BUILD_[A-Z_]*|CARGO_PROFILE_[A-Z_]*|MIRIFLAGS|LOOM_[A-Z_]*|PROPTEST_[A-Z_]*|CANDIDATES|PARKED|TURUL_[A-Z_]*)=' | sort
}
tool_versions=$(tools || true)

# A digest of what a check's result depends on: the tools, and every file but the documents at the root and under docs/.
# A crate's README and licences are part of its package, so they count, and so do the workload guides, whose code is
# compiled and run.
code_key() {
  local files
  files=$({
    git ls-files -co --exclude-standard -- . ':(exclude)docs' ':(exclude,glob)*.md'
    git ls-files -co --exclude-standard -- docs/workloads
  } |
    while IFS= read -r file; do if [[ -f "$file" ]]; then printf '%s\n' "$file"; fi; done)
  {
    printf '%s\n' "$tool_versions" "$files"
    git hash-object --stdin-paths <<< "$files"
  } | git hash-object --stdin
}

# run NAME COMMAND [ARGS...]
run() {
  local name=$1
  shift
  if [[ -n "${SKIP:-}" && "$name" =~ ^($SKIP)$ ]] || [[ -n "${GATE:-}" && ! "$name" =~ ^($GATE)$ ]]; then
    return
  fi
  echo "=== $name ==="
  local key record started=$SECONDS
  key=$(code_key)
  record="$records/$key/$(printf '%s\n' "$name $*" | git hash-object --stdin)"
  if [[ -z "${FRESH:-}" && -f "$record" ]]; then
    echo "  PASS (already, on this code)"
    return
  fi
  if "$@"; then
    echo "  PASS ($((SECONDS - started)) s)"
    # Not recorded: a check whose code changed while it ran, and cargo-deny, whose advisory database changes without it.
    if [[ "$name" != cargo-deny && "$(code_key)" == "$key" ]]; then
      mkdir -p "$records/$key"
      echo "$name: $*" > "$record"
    fi
  else
    echo "  FAIL ($*)"
    fail=1
    # An earlier pass on this code is contradicted. After a fresh run, none of them is trusted.
    if [[ -n "${FRESH:-}" ]]; then rm -rf -- "${records:?}/${key:?}"; else rm -f -- "$record"; fi
  fi
}
