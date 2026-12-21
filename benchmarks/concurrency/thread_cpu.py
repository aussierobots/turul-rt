#!/usr/bin/env python3
"""CPU time of each thread of a process over an interval, from the kernel's counters (macOS `proc_pidinfo`).

Usage: thread_cpu.py PID SECONDS

Reads every thread's user and system time, waits SECONDS, reads them again and prints one line for each thread:
`name`, user milliseconds, system milliseconds over the interval. A thread without a name prints as `-`. Threads that
ended or began inside the interval are listed with the time they had at the end (or the start). `sample` records stacks at
a rate that is not constant and misses short bursts of running, so it cannot price the threads of a server that is busy
for tens of microseconds at a time; the counters can.
"""
import ctypes
import ctypes.util
import sys
import time

PROC_PIDLISTTHREADS = 6
PROC_PIDTHREADINFO = 5


class ThreadInfo(ctypes.Structure):
    _fields_ = [
        ("user_ns", ctypes.c_uint64), ("system_ns", ctypes.c_uint64),
        ("cpu_usage", ctypes.c_int32), ("policy", ctypes.c_int32), ("run_state", ctypes.c_int32), ("flags", ctypes.c_int32),
        ("sleep_time", ctypes.c_int32), ("current_priority", ctypes.c_int32), ("priority", ctypes.c_int32),
        ("max_priority", ctypes.c_int32), ("name", ctypes.c_char * 64),
    ]


def snapshot(pid):
    lib = ctypes.CDLL(ctypes.util.find_library("proc"), use_errno=True)
    lib.proc_pidinfo.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_void_p, ctypes.c_int]
    lib.proc_pidinfo.restype = ctypes.c_int
    ids = (ctypes.c_uint64 * 4096)()
    used = lib.proc_pidinfo(pid, PROC_PIDLISTTHREADS, 0, ctypes.byref(ids), ctypes.sizeof(ids))
    if used <= 0:
        sys.exit(f"cannot list the threads of {pid}: errno {ctypes.get_errno()}")
    threads = {}
    for tid in ids[: used // 8]:
        info = ThreadInfo()
        if lib.proc_pidinfo(pid, PROC_PIDTHREADINFO, tid, ctypes.byref(info), ctypes.sizeof(info)) == ctypes.sizeof(info):
            threads[tid] = (info.name.decode(errors="replace") or "-", info.user_ns, info.system_ns)
    return threads


def main():
    pid, seconds = int(sys.argv[1]), float(sys.argv[2])
    before = snapshot(pid)
    time.sleep(seconds)
    after = snapshot(pid)
    for tid, (name, user, system) in sorted(after.items()):
        _, user0, system0 = before.get(tid, (name, 0, 0))
        print(f"{name}\t{(user - user0) / 1e6:.1f}\t{(system - system0) / 1e6:.1f}")


if __name__ == "__main__":
    main()
