# The A2A server on native and on Tokio

`turul-a2a`'s own server, not the test loads of this repository. Run and reported by that repository's session; the medians below were recomputed from its rows. [`rt7.tsv`](rt7.tsv) has the latency and CPU rows, [`rt7.perf`](rt7.perf) the context switches and CPU migrations of the server process, [`rt7.env`](rt7.env) the machine and builds.

2026-12-29, turul-rt `7cf613c`, `turul-a2a` `d56f9c8` with uncommitted changes to its harness, `turul-http` `33d2d5f`, server on CPUs 0 to 3, open-loop fixed rates, ten runs, median. Every server setting is the default but the one named. Not scored: these are not loads the scorer knows.

| Load | Server | p50 / p99 us | Status probe p99 us | CPU us a request | Context switches a request | Migrations a request |
| --- | --- | --- | --- | --- | --- | --- |
| card 160,000 | native | 19 / 28 | 42 | 12.7 | 2.20 | 0.008 |
| | native, one task a steal | 19 / 29 | 45 | 12.7 | 2.20 | 0.008 |
| | Tokio | 18 / 444 | 458 | 9.8 | 0.84 | 0.002 |
| get 145,000 | native | 21 / 28 | 34 | 14.6 | 2.07 | 0.009 |
| | native, one task a steal | 21 / 28 | 36 | 14.6 | 2.08 | 0.009 |
| | Tokio | 20 / 582 | 508 | 11.2 | 0.87 | 0.002 |
| stream 3,500 | native | 107 / 164 | 102 | 237 | 29.6 | 1.29 |
| | native, one task a steal | 106 / 158 | 90 | 237 | 29.7 | 1.13 |
| | Tokio | 128 / 163 | 82 | 192 | 19.2 | 0.021 |
| stream 7,000 | native | 104 / 19,473 | 1,770 | 236 | 31.3 | 0.86 |
| | native, one task a steal | 104 / 17,510 | 1,002 | 236 | 31.4 | 0.84 |
| | Tokio | 126 / 18,186 | 380 | 185 | 19.6 | 0.046 |
| subscribe 6,400 | native | 192 / 297 | 85 | 10.7 | 0.47 | 0.022 |
| | native, one task a steal | 176 / 303 | 82 | 11.8 | 0.71 | 0.021 |
| | Tokio | 162 / 265 | 82 | 10.3 | 0.13 | 0.001 |

- Native uses more CPU a request than Tokio on every load, with more context switches and migrations. That these cause the CPU is a correlation; nothing was traced.
- Half stealing against one task changes nothing on the reads or on the streams' CPU. On `subscribe` it has fewer switches and less CPU and a p50 16 us higher.
- Status probes beside fast streams have a higher p99 on native than on Tokio, and higher with half stealing than without at 7,000.
- Not measured: the delay from a socket being ready to its task being polled, and from a wake to a run.

Counts are `perf stat` over a whole run, warm-up included, divided by ten seconds of the offered rate and the probe's 500 a second.
