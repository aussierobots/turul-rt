# ADR-003: HTTP and streaming contract: `turul-http`, `turul-sse` and the hyper adapter

| Field | Value |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-20 |
| Deciders | Nick (maintainer of turul-a2a and turul-mcp-framework) |
| Repository | `aussierobots/turul-rt`, `docs/adr/ADR-003-http-streaming-contract.md` |
| Scope | `turul-http`, `turul-sse`; socket types in `turul-rt-tokio` and, later, `turul-rt-native` |
| Related | ADR-001 (HTTP and streaming contract, Dependency policy, Native runtime); ADR-002 (runtime contract, `TaskScope`, `CancellationToken`); ADR-006 (native backend, planned) |
| Amends | ADR-001 "turul-rt I/O traits": the I/O seam is `futures-io` plus `Listener` and `Connector` in `turul-http` (D6), not a module of `turul-rt`; ADR-001's "No I/O" in the `turul-rt` 1.0 surface stands |

## Context and problem statement

ADR-001 gives the shape of the transport: `Handler`, `HttpClient` and an http-body-1-compatible `Body` in `turul-http`; the SSE encoder and decoder in `turul-sse`; a native adapter on hyper 1 "on `turul-rt` I/O"; limits enforced in `turul-http`; bounded SSE send buffers with a disconnect-after-grace rule; a `RequestContext` whose scope closes when the client disconnects. It leaves open what the I/O seam is, what each type carries, how disconnect, deadline and shutdown reach a handler, and how a backend proves itself on HTTP.

Both frameworks call tokio directly for serving today and expose its types. The transport has to run on the tokio backend now, on the native backend next, and on hosts with no sockets (Lambda, Workers, wasi:http) through other adapters later. Facts that bound the design (from `docs/plans/adr-001-evidence.md` and the crate sources at the locked versions):

- hyper 1 with `http1`, `server` and `client` resolves tokio with the `sync` feature only (checked with `cargo tree -e normal -f '{p} [{f}]' -i tokio` on a scratch crate at hyper 1.13.1); its I/O (`hyper::rt::{Read, Write}`), executor (`hyper::rt::Executor`) and timer (`hyper::rt::{Timer, Sleep}`) are traits that an outside crate implements.
- Three things in the same family do not stay within that rule. hyper's `http2` feature pulls `h2`, which enables tokio's `io-util` and `bytes` features and `tokio-util` (codec, io). `hyper-util`'s `server-graceful`, `client-legacy` and `client-pool` features are written `tokio/sync`, which Cargo also reads as turning on `hyper-util`'s own `tokio` feature, so tokio resolves with `rt`, `time` and `net`. `hyper-util`'s `server-auto` includes `http2`. ADR-001's criterion 2 ("`sync` only") and its wrapper list (`hyper`, not `h2`, `hyper-util` or `tokio-util`) therefore hold for hyper's HTTP/1 API and not for these.
- `futures-rustls`, which ADR-001 names for TLS, and `async-io`'s `Async<T>`, which the native backend will use for sockets, both speak `futures_io::{AsyncRead, AsyncWrite}`.

## Decision drivers

1. The same `Handler` runs on every host; a host without sockets has no listener and no change to the handler.
2. No tokio type in a public API outside `turul-rt-tokio`; no tokio runtime reachable from `turul-http` or `turul-sse` (ADR-001 criteria 1 to 3).
3. Back-pressure reaches producers; a slow client cannot grow memory without bound.
4. A client that goes away cancels the work done for its request, and only that work.
5. Parsing, TLS and cryptography come from maintained crates; `forbid(unsafe_code)` in `turul-http` and `turul-sse`.
6. One conformance suite for HTTP, parameterised by backend, so the native backend is judged by the tests the tokio backend passes.
7. Minimum code: nothing is built that no test or consumer needs yet.

## Considered options for the I/O seam

| Option | Verdict |
| --- | --- |
| A. I/O traits in `turul-rt` (`turul_rt::net`) | Contradicts ADR-001's "No I/O" in the 1.0 surface; a stable runtime contract would carry sockets that three of five hosts lack |
| B. Hyper's own `rt::{Read, Write}` as the seam | Backends would depend on hyper; the native sockets and `futures-rustls` do not speak it |
| C. `tokio::io` traits | A tokio type in a public API (criterion 1) |
| D. `futures_io::{AsyncRead, AsyncWrite}` as the byte stream, with `Listener` and `Connector` traits in `turul-http`, and concrete socket types in each backend crate | **Chosen.** One seam that `futures-rustls`, `async-io` and the tokio compat layer all meet; no backend depends on `turul-http`; wasm hosts simply have no `Listener` |

## Decision outcome

### D1. Crates, features and what each depends on

- `turul-http`: no dependency on hyper or any socket by default. Modules: `body`, `handler`, `client`, `limits`, `context`, `error`. Feature `hyper` adds `turul_http::hyper` (the server and client adapters). Features `rt-tokio` and `rt-native` implement `Listener` and `Connector` for the socket types of `turul-rt-tokio` and `turul-rt-native`. Dependencies: `turul-rt`, `http`, `http-body`, `bytes`, `futures-io`, `thiserror`; `hyper` (features `http1`, `server`, `client`) and `sync_wrapper` only under `hyper`. There is no `hyper-util` and no `h2`. `forbid(unsafe_code)`.
- `turul-sse`: the encoder and the io-free decoder depend on `bytes` only. The glue that writes events into an HTTP body (`EventStream`) depends on `turul-http` and `turul-rt`. `forbid(unsafe_code)`.
- `turul-rt-tokio` gains a `net` module: `TcpListener` and `TcpStream` that wrap tokio's and implement `futures_io::{AsyncRead, AsyncWrite}`. The tokio types stay private. `turul-rt-native` offers the same names on `async-io` when it exists.
- `cargo deny` keeps tokio behind its wrapper list; `hyper` is already allowlisted and nothing is added. `scripts/check-tokio.sh` extends to `turul-http` and `turul-sse`: no tokio path without `rt-tokio`, and `sync` only.

### D1a. HTTP/2 is decided and not built

ADR-001 lists HTTP/1.1 and HTTP/2 for the native server. HTTP/2 needs `hyper/http2`, hence `h2`, hence tokio's `io-util` and `tokio-util` (see Context). Building it needs one of two decisions from the maintainer, neither made here: relax criterion 2 from "`sync` only" to "no runtime feature" and allowlist `h2` and `tokio-util` in `deny.toml`; or keep HTTP/2 off the native server and let the front end (a load balancer, API Gateway, a CDN) terminate it, as every current deployment does. Until then `turul-http` serves HTTP/1.1, which carries SSE and everything the two protocols need.

### D2. Message types

Requests and responses are `http::Request<Body>` and `http::Response<Body>`; `turul-http` re-exports `http` and `bytes` so that consumers name one version. Method, URI, headers and status are `http`'s types.

### D3. `Body`

`Body` implements `http_body::Body<Data = Bytes>` and is built three ways: empty, full (`Bytes`, `String`, `&'static str`, `Vec<u8>`), and streaming. Streaming is either a bounded channel, `Body::channel(capacity) -> (BodySender, Body)`, or any `http_body::Body` wrapped (`Body::wrap`). Properties:

- Demand-driven: a channel body is polled only when the host can accept bytes; `BodySender::send(frame).await` waits while the channel holds `capacity` frames, so back-pressure reaches the producer. Capacity counts frames, and a frame is at most one `Bytes`.
- `BodySender::closed()` completes when the consumer drops the body (the client went away, or the host stopped reading); `send` then fails with `Disconnected`. A producer that watches it stops work at once.
- `Body::collect(limit)` reads a body to the end and fails with `BodyError::TooLarge` as soon as the running total passes `limit`, without buffering the rest. `Body::limited(limit)` applies the same cut to a streamed body.
- Trailers pass through as frames.
- The error type is `BodyError` (thiserror): `TooLarge`, `Disconnected`, `Source` (the wrapped body's error, boxed, `Send + Sync`).

### D4. `Handler` and `RequestContext`

```rust
pub trait Handler: MaybeSend + MaybeSync + 'static {
    fn handle(&self, req: Request<Body>, cx: RequestContext) -> BoxFuture<'static, Response<Body>>;
}
```

A closure `Fn(Request<Body>, RequestContext) -> impl Future<Output = Response<Body>>` is a handler. `RequestContext` is `#[non_exhaustive]` and carries what an adapter can supply today:

| Field | Meaning |
| --- | --- |
| `request_id` | `RequestId(u64)`, unique within the server (a counter), or taken from the host |
| `scope` | A `TaskScope` that the adapter closes when the request ends or the client disconnects. Work spawned through it is cancelled with the request |
| `deadline` | `Option<Instant>` on the runtime's clock: the server's request timeout applied to the request start |
| `remote_addr` | `Option<SocketAddr>` |
| `runtime` | The `RuntimeHandle` the server runs on |

The principal, tenant and host capabilities that ADR-001 lists are not built: ADR-004 and ADR-005 own them and no consumer exists yet. `#[non_exhaustive]` lets them arrive without a breaking change.

### D5. Disconnect, deadline and what ends a request

The request scope is cancelled when the first of these happens: the handler's future and the response body have both been dropped (the host stopped serving the request, which hyper does when the client's connection closes or the stream is reset); the deadline passes; or the server's grace period for shutdown expires. The adapter holds a guard in the service future and another in the response body, and the scope closes when the last one drops. A handler that returns a streaming body and finishes its own future still keeps the scope open until the body ends or is dropped.

When the deadline passes before the response head is produced, the adapter answers `504 Gateway Timeout` itself and drops the handler's future. A deadline during a streaming body ends the stream.

### D6. The I/O seam

```rust
pub trait Listener: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;
    fn accept(&self) -> BoxFuture<'_, io::Result<(Self::Io, SocketAddr)>>;
    fn local_addr(&self) -> io::Result<SocketAddr>;
}
pub trait Connector: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;
    fn connect(&self, host: &str, port: u16) -> BoxFuture<'static, io::Result<Self::Io>>;
}
```

`futures_io` is the byte-stream contract. `accept(&self)` lets several accept loops share a listener. TLS is staged: a `TlsListener<L>` and `TlsConnector<C>` over `futures-rustls`, wrapping `L::Io` and `C::Io`, is the decided shape, and is built with the first consumer that needs direct TLS (A2A behind a load balancer or on Lambda does not). The gap is recorded in the status document.

### D7. The hyper server adapter

`turul_http::hyper::Server::bind(listener, handler, config, runtime)` returns a `Server` that serves until `shutdown`.

- HTTP/1.1 through `hyper::server::conn::http1::Builder::serve_connection`, with the hyper `Service` written for `Handler`, hyper's `Timer` over `RuntimeHandle::sleep_until` and its tasks over `RuntimeHandle::spawn`. `Sleep` must be `Sync`, so the boxed sleep sits in `sync_wrapper::SyncFuture`. The I/O is `Listener::Io` behind a small safe bridge from `futures_io` to `hyper::rt::{Read, Write}` that reads through a scratch buffer, so `turul-http` needs no `unsafe`.
- One accept loop. Each connection runs as a task on a connection scope; each request gets a child `TaskScope` (D5). An `accept` error that is not fatal (file descriptors exhausted, a connection reset before accept) is logged to the configured sink and retried after a short delay; a fatal one ends the server with an error.
- `Config` carries `Limits` (D8), the request timeout, the HTTP/1 settings the tests need (keep-alive, header read timeout) and nothing more.
- `Server::shutdown(grace)`: stop accepting; for each connection call `Connection::graceful_shutdown`, which lets hyper finish the request in flight and close; wait up to `grace` for the connection tasks to end (the server counts them and an `event-listener` signals the last); then cancel the server scope, which closes every request scope and drops the connections. A request that finishes within the grace period completes normally. The server tracks its own connections because `hyper-util`'s helper is outside the dependency rule (Context).
- `Server::local_addr()` for tests that bind to port 0.

### D8. Limits

`Limits { max_header_bytes, max_headers, max_body_bytes, max_sse_event_bytes }` lives in `turul_http::limits` with defaults (64 KiB, 100, 8 MiB, 64 KiB). The hyper adapter configures hyper's header limits from it; `Body::collect` and `Body::limited` take the body limit from it; the SSE encoder takes the event limit. A request over a header limit is answered by hyper with `431`; over the body limit, `413` from whoever collects the body. The same `Limits` applies on every host adapter.

### D9. The hyper client adapter

`turul_http::hyper::Client::new(connector, runtime, config)` implements `HttpClient` on `hyper::client::conn::http1`: it connects through `Connector`, runs hyper's connection task on the runtime, and keeps idle connections in a small pool keyed by scheme, host and port. A pooled sender is reused only when `ready()` says the connection is open; the pool has a per-authority limit and an idle timeout, evicted on use and by a sweep on the runtime's clock. `hyper-util`'s client is outside the dependency rule (Context), so the pool is ours: about a hundred lines, tested against a server that counts accepts. The `Timer` is that of D7.

`HttpClient::send(req, SendOptions) -> Result<Response<Body>, HttpError>`. `SendOptions { deadline: Option<Instant>, cancel: Option<CancellationToken> }`. The deadline covers connecting and the response head; a body deadline is the caller's (`Body::limited` and a timeout). A cancelled token or a passed deadline drops the request future, which closes or recycles the connection. `HttpError` (thiserror): `Connect`, `Timeout`, `Cancelled`, `Protocol`, `Body`, `InvalidRequest`. Redirects are not followed, and proxies are not used: callers that want either build them over the contract.

### D10. SSE

`turul-sse` has three parts.

- **Event and encoder.** `Event { id, event, data, retry }`, `Event::encode(&self, limit) -> Result<Bytes, EncodeError>`: fields per the WHATWG specification, `data` split on every line terminator, a comment line for keep-alives, `EncodeError::TooLarge` past `max_sse_event_bytes`, and no field value that contains a newline in `id` or `event` (rejected).
- **Decoder.** An io-free `Decoder::push(&mut self, Bytes) -> impl Iterator<Item = Event>` that accepts chunks split anywhere, including inside a line terminator or a UTF-8 sequence, strips one leading BOM, handles CR, LF and CRLF, ignores comments, and returns `retry` and `id` as fields. It is the decoder of turul-a2a-client's `sse.rs`, re-derived against the specification's grammar and its test strings, and tested with a property test that any split of any valid stream decodes to the same events.
- **`EventStream`.** `EventStream::new(runtime, config) -> (EventSender, Body)`. `EventSender::send(Event).await` encodes and writes to a bounded `Body::channel`. Keep-alive comments go out every `keep_alive` interval while the stream is idle, sent by a task on the request scope. A send that cannot complete within `send_grace` (the buffer stayed full, the client is behind) fails with `SendError::SlowClient` and closes the body, which ends the response and so the request scope (D5). `EventSender::closed()` completes when the client goes away.

### D11. HTTP conformance, parameterised by backend

`turul_http::conformance` (feature `conformance`) holds a table of checks like `turul_rt::conformance::CHECKS`, each taking a `Backend` fixture `(RuntimeHandle, Listener, Connector)`: request and response; echo of a body larger than the channel capacity (back-pressure); streaming in both directions; SSE end to end including keep-alive; client disconnect cancelling the request scope; slow-client disconnect after grace; deadline answered with 504; graceful shutdown with requests in flight; body and header limits; many concurrent connections; the pooled client reusing a connection. `turul-http`'s tests run it on the tokio backend; `turul-rt-native` runs the same table on its own sockets. No check is written twice.

## Consequences

Good:

- A handler is a plain async function of `(Request<Body>, RequestContext)` with no socket, tokio or hyper type; the same handler is served by the Lambda, Workers and wasi:http adapters that follow.
- Disconnect, deadline and shutdown all end in one mechanism: closing the request scope.
- The native backend inherits the transport by implementing two socket types.

Drawbacks and risks:

- `turul-http` re-exports `http` and `bytes`, so a major version of either is a major version of `turul-http`.
- hyper's tokio `sync` dependency stays in every native build (allowlisted, ADR-001).
- The tokio backend's `net` module and the native one must behave alike on edge cases (half-close, reset); the conformance table is the test of that.
- The pool and the graceful-shutdown tracker are ours, where `hyper-util` offers both: the price of keeping to ADR-001's tokio rule. If the rule is relaxed (D1a), they can be replaced behind `Server` and `Client` without a contract change.
- HTTP/2, TLS, a connection cap and proxy support are not built (D1a, D6, D7, D9).

## Confirmation

| Decision | Confirmed by |
| --- | --- |
| D3 | Unit tests per `Body` constructor; back-pressure test (`send` blocks at capacity); `collect` stops at the limit; a body dropped by the consumer completes `closed()` |
| D4, D5 | Conformance: the request scope is cancelled on client disconnect, on deadline and on shutdown grace; a task spawned in it is dropped each time |
| D6 | Socket types pass the same conformance table; `scripts/check-tokio.sh` shows no tokio path from `turul-http` or `turul-sse` without `rt-tokio` |
| D1a, D1 | `scripts/check-tokio.sh` and `cargo deny` pass with `turul-http` features `hyper` and `rt-tokio` on: tokio resolves with `sync` only outside `turul-rt-tokio` |
| D7 | Graceful shutdown with a request in flight completes it; with grace 0 cancels it; accept errors retried |
| D8 | Header, body and event limits each have a test at the boundary and one past it |
| D9 | The pool reuses a connection (the server counts accepts), drops one the server closed, and honours the per-authority limit and the idle timeout; deadline and cancellation abort a stalled request |
| D10 | Spec fixtures for the encoder and decoder; a property test over chunk splits; keep-alive timing on the paused clock; slow-client disconnect |
| D11 | The table runs on both tokio flavours; on native when it lands |
| Dependencies | `cargo deny`, `scripts/check-tokio.sh`, `cargo +1.94 check`, wasm32 checks for the io-free parts of both crates |

Owners (one definition each; no wire or persisted artifact, so no schema digest applies):

| Concept | Owning symbol | Crate |
| --- | --- | --- |
| Message body | `Body`, `BodySender`, `BodyError` | `turul-http` |
| Server contract | `Handler`, `RequestContext`, `RequestId` | `turul-http` |
| Client contract | `HttpClient`, `SendOptions`, `HttpError` | `turul-http` |
| Limits | `Limits` | `turul-http` |
| I/O seam | `Listener`, `Connector` | `turul-http` |
| Native serving and client | `hyper::Server`, `hyper::Client` | `turul-http` (feature `hyper`) |
| Connection tracking and pooling | inside `hyper::Server` and `hyper::Client` | `turul-http` (feature `hyper`) |
| SSE format | `Event`, `Decoder` | `turul-sse` |
| SSE streams | `EventStream`, `EventSender` | `turul-sse` |
| Transport conformance | `conformance::CHECKS` | `turul-http` (feature `conformance`) |
| Sockets | `net::TcpListener`, `net::TcpStream` | each backend crate |

## Revision log

| Date | Change |
| --- | --- |
| 2026-12-20 | Proposed |
