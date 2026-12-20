use std::error::Error;
use std::io;

use thiserror::Error;

/// Why a body stopped.
#[derive(Debug, Error)]
pub enum BodyError {
    #[error("body is larger than the limit of {limit} bytes")]
    TooLarge { limit: usize },
    /// The other end of the body is gone: the consumer dropped it, or the producer failed it.
    #[error("the other end of the body is gone")]
    Disconnected,
    /// The task producing the body panicked, so what was sent is not the whole body.
    #[error("the task producing the body panicked")]
    ProducerPanicked,
    /// The wrapped body's own error.
    #[error("body source failed: {0}")]
    Source(#[source] Box<dyn Error + Send + Sync>),
}

/// Why a client request failed.
#[derive(Debug, Error)]
pub enum HttpError {
    #[error("connect failed: {0}")]
    Connect(#[source] io::Error),
    #[error("request deadline passed")]
    Timeout,
    #[error("request cancelled")]
    Cancelled,
    #[error("protocol error: {0}")]
    Protocol(#[source] Box<dyn Error + Send + Sync>),
    #[error("body error: {0}")]
    Body(#[from] BodyError),
    #[error("invalid request: {0}")]
    InvalidRequest(&'static str),
}
