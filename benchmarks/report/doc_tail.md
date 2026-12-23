
## Reproduce

The commands run from the repository root on a quiet machine. The server and load harnesses are in the `turul-http` repository, so the
lines marked `turul-http` run from its root; the result files the document is built from are kept here under the same paths.

```bash
# Spawn and join, completions, shapes, wake, skew (benchmarks/runtime-contract)
RUNS=5 RUNS_SKEW=3 benchmarks/runtime-contract/run_scheduler.sh            # every tier; or name tiers
# turul-http: connection bursts (needs the binaries named in the README there)
benchmarks/listen-control/run.sh pairs|backlog|drain|colocation|busy|sharedbusy
# turul-http: timers, HTTP matrix, tokens, candidates
benchmarks/concurrency/run.sh timers|matrix|token|eventworkers|candidates
benchmarks/concurrency/sample_events.sh BINARY_DIR OUT_DIR   # one macOS stack sample of each server under 1,000 event streams; tops.tsv is kept as events-sample-tops.tsv
# Producer scaling, burst size and executor variants (benchmarks/runtime-contract; the binaries are built as its README says)
python3 benchmarks/runtime-contract/producer_scaling.py producer-scaling.tsv LABEL=BINARY:SERIES ...
SITES=producers2,producers4 PER_PRODUCER=64,128,250,256,257,512,1024 python3 benchmarks/runtime-contract/producer_scaling.py queue-size-sweep.tsv LABEL=BINARY:SERIES ...
python3 benchmarks/runtime-contract/build_variants.py TREE OUT_DIR TARGET_DIR VARIANT...
# This document and the report page
benchmarks/report/render.sh
```

The pruning control (`prune.tsv`) used builds of the harness with `benchmarks/concurrency/no-pruning.patch` applied to a scratch copy, and the
accept trace used `benchmarks/listen-control/accept-trace.patch` of `turul-http` the same way. `turul-http`'s script no longer has the
`prune` study. Neither patch is applied to the crates.

## Raw evidence

Per-run sample files are git-ignored (`benchmarks/runtime-contract/scheduler-samples.tsv`); the summaries and the environment
files (`*.env`: revision, whether the tree was dirty, host settings) are committed. The per-run logs of the connection studies
are in `/Volumes/u01msm2tb/builds/evidence/listen-control/<timestamp>-<study>/` on fig. A durable home for them is a decision for
the maintainer ([ADR-001](../adr/ADR-001-shared-runtime-transport-durable-execution.md), Open questions). The two stack samples are kept in `/Volumes/u01msm2tb/builds/evidence/events-profile/`.
