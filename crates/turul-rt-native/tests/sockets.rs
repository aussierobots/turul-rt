//! The native backend's sockets, on the candidate that `TURUL_RT_NATIVE_CANDIDATE` names.

use turul_rt_native::Runtime;
use turul_rt_native::net::{TcpListener, TcpStream};

#[path = "../../turul-rt-core/tests/common/sockets.rs"]
mod sockets;
