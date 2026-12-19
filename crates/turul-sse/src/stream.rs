use std::time::Duration;

use bytes::Bytes;
use thiserror::Error;
use turul_http::{Body, BodyError, BodySender, Limits};
use turul_rt::{CancellationToken, RuntimeHandle};

use crate::{EncodeError, Event, encode_comment};

#[derive(Debug, Clone, Copy)]
pub struct StreamConfig {
    pub limits: Limits,
    /// Frames the response buffers before `send` waits.
    pub capacity: usize,
    /// A comment goes out after this long without an event.
    pub keep_alive: Duration,
    /// How long a send may wait for room before the client is cut off as too slow.
    pub send_grace: Duration,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            capacity: 16,
            keep_alive: Duration::from_secs(15),
            send_grace: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Error)]
pub enum SendError {
    #[error("the client went away")]
    Disconnected,
    /// The client did not take events for the whole grace period; the response was ended with an error.
    #[error("the client fell behind and was cut off")]
    SlowClient,
    #[error(transparent)]
    Encode(#[from] EncodeError),
}

/// Writes events into a response body.
pub struct EventStream;

impl EventStream {
    /// The response body, and the sender that feeds it.
    /// The body ends cleanly, dropping events still queued, once `shutdown` is cancelled.
    pub fn channel(config: StreamConfig, shutdown: &CancellationToken) -> (EventSender, Body) {
        let (sender, body) = Body::channel(config.capacity, config.limits.max_frame_bytes);
        let body = body
            .heartbeat(config.keep_alive, encode_comment("keep-alive"))
            .until(shutdown);
        (EventSender { sender, config }, body)
    }
}

pub struct EventSender {
    sender: BodySender,
    config: StreamConfig,
}

impl EventSender {
    /// Encodes `event` and queues it, waiting while the response buffer is full. A client that leaves the buffer
    /// full for the grace period is cut off: the response ends with an error, so the connection is dropped and the
    /// client sees a failure and not a finished stream.
    pub async fn send(&self, event: &Event) -> Result<(), SendError> {
        let bytes: Bytes = event.encode(self.config.limits.max_sse_event_bytes)?;
        let sent = async { self.sender.send(bytes).await };
        let outcome = match RuntimeHandle::try_current() {
            Some(runtime) => runtime.timeout(self.config.send_grace, sent).await.ok(),
            None => Some(sent.await),
        };
        match outcome {
            Some(Ok(())) => Ok(()),
            Some(Err(_)) => Err(SendError::Disconnected),
            None => {
                self.sender.fail(BodyError::Disconnected);
                Err(SendError::SlowClient)
            }
        }
    }

    /// Completes when the client has gone away.
    pub async fn closed(&self) {
        self.sender.closed().await;
    }
}
