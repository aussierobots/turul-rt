# ADR-001 amendment proposal: performance qualification, soak tiers, evidence retention

Status: **Proposed, for the maintainer's decision.** ADR-001 itself is unchanged. Date: 2026-12-20.

## Why

Three things in ADR-001 did not survive contact with the measurements.

1. The plan parks the native backend as soon as it works, and measures performance at M7. The M3 numbers (a native multi-thread
   spawn 1.64× the tokio backend and 3.27× plain tokio on the first harness, and up to 4.7× with four producers on the scheduler study's, `status-2026-12.md`, `performance-investigation.md`) mean the design that M7 would replace is not yet
   known to be the problem. The connection-burst work (`connection-burst-investigation.md`) also showed that a reported
   native-specific failure rate mostly came from running the server and its clients in one process. Qualifying core performance before framework work would have found both.
2. The Confirmation table asks for a 24-hour soak at every gate. That is right for production readiness and too slow for a
   development milestone.
3. ADR-001 says raw benchmark results are kept in the repository. Raw samples are large, and some are git-ignored. Nothing says
   where the evidence behind a published number lives.

## Amendment A: core performance qualification

Add a milestone **M3b Core performance qualification** between M3 part 1 and the framework ports, and make framework adoption
(M3 parts 2 to 4) wait for it. M3b does not decide the M7 scheduler. It decides whether native is sound enough to build on, and
what M7 must fix.

Proposed exit criteria. Every figure is the median of at least five independent processes on fig, against the Turul tokio
backend and plain tokio, with the raw samples archived under Amendment C. The thresholds are proposals for the maintainer to set.

| Check | Proposed threshold |
| --- | --- |
| Spawn and join, multi-thread, 1 to 8 workers, three spawn sites | Native within 1.25× of the Turul tokio backend at every worker count (today: 1.6× to 1.8× with an outside spawner, 1.4× to 2.6× spawning on a worker and up to 4.7× with four producers, for two to eight workers; native is faster at one worker) |
| Separate-process HTTP at 100, 500 and 1,000 active clients, workloads immediate, JSON, CPU, event streams | p99 no more than 5% worse than the tokio backend; no throughput gate at this stage |
| Connection burst, separate processes, 4,500 one-request clients, at least nine runs per server | Failure rate not above the independent control server's, within the spread of nine runs |
| The same burst against a server carrying 500 open event streams, and against a server that also makes outbound calls on its runtime | No more failures than the tokio backend; event lateness p99 no worse than 5% |
| Skewed load (5% heavy requests, 1% control operations), open-loop arrivals | Control-operation p99 no worse than the tokio backend |
| Timer-only runs, 100 to 8,000 tasks | Lateness and throughput no worse than the tokio backend |
| Harness validity | Every harness has negative tests that make it fail on a wrong status, wrong body, short echo and broken stream |

ADR-001's M7 gate (p99 within 5%, throughput 15% better, overload, soak) is unchanged and still decides the default backend.

## Amendment B: soak tiers

Replace the single "Soak (24 h mixed load)" row with tiers. Each run has automated resource monitoring (resident memory
sampled, connection and handler counts, error counters) and fails on an unexplained error, a resident-memory slope above a
stated bound, a handler that stays live, or a missing or unreadable reading.

| Tier | When | Length |
| --- | --- | --- |
| Development change | A change to a runtime or transport crate | 2 to 5 minutes |
| Performance investigation | Before and after an experiment | 10 to 15 minutes |
| Milestone verification | Closing a milestone; per backend, one at a time | 30 to 60 minutes (30 minutes for the current development milestone) |
| Pre-release | A tagged release | 2 to 4 hours |
| Production readiness | The M7 default-backend gate, if the maintainer decides it is justified | 24 hours |

The 24-hour soak stays in the M7 gate. Frozen-revision soaks of 30 minutes per backend already exist
(`verified-revision.md`).

## Amendment C: evidence retention

Replace "raw results kept in the repository" with: summaries, scripts, environment files and a manifest are committed; raw
samples and per-run logs are archived outside git under a content-hash name, and the manifest in git lists each archive's hash,
the revision it was taken at, whether the tree was dirty, the host, and the exact command that reproduces it. A published number
cites a manifest entry. An archive is never edited; a rerun is a new entry.

## What each amendment costs

- A adds one milestone and about a day of harness runs per backend change; the harnesses exist.
- B adds no code. It changes which soak a change must pass.
- C adds a manifest file and a script that writes it. Raw archives sit on fig's external volume today
  (`/Volumes/u01msm2tb/builds/evidence/`) and need a durable home the maintainer chooses.

## Decisions needed

1. Accept A, with thresholds as written or changed.
2. Accept B.
3. Accept C, and name the durable location for raw archives.
