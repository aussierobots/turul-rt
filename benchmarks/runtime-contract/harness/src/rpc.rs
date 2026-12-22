//! JSON-RPC workloads over `turul-rpc`, written once over the runtime trait of `sites`, so plain tokio and the turul-rt-core
//! backends run exactly the same code. Included by both harnesses. No socket is involved: these price the dispatch layer
//! and what the runtime adds to it.
//!
//! `rpc/<workload>`:
//!
//! - `unary`: requests served one after another in one task, each parsed, dispatched and serialised;
//! - `unary_context`: the same with a session context, parsed the way a server that needs one does it;
//! - `unary_per_request`: the same with a dispatcher built for each request, the parameters copied into a new map and
//!   the response turned into a value before it is serialised;
//! - `concurrent`: one task for each request, spawned by four tasks at once, as connections spawn them;
//! - `notify`: the same for notifications, which have no response;
//! - `batch`: one task for each batch of ten requests;
//! - `stream`: sixteen frames for each request, sent by one task through a channel to a second that serialises them, as a
//!   response stream is written;
//! - `cancel`: tasks whose handler never answers, cancelled once every one of them is inside it;
//! - `mixed/<load>`: the skewed open-loop load of `skew`, each request served through the dispatcher.

use std::collections::{HashMap, HashSet};
use std::future::{Future, pending, poll_fn};
use std::hint::black_box;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_core::Stream;
use serde_json::{Value, json};
use turul_rpc::r#async::ToJsonRpcError;
use turul_rpc::dispatch::parse_json_rpc_message;
use turul_rpc::error::JsonRpcErrorObject;
use turul_rpc::{
    JsonRpcDispatcher, JsonRpcFrame, JsonRpcHandler, JsonRpcMessage, JsonRpcRequest, RequestId,
    RequestParams, SessionContext, StreamingJsonRpcDispatcher, StreamingJsonRpcHandler,
};

use crate::sites::Rt;

const REQUESTS: usize = 1000;
const PRODUCERS: usize = 4;
const BATCH: usize = 10;
const STREAMS: usize = 100;
const FRAMES: u32 = 16;
const WARM: usize = 10;
const ROUNDS: usize = 60;
/// A counting allocator records a backtrace for every block, so a run that counts takes few rounds; the count is exact.
const COUNTED_ROUNDS: usize = 5;

const PARAMS: &str = r#"{"tenant":"acme","message":{"role":"user","messageId":"m-0001","parts":[{"kind":"text","text":"Summarise the quarterly report and list the three largest risks."}]},"configuration":{"acceptedOutputModes":["text/plain","application/json"],"historyLength":10}}"#;

/// What cancellation needs beyond spawning.
pub trait Cancel: Rt {
    /// A handle that stops its task.
    type Task: Send + 'static;

    fn start(&self, future: impl Future<Output = usize> + Send + 'static) -> Self::Task;

    /// Cancels every task and returns when each has stopped.
    fn cancel(tasks: Vec<Self::Task>) -> impl Future<Output = ()> + Send;
}

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("no method {0}")]
    Unknown(String),
}

impl ToJsonRpcError for RpcError {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        match self {
            Self::Unknown(method) => JsonRpcErrorObject::method_not_found(method),
        }
    }
}

/// Answers every method the workloads call.
struct Methods {
    /// Told each time a `wait` call is inside the handler.
    entered: Option<async_channel::Sender<()>>,
}

#[async_trait]
impl JsonRpcHandler for Methods {
    type Error = RpcError;

    async fn handle(
        &self,
        method: &str,
        params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<Value, RpcError> {
        match method {
            "echo" => Ok(serde_json::to_value(params).expect("parameters serialise")),
            "wait" => {
                if let Some(entered) = &self.entered {
                    entered.send(()).await.expect("the workload is listening");
                }
                Ok(pending().await)
            }
            other => Err(RpcError::Unknown(other.to_owned())),
        }
    }

    async fn handle_notification(
        &self,
        _method: &str,
        params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<(), RpcError> {
        black_box(params);
        Ok(())
    }
}

/// The frames of one streamed request: progress, then the result, the task yielding before each.
struct Frames {
    id: RequestId,
    sent: u32,
    yielded: bool,
}

impl Stream for Frames {
    type Item = Result<JsonRpcFrame, RpcError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.sent == FRAMES {
            return Poll::Ready(None);
        }
        if !self.yielded {
            self.yielded = true;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.yielded = false;
        self.sent += 1;
        let request_id = self.id.clone();
        Poll::Ready(Some(Ok(if self.sent == FRAMES {
            JsonRpcFrame::FinalResult {
                request_id,
                result: json!({ "state": "completed" }),
            }
        } else {
            JsonRpcFrame::Progress {
                request_id,
                progress: json!(self.sent),
                progress_token: None,
            }
        })))
    }
}

struct Streamer;

#[async_trait]
impl StreamingJsonRpcHandler for Streamer {
    type Error = RpcError;

    async fn handle_streaming(
        &self,
        _method: &str,
        _params: Option<RequestParams>,
        _session: Option<SessionContext>,
        id: RequestId,
    ) -> Pin<Box<dyn Stream<Item = Result<JsonRpcFrame, RpcError>> + Send>> {
        Box::pin(Frames {
            id,
            sent: 0,
            yielded: false,
        })
    }
}

fn request(method: &str) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":7,"method":"{method}","params":{PARAMS}}}"#)
}

fn dispatcher(entered: Option<async_channel::Sender<()>>) -> JsonRpcDispatcher<RpcError> {
    let mut dispatcher = JsonRpcDispatcher::new();
    dispatcher.register_methods(
        ["echo", "wait", "notify"].map(str::to_owned).to_vec(),
        Methods { entered },
    );
    dispatcher
}

/// Parses, dispatches and serialises one body, which may be a batch. Returns the response's length.
async fn serve(dispatcher: &JsonRpcDispatcher<RpcError>, body: &str) -> usize {
    dispatcher
        .handle_batch(body)
        .await
        .map_or(0, |response| response.len())
}

fn parsed(body: &str) -> JsonRpcRequest {
    match parse_json_rpc_message(body).expect("the body is valid") {
        JsonRpcMessage::Request(request) => request,
        JsonRpcMessage::Notification(_) => panic!("a request was expected"),
    }
}

fn session() -> SessionContext {
    SessionContext {
        session_id: String::new(),
        metadata: HashMap::new(),
        broadcaster: None,
        timestamp: 0,
        extensions: HashMap::from([
            ("tenant".to_owned(), Value::String("acme".to_owned())),
            ("owner".to_owned(), Value::String("user-1".to_owned())),
        ]),
    }
}

async fn serve_with_context(dispatcher: &JsonRpcDispatcher<RpcError>, body: &str) -> usize {
    let response = dispatcher
        .handle_request_with_context(parsed(body), session())
        .await;
    serde_json::to_string(&response)
        .expect("a response serialises")
        .len()
}

/// A request served by a dispatcher of its own, from a parsed value, with the parameters copied and the response turned
/// into a value before it is written.
async fn serve_per_request(body: &str) -> usize {
    let value: Value = serde_json::from_str(body).expect("the body is valid");
    let method = value["method"].as_str().expect("a method").to_owned();
    let params = value.get("params").cloned().expect("parameters");
    let map: HashMap<String, Value> = match &params {
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => HashMap::new(),
    };
    let request = JsonRpcRequest::new(
        RequestId::Number(7),
        method,
        Some(RequestParams::Object(map)),
    );
    let mut context = session();
    context.extensions.insert(
        "activatedExtensions".to_owned(),
        json!(HashSet::from(["urn:example:extension"])),
    );
    let mut dispatcher = JsonRpcDispatcher::<RpcError>::new();
    dispatcher.set_default_handler(Methods { entered: None });
    let response = dispatcher
        .handle_request_with_context(request, context)
        .await;
    let value = serde_json::to_value(&response).expect("a response serialises");
    serde_json::to_string(&value)
        .expect("a value serialises")
        .len()
}

/// One round of a workload: how many items of what kind, how long they took, and each one's latency if it was timed.
struct Round {
    items: usize,
    item: &'static str,
    elapsed: Duration,
    latencies: Vec<u32>,
}

fn micros(since: Instant) -> u32 {
    u32::try_from(since.elapsed().as_micros()).unwrap_or(u32::MAX)
}

#[derive(Clone, Copy)]
enum Form {
    Plain,
    Context,
    PerRequest,
}

async fn sequential<R: Rt>(
    rt: &R,
    dispatcher: &Arc<JsonRpcDispatcher<RpcError>>,
    form: Form,
) -> Round {
    let dispatcher = Arc::clone(dispatcher);
    let elapsed = rt
        .spawn(async move {
            let body = request("echo");
            let began = Instant::now();
            for _ in 0..REQUESTS {
                black_box(match form {
                    Form::Plain => serve(&dispatcher, &body).await,
                    Form::Context => serve_with_context(&dispatcher, &body).await,
                    Form::PerRequest => serve_per_request(&body).await,
                });
            }
            began.elapsed()
        })
        .await;
    Round {
        items: REQUESTS,
        item: "request",
        elapsed,
        latencies: Vec::new(),
    }
}

/// `tasks` tasks spawned by `PRODUCERS` tasks at once, each serving `body`.
async fn concurrent<R: Rt>(
    rt: &R,
    dispatcher: &Arc<JsonRpcDispatcher<RpcError>>,
    body: &Arc<str>,
    tasks: usize,
) -> (Duration, Vec<u32>) {
    let began = Instant::now();
    let producers: Vec<_> = (0..PRODUCERS)
        .map(|_| {
            let (rt_in, dispatcher, body) = (rt.clone(), Arc::clone(dispatcher), Arc::clone(body));
            rt.spawn(async move {
                let joins: Vec<_> = (0..tasks / PRODUCERS)
                    .map(|_| {
                        let (dispatcher, body) = (Arc::clone(&dispatcher), Arc::clone(&body));
                        let sent = Instant::now();
                        rt_in.spawn(async move {
                            black_box(serve(&dispatcher, &body).await);
                            micros(sent)
                        })
                    })
                    .collect();
                let mut latencies = Vec::with_capacity(joins.len());
                for join in joins {
                    latencies.push(join.await);
                }
                latencies
            })
        })
        .collect();
    let mut latencies = Vec::with_capacity(tasks);
    for producer in producers {
        latencies.extend(producer.await);
    }
    (began.elapsed(), latencies)
}

async fn notify<R: Rt>(rt: &R, dispatcher: &Arc<JsonRpcDispatcher<RpcError>>) -> Round {
    let body: Arc<str> =
        format!(r#"{{"jsonrpc":"2.0","method":"notify","params":{PARAMS}}}"#).into();
    let (done, all_done) = async_channel::bounded(1);
    let handled = Arc::new(AtomicUsize::new(0));
    let began = Instant::now();
    for _ in 0..PRODUCERS {
        let (rt_in, dispatcher, body) = (rt.clone(), Arc::clone(dispatcher), Arc::clone(&body));
        let (handled, done) = (Arc::clone(&handled), done.clone());
        R::detach(rt.spawn(async move {
            for _ in 0..REQUESTS / PRODUCERS {
                let (dispatcher, body) = (Arc::clone(&dispatcher), Arc::clone(&body));
                let (handled, done) = (Arc::clone(&handled), done.clone());
                R::detach(rt_in.spawn(async move {
                    black_box(serve(&dispatcher, &body).await);
                    if handled.fetch_add(1, Ordering::AcqRel) + 1 == REQUESTS {
                        done.send(()).await.expect("the workload is listening");
                    }
                }));
            }
        }));
    }
    all_done
        .recv()
        .await
        .expect("every notification is handled");
    Round {
        items: REQUESTS,
        item: "notification",
        elapsed: began.elapsed(),
        latencies: Vec::new(),
    }
}

async fn stream<R: Rt>(rt: &R, dispatcher: &Arc<StreamingJsonRpcDispatcher<RpcError>>) -> Round {
    let body: Arc<str> = request("stream").into();
    let began = Instant::now();
    let writers: Vec<_> = (0..STREAMS)
        .map(|_| {
            let (frames, written) = async_channel::bounded::<JsonRpcFrame>(4);
            let (dispatcher, body) = (Arc::clone(dispatcher), Arc::clone(&body));
            R::detach(rt.spawn(async move {
                let mut stream = dispatcher
                    .handle_request_streaming(parsed(&body), session())
                    .await;
                while let Some(frame) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
                    frames.send(frame).await.expect("the writer is reading");
                }
            }));
            let sent = Instant::now();
            rt.spawn(async move {
                let mut count = 0;
                while let Ok(frame) = written.recv().await {
                    black_box(frame.to_json().to_string());
                    count += 1;
                }
                assert_eq!(count, FRAMES, "every frame reaches the writer");
                micros(sent)
            })
        })
        .collect();
    let mut latencies = Vec::with_capacity(STREAMS);
    for writer in writers {
        latencies.push(writer.await);
    }
    Round {
        items: STREAMS * FRAMES as usize,
        item: "frame",
        elapsed: began.elapsed(),
        latencies,
    }
}

async fn cancel<R: Cancel>(rt: &R) -> Round {
    let (entered, inside) = async_channel::bounded(REQUESTS);
    let dispatcher = Arc::new(dispatcher(Some(entered)));
    let body: Arc<str> = request("wait").into();
    let tasks: Vec<_> = (0..REQUESTS)
        .map(|_| {
            let (dispatcher, body) = (Arc::clone(&dispatcher), Arc::clone(&body));
            rt.start(async move { serve(&dispatcher, &body).await })
        })
        .collect();
    for _ in 0..REQUESTS {
        inside.recv().await.expect("every task enters the handler");
    }
    let began = Instant::now();
    R::cancel(tasks).await;
    Round {
        items: REQUESTS,
        item: "task",
        elapsed: began.elapsed(),
        latencies: Vec::new(),
    }
}

fn percentile(sorted: &[u32], fraction: f64) -> f64 {
    f64::from(sorted[((sorted.len() as f64 - 1.0) * fraction).round() as usize])
}

/// Runs the workload named `name` (the part after `rpc/`, other than `mixed`). With `blocks`, which reads the number of
/// heap blocks allocated so far, the rounds report blocks for each item and no times. Returns false if the name is not
/// understood.
pub async fn run<R: Cancel>(
    rt: R,
    name: &str,
    blocks: Option<fn() -> u64>,
    emit: fn(&str, f64),
) -> bool {
    let shared = Arc::new(dispatcher(None));
    let mut streaming = StreamingJsonRpcDispatcher::new();
    streaming.register_streaming_method("stream".to_owned(), Streamer);
    let streaming = Arc::new(streaming);
    let single: Arc<str> = request("echo").into();
    let batch: Arc<str> = format!("[{}]", vec![request("echo"); BATCH].join(",")).into();
    let rounds = if blocks.is_some() {
        COUNTED_ROUNDS
    } else {
        ROUNDS
    };
    for round in 0..WARM + rounds {
        let before = blocks.map(|count| count());
        let measured = match name {
            "unary" => sequential(&rt, &shared, Form::Plain).await,
            "unary_context" => sequential(&rt, &shared, Form::Context).await,
            "unary_per_request" => sequential(&rt, &shared, Form::PerRequest).await,
            "concurrent" => {
                let (elapsed, latencies) = concurrent(&rt, &shared, &single, REQUESTS).await;
                Round {
                    items: REQUESTS,
                    item: "request",
                    elapsed,
                    latencies,
                }
            }
            "batch" => {
                let (elapsed, latencies) = concurrent(&rt, &shared, &batch, REQUESTS / BATCH).await;
                Round {
                    items: REQUESTS,
                    item: "request",
                    elapsed,
                    latencies,
                }
            }
            "notify" => notify(&rt, &shared).await,
            "stream" => stream(&rt, &streaming).await,
            "cancel" => cancel(&rt).await,
            _ => return false,
        };
        if round < WARM {
            continue;
        }
        if let (Some(count), Some(before)) = (blocks, before) {
            let allocated = count().saturating_sub(before) as f64;
            emit(
                &format!("blocks_per_{}", measured.item),
                allocated / measured.items as f64,
            );
            continue;
        }
        emit(
            &format!("ns_per_{}", measured.item),
            measured.elapsed.as_secs_f64() * 1e9 / measured.items as f64,
        );
        let mut latencies = measured.latencies;
        if !latencies.is_empty() {
            latencies.sort_unstable();
            emit("p50_us", percentile(&latencies, 0.5));
            emit("p95_us", percentile(&latencies, 0.95));
            emit("p99_us", percentile(&latencies, 0.99));
        }
    }
    true
}

/// The body of one request of the skewed load: compute for `rounds`, then serve a request.
pub fn mixed() -> impl Fn(u64, u64) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static {
    let dispatcher = Arc::new(dispatcher(None));
    let body: Arc<str> = request("echo").into();
    move |seed, rounds| {
        let (dispatcher, body) = (Arc::clone(&dispatcher), Arc::clone(&body));
        Box::pin(async move {
            crate::skew::work(seed, rounds);
            black_box(serve(&dispatcher, &body).await);
        })
    }
}
