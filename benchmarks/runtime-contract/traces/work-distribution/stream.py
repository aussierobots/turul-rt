#!/usr/bin/env python3
"""`stream.py ROUNDS BENCHMARKS_DIR BIN_DIR OUT.tsv`: the MCP server's streamed tool call (turul-mcp-framework's
`benchmarks/run.py` and `bench-server`) at two fixed rates, the five arms of `arms.json` paired by round."""
import csv
import os
import sys

sys.path.insert(0, sys.argv[2])
import run  # noqa: E402

ARMS = {
    "native": ("native", {}),
    "steal-half": ("native", {"TURUL_RT_NATIVE_STEAL": "half"}),
    "owned-lending": ("native", {"TURUL_RT_NATIVE_CANDIDATE": "owned-lending"}),
    "tokio-default": ("tokio", {}),
    "tokio-e7": ("tokio", {"TURUL_RT_TOKIO_EVENT_INTERVAL": "7"}),
}


def main(rounds, bins, out):
    with open(out, "w", newline="") as file:
        rows = csv.writer(file, delimiter="\t", lineterminator="\n")
        rows.writerow(["rate", "server", "run", "achieved_per_s", "p50_us", "p99_us", "cpu_us_per_op"])
        for r in range(1, rounds + 1):
            for rate in (18600, 27800):
                names = list(ARMS) if r % 2 else list(ARMS)[::-1]
                k = (r - 1) // 2 % len(names)
                for name in names[k:] + names[:k]:
                    backend, settings = ARMS[name]
                    for key in [k for k in os.environ if k.startswith("TURUL_RT_")]:
                        del os.environ[key]
                    os.environ.update(settings, BENCH_BACKEND=backend)
                    request, tool, _ = run.OPERATIONS["tools-call-stream"]
                    with run.server(bins) as (url, pid):
                        run.checked(url, "tools-call-stream")
                        run.oha(url, request, tool, run.CONNECTIONS, rate, 4).communicate()
                        before = run.cpu_us(pid)
                        row = run.finish(run.oha(url, request, tool, run.CONNECTIONS, rate, 8), rate, 8, name)
                        used = run.cpu_us(pid) - before
                        run.checked(url, "tools-call-stream")
                    rows.writerow([rate, name, r, round(row["achieved_per_s"]), round(row["p50_us"]),
                                   round(row["p99_us"]), round(used / row["count"], 2)])
                    file.flush()


if __name__ == "__main__":
    import pathlib

    main(int(sys.argv[1]), pathlib.Path(sys.argv[3]), sys.argv[4])
