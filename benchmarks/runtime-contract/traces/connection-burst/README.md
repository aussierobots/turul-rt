# Connections that arrive at once, on Linux

A check for lost requests, not a timing: the machine was not quiet, so no time here is a result. It asks what the
macOS investigation (`turul-http` `docs/plans/connection-burst-investigation.md`) left unchecked on Linux.

2026-12-31, the measuring machine (x86_64, 24 processors, `somaxconn` 4096), turul-rt `dbe1494`, `turul-http`
`9801f94`, the `turul-http-rpc` server with four workers, no task classes. [`burst.py`](burst.py) opens the
connections without waiting between them, sends one request on each and reads the status line;
[`burst.log`](burst.log) is its output.

| Case, three times each | native | Tokio |
| --- | --- | --- |
| 1,000 connections at once | all 3,000 answered | all 3,000 answered |
| 500 more while 500 event streams are held | all 1,500 answered | all 1,500 answered |
| The held streams (11,000 events) | 0 failures, none outstanding | 0 failures, none outstanding |

Run: `python3 -I burst.py PATH/TO/turul-http-rpc`, with `ulimit -n` above 2,000.
