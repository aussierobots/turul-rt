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
5. Parsing, TLS and cryptography come from maintained crates; safe Rust only in `turul-http` and `turul-sse` (ADR-001).
6. One conformance suite for HTTP, parameterised by backend, so the native backend is judged by the tests the tokio backend passes.
7. Minimum code: nothing is built that no test or consumer needs yet.

## Considered options for the I/O seam

| Option | Verdict |
| --- | --- |
| A. I/O traits in `turul-rt` (`turul_rt::net`) | Contradicts ADR-001's "No I/O" in the 1.0 surface; a stable runtime contract would carry sockets that three of five hosts lack |
| B. Hyper's own `rt::{Read, Write}` as the seam | Backends would depend on hyper; the native sockets and `futures-rustls` do not speak it |
| C. `tokio::io` traits | A tokio type in a public API (criterion 1) |
| D. `futures_io::{AsyncRead, AsyncWrite}` as the byte stream, with `Listener` and `Connector` traits in `turul-http`, and concrete socket types in each backend crate | **Chosen.** One seam that `futures-rustls`, `async-io` and the tokio socket wrapper (written by hand over `tokio::io::ReadBuf`; `tokio-util`'s `compat` is allowed only as a dev-dependency) all meet; no backend depends on `turul-http`; wasm hosts simply have no `Listener` |

## Decision outcome

### D1. Crates, features and what each depends on

- `turul-http`: no dependency on hyper or any socket by default. Modules: `body`, `handler`, `client`, `limits`, `context`, `error`. Feature `hyper` adds `turul_http::hyper` (the server and client adapters). Features `rt-tokio` and `rt-native` implement `Listener` and `Connector` for the socket types of `turul-rt-tokio` and `turul-rt-native`. Dependencies: `turul-rt`, `http`, `http-body`, `bytes`, `futures-io`, `thiserror`; `hyper` (features `http1`, `server`, `client`) and `sync_wrapper` only under `hyper`. There is no `hyper-util` and no `h2`. `forbid(unsafe_code)`.
- `turul-sse`: the encoder and the io-free decoder depend on `bytes` only. The glue that writes events into an HTTP body (`EventStream`) sits behind the feature `stream`, which depends on `turul-http`; the io-free part builds on wasm32. `forbid(unsafe_code)`.
- `turul-rt-tokio` gains a `net` module: `TcpListener` and `TcpStream` that wrap tokio's and implement `futures_io::{AsyncRead, AsyncWrite}`. The tokio types stay private. `turul-rt-native` offers the same names on `async-io` when it exists.
- `cargo deny` keeps tokio behind its wrapper list; `hyper` is already allowlisted and nothing is added. `scripts/check-tokio.sh` extends to `turul-http` and `turul-sse` with `--features hyper,rt-tokio` (the default features check nothing): without `rt-tokio`, tokio is reached only through hyper and with `sync` only. The `hyper` feature does not build on wasm32, where `Sleep` is not `Send`.

### D1a. HTTP/2 is future work

ADR-001 lists HTTP/1.1 and HTTP/2 for the native server. HTTP/2 needs `hyper/http2`, hence `h2`, hence tokio's `io-util` and `tokio-util` (see Context), which the tokio rule of ADR-001 does not allow outside `turul-rt-tokio`.

The maintainer's decision: the native server and client are HTTP/1.1 until after the park of this work, and criterion 2 ("`sync` only") is not relaxed. HTTP/1.1 carries SSE and everything the two protocols need, and every current deployment has a front end (a load balancer, API Gateway, a CDN) that terminates HTTP/2.

Future work, in order of preference, each a separate slice that amends this ADR when it lands:

1. A tokio-free HTTP/2 path: an HTTP/2 implementation that does not depend on tokio, behind its own feature, driven over the `futures-io` seam of D6. None is chosen or evaluated here; Turul writes no HTTP/2 framing of its own (ADR-001, HTTP rule 1).
2. HTTP/2 under `rt-tokio`: `hyper/http2` and `h2` behind a feature that implies `rt-tokio`, so tokio's runtime features are enabled only where the application has already chosen the tokio backend. `deny.toml` then allowlists `h2` and `tokio-util` as dependents of `turul-http` under that feature only.

### D2. Message types

Requests and responses are `http::Request<Body>` and `http::Response<Body>`; `turul-http` re-exports `http` and `bytes` so that consumers name one version. Method, URI, headers and status are `http`'s types.

### D3. `Body`

`Body` implements `http_body::Body<Data = Bytes>` and is built three ways: empty, full (`Bytes`, `String`, `&'static str`, `Vec<u8>`), and streaming. Streaming is either a bounded channel, `Body::channel(capacity, max_frame_bytes) -> (BodySender, Body)`, or any `http_body::Body` wrapped (`Body::wrap`). Properties:

- Capacity counts frames and a frame is at most `Limits::max_frame_bytes` (64 KiB by default; `send` splits larger `Bytes`), so a channel holds at most `capacity × max_frame_bytes`.
- Demand-driven: a channel body is polled only when the host can accept bytes; `BodySender::send(frame).await` waits while the channel holds `capacity` frames, so back-pressure reaches the producer. Capacity counts frames, and a frame is at most one `Bytes`.
- `BodySender::closed()` completes when the consumer drops the body (the client went away, or the host stopped reading); `send` then fails with `Disconnected`. A producer that watches it stops work at once.
- `Body::collect(limit)` reads a body to the end and fails with `BodyError::TooLarge` as soon as the running total passes `limit`, without buffering the rest. `Body::limited(limit)` applies the same cut to a streamed body.
- Trailers pass through as frames.
- The error type is `BodyError` (thiserror): `TooLarge`, `Disconnected`, `ProducerPanicked` (the task producing the body panicked), `Source` (the wrapped body's error, boxed, `Send + Sync`). A producer's failure is never read as the end of the body, however it races a poll.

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
| `spawn`, `cancelled()` | The adapter owns the request's `TaskScope`, and `RequestContext` lends it: `cx.spawn(future)` spawns a task on it, and `cx.cancelled()` completes when the request is cancelled. The context holds no owning scope, so a handler that returns while its tasks (a producer feeding a streaming body) run does not cancel them |
| `shutdown()` | A child of the server's shutdown token, one per request: cancelled when the server begins shutting down (level-triggered: a request that starts after it sees it cancelled). Long-lived streams watch it and end cleanly. Cancelling it ends only what watches it; the server is unaffected (`a_handler_cannot_cancel_the_servers_shutdown`) |
| `deadline` | `Option<Instant>` on the runtime's clock: the server's request timeout applied to the request start. It bounds the time until the response head is produced; a streaming body is not subject to it |
| `remote_addr` | `Option<SocketAddr>` |

The principal, tenant and host capabilities that ADR-001 lists are not built: ADR-004 and ADR-005 own them and no consumer exists yet. `#[non_exhaustive]` lets them arrive without a breaking change.

### D5. Disconnect, deadline and what ends a request

The request scope, which the adapter owns, is cancelled when the first of these happens: the handler's future and the response body have both been dropped (the host stopped serving the request, which hyper does when the client's connection closes or the stream is reset); the deadline passes; or the server's grace period for shutdown expires. The adapter holds a guard in the service future and another in the response body, and the scope closes when the last one drops. A handler that returns a streaming body and finishes its own future still keeps the scope open until the body ends or is dropped.

When the deadline passes before the response head is produced, the adapter answers `503 Service Unavailable` itself and drops the handler's future. A streaming body has no deadline; the handler ends it, or the client or shutdown does.

Disconnect is seen only while hyper is reading or writing the connection. Not detected until the handler or the deadline ends the request: a pipelined request already buffered behind the one being handled; a request body the handler has not read once hyper's body buffer is full. A client that half-closes after sending is treated as gone (hyper's default). The conformance table lists the detected cases by name and tests each.

Expected behaviour, each case a named check of the conformance table:

| The client goes away | Expected | Check |
| --- | --- | --- |
| before any byte, or part-way through a head | no handler starts; nothing is left behind; shutdown returns at once | `disconnect_before_dispatch` |
| at the instant a complete request arrives | the handler may or may not start: hyper reads the request and, in the same dispatcher step, looks for the end of the stream, and ends the connection before it polls the handler if the end is already there (`proto/h1/dispatch.rs`, `poll_loop`, with `mid_message_detect_eof` in `conn.rs`, hyper 1.13.1). If it starts it is dropped. This is the half-close rule above | `request_and_close_arrive_together` |
| while the handler runs | the handler's future is dropped; other requests are unaffected; the clients hold their connections until every handler has started, so the disconnect always lands during execution | `disconnect_during_handler` |
| while the handler runs and has spawned tasks on the request scope | those tasks are dropped with it | `disconnect_cancels_the_request` |
| part-way through a request body | the handler ends and never sees the truncated body as a complete one | `disconnect_during_request_body` |
| while a response streams | the producer's `send` fails, so it ends; the stream stops growing at once (that the scope cancels tasks that wait elsewhere is the row above) | `disconnect_during_response_stream` |

The transport cancels the request scope and nothing else. A task that the handler starts with `RuntimeHandle::spawn`, outside the request scope (an accepted durable task, for example), keeps running after the client has gone: ending durable work is a protocol decision (an A2A cancel, an MCP `tasks/cancel`) and never a consequence of a disconnect (`disconnect_leaves_work_outside_the_request_running`). `RequestContext::spawn` is the only way the transport ties a task's life to the client.

A handler that panics is contained. While the response head is unsent, whether the panic is in the call of `Handler::handle` or in a poll of the future it returns, the adapter drops the future, which closes the request scope, and answers `500 Internal Server Error`; the connection and the server carry on (`handler_panic_answers_500_and_the_server_keeps_serving`). A panic once the head is with hyper, in the response body, cannot be answered: the panic is caught at the connection task (ADR-002), the connection closes, the client sees a response that does not end, and no other connection is affected (`panic_after_the_head_is_sent_ends_only_that_connection`). A producer task that panics fails its body: its `BodySender` is dropped while the thread unwinds, which does what `fail` does with `BodyError::ProducerPanicked`, so the response ends without its terminating chunk and the client sees an error, never a finished stream (`panic_after_the_head_is_sent_ends_only_that_connection`, `a_sender_dropped_by_a_panic_fails_the_body_and_any_other_drop_ends_it`). A sender dropped any other way, by returning or by cancellation, ends the body as a finished one.

Differences between the native and tokio backends that a caller can see: none in these checks. The designs differ in three places: a host name is resolved on a thread per lookup on native and on tokio's blocking pool on tokio (an IP literal is not resolved on either); a current-thread native runtime runs tasks only while a thread is inside `block_on`; and timer precision comes from `async-io` on native and tokio's timer wheel on tokio, which `timer_accuracy` in the benchmarks measures.

### D6. The I/O seam

```rust
pub trait Listener: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;
    fn accept(&self) -> BoxFuture<'_, io::Result<(Self::Io, SocketAddr)>>;
    fn local_addr(&self) -> io::Result<SocketAddr>;
}
pub trait Connector: MaybeSend + MaybeSync + 'static {
    type Io: AsyncRead + AsyncWrite + Unpin + MaybeSend + 'static;
    fn connect(&self, uri: &Uri) -> BoxFuture<'static, io::Result<Self::Io>>;
}
```

`futures_io` is the byte-stream contract. `accept(&self)` lets several accept loops share a listener. TLS is staged: a `TlsListener<L>` and `TlsConnector<C>` over `futures-rustls`, wrapping `L::Io` and `C::Io`, is the decided shape, and is built with the first consumer that needs direct TLS (A2A behind a load balancer or on Lambda does not). The gap is recorded in the status document.

### D7. The hyper server adapter

`turul_http::hyper::Server::bind(listener, handler, config, runtime)` returns a `Server` that serves until `shutdown`.

- HTTP/1.1 through `hyper::server::conn::http1::Builder::serve_connection`, with the hyper `Service` written for `Handler`, hyper's `Timer` over `RuntimeHandle::sleep_until` (HTTP/1 takes no executor; the timer is required because the header read timeout is on by default). `Sleep` must be `Sync`, so the boxed sleep sits in `sync_wrapper::SyncFuture`. The I/O is `Listener::Io` behind a small safe bridge from `futures_io` to `hyper::rt::{Read, Write}` that reads through a scratch buffer, so `turul-http` needs no `unsafe`.
- One accept loop. Each connection runs as a task on a connection scope; each request gets a child `TaskScope` (D5). An `accept` error of kind `ConnectionAborted`, `ConnectionReset`, `Interrupted`, `WouldBlock` or `TimedOut`, or a file-descriptor limit, is retried after a short delay; any other ends the server with that error. Nothing is logged: no sink exists yet, and `tracing` arrives with the cross-cutting work.
- `Config` carries `Limits` (D8), the request timeout, the HTTP/1 settings the tests need (keep-alive, header read timeout) and `max_connections`, 1,024 by default, `None` for no cap, `Some(0)` to serve none. A connection that arrives at the cap is accepted and closed at once, so its client sees a close, not a `503`; rejected connections are not counted, and a place freed by a closing connection is taken again (`connection_cap_rejects_the_excess_and_recovers`). The default is a chosen figure, not a measured one (each connection holds up to 64 KiB of scratch buffer, at most 64 MiB at the cap, besides hyper's buffers), and the cap is not a descriptor limit: the process's limit must be above it. The edges are checked: a cap of one serves one connection, zero none, `None` all (`connection_cap_boundaries`).
- `Server::failed` and `Server::shutdown` read the accept loop's result once between them, so shutdown after a failed accept returns (`shutdown_after_a_failed_accept_returns`). `Server::shutdown(grace)`: stop accepting; cancel the shutdown token (each connection task selects on it and calls `Connection::graceful_shutdown`, which must run inside that task; a connection accepted as shutdown begins sees the token already cancelled), which lets hyper finish the request in flight and close; wait up to `grace` for the connection tasks to end (the server counts them and an `event-listener` signals the last. Open streams end through `cx.shutdown()` at once, so they do not hold the grace period); then cancel the server scope, which closes every request scope and drops the connections. A request that finishes within the grace period completes normally. The server tracks its own connections because `hyper-util`'s helper is outside the dependency rule (Context).
- `Server::local_addr()` for tests that bind to port 0.

### D8. Limits

`Limits { max_header_bytes, max_headers, max_body_bytes, max_frame_bytes, max_sse_event_bytes }` lives in `turul_http::limits` with defaults (64 KiB, 100, 8 MiB, 64 KiB). The hyper adapter configures hyper's header limits from it; `Body::collect` and `Body::limited` take the body limit from it; the SSE encoder takes the event limit. A request over a header limit is answered by hyper with `431`. The adapter wraps every incoming body in `Body::limited`, so a handler that streams the body is cut too, and answers `413` before dispatch when `Content-Length` is over the limit. The same `Limits` applies on every host adapter.

### D9. The hyper client adapter

`turul_http::hyper::Client::new(connector, runtime, config)` implements `HttpClient` on `hyper::client::conn::http1`: it connects through `Connector`, runs hyper's connection task on the runtime, and keeps idle connections in a small pool keyed by scheme, host and port. A pooled sender is reused only when `ready()` says the connection is open; the pool has a per-authority limit and an idle timeout, evicted when checked out and, for every authority, when any connection is released, on the runtime's clock; an authority left with nothing at that release is removed (a checkout can leave an empty key until the next release). A response that says `Connection: close` keeps its connection until its body has been read to the end, and is then closed and not pooled. `hyper-util`'s client is outside the dependency rule (Context), so the pool is ours: about a hundred lines, tested against a server that counts accepts. The `Timer` is that of D7.

`HttpClient::send(req, SendOptions) -> Result<Response<Body>, HttpError>`. `SendOptions { deadline: Option<Instant>, cancel: Option<CancellationToken> }`. The deadline covers connecting and the response head; a body deadline is the caller's (`Body::limited` and a timeout). A cancelled token or a passed deadline drops the request future, which closes that connection: after a drop mid-flight an HTTP/1 connection is in an unknown state. A connection returns to the pool only once the response body has reached its end. `ready()` is a hint, so a reused connection may turn out stale; the client retries on a fresh connection only when hyper hands the request back unsent (`try_send_request` and `TrySendError::take_message`), never otherwise, so a non-idempotent POST is not sent twice. A sender serves one request at a time: no pipelining. `HttpError` (thiserror): `Connect`, `Timeout`, `Cancelled`, `Protocol`, `Body`, `InvalidRequest`. Redirects are not followed, and proxies are not used: callers that want either build them over the contract.

### D10. SSE

SSE is the framing of a streamed HTTP response; it is not a transport. The `Decoder` reads the chunks of any response body, for a POST or a GET, and nothing here uses the browser `EventSource` API. Which protocol flows, headers and cancellation rules ride on a stream belongs to the framework (ADR-001, Transport rule 5).

`turul-sse` has three parts.

- **Event and encoder.** `Event { id, event, data, retry }`, `Event::encode(&self, limit) -> Result<Bytes, EncodeError>`: fields per the WHATWG specification, `data` split on every line terminator, a comment line for keep-alives, `EncodeError::TooLarge` past `max_sse_event_bytes`, and `id` with NUL, or `id` or `event` with CR or LF, rejected.
- **Decoder.** An io-free `Decoder::push(&mut self, Bytes) -> impl Iterator<Item = Item>`, where `Item` is `Event(Event)` or `Retry(u64)`, and the decoder keeps `last_event_id` across events as the specification does (a block with only an `id` sets it and dispatches nothing). It accepts chunks split anywhere, including inside a line terminator or a UTF-8 sequence, strips one leading BOM, handles CR, LF and CRLF, ignores comments, ignores an `id` containing NUL, counts `retry` only when it is all ASCII digits, and dispatches nothing for an empty data buffer. A lone CR inside `data` comes back as LF. It is the decoder of turul-a2a-client's `sse.rs`, re-derived against the specification's grammar and its test strings, and tested with a property test that any split of any valid stream decodes to the same events.
- **`EventStream`.** `EventStream::channel(config) -> (EventSender, Body)`. `EventSender::send(Event).await` encodes and writes to a bounded `Body::channel`. The body produces keep-alive comments itself, in its poll, whenever it has been idle for `keep_alive`: no task and no scope is needed, and it stays demand-driven. The stream also ends when `cx.shutdown()` is cancelled. A send that cannot complete within `send_grace` (the buffer stayed full, the client is behind) fails with `SendError::SlowClient`, and the body then yields an error frame, so hyper aborts the connection rather than writing a clean end into a full window (hyper has no write timeout) and the client can tell a cut from a finished stream. `EventSender::closed()` completes when the client goes away.

### D11. HTTP conformance, parameterised by backend

`turul_http::conformance` (feature `conformance`) holds a table of checks like `turul_rt::conformance::CHECKS`, each taking a `Backend` fixture `(RuntimeHandle, Listener, Connector)`: request and response; echo of a body larger than the channel capacity (back-pressure); streaming in both directions; SSE end to end including keep-alive; client disconnect cancelling the request scope; slow-client disconnect after grace; deadline answered with 503; a task spawned on the request scope surviving the handler's return of a streaming body; disconnect detected while writing a stream and while the handler awaits (and the undetected cases named in D5 shown to end at the deadline); graceful shutdown with requests in flight; body and header limits; many concurrent connections; the pooled client reusing a connection. `turul-http/tests/tokio_conformance.rs` and `native_conformance.rs` run the same table on each backend's own sockets, on both scheduler flavours. No check is written twice.

## As built, and known gaps

Where the code differs from the decisions above, or is not yet covered. Each is a defect to close or a decision to take, not a settled design.

Built shape that differs from the text above:

- `Body::channel(capacity, max_frame_bytes)` takes the frame limit; `Decoder::push` returns `Result<Vec<Item>, DecodeError>` (`Decoder::with_limit` bounds a line and the data of one event; `Decoder::new` bounds both at `Decoder::DEFAULT_LIMIT`, 1 MiB (larger than the encoder's 64 KiB because a client reads events from servers whose limits are not ours; chosen, not measured), and `usize::MAX` leaves a decoder unbounded, for trusted streams. A line is counted with its field name, the data of an event as delivered; exactly the limit is accepted and one more byte is refused, a stream is accepted or refused the same way however it is chunked, and the total over many events is not limited (`the_limit_applies_to_each_line_and_event_however_the_stream_is_chunked`); each byte is scanned once however the chunks fall; the limit bounds what the decoder keeps, so it holds at most four limits (a partial line, the data of the event, its type and the last event id, each bounded) plus the chunk being pushed, which the caller bounds (a pushed chunk is copied once before it is scanned), `a_large_event_fed_one_byte_at_a_time_decodes_in_linear_time`); `EventStream::channel(config, shutdown)` returns `(EventSender, Body)`, takes the shutdown token and ends the body when it is cancelled, dropping events still queued; `EventSender::send(&Event)`.
- Keep-alive is `Body::heartbeat`, a general body combinator, which `EventStream` applies. `Body::until` ends a body when a token is cancelled. `Body::failure_signal` and `BodySender::fail` are the slow-client cut between the crates: `fail` ends the body with an error ahead of queued frames and cancels the signal, and the adapter then drops the connection. Also public: `BodySender::{send_trailers, is_closed}`, `Server::failed`, `Client::idle_connections`, `turul_sse::encode_comment`.
- `turul-rt` gains `ScopeHandle` (D4), `RuntimeHandle::timeout` and `Elapsed`; ADR-002 records them.
- `TokioConnector` (feature `rt-tokio`) is a connector over `turul_rt_tokio::net`. `conformance::{Transport, RawIo, TokioTransport, within}` are the fixture; a backend implements `Transport` (serve, client, connect), not a `(RuntimeHandle, Listener, Connector)` triple.
- `turul-http` also depends on `async-channel`, `futures-core` and (hyper adapter) `event-listener`; `turul-sse`'s `stream` feature depends on `turul-http` and `turul-rt`.
- Request scopes are children of the server scope, not of a per-connection scope; dropping the connection drops its request guards, so behaviour matches.
- The pool evicts connections that are closed or past their idle timeout, for every authority, whenever a connection is released, and removes an authority left empty. With no release, idle connections stay until their server closes them. The scan visits every idle connection, so a release costs time in proportion to the connections held.

Known gaps:

- The conformance table does not hold the SSE checks (they run in `turul-sse/tests/stream.rs` on both backends), and has no check for: the undetected-disconnect cases ending at the deadline, accept-error retry, shutdown with a zero grace, the stale-pooled-connection retry of an unsent request (the branch where `try_send_request` returns the unsent message), and the server closing an idle pooled connection. The pool's limit, idle-timeout and return-to-pool tests (`turul-http/tests/client.rs`) run on the tokio backend only; on native the pool is covered by `pool_reuses_connections` alone.
- A producer that fails other than by panicking, and wants its client to see an error, must call `fail`; a producer that returns ends the body cleanly.
- With `max_sse_event_bytes` above `max_frame_bytes`, an event is split into several frames, and a keep-alive can land between them. The defaults are equal.
- Outside a runtime, `EventSender::send` waits with no grace and the heartbeat never fires.
- `Body::limited` still passes trailers after the limit is hit. `turul-http` limits the head and body; `max_headers` and the head limit have no at-the-limit test.
- The accept loop's retry list names raw OS errors 23 and 24, which are Unix numbers, and also retries `WouldBlock` and `TimedOut`, which D7 does not list.
- Open scalability concern: each request's shutdown token is a child of the server's, and `child_token` removes dead children from the parent's list on every call, under one mutex, so the cost of a request grows with the requests in flight on the server at that moment. A request makes two such children (its scope and its shutdown token). `benchmarks/concurrency` measures 100 to 1,000 active requests with both children, with the shutdown child removed and with pruning removed from every child: no difference in requests a second or p99 up to 1,000 active requests on 4 workers. The cost per call is linear in live children (about 1.1 to 1.2 microseconds under the mutex at 1,000), so it would show at a request rate near 0.83 to 0.92 million a second; nothing measures that.
- A `RuntimeHandle` that outlives its tokio runtime panics when it sleeps, where one that outlives a native runtime still works, because the `async-io` reactor belongs to the process. Spawning through either ends cancelled.
- Each connection holds a scratch buffer of up to 64 KiB for the bridge from `futures_io` to hyper, besides hyper's own buffer, and a read is copied once.
- Three hand-written concurrent protocols have no loom model: the server's connection count and the event that wakes `shutdown` (`hyper/server.rs`), the order of the failure path of a `Body` channel (mutex, token cancel, channel close), and the pool. Their tests are the conformance table and the soak.
- Four places select between two futures (`hyper/race.rs`, `RuntimeHandle::timeout`, the client's deadline-or-cancel poll, `Body::until`), and the conformance and SSE tests each have a `raw_write`.

## Open questions for the maintainer

These are not decided here. (HTTP/2 is decided: D1a.)

1. TLS (D6): ADR-001 lists rustls on the native server; it is staged until a consumer needs direct TLS. Is that acceptable?

## Consequences

Good:

- A handler is a plain async function of `(Request<Body>, RequestContext)` with no socket, tokio or hyper type; the same handler is served by the Lambda, Workers and wasi:http adapters that follow.
- Disconnect, deadline and shutdown all end in one mechanism: closing the request scope.
- The native backend inherits the transport by implementing two socket types.

Drawbacks and risks:

- `turul-http` re-exports `http` and `bytes`, so a major version of either is a major version of `turul-http`.
- hyper's tokio `sync` dependency stays in every native build (allowlisted, ADR-001).
- The tokio backend's `net` module and the native one must behave alike on edge cases (half-close, reset); the conformance table is the test of that.
- The pool and the graceful-shutdown tracker are ours, where `hyper-util` offers both: the price of keeping to ADR-001's tokio rule. If HTTP/2 under `rt-tokio` lands (D1a), they can be replaced behind `Server` and `Client` without a contract change.
- HTTP/2, TLS and proxy support are not built (D1a, D6, D9).

## Confirmation

| Decision | Confirmed by |
| --- | --- |
| D3 | Unit tests per `Body` constructor; a producer panic fails the body and a failure racing a poll is never read as the end (`a_sender_dropped_by_a_panic_fails_the_body_and_any_other_drop_ends_it`, `a_failure_racing_a_poll_is_never_read_as_the_end_of_the_body`); back-pressure test (`send` blocks at capacity); `collect` stops at the limit; a body dropped by the consumer completes `closed()` |
| D4, D5 | Conformance: the request scope is cancelled on client disconnect (the checks of D5), on deadline and on shutdown grace; a task spawned in it is dropped each time; work outside the scope is not cancelled; a panic is answered `500` before the head and isolated after it; a handler cancelling its shutdown token stops nothing else |
| D6 | Socket types pass the same conformance table; `scripts/check-tokio.sh` shows tokio reached only through hyper, `sync` only, without `rt-tokio` |
| D1a, D1 | `scripts/check-tokio.sh` and `cargo deny` pass with `turul-http` features `hyper` and `rt-tokio` on: tokio resolves with `sync` only outside `turul-rt-tokio` |
| D7 | Graceful shutdown with a request in flight completes it; grace expiry cancels what is left (`shutdown_grace_expiry_cancels_what_is_left`); the listener is closed when `shutdown` returns (`shutdown_closes_the_listener`); the cap rejects the excess, leaves served connections alone and recovers (`connection_cap_rejects_the_excess_and_recovers`, `connection_cap_boundaries`); shutdown after a failed accept returns (`shutdown_after_a_failed_accept_returns`). Not tested: a grace of zero, the accept retry (known gaps) |
| D8 | Body: at the limit and one past, declared and streamed (`body_and_header_limits`); head: one past, answered `431`; event: at the limit and one past (`format.rs`). Not tested: the head at its limit, `max_headers` (known gaps) |
| D9 | A closing response is read whole before the connection goes (`client_reads_the_whole_body_of_a_closing_response`); an idle connection to an authority not visited again is dropped (`an_idle_connection_to_an_authority_not_visited_again_is_dropped`); the pool reuses a connection (the server counts accepts), drops one the server closed, and honours the per-authority limit and the idle timeout; deadline and cancellation abort a stalled request |
| D10 | Spec fixtures for the encoder and decoder; a property test over chunk splits; one-byte fragments of a half-megabyte event decode in linear time, large events decode the same under any fragmentation, an unfinished line is cut at the limit however it is fragmented, and the default decoder is bounded (`format.rs`); keep-alive on a real timer (`an_idle_stream_sends_keep_alive_comments` on both backends; `Body::heartbeat` unit tests in `body.rs`); slow-client disconnect (`a_client_that_stops_reading_is_cut_off_and_sees_an_error_not_a_clean_end`) |
| D11 | The table runs on both flavours of the tokio backend and of the native backend (`tokio_conformance.rs`, `native_conformance.rs`) |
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
| 2026-12-20 | Proposed. Reviewed by a separate Opus pass; request scope ownership, disconnect limits, shutdown signal, slow-client cut, pool rules, body limits, SSE decoder items and dependency checks corrected |
| 2026-12-20 | Opus review of the built code: the as-built shape and the known gaps are recorded; fixed in code: an accept no longer fails on a `set_nodelay` error, `Host` no longer carries credentials, IPv6 literals connect, the decoder dispatches CR-only streams at once and has a memory bound, and `EventStream` ends on shutdown. |
| 2026-12-20 | D1a: the maintainer decided that native is HTTP/1.1 until after the park; HTTP/2 is recorded as future work, as a tokio-free path or under `rt-tokio`, and is no longer an open question. |
| 2026-12-20 | Unsafe policy of ADR-001 applied to driver 5. D5 records the expected behaviour for each way a client goes away, the rule that the transport cancels the request scope and nothing else, and the differences a caller can see between the backends; the disconnect checks (six, where there was one) and the Confirmation rows for D4, D5 and D11 follow. |
| 2026-12-20 | A handler panic is answered `500` while the head is unsent and isolated after it (D5); a handler gets a child of the shutdown token (D4); `Config::max_connections`, 1,024 by default (D7); the decoder scans each byte once and `Decoder::new` is bounded (D10). The two known gaps and the open question these close are removed. |
| 2026-12-20 | The decoder's limit is enforced per line and per event as each completes, so a stream is accepted or refused the same way however it is chunked; the cap's and the limit's defaults, rationale and edges are recorded (D7, D10); the producer-panic ending is recorded as a correctness issue to resolve before a framework adopts the transport, and the child token's pruning as an open scalability concern. |
| 2026-12-20 | A producer that panics fails its body (`BodyError::ProducerPanicked`), closing the correctness issue recorded above (D5). |
| 2026-12-20 | Independent review: `Server::failed` and `shutdown` read the accept result once (D7); a closing response is read whole (D9); a producer's failure racing a poll is not read as the end (D3); the pool prunes every authority on release and removes empty ones (D9, known gaps); D3 states the channel signature and `ProducerPanicked`; the decoder's memory bound is stated (D10). |
