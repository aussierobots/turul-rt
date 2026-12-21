//! The tokio backend's sockets.

use turul_rt_tokio::Runtime;
use turul_rt_tokio::net::{TcpListener, TcpStream};

#[path = "../../turul-rt/tests/common/sockets.rs"]
mod sockets;
