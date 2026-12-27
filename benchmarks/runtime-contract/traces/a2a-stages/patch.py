#!/usr/bin/env python3
"""`patch.py TURUL_HTTP`: adds the stage probe to a scratch copy of the RPC harness.

Stamps are taken only for connections whose requests carry an `x-probe` header, and only with `TURUL_PROBE_OUT` set."""
import sys
root = sys.argv[1] + "/benchmarks/rpc/src"

def edit(name, old, new):
    path = f"{root}/{name}"
    text = open(path).read()
    assert text.count(old) == 1, (name, old[:60], text.count(old))
    open(path, "w").write(text.replace(old, new))

edit("meter.rs", "    home: Home,\n}\n", "    home: Home,\n    probe: Option<Box<probe::Conn>>,\n}\n")
edit("meter.rs", "                home: Home::default(),\n", "                home: Home::default(),\n                probe: None,\n")
edit("meter.rs", """        let read = Pin::new(&mut self.inner).poll_read(cx, buf);
        self.count""", """        let read = probe::read(&mut self, cx, buf);
        self.count""")
edit("meter.rs", """        let wrote = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.count""", """        let wrote = Pin::new(&mut self.inner).poll_write(cx, buf);
        probe::wrote(&mut self, &wrote);
        self.count""")
open(f"{root}/meter.rs", "a").write('''
pub mod probe {
    use super::*;
    use std::sync::{Mutex, OnceLock};
    use std::task::{Wake, Waker};

    pub static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

    pub fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("TURUL_PROBE_OUT").is_some())
    }

    pub fn cpu() -> u64 {
        nanos(ClockId::ThreadCPUTime)
    }

    pub fn thread() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        thread_local!(static ID: u64 = NEXT.fetch_add(1, Ordering::Relaxed));
        ID.with(|id| *id)
    }

    pub fn push(line: String) {
        SEEN.lock().unwrap().push(line);
    }

    pub fn dump() {
        if let Some(path) = std::env::var_os("TURUL_PROBE_OUT") {
            let _ = std::fs::write(path, SEEN.lock().unwrap().join("\\n") + "\\n");
        }
    }

    struct Stamp {
        woke: AtomicU64,
        inner: Waker,
    }

    impl Wake for Stamp {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            let _ = self.woke.compare_exchange(0, monotonic_ns(), Ordering::SeqCst, Ordering::SeqCst);
            self.inner.wake_by_ref();
        }
    }

    #[derive(Default)]
    pub struct Conn {
        waiting: Option<Arc<Stamp>>,
        request: Option<String>,
        write_waited: bool,
    }

    pub fn read<T: AsyncRead + Unpin>(
        counted: &mut Counted<T>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let stamp = counted
            .probe
            .is_some()
            .then(|| Arc::new(Stamp { woke: AtomicU64::new(0), inner: cx.waker().clone() }));
        let read = match &stamp {
            Some(stamp) => {
                let waker = Waker::from(Arc::clone(stamp));
                Pin::new(&mut counted.inner).poll_read(&mut Context::from_waker(&waker), buf)
            }
            None => Pin::new(&mut counted.inner).poll_read(cx, buf),
        };
        match &read {
            Poll::Ready(Ok(bytes)) if on() && *bytes > 29 && buf[20..29] == *b"x-probe: " => {
                let (at, cpu) = (monotonic_ns(), cpu());
                let id: u64 = buf[29..*bytes]
                    .iter()
                    .take_while(|byte| byte.is_ascii_digit())
                    .fold(0, |id, byte| id * 10 + u64::from(byte - b'0'));
                let conn = counted.probe.get_or_insert_default();
                let woke = conn
                    .waiting
                    .take()
                    .map_or(0, |stamp| stamp.woke.load(Ordering::SeqCst));
                conn.request = Some(format!("r {id} {woke} {at} {cpu} {}", thread()));
                conn.write_waited = false;
            }
            Poll::Pending => {
                if let Some(conn) = counted.probe.as_mut() {
                    conn.waiting = stamp;
                }
            }
            Poll::Ready(_) => {}
        }
        read
    }

    pub fn wrote<T>(counted: &mut Counted<T>, outcome: &Poll<io::Result<usize>>) {
        let Some(conn) = counted.probe.as_mut() else {
            return;
        };
        match outcome {
            Poll::Ready(Ok(bytes)) if *bytes > 0 => {
                if let Some(request) = conn.request.take() {
                    push(format!(
                        "{request} {} {} {} {}",
                        monotonic_ns(),
                        cpu(),
                        thread(),
                        u8::from(conn.write_waited)
                    ));
                }
            }
            Poll::Pending => conn.write_waited = true,
            Poll::Ready(_) => {}
        }
    }
}
''')

edit("lib.rs", """async fn handle(
    service: Arc<Service>,
    request: Request<Body>,
    cx: RequestContext,
) -> Response<Body> {""", """async fn handle(
    service: Arc<Service>,
    request: Request<Body>,
    cx: RequestContext,
) -> Response<Body> {
    let id = meter::probe::on()
        .then(|| request.headers().get("x-probe")?.to_str().ok()?.parse::<u64>().ok())
        .flatten();
    let entered = id.map(|id| (id, monotonic_ns(), meter::probe::thread()));
    let response = handled(service, request, cx).await;
    if let Some((id, at, thread)) = entered {
        meter::probe::push(format!(
            "h {id} {at} {} {thread} {}",
            monotonic_ns(),
            meter::probe::thread()
        ));
    }
    response
}

async fn handled(
    service: Arc<Service>,
    request: Request<Body>,
    cx: RequestContext,
) -> Response<Body> {""")
text = open(f"{root}/lib.rs").read()
import re
found = re.search(r"^(pub )?mod meter;", text, re.M)
assert found
if not found.group(1):
    open(f"{root}/lib.rs", "w").write(text.replace("\nmod meter;", "\npub mod meter;", 1))

edit("main.rs", """        Some((mode, rest)) if mode == "serve" => serve(
            rest.first().map_or(Ok(4), |workers| workers.parse())?,
            rest.get(1).map(|bytes| bytes.parse()).transpose()?,
        ),""", """        Some((mode, rest)) if mode == "serve" => {
            let served = serve(
                rest.first().map_or(Ok(4), |workers| workers.parse())?,
                rest.get(1).map(|bytes| bytes.parse()).transpose()?,
            );
            turul_http_rpc::meter::probe::dump();
            served
        }
        Some((mode, rest)) if mode == "probe" => sample(rest),""")
edit("main.rs", "fn main() -> Result<(), Failed> {", '''/// `probe ADDR SECONDS RATE CONNECTIONS OUT`: poll requests at a low rate on connections of their own, each
/// marked for the server's stamps, with the time each was sent and answered.
fn sample(args: &[String]) -> Result<(), Failed> {
    use std::io::{Read, Write};
    use turul_http_rpc::meter::monotonic_ns;
    let [addr, seconds, rate, connections, out] = args else {
        return Err(USAGE.into());
    };
    let (seconds, rate): (f64, f64) = (seconds.parse()?, rate.parse()?);
    let connections: u64 = connections.parse()?;
    let start = monotonic_ns();
    let end = start + (seconds * 1e9) as u64;
    let period = (connections as f64 / rate * 1e9) as u64;
    let threads: Vec<_> = (0..connections)
        .map(|index| {
            let addr = addr.clone();
            std::thread::spawn(move || -> std::io::Result<String> {
                let body = r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"id":"task-0001","historyLength":0}}"#;
                let mut stream = std::net::TcpStream::connect(addr)?;
                stream.set_nodelay(true)?;
                let (mut due, mut count) = (start + period * index / connections, 0);
                let (mut lines, mut answer, mut chunk) = (String::new(), Vec::new(), [0u8; 4096]);
                while due < end {
                    let now = monotonic_ns();
                    if now < due {
                        std::thread::sleep(std::time::Duration::from_nanos(due - now));
                    }
                    due += period;
                    count += 1;
                    let id = (index + 1) * 1_000_000 + count;
                    let request = format!(
                        "POST /rpc HTTP/1.1\\r\\nx-probe: {id}\\r\\nhost: probe\\r\\ncontent-type: application/json\\r\\ncontent-length: {}\\r\\n\\r\\n{body}",
                        body.len()
                    );
                    let sent = monotonic_ns();
                    stream.write_all(request.as_bytes())?;
                    answer.clear();
                    loop {
                        let read = stream.read(&mut chunk)?;
                        if read == 0 {
                            return Err(std::io::ErrorKind::UnexpectedEof.into());
                        }
                        answer.extend_from_slice(&chunk[..read]);
                        let text = String::from_utf8_lossy(&answer);
                        let Some(head) = text.find("\\r\\n\\r\\n") else {
                            continue;
                        };
                        let length: usize = text[..head]
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length: "))
                            .and_then(|length| length.parse().ok())
                            .ok_or(std::io::ErrorKind::InvalidData)?;
                        if answer.len() >= head + 4 + length {
                            break;
                        }
                    }
                    lines.push_str(&format!("c {id} {sent} {}\\n", monotonic_ns()));
                }
                Ok(lines)
            })
        })
        .collect();
    let mut all = String::new();
    for thread in threads {
        all.push_str(&thread.join().map_err(|_| "a probe thread panicked")??);
    }
    std::fs::write(out, all)?;
    Ok(())
}

fn main() -> Result<(), Failed> {''')
print("patched")
