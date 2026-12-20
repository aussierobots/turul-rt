
## Reproduce

All commands run from the repository root on a quiet machine.

```bash
# Spawn and join, completions, shapes, wake, skew (benchmarks/runtime-contract)
RUNS=5 RUNS_SKEW=3 benchmarks/runtime-contract/run_scheduler.sh            # every tier; or name tiers
# Connection bursts (benchmarks/listen-control; needs the binaries named in its README)
benchmarks/listen-control/run.sh pairs|backlog|drain|colocation|busy|sharedbusy
# Timers, HTTP matrix, pruning control, tokens (benchmarks/concurrency)
benchmarks/concurrency/run.sh timers|matrix|prune|token|eventworkers
benchmarks/concurrency/sample_events.sh BINARY_DIR OUT_DIR   # one macOS stack sample of each server under 1,000 event streams; tops.tsv is kept as events-sample-tops.tsv
# Producer scaling, burst size and executor variants (benchmarks/runtime-contract; the binaries are built as its README says)
python3 benchmarks/runtime-contract/producer_scaling.py producer-scaling.tsv LABEL=BINARY:SERIES ...
SITES=producers2,producers4 PER_PRODUCER=64,128,250,256,257,512,1024 python3 benchmarks/runtime-contract/producer_scaling.py queue-size-sweep.tsv LABEL=BINARY:SERIES ...
python3 benchmarks/runtime-contract/build_variants.py TREE OUT_DIR TARGET_DIR VARIANT...
EXECUTOR_BINARY=PATH benchmarks/concurrency/run.sh eventworkers-executor   # the native server built with benchmarks/executor/native-backend.patch
# This document and the report page
benchmarks/report/render.sh
```

`prune` needs a build with pruning removed: `git apply -p1 benchmarks/concurrency/no-pruning.patch` to a scratch copy, build
`turul-rt-concurrency` for each backend, and point `NOPRUNE_DIR` at the two binaries. The accept trace is built the same way from
`benchmarks/listen-control/accept-trace.patch`. Neither patch is committed to the crates.

## Raw evidence

Per-run sample files are git-ignored (`benchmarks/runtime-contract/scheduler-samples.tsv`); the summaries and the environment
files (`*.env`: revision, whether the tree was dirty, host settings) are committed. The per-run logs of the connection studies
are in `/Volumes/u01msm2tb/builds/evidence/listen-control/<timestamp>-<study>/` on fig. A durable home for them is a decision for
the maintainer ([ADR-001 amendment proposal](adr-001-amendment-proposal.md), amendment C). The two stack samples are kept in `/Volumes/u01msm2tb/builds/evidence/events-profile/`.
