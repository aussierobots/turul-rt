#![forbid(unsafe_code)]

//! `turul-http`: the transport contract. [`Handler`] serves requests, [`HttpClient`] sends them, and [`Body`] carries
//! bytes with back-pressure. Sockets reach it through [`Listener`] and [`Connector`]; the `hyper` feature adds the
//! HTTP/1.1 server and client built on them.

mod body;
mod client;
mod context;
mod error;
mod handler;
mod io;
mod limits;

#[cfg(feature = "conformance")]
pub mod conformance;
#[cfg(feature = "hyper")]
pub mod hyper;
#[cfg(feature = "rt-tokio")]
mod tokio_net;
#[cfg(feature = "rt-tokio")]
pub use tokio_net::TokioConnector;
#[cfg(feature = "rt-native")]
mod native_net;
#[cfg(feature = "rt-native")]
pub use native_net::NativeConnector;

pub use body::{Body, BodySender};
pub use bytes::Bytes;
pub use client::{HttpClient, SendOptions};
pub use context::{RequestContext, RequestId};
pub use error::{BodyError, HttpError};
pub use handler::Handler;
pub use http::{self, HeaderMap, Method, Request, Response, StatusCode, Uri};
pub use io::{Connector, Listener};
pub use limits::Limits;
