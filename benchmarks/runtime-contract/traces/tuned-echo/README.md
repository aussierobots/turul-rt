# The tuned HTTP setting on echo and message loads

> **Stream and progress figures from the agent loads are withdrawn** (2026-12-28). The `stream` load (`a2a`,
> `a2a-live`, `combined`) and the `progress` load (`mcp-long`, `combined`) called a method that does not stream, and
> measured a one-event error reply counted as a success. Held events (`live`, `ticks`) and the runtime's own harness are
> not affected. **Everything else from these loads is provisional**, advantages included, until confirmed on corrected
> ones: arms were given the same requests, but of a load without that streaming work
> ([detail](../../../../docs/plans/performance-investigation.md)).

2026-12-27. The Linux machine, turul-rt `1ea2946`. Echo at fixed rates with the server on four CPUs under a mask and the
load on the other die ([`run.sh`](run.sh), [`echo.tsv`](echo.tsv), eight runs), messages between tasks on one die
([`messages.tsv`](messages.tsv), seven processes a cell), and echo with each part of the setting alone
([`ablate.sh`](ablate.sh), [`ablate.tsv`](ablate.tsv), six runs). [`report.py`](report.py) writes
[`report.txt`](report.txt) from the first two.

The setting is the one the HTTP fairness runs used: `worker-local-slots`, `tasks:7`, 32 busy events.

- **Echo CPU a request is 1.28 to 1.30 times the native default's** and 1.31 to 1.32 times Tokio's; the default is 1.02
  times Tokio's. p99 is level (17 to 19 µs).
- **The cost is `worker-local-slots`.** Alone it takes 1.30 to 1.34 times the default's CPU and nearly doubles context
  switches; `tasks:7` and the busy-event cap, alone or together, cost 0 to 3%.
- **Messages:** the setting is up to 1.5 times slower than the default, and faster only for one pair on `slot` channels
  with 4 and 12 workers (0.79 and 0.90).

So the setting is not a candidate for the default as it stands.

## Short turns and the event cap without the scheduler change

The default scheduler with `tasks:7` and 32 busy events: echo CPU 0.995 to 1.025 times the default's
(`turn-cap` in [`ablate.tsv`](ablate.tsv)); messages 0.95 to 1.12 times in eleven of twelve cells and 1.28 in one
([`msg2.sh`](msg2.sh), [`messages2.tsv`](messages2.tsv)).

On the HTTP loads, eight rounds ([`run-http.sh`](run-http.sh), run from the fairness runs' [`setup.sh`](../fairness/setup.sh)
at turul-rt `bee4a18`, turul-http `8119498`; [`http.tsv`](http.tsv), scored by [`http_report.py`](http_report.py)), measures passing, failing and inconclusive over
`mcp-long-60k`, `a2a-live-100k` and `combined-100k`:

| Native | Against default Tokio | Against Tokio with four computing workers |
|---|---:|---:|
| Default | 30/9/8 | 31/12/4 |
| Default with `tasks:7` and 32 busy events | 37/3/7 | 31/8/8 |
| `worker-local-slots` with both | 40/2/5 | 40/1/6 |

- The two changes keep nearly all of the gain over default Tokio. All three of the candidate's failures against default Tokio are on `a2a-live`.
- They lose the lead over Tokio's computing pool on `mcp-long`: control p99 1.53 times Tokio's. Against today's native
  default, `mcp-long` control and call p99 are 1.41 and 1.42 times, still 0.22 and 0.24 times default Tokio's.
- `combined-100k` stream p99 is 1.14 times today's default.

So the two changes are a candidate for the default, and `worker-local-slots` with them stays the setting for MCP and
mixed loads.
