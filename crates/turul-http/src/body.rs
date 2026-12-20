use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use bytes::{Bytes, BytesMut};
use futures_core::Stream;
use http::HeaderMap;
use http_body::{Frame, SizeHint};
use turul_rt::{CancellationToken, CancelledFuture, Duration, RuntimeHandle};

use crate::BodyError;

#[cfg(not(target_arch = "wasm32"))]
type Wrapped = Pin<Box<dyn http_body::Body<Data = Bytes, Error = BodyError> + Send>>;
#[cfg(target_arch = "wasm32")]
type Wrapped = Pin<Box<dyn http_body::Body<Data = Bytes, Error = BodyError>>>;

type Item = Result<Frame<Bytes>, BodyError>;

/// A message body: empty, whole, streamed through a bounded channel, or wrapped from any `http_body::Body`.
///
/// It is demand-driven: a channel body is read only when the host can take more bytes, and `BodySender::send` waits
/// while the channel is full, so back-pressure reaches the producer.
pub struct Body {
    kind: Kind,
}

enum Kind {
    Empty,
    Full(Option<Bytes>),
    Channel {
        receiver: Pin<Box<async_channel::Receiver<Item>>>,
        shared: Arc<Shared>,
    },
    Wrapped(Wrapped),
    Limited {
        inner: Pin<Box<Body>>,
        limit: usize,
        seen: usize,
    },
    Heartbeat {
        inner: Pin<Box<Body>>,
        interval: Duration,
        frame: Bytes,
        sleep: Option<turul_rt::Sleep>,
    },
    Until {
        inner: Pin<Box<Body>>,
        stop: Pin<Box<CancelledFuture>>,
    },
}

/// What the two ends of a channel body share.
struct Shared {
    /// Cancelled when the body is dropped.
    consumer_gone: CancellationToken,
    /// Cancelled when the producer fails the body.
    failed: CancellationToken,
    failure: Mutex<Option<BodyError>>,
}

impl Shared {
    /// The producer's failure, once it has failed the body: the error it gave the first time, `Disconnected` after.
    fn failure(&self) -> Option<BodyError> {
        self.failed.is_cancelled().then(|| {
            self.failure
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .unwrap_or(BodyError::Disconnected)
        })
    }
}

impl Body {
    pub fn empty() -> Self {
        Self { kind: Kind::Empty }
    }

    /// A body of one chunk.
    pub fn full(bytes: impl Into<Bytes>) -> Self {
        let bytes = bytes.into();
        if bytes.is_empty() {
            return Self::empty();
        }
        Self {
            kind: Kind::Full(Some(bytes)),
        }
    }

    /// A body fed by the returned sender. The channel holds at most `capacity` frames of at most `max_frame_bytes`
    /// each.
    pub fn channel(capacity: usize, max_frame_bytes: usize) -> (BodySender, Body) {
        let (sender, receiver) = async_channel::bounded(capacity.max(1));
        let shared = Arc::new(Shared {
            consumer_gone: CancellationToken::new(),
            failed: CancellationToken::new(),
            failure: Mutex::new(None),
        });
        (
            BodySender {
                sender,
                shared: Arc::clone(&shared),
                max_frame_bytes: max_frame_bytes.max(1),
            },
            Body {
                kind: Kind::Channel {
                    receiver: Box::pin(receiver),
                    shared,
                },
            },
        )
    }

    /// Wraps any body whose data is `Bytes`.
    pub fn wrap<B>(body: B) -> Self
    where
        B: http_body::Body<Data = Bytes, Error = BodyError> + turul_rt::MaybeSend + 'static,
    {
        Self {
            kind: Kind::Wrapped(Box::pin(body)),
        }
    }

    /// Ends the body with `BodyError::TooLarge` as soon as more than `limit` data bytes have passed.
    pub fn limited(self, limit: usize) -> Self {
        Self {
            kind: Kind::Limited {
                inner: Box::pin(self),
                limit,
                seen: 0,
            },
        }
    }

    /// Sends `frame` whenever the body has produced nothing for `interval`, which keeps an idle stream from being
    /// closed as dead. It needs the current runtime handle, so it does nothing when polled outside a task.
    pub fn heartbeat(self, interval: Duration, frame: Bytes) -> Self {
        Self {
            kind: Kind::Heartbeat {
                inner: Box::pin(self),
                interval,
                frame,
                sleep: None,
            },
        }
    }

    /// Ends the body cleanly, as if its producer had finished, once `stop` is cancelled.
    pub fn until(self, stop: &CancellationToken) -> Self {
        Self {
            kind: Kind::Until {
                inner: Box::pin(self),
                stop: Box::pin(stop.cancelled()),
            },
        }
    }

    /// Reads the body to its end, failing with `BodyError::TooLarge` as soon as the total passes `limit`.
    pub async fn collect(self, limit: usize) -> Result<Bytes, BodyError> {
        let mut body = std::pin::pin!(self.limited(limit));
        let mut data = BytesMut::new();
        while let Some(frame) =
            std::future::poll_fn(|cx| http_body::Body::poll_frame(body.as_mut(), cx)).await
        {
            if let Ok(chunk) = frame?.into_data() {
                data.extend_from_slice(&chunk);
            }
        }
        Ok(data.freeze())
    }

    /// Cancelled when the producer of a channel body fails it, so a host can drop the connection instead of waiting
    /// for a client that has stopped reading. `None` for every other body.
    pub fn failure_signal(&self) -> Option<CancellationToken> {
        match &self.kind {
            Kind::Channel { shared, .. } => Some(shared.failed.clone()),
            Kind::Limited { inner, .. }
            | Kind::Heartbeat { inner, .. }
            | Kind::Until { inner, .. } => inner.failure_signal(),
            _ => None,
        }
    }
}

impl Default for Body {
    fn default() -> Self {
        Self::empty()
    }
}

impl From<Bytes> for Body {
    fn from(bytes: Bytes) -> Self {
        Self::full(bytes)
    }
}

impl From<Vec<u8>> for Body {
    fn from(bytes: Vec<u8>) -> Self {
        Self::full(bytes)
    }
}

impl From<String> for Body {
    fn from(text: String) -> Self {
        Self::full(text)
    }
}

impl From<&'static str> for Body {
    fn from(text: &'static str) -> Self {
        Self::full(Bytes::from_static(text.as_bytes()))
    }
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Body").finish_non_exhaustive()
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        if let Kind::Channel { shared, .. } = &self.kind {
            shared.consumer_gone.cancel();
        }
    }
}

impl http_body::Body for Body {
    type Data = Bytes;
    type Error = BodyError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Item>> {
        match &mut self.kind {
            Kind::Empty => Poll::Ready(None),
            Kind::Full(bytes) => Poll::Ready(bytes.take().map(|bytes| Ok(Frame::data(bytes)))),
            Kind::Channel { receiver, shared } => {
                if let Some(error) = shared.failure() {
                    return Poll::Ready(Some(Err(error)));
                }
                match receiver.as_mut().poll_next(cx) {
                    // A failure that landed after the check above closed the channel: the end is the failure's.
                    Poll::Ready(None) => match shared.failure() {
                        Some(error) => Poll::Ready(Some(Err(error))),
                        None => Poll::Ready(None),
                    },
                    other => other,
                }
            }
            Kind::Wrapped(body) => body.as_mut().poll_frame(cx),
            Kind::Until { inner, stop } => {
                if stop.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(None);
                }
                inner.as_mut().poll_frame(cx)
            }
            Kind::Heartbeat {
                inner,
                interval,
                frame,
                sleep,
            } => {
                if let ready @ Poll::Ready(_) = inner.as_mut().poll_frame(cx) {
                    *sleep = None;
                    return ready;
                }
                let Some(runtime) = RuntimeHandle::try_current() else {
                    return Poll::Pending;
                };
                let waiting =
                    sleep.get_or_insert_with(|| runtime.sleep_until(runtime.now() + *interval));
                if Pin::new(waiting).poll(cx).is_ready() {
                    *sleep = None;
                    return Poll::Ready(Some(Ok(Frame::data(frame.clone()))));
                }
                Poll::Pending
            }
            Kind::Limited { inner, limit, seen } => match inner.as_mut().poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => {
                    if let Some(data) = frame.data_ref() {
                        *seen = seen.saturating_add(data.len());
                        if *seen > *limit {
                            return Poll::Ready(Some(Err(BodyError::TooLarge { limit: *limit })));
                        }
                    }
                    Poll::Ready(Some(Ok(frame)))
                }
                other => other,
            },
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.kind {
            Kind::Empty => true,
            Kind::Full(bytes) => bytes.is_none(),
            Kind::Channel { .. } => false,
            Kind::Wrapped(body) => body.is_end_stream(),
            Kind::Limited { inner, .. }
            | Kind::Heartbeat { inner, .. }
            | Kind::Until { inner, .. } => inner.is_end_stream(),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.kind {
            Kind::Empty => SizeHint::with_exact(0),
            Kind::Full(bytes) => {
                SizeHint::with_exact(bytes.as_ref().map_or(0, |bytes| bytes.len() as u64))
            }
            Kind::Channel { .. } => SizeHint::default(),
            Kind::Wrapped(body) => body.size_hint(),
            Kind::Limited { inner, .. } => inner.size_hint(),
            Kind::Heartbeat { .. } | Kind::Until { .. } => SizeHint::default(),
        }
    }
}

/// The producing end of a channel body.
pub struct BodySender {
    sender: async_channel::Sender<Item>,
    shared: Arc<Shared>,
    max_frame_bytes: usize,
}

impl Drop for BodySender {
    /// A producer that panics fails its body: dropped any other way, a sender ends the body as a finished one.
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.fail(BodyError::ProducerPanicked);
        }
    }
}

impl BodySender {
    /// Sends `bytes`, split into frames of at most the body's frame limit, and waits while the channel is full.
    /// Fails with `BodyError::Disconnected` once the consumer has dropped the body.
    pub async fn send(&self, mut bytes: Bytes) -> Result<(), BodyError> {
        while !bytes.is_empty() {
            let chunk = bytes.split_to(bytes.len().min(self.max_frame_bytes));
            self.push(Frame::data(chunk)).await?;
        }
        Ok(())
    }

    pub async fn send_trailers(&self, trailers: HeaderMap) -> Result<(), BodyError> {
        self.push(Frame::trailers(trailers)).await
    }

    async fn push(&self, frame: Frame<Bytes>) -> Result<(), BodyError> {
        self.sender
            .send(Ok(frame))
            .await
            .map_err(|_| BodyError::Disconnected)
    }

    /// Completes when the consumer drops the body.
    pub async fn closed(&self) {
        self.shared.consumer_gone.cancelled().await;
    }

    pub fn is_closed(&self) -> bool {
        self.shared.consumer_gone.is_cancelled()
    }

    /// Ends the body with `error` at once, ahead of frames still queued, and signals the host (see
    /// [`Body::failure_signal`]) so it drops the connection.
    pub fn fail(&self, error: BodyError) {
        *self
            .shared
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(error);
        self.shared.failed.cancel();
        self.sender.close();
    }
}
