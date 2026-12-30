"""burst.py SERVER: connections that arrive all at once, alone and beside 500 held streams, on both backends."""
import collections, os, re, selectors, socket, subprocess, sys, time

BODY = b'{"jsonrpc":"2.0","id":1,"method":"echo","params":{"a":1}}'


def burst(addr, count):
    """Opens `count` connections without waiting between them, sends one request on each and reads its status line."""
    host, port = addr.rsplit(":", 1)
    request = (b"POST /rpc HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\n"
               b"content-length: %d\r\n\r\n%s" % (len(BODY), BODY))
    outcomes, waiting = collections.Counter(), selectors.DefaultSelector()
    began, sockets = time.monotonic(), []
    for _ in range(count):
        sock = socket.socket()
        sock.setblocking(False)
        sock.connect_ex((host, int(port)))
        sockets.append(sock)
        waiting.register(sock, selectors.EVENT_WRITE, b"")
    while waiting.get_map() and time.monotonic() - began < 10:
        for key, events in waiting.select(1):
            sock = key.fileobj
            try:
                if events & selectors.EVENT_WRITE:
                    if error := sock.getsockopt(socket.SOL_SOCKET, socket.SO_ERROR):
                        raise OSError(error, "connect")
                    sock.sendall(request)
                    waiting.modify(sock, selectors.EVENT_READ, b"")
                    continue
                got = key.data + sock.recv(4096)
                if not got or b"\r\n" in got:
                    outcomes["ok" if got.startswith(b"HTTP/1.1 200") else f"answered {got[:20]!r}"] += 1
                    waiting.unregister(sock)
                else:
                    waiting.modify(sock, selectors.EVENT_READ, got)
            except OSError as error:
                outcomes[type(error).__name__] += 1
                waiting.unregister(sock)
    if left := len(waiting.get_map()):
        outcomes["no answer in 10 s"] = left
    for sock in sockets:
        sock.close()
    return dict(outcomes), round(time.monotonic() - began, 2)


for backend in ("native", "tokio"):
    server = subprocess.Popen([sys.argv[1], "serve", "4"], stdout=subprocess.PIPE, text=True,
                              env={**os.environ, "TURUL_BACKEND": backend})
    try:
        while not (found := re.search(r"127\.0\.0\.1:\d+", line := server.stdout.readline())):
            if not line:
                raise SystemExit(f"{backend}: the server gave no address")
            if line.startswith("settings"):
                print(backend, " ".join(line.split()[:12]), flush=True)
        addr = found.group()
        for count in (1000, 1000, 1000):
            print(backend, "alone", count, *burst(addr, count), flush=True)
        live = subprocess.Popen([sys.argv[1], "live", addr, "12", "500", "1"], stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, text=True)
        time.sleep(4)
        for count in (500, 500, 500):
            print(backend, "beside 500 streams", count, *burst(addr, count), flush=True)
        said = live.communicate(timeout=60)[0].strip().splitlines()
        print(backend, "streams:", live.returncode, " | ".join(said[-3:])[:400])
    finally:
        server.kill()
        server.wait()
