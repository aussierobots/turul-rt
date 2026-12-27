# The tuned HTTP setting on echo and message loads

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
