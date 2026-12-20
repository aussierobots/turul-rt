#![forbid(unsafe_code)]

//! `turul-sse`: server-sent events. [`Event::encode`] writes the wire format, [`Decoder`] reads it from chunks split
//! anywhere, and, with the `stream` feature, [`EventStream`] writes events into an HTTP response body with
//! back-pressure, keep-alives and a cut for clients that fall behind.

mod decoder;
mod event;
#[cfg(feature = "stream")]
mod stream;

pub use decoder::{DecodeError, Decoder, Item};
pub use event::{EncodeError, Event, encode_comment};
#[cfg(feature = "stream")]
pub use stream::{EventSender, EventStream, SendError, StreamConfig};
