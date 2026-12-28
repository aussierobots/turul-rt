#!/usr/bin/env python3
"""`attribute.py FILE.perf...`: each serving process's samples by the kind of code they were in.

A user sample goes to the innermost function, inlined ones included, that is not the standard library's generic code.
A kernel sample goes to what the call into the kernel was for, read from the C library function it was made from, or
from the innermost such function of the program when there is none."""
import collections
import re
import subprocess
import sys

# First match wins, so the narrower kinds come before the runtimes that contain them.
KINDS = [
    ("handler computing", r"turul_http_rpc::(mix|compute)"),
    ("run queues", r"concurrent_queue|crossbeam|turul_rt_executor::\S*(queue|Queue|push|pop|steal|slot|next_task|take_)"
                   r"|tokio::runtime::scheduler::\S*(queue|inject|push|pop|steal|next_task|next_local|Steal|Local)"),
    ("timers and clock", r"async_io::\S*[Tt]imer|turul_rt\w*::\S*(timer|Timer|sleep|Sleep|deadline)"
                         r"|tokio::(runtime::)?time|clock_gettime|Instant::now|Timespec|__vdso"),
    ("socket reads and writes", r"turul_rt_native::net|tokio::net|poll_evented|socket2|std::sys::net|std::net"),
    ("waiting for sockets", r"turul_rt_native::(reactor|driving|readiness)|^<?mio::| mio::|polling::"
                            r"|tokio::runtime::io"),
    ("scheduling and waking", r"turul_rt_executor|turul_rt_native|turul_rt_core|turul_rt_tokio|turul_rt::|async_task"
                              r"|async_executor|tokio::runtime|tokio::task|tokio::sync|async_channel|event_listener"
                              r"|futures_(core|util|lite)|parking|AtomicWaker|atomic_waker|tokio::park"),
    ("JSON and RPC", r"serde|turul_rpc|turul_http_rpc|itoa::|ryu::|zmij|memchr"),
    ("HTTP", r"hyper|httparse|turul_http|turul_sse|\bhttp::|<http::|bytes::|httpdate|http_body"),
]
# What a source path says, where it names a crate. A path that does not is passed over for the enclosing function.
PATHS = [
    ("run queues", r"/(concurrent-queue|crossbeam-[a-z]+)-\d|/tokio-\d[^/]*/src/runtime/scheduler/\S*(queue|inject)"),
    ("timers and clock", r"/tokio-\d[^/]*/src/(runtime/)?time/|/async-io-\d\S*timer"),
    ("socket reads and writes", r"turul-rt-native/src/net\.rs|/tokio-\d[^/]*/src/(net/|io/poll_evented)|/socket2-"),
    ("waiting for sockets", r"turul-rt-native/src/(driving|reactor|readiness)|/(mio|polling)-\d|/tokio-\d[^/]*/src/runtime/io/"),
    ("scheduling and waking", r"turul-rt-(executor|native|core|tokio)/|/turul-rt/src/|/(async-task|async-executor|"
                              r"async-channel|event-listener|futures-[a-z]+|atomic-waker|parking)-\d|"
                              r"/tokio-\d[^/]*/src/(runtime|task|sync|util|park|loom)"),
    ("JSON and RPC", r"/(serde[a-z_]*|itoa|ryu|zmij|memchr|turul-rpc[a-z-]*)-\d"),
    ("HTTP", r"/(hyper|hyper-util|http|httparse|http-body[a-z-]*|httpdate|bytes)-\d|crates/turul-(http|sse)/"),
    ("allocator", r"/malloc\.c|/arena\.c|^\./malloc/"),
    ("copying and comparing", r"mem(move|cpy|cmp|set|chr)[^/]*\.S"),
]
QUEUE_NAMES = re.compile(r"push|pop|steal|queue|slot|next_task|^take_", re.I)
GENERIC = re.compile(r"^<?(core|std|alloc)::")
ALLOC = re.compile(r"^(__libc_)?(malloc|free|realloc|calloc|cfree)\b|^_int_|^malloc_|^unlink_chunk|arena_|tcache")
COPY = re.compile(r"mem(move|cpy|cmp|set|chr)")
SYSCALLS = [
    ("kernel: socket reads and writes", r"send|recv|writev|readv|accept|connect|shutdown|setsockopt|getsockopt|close"),
    ("kernel: waiting for sockets", r"epoll"),
    ("kernel: parking and waking", r"futex|^__lll_|^syscall|sched_yield|^(__libc_|__GI___libc_)?(write|read)\b|eventfd"),
    ("kernel: memory", r"mmap|madvise|munmap|mprotect|brk"),
]
KERNEL = 0xFFFF000000000000


def kind(symbol, source, physical):
    """The kind of one frame, or nothing if it does not say."""
    if ALLOC.search(symbol):
        return "allocator"
    if COPY.search(symbol):
        return "copying and comparing"
    if re.search(r"(^|::)(mix|compute)\b", symbol) and ("rpc/src/lib.rs" in source or "turul_http_rpc" in symbol):
        return "handler computing"
    for name, pattern in PATHS:
        if re.search(pattern, source):
            if "turul-rt-executor/" in source and QUEUE_NAMES.search(symbol.split("<")[0]):
                return "run queues"
            return name
    if "rpc/src/meter.rs" in source:
        return "the benchmark's own metering"
    # An inlined frame's name has no crate in it, and its type arguments would mislead.
    if not physical or GENERIC.match(symbol):
        return None
    for name, pattern in KINDS:
        if re.search(pattern, symbol):
            return name
    return None


def classify(frames):
    """`frames` are `(address, symbol, source, physical)`, innermost first."""
    in_kernel = frames[0][0] >= KERNEL
    user = [f for f in frames if f[0] < KERNEL]
    if in_kernel:
        if user:
            # The C library may make the call through an entry it shares between calls, so the name is a few out.
            for symbol in [f[1] for f in user if f[3]][:3]:
                for name, pattern in SYSCALLS:
                    if "::" not in symbol and re.search(pattern, symbol):
                        return name
            for _, symbol, source, physical in user:
                found = kind(symbol, source, physical)
                if found:
                    return f"kernel: {found}"
        return "kernel: other"
    for _, symbol, source, physical in user:
        found = kind(symbol, source, physical)
        if found:
            return found
    return "other"


def samples(path):
    script = subprocess.Popen(["perf", "script", "-i", path, "--inline", "--full-source-path",
                               "-F", "comm,ip,sym,dso,srcline"], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              text=True)
    frames = []
    for line in script.stdout:
        line = line.rstrip("\n")
        frame = re.match(r"\s+([0-9a-f]{6,}) (.*)$", line)
        if frame:
            symbol, dso = frame[2], re.search(r" \((\S*/\S*|\[[^\]]*\])\)$", frame[2])
            if dso:
                symbol = symbol[:dso.start()]
            frames.append((int(frame[1], 16), symbol, "", dso is not None))
        elif frames and line.startswith("  "):
            address, symbol, _, physical = frames[-1]
            frames[-1] = (address, symbol, line.strip(), physical)
        elif not line.strip():
            if frames:
                yield frames
            frames = []
    if frames:
        yield frames


if __name__ == "__main__":
    for path in sys.argv[1:]:
        counts, unnamed = collections.Counter(), collections.Counter()
        for frames in samples(path):
            found = classify(frames)
            counts[found] += 1
            if found in ("other", "kernel: other"):
                user = [f[1] for f in frames if f[0] < KERNEL and f[3]]
                unnamed[user[0][:120] if user else "?"] += 1
        total = sum(counts.values())
        print(f"== {path}\tsamples={total}")
        for name, count in counts.most_common():
            print(f"{name}\t{100 * count / total:.2f}")
        for symbol, count in unnamed.most_common(8):
            print(f"#unnamed\t{100 * count / total:.2f}\t{symbol}")
