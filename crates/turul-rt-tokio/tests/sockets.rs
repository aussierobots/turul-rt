//! The tokio backend's sockets.

use std::future::poll_fn;
use std::io::Write;
use std::pin::Pin;

use futures_io::AsyncRead;
use turul_rt_tokio::Runtime;
use turul_rt_tokio::net::{TcpListener, TcpStream};

#[path = "../../turul-rt-core/tests/common/sockets.rs"]
mod sockets;

/// Tokio registers an accepted socket with the runtime that polls the accept. The listener's runtime keeps it instead,
/// so a connection does not end with whoever accepted it.
#[test]
fn a_connection_accepted_from_another_runtime_stays_with_the_listeners() {
    let owner = Runtime::multi_thread(2).unwrap();
    let other = Runtime::multi_thread(2).unwrap();
    let listener = owner
        .block_on(TcpListener::bind(([127, 0, 0, 1], 0).into()))
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (mut accepted, _) = other.block_on(listener.accept()).unwrap();
    drop(other);
    (&client).write_all(b"k").unwrap();
    let mut byte = [0; 1];
    let read = owner
        .block_on(poll_fn(|cx| {
            Pin::new(&mut accepted).poll_read(cx, &mut byte)
        }))
        .expect("the connection outlives the runtime that accepted it");
    assert_eq!((read, &byte), (1, b"k"));
}
