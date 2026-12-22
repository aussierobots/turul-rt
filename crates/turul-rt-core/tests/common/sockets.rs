//! What a backend's TCP sockets do, compiled into each backend's tests so both are held to the same behaviour. The
//! module above names that backend's `Runtime`, `TcpListener` and `TcpStream`.

use std::future::{Future, poll_fn};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_io::{AsyncRead, AsyncWrite};
use turul_rt_core::RuntimeHandle;

use super::{Runtime, TcpListener, TcpStream};

/// Far longer than any check takes; a check that exceeds it is stuck.
const LIMIT: Duration = Duration::from_secs(20);

/// Runs `check` on a multi-thread and on a current-thread runtime.
fn on_each_flavour<F: Future<Output = ()>>(check: impl Fn(RuntimeHandle) -> F) {
    for (flavour, runtime) in [
        ("multi-thread", Runtime::multi_thread(4).unwrap()),
        ("current-thread", Runtime::current_thread().unwrap()),
    ] {
        let handle = runtime.handle();
        runtime.block_on(async {
            handle
                .timeout(LIMIT, check(handle.clone()))
                .await
                .unwrap_or_else(|_| panic!("stuck on {flavour}"));
        });
    }
}

async fn listen() -> (TcpListener, u16) {
    let listener = TcpListener::bind(([127, 0, 0, 1], 0).into())
        .await
        .expect("binds");
    let port = listener.local_addr().expect("has an address").port();
    (listener, port)
}

/// A connected client and server, and the server's view of the client's address.
async fn pair(handle: &RuntimeHandle) -> (TcpStream, TcpStream, SocketAddr) {
    let (listener, port) = listen().await;
    let accepted = handle.spawn(async move { listener.accept().await });
    let client = TcpStream::connect("127.0.0.1", port)
        .await
        .expect("connects");
    let (server, peer) = accepted.await.expect("the task").expect("accepts");
    (client, server, peer)
}

async fn write_all(stream: &mut TcpStream, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        let written = poll_fn(|cx| Pin::new(&mut *stream).poll_write(cx, bytes)).await?;
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[written..];
    }
    poll_fn(|cx| Pin::new(&mut *stream).poll_flush(cx)).await
}

async fn read_some(stream: &mut TcpStream, buffer: &mut [u8]) -> io::Result<usize> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_read(cx, buffer)).await
}

async fn read_exact(stream: &mut TcpStream, mut buffer: &mut [u8]) -> io::Result<()> {
    while !buffer.is_empty() {
        let read = read_some(stream, buffer).await?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer = &mut buffer[read..];
    }
    Ok(())
}

async fn read_to_end(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut all = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match read_some(stream, &mut buffer).await? {
            0 => return Ok(all),
            read => all.extend_from_slice(&buffer[..read]),
        }
    }
}

async fn close(stream: &mut TcpStream) -> io::Result<()> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_close(cx)).await
}

fn pattern(length: usize, seed: usize) -> Vec<u8> {
    (0..length).map(|i| ((i * 31 + seed) % 251) as u8).collect()
}

#[test]
fn bytes_go_both_ways_and_each_side_knows_the_other() {
    on_each_flavour(|handle| async move {
        let (listener, port) = listen().await;
        let accepted = handle.spawn(async move {
            let (mut server, peer) = listener.accept().await.expect("accepts");
            let mut got = [0; 5];
            read_exact(&mut server, &mut got).await.expect("reads");
            write_all(&mut server, &got).await.expect("writes");
            (peer, server.peer_addr().expect("has a peer"))
        });
        let mut client = TcpStream::connect("127.0.0.1", port)
            .await
            .expect("connects");
        assert_eq!(client.peer_addr().unwrap().port(), port);
        write_all(&mut client, b"hello").await.expect("writes");
        let mut back = [0; 5];
        read_exact(&mut client, &mut back).await.expect("reads");
        assert_eq!(&back, b"hello");
        let (accepted_peer, stream_peer) = accepted.await.expect("the task");
        assert_eq!(accepted_peer, stream_peer);
        assert!(accepted_peer.ip().is_loopback());
    });
}

/// More than the socket buffers hold, so both sides have to wait for the other.
#[test]
fn a_transfer_larger_than_the_buffers_arrives_intact() {
    const LENGTH: usize = 8 * 1024 * 1024;
    on_each_flavour(|handle| async move {
        let (mut client, mut server, _) = pair(&handle).await;
        let serving = handle.spawn(async move {
            let mut got = vec![0; LENGTH];
            read_exact(&mut server, &mut got).await.expect("reads");
            assert!(got == pattern(LENGTH, 1), "the upload was altered");
            write_all(&mut server, &pattern(LENGTH, 2))
                .await
                .expect("writes");
        });
        write_all(&mut client, &pattern(LENGTH, 1))
            .await
            .expect("writes");
        let mut got = vec![0; LENGTH];
        read_exact(&mut client, &mut got).await.expect("reads");
        assert!(got == pattern(LENGTH, 2), "the download was altered");
        serving.await.expect("the server");
    });
}

#[test]
fn closing_ends_the_peers_reads_and_leaves_the_other_direction_open() {
    on_each_flavour(|handle| async move {
        let (mut client, mut server, _) = pair(&handle).await;
        let serving = handle.spawn(async move {
            let request = read_to_end(&mut server).await.expect("reads to the end");
            assert_eq!(request, b"request");
            write_all(&mut server, b"reply").await.expect("writes");
            close(&mut server).await.expect("closes");
            server
        });
        write_all(&mut client, b"request").await.expect("writes");
        close(&mut client).await.expect("closes");
        assert_eq!(read_to_end(&mut client).await.expect("reads"), b"reply");
        let mut server = serving.await.expect("the server");
        // Closing again, and after the peer has closed, is not an error.
        close(&mut server).await.expect("closes");
    });
}

#[test]
fn dropping_a_stream_ends_the_peers_reads() {
    on_each_flavour(|handle| async move {
        let (mut client, server, _) = pair(&handle).await;
        drop(server);
        assert_eq!(read_to_end(&mut client).await.expect("reads"), b"");
    });
}

#[test]
fn writing_to_a_peer_that_has_gone_fails() {
    on_each_flavour(|handle| async move {
        let (mut client, server, _) = pair(&handle).await;
        drop(server);
        let bytes = [0; 4096];
        let failed = loop {
            if let Err(error) = write_all(&mut client, &bytes).await {
                break error;
            }
        };
        assert!(
            matches!(
                failed.kind(),
                io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
            ),
            "{failed:?}"
        );
    });
}

#[test]
fn connecting_where_nothing_listens_is_refused() {
    on_each_flavour(|_| async move {
        let (listener, port) = listen().await;
        drop(listener);
        let error = TcpStream::connect("127.0.0.1", port)
            .await
            .err()
            .expect("nothing listens");
        assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
    });
}

#[test]
fn binding_a_port_that_is_listened_on_fails() {
    on_each_flavour(|_| async move {
        let (listener, port) = listen().await;
        let error = TcpListener::bind(([127, 0, 0, 1], port).into())
            .await
            .err()
            .expect("the port is taken");
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
        drop(listener);
    });
}

/// Several accepts may wait on one listener. Giving up the one that began last leaves the others able to be woken.
#[test]
fn a_waiting_accept_is_woken_after_a_later_one_is_given_up() {
    on_each_flavour(|handle| async move {
        let (listener, port) = listen().await;
        let listener = Arc::new(listener);
        let accept =
            |listener: Arc<TcpListener>| async move { listener.accept().await.map(|_| ()) };
        let first = handle.spawn(accept(listener.clone()));
        let pause = || handle.sleep_until(handle.now() + Duration::from_millis(20));
        pause().await;
        let later = handle.spawn(accept(listener.clone()));
        pause().await;
        later.abort();
        assert!(later.await.unwrap_err().is_cancelled());
        let client = TcpStream::connect("127.0.0.1", port)
            .await
            .expect("connects");
        first.await.expect("the task").expect("accepts");
        drop(client);
    });
}

/// The aborted task owned the listener, so the port stops accepting.
#[test]
fn aborting_a_pending_accept_closes_the_listener() {
    on_each_flavour(|handle| async move {
        let (listener, port) = listen().await;
        let accepting = handle.spawn(async move { listener.accept().await.map(|_| ()) });
        handle
            .sleep_until(handle.now() + Duration::from_millis(20))
            .await;
        accepting.abort();
        assert!(accepting.await.unwrap_err().is_cancelled());
        let error = TcpStream::connect("127.0.0.1", port)
            .await
            .err()
            .expect("the listener is gone");
        assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
    });
}

/// The aborted task owned the stream, so the peer sees it close.
#[test]
fn aborting_a_pending_read_closes_the_stream() {
    on_each_flavour(|handle| async move {
        let (mut client, mut server, _) = pair(&handle).await;
        let reading = handle.spawn(async move {
            let mut buffer = [0; 1];
            read_some(&mut server, &mut buffer).await.map(|_| ())
        });
        handle
            .sleep_until(handle.now() + Duration::from_millis(20))
            .await;
        reading.abort();
        assert!(reading.await.unwrap_err().is_cancelled());
        assert_eq!(read_to_end(&mut client).await.expect("reads"), b"");
    });
}

#[test]
fn a_read_that_waits_is_woken_when_bytes_arrive() {
    on_each_flavour(|handle| async move {
        let (mut client, mut server, _) = pair(&handle).await;
        let reading = handle.spawn(async move {
            let mut buffer = [0; 4];
            read_exact(&mut server, &mut buffer).await.expect("reads");
            buffer
        });
        handle
            .sleep_until(handle.now() + Duration::from_millis(50))
            .await;
        assert!(!reading.is_finished(), "nothing was sent");
        write_all(&mut client, b"late").await.expect("writes");
        assert_eq!(&reading.await.expect("the reader"), b"late");
    });
}

/// Each connection echoes its own bytes while the others do the same.
async fn echo(handle: &RuntimeHandle, port: u16, connections: usize) {
    let clients: Vec<_> = (0..connections)
        .map(|index| {
            handle.spawn(async move {
                let mut client = TcpStream::connect("127.0.0.1", port)
                    .await
                    .expect("connects");
                for round in 0..10 {
                    let sent = pattern(512, index * 100 + round);
                    write_all(&mut client, &sent).await.expect("writes");
                    let mut got = vec![0; sent.len()];
                    read_exact(&mut client, &mut got).await.expect("reads");
                    assert_eq!(got, sent, "connection {index}");
                }
            })
        })
        .collect();
    for client in clients {
        client.await.expect("a client");
    }
}

/// Accepts for ever, echoing on a task for each connection.
async fn serve(handle: RuntimeHandle, listener: Arc<TcpListener>, accepted: Arc<AtomicUsize>) {
    loop {
        let (mut stream, _) = listener.accept().await.expect("accepts");
        accepted.fetch_add(1, Ordering::SeqCst);
        drop(handle.spawn(async move {
            let mut buffer = [0; 512];
            loop {
                match read_some(&mut stream, &mut buffer).await.expect("reads") {
                    0 => return,
                    read => write_all(&mut stream, &buffer[..read])
                        .await
                        .expect("writes"),
                }
            }
        }));
    }
}

#[test]
fn several_accept_loops_share_one_listener() {
    on_each_flavour(|handle| async move {
        let (listener, port) = listen().await;
        let listener = Arc::new(listener);
        let accepted = Arc::new(AtomicUsize::new(0));
        let loops: Vec<_> = (0..4)
            .map(|_| {
                handle.spawn(serve(
                    handle.clone(),
                    Arc::clone(&listener),
                    Arc::clone(&accepted),
                ))
            })
            .collect();
        echo(&handle, port, 40).await;
        assert_eq!(accepted.load(Ordering::SeqCst), 40);
        for serving in loops {
            serving.abort();
            assert!(serving.await.unwrap_err().is_cancelled());
        }
    });
}

#[test]
fn many_connections_are_served_at_once() {
    on_each_flavour(|handle| async move {
        let (listener, port) = listen().await;
        let serving = handle.spawn(serve(handle.clone(), Arc::new(listener), Arc::default()));
        echo(&handle, port, 100).await;
        serving.abort();
    });
}

#[test]
fn an_ipv6_literal_binds_and_connects() {
    on_each_flavour(|handle| async move {
        let listener = TcpListener::bind((std::net::Ipv6Addr::LOCALHOST, 0).into())
            .await
            .expect("binds");
        let port = listener.local_addr().expect("has an address").port();
        let accepted = handle.spawn(async move { listener.accept().await.map(|_| ()) });
        let client = TcpStream::connect("::1", port).await.expect("connects");
        assert!(client.peer_addr().expect("has a peer").is_ipv6());
        accepted.await.expect("the task").expect("accepts");
    });
}

/// Messages of many sizes into a reader with room to spare, the writer sometimes ahead of the reader and sometimes
/// waiting for its answer: a read that empties the socket is followed by one that finds more already there, and by one
/// that has to wait for it.
#[test]
fn reads_find_what_arrived_before_and_after_the_socket_was_emptied() {
    on_each_flavour(|handle| async move {
        const ROUNDS: usize = 300;
        let size = |round: usize| 1 + (round * 977) % 6_000;
        let (mut client, mut server, _) = pair(&handle).await;
        let writer = handle.spawn(async move {
            let mut answer = [0; 1];
            for round in 0..ROUNDS {
                write_all(&mut client, &pattern(size(round), round))
                    .await
                    .expect("writes");
                if round % 3 == 0 {
                    read_exact(&mut client, &mut answer).await.expect("reads");
                }
            }
            close(&mut client).await.expect("closes");
            client
        });
        let mut got = Vec::new();
        let mut buffer = vec![0; 16_384];
        let mut end = 0;
        for round in 0..ROUNDS {
            end += size(round);
            if round % 5 == 0 {
                handle
                    .sleep_until(handle.now() + Duration::from_millis(1))
                    .await;
            }
            while got.len() < end {
                let read = read_some(&mut server, &mut buffer).await.expect("reads");
                assert!(read > 0, "the stream ended in round {round}");
                got.extend_from_slice(&buffer[..read]);
            }
            if round % 3 == 0 {
                write_all(&mut server, b"k").await.expect("writes");
            }
        }
        let sent: Vec<u8> = (0..ROUNDS)
            .flat_map(|round| pattern(size(round), round))
            .collect();
        assert!(got == sent, "the bytes changed on the way");
        for _ in 0..2 {
            assert_eq!(read_some(&mut server, &mut buffer).await.expect("reads"), 0);
        }
        drop(writer.await.expect("the writer"));
    });
}

/// A read that is given up while it waits leaves the socket ready to be read again.
#[test]
fn a_read_given_up_while_waiting_can_be_made_again() {
    on_each_flavour(|handle| async move {
        let (mut client, mut server, _) = pair(&handle).await;
        let mut buffer = [0; 64];
        for round in 0..20_u8 {
            write_all(&mut client, &[round; 3]).await.expect("writes");
            read_exact(&mut server, &mut buffer[..3])
                .await
                .expect("reads");
            let waited = handle
                .timeout(
                    Duration::from_millis(2),
                    read_some(&mut server, &mut buffer),
                )
                .await;
            assert!(waited.is_err(), "there was nothing to read");
            write_all(&mut client, &[round; 5]).await.expect("writes");
            read_exact(&mut server, &mut buffer[..5])
                .await
                .expect("reads");
            assert_eq!(buffer[..5], [round; 5]);
        }
    });
}

/// The end that arrived with the data is still reported after a read that took only the data.
#[test]
fn the_end_is_read_after_a_short_read_took_the_data() {
    on_each_flavour(|handle| async move {
        let (mut client, mut server, _) = pair(&handle).await;
        write_all(&mut client, b"last").await.expect("writes");
        close(&mut client).await.expect("closes");
        // Both have arrived before the first look.
        handle
            .sleep_until(handle.now() + Duration::from_millis(50))
            .await;
        let mut buffer = [0; 64];
        assert_eq!(read_some(&mut server, &mut buffer).await.expect("reads"), 4);
        assert_eq!(read_some(&mut server, &mut buffer).await.expect("reads"), 0);
    });
}

/// Sockets are served while there is always another task to run.
#[test]
fn sockets_are_served_while_every_worker_has_work() {
    on_each_flavour(|handle| async move {
        let done = Arc::new(AtomicUsize::new(0));
        let busy: Vec<_> = (0..16)
            .map(|_| {
                let done = done.clone();
                handle.spawn(async move {
                    while done.load(Ordering::SeqCst) == 0 {
                        let mut yielded = false;
                        poll_fn(|cx| {
                            if std::mem::replace(&mut yielded, true) {
                                return std::task::Poll::Ready(());
                            }
                            cx.waker().wake_by_ref();
                            std::task::Poll::Pending
                        })
                        .await;
                    }
                })
            })
            .collect();
        let (mut client, mut server, _) = pair(&handle).await;
        let mut buffer = [0; 8];
        for round in 0..100_u8 {
            write_all(&mut client, &[round; 8]).await.expect("writes");
            read_exact(&mut server, &mut buffer).await.expect("reads");
            write_all(&mut server, &buffer).await.expect("writes");
            read_exact(&mut client, &mut buffer).await.expect("reads");
            assert_eq!(buffer, [round; 8]);
        }
        done.store(1, Ordering::SeqCst);
        for task in busy {
            task.await.expect("a busy task");
        }
    });
}

/// A task that computes for long after its socket woke it holds up no other socket.
#[test]
#[allow(clippy::disallowed_methods)]
fn a_task_that_runs_long_does_not_delay_the_sockets_of_others() {
    use std::io::{Read as _, Write as _};
    use std::time::Instant;

    const HELD: Duration = Duration::from_secs(1);
    let runtime = Runtime::multi_thread(4).unwrap();
    let handle = runtime.handle();
    let (told, port) = std::sync::mpsc::channel();
    let serving = handle.clone();
    handle.spawn(async move {
        let (listener, port) = listen().await;
        told.send(port).expect("the test waits");
        loop {
            let (mut stream, _) = listener.accept().await.expect("accepts");
            serving.spawn(async move {
                let mut byte = [0; 1];
                while read_exact(&mut stream, &mut byte).await.is_ok() {
                    write_all(&mut stream, &byte).await.expect("writes");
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
