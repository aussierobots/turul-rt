# Bootstrap: initialise the turul-rt repository

Instructions for the first Claude Code session in this repo. Scope: scaffolding only. No runtime, HTTP or task logic yet; that starts with M0 and M1 of ADR-001.

Read first: `CLAUDE.md`, then `docs/adr/ADR-001-shared-runtime-transport-durable-execution.md` (Architecture overview, Dependency policy, Versioning and governance, Implementation milestones).

The workspace follows the standards of turul-a2a and turul-mcp-framework. Where the two differ, the choice is stated below. Look at both repos (`~/turul-a2a`, `~/turul-mcp-framework`, or GitHub) before guessing a convention.

## Already provided in this repo

- `LICENSE-MIT`, `LICENSE-APACHE`: copied from turul-mcp-framework; copyright holder Toast Technology Pty Ltd (2026).
- `.gitignore`: turul-a2a's and turul-mcp-framework's merged.
- `rust-toolchain.toml`: stable channel with `rustfmt`, `clippy`, as turul-mcp-framework, plus the two wasm targets.
- `CLAUDE.md`, `docs/adr/`, `docs/plans/`.

## Steps

1. **Workspace `Cargo.toml`**, laid out as in both frameworks:
   - `[workspace]` with `resolver = "3"` and an explicit `members` list: crates under `crates/`, examples (none yet) under `examples/`.
   - `[workspace.package]` as turul-a2a: `version = "0.0.1"` (one workspace version, as turul-a2a, because these crates release together before 1.0; switch to per-crate versions as turul-mcp-framework does when `turul-rt` reaches 1.0 and backends stay 0.x), `edition = "2024"`, `authors = ["Nick Hortovanyi <nick@aussierobots.com.au>"]`, `license = "MIT OR Apache-2.0"`, `repository = "https://github.com/aussierobots/turul-rt"`, `rust-version = "1.94"`, `keywords`, `categories`, `homepage` (ask for the URL; the frameworks use `https://aussierobots.com.au/turul-a2a.html` and `.../turul-mcp.html`).
   - `[workspace.dependencies]`: every external dependency declared once here; every internal crate as `{ path = "crates/<name>", version = "0.0.1" }`.
2. **Crates under `crates/`**. Each `Cargo.toml` inherits fields as turul-a2a's crates do (`version.workspace = true`, `edition.workspace = true`, `authors`, `license`, `repository`, `keywords`, `categories`, `rust-version`, `homepage` all `.workspace = true`), plus its own `description`, `readme = "README.md"`, `documentation = "https://docs.rs/<name>"`, and `publish = false` until release. Dependencies use `{ workspace = true }`. Each crate gets a short `README.md` and a `src/lib.rs` whose crate doc states its role from ADR-001, in the style of turul-a2a's crate docs. No dependencies yet.
   - `turul-rt`
   - `turul-rt-macros` (`proc-macro = true`)
   - `turul-rt-native` (the only crate without `#![forbid(unsafe_code)]`)
   - `turul-rt-tokio`
   - `turul-rt-wasm`
   - `turul-http`
   - `turul-sse`
   - `turul-task`
   - `turul-lambda-runtime`
   - `turul-aws`
3. **`AGENTS.md`**: both frameworks keep one beside `CLAUDE.md` for other agents, headed "# Repository Guidelines". Create it with the same rules as `CLAUDE.md`.
4. **`.claude/agents/`**: tracked in both frameworks (see `.gitignore`). Create it only if a shared subagent is added; none yet.
5. **`CHANGELOG.md`** with an Unreleased section, and a short **`README.md`**: one paragraph on purpose, the four-foundation table from `CLAUDE.md`, a link to ADR-001, status "pre-release, design stage", and the licence section in the same wording as turul-a2a's README.
6. **`clippy.toml`**: `disallowed-methods` for `std::time::Instant::now`, `std::time::SystemTime::now`, `std::thread::spawn`, `tokio::spawn`, `tokio::task::spawn`. Backend crates opt out with `#![allow(clippy::disallowed_methods)]` and a reason comment.
7. **`deny.toml`** (cargo-deny): licences MIT, Apache-2.0 and common permissive ones; `[bans]` entry for `tokio` with a `wrappers` allowlist: `hyper`, `aws-config`, `aws-smithy-async`, `aws-smithy-runtime-api`, `aws-smithy-runtime`, `aws-smithy-http-client`, `turul-rt-tokio`.
8. **`scripts/`**, as both frameworks keep their gate scripts there:
   - `check-tokio.sh`: fails if `cargo tree -e normal -i tokio` finds tokio reachable from `turul-rt`, `turul-rt-native` or `turul-rt-wasm`, or if `cargo tree -e normal,features -i tokio` shows any tokio feature other than `sync` outside `turul-rt-tokio`.
   - `ci-gates.sh`: the local gate runner, in the style of turul-mcp-framework's: fmt, clippy `-D warnings`, tests, wasm checks, cargo-deny, `check-tokio.sh`.
9. **CI** `.github/workflows/ci.yml` (as turul-mcp-framework): runs the same gates on `dtolnay/rust-toolchain@stable`.
10. **`Cargo.lock` is committed** (turul-a2a's choice; turul-mcp-framework ignores it). Reason: `check-tokio.sh` needs a reproducible resolved graph.
11. **Verify**: `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, `cargo check` for `turul-rt`, `turul-sse`, `turul-http`, `turul-task` on `wasm32-unknown-unknown` and `wasm32-wasip2`, and `scripts/ci-gates.sh` all pass. Then commit as "Initialise turul-rt workspace and ADR-001".

## Check before publishing anything

- Whether the crate names `turul-rt`, `turul-http`, `turul-sse`, `turul-task`, `turul-lambda-runtime`, `turul-aws` and the `turul-rt-*` names are free on crates.io (not verified).
- Whether the repo name should stay `turul-rt` now that it also holds transport and durable execution (crate names can stay either way).

## Next, after the bootstrap

Propose the M0 plan from ADR-001: tokio baselines and the classified migration inventory of turul-a2a and turul-mcp-framework (with `protocol-2025-11-25` off for MCP). Do not start M1 until that plan is agreed.
