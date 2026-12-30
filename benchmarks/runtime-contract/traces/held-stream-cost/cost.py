"""cost.py SERVER: processor time and memory of a server holding 1,000 event streams, native and Tokio in turn."""
import glob, os, re, statistics, subprocess, sys, time

STREAMS, ROUNDS, SECONDS = 1000, 5, 8


def processor_ns(pid):
    """Time on a processor, summed over the server's threads."""
    total = 0
    for path in glob.glob(f"/proc/{pid}/task/*/schedstat"):
        with open(path) as stat:
            total += int(stat.read().split()[0])
    return total


def waits(pid):
    """Times the server's threads went to sleep: each is followed by a wake-up."""
    total = 0
    for path in glob.glob(f"/proc/{pid}/task/*/status"):
        with open(path) as status:
            total += int(re.search(r"^voluntary_ctxt_switches:\s+(\d+)", status.read(), re.M).group(1))
    return total


def by_thread(pid):
    """Each thread's name, times it went to sleep and time on a processor."""
    found = {}
    for task in glob.glob(f"/proc/{pid}/task/*"):
        with open(f"{task}/status") as status:
            said = status.read()
        with open(f"{task}/schedstat") as stat:
            ran = int(stat.read().split()[0])
        name = re.search(r"^Name:\s+(.+)$", said, re.M).group(1)
        found[task] = (name, int(re.search(r"^voluntary_ctxt_switches:\s+(\d+)", said, re.M).group(1)), ran)
    return found


def resident_kib(pid):
    with open(f"/proc/{pid}/status") as status:
        return int(re.search(r"VmRSS:\s+(\d+)", status.read()).group(1))


def run(server_path, backend):
    server = subprocess.Popen([server_path, "serve", "4"], stdout=subprocess.PIPE, text=True,
                              env={**os.environ, "TURUL_BACKEND": backend})
    try:
        said = ""
        while not (found := re.search(r"127\.0\.0\.1:\d+", line := server.stdout.readline())):
            if not line:
                raise SystemExit(f"{backend}: the server gave no address")
            said += line
        if f"backend={backend} " not in said:
            raise SystemExit(f"{backend}: the server did not say it runs on it: {said[:300]}")
        time.sleep(0.5)
        empty = resident_kib(server.pid)
        live = subprocess.Popen([server_path, "live", found.group(), str(SECONDS + 4), str(STREAMS), "1"],
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        time.sleep(3)
        threads = by_thread(server.pid)
        before, slept, began = processor_ns(server.pid), waits(server.pid), time.monotonic()
        time.sleep(SECONDS)
        seconds = time.monotonic() - began
        cores = (processor_ns(server.pid) - before) / 1e9 / seconds
        wakes = (waits(server.pid) - slept) / seconds
        held = resident_kib(server.pid)
        if os.environ.get("BY_THREAD"):
            for task, (name, slept_then, ran_then) in sorted(by_thread(server.pid).items()):
                if task in threads:
                    print(f"# {backend} thread {name}: {(slept_then - threads[task][1]) / seconds:.0f} wake-ups a second, "
                          f"{(ran_then - threads[task][2]) / 1e9 / seconds:.4f} cores")
        report = live.communicate(timeout=60)[0]
        fields = dict(re.findall(r"(\w+)=(\d+)", report))
        if live.returncode or fields.get("failures") != "0":
            raise SystemExit(f"{backend}: the streams failed: {report[-500:]}")
        return cores, empty, held, int(fields["events"]), int(fields["per_s"]), wakes
    finally:
        server.kill()
        server.wait()


if os.environ.get("BY_THREAD"):
    for backend in ("native", "tokio"):
        run(sys.argv[1], backend)
    raise SystemExit
rows = {"native": [], "tokio": []}
print("backend\tround\tcores\trss_empty_kib\trss_held_kib\tevents\tevents_per_s\twakes_per_s")
for turn in range(ROUNDS):
    for backend in ("native", "tokio") if turn % 2 == 0 else ("tokio", "native"):
        row = run(sys.argv[1], backend)
        rows[backend].append(row)
        print(f"{backend}\t{turn + 1}\t{row[0]:.4f}\t{row[1]}\t{row[2]}\t{row[3]}\t{row[4]}\t{row[5]:.0f}", flush=True)
for backend, found in rows.items():
    print(f"# median {backend}: cores {statistics.median(r[0] for r in found):.4f}, "
          f"KiB a stream {statistics.median((r[2] - r[1]) / STREAMS for r in found):.1f}, "
          f"wake-ups a second {statistics.median(r[5] for r in found):.0f}")
ratios = [n[0] / t[0] for n, t in zip(rows["native"], rows["tokio"])]
print(f"# native / tokio processor time, per round: median {statistics.median(ratios):.3f}, "
      f"range {min(ratios):.3f} to {max(ratios):.3f}")
