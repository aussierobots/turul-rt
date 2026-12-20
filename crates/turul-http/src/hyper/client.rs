use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::header::{CONNECTION, HOST};
use http::uri::PathAndQuery;
use http::{HeaderValue, Request, Response, Uri};
use http_body::{Body as _, Frame, SizeHint};
use hyper::body::Incoming;
use hyper::client::conn::http1::{self, SendRequest};
use turul_rt::{BoxFuture, CancellationToken, RuntimeHandle};

use super::bridge::Io;
use super::race::{Either, race};
use crate::{Body, BodyError, Connector, HttpClient, HttpError, Limits, SendOptions};

/// How a client keeps its connections.
#[derive(Debug, Clone, Copy)]
pub struct ClientConfig {
    pub limits: Limits,
    /// Idle connections kept per scheme, host and port.
    pub max_idle_per_authority: usize,
    /// How long an idle connection may wait to be reused.
    pub idle_timeout: Duration,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            max_idle_per_authority: 8,
            idle_timeout: Duration::from_secs(30),
        }
    }
}

type Key = (String, String, u16);

/// An HTTP/1.1 client with a connection pool. A connection goes back to the pool only when its response body has
/// been read to the end; a request dropped before then closes its connection.
pub struct Client<C: Connector> {
    inner: Arc<Inner<C>>,
}

struct Inner<C> {
    connector: C,
    runtime: RuntimeHandle,
    config: ClientConfig,
    pool: Mutex<HashMap<Key, Vec<Idle>>>,
}

/// A connection that is in use. Dropping it with its sender still inside closes the connection.
struct Live {
    sender: Option<SendRequest<Body>>,
    kill: CancellationToken,
}

impl Drop for Live {
    fn drop(&mut self) {
        if self.sender.is_some() {
            self.kill.cancel();
        }
    }
}

struct Idle {
    sender: Option<SendRequest<Body>>,
    kill: CancellationToken,
    since: Instant,
}

impl Drop for Idle {
    fn drop(&mut self) {
        if self.sender.is_some() {
            self.kill.cancel();
        }
    }
}

impl<C: Connector> Client<C> {
    pub fn new(connector: C, runtime: &RuntimeHandle, config: ClientConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                connector,
                runtime: runtime.clone(),
                config,
                pool: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Idle connections held now, across authorities.
    pub fn idle_connections(&self) -> usize {
        self.inner
            .pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(Vec::len)
            .sum()
    }
}

impl<C: Connector> HttpClient for Client<C> {
    fn send(
        &self,
        request: Request<Body>,
        options: SendOptions,
    ) -> BoxFuture<'static, Result<Response<Body>, HttpError>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            let mut deadline = options
                .deadline
                .map(|deadline| inner.runtime.sleep_until(deadline));
            let mut cancelled = options
                .cancel
                .map(|token| Box::pin(async move { token.cancelled().await }));
            let limit = poll_fn(|cx| {
                if let Some(cancelled) = &mut cancelled
                    && cancelled.as_mut().poll(cx).is_ready()
                {
                    return Poll::Ready(HttpError::Cancelled);
                }
                if let Some(deadline) = &mut deadline
                    && Pin::new(deadline).poll(cx).is_ready()
                {
                    return Poll::Ready(HttpError::Timeout);
                }
                Poll::Pending
            });
            match race(Arc::clone(&inner).exchange(request), limit).await {
                Either::First(result) => result,
                Either::Second(error) => Err(error),
            }
        })
    }
}

fn key_of(uri: &Uri) -> Result<Key, HttpError> {
    let scheme = uri.scheme_str().unwrap_or("http");
    if scheme != "http" {
        return Err(HttpError::InvalidRequest(
            "only the http scheme is supported",
        ));
    }
    let host = uri
        .host()
        .ok_or(HttpError::InvalidRequest("the uri has no host"))?;
    Ok((
        scheme.to_owned(),
        host.to_owned(),
        uri.port_u16().unwrap_or(80),
    ))
}

impl<C: Connector> Inner<C> {
    async fn exchange(
        self: Arc<Self>,
        request: Request<Body>,
    ) -> Result<Response<Body>, HttpError> {
        let (mut parts, body) = request.into_parts();
        let key = key_of(&parts.uri)?;
        let origin = parts.uri.clone();
        if !parts.headers.contains_key(HOST)
            && let Some(host) = origin.host()
            && let Ok(value) = HeaderValue::from_str(&match origin.port_u16() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        {
            parts.headers.insert(HOST, value);
        }
        parts.uri = Uri::from(
            origin
                .path_and_query()
                .cloned()
                .unwrap_or_else(|| PathAndQuery::from_static("/")),
        );
        let mut request = Request::from_parts(parts, body);
        loop {
            let (mut live, reused) = match self.checkout(&key).await {
                Some(live) => (live, true),
                None => (self.connect(&origin).await?, false),
            };
            let sender = live
                .sender
                .as_mut()
                .expect("a live connection holds its sender");
            match sender.try_send_request(request).await {
                Ok(response) => return Ok(self.finish(key, live, response)),
                Err(mut error) => {
                    // A pooled connection the server closed fails without taking the request, which is then safe to
                    // send on a fresh one. Any other failure may have reached the server, so it is reported.
                    let message = error.take_message();
                    match message {
                        Some(unsent) if reused => request = unsent,
                        _ => return Err(HttpError::Protocol(Box::new(error.into_error()))),
                    }
                }
            }
        }
    }

    async fn checkout(&self, key: &Key) -> Option<Live> {
        loop {
            let idle = {
                let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
                pool.get_mut(key)?.pop()?
            };
            let mut idle = idle;
            let Some(sender) = idle.sender.take() else {
                continue;
            };
            let mut live = Live {
                sender: Some(sender),
                kill: idle.kill.clone(),
            };
            if idle.since + self.config.idle_timeout < self.runtime.now() {
                continue;
            }
            let sender = live.sender.as_mut().expect("just set");
            if sender.is_closed() || sender.ready().await.is_err() {
                continue;
            }
            return Some(live);
        }
    }

    async fn connect(&self, uri: &Uri) -> Result<Live, HttpError> {
        let io = self
            .connector
            .connect(uri)
            .await
            .map_err(HttpError::Connect)?;
        let limits = self.config.limits;
        let (sender, connection) = http1::Builder::new()
            .max_headers(limits.max_headers)
            .max_buf_size(limits.max_header_bytes.max(8192))
            .handshake::<_, Body>(Io::new(io))
            .await
            .map_err(|error| HttpError::Protocol(Box::new(error)))?;
        let kill = CancellationToken::new();
        let stop = kill.clone();
        self.runtime.spawn(async move {
            let _ = race(stop.cancelled(), connection).await;
        });
        Ok(Live {
            sender: Some(sender),
            kill,
        })
    }

    fn finish(
        self: &Arc<Self>,
        key: Key,
        live: Live,
        response: Response<Incoming>,
    ) -> Response<Body> {
        let (parts, incoming) = response.into_parts();
        let closing = parts
            .headers
            .get(CONNECTION)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"close"));
        let returning = Returning {
            incoming,
            held: Some((live, key, Arc::clone(self))),
            reusable: !closing,
        };
        let mut returning = returning;
        if returning.incoming.is_end_stream() {
            returning.release();
            return Response::from_parts(parts, Body::empty());
        }
        Response::from_parts(parts, Body::wrap(returning))
    }

    fn release(&self, key: Key, mut live: Live) {
        let Some(sender) = live.sender.take() else {
            return;
        };
        let now = self.runtime.now();
        let idle = Idle {
            sender: Some(sender),
            kill: live.kill.clone(),
            since: now,
        };
        let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        // Every release drops what is closed or past its idle timeout, for every authority, and an authority with
        // nothing left, so a client that talks to many hosts holds neither their connections nor their keys.
        pool.retain(|_, entries| {
            entries.retain(|idle| {
                idle.since + self.config.idle_timeout >= now
                    && idle
                        .sender
                        .as_ref()
                        .is_some_and(|sender| !sender.is_closed())
            });
            !entries.is_empty()
        });
        let entry = pool.entry(key).or_default();
        if entry.len() < self.config.max_idle_per_authority {
            entry.push(idle);
        }
    }
}

/// A response body that hands its connection back to the pool when it ends.
struct Returning<C: Connector> {
    incoming: Incoming,
    held: Option<(Live, Key, Arc<Inner<C>>)>,
    /// Whether the connection goes back to the pool when the body ends. A response that said `Connection: close`
    /// holds its connection until then and lets it go, closed, once the whole body has been read.
    reusable: bool,
}

impl<C: Connector> Returning<C> {
    fn release(&mut self) {
        // A connection that is not reusable is dropped here, closed, now that its body is over.
        if let Some((live, key, inner)) = self.held.take()
            && self.reusable
        {
            inner.release(key, live);
        }
    }
}

impl<C: Connector> http_body::Body for Returning<C> {
    type Data = Bytes;
    type Error = BodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BodyError>>> {
        let polled = Pin::new(&mut self.incoming).poll_frame(cx);
        match polled {
            Poll::Ready(None) => {
                self.release();
                Poll::Ready(None)
            }
            Poll::Ready(Some(Ok(frame))) => {
                if self.incoming.is_end_stream() {
                    self.release();
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => {
                Poll::Ready(Some(Err(BodyError::Source(Box::new(error)))))
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.incoming.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.incoming.size_hint()
    }
}
