# Comparisons with Tokio's defaults, on loads that stream

The first two of the three comparisons of ADR-001: native's default against Tokio's defaults, and native's profile for a
workload against Tokio's defaults. The third, both tuned, is a campaign of its own. Ten paired rounds on the Linux
machine, four workers, the server held to four processors with its threads free to move among them. [`run.sh`](run.sh)
runs it and [`arms.json`](arms.json) declares, before it runs, what each server is.

No result yet. A trial round on 2026-12-29 (turul-rt `81947c0`, `turul-http` `e0abdfb`) took about three minutes and is
not a result: its loads are a version that timed cancellation partly after the load had stopped.
