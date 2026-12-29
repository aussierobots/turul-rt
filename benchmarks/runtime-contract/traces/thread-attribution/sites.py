#!/usr/bin/env python3
"""`sites.py BIN_DIR SCRATCH_DIR OUT.tsv`: the user-space stack at each context switch of the server's worker threads.

BIN_DIR is as for `attribute.py`, built with line tables. Three seconds into a run, `perf record` takes every context
switch of the server for one second, with its stack. Each switch of a worker thread is put under the first of the
kinds below that its stack shows."""
import collections
import os
import pathlib
import re
import subprocess
import sys
import time

BIN, SCRATCH, OUT = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
SERVER, LOAD = "0-3", "6-11,18-23"
SHAPES = (("stream", 3500), ("get", 145000))
WORKERS = ("turul-rt-native", "tokio-rt-worker")
# Tried in order against the frames, innermost first.
KINDS = (
    ("reactor wait", r"epoll_wait|epoll_pwait|mio::poll::Poll::poll|Selector::select"),
    ("executor park", r"(turul_rt_(native|executor)|tokio::runtime).*(park|Parker|sleep)"),
    ("allocator", r"\b(malloc|free|realloc|calloc|_int_malloc|_int_free|__libc_free|__libc_malloc|sysmalloc|"
                  r"unlink_chunk|malloc_consolidate|madvise|mmap|munmap|mprotect|brk|mremap)\b"),
    ("lock", r"lock_contended|__lll_lock|futex::Mutex|raw_mutex|lock_slow|RwLock.*contended|rwlock.*contended"),
    ("other futex wait", r"futex"),
)


def records_of(text):
    """Each sample's lines: a line that does not begin with a space starts the next."""
    records = []
    for line in text.splitlines():
        if line[:1] not in ("", " ", "\t"):
            records.append([line])
        elif records and line.strip():
            records[-1].append(line)
    return records


def frames_of(record):
    """The named user-space frames, innermost first."""
    lines = (line.split(None, 1) for line in record[1:] if " ABI:" not in line)
    return [parts[1].strip() for parts in lines if len(parts) == 2 and "[unknown]" not in parts[1]]


def futex_of(record):
    """What a wait in the C library's `syscall` is for, from the value the thread expected to find there. The standard
    library parks a thread on -1 and waits for a contended mutex on 2; its condition variable waits on a count."""
    registers = dict(re.findall(r"\b(SI|DX):(0x[0-9a-f]+)", " ".join(line for line in record if " ABI:" in line)))
    if int(registers.get("SI", "0x0"), 16) & 0x7f not in (0, 9):
        return "syscall: not a futex wait"
    value = int(registers.get("DX", "0x0"), 16) & 0xffffffff
    return {0xffffffff: "thread park (futex)", 2: "contended std mutex (futex)"}.get(value, "other futex wait")


def kind(frames):
    for name, pattern in KINDS:
        for at, frame in enumerate(frames):
            if re.search(pattern, frame):
                if name in ("lock", "allocator", "other futex wait"):
                    # Whose: the first caller that is neither the standard library nor the C library.
                    for caller in frames[at:]:
                        if re.search(r"turul|a2a|hyper|tokio|mio|async_io|h2|serde|bytes", caller) and not \
                                re.search(r"^(std|core|alloc)::|lock_contended|futex", caller):
                            return f"{name}: {caller.split(' (')[0][:110]}"
                return name
    first = frames[0].split(" (")[0] if frames else "no user stack"
    return f"elsewhere: {first[:110]}"


with open(OUT, "w", encoding="utf-8") as out:
    out.write("shape\tarm\tkind\tswitches\tshare\n")
    for shape, rate in SHAPES:
        for arm in ("native", "tokio"):
            env = {k: v for k, v in os.environ.items() if not k.startswith("TURUL_")}
            server = subprocess.Popen(["taskset", "-c", SERVER, str(BIN / arm)], stdout=subprocess.PIPE, text=True,
                                      env=env)
            for line in server.stdout:
                if line.startswith("listening "):
                    break
            load = subprocess.Popen(["taskset", "-c", LOAD, str(BIN / "a2a-load"), line.split()[1], shape, str(rate),
                                     str(server.pid)], stdout=subprocess.DEVNULL)
            try:
                time.sleep(3)
                data = str(SCRATCH / f"{shape}-{arm}.data")
                subprocess.run(["perf", "record", "-q", "-e", "context-switches", "-c", "1", "--call-graph", "dwarf,8192",
                                "--user-regs=ax,bx,cx,dx,si,di,bp,sp,ip,flags,cs,ss,r8,r9,r10,r11,r12,r13,r14,r15",
                                "-m", "64", "-o", data, "-p", str(server.pid), "--", "sleep", "1"], check=True)
                load.wait()
            finally:
                load.kill()
                load.wait()
                server.kill()
                server.wait()
            text = subprocess.run(["perf", "script", "-i", data, "-F", "comm,tid,ip,sym,uregs"], check=True,
                                  capture_output=True, text=True).stdout
            found = collections.Counter()
            for record in records_of(text):
                if record[0].startswith(WORKERS):
                    frames = frames_of(record)
                    waits = frames and frames[0].split(" (")[0] == "syscall"
                    found[futex_of(record) if waits else kind(frames)] += 1
            total = sum(found.values())
            for name, count in found.most_common():
                out.write(f"{shape}\t{arm}\t{name}\t{count}\t{count / total:.4f}\n")
            out.flush()
            os.remove(data)
            print(shape, arm, total, flush=True)
