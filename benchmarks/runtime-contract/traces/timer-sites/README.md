# Which code makes the server's timers

Counting only, not a performance measurement. 2026-12-30, on a Mac, `turul-rt` `07fb648` and `turul-http` `d485939`, scratch copies of both side by side.

```bash
python3 -I patch.py SCRATCH/turul-rt
cd SCRATCH/turul-http && CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --release -p turul-http-rpc --features counters
count.sh BINARY OUT /rpc/stream BODY 1000 200    # and /rpc with the same message as `echo`
```

`BODY` is the message `ceiling.py` sends, with method `stream`. Rows are in [`sites.tsv`](sites.tsv).

- A streamed call registers one timer for each of its events, all at the response body's heartbeat sleep, which is dropped at the next event without firing and made again. `turul-sse` gives every event stream a heartbeat (15 s).
- The connection's timeouts register once for a connection, not for a request. No send timeout registered: none had to wait.
- `/rpc/stream` does not wait between frames. The 2 ms wait in that server is `/rpc/ticks` only.
- A registration is the first poll of a runtime sleep. It is not a count of thread wake-ups, which were not measured here.
