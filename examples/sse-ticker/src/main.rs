//! Streams five events from a task on the request scope and reads them back with the decoder. The stream sends a
//! keep-alive comment when idle, and ends when the client leaves or the server shuts down.

use std::future::poll_fn;
use std::pin::Pin;
use std::time::Duration;
#[cfg(feature = "native")]
use turul_http::NativeConnector as Connector;
#[cfg(not(feature = "native"))]
use turul_http::TokioConnector as Connector;
#[cfg(feature = "native")]
use turul_rt_native as backend;
#[cfg(not(feature = "native"))]
use turul_rt_tokio as backend;

use backend::Runtime;
use backend::net::TcpListener;
use turul_http::hyper::{Client, ClientConfig, Config, Server};
use turul_http::{Body, HttpClient, Request, RequestContext, Response, SendOptions};
use turul_rt::RuntimeHandle;
use turul_sse::{Decoder, Event, EventStream, Item, StreamConfig};

async fn ticker(_request: Request<Body>, cx: RequestContext) -> Response<Body> {
    let (sender, body) = EventStream::channel(StreamConfig::default(), cx.shutdown());
    cx.spawn(async move {
        let runtime = RuntimeHandle::current();
        for tick in 1..=5 {
            runtime
                .sleep_until(runtime.now() + Duration::from_millis(20))
                .await;
            let event = Event {
                id: Some(tick.to_string()),
                event: Some("tick".into()),
                data: format!("tick {tick}"),
                retry: None,
            };
            if sender.send(&event).await.is_err() {
                return;
            }
        }
        // Dropping the sender ends the stream.
    });
    let mut response = Response::new(body);
    response.headers_mut().insert(
        "content-type",
        "text/event-stream".parse().expect("a valid header"),
    );
    response
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::multi_thread(2)?;
    let handle = runtime.handle();
    runtime.block_on(async {
        let listener = TcpListener::bind(([127, 0, 0, 1], 0).into()).await?;
        let server = Server::bind(listener, ticker, Config::default(), &handle)?;
        let client = Client::new(Connector, &handle, ClientConfig::default());
        let uri: turul_http::Uri = format!("http://{}/events", server.local_addr()).parse()?;
        let response = client
            .send(
                Request::builder().uri(uri).body(Body::empty())?,
                SendOptions::default(),
            )
            .await?;

        let mut body = response.into_body();
        let mut decoder = Decoder::new();
        let mut received = Vec::new();
        while let Some(frame) =
            poll_fn(|cx| http_body::Body::poll_frame(Pin::new(&mut body), cx)).await
        {
            if let Ok(data) = frame?.into_data() {
                for item in decoder.push(data).unwrap() {
                    if let Item::Event(event) = item {
                        println!(
                            "{} {}: {}",
                            event.id.as_deref().unwrap_or("-"),
                            event.event.as_deref().unwrap_or("-"),
                            event.data
                        );
                        received.push(event.data);
                    }
                }
            }
        }
        assert_eq!(received, ["tick 1", "tick 2", "tick 3", "tick 4", "tick 5"]);
        server.shutdown(Duration::from_secs(1)).await;
        Ok(())
    })
}
