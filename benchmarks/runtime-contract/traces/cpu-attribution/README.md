# Where the server's CPU goes, native against Tokio

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

2026-12-28, Linux, four serving workers, server on four CPUs, load generator on twelve others; turul-rt `b3f8a44`,
turul-http `a3d7367`, the loads and harness of its RPC benchmark at rates every server holds.

## Answer

- **The runtime is a small part of a request.** Its own code and the kernel work of sleeping and waking are 12% of
  native's CPU on `a2a-live` and 4% on `mcp-long` (Tokio 11% and 3%).
- **Queue operations are not worth optimising for these workloads.** Run queues take 0.14 µs of 16.45 µs a request on
  `a2a-live` (0.9%) and 0.10 of 47.03 on `mcp-long` (0.2%). Removing them entirely would not reach 1%.
- **15% less CPU than Tokio cannot come from the runtime here.** With a runtime that cost nothing, native would use
  10% less than default Tokio on `a2a-live` and 3% less on `mcp-long`.
- **Native's extra CPU is in its reactor and its wake-ups**, not its queues: on `a2a-live`, 0.28 µs more waiting for
  sockets and 0.16 µs more parking and waking, out of 0.42 µs more in all, much of the first in checking a socket's readiness on each read. Native's context switches
  are 1.4 times Tokio's on `a2a-live` and 2.3 times on `mcp-long`.

## CPU a request

Microseconds, lower is better. Defaults on both sides; the totals with tuned settings are within 0.5 µs of these
([`table.txt`](table.txt)).

| Kind of work | `a2a-live` native | `a2a-live` Tokio | `mcp-long` native | `mcp-long` Tokio |
| --- | --- | --- | --- | --- |
| The handler's computing | 7.46 | 7.35 | 23.39 | 23.33 |
| Kernel: socket reads and writes | 3.35 | 3.35 | 3.85 | 3.78 |
| Allocator | 0.86 | 0.75 | 11.31 | 11.02 |
| JSON and RPC | 1.53 | 1.54 | 5.22 | 5.38 |
| HTTP | 0.93 | 0.91 | 0.87 | 0.89 |
| Runtime: scheduling and waking | 0.56 | 0.71 | 0.55 | 0.62 |
| Runtime: waiting for sockets | 0.47 | 0.19 | 0.41 | 0.17 |
| Runtime: parking and waking, kernel | 0.42 | 0.26 | 0.43 | 0.25 |
| Runtime: waiting for sockets, kernel | 0.33 | 0.34 | 0.32 | 0.33 |
| Runtime: run queues | 0.14 | 0.03 | 0.10 | 0.01 |
| Runtime: timers, clock and socket calls | 0.12 | 0.28 | 0.09 | 0.21 |
| **All, with what is not listed** | **16.45** | **16.03** | **47.03** | **46.56** |

Instructions a request, user and kernel: 159,538 against 157,069 on `a2a-live` (+1.6%), 567,831 against 559,695 on
`mcp-long` (+1.5%). CPU a request varied by at most 0.21 µs between the three counted runs of a server.

## Against the message benchmark

[`../message-path`](../message-path/report.md) found native executing 954 to 973 instructions a message against plain
Tokio's 620, with the run queue's `push` and `pop` the largest cost. That is a benchmark that does nothing but pass
messages. A request here takes about 160,000 instructions, so a few hundred saved for each wake-up does not show.

The cost of a queue and the order of a queue are different things: the order still decides how long a busy connection
waits past capacity ([`../busy-connection-waits`](../busy-connection-waits/README.md)).

## Elsewhere

- On `mcp-long` the allocator takes 24% of the CPU on both backends; on native, nearly all of it is called from JSON and
  RPC code.
  Fewer allocations there, or another allocator, is the largest saving seen; it would help Tokio as much.
- Kernel socket reads and writes are 20% on `a2a-live` on both.

## How

[`setup.sh`](setup.sh) builds both servers with frame pointers and line tables (copy
[`../overload/inplace.py`](../overload/inplace.py) beside it); [`cpu.sh`](cpu.sh) counts three rounds
([`stat.tsv`](stat.tsv)) and samples one at 999 Hz; [`attribute.py`](attribute.py) sorts the samples
([`attribute.txt`](attribute.txt)) and [`table.py`](table.py) turns the shares into time a request.
The raw samples and both binaries are archived ([manifest](../../linux-cpu-attribution-archive.tsv)).

## Limits

- The shares come from one sampled run of each server, about 10,000 samples or more; only the totals were repeated.
- A sample goes to the function, or for dependencies the source file, it was in. Code inlined from this workspace goes
  to the function that holds it. Kernel time goes to the call that entered the kernel; kernel symbols were not
  readable, so it is not split further.
- Synthetic servers over loopback, two loads, one machine. Not the frameworks, and nothing about latency.
