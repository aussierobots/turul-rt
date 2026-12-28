#!/usr/bin/env python3
"""`client.py ADDR CONNECTIONS RATE SECONDS FIRST_PORT OUT`: paced status calls, each stamped on the wall clock. A call
goes to the connection that has been free longest; one that finds none free waits."""
import collections
import selectors
import socket
import sys
import time

addr, connections, rate, seconds, first, out = sys.argv[1:]
host, port = addr.rsplit(":", 1)
connections, rate, seconds, first = int(connections), float(rate), float(seconds), int(first)
body = b'{"jsonrpc":"2.0","id":1,"method":"status","params":{}}'
request = (b"POST /rpc HTTP/1.1\r\nhost: probe\r\ncontent-type: application/json\r\ncontent-length: %d\r\n\r\n%s"
           % (len(body), body))
choose = selectors.DefaultSelector()
free = collections.deque()
for n in range(connections):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", first + n))
    s.connect((host, int(port)))
    s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    s.setblocking(False)
    state = {"sock": s, "port": first + n, "got": b"", "sent": 0, "due": 0}
    choose.register(s, selectors.EVENT_READ, state)
    free.append(state)
rows, waiting = [], collections.deque()
start, gap, issued = time.monotonic(), 1 / rate, 0
while True:
    now = time.monotonic()
    while now >= start + issued * gap and issued * gap < seconds:
        waiting.append(time.time_ns() - int((now - start - issued * gap) * 1e9))
        issued += 1
    while waiting and free:
        state = free.popleft()
        state["due"], state["got"], state["sent"] = waiting.popleft(), b"", time.time_ns()
        state["sock"].send(request)
    if issued * gap >= seconds and len(free) == connections:
        break
    if now - start > seconds + 5:
        break
    until = start + issued * gap - time.monotonic() if issued * gap < seconds else 0.01
    for key, _ in choose.select(max(0.0, until)):
        state = key.data
        data = state["sock"].recv(65536)
        at = time.time_ns()
        if not data:
            sys.exit("closed")
        state["got"] += data
        head, mark, rest = state["got"].partition(b"\r\n\r\n")
        if mark:
            length = int(head.lower().split(b"content-length:")[1].split(b"\r\n")[0])
            if len(rest) >= length:
                rows.append(f'{state["port"]} {state["due"]} {state["sent"]} {at}\n')
                free.append(state)
with open(out, "w", encoding="ascii") as f:
    f.writelines(rows)
