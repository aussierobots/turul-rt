//! The native backend's sockets, on the candidate that `TURUL_RT_NATIVE_CANDIDATE` names.

use std::future::poll_fn;
use std::io::{Read as _, Write as _};
use std::pin::Pin;
use std::time::{Duration, Instant};

use futures_io::{AsyncRead, AsyncWrite};
use turul_rt_native::Runtime;
use turul_rt_native::net::{TcpListener, TcpStream};

#[path = "shared/sockets.rs"]
mod sockets;

/// A task that computes for long after its socket woke it holds up no other socket. Tokio's runtime does not hold to
/// this, so it is not asked of every backend.
#[test]
#[allow(clippy::disallowed_methods)]
fn a_task_that_runs_long_does_not_delay_the_sockets_of_others() {
    const HELD: Duration = Duration::from_secs(1);
    // A scheduler whose tasks stay with their owner has no other worker to run a connection of the one that computes.
    if std::env::var("TURUL_RT_NATIVE_CANDIDATE").is_ok_and(|name| name.starts_with("owned")) {
        return;
    }
    // Nor has a socket whose reactor only that worker serves.
    if std::env::var("TURUL_RT_NATIVE_DRIVER").is_ok_and(|name| name == "mio-per-worker") {
        return;
    }
    let runtime = Runtime::multi_thread(4).unwrap();
    let handle = runtime.handle();
    let (told, port) = std::sync::mpsc::channel();
    let serving = handle.clone();
    handle.spawn(async move {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())
            .await
            .expect("binds");
        told.send(listener.local_addr().expect("has an address").port())
            .expect("the test waits");
        loop {
            let (mut stream, _) = listener.accept().await.expect("accepts");
            serving.spawn(async move {
                let mut byte = [0; 1];
                while poll_fn(|cx| Pin::new(&mut stream).poll_read(cx, &mut byte))
                    .await
                    .is_ok_and(|read| read == 1)
                {
                    poll_fn(|cx| Pin::new(&mut stream).poll_write(cx, &byte))
                        .await
                        .expect("writes");
                    if byte == *b"h" {
                        let began = Instant::now();
                        while began.elapsed() < HELD {
                            std::hint::spin_loop();
                        }
                    }
                }
            });
        }
    });
    let port = port.recv().expect("listening");
    let connect = || std::net::TcpStream::connect(("127.0.0.1", port)).expect("connects");
    let (mut holding, mut other) = (connect(), connect());
    let ask = |stream: &mut std::net::TcpStream, byte: u8| {
        let mut answer = [0; 1];
        stream.write_all(&[byte]).expect("writes");
        stream.read_exact(&mut answer).expect("reads");
    };
    ask(&mut other, b'a');
    std::thread::sleep(Duration::from_millis(50));
    ask(&mut holding, b'h');
    std::thread::sleep(Duration::from_millis(50));
    let began = Instant::now();
    ask(&mut other, b'b');
    let waited = began.elapsed();
    assert!(waited < HELD / 4, "another socket waited {waited:?}");
}
