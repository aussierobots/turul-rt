# Repository Guidelines

The rules for this repository are in [CLAUDE.md](CLAUDE.md). It is the single source, so this file does not restate them: read it before changing code, ADRs or workspace configuration.

- Governing design: [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md). Read it before changing structure.
- Backends, schedulers, preludes and bootstrap: [ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md), summarised in CLAUDE.md under Backends and selection.
- Local gates: `scripts/verify.sh` before a push; `scripts/ci-gates.sh` at integration milestones and before parking (CLAUDE.md, Verification).
