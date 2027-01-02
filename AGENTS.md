# Repository Guidelines

The engineering rules are in [CLAUDE.md](CLAUDE.md) and are not restated here: read it before changing code, ADRs or configuration. Its State section says what is authorised now.

- Design: [ADR-001](docs/adr/ADR-001-shared-runtime-transport-durable-execution.md), read before changing structure; [ADR-002](docs/adr/ADR-002-runtime-contract.md) contract; [ADR-013](docs/adr/ADR-013-runtime-facade-and-bootstrap.md) facade and backends; [ADR-009](docs/adr/ADR-009-executor-scheduling-policy.md) schedulers; [the others](docs/adr/README.md).
- Verify: `scripts/verify.sh` before a push; `scripts/check-turul-http.sh` after a backend or executor change; `scripts/ci-gates.sh` at integration milestones and before parking.
